use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

pub const BRIDGE_PORT: u16 = 47832;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetEndpoint {
    Local,
    Remote { base_url: String },
}

fn active_target_lock() -> &'static RwLock<TargetEndpoint> {
    static TARGET: OnceLock<RwLock<TargetEndpoint>> = OnceLock::new();
    TARGET.get_or_init(|| RwLock::new(TargetEndpoint::Local))
}

pub fn set_active_target(target: TargetEndpoint) {
    if let Ok(mut guard) = active_target_lock().write() {
        *guard = target;
    }
}

pub fn active_target() -> TargetEndpoint {
    active_target_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or(TargetEndpoint::Local)
}

pub fn is_local_target() -> bool {
    matches!(active_target(), TargetEndpoint::Local)
}

pub fn app_web_url(app_id: &str) -> String {
    match active_target() {
        TargetEndpoint::Local => format!("http://127.0.0.1:{BRIDGE_PORT}/apps/{app_id}/"),
        TargetEndpoint::Remote { base_url } => {
            format!("{}/apps/{app_id}/", base_url.trim_end_matches('/'))
        }
    }
}

/// Local Unix domain socket path for World.app <-> world server bridge IPC (~/.world/bridge.sock).
pub fn bridge_socket_path() -> PathBuf {
    crate::settings::world_home_dir().join("bridge.sock")
}

/// Read the local bridge bearer token from ~/.world/bridge.token, cached by file mtime.
fn read_bridge_token() -> Option<String> {
    static CACHE: OnceLock<Mutex<Option<(Option<SystemTime>, Option<String>)>>> = OnceLock::new();
    let path = crate::settings::world_home_dir().join("bridge.token");
    let mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((cached_mtime, cached_tok)) = guard.as_ref() {
            if *cached_mtime == mtime {
                return cached_tok.clone();
            }
        }
    }
    let tok = if mtime.is_some() {
        std::fs::read_to_string(&path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((mtime, tok.clone()));
    }
    tok
}

