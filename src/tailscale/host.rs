//! Host Tailscale integration: LocalAPI/CLI status, peer resolution, WhoIs auth, and `tailscale serve`.

use anyhow::{Context, Result, anyhow, bail, ensure};
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::net::UnixStream;
use tokio::process::Command;

use super::state::{AuthPolicy, CallerIdentity, PeerSummary, SelfIdentity, is_tailscale_ip};

const WHOIS_TTL: Duration = Duration::from_secs(30);
const STATUS_TTL: Duration = Duration::from_secs(15);

fn candidate_sockets() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(env_sock) = std::env::var_os("WORLD_TAILSCALED_SOCKET").filter(|v| !v.is_empty()) {
        out.push(PathBuf::from(env_sock));
    }
    for path in [
        "/var/run/tailscale/tailscaled.sock",
        "/run/tailscale/tailscaled.sock",
        "/var/run/tailscaled.socket",
    ] {
        out.push(PathBuf::from(path));
    }
    out
}

pub fn find_tailscale_bin() -> &'static str {
    if cfg!(target_os = "macos") {
        for path in [
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
        ] {
            if Path::new(path).is_file() {
                return path;
            }
        }
    }
    "tailscale"
}

pub(super) async fn localapi_get_on(sock: &Path, path_and_query: &str) -> Result<Value> {
    let stream = tokio::time::timeout(Duration::from_secs(2), UnixStream::connect(sock))
        .await
        .context("timed out connecting to tailscaled socket")??;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::GET)
        .uri(path_and_query)
        .header("Host", "local-tailscaled.sock")
        .body(Empty::<Bytes>::new())?;
    let resp = tokio::time::timeout(Duration::from_secs(3), sender.send_request(req))
        .await
        .context("tailscaled LocalAPI timed out")??;
    let status = resp.status();
    let body = resp.into_body().collect().await?.to_bytes();
    ensure!(
        status.is_success(),
        "tailscaled LocalAPI {} returned {}",
        path_and_query,
        status
    );
    serde_json::from_slice(&body).context("invalid tailscaled LocalAPI JSON")
}

async fn localapi_get(path_and_query: &str) -> Result<Value> {
    let sock = candidate_sockets()
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| anyhow!("tailscaled LocalAPI socket not found"))?;
    localapi_get_on(&sock, path_and_query).await
}

async fn cli_json(args: &[&str]) -> Result<Value> {
    let bin = find_tailscale_bin();
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null());
    let out = tokio::time::timeout(Duration::from_secs(4), cmd.output())
        .await
        .context("tailscale CLI timed out")??;
    ensure!(
        out.status.success(),
        "tailscale {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    serde_json::from_slice(&out.stdout).context("invalid tailscale CLI JSON")
}

async fn fetch_status_json() -> Result<Value> {
    if let Ok(v) = localapi_get("/localapi/v0/status").await {
        return Ok(v);
    }
    cli_json(&["status", "--json"]).await
}

async fn fetch_whois_json(addr: SocketAddr, custom_sock: Option<&Path>) -> Result<Value> {
    let q = format!("/localapi/v0/whois?addr={addr}");
    if let Some(sock) = custom_sock {
        return localapi_get_on(sock, &q).await;
    }
    if let Ok(v) = localapi_get(&q).await {
        return Ok(v);
    }
    cli_json(&["whois", "--json", &addr.ip().to_string()]).await
}

fn status_cache() -> &'static Mutex<Option<(SelfIdentity, Vec<PeerSummary>, Instant)>> {
    type PeerCacheEntry = (SelfIdentity, Vec<PeerSummary>, Instant);
    static C: OnceLock<Mutex<Option<PeerCacheEntry>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

