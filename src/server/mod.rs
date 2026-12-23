//! World server: serves over local Unix socket (0600) AND optionally over Tailscale
//! with Rex-style automatic owner-only authentication via tailscaled LocalAPI / Tailscale Serve / userspace node.

mod run_engine;
mod service;

pub use service::{install_service, start_background, stop_background, uninstall_service};
use run_engine::{execute_run, execute_shell, read_file_b64, wait_after_open, write_file_b64};
use crate::apps;
use crate::config;
use crate::events::{EventBus, event_matches_filter};
use crate::mods;
use crate::platform::{DesktopDriver, Platform};
use crate::sdk;
use crate::tailscale::{self, AuthPolicy, ManagedNode, SelfIdentity, TailscaleMode};
use crate::types::*;
use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited, StreamBody};
use hyper::body::Frame;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::Semaphore;
use tokio_stream::wrappers::ReceiverStream;

type RespBody = BoxBody<Bytes, std::convert::Infallible>;

fn full_body(bytes: impl Into<Bytes>) -> RespBody {
    Full::new(bytes.into()).boxed()
}

pub struct ServeOptions {
    pub socket: Option<PathBuf>,
    pub tailscale: bool,
    pub tailscale_mode: TailscaleMode,
    pub tailscale_hostname: Option<String>,
    pub tailscale_auth_key: Option<String>,
    pub port: u16,
    pub allow_members: bool,
    pub no_exec: bool,
    pub no_prompt: bool,
    pub display: Option<String>,
}

fn prompt_disabled_by_env() -> bool {
    std::env::var("WORLD_NO_PROMPT")
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

fn prompt_enabled_by_env() -> bool {
    std::env::var("WORLD_PROMPT_PERMISSIONS")
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

/// Clear the TCC prompt stamp so the next explicit permission check can re-prompt.
pub fn clear_tcc_prompt_stamp() {
    let _ = std::fs::remove_file(config::default_tcc_prompt_stamp_path());
}

/// Never spam macOS TCC prompts on routine server starts/restarts.
/// Only trigger native OS permission dialogs when explicitly opted in via WORLD_PROMPT_PERMISSIONS=1
/// (and not suppressed by --no-prompt / WORLD_NO_PROMPT=1).
fn maybe_prompt_permissions_on_startup(no_prompt: bool) {
    if no_prompt || prompt_disabled_by_env() || !prompt_enabled_by_env() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let stamp = config::default_tcc_prompt_stamp_path();
        if stamp.is_file() {
            return;
        }
        let report = crate::platform::prompt_missing_permissions();
        if report.prompted_screen_recording || report.prompted_accessibility {
            if let Some(p) = stamp.parent() {
                let _ = config::ensure_private_dir(p);
            }
            let _ = std::fs::write(
                &stamp,
                format!(
                    "screen_recording={} accessibility={}\n",
                    report.screen_recording_granted, report.accessibility_granted
                ),
            );
            let mut missing = Vec::new();
            if !report.screen_recording_granted {
                missing.push("Screen Recording");
            }
            if !report.accessibility_granted {
                missing.push("Accessibility");
            }
            if !missing.is_empty() {
                eprintln!(
                    "  permissions: requested macOS {} access (enable world in System Settings -> Privacy & Security)",
                    missing.join(" & ")
                );
            }
        } else {
            let _ = std::fs::remove_file(&stamp);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransportKind {
    LocalUnix,
    TailscaleTcp,
    TailscaleServeUnix,
    LocalBridge,
}

struct TsRuntime {
    self_id: Option<SelfIdentity>,
    mode: Option<String>,
    url: Option<String>,
    auth_url: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct LastView {
    screen: (u16, u16),
    width: u32,
    height: u32,
    scale_x: f32,
    scale_y: f32,
    region: Option<Rect>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CoordMapper {
    scale_x: f32,
    scale_y: f32,
    offset_x: i32,
    offset_y: i32,
}

impl CoordMapper {
    fn identity() -> Self {
        Self { scale_x: 1.0, scale_y: 1.0, offset_x: 0, offset_y: 0 }
    }

    fn resolve(
        coord_space: CoordSpace,
        coord_width: Option<u32>,
        coord_height: Option<u32>,
        screen: (u16, u16),
        last_view: Option<LastView>,
    ) -> Result<Self> {
        let wants_image = coord_space == CoordSpace::Image || coord_width.is_some() || coord_height.is_some();
        if !wants_image {
            return Ok(Self::identity());
        }
        let (sw, sh) = (f32::from(screen.0.max(1)), f32::from(screen.1.max(1)));
        if let (Some(cw), Some(ch)) = (coord_width, coord_height) {
            ensure!(cw > 0 && ch > 0, "coord_width and coord_height must be > 0");
            return Ok(Self {
                scale_x: sw / (cw as f32),
                scale_y: sh / (ch as f32),
                offset_x: 0,
                offset_y: 0,
            });
        }
        if let Some(cw) = coord_width {
            ensure!(cw > 0, "coord_width must be > 0");
            let s = sw / (cw as f32);
            return Ok(Self { scale_x: s, scale_y: s, offset_x: 0, offset_y: 0 });
        }
        if let Some(ch) = coord_height {
            ensure!(ch > 0, "coord_height must be > 0");
            let s = sh / (ch as f32);
            return Ok(Self { scale_x: s, scale_y: s, offset_x: 0, offset_y: 0 });
        }
        if let Some(lv) = last_view {
            if lv.screen == screen && lv.width > 0 && lv.height > 0 {
                let (ox, oy) = lv.region.map(|r| (r.x, r.y)).unwrap_or((0, 0));
                return Ok(Self {
                    scale_x: lv.scale_x,
                    scale_y: lv.scale_y,
                    offset_x: ox,
                    offset_y: oy,
                });
            }
        }
        // Fallback if no prior `see` has been recorded yet: assume default max_width=1024 full-screen capture
        let out_w = (screen.0 as u32).min(1024).max(1);
        let out_h = ((u64::from(screen.1) * u64::from(out_w)) / u64::from(screen.0.max(1))).max(1) as u32;
        Ok(Self {
            scale_x: sw / (out_w as f32),
            scale_y: sh / (out_h as f32),
            offset_x: 0,
            offset_y: 0,
        })
    }

    fn map_xy(&self, x: i32, y: i32) -> (i32, i32) {
        let sx = (x as f32 * self.scale_x).round() as i32 + self.offset_x;
        let sy = (y as f32 * self.scale_y).round() as i32 + self.offset_y;
        (sx, sy)
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct BrowserFetchJob {
    id: String,
    url: String,
    method: String,
    #[serde(default)]
    headers: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_match: Option<String>,
}

struct BrowserFetchHub {
    queue: tokio::sync::Mutex<std::collections::VecDeque<BrowserFetchJob>>,
    waiters: tokio::sync::Mutex<std::collections::HashMap<String, tokio::sync::oneshot::Sender<serde_json::Value>>>,
    notify: tokio::sync::Notify,
}

impl BrowserFetchHub {
    fn new() -> Self {
        Self {
            queue: tokio::sync::Mutex::new(std::collections::VecDeque::new()),
            waiters: tokio::sync::Mutex::new(std::collections::HashMap::new()),
            notify: tokio::sync::Notify::new(),
        }
    }

    async fn enqueue(&self, job: BrowserFetchJob) -> tokio::sync::oneshot::Receiver<serde_json::Value> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut w = self.waiters.lock().await;
            w.insert(job.id.clone(), tx);
        }
        {
            let mut q = self.queue.lock().await;
            q.push_back(job);
        }
        self.notify.notify_waiters();
        rx
    }

    async fn next_job(&self, timeout: Duration) -> Option<BrowserFetchJob> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let mut q = self.queue.lock().await;
                if let Some(job) = q.pop_front() {
                    return Some(job);
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return None;
            }
            let rem = deadline - now;
            let _ = tokio::time::timeout(rem, self.notify.notified()).await;
        }
    }

    async fn complete(&self, id: &str, result: serde_json::Value) -> bool {
        let tx = {
            let mut w = self.waiters.lock().await;
            w.remove(id)
        };
        if let Some(tx) = tx {
            let _ = tx.send(result);
            true
        } else {
            false
        }
    }

    async fn cancel(&self, id: &str) {
        let mut w = self.waiters.lock().await;
        w.remove(id);
    }
}

pub(super) struct ServerState {
    driver: Arc<Platform>,
    exec_lock: Arc<Semaphore>,
    hostname: String,
    ts: std::sync::RwLock<TsRuntime>,
    last_view: Arc<std::sync::RwLock<Option<LastView>>>,
    last_ax_hash: Arc<std::sync::RwLock<Option<u64>>>,
    auth_policy: AuthPolicy,
    exec_enabled: bool,
    display: Option<String>,
    events: Arc<EventBus>,
    browser_fetch: Arc<BrowserFetchHub>,
    displays: Arc<crate::displays::DisplayManager>,
    bridge_port: u16,
    bridge_token: String,
}

pub(super) fn hash_ax_snapshot(active: Option<&WindowInfo>, controls: &[ControlInfo]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(a) = active {
        a.id.hash(&mut h);
        a.title.hash(&mut h);
    }
    controls.len().hash(&mut h);
    for c in controls {
        c.id.hash(&mut h);
        c.role.hash(&mut h);
        c.name.hash(&mut h);
        c.enabled.hash(&mut h);
        c.focused.hash(&mut h);
        c.selector.hash(&mut h);
        if let Some(b) = c.bounds {
            (b.x / 4, b.y / 4, b.w / 4, b.h / 4).hash(&mut h);
        }
    }
    h.finish()
}

pub(super) fn collect_inline_ax(
    driver: &dyn DesktopDriver,
    mode: AxMode,
    limit: Option<usize>,
    last_ax_hash: &std::sync::RwLock<Option<u64>>,
) -> (Option<Vec<ControlInfo>>, Option<bool>, Option<String>) {
    if !mode.is_enabled() {
        return (None, None, None);
    }
    let cap = limit.unwrap_or(80).clamp(1, 500);
    match driver.ax_controls(None, None) {
        Ok((act, mut ctrls, note)) => {
            ctrls.truncate(cap);
            let h = hash_ax_snapshot(act.as_ref(), &ctrls);
            let prev = last_ax_hash.read().ok().and_then(|g| *g);
            if let Ok(mut g) = last_ax_hash.write() {
                *g = Some(h);
            }
            if mode == AxMode::Diff && prev == Some(h) {
                (None, Some(true), None)
            } else if ctrls.is_empty() && mode == AxMode::Diff {
                // Suppress empty inline AX noise when a window exposes no accessibility tree
                (None, None, None)
            } else {
                (Some(ctrls), if mode == AxMode::Diff { Some(false) } else { None }, note)
            }
        }
        Err(e) => (None, None, Some(format!("ax error: {e:#}"))),
    }
}

fn json_resp<T: Serialize>(code: StatusCode, body: &T) -> Response<RespBody> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| br#"{"ok":false,"error":"encode"}"#.to_vec());
    Response::builder()
        .status(code)
        .header("content-type", "application/json")
        .body(full_body(bytes))
        .unwrap()
}

fn err_resp(code: StatusCode, msg: impl Into<String>) -> Response<RespBody> {
    json_resp(code, &ErrorResponse { ok: false, error: msg.into() })
}

pub fn get_hostname() -> String {
    if let Ok(h) = std::fs::read_to_string("/etc/hostname") {
        let t = h.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "localhost".to_string())
}

async fn handle_request(
    state: Arc<ServerState>,
    req: Request<hyper::body::Incoming>,
    caller: String,
    transport: TransportKind,
) -> Result<Response<RespBody>, std::convert::Infallible> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let headers = req.headers().clone();

    if transport == TransportKind::LocalBridge {
        return Ok(handle_bridge_request(state, method, &path, &query, &headers, req.into_body()).await);
    }

    // Handle browser origins on Tailscale Serve: allow same-origin (dashboard served at https://<world-device>.ts.net/)
    // and chrome-extension:// / moz-extension:// origins; block unrelated third-party sites.
    let origin = headers.get("origin").and_then(|v| v.to_str().ok()).map(str::to_string);
    let target_display = headers
        .get(DISPLAY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let host_hdr = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    let is_ext_origin = origin
        .as_deref()
        .map(|o| o.starts_with("chrome-extension://") || o.starts_with("moz-extension://"))
        .unwrap_or(false);
    let is_same_origin = origin
        .as_deref()
        .map(|o| {
            !host_hdr.is_empty()
                && (o.eq_ignore_ascii_case(&format!("https://{host_hdr}"))
                    || o.eq_ignore_ascii_case(&format!("http://{host_hdr}")))
        })
        .unwrap_or(false);
    if headers.contains_key("upgrade") {
        return Ok(err_resp(StatusCode::FORBIDDEN, "upgrade requests rejected"));
    }
    if origin.is_some()
        && !(transport == TransportKind::TailscaleServeUnix && (is_ext_origin || is_same_origin))
    {
        return Ok(err_resp(StatusCode::FORBIDDEN, "cross-origin browser requests rejected"));
    }
    if transport == TransportKind::TailscaleServeUnix && is_ext_origin && method == Method::OPTIONS {
        return Ok(Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header("access-control-allow-origin", origin.as_deref().unwrap_or("*"))
            .header("access-control-allow-headers", "content-type, x-world-native")
            .header("access-control-allow-methods", "GET, POST, OPTIONS")
            .body(full_body(Bytes::new()))
            .unwrap());
    }

    // On Tailscale Serve Unix socket (Rex tailnet-serve:// pattern), authenticate via Tailscale-User-Login header!
    let effective_caller = if transport == TransportKind::TailscaleServeUnix {
        let login = headers
            .get("tailscale-user-login")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(login) = login else {
            return Ok(err_resp(
                StatusCode::FORBIDDEN,
                "missing Tailscale-User-Login identity header (socket accepts only Tailscale Serve traffic)",
            ));
        };
        if state.auth_policy == AuthPolicy::OwnerOnly {
            let owner = state
                .ts
                .read()
                .ok()
                .and_then(|g| g.self_id.as_ref().map(|s| s.login_name.clone()))
                .unwrap_or_default();
            if owner.is_empty() || !login.eq_ignore_ascii_case(&owner) {
                return Ok(err_resp(
                    StatusCode::FORBIDDEN,
                    format!(
                        "Tailscale caller {login} is not the node owner ({owner}); start with --tailscale-allow-members to admit other tailnet users"
                    ),
                ));
            }
        }
        format!("{login} (tailscale-serve)")
    } else {
        // Enforce native client header on direct Tailscale TCP listener (prevents CSRF / DNS rebinding)
        if transport == TransportKind::TailscaleTcp
            && headers.get(NATIVE_HEADER).and_then(|v| v.to_str().ok()) != Some("1")
        {
            return Ok(err_resp(
                StatusCode::BAD_REQUEST,
                "missing x-world-native: 1 header (use the world CLI)",
            ));
        }
        caller
    };

    // World v0.5 Shell, SDK, Static App Assets, and Live SSE Stream (available on Serve + Unix socket)
    if (method == Method::GET || method == Method::HEAD)
        && (path == "/" || path == "/ui" || path == "/app")
    {
        let html = crate::web_ui::render_surface_host_html();
        let body = if method == Method::HEAD { Bytes::new() } else { Bytes::from(html.as_bytes().to_vec()) };
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/html; charset=utf-8")
            .header("cache-control", "no-store")
            .body(full_body(body))
            .unwrap());
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/world.css" {
        let combined = match apps::read_theme_css() {
            Some(user_css) if !user_css.trim().is_empty() => {
                format!("{}\n/* --- user theme.css --- */\n{}\n", sdk::WORLD_CSS, user_css)
            }
            _ => sdk::WORLD_CSS.to_string(),
        };
        let body = if method == Method::HEAD { Bytes::new() } else { Bytes::from(combined.into_bytes()) };
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/css; charset=utf-8")
            .header("cache-control", "no-store")
            .body(full_body(body))
            .unwrap());
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/theme.css" {
        let css = apps::read_theme_css().unwrap_or_default();
        let body = if method == Method::HEAD { Bytes::new() } else { Bytes::from(css.into_bytes()) };
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/css; charset=utf-8")
            .header("cache-control", "no-store")
            .body(full_body(body))
            .unwrap());
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/world.js" {
        let body = if method == Method::HEAD { Bytes::new() } else { Bytes::from(sdk::WORLD_JS.as_bytes().to_vec()) };
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/javascript; charset=utf-8")
            .header("cache-control", "no-store")
            .body(full_body(body))
            .unwrap());
    }
    if method == Method::GET && path == "/events/stream" {
        return Ok(sse_events_response(state.events.clone()));
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/me" {
        return Ok(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "caller": effective_caller,
                "hostname": state.hostname,
                "version": env!("CARGO_PKG_VERSION"),
            }),
        ));
    }

    // Streamable HTTP MCP endpoint at /mcp (authenticated by Tailscale Serve / Unix socket)
    if path == "/mcp" || path == "/mcp/" {
        return Ok(handle_mcp_http(state, method, req.into_body()).await);
    }

    // On Tailscale Serve, expose /bridge/* directly using Tailscale identity (zero bridge token needed!)
    if transport == TransportKind::TailscaleServeUnix && path.starts_with("/bridge/") {
        let resp = handle_bridge_request_authed(state, method, &path, &query, req.into_body()).await;
        return Ok(resp);
    }

    // Bounded body read (2 MiB max) so malformed/huge payloads cannot OOM the daemon
    let body_bytes = match Limited::new(req.into_body(), MAX_BODY_BYTES).collect().await {
        Ok(b) => b.to_bytes(),
        Err(e) => {
            let msg = format!("{e}");
            let code = if msg.contains("length limit") {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            return Ok(err_resp(code, format!("body read failed: {msg}")));
        }
    };

    // Only serialize mutating desktop endpoints; read-only probes (/status, /health, /windows, /see)
    // stay instant even while a 30s Wait/Sleep batch is executing!
    let needs_lock = matches!(
        (&method, path.as_str()),
        (&Method::POST, "/run" | "/focus" | "/open" | "/clipboard")
    );
    let _permit = if needs_lock {
        match state.exec_lock.clone().acquire_owned().await {
            Ok(p) => Some(p),
            Err(_) => return Ok(err_resp(StatusCode::SERVICE_UNAVAILABLE, "server shutting down")),
        }
    } else {
        None
    };

    let res = dispatch(state, method, &path, body_bytes, effective_caller, target_display).await;
    let mut out = match res {
        Ok(r) => r,
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    };
    if transport == TransportKind::TailscaleServeUnix && is_ext_origin {
        if let Some(ref o) = origin {
            if let Ok(v) = hyper::header::HeaderValue::from_str(o) {
                out.headers_mut().insert("access-control-allow-origin", v);
            }
        }
    }
    Ok(out)
}


fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn bridge_resp(code: StatusCode, content_type: &str, body: Vec<u8>) -> Response<RespBody> {
    Response::builder()
        .status(code)
        .header("content-type", content_type)
        .header("access-control-allow-origin", "*")
        .header("access-control-allow-headers", "content-type, x-world-token")
        .header("access-control-allow-methods", "GET, POST, OPTIONS")
        .header("cache-control", "no-store")
        .body(full_body(body))
        .unwrap()
}

fn sse_events_response(bus: Arc<EventBus>) -> Response<RespBody> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Frame<Bytes>, std::convert::Infallible>>(64);
    let mut sub = bus.subscribe();
    tokio::spawn(async move {
        let _ = tx.send(Ok(Frame::data(Bytes::from_static(b": connected

")))).await;
        let mut ping = tokio::time::interval(Duration::from_secs(20));
        loop {
            tokio::select! {
                ev = sub.recv() => {
                    match ev {
                        Ok(record) => {
                            if let Ok(json) = serde_json::to_string(&record) {
                                let chunk = format!("data: {json}

");
                                if tx.send(Ok(Frame::data(Bytes::from(chunk)))).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = ping.tick() => {
                    if tx.send(Ok(Frame::data(Bytes::from_static(b": keepalive

")))).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let stream = ReceiverStream::new(rx);
    let body = StreamBody::new(stream).boxed();
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream; charset=utf-8")
        .header("cache-control", "no-cache")
        .header("connection", "keep-alive")
        .body(body)
        .unwrap()
}

fn bridge_json<T: Serialize>(code: StatusCode, val: &T) -> Response<RespBody> {
    let bytes = serde_json::to_vec(val)
        .unwrap_or_else(|_| br#"{"ok":false,"error":"encode"}"#.to_vec());
    bridge_resp(code, "application/json", bytes)
}

async fn handle_bridge_request(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    query: &str,
    headers: &hyper::HeaderMap,
    body_stream: hyper::body::Incoming,
) -> Response<RespBody> {
    if method == Method::OPTIONS {
        return bridge_resp(StatusCode::NO_CONTENT, "text/plain", Vec::new());
    }

    // Localhost bridge also serves the World v0.5 shell & SDK when opened via 127.0.0.1:47832
    if (method == Method::GET || method == Method::HEAD)
        && (path == "/" || path == "/ui" || path == "/app")
    {
        return bridge_resp(
            StatusCode::OK,
            "text/html; charset=utf-8",
            crate::web_ui::render_surface_host_html().as_bytes().to_vec(),
        );
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/world.css" {
        let combined = match apps::read_theme_css() {
            Some(user_css) if !user_css.trim().is_empty() => {
                format!("{}\n/* --- user theme.css --- */\n{}\n", sdk::WORLD_CSS, user_css)
            }
            _ => sdk::WORLD_CSS.to_string(),
        };
        return bridge_resp(StatusCode::OK, "text/css; charset=utf-8", combined.into_bytes());
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/theme.css" {
        let css = apps::read_theme_css().unwrap_or_default();
        return bridge_resp(StatusCode::OK, "text/css; charset=utf-8", css.into_bytes());
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/world.js" {
        return bridge_resp(StatusCode::OK, "application/javascript; charset=utf-8", sdk::WORLD_JS.as_bytes().to_vec());
    }
    if method == Method::GET && path == "/events/stream" {
        return sse_events_response(state.events.clone());
    }

    // Localhost v0.5 shell + app routes work directly on 127.0.0.1:47832 without tokens
    if path == "/apps"
        || path.starts_with("/apps/")
        || path.starts_with("/state/")
        || path == "/ask"
        || path == "/asks"
        || path.starts_with("/asks/")
        || path == "/webhooks"
        || path.starts_with("/webhooks/")
        || path == "/activities"
        || path.starts_with("/activities/")
        || path == "/approvals"
        || path.starts_with("/approvals/")
        || path == "/captures"
        || path.starts_with("/captures/")
        || path == "/browser/fetch"
        || path == "/browser/jobs/next"
        || path.starts_with("/browser/jobs/")
        || path == "/displays"
        || path.starts_with("/displays/")
        || path == "/widgets"
        || path.starts_with("/widgets/")
        || path == "/notifications"
        || path.starts_with("/notifications/")
        || path == "/push/devices"
        || path.starts_with("/push/devices/")
        || path == "/me"
        || path == "/events/emit"
    {
        let body_bytes = Limited::new(body_stream, MAX_BODY_BYTES)
            .collect()
            .await
            .map(|b| b.to_bytes())
            .unwrap_or_default();
        return match dispatch_v05(state, method, path, body_bytes, "localhost".to_string()).await {
            Ok(Some(r)) => r,
            Ok(None) => bridge_json(StatusCode::NOT_FOUND, &ErrorResponse { ok: false, error: format!("unknown route {path}") }),
            Err(e) => bridge_json(StatusCode::INTERNAL_SERVER_ERROR, &ErrorResponse { ok: false, error: format!("{e:#}") }),
        };
    }

    // Constant-time-ish token check via header or ?token= (required for legacy /bridge/* routes)
    let supplied = headers
        .get(BRIDGE_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .or_else(|| query_param(query, "token"))
        .unwrap_or("");
    if supplied != state.bridge_token {
        return bridge_json(
            StatusCode::UNAUTHORIZED,
            &ErrorResponse { ok: false, error: "invalid or missing x-world-token".into() },
        );
    }

    handle_bridge_request_authed(state, method, path, query, body_stream).await
}

async fn handle_bridge_request_authed(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    query: &str,
    body_stream: hyper::body::Incoming,
) -> Response<RespBody> {
    let body = match Limited::new(body_stream, 2 * 1024 * 1024).collect().await {
        Ok(b) => b.to_bytes(),
        Err(e) => {
            return bridge_json(
                StatusCode::BAD_REQUEST,
                &ErrorResponse { ok: false, error: format!("body error: {e}") },
            );
        }
    };

    match (method.clone(), path) {
        (Method::GET, "/" | "/ui" | "/app") => {
            let html = crate::web_ui::render_surface_host_html();
            bridge_resp(StatusCode::OK, "text/html; charset=utf-8", html.as_bytes().to_vec())
        }
        (Method::GET, "/status" | "/mods")
        | (Method::POST, "/mods/init" | "/mods/toggle" | "/mods/remove" | "/events/poll" | "/events/emit") => {
            match dispatch(state.clone(), method, path, body, "local-bridge".into(), None).await {
                Ok(r) => r,
                Err(e) => bridge_json(StatusCode::INTERNAL_SERVER_ERROR, &ErrorResponse { ok: false, error: format!("{e:#}") }),
            }
        }
        (Method::GET, "/bridge/mods/browser") => {
            let url_filter = query_param(query, "url");
            match mods::browser_bundle(url_filter) {
                Ok((version, bundle)) => bridge_json(
                    StatusCode::OK,
                    &serde_json::json!({ "ok": true, "version": version, "mods": bundle }),
                ),
                Err(e) => bridge_json(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &ErrorResponse { ok: false, error: format!("{e:#}") },
                ),
            }
        }
        (Method::POST, "/bridge/emit") => {
            let req: EventEmitRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => {
                    return bridge_json(
                        StatusCode::BAD_REQUEST,
                        &ErrorResponse { ok: false, error: format!("{e}") },
                    );
                }
            };
            let src = req.source.unwrap_or_else(|| "bridge".to_string());
            let ev = state.events.emit(req.kind.trim(), &src, req.data);
            bridge_json(StatusCode::OK, &EventEmitResponse { ok: true, event: ev })
        }
        (Method::POST, "/bridge/clipboard") => {
            let val: serde_json::Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(e) => {
                    return bridge_json(
                        StatusCode::BAD_REQUEST,
                        &ErrorResponse { ok: false, error: format!("{e}") },
                    );
                }
            };
            let text = val.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let driver = state.driver.clone();
            let res = tokio::task::spawn_blocking(move || driver.clipboard_set(&text)).await;
            match res {
                Ok(Ok(())) => bridge_json(StatusCode::OK, &serde_json::json!({ "ok": true })),
                _ => bridge_json(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &ErrorResponse { ok: false, error: "clipboard write failed".into() },
                ),
            }
        }
        _ => bridge_json(
            StatusCode::NOT_FOUND,
            &ErrorResponse { ok: false, error: format!("unknown bridge route {path}") },
        ),
    }
}

fn is_mcp_http_enabled() -> bool {
    if let Ok(v) = std::env::var("WORLD_MCP_HTTP") {
        let low = v.trim().to_ascii_lowercase();
        if matches!(low.as_str(), "1" | "true" | "yes" | "on") {
            return true;
        }
        if matches!(low.as_str(), "0" | "false" | "no" | "off") {
            return false;
        }
    }
    let path = config::settings_path();
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(b) = val.get("mcp_http_enabled").and_then(|v| v.as_bool()) {
                return b;
            }
        }
    }
    false
}

/// Streamable HTTP MCP handler at `POST /mcp` (also handles `GET /mcp` status/info and `DELETE /mcp`).
/// Gated by `mcp_http_enabled: true` in `~/.world/settings.json` (or `WORLD_MCP_HTTP=1`).
/// Authentication is already enforced by the transport layer (Tailscale Serve owner-only identity or local Unix socket).
async fn handle_mcp_http(
    state: Arc<ServerState>,
    method: Method,
    body_stream: hyper::body::Incoming,
) -> Response<RespBody> {
    if !is_mcp_http_enabled() {
        return json_resp(
            StatusCode::FORBIDDEN,
            &serde_json::json!({
                "ok": false,
                "error": "mcp_http_disabled",
                "hint": "Enable HTTP MCP Endpoint (/mcp) in World.app Settings -> Server -> Tailscale (or set mcp_http_enabled: true in ~/.world/settings.json)."
            }),
        );
    }

    match method {
        Method::GET | Method::HEAD => {
            let body = if method == Method::HEAD {
                Bytes::new()
            } else {
                serde_json::to_vec(&serde_json::json!({
                    "ok": true,
                    "protocol": "mcp-streamable-http",
                    "protocolVersion": "2024-11-05",
                    "server": "world",
                    "version": env!("CARGO_PKG_VERSION"),
                    "hostname": state.hostname,
                    "exec_enabled": state.exec_enabled,
                }))
                .unwrap_or_default()
                .into()
            };
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/json; charset=utf-8")
                .header("cache-control", "no-store")
                .body(full_body(body))
                .unwrap()
        }
        Method::DELETE => Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(full_body(Bytes::new()))
            .unwrap(),
        Method::POST => {
            let body_bytes = match Limited::new(body_stream, MAX_BODY_BYTES).collect().await {
                Ok(b) => b.to_bytes(),
                Err(e) => {
                    return json_resp(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": serde_json::Value::Null,
                            "error": { "code": -32700, "message": format!("body read failed: {e}") }
                        }),
                    );
                }
            };
            let req_val: serde_json::Value = match serde_json::from_slice(&body_bytes) {
                Ok(v) => v,
                Err(e) => {
                    return json_resp(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": serde_json::Value::Null,
                            "error": { "code": -32700, "message": format!("parse error: {e}") }
                        }),
                    );
                }
            };

            let timeout = Duration::from_secs(60);
            let expose_fs = state.exec_enabled;

            if let Some(arr) = req_val.as_array() {
                let mut out = Vec::new();
                for item in arr {
                    if let Some(resp) = crate::mcp::handle_jsonrpc_request(
                        item,
                        None,
                        timeout,
                        false,
                        expose_fs,
                    )
                    .await
                    {
                        out.push(resp);
                    }
                }
                if out.is_empty() {
                    return Response::builder()
                        .status(StatusCode::ACCEPTED)
                        .body(full_body(Bytes::new()))
                        .unwrap();
                }
                return json_resp(StatusCode::OK, &serde_json::Value::Array(out));
            }

            match crate::mcp::handle_jsonrpc_request(
                &req_val,
                None,
                timeout,
                false,
                expose_fs,
            )
            .await
            {
                Some(resp) => json_resp(StatusCode::OK, &resp),
                None => Response::builder()
                    .status(StatusCode::ACCEPTED)
                    .body(full_body(Bytes::new()))
                    .unwrap(),
            }
        }
        _ => Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .header("allow", "POST, GET, DELETE, OPTIONS")
            .body(full_body(Bytes::new()))
            .unwrap(),
    }
}

async fn dispatch(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: String,
    target_display: Option<String>,
) -> Result<Response<RespBody>> {
    let (driver, exec_display_override): (Arc<dyn DesktopDriver>, Option<String>) =
        if let Some(ref disp_id) = target_display {
            let d = match state.displays.driver_for(disp_id) {
                Ok(d) => d,
                Err(e) => return Ok(err_resp(StatusCode::NOT_FOUND, format!("{e:#}"))),
            };
            let dref = state.displays.display_ref_for(disp_id).ok();
            (d, dref)
        } else {
            (state.driver.clone(), state.display.clone())
        };
    match (method, path) {
        (Method::GET, "/status" | "/health") => {
            let (st, active, open_apps, pointer) = tokio::task::spawn_blocking(move || -> Result<_> {
                let st = driver.status()?;
                let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
                let mut open_apps: Vec<String> = Vec::new();
                for w in &wins {
                    if !w.app.is_empty() && !open_apps.iter().any(|a| a == &w.app) {
                        open_apps.push(w.app.clone());
                    }
                }
                let pointer = driver.pointer();
                Ok((st, active, open_apps, pointer))
            })
            .await??;
            let (ts_dns, ts_ip, ts_mode, ts_url, ts_auth_url) = state
                .ts
                .read()
                .map(|g| {
                    (
                        g.self_id.as_ref().map(|s| s.dns_name.clone()),
                        g.self_id.as_ref().map(|s| s.ip.to_string()),
                        g.mode.clone(),
                        g.url.clone(),
                        g.auth_url.clone(),
                    )
                })
                .unwrap_or((None, None, None, None, None));
            let auth_mode = ts_mode.as_ref().map(|_| state.auth_policy.label().to_string());
            Ok(json_resp(
                StatusCode::OK,
                &StatusResponse {
                    ok: true,
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    platform: st.platform.to_string(),
                    hostname: state.hostname.clone(),
                    screen: st.screen,
                    screen_recording: st.screen_recording,
                    accessibility: st.accessibility,
                    exec_enabled: state.exec_enabled,
                    pid: std::process::id(),
                    active,
                    pointer,
                    open_apps,
                    tailscale_dns: ts_dns,
                    tailscale_ip: ts_ip,
                    tailscale_mode: ts_mode,
                    tailscale_url: ts_url,
                    tailscale_auth_url: ts_auth_url,
                    auth_mode,
                    caller: Some(caller),
                },
            ))
        }
        (Method::GET, "/windows") => {
            let hostname = state.hostname.clone();
            let exec_enabled = state.exec_enabled;
            let (st, active, windows, pointer) = tokio::task::spawn_blocking(move || -> Result<_> {
                let st = driver.status()?;
                let (active, windows) = driver.windows()?;
                let pointer = driver.pointer();
                Ok((st, active, windows, pointer))
            })
            .await??;
            Ok(json_resp(
                StatusCode::OK,
                &WindowsResponse {
                    ok: true,
                    screen: st.screen,
                    active,
                    pointer,
                    windows,
                    version: Some(env!("CARGO_PKG_VERSION").to_string()),
                    platform: Some(st.platform.to_string()),
                    hostname: Some(hostname),
                    exec_enabled: Some(exec_enabled),
                    screen_recording: Some(st.screen_recording),
                    accessibility: Some(st.accessibility),
                },
            ))
        }
        (Method::POST, "/see") => {
            let req: SeeRequest = if body.is_empty() {
                SeeRequest {
                    max_width: 1024,
                    quality: 78,
                    format: ImageFormatKind::Jpeg,
                    region: None,
                    windows: false,
                    cursor: false,
                    ax: AxMode::None,
                    ax_limit: None,
                }
            } else {
                serde_json::from_slice(&body).context("invalid SeeRequest JSON")?
            };
            let t0 = Instant::now();
            let last_view = state.last_view.clone();
            let last_ax_hash = state.last_ax_hash.clone();
            let resp = tokio::task::spawn_blocking(move || -> Result<SeeResponse> {
                let st = driver.status()?;
                let cap = driver.capture(req.max_width, req.quality, req.format, req.region, req.cursor)?;
                // Only update LastView for full-screen captures so region crops never silently shift
                // subsequent full-screen image-space clicks.
                if cap.region.is_none() {
                    if let Ok(mut lv) = last_view.write() {
                        *lv = Some(LastView {
                            screen: st.screen,
                            width: cap.width,
                            height: cap.height,
                            scale_x: cap.scale_x,
                            scale_y: cap.scale_y,
                            region: None,
                        });
                    }
                }
                let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
                let pointer = driver.pointer();
                let (ax, ax_unchanged, ax_note) = collect_inline_ax(&*driver, req.ax, req.ax_limit, &last_ax_hash);
                Ok(SeeResponse {
                    ok: true,
                    screen: st.screen,
                    width: cap.width,
                    height: cap.height,
                    scale_x: cap.scale_x,
                    scale_y: cap.scale_y,
                    format: cap.format,
                    region: cap.region,
                    active,
                    pointer,
                    windows: if req.windows { wins } else { Vec::new() },
                    ax,
                    ax_unchanged,
                    ax_note,
                    jpeg_b64: B64.encode(&cap.bytes),
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                })
            })
            .await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/clipboard") => {
            let req: ClipboardRequest = if body.is_empty() {
                ClipboardRequest { text: None }
            } else {
                serde_json::from_slice(&body).context("invalid ClipboardRequest JSON")?
            };
            let resp = tokio::task::spawn_blocking(move || -> Result<ClipboardResponse> {
                let text = match req.text {
                    Some(t) => {
                        driver.clipboard_set(&t)?;
                        t
                    }
                    None => driver.clipboard_get()?,
                };
                let size = text.len();
                Ok(ClipboardResponse { ok: true, text, size })
            })
            .await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/focus") => {
            let req: FocusRequest = serde_json::from_slice(&body).context("invalid FocusRequest")?;
            let (screen, active, pointer) = tokio::task::spawn_blocking(move || -> Result<_> {
                let active = driver.focus(req.id, req.query.as_deref())?;
                let st = driver.status()?;
                let pointer = driver.pointer();
                Ok((st.screen, active, pointer))
            })
            .await??;
            Ok(json_resp(
                StatusCode::OK,
                &WindowsResponse {
                    ok: true,
                    screen,
                    active,
                    pointer,
                    windows: Vec::new(),
                    version: None,
                    platform: None,
                    hostname: None,
                    exec_enabled: None,
                    screen_recording: None,
                    accessibility: None,
                },
            ))
        }
        (Method::POST, "/open") => {
            let req: OpenRequest = serde_json::from_slice(&body).context("invalid OpenRequest")?;
            let resp = tokio::task::spawn_blocking(move || -> Result<serde_json::Value> {
                let prev_active = driver.windows().ok().and_then(|(a, _)| a);
                let note = driver.open(&req.target)?;
                if let Some(ref wait_q) = req.wait {
                    let matched = wait_after_open(&*driver, &req.target, wait_q, req.app.as_deref(), prev_active.as_ref(), req.timeout_ms)?;
                    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                    return Ok(serde_json::json!({
                        "ok": true,
                        "note": format!("{note} (matched {matched:?})"),
                        "matched_window": matched,
                        "active": active,
                    }));
                }
                let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                Ok(serde_json::json!({ "ok": true, "note": note, "active": active }))
            })
            .await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/exec") => {
            if !state.exec_enabled {
                return Ok(err_resp(StatusCode::FORBIDDEN, "shell execution is disabled on this server (--no-exec)"));
            }
            let req: ExecRequest = serde_json::from_slice(&body).context("invalid ExecRequest")?;
            let resp = execute_shell(req, exec_display_override.as_deref()).await?;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/fs/read") => {
            if !state.exec_enabled {
                return Ok(err_resp(StatusCode::FORBIDDEN, "file transfer is disabled on this server (--no-exec)"));
            }
            let req: FileReadRequest = serde_json::from_slice(&body).context("invalid FileReadRequest")?;
            let resp = tokio::task::spawn_blocking(move || read_file_b64(&req.path)).await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/fs/write") => {
            if !state.exec_enabled {
                return Ok(err_resp(StatusCode::FORBIDDEN, "file transfer is disabled on this server (--no-exec)"));
            }
            let req: FileWriteRequest = serde_json::from_slice(&body).context("invalid FileWriteRequest")?;
            let resp = tokio::task::spawn_blocking(move || write_file_b64(&req)).await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/ax") => {
            let req: AxRequest = if body.is_empty() {
                AxRequest {
                    query: None,
                    press: None,
                    window: None,
                    at: None,
                    coord_space: CoordSpace::Screen,
                    coord_width: None,
                    coord_height: None,
                    limit: None,
                    text: false,
                }
            } else {
                serde_json::from_slice(&body).context("invalid AxRequest")?
            };
            let _press_permit = if req.press.is_some() {
                Some(
                    state
                        .exec_lock
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| anyhow!("server shutting down"))?,
                )
            } else {
                None
            };
            let last_view = state.last_view.clone();
            let resp = tokio::task::spawn_blocking(move || -> Result<AxResponse> {
                if let Some(ref pid) = req.press {
                    let pressed = driver.ax_press(pid, req.window)?;
                    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                    return Ok(AxResponse {
                        ok: pressed,
                        active,
                        pressed: Some(pressed),
                        controls: Vec::new(),
                        page_text: None,
                        page_url: None,
                        page_title: None,
                        note: if pressed { None } else { Some(format!("control {pid} not found")) },
                    });
                }
                let (active, mut controls, note) = driver.ax_controls(req.query.as_deref(), req.window)?;
                if let Some((raw_x, raw_y)) = req.at {
                    let st = driver.status()?;
                    let lv = last_view.read().ok().and_then(|g| *g);
                    let mapper = CoordMapper::resolve(req.coord_space, req.coord_width, req.coord_height, st.screen, lv)?;
                    let (px, py) = mapper.map_xy(raw_x, raw_y);
                    // Hit-test: keep controls whose bounds contain (px, py), sorted smallest area first (most specific element first)
                    controls.retain(|c| {
                        c.bounds.is_some_and(|b| {
                            px >= b.x && px <= b.x + b.w && py >= b.y && py <= b.y + b.h
                        })
                    });
                    controls.sort_by_key(|c| {
                        c.bounds
                            .map(|b| i64::from(b.w.max(1)) * i64::from(b.h.max(1)))
                            .unwrap_or(i64::MAX)
                    });
                }
                if let Some(lim) = req.limit {
                    controls.truncate(lim.clamp(1, 500));
                }
                let (mut page_url, mut page_title, mut page_text) = (None, None, None);
                let is_cdp_note = note.as_deref().is_some_and(|n| n.contains("CDP"));
                if req.text || is_cdp_note || active.as_ref().is_some_and(|w| crate::platform::cdp::is_chromium_app(&w.app)) {
                    if let Ok((act, wins)) = driver.windows() {
                        let target = match req.window {
                            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(act),
                            None => act,
                        };
                        if let Some(ref tw) = target {
                            if crate::platform::cdp::is_chromium_app(&tw.app) {
                                if let Some(port) = crate::platform::cdp::detect_port_for_windows(Some(tw.pid), &wins) {
                                    if req.text {
                                        if let Ok((u, t, txt)) = crate::platform::cdp::read_page_text(port, Some(tw), 12_000) {
                                            page_url = (!u.is_empty()).then_some(u);
                                            page_title = (!t.is_empty()).then_some(t);
                                            page_text = Some(txt);
                                        }
                                    } else if let Ok((u, t)) = crate::platform::cdp::read_page_meta(port, Some(tw)) {
                                        page_url = (!u.is_empty()).then_some(u);
                                        page_title = (!t.is_empty()).then_some(t);
                                    }
                                }
                            }
                        }
                    }
                }
                if req.text && page_text.is_none() {
                    if let Ok(Some(txt)) = driver.ax_text(req.window, 12_000) {
                        page_text = Some(txt);
                    }
                }
                Ok(AxResponse {
                    ok: true,
                    active,
                    pressed: None,
                    controls,
                    page_text,
                    page_url,
                    page_title,
                    note,
                })
            })
            .await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/run") => {
            let req: RunRequest = serde_json::from_slice(&body).context("invalid RunRequest")?;
            ensure!(!req.steps.is_empty() && req.steps.len() <= 256, "steps must be 1..=256");
            let last_view = state.last_view.clone();
            let last_ax_hash = state.last_ax_hash.clone();
            let resp = tokio::task::spawn_blocking(move || execute_run(&*driver, req, &last_view, &last_ax_hash)).await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/events/poll") => {
            let req: EventsPollRequest = if body.is_empty() {
                EventsPollRequest::default()
            } else {
                serde_json::from_slice(&body).context("invalid EventsPollRequest")?
            };
            let limit = req.limit.unwrap_or(64).clamp(1, 256);
            let mut rx = state.events.subscribe();
            let mut matched: Vec<WorldEvent> = state
                .events
                .recent(req.since, limit)
                .into_iter()
                .filter(|ev| event_matches_filter(ev, &req.kinds))
                .collect();

            if matched.is_empty() {
                let wait_ms = req.wait_ms.unwrap_or(0).min(25_000);
                if wait_ms > 0 {
                    let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
                    loop {
                        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                        if rem.is_zero() {
                            break;
                        }
                        match tokio::time::timeout(rem, rx.recv()).await {
                            Ok(Ok(ev)) => {
                                if event_matches_filter(&ev, &req.kinds) {
                                    matched.push(ev);
                                    // Drain any immediately queued matching events
                                    while matched.len() < limit {
                                        match rx.try_recv() {
                                            Ok(next) if event_matches_filter(&next, &req.kinds) => matched.push(next),
                                            Ok(_) => continue,
                                            Err(_) => break,
                                        }
                                    }
                                    break;
                                }
                            }
                            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                            _ => break,
                        }
                    }
                }
            }
            let next_seq = matched
                .last()
                .map(|e| e.seq)
                .or(req.since)
                .unwrap_or(0);
            Ok(json_resp(
                StatusCode::OK,
                &EventsPollResponse { ok: true, events: matched, next_seq },
            ))
        }
        (Method::POST, "/events/emit") => {
            let req: EventEmitRequest = serde_json::from_slice(&body).context("invalid EventEmitRequest")?;
            ensure!(!req.kind.trim().is_empty(), "event kind cannot be empty");
            let source = req.source.unwrap_or_else(|| caller.clone());
            let event = state.events.emit(req.kind.trim(), &source, req.data);
            Ok(json_resp(StatusCode::OK, &EventEmitResponse { ok: true, event }))
        }
        (Method::GET, "/mods") => {
            let mods_list = mods::list_mods()?;
            Ok(json_resp(
                StatusCode::OK,
                &ModsListResponse {
                    ok: true,
                    mods_dir: mods::mods_dir().display().to_string(),
                    mods: mods_list,
                    bridge_url: Some(format!("http://127.0.0.1:{}", state.bridge_port)),
                },
            ))
        }
        (Method::POST, "/mods/init") => {
            let req: ModInitRequest = serde_json::from_slice(&body).context("invalid ModInitRequest")?;
            let info = mods::init_mod(
                &req.id,
                req.surface,
                req.name.as_deref(),
                req.urls,
                req.events,
                req.app,
            )?;
            Ok(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "mod": info })))
        }
        (Method::POST, "/mods/toggle") => {
            let req: ModToggleRequest = serde_json::from_slice(&body).context("invalid ModToggleRequest")?;
            let info = mods::set_mod_enabled(&req.id, req.enabled)?;
            Ok(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "mod": info })))
        }
        (Method::POST, "/mods/remove") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid request")?;
            let id = val.get("id").and_then(|v| v.as_str()).context("missing 'id'")?;
            let removed = mods::remove_mod(id)?;
            Ok(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": removed })))
        }
        (m, p) => {
            if let Some(resp) = dispatch_v05(state, m, p, body, caller).await? {
                Ok(resp)
            } else {
                Ok(err_resp(StatusCode::NOT_FOUND, format!("unknown route {p}")))
            }
        }
    }
}

async fn dispatch_v05(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: String,
) -> Result<Option<Response<RespBody>>> {
    match (method.clone(), path) {
        (Method::GET, "/me") => {
            let (ts_dns, ts_ip, ts_mode, ts_url, ts_auth_url) = state
                .ts
                .read()
                .map(|g| {
                    (
                        g.self_id.as_ref().map(|s| s.dns_name.clone()),
                        g.self_id.as_ref().map(|s| s.ip.to_string()),
                        g.mode.clone(),
                        g.url.clone(),
                        g.auth_url.clone(),
                    )
                })
                .unwrap_or((None, None, None, None, None));
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({
                    "ok": true,
                    "pid": std::process::id(),
                    "caller": caller,
                    "hostname": state.hostname,
                    "version": env!("CARGO_PKG_VERSION"),
                    "tailscale_dns": ts_dns,
                    "tailscale_ip": ts_ip,
                    "tailscale_mode": ts_mode,
                    "tailscale_url": ts_url,
                    "tailscale_auth_url": ts_auth_url,
                }),
            )));
        }
        (Method::POST, "/events/emit") => {
            let req: EventEmitRequest = serde_json::from_slice(&body).context("invalid EventEmitRequest")?;
            let src = req.source.unwrap_or_else(|| caller.clone());
            let ev = state.events.emit(req.kind.trim(), &src, req.data);
            return Ok(Some(json_resp(StatusCode::OK, &EventEmitResponse { ok: true, event: ev })));
        }
        (Method::GET, "/apps") => {
            let list = apps::list_apps()?;
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({
                    "ok": true,
                    "apps_dir": apps::apps_dir().display().to_string(),
                    "apps": list,
                }),
            )));
        }
        (Method::POST, "/apps/init") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid request")?;
            let id = val.get("id").and_then(|v| v.as_str()).context("missing 'id'")?;
            let title = val.get("title").and_then(|v| v.as_str());
            let description = val.get("description").and_then(|v| v.as_str());
            let (manifest, dir) = apps::init_app(id, title, description)?;
            state.events.emit("app_reloaded", &caller, serde_json::json!({ "app": manifest.id }));
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "app": manifest, "path": dir.display().to_string() }))));
        }
        (Method::POST, "/apps/fork") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid request")?;
            let from = val.get("from").and_then(|v| v.as_str()).context("missing 'from'")?;
            let to = val.get("to").and_then(|v| v.as_str()).context("missing 'to'")?;
            let title = val.get("title").and_then(|v| v.as_str());
            let (manifest, dir) = apps::fork_app(from, to, title)?;
            state.events.emit("app_reloaded", &caller, serde_json::json!({ "app": manifest.id, "forked_from": from }));
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "app": manifest, "path": dir.display().to_string() }))));
        }
        (Method::POST, "/apps/remove") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid request")?;
            let id = val.get("id").and_then(|v| v.as_str()).context("missing 'id'")?;
            let removed = apps::remove_app(id)?;
            if removed {
                state.events.emit("app_reloaded", &caller, serde_json::json!({ "app": id, "removed": true }));
            }
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": removed }))));
        }
        (Method::POST, "/ask") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid /ask JSON")?;
            let app = val.get("app").and_then(|v| v.as_str()).unwrap_or("world");
            let prompt = val.get("prompt").and_then(|v| v.as_str()).context("missing 'prompt'")?;
            let ctx = val.get("context").cloned().unwrap_or_else(|| serde_json::json!({}));
            let rec = apps::create_ask(Some(app.to_string()), prompt.to_string(), ctx, Some(caller.clone()))?;
            state.events.emit("ask_created", &caller, serde_json::to_value(&rec).unwrap_or_default());
            apps::dispatch_webhooks("ask", serde_json::to_value(&rec).unwrap_or_default());
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "ask": rec }))));
        }
        (Method::GET, "/asks") => {
            let list = apps::list_asks(false, 50)?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "asks": list }))));
        }
        (Method::GET, "/approvals") => {
            let list = apps::list_approvals(false)?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "approvals": list }))));
        }
        (Method::POST, "/approvals") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid approval JSON")?;
            let action = val.get("action").and_then(|v| v.as_str()).context("missing 'action'")?.to_string();
            let app = val.get("app").and_then(|v| v.as_str()).map(|s| s.to_string());
            let detail = val.get("detail").cloned().unwrap_or_else(|| serde_json::json!({}));
            let rec = apps::create_approval(app, action, detail, Some(caller.clone()))?;
            state.events.emit("approval_requested", &caller, serde_json::to_value(&rec).unwrap_or_default());
            apps::dispatch_webhooks("approval", serde_json::to_value(&rec).unwrap_or_default());
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "approval": rec }))));
        }
        (Method::GET, "/captures") => {
            let list = apps::list_api_captures(60)?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "captures": list }))));
        }
        (Method::GET, p) if p.starts_with("/captures/") => {
            let needle = p.trim_start_matches("/captures/").trim_matches('/').to_lowercase();
            let mut list = apps::list_api_captures(100)?;
            list.retain(|c| c.host.to_lowercase().contains(&needle) || c.id.to_lowercase().contains(&needle));
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "captures": list }))));
        }
        (Method::POST, "/captures") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid capture JSON")?;
            let host = val.get("host").and_then(|v| v.as_str()).unwrap_or("unknown").to_string();
            let title = val.get("title").and_then(|v| v.as_str()).map(|s| s.to_string());
            let page_url = val.get("page_url").and_then(|v| v.as_str()).map(|s| s.to_string());
            let merge = val.get("merge").and_then(|v| v.as_bool()).unwrap_or(true);
            let endpoints: Vec<apps::CapturedEndpoint> = val
                .get("endpoints")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let cap = apps::upsert_api_capture(host, title, page_url, endpoints, merge)?;
            state.events.emit("api_captured", &caller, serde_json::json!({
                "id": cap.id,
                "host": cap.host,
                "count": cap.endpoints.len(),
            }));
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "capture": cap }))));
        }
        (Method::POST, "/browser/fetch") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid browser fetch JSON")?;
            let url = val.get("url").and_then(|v| v.as_str()).context("missing 'url'")?.to_string();
            let method_str = val.get("method").and_then(|v| v.as_str()).unwrap_or("GET").to_uppercase();
            let headers: std::collections::BTreeMap<String, String> = val
                .get("headers")
                .and_then(|v| v.as_object())
                .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
                .unwrap_or_default();
            let req_body = val.get("body").map(|v| {
                if let Some(s) = v.as_str() {
                    s.to_string()
                } else {
                    v.to_string()
                }
            });
            let host_match = val.get("host_match").and_then(|v| v.as_str()).map(|s| s.to_string());
            let timeout_ms = val.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(15_000).clamp(1_000, 60_000);
            let job_id = format!(
                "bf-{:x}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let job = BrowserFetchJob {
                id: job_id.clone(),
                url,
                method: method_str,
                headers,
                body: req_body,
                host_match,
            };
            let rx = state.browser_fetch.enqueue(job).await;
            match tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await {
                Ok(Ok(res)) => return Ok(Some(json_resp(StatusCode::OK, &res))),
                _ => {
                    state.browser_fetch.cancel(&job_id).await;
                    return Ok(Some(json_resp(
                        StatusCode::GATEWAY_TIMEOUT,
                        &serde_json::json!({
                            "ok": false,
                            "error": "browser_fetch timed out waiting for Chrome extension (is Chrome open with the World v0.6 extension loaded?)"
                        }),
                    )));
                }
            }
        }
        (Method::GET, "/browser/jobs/next") => {
            let job = state.browser_fetch.next_job(Duration::from_secs(20)).await;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "job": job }))));
        }
        (Method::POST, p) if p.starts_with("/browser/jobs/") && p.ends_with("/reply") => {
            let id = p.trim_start_matches("/browser/jobs/").trim_end_matches("/reply").trim_matches('/');
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid browser job reply JSON")?;
            let matched = state.browser_fetch.complete(id, val).await;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "matched": matched }))));
        }
        (Method::GET, "/webhooks") => {
            let list = apps::list_webhooks()?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "webhooks": list }))));
        }
        (Method::POST, "/webhooks") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid webhook JSON")?;
            let url = val.get("url").and_then(|v| v.as_str()).context("missing 'url'")?;
            let events: Vec<String> = val
                .get("events")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let hook = apps::add_webhook(url, events)?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "webhook": hook }))));
        }
        (Method::GET, "/activities") => {
            let list = apps::list_activities()?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "activities": list }))));
        }
        (Method::POST, "/activities") => {
            let val: serde_json::Value = serde_json::from_slice(&body).context("invalid activity JSON")?;
            let id = val.get("id").and_then(|v| v.as_str()).context("missing 'id'")?;
            let title = val.get("title").and_then(|v| v.as_str()).unwrap_or(id);
            let subtitle = val.get("subtitle").and_then(|v| v.as_str()).map(str::to_string);
            let app = val.get("app").and_then(|v| v.as_str()).map(str::to_string);
            let progress = val.get("progress").and_then(|v| v.as_f64());
            let tone = val.get("tone").and_then(|v| v.as_str()).map(str::to_string);
            let act = apps::upsert_activity(id, title.to_string(), subtitle, app, progress, tone)?;
            state.events.emit("activity_updated", &caller, serde_json::to_value(&act).unwrap_or_default());
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "activity": act }))));
        }
        _ => {}
    }

    // Dynamic prefix routes: /apps/<id>/..., /state/<id>, /asks/<id>/reply, /webhooks/<id>, /activities/<id>
    if let Some(rest) = path.strip_prefix("/state/") {
        let app_id = rest.trim_matches('/');
        if !app_id.is_empty() && !app_id.contains('/') {
            return match method {
                Method::GET => {
                    let val = apps::get_state(app_id)?;
                    Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "app": app_id, "state": val }))))
                }
                Method::PUT | Method::POST => {
                    let val: serde_json::Value = serde_json::from_slice(&body).context("invalid state JSON")?;
                    let saved = apps::set_state(app_id, val)?;
                    state.events.emit("state_changed", &caller, serde_json::json!({ "app": app_id, "state": saved }));
                    Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "app": app_id, "state": saved }))))
                }
                Method::PATCH => {
                    let patch: serde_json::Value = serde_json::from_slice(&body).context("invalid patch JSON")?;
                    let saved = apps::patch_state(app_id, patch)?;
                    state.events.emit("state_changed", &caller, serde_json::json!({ "app": app_id, "state": saved }));
                    Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "app": app_id, "state": saved }))))
                }
                _ => Ok(None),
            };
        }
    }

    if let Some(rest) = path.strip_prefix("/asks/") {
        if let Some(id) = rest.strip_suffix("/reply") {
            if method == Method::POST {
                let val: serde_json::Value = serde_json::from_slice(&body).context("invalid reply JSON")?;
                let reply = val.get("reply").and_then(|v| v.as_str()).context("missing 'reply'")?;
                let rec = apps::reply_ask(id, reply.to_string())?;
                state.events.emit("ask_replied", &caller, serde_json::to_value(&rec).unwrap_or_default());
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "ask": rec }))));
            }
        }
    }

    if let Some(id) = path.strip_prefix("/webhooks/") {
        if method == Method::DELETE && !id.is_empty() && !id.contains('/') {
            let removed = apps::remove_webhook(id)?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": removed }))));
        }
    }

    if let Some(id) = path.strip_prefix("/activities/") {
        if method == Method::DELETE && !id.is_empty() && !id.contains('/') {
            let removed = apps::remove_activity(id)?;
            state.events.emit("activity_updated", &caller, serde_json::json!({ "id": id, "removed": removed }));
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": removed }))));
        }
    }

    if let Some(rest) = path.strip_prefix("/approvals/") {
        let mut parts = rest.splitn(2, '/');
        let apr_id = parts.next().unwrap_or("");
        let sub = parts.next().unwrap_or("");
        if method == Method::POST && (sub == "approve" || sub == "deny") {
            let approved = sub == "approve";
            let note = if body.is_empty() {
                None
            } else {
                serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|v| v.get("note").and_then(|n| n.as_str()).map(|s| s.to_string()))
            };
            let Some(rec) = apps::decide_approval(apr_id, approved, note)? else {
                return Ok(Some(err_resp(StatusCode::NOT_FOUND, format!("approval '{apr_id}' not found"))));
            };
            state.events.emit("approval_decided", &caller, serde_json::to_value(&rec).unwrap_or_default());
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "approval": rec }))));
        }
    }

    if let Some(rest) = path.strip_prefix("/apps/") {
        let mut parts = rest.splitn(2, '/');
        let app_id = parts.next().unwrap_or("");
        let sub = parts.next().unwrap_or("");
        if !app_id.is_empty() {
            if method == Method::POST && sub == "checkpoint" {
                let val: serde_json::Value = if body.is_empty() {
                    serde_json::json!({})
                } else {
                    serde_json::from_slice(&body).unwrap_or_else(|_| serde_json::json!({}))
                };
                let msg = val.get("message").and_then(|v| v.as_str()).unwrap_or("checkpoint");
                let commit = apps::checkpoint_app(app_id, msg)?;
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "commit": commit }))));
            }
            if method == Method::POST && sub == "undo" {
                let summary = apps::undo_app(app_id)?;
                state.events.emit("app_reloaded", &caller, serde_json::json!({ "app": app_id, "undone": true }));
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "summary": summary }))));
            }
            if method == Method::GET && sub == "history" {
                let commits = apps::app_history(app_id, 30)?;
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "commits": commits }))));
            }
            if method == Method::POST && sub == "reveal" {
                let dir = apps::app_dir(app_id)?;
                if !dir.is_dir() {
                    return Ok(Some(err_resp(StatusCode::NOT_FOUND, format!("app '{app_id}' not found"))));
                }
                #[cfg(target_os = "macos")]
                {
                    let _ = std::process::Command::new("open").arg(&dir).spawn();
                }
                #[cfg(target_os = "linux")]
                {
                    let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                }
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({
                    "ok": true,
                    "path": dir.display().to_string(),
                }))));
            }
            if method == Method::GET || method == Method::HEAD {
                let rel = if sub.is_empty() { "index.html" } else { sub };
                let Some((file_path, ct)) = apps::resolve_app_asset(app_id, rel)? else {
                    return Ok(Some(err_resp(StatusCode::NOT_FOUND, format!("app file not found: {rel}"))));
                };
                let raw = std::fs::read(&file_path).with_context(|| format!("failed to read {}", file_path.display()))?;
                let payload = if ct.starts_with("text/html") {
                    let s = String::from_utf8_lossy(&raw);
                    apps::inject_sdk_into_html(app_id, &s).into_bytes()
                } else {
                    raw
                };
                let body_bytes = if method == Method::HEAD { Bytes::new() } else { Bytes::from(payload) };
                return Ok(Some(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", ct)
                        .header("cache-control", "no-store")
                        .body(full_body(body_bytes))
                        .unwrap(),
                ));
            }
        }
    }

    // Isolated Displays (/displays) — offscreen virtual displays + 1-click human PiP takeover
    if method == Method::GET && path == "/displays" {
        let displays = state.displays.list();
        return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "displays": displays }))));
    }
    if method == Method::POST && path == "/displays" {
        crate::telemetry::track_simple("display_create");
        let req: crate::displays::CreateDisplayRequest = if body.is_empty() {
            crate::displays::CreateDisplayRequest { name: None, width: None, height: None }
        } else {
            serde_json::from_slice(&body).context("invalid JSON for POST /displays")?
        };
        let mgr = state.displays.clone();
        let info = tokio::task::spawn_blocking(move || mgr.create(req)).await??;
        state.events.emit("display_created", &caller, serde_json::json!({
            "id": info.id,
            "name": info.name,
            "display_ref": info.display_ref,
            "backend": info.backend,
        }));
        return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "display": info }))));
    }
    if let Some(rest) = path.strip_prefix("/displays/") {
        let (disp_id, sub) = rest.split_once('/').unwrap_or((rest, ""));
        if !disp_id.is_empty() {
            if method == Method::GET && sub.is_empty() {
                return match state.displays.get(disp_id) {
                    Ok(info) => Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "display": info })))),
                    Err(_) => Ok(Some(err_resp(StatusCode::NOT_FOUND, format!("display '{disp_id}' not found")))),
                };
            }
            if method == Method::DELETE && sub.is_empty() {
                return match state.displays.destroy(disp_id) {
                    Ok(info) => {
                        state.events.emit("display_destroyed", &caller, serde_json::json!({ "id": disp_id }));
                        Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": true, "display": info }))))
                    }
                    Err(_) => Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": false })))),
                };
            }
            if method == Method::GET && sub == "frame" {
                let mgr = state.displays.clone();
                let did = disp_id.to_string();
                let img = tokio::task::spawn_blocking(move || mgr.capture_frame(&did, 1280, 72, ImageFormatKind::Jpeg)).await??;
                return Ok(Some(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "image/jpeg")
                        .header("cache-control", "no-store")
                        .header("x-display-width", img.width.to_string())
                        .header("x-display-height", img.height.to_string())
                        .body(full_body(img.bytes))
                        .unwrap(),
                ));
            }
            if method == Method::GET && sub == "frame.rgba" {
                let mgr = state.displays.clone();
                let did = disp_id.to_string();
                let (w, h, rgba) = tokio::task::spawn_blocking(move || mgr.capture_frame_rgba(&did, 960))
                    .await??;
                return Ok(Some(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/octet-stream")
                        .header("cache-control", "no-store")
                        .header("x-display-width", w.to_string())
                        .header("x-display-height", h.to_string())
                        .body(full_body(rgba))
                        .unwrap(),
                ));
            }
            if method == Method::GET && sub == "frame.json" {
                let mgr = state.displays.clone();
                let did = disp_id.to_string();
                let img = tokio::task::spawn_blocking(move || mgr.capture_frame(&did, 1280, 72, ImageFormatKind::Jpeg)).await??;
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD.encode(&img.bytes);
                return Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({
                        "ok": true,
                        "width": img.width,
                        "height": img.height,
                        "format": "jpeg",
                        "image_b64": b64,
                    }),
                )));
            }
            if method == Method::GET && sub == "windows" {
                let mgr = state.displays.clone();
                let did = disp_id.to_string();
                let (focused, windows) = tokio::task::spawn_blocking(move || mgr.windows(&did)).await??;
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "focused": focused, "windows": windows }))));
            }
            if method == Method::POST && sub == "open" {
                let req: crate::displays::DisplayOpenRequest = serde_json::from_slice(&body).context("invalid JSON for POST /displays/:id/open")?;
                let mgr = state.displays.clone();
                let did = disp_id.to_string();
                let res = tokio::task::spawn_blocking(move || mgr.open_in_display(&did, &req.target)).await??;
                return Ok(Some(json_resp(StatusCode::OK, &res)));
            }
            if method == Method::POST && sub == "input" {
                let req: crate::displays::DisplayInputRequest = serde_json::from_slice(&body).context("invalid JSON for POST /displays/:id/input")?;
                let mgr = state.displays.clone();
                let did = disp_id.to_string();
                match tokio::task::spawn_blocking(move || mgr.send_input(&did, req)).await? {
                    Ok(res) => return Ok(Some(json_resp(StatusCode::OK, &res))),
                    Err(e) if e.to_string().contains("human takeover active") => {
                        return Ok(Some(err_resp(StatusCode::LOCKED, e.to_string())));
                    }
                    Err(e) => return Err(e),
                }
            }
            if method == Method::POST && sub == "takeover" {
                let info = state.displays.set_control(disp_id, crate::displays::DisplayControl::Human)?;
                state.events.emit("display_takeover", &caller, serde_json::json!({ "id": disp_id, "control": "human" }));
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "display": info }))));
            }
            if method == Method::POST && sub == "handback" {
                let info = state.displays.set_control(disp_id, crate::displays::DisplayControl::Agent)?;
                state.events.emit("display_handback", &caller, serde_json::json!({ "id": disp_id, "control": "agent" }));
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "display": info }))));
            }
        }
    }

    // APNs push device registration (/push/devices) — paired mobile devices register their APNs token
    if method == Method::GET && path == "/push/devices" {
        let list = crate::widgets::list_push_devices()?;
        return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "devices": list }))));
    }
    if method == Method::POST && path == "/push/devices" {
        let req: crate::widgets::RegisterPushDeviceRequest = serde_json::from_slice(&body)
            .context("invalid JSON for POST /push/devices")?;
        let dev = crate::widgets::register_push_device(req)?;
        return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "device": dev }))));
    }
    if let Some(tok) = path.strip_prefix("/push/devices/") {
        if method == Method::DELETE && !tok.is_empty() {
            let removed = crate::widgets::unregister_push_device(tok)?;
            return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": removed }))));
        }
    }

    // Non-critical notifications (/notifications) — local/widget updates delivered to paired mobile apps
    if method == Method::GET && path == "/notifications" {
        let list = crate::widgets::list_notifications(None, 50)?;
        return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "notifications": list }))));
    }
    if method == Method::POST && path == "/notifications" {
        crate::telemetry::track_simple("notify_send");
        let req: crate::widgets::CreateNotificationRequest = serde_json::from_slice(&body)
            .context("invalid JSON for POST /notifications")?;
        let rec = crate::widgets::push_notification(req)?;
        state.events.emit("notification", &caller, serde_json::json!({
            "id": rec.id,
            "title": rec.title,
            "body": rec.body,
            "widget_id": rec.widget_id,
        }));
        return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "notification": rec }))));
    }

    // Widgets (/widgets) — declarative glanceable cards for iOS WidgetKit & mobile app
    if method == Method::GET && path == "/widgets" {
        let list = crate::widgets::list_widgets()?;
        return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "widgets": list }))));
    }
    if let Some(rest) = path.strip_prefix("/widgets/") {
        let (widget_id, sub) = rest.split_once('/').unwrap_or((rest, ""));
        if !widget_id.is_empty() {
            if method == Method::GET && sub.is_empty() {
                return match crate::widgets::get_widget(widget_id)? {
                    Some(spec) => Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "widget": spec })))),
                    None => Ok(Some(err_resp(StatusCode::NOT_FOUND, format!("widget '{widget_id}' not found")))),
                };
            }
            if (method == Method::PUT || method == Method::POST) && sub.is_empty() {
                let req: crate::widgets::UpsertWidgetRequest = serde_json::from_slice(&body)
                    .context("invalid JSON for PUT /widgets/:id")?;
                let spec = crate::widgets::upsert_widget(widget_id, req)?;
                state.events.emit("widget_updated", &caller, serde_json::json!({ "id": spec.id, "title": spec.title }));
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "widget": spec }))));
            }
            if method == Method::DELETE && sub.is_empty() {
                let removed = crate::widgets::delete_widget(widget_id)?;
                if removed {
                    state.events.emit("widget_removed", &caller, serde_json::json!({ "id": widget_id }));
                }
                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "removed": removed }))));
            }
            if method == Method::POST && sub == "action" {
                let req: crate::widgets::TriggerWidgetActionRequest = serde_json::from_slice(&body)
                    .context("invalid JSON for POST /widgets/:id/action")?;
                let (spec, matched) = match crate::widgets::resolve_widget_action(widget_id, &req) {
                    Ok(pair) => pair,
                    Err(e) if e.to_string().contains("not found") => {
                        return Ok(Some(err_resp(StatusCode::NOT_FOUND, e.to_string())));
                    }
                    Err(e) => return Err(e),
                };

                let merged_payload = req.payload.clone().or_else(|| matched.as_ref().and_then(|a| a.payload.clone()));
                let event_payload = serde_json::json!({
                    "widget_id": spec.id,
                    "widget_title": spec.title,
                    "action_id": req.action_id,
                    "action_label": matched.as_ref().map(|a| a.label.as_str()),
                    "device": req.device,
                    "payload": merged_payload,
                });
                state.events.emit("widget.action", &caller, event_payload.clone());
                apps::dispatch_webhooks("widget.action", event_payload.clone());

                let mut dispatched = serde_json::Map::new();
                if let Some(act) = &matched {
                    if let Some(prompt) = act.ask.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let ask = apps::create_ask(
                            Some(format!("widget:{}", spec.id)),
                            prompt.to_string(),
                            event_payload.clone(),
                            Some(caller.clone()),
                        )?;
                        state.events.emit("ask_created", &caller, serde_json::to_value(&ask).unwrap_or_default());
                        apps::dispatch_webhooks("ask", serde_json::to_value(&ask).unwrap_or_default());
                        dispatched.insert("ask".into(), serde_json::to_value(&ask).unwrap_or_default());
                    }
                    if let Some(target) = act.open.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let driver = state.driver.clone();
                        let t = target.to_string();
                        let open_res = tokio::task::spawn_blocking(move || driver.open(&t)).await?;
                        match open_res {
                            Ok(_) => { dispatched.insert("open".into(), serde_json::json!({ "ok": true, "target": target })); }
                            Err(e) => { dispatched.insert("open".into(), serde_json::json!({ "ok": false, "target": target, "error": format!("{e:#}") })); }
                        }
                    }
                    if let Some(cmd) = act.run.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        if state.exec_enabled {
                            let res = execute_shell(ExecRequest { command: cmd.to_string(), cwd: None, timeout_ms: 15_000, stdin: None }, state.display.as_deref()).await;
                            match res {
                                Ok(r) => { dispatched.insert("run".into(), serde_json::json!({ "ok": r.ok, "exit_code": r.exit_code, "stdout": r.stdout, "stderr": r.stderr })); }
                                Err(e) => { dispatched.insert("run".into(), serde_json::json!({ "ok": false, "error": format!("{e:#}") })); }
                            }
                        } else {
                            dispatched.insert("run".into(), serde_json::json!({ "ok": false, "error": "exec is disabled on this server" }));
                        }
                    }
                }

                return Ok(Some(json_resp(StatusCode::OK, &serde_json::json!({
                    "ok": true,
                    "widget_id": spec.id,
                    "action_id": req.action_id,
                    "matched": matched.is_some(),
                    "dispatched": dispatched,
                }))));
            }
        }
    }

    Ok(None)
}