fn token_header_line() -> String {
    match read_bridge_token() {
        Some(tok) => format!("x-world-token: {tok}\r\n"),
        None => String::new(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct WorldAppEntry {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub dir: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ApprovalItem {
    pub id: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_ms: u64,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct DisplayEntry {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub display_ref: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub control: String,
    #[serde(default)]
    pub last_action: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct DaemonSnapshot {
    pub online: bool,
    pub pid: u32,
    pub version: String,
    pub hostname: String,
    pub tailscale_dns: Option<String>,
    pub tailscale_ip: Option<String>,
    pub tailscale_mode: Option<String>,
    pub tailscale_url: Option<String>,
    pub tailscale_auth_url: Option<String>,
    pub apps: Vec<WorldAppEntry>,
    pub displays: Vec<DisplayEntry>,
    pub pending_approvals: Vec<ApprovalItem>,
}

pub struct DaemonSupervisor {
    op_lock: Arc<Mutex<()>>,
    child: Arc<Mutex<Option<Child>>>,
}

impl DaemonSupervisor {
    pub fn start_if_needed(tailscale: bool) -> Self {
        let sup = Self {
            op_lock: Arc::new(Mutex::new(())),
            child: Arc::new(Mutex::new(None)),
        };
        let snap = fetch_local_snapshot();
        if !snap.online {
            sup.start(tailscale);
        } else if tailscale
            && snap.tailscale_mode.is_none()
            && snap.tailscale_ip.is_none()
            && snap.tailscale_auth_url.is_none()
        {
            // Existing daemon was started without --tailscale (e.g. from an older login service); restart with Tailscale.
            sup.restart(true);
        }
        sup
    }

    pub fn start(&self, tailscale: bool) {
        let _guard = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        if local_server_alive() {
            return;
        }
        self.spawn_child(tailscale);
    }

    pub fn restart(&self, tailscale: bool) {
        let _guard = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_locked();
        self.spawn_child(tailscale);
    }

    /// Restart the daemon with updated Tailscale mode only if it is currently running.
    /// Never starts a stopped server.
    pub fn restart_if_running(&self, tailscale: bool) {
        let _guard = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !local_server_alive() {
            return;
        }
        self.stop_locked();
        self.spawn_child(tailscale);
    }

    pub fn stop(&self) {
        let _guard = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_locked();
    }

    fn stop_locked(&self) {
        // Stop any OS-managed login service first so launchd/systemd doesn't immediately respawn the daemon
        #[cfg(target_os = "macos")]
        {
            if let Ok(home) = std::env::var("HOME") {
                let plist = PathBuf::from(&home).join("Library/LaunchAgents/dev.world.server.plist");
                if plist.exists() {
                    let uid = unsafe { libc_geteuid() };
                    let domain = format!("gui/{uid}");
                    let _ = Command::new("launchctl")
                        .args(["bootout", &domain, &plist.to_string_lossy()])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("systemctl")
                .args(["--user", "stop", "world.service"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }

        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut c) = guard.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }

        // Cleanly SIGTERM the PID recorded in ~/.world/server.pid first
        #[cfg(unix)]
        {
            let pid_path = crate::settings::world_home_dir().join("server.pid");
            if let Ok(raw) = std::fs::read_to_string(&pid_path) {
                if let Ok(pid) = raw.trim().parse::<i32>() {
                    if pid > 1 {
                        unsafe extern "C" {
                            fn kill(pid: i32, sig: i32) -> i32;
                        }
                        unsafe {
                            let _ = kill(pid, 15);
                        }
                    }
                }
            }
        }

        // Also stop any detached daemon & bundled world-tsnet helper
        let _ = Command::new("pkill").args(["-f", "world server run"]).status();
        let _ = Command::new("pkill").args(["-f", "world-tsnet"]).status();

        // Wait up to 3s for the old daemon and bridge socket to actually go away
        for _ in 0..30 {
            if !local_server_alive() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        // Clean up any stale bridge.sock if the server is no longer answering
        if !local_server_alive() {
            let sock = bridge_socket_path();
            if sock.exists() {
                let _ = std::fs::remove_file(&sock);
            }
        }
    }

    fn spawn_child(&self, tailscale: bool) {
        let Some(bin) = find_world_binary() else {
            eprintln!("world-app: could not locate 'world' binary");
            return;
        };
        let mut args = vec!["server", "run", "--no-prompt"];
        if tailscale {
            args.push("--tailscale");
        }
        let log_path = crate::settings::world_home_dir().join("server.log");
        if let Some(p) = log_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let (out_io, err_io) = match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            Ok(f) => {
                let err = f.try_clone().map(Stdio::from).unwrap_or_else(|_| Stdio::null());
                (Stdio::from(f), err)
            }
            Err(_) => (Stdio::null(), Stdio::null()),
        };

        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(out_io)
            .stderr(err_io);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            unsafe extern "C" {
                fn setsid() -> i32;
            }
            unsafe {
                cmd.pre_exec(|| {
                    let _ = setsid();
                    Ok(())
                });
            }
        }
        match cmd.spawn() {
            Ok(child) => {
                if let Ok(mut guard) = self.child.lock() {
                    *guard = Some(child);
                }
            }
            Err(e) => eprintln!("world-app: failed to spawn {}: {e}", bin.display()),
        }
    }
}

impl Drop for DaemonSupervisor {
    fn drop(&mut self) {
        // Leave the background world server running when World.app quits (it stays reachable
        // over local socket / Tailscale until explicitly stopped via Settings -> Stop or world server stop).
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    #[link_name = "geteuid"]
    fn libc_geteuid() -> u32;
}

pub fn find_world_binary() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("HOME") {
        for rel in [".world/bin/world", ".local/bin/world"] {
            let p = PathBuf::from(&home).join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let candidates = ["/opt/homebrew/bin/world", "/usr/local/bin/world"];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    Some(PathBuf::from("world"))
}

pub fn apps_root_dir() -> PathBuf {
    crate::settings::world_home_dir().join("apps")
}

fn parse_me_fields(snap: &mut DaemonSnapshot, v: &serde_json::Value) {
    snap.online = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
    snap.pid = v.get("pid").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
    snap.version = v
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    snap.hostname = v
        .get("hostname")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    snap.tailscale_dns = v.get("tailscale_dns").and_then(|x| x.as_str()).map(|s| s.to_string());
    snap.tailscale_ip = v.get("tailscale_ip").and_then(|x| x.as_str()).map(|s| s.to_string());
    snap.tailscale_mode = v.get("tailscale_mode").and_then(|x| x.as_str()).map(|s| s.to_string());
    snap.tailscale_url = v.get("tailscale_url").and_then(|x| x.as_str()).map(|s| s.to_string());
    snap.tailscale_auth_url = v.get("tailscale_auth_url").and_then(|x| x.as_str()).map(|s| s.to_string());
}

fn parse_apps_array(arr: &[serde_json::Value]) -> Vec<WorldAppEntry> {
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let id = item
            .get("id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }
        let manifest = item.get("manifest").unwrap_or(item);
        let title = manifest
            .get("title")
            .or_else(|| manifest.get("name"))
            .and_then(|x| x.as_str())
            .unwrap_or(&id)
            .to_string();
        let description = manifest
            .get("description")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let dir = item
            .get("dir")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| apps_root_dir().join(&id).display().to_string());
        out.push(WorldAppEntry {
            id,
            title,
            description,
            dir,
        });
    }
    out
}

fn parse_displays_array(arr: &[serde_json::Value]) -> Vec<DisplayEntry> {
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Ok(d) = serde_json::from_value::<DisplayEntry>(item.clone()) {
            out.push(d);
        }
    }
    out
}

fn parse_pending_approvals_array(arr: &[serde_json::Value]) -> Vec<ApprovalItem> {
    let mut out = Vec::new();
    for item in arr {
        if let Ok(apr) = serde_json::from_value::<ApprovalItem>(item.clone()) {
            if apr.status == "pending" {
                out.push(apr);
            }
        }
    }
    out
}

/// Discover local native Rune apps (init.js / index.html) in apps_root_dir(), cached by directory mtime.
fn scan_local_apps_cached() -> Vec<WorldAppEntry> {
    static CACHE: OnceLock<Mutex<Option<(Option<SystemTime>, Vec<WorldAppEntry>)>>> = OnceLock::new();
    let root = apps_root_dir();
    let mtime = std::fs::metadata(&root).ok().and_then(|m| m.modified().ok());
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((cached_mtime, cached_apps)) = guard.as_ref() {
            if *cached_mtime == mtime {
                return cached_apps.clone();
            }
        }
    }
    let mut discovered = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if !path.join("init.js").is_file() && !path.join("index.html").is_file() {
                continue;
            }
            let Some(id) = path.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()) else {
                continue;
            };
            let mut title = id
                .split(['-', '_'])
                .filter(|s| !s.is_empty())
                .map(|part| {
                    let mut c = part.chars();
                    match c.next() {
                        Some(f) => format!("{}{}", f.to_uppercase(), c.as_str()),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let mut description = String::new();
            if let Ok(raw) = std::fs::read_to_string(path.join("manifest.json")) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(t) = v.get("title").and_then(|x| x.as_str()) {
                        if !t.trim().is_empty() {
                            title = t.to_string();
                        }
                    }
                    if let Some(d) = v.get("description").and_then(|x| x.as_str()) {
                        description = d.to_string();
                    }
                }
            }
            discovered.push(WorldAppEntry {
                id,
                title,
                description,
                dir: path.display().to_string(),
            });
        }
    }
    discovered.sort_by(|a, b| a.id.cmp(&b.id));
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((mtime, discovered.clone()));
    }
    discovered
}

fn merge_local_apps(snap: &mut DaemonSnapshot) {
    for local in scan_local_apps_cached() {
        if !snap.apps.iter().any(|a| a.id == local.id) {
            snap.apps.push(local);
        }
    }
}

/// Try the combined GET /snapshot endpoint (single bridge round-trip).
/// Returns None if the server is older and does not support /snapshot (404 / error).
fn try_fetch_combined_snapshot_for(target: &TargetEndpoint) -> Option<DaemonSnapshot> {
    let body = http_request_for(target, "GET", "/snapshot", None)?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    if !v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
        return None;
    }
    let has_sections = v.get("me").is_some()
        || v.get("displays").is_some()
        || v.get("apps").is_some()
        || v.get("pending_approvals").is_some()
        || v.get("approvals").is_some();
    if !has_sections {
        return None;
    }
    let mut snap = DaemonSnapshot::default();
    if let Some(me) = v.get("me") {
        parse_me_fields(&mut snap, me);
        snap.online = true;
    } else {
        parse_me_fields(&mut snap, &v);
    }
    if let Some(arr) = v.get("apps").and_then(|x| x.as_array()) {
        snap.apps = parse_apps_array(arr);
    }
    if matches!(target, TargetEndpoint::Local) {
        merge_local_apps(&mut snap);
    }
    if let Some(arr) = v.get("displays").and_then(|x| x.as_array()) {
        snap.displays = parse_displays_array(arr);
    }
    if let Some(arr) = v
        .get("pending_approvals")
        .or_else(|| v.get("approvals"))
        .and_then(|x| x.as_array())
    {
        snap.pending_approvals = parse_pending_approvals_array(arr);
    }
    Some(snap)
}

fn fetch_snapshot_for(target: &TargetEndpoint) -> DaemonSnapshot {
    if let Some(snap) = try_fetch_combined_snapshot_for(target) {
        return snap;
    }
    let mut snap = DaemonSnapshot::default();
    if let Some(me_body) = http_request_for(target, "GET", "/me", None) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&me_body) {
            parse_me_fields(&mut snap, &v);
        }
    }
    if snap.online {
        if let Some(apps_body) = http_request_for(target, "GET", "/apps", None) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&apps_body) {
                if let Some(arr) = v.get("apps").and_then(|x| x.as_array()) {
                    snap.apps = parse_apps_array(arr);
                }
            }
        }
        if matches!(target, TargetEndpoint::Local) {
            merge_local_apps(&mut snap);
        }
        if let Some(disp_body) = http_request_for(target, "GET", "/displays", None) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&disp_body) {
                if let Some(arr) = v.get("displays").and_then(|x| x.as_array()) {
                    snap.displays = parse_displays_array(arr);
                }
            }
        }
        if let Some(apr_body) = http_request_for(target, "GET", "/approvals?pending=1", None) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&apr_body) {
                if let Some(arr) = v.get("approvals").and_then(|x| x.as_array()) {
                    snap.pending_approvals = parse_pending_approvals_array(arr);
                }
            }
        }
    }
    snap
}