fn whois_cache() -> &'static Mutex<HashMap<Ipv4Addr, (CallerIdentity, Instant)>> {
    static C: OnceLock<Mutex<HashMap<Ipv4Addr, (CallerIdentity, Instant)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn first_v4(node: &Value) -> Option<Ipv4Addr> {
    node["TailscaleIPs"]
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str()?.parse::<Ipv4Addr>().ok())
        .find(|ip| is_tailscale_ip(*ip))
}

fn clean_dns(raw: &str) -> String {
    raw.trim_end_matches('.').to_string()
}

pub(super) fn parse_status_value(data: &Value) -> Result<(SelfIdentity, Vec<PeerSummary>)> {
    ensure!(
        data["BackendState"].as_str() == Some("Running"),
        "Tailscale is not running (state: {})",
        data["BackendState"].as_str().unwrap_or("unknown")
    );
    let self_node = &data["Self"];
    let self_ip = first_v4(self_node).context("no local Tailscale IPv4 address")?;
    let self_uid = self_node["UserID"].as_i64().unwrap_or(0);
    let login_name = data["User"][self_uid.to_string()]["LoginName"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let me = SelfIdentity {
        hostname: self_node["HostName"].as_str().unwrap_or_default().to_string(),
        dns_name: clean_dns(self_node["DNSName"].as_str().unwrap_or_default()),
        ip: self_ip,
        user_id: self_uid,
        login_name,
        stable_id: self_node["ID"].as_str().unwrap_or_default().to_string(),
    };

    let mut peers = Vec::new();
    if let Some(map) = data["Peer"].as_object() {
        for p in map.values() {
            let Some(ip) = first_v4(p) else { continue };
            let dns = clean_dns(p["DNSName"].as_str().unwrap_or_default());
            let short = dns.split('.').next().unwrap_or("").to_string();
            peers.push(PeerSummary {
                hostname: p["HostName"].as_str().unwrap_or_default().to_string(),
                dns_name: dns,
                short_name: short,
                ip,
                os: p["OS"].as_str().unwrap_or("unknown").to_string(),
                online: p["Online"].as_bool().unwrap_or(false),
                user_id: p["UserID"].as_i64().unwrap_or(0),
                stable_id: p["ID"].as_str().unwrap_or_default().to_string(),
            });
        }
    }
    peers.sort_by(|a, b| a.short_name.cmp(&b.short_name));
    Ok((me, peers))
}

pub async fn status(fresh: bool) -> Result<(SelfIdentity, Vec<PeerSummary>)> {
    if !fresh
        && let Ok(guard) = status_cache().lock()
            && let Some((me, peers, until)) = guard.as_ref()
                && Instant::now() < *until {
                    return Ok((me.clone(), peers.clone()));
                }

    let data = fetch_status_json().await?;
    let (me, peers) = parse_status_value(&data)?;
    if let Ok(mut guard) = status_cache().lock() {
        *guard = Some((me.clone(), peers.clone(), Instant::now() + STATUS_TTL));
    }
    Ok((me, peers))
}

/// Pure peer-matching helper (unit-tested). Matches exact short name, `world-<name>`, full MagicDNS, hostname, or unique online substring.
pub fn match_peer(peers: &[PeerSummary], raw: &str) -> Result<PeerSummary> {
    let needle = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    let prefixed = format!("world-{needle}");
    let exact: Vec<&PeerSummary> = peers
        .iter()
        .filter(|p| {
            p.short_name.eq_ignore_ascii_case(&needle)
                || p.dns_name.eq_ignore_ascii_case(&needle)
                || p.hostname.eq_ignore_ascii_case(&needle)
        })
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0].clone());
    }
    let world_exact: Vec<&PeerSummary> = peers
        .iter()
        .filter(|p| {
            p.short_name.eq_ignore_ascii_case(&prefixed)
                || p.hostname.eq_ignore_ascii_case(&prefixed)
        })
        .collect();
    if world_exact.len() == 1 {
        return Ok(world_exact[0].clone());
    }
    let online_sub: Vec<&PeerSummary> = peers
        .iter()
        .filter(|p| {
            p.online
                && (p.short_name.to_ascii_lowercase().contains(&needle)
                    || p.hostname.to_ascii_lowercase().contains(&needle))
        })
        .collect();
    if online_sub.len() == 1 {
        return Ok(online_sub[0].clone());
    }
    let world_sub: Vec<&PeerSummary> = online_sub
        .iter()
        .copied()
        .filter(|p| p.short_name.starts_with("world-"))
        .collect();
    if world_sub.len() == 1 {
        return Ok(world_sub[0].clone());
    }
    if online_sub.len() > 1 {
        let names: Vec<String> = online_sub
            .iter()
            .map(|p| format!("{} ({})", p.short_name, p.ip))
            .collect();
        bail!(
            "ambiguous Tailscale peer {raw:?}; matches: {}",
            names.join(", ")
        );
    }
    bail!("Tailscale peer {raw:?} not found (run 'world hosts discover' to see your tailnet)")
}

