//! Native Tailscale integration (Rex-style: existing Tailscale CLI/LocalAPI + dedicated `world-<device>` node + Tailscale Serve).
//!
//! Supports three Rex-aligned remote modes:
//! 1. **Dedicated `world-<device>` node** (when `tailscaled` binary is available, e.g. Linux / Homebrew macOS):
//!    Spawns a private userspace `tailscaled --tun=userspace-networking` inside `~/.world/tsnet-node/`
//!    so this server joins your tailnet as `world-<devicename>.<tailnet>.ts.net` and serves over HTTPS/HTTP.
//! 2. **Tailscale Serve (`--tailscale-serve`)** using the machine's existing `tailscale` CLI (no separate tsnet login!):
//!    Exposes the server via `tailscale serve` on your existing Tailscale node (`https://<device>.<tailnet>.ts.net`)
//!    and authenticates callers via `Tailscale-User-Login` / LocalAPI WhoIs.
//! 3. **Direct tailnet listener (`tailnet://`)** using the machine's existing Tailscale daemon:
//!    Binds strictly to the device's `100.x` IP and authenticates every caller via LocalAPI/CLI `WhoIs` (owner-only by default).
use anyhow::{Context, Result, anyhow, bail, ensure};
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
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
    pub login_name: String,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailscaleMode {
    /// Auto: if dedicated `tailscaled` userspace node is available and requested (or `--tailscale-node`),
    /// join as `world-<devicename>.*.ts.net`; otherwise use the host's existing Tailscale daemon with zero extra login.
    Auto,
    /// Always bind on the host's existing Tailscale IP + LocalAPI/CLI WhoIs (zero extra login, works with Mac App Store Tailscale).
    Host,
    /// Expose via the host's existing `tailscale serve` CLI onto a dedicated serve Unix socket.
    Serve,
    /// Spawn a dedicated userspace `tailscaled --tun=userspace-networking` node named `world-<devicename>`.
    Node,
}

impl TailscaleMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "host" | "tailnet" => Ok(Self::Host),
            "serve" | "tailnet-serve" => Ok(Self::Serve),
            "node" | "tsnet" => Ok(Self::Node),
            other => bail!("unknown tailscale mode {other:?} (use auto, host, serve, or node)"),
        }
    }
}