pub fn fetch_local_snapshot() -> DaemonSnapshot {
    fetch_snapshot_for(&TargetEndpoint::Local)
}

pub fn fetch_snapshot() -> DaemonSnapshot {
    let target = active_target();
    fetch_snapshot_for(&target)
}

pub fn create_display(name: &str, width: u32, height: u32) -> Option<DisplayEntry> {
    let body = serde_json::json!({ "name": name, "width": width, "height": height }).to_string();
    let resp = http_post_json("/displays", &body)?;
    let v: serde_json::Value = serde_json::from_str(&resp).ok()?;
    serde_json::from_value(v.get("display")?.clone()).ok()
}

pub fn destroy_display(id: &str) -> bool {
    http_request("DELETE", &format!("/displays/{id}"), None).is_some()
}

pub fn set_display_control(id: &str, human: bool) -> bool {
    let sub = if human { "takeover" } else { "handback" };
    http_post_json(&format!("/displays/{id}/{sub}"), "{}").is_some()
}

pub fn send_display_input(id: &str, payload: serde_json::Value) -> bool {
    http_post_json(&format!("/displays/{id}/input"), &payload.to_string()).is_some()
}

/// Fetches a raw RGBA frame from /displays/:id/frame.rgba for zero-dependency Rune GPU rendering
/// over a dedicated persistent HTTP/1.1 keep-alive connection (or curl for remote HTTPS).
pub fn fetch_display_frame_rgba(id: &str) -> Option<(u32, u32, Vec<u8>)> {
    let path = format!("/displays/{id}/frame.rgba");
    let target = active_target();
    let resp = exchange_target(
        &target,
        crate::http_pool::shared_frame_pool(),
        "GET",
        &path,
        None,
        Duration::from_millis(800),
        Duration::from_secs(3),
        Duration::from_secs(2),
    )?;
    if resp.status != 200 {
        return None;
    }
    let w: u32 = resp.header("x-display-width")?.parse().ok()?;
    let h: u32 = resp.header("x-display-height")?.parse().ok()?;
    if w == 0 || h == 0 || resp.body.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    Some((w, h, resp.body))
}