/// Resolve a friendly Tailscale name (short MagicDNS, `world-<name>`, full MagicDNS, hostname, or 100.x IP) to IPv4 + PeerSummary.
pub async fn resolve_peer(name_or_ip: &str) -> Result<(Ipv4Addr, Option<PeerSummary>)> {
    let raw = name_or_ip.trim().trim_end_matches('.');
    if let Ok(ip) = raw.parse::<Ipv4Addr>() {
        ensure!(
            is_tailscale_ip(ip),
            "expected a Tailscale 100.x IPv4 address, got {ip}"
        );
        if let Ok((_, peers)) = status(false).await {
            let matched = peers.into_iter().find(|p| p.ip == ip);
            return Ok((ip, matched));
        }
        return Ok((ip, None));
    }

    let (me, peers) = status(false).await?;
    let self_short = me.dns_name.split('.').next().unwrap_or("");
    if raw.eq_ignore_ascii_case(self_short)
        || raw.eq_ignore_ascii_case(&me.dns_name)
        || raw.eq_ignore_ascii_case(&me.hostname)
    {
        return Ok((me.ip, None));
    }
    let p = match_peer(&peers, raw)?;
    Ok((p.ip, Some(p)))
}

/// Authenticate an incoming Tailscale TCP peer via LocalAPI/CLI WhoIs (cached 30s).
pub async fn authorize_peer(
    remote: SocketAddr,
    self_identity: &SelfIdentity,
    policy: AuthPolicy,
    custom_sock: Option<&Path>,
) -> Result<CallerIdentity> {
    let std::net::IpAddr::V4(ip) = remote.ip() else {
        bail!("IPv6 peer not supported");
    };
    ensure!(is_tailscale_ip(ip), "non-tailnet peer {ip} rejected");

    let caller = if let Some(cached) = whois_cache()
        .lock()
        .ok()
        .and_then(|g| g.get(&ip).cloned())
        .filter(|(_, until)| Instant::now() < *until)
        .map(|(c, _)| c)
    {
        cached
    } else {
        let data = fetch_whois_json(remote, custom_sock).await?;
        let node = &data["Node"];
        let user_profile = &data["UserProfile"];
        let caller = CallerIdentity {
            ip,
            node_name: node["ComputedName"]
                .as_str()
                .or_else(|| node["Hostinfo"]["Hostname"].as_str())
                .unwrap_or("unknown")
                .to_string(),
            login_name: user_profile["LoginName"]
                .as_str()
                .unwrap_or("unknown")
                .to_string(),
            user_id: node["User"]
                .as_i64()
                .or_else(|| user_profile["ID"].as_i64())
                .unwrap_or(0),
            stable_id: node["StableID"].as_str().unwrap_or_default().to_string(),
            expired: node["Expired"].as_bool().unwrap_or(false),
        };
        if let Ok(mut guard) = whois_cache().lock() {
            guard.insert(ip, (caller.clone(), Instant::now() + WHOIS_TTL));
        }
        caller
    };

    ensure!(!caller.expired, "Tailscale node {} is expired", caller.node_name);
    ensure!(caller.user_id != 0, "unidentified Tailscale caller from {ip}");

    match policy {
        AuthPolicy::OwnerOnly => {
            ensure!(
                self_identity.user_id != 0 && caller.user_id == self_identity.user_id,
                "Tailscale caller {} ({}) is not the node owner (use --tailscale-allow-members to admit other tailnet users)",
                caller.login_name,
                caller.node_name
            );
        }
        AuthPolicy::TailnetMembers => {}
    }
    Ok(caller)
}