pub fn is_tailscale_ip(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

/// Convert a machine hostname into a valid Tailscale DNS label prefixed with `world-`.
/// Example: "Alex's MacBook Pro (Work).local" -> "world-alexs-macbook-pro-work".
pub fn default_world_hostname(raw_hostname: &str) -> String {
    let base = raw_hostname
        .trim()
        .strip_suffix(".local")
        .unwrap_or(raw_hostname.trim());
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '\'' || ch == '\u{2019}' {
            // Drop apostrophes ("Alex's" -> "alexs", matching Tailscale's own MagicDNS naming)
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        return "world".to_string();
    }
    if slug.starts_with("world-") {
        slug.chars().take(63).collect::<String>().trim_end_matches('-').to_string()
    } else {
        let full = format!("world-{slug}");
        full.chars().take(63).collect::<String>().trim_end_matches('-').to_string()
    }
}

/// Sanitize an explicit `--tailscale-hostname` into a valid single DNS label (1..=63 chars).
pub fn sanitize_dns_label(raw: &str) -> Result<String> {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '-' || ch == '_' || ch == ' ' {
            if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        }
    }
    let out = out.trim_matches('-').chars().take(63).collect::<String>();
    let out = out.trim_end_matches('-').to_string();
    ensure!(!out.is_empty(), "tailscale hostname {raw:?} produced an empty DNS label");
    Ok(out)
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

/// Locate the bundled `world-tsnet` helper binary (sibling of `world`, ~/.world/bin, or on PATH / Homebrew / ~/.local/bin).
pub fn find_tsnet_helper_bin() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("world-tsnet");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        for rel in [".world/bin/world-tsnet", ".local/bin/world-tsnet"] {
            let p = PathBuf::from(&home).join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for path in [
        "/opt/homebrew/bin/world-tsnet",
        "/usr/local/bin/world-tsnet",
        "/usr/bin/world-tsnet",
    ] {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("world-tsnet");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn has_dedicated_node_runtime() -> bool {
    find_tsnet_helper_bin().is_some() || find_tailscaled_bin().is_some()
}

pub fn find_tailscaled_bin() -> Option<PathBuf> {
    for path in [
        "/usr/sbin/tailscaled",
        "/usr/bin/tailscaled",
        "/opt/homebrew/bin/tailscaled",
        "/usr/local/bin/tailscaled",
    ] {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("tailscaled");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

async fn localapi_get_on(sock: &Path, path_and_query: &str) -> Result<Value> {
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

fn parse_status_value(data: &Value) -> Result<(SelfIdentity, Vec<PeerSummary>)> {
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
    // 1. Exact match on short_name, dns_name, or hostname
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
    // 2. Exact match on `world-<needle>` (e.g. `world -S devbox` -> `world-devbox`)
    let world_exact: Vec<&PeerSummary> = peers
        .iter()
        .filter(|p| p.short_name.eq_ignore_ascii_case(&prefixed) || p.hostname.eq_ignore_ascii_case(&prefixed))
        .collect();
    if world_exact.len() == 1 {
        return Ok(world_exact[0].clone());
    }
    // 3. Unique online substring fallback (prefer `world-*` nodes if both `foo` and `world-foo` match)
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
        let names: Vec<String> = online_sub.iter().map(|p| format!("{} ({})", p.short_name, p.ip)).collect();
        bail!("ambiguous Tailscale peer {raw:?}; matches: {}", names.join(", "));
    }
    bail!("Tailscale peer {raw:?} not found (run 'world hosts discover' to see your tailnet)")
}

/// Resolve a friendly Tailscale name (short MagicDNS, `world-<name>`, full MagicDNS, hostname, or 100.x IP) to IPv4 + PeerSummary.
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

    let (me, peers) = status(false).await?;
    // Also allow resolving self if user passes own MagicDNS name
    let self_short = me.dns_name.split('.').next().unwrap_or("");
    if raw.eq_ignore_ascii_case(self_short) || raw.eq_ignore_ascii_case(&me.dns_name) || raw.eq_ignore_ascii_case(&me.hostname) {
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
/// Matches Rex's `tailnet-serve://` listener: tailscaled terminates TLS and injects `Tailscale-User-Login`.
pub async fn configure_host_serve(serve_sock: &Path, port: u16) -> Result<String> {
    let bin = find_tailscale_bin();
    let target = format!("unix:{}", serve_sock.display());
    let https_port = if port == 443 { 443 } else { port + 1 };
    let http_flag = format!("--http={port}");
    let https_flag = format!("--https={https_port}");

    // Always bind tailnet HTTP on `port` so `world -S <host>` stays fast & compatible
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

    // Also expose automatic Tailscale HTTPS on `https_port` (for macOS ATS, World.app, Chrome extension)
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

/// Wire a dedicated `world-<device>` managed tailscaled node to serve:
/// 1. `https://<world-device>.ts.net` on port 443 (standard HTTPS — zero port numbers, macOS ATS & Chrome happy!)
/// 2. `http://<world-device>.ts.net:<port>` (default 47831) so existing `world -S world-<device>` works seamlessly.
async fn wire_managed_node_serve(
    tailscale_cli: &str,
    ts_sock: &Path,
    serve_sock: &Path,
    me: &SelfIdentity,
    port: u16,
) -> Option<String> {
    let target = format!("unix:{}", serve_sock.display());
    let sock_arg = format!("--socket={}", ts_sock.display());
    let http_flag = format!("--http={port}");

    // 1. Standard HTTPS on :443 (e.g. https://world-my-mac.tailnet.ts.net)
    let https_ok = Command::new(tailscale_cli)
        .arg(&sock_arg)
        .args(["serve", "--bg", "--yes", "--https=443", &target])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    // 2. Direct tailnet HTTP on :port (47831) for raw world CLI/MCP clients
    let http_ok = Command::new(tailscale_cli)
        .arg(&sock_arg)
        .args(["serve", "--bg", "--yes", &http_flag, &target])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    if https_ok {
        Some(format!("https://{}", me.dns_name))
    } else if http_ok {
        Some(format!("http://{}:{port}", me.dns_name))
    } else {
        None
    }
}

#[derive(Debug, Clone, Deserialize)]
struct TsnetStatusFile {
    state: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    dns_name: String,
    #[serde(default)]
    ip: String,
    #[serde(default)]
    https_url: String,
    #[serde(default)]
    http_url: String,
    #[serde(default)]
    auth_url: String,
    #[serde(default)]
    owner_login: String,
    #[serde(default)]
    owner_id: i64,
}

impl TsnetStatusFile {
    fn to_identity(&self) -> Option<SelfIdentity> {
        if self.state != "running" || self.dns_name.is_empty() {
            return None;
        }
        let ip = self.ip.parse::<Ipv4Addr>().ok()?;
        Some(SelfIdentity {
            hostname: self.hostname.clone(),
            dns_name: self.dns_name.clone(),
            ip,
            user_id: self.owner_id,
            login_name: self.owner_login.clone(),
            stable_id: String::new(),
        })
    }

    fn best_url(&self) -> Option<String> {
        if !self.https_url.is_empty() {
            Some(self.https_url.clone())
        } else if !self.http_url.is_empty() {
            Some(self.http_url.clone())
        } else if !self.dns_name.is_empty() {
            Some(format!("https://{}", self.dns_name))
        } else {
            None
        }
    }
}

fn read_tsnet_status_file(path: &Path) -> Option<TsnetStatusFile> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Managed dedicated userspace Tailscale node (`world-<devicename>.<tailnet>.ts.net`).
/// Prefers the bundled `world-tsnet` helper (zero root, automatic HTTPS :443 + HTTP :47831 on macOS & Linux)
/// and falls back to system `tailscaled` when `world-tsnet` isn't installed.
pub struct ManagedNode {
    pub child: tokio::process::Child,
    pub sock_path: PathBuf,
    pub status_file: Option<PathBuf>,
    pub hostname: String,
    pub identity: Option<SelfIdentity>,
    pub auth_url: Option<String>,
    pub serve_url: Option<String>,
}

impl Drop for ManagedNode {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

pub async fn start_managed_node(
    hostname: &str,
    state_dir: &Path,
    serve_sock: &Path,
    port: u16,
    auth_key: Option<&str>,
    allow_members: bool,
) -> Result<ManagedNode> {
    // 1. Prefer bundled world-tsnet helper (works on macOS + Linux, zero root, automatic TLS on :443)
    if let Some(helper) = find_tsnet_helper_bin() {
        let node_dir = state_dir.join("tsnet-node");
        crate::config::ensure_private_dir(&node_dir)?;
        // Clean up any stale world-tsnet helper holding this state dir before spawning a fresh one
        let _ = std::process::Command::new("pkill")
            .args(["-f", "world-tsnet"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let status_file = node_dir.join("status.json");
        let _ = std::fs::remove_file(&status_file);
        let log_path = node_dir.join("world-tsnet.log");
        let log_file = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
        let err_file = log_file.try_clone()?;

        let mut cmd = Command::new(&helper);
        cmd.arg(format!("--hostname={hostname}"))
            .arg(format!("--state-dir={}", node_dir.display()))
            .arg(format!("--upstream-sock={}", serve_sock.display()))
            .arg(format!("--status-file={}", status_file.display()))
            .arg(format!("--http-port={port}"))
            .arg("--https-port=443")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(log_file))
            .stderr(std::process::Stdio::from(err_file))
            .kill_on_drop(true);
        if allow_members {
            cmd.arg("--allow-members");
        }
        if let Some(k) = auth_key.filter(|k| !k.trim().is_empty()) {
            cmd.arg(format!("--auth-key={}", k.trim()));
        }
        let child = cmd
            .spawn()
            .with_context(|| format!("failed to launch {}", helper.display()))?;

        // Fast non-blocking check (300ms): let the local bridge bind immediately while
        // complete_managed_node_login watches status.json in the background.
        let deadline = Instant::now() + Duration::from_millis(300);
        let mut identity = None;
        let mut auth_url = None;
        let mut serve_url = None;
        while Instant::now() < deadline {
            if let Some(snap) = read_tsnet_status_file(&status_file) {
                if let Some(me) = snap.to_identity() {
                    serve_url = snap.best_url();
                    identity = Some(me);
                    auth_url = None;
                    break;
                }
                if !snap.auth_url.is_empty() {
                    auth_url = Some(snap.auth_url.clone());
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        return Ok(ManagedNode {
            child,
            sock_path: node_dir.join("tsnet.unused"),
            status_file: Some(status_file),
            hostname: hostname.to_string(),
            identity,
            auth_url,
            serve_url,
        });
    }

    // 2. Fallback: system userspace tailscaled
    let tailscaled = find_tailscaled_bin().ok_or_else(|| {
        anyhow!("neither world-tsnet nor tailscaled found (install world-tsnet or use --tailscale-mode host)")
    })?;
    let tailscale_cli = find_tailscale_bin();
    let node_dir = state_dir.join("tsnet");
    crate::config::ensure_private_dir(&node_dir)?;
    let ts_sock = node_dir.join("tailscaled.sock");
    if ts_sock.exists() {
        let _ = std::fs::remove_file(&ts_sock);
    }
    let ts_log = node_dir.join("tailscaled.log");
    let log_file = std::fs::OpenOptions::new().create(true).append(true).open(&ts_log)?;
    let err_file = log_file.try_clone()?;

    let child = Command::new(&tailscaled)
        .arg("--tun=userspace-networking")
        .arg(format!("--statedir={}", node_dir.display()))
        .arg(format!("--socket={}", ts_sock.display()))
        .arg("--no-logs-no-support")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file))
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("failed to launch userspace {}", tailscaled.display()))?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ts_sock.exists() && localapi_get_on(&ts_sock, "/localapi/v0/status").await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    ensure!(ts_sock.exists(), "userspace tailscaled failed to start (check {})", ts_log.display());

    let mut up = Command::new(tailscale_cli);
    up.arg(format!("--socket={}", ts_sock.display()))
        .arg("up")
        .arg(format!("--hostname={hostname}"))
        .arg("--accept-dns=false")
        .arg("--timeout=5s")
        .stdin(std::process::Stdio::null());
    if let Some(k) = auth_key.filter(|k| !k.trim().is_empty()) {
        up.arg(format!("--auth-key={}", k.trim()));
    }
    let up_out = tokio::time::timeout(Duration::from_secs(7), up.output()).await;
    let mut auth_url = None;
    if let Ok(Ok(o)) = &up_out {
        let combined = format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        for token in combined.split_whitespace() {
            if token.starts_with("https://login.tailscale.com/") {
                auth_url = Some(token.trim().to_string());
                break;
            }
        }
    }

    let st_json = localapi_get_on(&ts_sock, "/localapi/v0/status").await?;
    if auth_url.is_none() {
        if let Some(u) = st_json["AuthURL"].as_str().filter(|s| !s.is_empty()) {
            auth_url = Some(u.to_string());
        }
    }
    let identity = parse_status_value(&st_json).ok().map(|(me, _)| me);
    let serve_url = if let Some(ref me) = identity {
        wire_managed_node_serve(tailscale_cli, &ts_sock, serve_sock, me, port).await
    } else {
        None
    };

    Ok(ManagedNode {
        child,
        sock_path: ts_sock,
        status_file: None,
        hostname: hostname.to_string(),
        identity,
        auth_url,
        serve_url,
    })
}

/// Poll a managed node (either world-tsnet status.json or tailscaled LocalAPI) until login completes.
pub async fn complete_managed_node_login(
    ts_sock: &Path,
    status_file: Option<&Path>,
    serve_sock: &Path,
    port: u16,
    on_auth_url: impl Fn(String),
) -> Option<(SelfIdentity, String)> {
    let mut last_auth: Option<String> = None;
    if let Some(sf) = status_file {
        for _ in 0..900 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Some(snap) = read_tsnet_status_file(sf) {
                if !snap.auth_url.is_empty() && last_auth.as_deref() != Some(snap.auth_url.as_str()) {
                    last_auth = Some(snap.auth_url.clone());
                    on_auth_url(snap.auth_url.clone());
                }
                if let Some(me) = snap.to_identity() {
                    let url = snap.best_url().unwrap_or_else(|| format!("https://{}", me.dns_name));
                    return Some((me, url));
                }
            }
        }
        return None;
    }

    let tailscale_cli = find_tailscale_bin();
    for _ in 0..900 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let Ok(st_json) = localapi_get_on(ts_sock, "/localapi/v0/status").await else {
            continue;
        };
        if let Some(u) = st_json["AuthURL"].as_str().filter(|s| !s.is_empty()) {
            if last_auth.as_deref() != Some(u) {
                last_auth = Some(u.to_string());
                on_auth_url(u.to_string());
            }
        }
        if let Ok((me, _)) = parse_status_value(&st_json) {
            let url = wire_managed_node_serve(tailscale_cli, ts_sock, serve_sock, &me, port)
                .await
                .unwrap_or_else(|| format!("https://{}", me.dns_name));
            return Some((me, url));
        }
    }
    None
}

/// Path to the managed userspace tailscaled socket inside `state_dir/tsnet`.
pub fn managed_node_socket(state_dir: &Path) -> PathBuf {
    state_dir.join("tsnet").join("tailscaled.sock")
}

/// Sign out the managed `world-<device>` node (if running) and clear its tsnet state.
pub async fn logout_managed_node(state_dir: &Path) -> Result<()> {
    let ts_sock = managed_node_socket(state_dir);
    let tailscale_cli = find_tailscale_bin();
    if ts_sock.exists() {
        let _ = Command::new(tailscale_cli)
            .arg(format!("--socket={}", ts_sock.display()))
            .arg("logout")
            .stdin(std::process::Stdio::null())
            .output()
            .await;
    }
    for sub in ["tsnet", "tsnet-node"] {
        let node_dir = state_dir.join(sub);
        if node_dir.exists() {
            let _ = std::fs::remove_dir_all(&node_dir);
        }
    }
    Ok(())
}

/// Rename the running managed `world-<device>` node on the tailnet.
pub async fn rename_managed_node(state_dir: &Path, new_name: &str) -> Result<String> {
    let clean = sanitize_dns_label(new_name)?;
    let ts_sock = managed_node_socket(state_dir);
    ensure!(
        ts_sock.exists(),
        "no managed world-<device> node running (start with 'world server tailscale on')"
    );
    let tailscale_cli = find_tailscale_bin();
    let out = Command::new(tailscale_cli)
        .arg(format!("--socket={}", ts_sock.display()))
        .args(["set", &format!("--hostname={clean}")])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .context("failed to run tailscale set --hostname")?;
    ensure!(
        out.status.success(),
        "tailscale rename failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(clean)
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
    fn default_world_hostname_slugifies_nicely() {
        assert_eq!(default_world_hostname("devbox"), "world-devbox");
        assert_eq!(default_world_hostname("Alex's MacBook Pro (Work).local"), "world-alexs-macbook-pro-work");
        assert_eq!(default_world_hostname("world-studio"), "world-studio");
        assert_eq!(default_world_hostname("   "), "world");
    }

    #[test]
    fn sanitize_dns_label_validates() {
        assert_eq!(sanitize_dns_label("world-macbook").unwrap(), "world-macbook");
        assert_eq!(sanitize_dns_label("  My_Mac 2 ").unwrap(), "my-mac-2");
        assert!(sanitize_dns_label("---").is_err());
    }

    #[test]
    fn match_peer_handles_exact_world_prefix_and_substring() {
        let peers = sample_peers();
        assert_eq!(match_peer(&peers, "world-devbox").unwrap().ip, Ipv4Addr::new(100, 64, 0, 11));
        assert_eq!(match_peer(&peers, "devbox").unwrap().ip, Ipv4Addr::new(100, 64, 0, 10));
        assert_eq!(match_peer(&peers, "work").unwrap().ip, Ipv4Addr::new(100, 64, 0, 42));
        assert!(match_peer(&peers, "nonexistent").is_err());
    }

    #[test]
    fn is_tailscale_ip_cgnat_range() {
        assert!(is_tailscale_ip(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale_ip(Ipv4Addr::new(100, 127, 255, 254)));
        assert!(!is_tailscale_ip(Ipv4Addr::new(100, 63, 255, 255)));
        assert!(!is_tailscale_ip(Ipv4Addr::new(192, 168, 1, 1)));
    }
}