pub async fn run_foreground(opts: ServeOptions) -> Result<()> {
    let driver = Arc::new(Platform::connect(opts.display.as_deref())?);
    let hostname = get_hostname();
    let auth_policy = if opts.allow_members {
        AuthPolicy::TailnetMembers
    } else {
        AuthPolicy::OwnerOnly
    };

    // Determine effective Tailscale mode when --tailscale is requested:
    // - Auto: if tailscaled binary is available on this machine, launch dedicated world-<devicename> userspace node;
    //         otherwise use the machine's existing Tailscale daemon (zero extra login, works with Mac App Store Tailscale!).
    let effective_ts_mode = if opts.tailscale {
        match opts.tailscale_mode {
            TailscaleMode::Auto => {
                if tailscale::has_dedicated_node_runtime() {
                    TailscaleMode::Node
                } else {
                    TailscaleMode::Host
                }
            }
            explicit => explicit,
        }
    } else {
        TailscaleMode::Host
    };

    let mut ts_self: Option<SelfIdentity> = None;
    let mut ts_mode_label: Option<String> = None;
    let mut ts_url: Option<String> = None;
    let mut ts_auth_url: Option<String> = None;
    let mut managed_node: Option<ManagedNode> = None;
    let mut serve_listener: Option<(UnixListener, PathBuf)> = None;
    let mut tcp_listener: Option<TcpListener> = None;

    if opts.tailscale {
        match effective_ts_mode {
            TailscaleMode::Node => {
                let desired_name = match opts.tailscale_hostname.as_deref() {
                    Some(custom) => tailscale::sanitize_dns_label(custom)?,
                    None => tailscale::default_world_hostname(&hostname),
                };
                let serve_sock = config::runtime_dir().join("serve.sock");
                if let Some(parent) = serve_sock.parent() {
                    config::ensure_private_dir(parent)?;
                }
                if serve_sock.exists() {
                    let _ = std::fs::remove_file(&serve_sock);
                }
                let s_listener = UnixListener::bind(&serve_sock)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&serve_sock, std::fs::Permissions::from_mode(0o600));
                }
                serve_listener = Some((s_listener, serve_sock.clone()));

                let node = tailscale::start_managed_node(
                    &desired_name,
                    &config::state_dir(),
                    &serve_sock,
                    opts.port,
                    opts.tailscale_auth_key.as_deref(),
                    opts.allow_members,
                )
                .await?;
                ts_self = node.identity.clone();
                ts_url = node.serve_url.clone();
                ts_auth_url = node.auth_url.clone();
                ts_mode_label = Some(format!("node ({})", node.hostname));
                managed_node = Some(node);
            }
            TailscaleMode::Serve => {
                let (me, _) = tailscale::status(true)
                    .await
                    .context("Tailscale is required for --tailscale-mode serve")?;
                let serve_sock = config::runtime_dir().join("serve.sock");
                if let Some(parent) = serve_sock.parent() {
                    config::ensure_private_dir(parent)?;
                }
                if serve_sock.exists() {
                    let _ = std::fs::remove_file(&serve_sock);
                }
                let s_listener = UnixListener::bind(&serve_sock)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&serve_sock, std::fs::Permissions::from_mode(0o660));
                }
                let url = tailscale::configure_host_serve(&serve_sock, opts.port).await?;
                serve_listener = Some((s_listener, serve_sock));
                ts_self = Some(me);
                ts_url = Some(url);
                ts_mode_label = Some("tailnet-serve".to_string());
            }
            TailscaleMode::Host | TailscaleMode::Auto => {
                let (me, _) = tailscale::status(true)
                    .await
                    .context("Tailscale is required for --tailscale (start Tailscale and sign in)")?;
                let bind_addr = SocketAddr::new(IpAddr::V4(me.ip), opts.port);
                let l = TcpListener::bind(bind_addr)
                    .await
                    .with_context(|| format!("failed to bind Tailscale listener on {bind_addr}"))?;
                ts_url = Some(format!("tailnet://{}:{}", me.dns_name, opts.port));
                ts_self = Some(me);
                ts_mode_label = Some("host-tailnet".to_string());
                tcp_listener = Some(l);
            }
        }
    }

    let events_bus = EventBus::new();
    let bridge_port: u16 = std::env::var("WORLD_BRIDGE_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_BRIDGE_PORT);
    let bridge_token = config::load_or_create_bridge_token()
        .unwrap_or_else(|_| "world-local-bridge".to_string());

    let state = Arc::new(ServerState {
        driver: driver.clone(),
        exec_lock: Arc::new(Semaphore::new(1)),
        hostname: hostname.clone(),
        ts: std::sync::RwLock::new(TsRuntime {
            self_id: ts_self.clone(),
            mode: ts_mode_label.clone(),
            url: ts_url.clone(),
            auth_url: ts_auth_url.clone(),
        }),
        last_view: Arc::new(std::sync::RwLock::new(None)),
        last_ax_hash: Arc::new(std::sync::RwLock::new(None)),
        auth_policy,
        exec_enabled: !opts.no_exec,
        display: opts.display.clone().or_else(|| std::env::var("DISPLAY").ok().filter(|d| !d.is_empty())),
        events: events_bus.clone(),
        browser_fetch: Arc::new(BrowserFetchHub::new()),
        displays: Arc::new(crate::displays::DisplayManager::new()),
        bridge_port,
        bridge_token,
    });

    // Lazy OS event watcher + deterministic event-mod runner + live apps/state fs watcher
    let event_watcher_task = events_bus.spawn_watcher(driver);
    let _apps_watcher_task = apps::spawn_fs_watcher(events_bus.clone());
    let mod_runner_task = mods::spawn_event_mod_runner(events_bus, state.exec_enabled);

    // Localhost-only browser/HUD bridge (127.0.0.1:47832, gated by 0600 bridge.token)
    let bridge_listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], bridge_port)))
        .await
        .ok();

    // Local Unix domain socket bridge (~/.world/bridge.sock, 0600) for World.app <-> server IPC.
    // Immune to TCP port-forwarding collisions on 127.0.0.1:47832 (e.g. Rex / SSH / VS Code).
    let bridge_sock_path = config::bridge_socket_path();
    if let Some(parent) = bridge_sock_path.parent() {
        let _ = config::ensure_private_dir(parent);
    }
    if bridge_sock_path.exists() {
        let _ = std::fs::remove_file(&bridge_sock_path);
    }
    let bridge_unix_listener = match UnixListener::bind(&bridge_sock_path) {
        Ok(l) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&bridge_sock_path, std::fs::Permissions::from_mode(0o600));
            }
            Some(l)
        }
        Err(e) => {
            tracing::warn!("failed to bind bridge Unix socket {}: {e}", bridge_sock_path.display());
            None
        }
    };

    let login_watcher = if let Some(ref node) = managed_node {
        if node.identity.is_none() {
            let watch_state = state.clone();
            let ts_sock = node.sock_path.clone();
            let status_file = node.status_file.clone();
            let serve_sock = config::runtime_dir().join("serve.sock");
            let port = opts.port;
            Some(tokio::spawn(async move {
                let auth_state = watch_state.clone();
                if let Some((me, url)) = tailscale::complete_managed_node_login(
                    &ts_sock,
                    status_file.as_deref(),
                    &serve_sock,
                    port,
                    move |new_auth| {
                        if let Ok(mut g) = auth_state.ts.write() {
                            g.auth_url = Some(new_auth);
                        }
                    },
                )
                .await
                {
                    eprintln!("  tailscale: signed in & ready -> {url} ({})", me.ip);
                    if let Ok(mut g) = watch_state.ts.write() {
                        g.self_id = Some(me);
                        g.url = Some(url);
                        g.auth_url = None;
                    }
                }
            }))
        } else {
            None
        }
    } else {
        None
    };

    // Write PID file (recording ownership so a retiring server never unlinks a newer server's sockets)
    let my_pid = std::process::id();
    let pid_path = config::default_pid_path();
    if let Some(p) = pid_path.parent() {
        let _ = config::ensure_private_dir(p);
    }
    let _ = std::fs::write(&pid_path, format!("{my_pid}\n"));

    // 1. Local Unix socket listener (0600, owner-only via filesystem permissions)
    let sock_path = opts.socket.unwrap_or_else(config::default_socket_path);
    if let Some(parent) = sock_path.parent() {
        config::ensure_private_dir(parent)?;
    }
    if sock_path.exists() {
        let _ = std::fs::remove_file(&sock_path);
    }
    let unix_listener = UnixListener::bind(&sock_path)
        .with_context(|| format!("failed to bind Unix socket {}", sock_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
    }

    eprintln!("world server v{} listening:", env!("CARGO_PKG_VERSION"));
    eprintln!("  local:     unix://{}", sock_path.display());
    if bridge_unix_listener.is_some() {
        eprintln!("  app-ipc:   unix://{}", bridge_sock_path.display());
    }
    if bridge_listener.is_some() {
        eprintln!("  bridge:    http://127.0.0.1:{bridge_port} (mods + HUD, token in ~/.world/bridge.token)");
    }
    if let Some(ref mode) = ts_mode_label {
        if let Some(ref me) = ts_self {
            let url = ts_url.as_deref().unwrap_or(&me.dns_name);
            eprintln!("  tailscale: {url} [{mode}, auth={}]", auth_policy.label());
        } else if let Some(ref auth_url) = ts_auth_url {
            eprintln!("  tailscale: sign in required [{mode}] -> {auth_url}");
        }
    }

    maybe_prompt_permissions_on_startup(opts.no_prompt);

    if let Ok(st) = state.driver.status() {
        eprintln!(
            "  desktop:   {} {}x{} (screen_recording={}, accessibility={})",
            st.platform, st.screen.0, st.screen.1, st.screen_recording, st.accessibility
        );
    }

    let unix_state = state.clone();
    let unix_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = unix_listener.accept().await else {
                break;
            };
            let st = unix_state.clone();
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let svc = service_fn(move |req| {
                    handle_request(st.clone(), req, "local-unix".to_string(), TransportKind::LocalUnix)
                });
                let _ = http1::Builder::new().serve_connection(io, svc).await;
            });
        }
    });

    let bridge_task = bridge_listener.map(|listener| {
        let bridge_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let st = bridge_state.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| {
                        handle_request(st.clone(), req, "local-bridge".to_string(), TransportKind::LocalBridge)
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        })
    });

    let bridge_unix_task = bridge_unix_listener.map(|listener| {
        let bridge_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let st = bridge_state.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| {
                        handle_request(st.clone(), req, "local-bridge-unix".to_string(), TransportKind::LocalBridge)
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        })
    });

    let serve_sock_to_clean = serve_listener.as_ref().map(|(_, p)| p.clone());
    let serve_task = serve_listener.map(|(listener, _)| {
        let serve_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let st = serve_state.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| {
                        handle_request(
                            st.clone(),
                            req,
                            "tailscale-serve".to_string(),
                            TransportKind::TailscaleServeUnix,
                        )
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        })
    });

    let tcp_task = tcp_listener.map(|listener| {
        let tcp_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer_addr)) = listener.accept().await else {
                    break;
                };
                let st = tcp_state.clone();
                tokio::spawn(async move {
                    let Some(me) = st.ts.read().ok().and_then(|g| g.self_id.clone()) else { return };
                    match tailscale::authorize_peer(peer_addr, &me, st.auth_policy, None).await {
                        Ok(caller) => {
                            let label = format!("{} ({})", caller.login_name, caller.node_name);
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req| {
                                handle_request(st.clone(), req, label.clone(), TransportKind::TailscaleTcp)
                            });
                            let _ = http1::Builder::new().serve_connection(io, svc).await;
                        }
                        Err(e) => {
                            tracing::warn!("rejected tailnet peer {peer_addr}: {e}");
                        }
                    }
                });
            }
        })
    });

    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = sigterm.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }

    unix_task.abort();
    event_watcher_task.abort();
    mod_runner_task.abort();
    if let Some(t) = bridge_task {
        t.abort();
    }
    if let Some(t) = bridge_unix_task {
        t.abort();
    }
    if let Some(t) = login_watcher {
        t.abort();
    }
    if let Some(t) = serve_task {
        t.abort();
    }
    if let Some(t) = tcp_task {
        t.abort();
    }
    drop(managed_node);
    // Only unlink shared sockets & PID file if we are still the active server PID.
    // Prevents an exiting/restarting old server from deleting a newer server's serve.sock (which caused 502s).
    let still_owner = std::fs::read_to_string(&pid_path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .map(|p| p == my_pid)
        .unwrap_or(false);
    if still_owner {
        if let Some(p) = serve_sock_to_clean {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_file(&bridge_sock_path);
        let _ = std::fs::remove_file(&sock_path);
        let _ = std::fs::remove_file(&pid_path);
    }
    Ok(())
}

/// Start detached background server (like `rex server start`).
/// If a local server is already running without requested flags (e.g. local-only when
/// `--tailscale` was requested) or on a different binary version, restarts it cleanly.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coord_mapper_screen_and_image_spaces() {
        // Screen space is identity
        let id = CoordMapper::resolve(CoordSpace::Screen, None, None, (2560, 1920), None).unwrap();
        assert_eq!(id.map_xy(500, 300), (500, 300));

        // Explicit WxH scales directly (2560x1920 / 1024x768 = 2.5x)
        let explicit = CoordMapper::resolve(CoordSpace::Image, Some(1024), Some(768), (2560, 1920), None).unwrap();
        assert_eq!(explicit.map_xy(100, 200), (250, 500));

        // Tracks last_view full-screen capture
        let lv = LastView {
            screen: (1800, 1169),
            width: 1024,
            height: 665,
            scale_x: 1800.0 / 1024.0,
            scale_y: 1169.0 / 665.0,
            region: None,
        };
        let from_lv = CoordMapper::resolve(CoordSpace::Image, None, None, (1800, 1169), Some(lv)).unwrap();
        assert_eq!(from_lv.map_xy(512, 332), (900, 584));

        // Tracks last_view cropped region offset!
        let lv_crop = LastView {
            screen: (2560, 1920),
            width: 800,
            height: 600,
            scale_x: 1.0,
            scale_y: 1.0,
            region: Some(Rect { x: 400, y: 200, w: 800, h: 600 }),
        };
        let from_crop = CoordMapper::resolve(CoordSpace::Image, None, None, (2560, 1920), Some(lv_crop)).unwrap();
        assert_eq!(from_crop.map_xy(50, 75), (450, 275));

        // Fallback before any see call assumes default max_width=1024
        let fb = CoordMapper::resolve(CoordSpace::Image, None, None, (2560, 1920), None).unwrap();
        assert_eq!(fb.map_xy(100, 200), (250, 500));
    }
}