/// Configure the host's existing `tailscale serve` CLI to forward HTTPS (for browsers/apps)
/// and HTTP (for zero-overhead CLI/agent TCP clients) to World's serve Unix socket.
pub async fn configure_host_serve(serve_sock: &Path, port: u16) -> Result<String> {
    let bin = find_tailscale_bin();
    let target = format!("unix:{}", serve_sock.display());
    let https_port = if port == 443 { 443 } else { port + 1 };
    let http_flag = format!("--http={port}");
    let https_flag = format!("--https={https_port}");

    let out_http = Command::new(bin)
        .args(["serve", "--bg", "--yes", &http_flag, &target])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .with_context(|| format!("failed to run {bin} serve"))?;
    ensure!(
        out_http.status.success(),
        "tailscale serve ({http_flag}) failed: {}",
        String::from_utf8_lossy(&out_http.stderr).trim()
    );

    let out_https = Command::new(bin)
        .args(["serve", "--bg", "--yes", &https_flag, &target])
        .stdin(std::process::Stdio::null())
        .output()
        .await;

    let (me, _) = status(true).await?;
    if matches!(out_https, Ok(ref o) if o.status.success()) {
        if https_port == 443 {
            Ok(format!("https://{}", me.dns_name))
        } else {
            Ok(format!("https://{}:{https_port}", me.dns_name))
        }
    } else {
        Ok(format!("http://{}:{port}", me.dns_name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_peers() -> Vec<PeerSummary> {
        vec![
            PeerSummary {
                hostname: "devbox".into(),
                dns_name: "devbox.tail000000.ts.net".into(),
                short_name: "devbox".into(),
                ip: Ipv4Addr::new(100, 64, 0, 10),
                os: "linux".into(),
                online: true,
                user_id: 1,
                stable_id: "n1".into(),
            },
            PeerSummary {
                hostname: "world-devbox".into(),
                dns_name: "world-devbox.tail000000.ts.net".into(),
                short_name: "world-devbox".into(),
                ip: Ipv4Addr::new(100, 64, 0, 11),
                os: "linux".into(),
                online: true,
                user_id: 1,
                stable_id: "n2".into(),
            },
            PeerSummary {
                hostname: "Alex's MacBook Pro (Work)".into(),
                dns_name: "alexs-macbook-pro-work.tail000000.ts.net".into(),
                short_name: "alexs-macbook-pro-work".into(),
                ip: Ipv4Addr::new(100, 64, 0, 42),
                os: "macOS".into(),
                online: true,
                user_id: 1,
                stable_id: "n3".into(),
            },
        ]
    }

    #[test]
    fn match_peer_handles_exact_world_prefix_and_substring() {
        let peers = sample_peers();
        assert_eq!(
            match_peer(&peers, "world-devbox").unwrap().ip,
            Ipv4Addr::new(100, 64, 0, 11)
        );
        assert_eq!(
            match_peer(&peers, "devbox").unwrap().ip,
            Ipv4Addr::new(100, 64, 0, 10)
        );
        assert_eq!(
            match_peer(&peers, "work").unwrap().ip,
            Ipv4Addr::new(100, 64, 0, 42)
        );
        assert!(match_peer(&peers, "nonexistent").is_err());
    }
}