pub fn decide_approval(id: &str, approve: bool) -> bool {
    let verb = if approve { "approve" } else { "deny" };
    let path = format!("/approvals/{id}/{verb}");
    http_post_json(&path, "{}").is_some()
}

pub fn http_get(path: &str) -> Option<String> {
    http_request("GET", path, None)
}

pub fn http_post_json(path: &str, body: &str) -> Option<String> {
    http_request("POST", path, Some(body))
}

/// Returns true only if the *local* World server is answering.
/// Always checks the local bridge regardless of which remote host is currently selected.
fn local_server_alive() -> bool {
    http_request_for(&TargetEndpoint::Local, "GET", "/me", None).is_some()
}

/// Returns true if a local world server appears to be owned by this machine (pid file points to
/// a live process) so TCP fallback only activates for legacy pre-bridge.sock local servers,
/// never for an SSH/Rex port-forward from another host.
fn has_local_server_pid() -> bool {
    let pid_path = crate::settings::world_home_dir().join("server.pid");
    let Ok(raw) = std::fs::read_to_string(&pid_path) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<i32>() else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        // kill(pid, 0) returns 0 if process exists (or -1 with EPERM if owned by another user)
        unsafe { kill(pid, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Resolve the active local bridge endpoint.
/// Prefers `~/.world/bridge.sock` (immune to TCP port-forwarding collisions on 127.0.0.1:47832).
/// Falls back to `127.0.0.1:BRIDGE_PORT` only when `bridge.sock` does not exist AND a local
/// `server.pid` is alive (backwards compatibility with older local servers).
fn resolve_bridge_endpoint() -> Option<crate::http_pool::Endpoint> {
    #[cfg(unix)]
    {
        let sock = bridge_socket_path();
        if sock.exists() {
            return Some(crate::http_pool::Endpoint::Unix(sock));
        }
    }

    // Legacy fallback: only talk to 127.0.0.1:BRIDGE_PORT if a local server PID is alive
    // (prevents Rex/SSH/VS Code forwards on 47832 from hijacking World.app).
    if !has_local_server_pid() {
        return None;
    }

    let addr: SocketAddr = format!("127.0.0.1:{BRIDGE_PORT}").parse().ok()?;
    Some(crate::http_pool::Endpoint::Tcp(addr))
}

#[allow(clippy::too_many_arguments)]
fn exchange_target(
    target: &TargetEndpoint,
    pool: &crate::http_pool::HttpPool,
    method: &str,
    path: &str,
    body: Option<&str>,
    connect_timeout: Duration,
    read_timeout: Duration,
    write_timeout: Duration,
) -> Option<crate::http_pool::HttpResponse> {
    match target {
        TargetEndpoint::Local => {
            let endpoint = resolve_bridge_endpoint()?;
            let tok_hdr = token_header_line();
            let host = format!("127.0.0.1:{BRIDGE_PORT}");
            let req = crate::http_pool::format_http11_request(method, path, &host, &tok_hdr, body);
            pool.exchange(&endpoint, req.as_bytes(), connect_timeout, read_timeout, write_timeout).ok()
        }
        TargetEndpoint::Remote { base_url } => {
            if base_url.starts_with("http://") {
                let (addr, host_hdr, full_path) =
                    crate::http_pool::parse_remote_http_target(base_url, path)?;
                let req = crate::http_pool::format_http11_request(method, &full_path, &host_hdr, "", body);
                let ep = crate::http_pool::Endpoint::Tcp(addr);
                pool.exchange(&ep, req.as_bytes(), connect_timeout, read_timeout, write_timeout).ok()
            } else {
                crate::http_pool::curl_exchange(base_url, method, path, body, read_timeout)
            }
        }
    }
}

fn http_request_for(
    target: &TargetEndpoint,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Option<String> {
    let resp = exchange_target(
        target,
        crate::http_pool::shared_bridge_pool(),
        method,
        path,
        body,
        Duration::from_millis(900),
        Duration::from_secs(3),
        Duration::from_secs(2),
    )?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    Some(String::from_utf8_lossy(&resp.body).into_owned())
}

fn http_request(method: &str, path: &str, body: Option<&str>) -> Option<String> {
    let target = active_target();
    http_request_for(&target, method, path, body)
}
