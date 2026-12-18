//! Native Tailscale integration (Rex-style: existing Tailscale CLI/LocalAPI + dedicated `world-<device>` node + Tailscale Serve).
//!
//! Supports three Rex-aligned remote modes:
//! 1. **Dedicated `world-<device>` node** (when `tailscaled` binary is available, e.g. Linux / Homebrew macOS):
//!    Spawns a private userspace `tailscaled --tun=userspace-networking` inside `~/.local/state/world/tsnet/`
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
/// Example: "Abhi's MacBook Pro (Reducto).local" -> "world-abhis-macbook-pro-reducto".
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
            // Drop apostrophes ("Abhi's" -> "abhis", matching Tailscale's own MagicDNS naming)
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
    // 2. Exact match on `world-<needle>` (e.g. `world -S abhia` -> `world-abhia`)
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

/// Configure the host's existing `tailscale serve` CLI to forward HTTPS or HTTP to a local Unix socket.
/// Matches Rex's `tailnet-serve://` listener: tailscaled terminates TLS and injects `Tailscale-User-Login`.
pub async fn configure_host_serve(serve_sock: &Path, port: u16) -> Result<String> {
    let bin = find_tailscale_bin();
    let target = format!("unix:{}", serve_sock.display());
    let port_flag = format!("--http={port}");
    let out = Command::new(bin)
        .args(["serve", "--bg", "--yes", &port_flag, &target])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .with_context(|| format!("failed to run {bin} serve"))?;
    ensure!(
        out.status.success(),
        "tailscale serve failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let (me, _) = status(true).await?;
    Ok(format!("http://{}:{port}", me.dns_name))
}

/// Managed dedicated userspace Tailscale node (`world-<devicename>.<tailnet>.ts.net`).
/// Uses the system `tailscaled` binary in `--tun=userspace-networking` mode with private state in
/// `~/.local/state/world/tsnet/` — zero root needed, zero Go/CGO bloat in `world`!
pub struct ManagedNode {
    pub child: tokio::process::Child,
    pub sock_path: PathBuf,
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
) -> Result<ManagedNode> {
    let tailscaled = find_tailscaled_bin().ok_or_else(|| {
        anyhow!("tailscaled binary not found on PATH (needed for dedicated world-<device> node; use --tailscale-mode host or install tailscaled)")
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

    // Wait up to 5s for the private tailscaled socket to come up
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ts_sock.exists() && localapi_get_on(&ts_sock, "/localapi/v0/status").await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    ensure!(ts_sock.exists(), "userspace tailscaled failed to start (check {})", ts_log.display());

    // Bring the node up as `world-<devicename>` (reuses persisted state automatically once signed in!)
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

    // Check resulting status via LocalAPI
    let st_json = localapi_get_on(&ts_sock, "/localapi/v0/status").await?;
    if auth_url.is_none() {
        if let Some(u) = st_json["AuthURL"].as_str().filter(|s| !s.is_empty()) {
            auth_url = Some(u.to_string());
        }
    }
    let identity = parse_status_value(&st_json).ok().map(|(me, _)| me);
    let mut serve_url = None;
    if let Some(ref me) = identity {
        // Forward this dedicated node's tailnet port directly to World's serve Unix socket!
        let target = format!("unix:{}", serve_sock.display());
        let port_flag = format!("--http={port}");
        let srv = Command::new(tailscale_cli)
            .arg(format!("--socket={}", ts_sock.display()))
            .args(["serve", "--bg", "--yes", &port_flag, &target])
            .stdin(std::process::Stdio::null())
            .output()
            .await;
        if let Ok(o) = srv {
            if o.status.success() {
                serve_url = Some(format!("http://{}:{port}", me.dns_name));
            }
        }
    }

    Ok(ManagedNode {
        child,
        sock_path: ts_sock,
        hostname: hostname.to_string(),
        identity,
        auth_url,
        serve_url,
    })
}

/// Poll a managed node LocalAPI until interactive browser login finishes, then wire up tailscale serve.
pub async fn complete_managed_node_login(
    ts_sock: &Path,
    serve_sock: &Path,
    port: u16,
) -> Option<(SelfIdentity, String)> {
    let tailscale_cli = find_tailscale_bin();
    for _ in 0..180 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let Ok(st_json) = localapi_get_on(ts_sock, "/localapi/v0/status").await else {
            continue;
        };
        if let Ok((me, _)) = parse_status_value(&st_json) {
            let target = format!("unix:{}", serve_sock.display());
            let port_flag = format!("--http={port}");
            let _ = Command::new(tailscale_cli)
                .arg(format!("--socket={}", ts_sock.display()))
                .args(["serve", "--bg", "--yes", &port_flag, &target])
                .stdin(std::process::Stdio::null())
                .output()
                .await;
            let url = format!("http://{}:{port}", me.dns_name);
            return Some((me, url));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_peers() -> Vec<PeerSummary> {
        vec![
            PeerSummary {
                hostname: "abhia".into(),
                dns_name: "abhia.taildd57cd.ts.net".into(),
                short_name: "abhia".into(),
                ip: Ipv4Addr::new(100, 107, 86, 10),
                os: "linux".into(),
                online: true,
                user_id: 1,
                stable_id: "n1".into(),
            },
            PeerSummary {
                hostname: "world-abhia".into(),
                dns_name: "world-abhia.taildd57cd.ts.net".into(),
                short_name: "world-abhia".into(),
                ip: Ipv4Addr::new(100, 121, 9, 9),
                os: "linux".into(),
                online: true,
                user_id: 1,
                stable_id: "n2".into(),
            },
            PeerSummary {
                hostname: "Abhi's MacBook Pro (Reducto)".into(),
                dns_name: "abhis-macbook-pro-reducto.taildd57cd.ts.net".into(),
                short_name: "abhis-macbook-pro-reducto".into(),
                ip: Ipv4Addr::new(100, 98, 1, 42),
                os: "macOS".into(),
                online: true,
                user_id: 1,
                stable_id: "n3".into(),
            },
        ]
    }

    #[test]
    fn default_world_hostname_slugifies_nicely() {
        assert_eq!(default_world_hostname("abhia"), "world-abhia");
        assert_eq!(default_world_hostname("Abhi's MacBook Pro (Reducto).local"), "world-abhis-macbook-pro-reducto");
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
        assert_eq!(match_peer(&peers, "world-abhia").unwrap().ip, Ipv4Addr::new(100, 121, 9, 9));
        assert_eq!(match_peer(&peers, "abhia").unwrap().ip, Ipv4Addr::new(100, 107, 86, 10));
        assert_eq!(match_peer(&peers, "reducto").unwrap().ip, Ipv4Addr::new(100, 98, 1, 42));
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
