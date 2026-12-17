//! Native Tailscale LocalAPI + CLI integration (Rex-style owner-by-default auth).
//!
//! Talks directly to tailscaled's LocalAPI Unix socket when available (sub-millisecond!),
//! and seamlessly falls back to the Tailscale CLI (e.g. macOS App Store / standalone sandboxed daemon).
use anyhow::{Context, Result, anyhow, bail, ensure};
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::net::UnixStream;
use tokio::process::Command;

const WHOIS_TTL: Duration = Duration::from_secs(30);
const STATUS_TTL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfIdentity {
    pub hostname: String,
    pub dns_name: String,
    pub ip: Ipv4Addr,
    pub user_id: i64,
    pub stable_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerSummary {
    pub hostname: String,
    pub dns_name: String,
    pub short_name: String,
    pub ip: Ipv4Addr,
    pub os: String,
    pub online: bool,
    pub user_id: i64,
    pub stable_id: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct CallerIdentity {
    pub ip: Ipv4Addr,
    pub node_name: String,
    pub login_name: String,
    pub user_id: i64,
    pub stable_id: String,
    pub expired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthPolicy {
    /// Default (matches Rex): only devices belonging to the same Tailscale user (node owner).
    OwnerOnly,
    /// Allow any identified peer on the tailnet permitted by ACLs.
    TailnetMembers,
}

impl AuthPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            AuthPolicy::OwnerOnly => "tailnet-owner",
            AuthPolicy::TailnetMembers => "tailnet-members",
        }
    }
}

pub fn is_tailscale_ip(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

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

async fn localapi_get(path_and_query: &str) -> Result<Value> {
    let sock = candidate_sockets()
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| anyhow!("tailscaled LocalAPI socket not found"))?;
    let stream = tokio::time::timeout(Duration::from_secs(2), UnixStream::connect(&sock))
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

fn find_tailscale_bin() -> &'static str {
    if cfg!(target_os = "macos") {
        for path in [
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
        ] {
            if std::path::Path::new(path).is_file() {
                return path;
            }
        }
    }
    "tailscale"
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

async fn fetch_whois_json(addr: SocketAddr) -> Result<Value> {
    let q = format!("/localapi/v0/whois?addr={addr}");
    if let Ok(v) = localapi_get(&q).await {
        return Ok(v);
    }
    cli_json(&["whois", "--json", &addr.ip().to_string()]).await
}

fn status_cache() -> &'static Mutex<Option<(SelfIdentity, Vec<PeerSummary>, Instant)>> {
    static C: OnceLock<Mutex<Option<(SelfIdentity, Vec<PeerSummary>, Instant)>>> = OnceLock::new();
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

pub async fn status(fresh: bool) -> Result<(SelfIdentity, Vec<PeerSummary>)> {
    if !fresh {
        if let Ok(guard) = status_cache().lock() {
            if let Some((me, peers, until)) = guard.as_ref() {
                if Instant::now() < *until {
                    return Ok((me.clone(), peers.clone()));
                }
            }
        }
    }

    let data = fetch_status_json().await?;
    ensure!(
        data["BackendState"].as_str() == Some("Running"),
        "Tailscale is not running (state: {})",
        data["BackendState"].as_str().unwrap_or("unknown")
    );
    let self_node = &data["Self"];
    let self_ip = first_v4(self_node).context("no local Tailscale IPv4 address")?;
    let me = SelfIdentity {
        hostname: self_node["HostName"].as_str().unwrap_or_default().to_string(),
        dns_name: clean_dns(self_node["DNSName"].as_str().unwrap_or_default()),
        ip: self_ip,
        user_id: self_node["UserID"].as_i64().unwrap_or(0),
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

    if let Ok(mut guard) = status_cache().lock() {
        *guard = Some((me.clone(), peers.clone(), Instant::now() + STATUS_TTL));
    }
    Ok((me, peers))
}

/// Resolve a friendly Tailscale name (short MagicDNS, full MagicDNS, hostname, or 100.x IP) to its IPv4 + PeerSummary.
pub async fn resolve_peer(name_or_ip: &str) -> Result<(Ipv4Addr, Option<PeerSummary>)> {
    let raw = name_or_ip.trim().trim_end_matches('.');
    if let Ok(ip) = raw.parse::<Ipv4Addr>() {
        ensure!(is_tailscale_ip(ip), "expected a Tailscale 100.x IPv4 address, got {ip}");
        if let Ok((_, peers)) = status(false).await {
            let matched = peers.into_iter().find(|p| p.ip == ip);
            return Ok((ip, matched));
        }
        return Ok((ip, None));
    }

    let (_, peers) = status(false).await?;
    let needle = raw.to_ascii_lowercase();
    let mut matches: Vec<PeerSummary> = peers
        .iter()
        .filter(|p| {
            p.short_name.eq_ignore_ascii_case(&needle)
                || p.dns_name.eq_ignore_ascii_case(&needle)
                || p.hostname.eq_ignore_ascii_case(&needle)
        })
        .cloned()
        .collect();

    if matches.is_empty() {
        // Substring fallback (e.g. "macbook" -> "abhis-macbook-pro-reducto")
        let online_sub: Vec<PeerSummary> = peers
            .iter()
            .filter(|p| {
                p.online
                    && (p.short_name.to_ascii_lowercase().contains(&needle)
                        || p.hostname.to_ascii_lowercase().contains(&needle))
            })
            .cloned()
            .collect();
        if online_sub.len() == 1 {
            matches = online_sub;
        }
    }

    if matches.len() == 1 {
        let p = matches.remove(0);
        return Ok((p.ip, Some(p)));
    }
    if matches.len() > 1 {
        let names: Vec<String> = matches.iter().map(|p| format!("{} ({})", p.short_name, p.ip)).collect();
        bail!("ambiguous Tailscale peer {raw:?}; matches: {}", names.join(", "));
    }
    bail!("Tailscale peer {raw:?} not found (run 'world hosts discover' to see your tailnet)")
}

/// Authenticate an incoming Tailscale TCP peer via LocalAPI WhoIs (cached 30s).
pub async fn authorize_peer(
    remote: SocketAddr,
    self_identity: &SelfIdentity,
    policy: AuthPolicy,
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
        let data = fetch_whois_json(remote).await?;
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
