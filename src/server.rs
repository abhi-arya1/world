//! World server: serves over local Unix socket (0600) AND optionally over Tailscale
//! with Rex-style automatic owner-only authentication via tailscaled LocalAPI / Tailscale Serve / userspace node.
use crate::apps;
use crate::config;
use crate::events::{EventBus, event_matches_filter};
use crate::mods;
use crate::platform::{DesktopDriver, Platform};
use crate::sdk;
use crate::tailscale::{self, AuthPolicy, ManagedNode, SelfIdentity, TailscaleMode};
use crate::types::*;
use anyhow::{Context, Result, anyhow, bail, ensure};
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
struct LastView {
    screen: (u16, u16),
    width: u32,
    height: u32,
    scale_x: f32,
    scale_y: f32,
    region: Option<Rect>,
}

#[derive(Debug, Clone, Copy)]
struct CoordMapper {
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

struct ServerState {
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
    bridge_port: u16,
    bridge_token: String,
}

fn hash_ax_snapshot(active: Option<&WindowInfo>, controls: &[ControlInfo]) -> u64 {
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

fn collect_inline_ax(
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

    let res = dispatch(state, method, &path, body_bytes, effective_caller).await;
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
            match dispatch(state.clone(), method, path, body, "local-bridge".into()).await {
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

async fn dispatch(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: String,
) -> Result<Response<RespBody>> {
    let driver = state.driver.clone();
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
            let resp = execute_shell(req, state.display.as_deref()).await?;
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

    Ok(None)
}

fn step_name(s: &Step) -> &'static str {
    match s {
        Step::Click { .. } => "click",
        Step::Move { .. } => "move",
        Step::Drag { .. } => "drag",
        Step::Scroll { .. } => "scroll",
        Step::Key { .. } => "key",
        Step::KeyHold { .. } => "key_hold",
        Step::Type { .. } => "type",
        Step::Paste { .. } => "paste",
        Step::PasteLines { .. } => "paste_lines",
        Step::Open { .. } => "open",
        Step::Focus { .. } => "focus",
        Step::WebFill { .. } => "web_fill",
        Step::WebClick { .. } => "web_click",
        Step::WebWait { .. } => "web_wait",
        Step::Press { .. } => "press",
        Step::AxFill { .. } => "fill",
        Step::Expect { .. } => "expect",
        Step::Sleep { .. } => "sleep",
        Step::Settle { .. } => "settle",
        Step::Wait { .. } => "wait",
    }
}

fn is_input_step(s: &Step) -> bool {
    matches!(
        s,
        Step::Click { .. }
            | Step::Move { .. }
            | Step::Drag { .. }
            | Step::Scroll { .. }
            | Step::Key { .. }
            | Step::KeyHold { .. }
            | Step::Type { .. }
            | Step::Paste { .. }
            | Step::PasteLines { .. }
            | Step::WebFill { .. }
            | Step::WebClick { .. }
            | Step::Press { .. }
            | Step::AxFill { .. }
    )
}

fn check_focus_guard(
    driver: &dyn DesktopDriver,
    expect_window: Option<&str>,
    expect_app: Option<&str>,
) -> Result<()> {
    if expect_window.is_none() && expect_app.is_none() {
        return Ok(());
    }
    let (active, _) = driver.windows()?;
    let Some(a) = active else {
        bail!("focus_changed: no active window");
    };
    if let Some(w) = expect_window {
        let lc = w.to_ascii_lowercase();
        if !a.title.to_ascii_lowercase().contains(&lc) && !a.app.to_ascii_lowercase().contains(&lc) {
            bail!(
                "focus_changed: expected window matching {:?}, got {:?} ({})",
                w,
                a.title,
                a.app
            );
        }
    }
    if let Some(app) = expect_app {
        let lc = app.to_ascii_lowercase();
        if !a.app.to_ascii_lowercase().contains(&lc) {
            bail!(
                "focus_changed: expected app matching {:?}, got {} ({:?})",
                app,
                a.app,
                a.title
            );
        }
    }
    Ok(())
}

fn check_human_yield(driver: &dyn DesktopDriver, threshold_ms: Option<u64>) -> Result<()> {
    let Some(thresh) = threshold_ms else {
        return Ok(());
    };
    if let Some(p) = driver.pointer() {
        if p.buttons_down {
            bail!("human_yielded: mouse button is currently held down");
        }
        if let Some(idle) = p.hid_idle_ms {
            if idle < thresh {
                bail!("human_yielded: human input active ({idle}ms < {thresh}ms threshold)");
            }
        }
    }
    Ok(())
}

fn matches_open_target(win: &WindowInfo, target: &str, app_filter: Option<&str>) -> bool {
    let app_lc = win.app.to_ascii_lowercase();
    if let Some(f) = app_filter {
        return app_lc.contains(&f.to_ascii_lowercase());
    }
    let t = target.trim().to_ascii_lowercase();
    if t.starts_with("http://") || t.starts_with("https://") {
        // Opening a URL targets a browser, never a terminal/editor window whose title happens to mention the site.
        return app_lc.contains("chrome")
            || app_lc.contains("safari")
            || app_lc.contains("firefox")
            || app_lc.contains("arc")
            || app_lc.contains("brave")
            || app_lc.contains("edge")
            || app_lc.contains("helium")
            || app_lc.contains("browser");
    }
    true
}

fn win_matches(w: &WindowInfo, needle_lc: &str, app_lc: Option<&str>) -> bool {
    if let Some(al) = app_lc {
        if !w.app.to_ascii_lowercase().contains(al) {
            return false;
        }
    }
    w.title.to_ascii_lowercase().contains(needle_lc) || w.app.to_ascii_lowercase().contains(needle_lc)
}

fn is_browser_app(app: &str) -> bool {
    let app_lc = app.to_ascii_lowercase();
    app_lc.contains("chrome")
        || app_lc.contains("chromium")
        || app_lc.contains("safari")
        || app_lc.contains("firefox")
        || app_lc.contains("arc")
        || app_lc.contains("brave")
        || app_lc.contains("edge")
        || app_lc.contains("helium")
        || app_lc.contains("vivaldi")
        || app_lc.contains("browser")
}

fn wait_for_window(
    driver: &dyn DesktopDriver,
    needle: &str,
    app_filter: Option<&str>,
    exclude_id: Option<u32>,
    timeout_ms: u64,
) -> Result<String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(50, 30_000));
    let lc = needle.to_ascii_lowercase();
    let app_lc = app_filter.map(|s| s.to_ascii_lowercase());
    while Instant::now() < deadline {
        if let Ok((active, wins)) = driver.windows() {
            if let Some(a) = active {
                if exclude_id != Some(a.id) && win_matches(&a, &lc, app_lc.as_deref()) {
                    return Ok(format!("{} ({})", a.title, a.app));
                }
            }
            if let Some(w) = wins
                .into_iter()
                .find(|w| exclude_id != Some(w.id) && win_matches(w, &lc, app_lc.as_deref()))
            {
                return Ok(format!("{} ({})", w.title, w.app));
            }
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Err(anyhow!("timed out waiting for window matching {needle:?}"))
}

/// Smart post-open window wait:
/// - If wait_q is "__url__" (auto-inferred from wait:true on an http(s) URL), wait until a browser
///   window is active/changed title (or appears) without matching the raw URL string against page title.
/// - If target is an http(s) URL and wait_q looks like a raw URL/host:port, also accept a browser
///   title change so `world open http://127.0.0.1:8765 --wait 127.0.0.1:8765` never spuriously times out.
fn wait_after_open(
    driver: &dyn DesktopDriver,
    target: &str,
    wait_q: &str,
    app_filter: Option<&str>,
    prev_active: Option<&WindowInfo>,
    timeout_ms: u64,
) -> Result<String> {
    let t_lc = target.trim().to_ascii_lowercase();
    let is_http = t_lc.starts_with("http://") || t_lc.starts_with("https://");
    let wait_trimmed = wait_q.trim();
    let is_auto_url = wait_trimmed == "__url__" || (is_http && (wait_trimmed.contains("://") || wait_trimmed.contains("127.0.0.1") || wait_trimmed.contains("localhost")));

    if is_auto_url {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(50, 30_000));
        let prev_title = prev_active.map(|w| w.title.clone());
        let prev_was_browser = prev_active.is_some_and(|w| is_browser_app(&w.app));
        let app_lc = app_filter.map(|s| s.to_ascii_lowercase());
        let mut seen_browser_at: Option<Instant> = None;
        while Instant::now() < deadline {
            if let Ok((active, wins)) = driver.windows() {
                if let Some(a) = active {
                    let app_ok = match &app_lc {
                        Some(al) => a.app.to_ascii_lowercase().contains(al),
                        None => is_browser_app(&a.app),
                    };
                    if app_ok {
                        let title_changed = prev_title.as_deref() != Some(a.title.as_str());
                        if !prev_was_browser || title_changed {
                            // If Chromium exposes CDP, wait for document.readyState === 'complete'
                            // (within remaining timeout, capped at 4s) so heavy SPAs finish mounting.
                            let rem_ms = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                            if crate::platform::cdp::is_chromium_app(&a.app) && rem_ms > 250 {
                                if let Some(port) = crate::platform::cdp::detect_port_for_windows(Some(a.pid), &wins) {
                                    let _ = crate::platform::cdp::wait_page_ready(port, Some(&a.title), rem_ms.min(4_000));
                                }
                            }
                            // Give the page a brief moment to finish first paint
                            std::thread::sleep(Duration::from_millis(200));
                            let title = driver
                                .windows()
                                .ok()
                                .and_then(|(act, _)| act)
                                .map(|w| format!("{} ({})", w.title, w.app))
                                .unwrap_or_else(|| format!("{} ({})", a.title, a.app));
                            return Ok(title);
                        }
                        if seen_browser_at.is_none() {
                            seen_browser_at = Some(Instant::now());
                        } else if seen_browser_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(900)) {
                            // Same-title reload or already on that page
                            return Ok(format!("{} ({})", a.title, a.app));
                        }
                    }
                }
                if seen_browser_at.is_none() {
                    if let Some(w) = wins.into_iter().find(|w| match &app_lc {
                        Some(al) => w.app.to_ascii_lowercase().contains(al),
                        None => is_browser_app(&w.app),
                    }) {
                        if !prev_was_browser || prev_title.as_deref() != Some(w.title.as_str()) {
                            return Ok(format!("{} ({})", w.title, w.app));
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        return Err(anyhow!("timed out waiting for browser window after opening {target:?}"));
    }

    let exclude_id = prev_active
        .filter(|a| !matches_open_target(a, target, app_filter))
        .map(|a| a.id);
    wait_for_window(driver, wait_q, app_filter, exclude_id, timeout_ms)
}

fn expand_tilde(path: &str) -> PathBuf {
    let trimmed = path.trim();
    if trimmed == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

async fn execute_shell(req: ExecRequest, display: Option<&str>) -> Result<ExecResponse> {
    use tokio::io::AsyncWriteExt;
    use tokio::process::Command;

    let t0 = Instant::now();
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| std::path::Path::new(s).is_file())
        .unwrap_or_else(|| "/bin/sh".to_string());

    let mut cmd = Command::new(&shell);
    // Use -c (and login-friendly PATH augmentation) so brew/local tools work out of the box on macOS & Linux
    let existing_path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let extra = format!("{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin");
    let merged_path = if existing_path.is_empty() {
        extra
    } else {
        format!("{existing_path}:{extra}")
    };
    cmd.arg("-c")
        .arg(&req.command)
        .env("PATH", merged_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(not(target_os = "linux"))]
    let _ = display;
    #[cfg(target_os = "linux")]
    {
        let resolved_display = display
            .map(str::to_string)
            .or_else(|| std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()));
        if let Some(d) = resolved_display {
            cmd.env("DISPLAY", d)
                .env_remove("WAYLAND_DISPLAY")
                .env("GDK_BACKEND", "x11")
                .env("QT_QPA_PLATFORM", "xcb")
                .env("GTK_MODULES", "gail:atk-bridge")
                .env("SAL_USE_VCLPLUGIN", "gtk3")
                .env("QT_ACCESSIBILITY", "1")
                .env("ACCESSIBILITY_ENABLED", "1");
        }
    }
    if req.stdin.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    } else {
        cmd.stdin(std::process::Stdio::null());
    }
    if let Some(ref cwd) = req.cwd {
        cmd.current_dir(expand_tilde(cwd));
    } else if !home.is_empty() {
        cmd.current_dir(&home);
    }

    let mut child = cmd.spawn().with_context(|| format!("failed to spawn shell {shell}"))?;
    if let Some(input) = req.stdin {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }
    }

    let timeout = Duration::from_millis(req.timeout_ms.clamp(250, 300_000));
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => {
            let code = out.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            #[cfg(unix)]
            if out.status.code().is_none() {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = out.status.signal() {
                    if !stderr.is_empty() && !stderr.ends_with('\n') {
                        stderr.push('\n');
                    }
                    stderr.push_str(&format!("terminated by signal {sig}"));
                }
            }
            Ok(ExecResponse {
                ok: out.status.success(),
                exit_code: code,
                stdout,
                stderr,
                timed_out: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
            })
        }
        Ok(Err(e)) => Err(e).context("shell process wait failed"),
        Err(_) => Ok(ExecResponse {
            ok: false,
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("command timed out after {}ms", timeout.as_millis()),
            timed_out: true,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        }),
    }
}

fn read_file_b64(path: &str) -> Result<FileReadResponse> {
    let p = expand_tilde(path);
    let meta = std::fs::metadata(&p).with_context(|| format!("cannot stat {}", p.display()))?;
    ensure!(meta.is_file(), "{} is not a regular file", p.display());
    ensure!(
        meta.len() as usize <= MAX_TRANSFER_BYTES,
        "file {} exceeds {} MiB transfer limit",
        p.display(),
        MAX_TRANSFER_BYTES / (1024 * 1024)
    );
    let bytes = std::fs::read(&p).with_context(|| format!("failed to read {}", p.display()))?;
    Ok(FileReadResponse {
        ok: true,
        path: p.display().to_string(),
        size: bytes.len(),
        data_b64: B64.encode(&bytes),
    })
}

fn write_file_b64(req: &FileWriteRequest) -> Result<FileWriteResponse> {
    let p = expand_tilde(&req.path);
    let bytes = B64.decode(&req.data_b64).context("invalid base64 data")?;
    ensure!(
        bytes.len() <= MAX_TRANSFER_BYTES,
        "payload exceeds {} MiB transfer limit",
        MAX_TRANSFER_BYTES / (1024 * 1024)
    );
    if req.mkdirs {
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create dir {}", parent.display()))?;
            }
        }
    }
    std::fs::write(&p, &bytes).with_context(|| format!("failed to write {}", p.display()))?;
    #[cfg(unix)]
    if let Some(m) = req.mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(m));
    }
    Ok(FileWriteResponse {
        ok: true,
        path: p.display().to_string(),
        size: bytes.len(),
    })
}

fn wait_for_ax(driver: &dyn DesktopDriver, needle: &str, timeout_ms: u64) -> Result<ControlInfo> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(50, 30_000));
    while Instant::now() < deadline {
        if let Ok((_, ctrls, _)) = driver.ax_controls(Some(needle), None) {
            if let Some(c) = ctrls.into_iter().find(|c| c.enabled) {
                return Ok(c);
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    Err(anyhow!("timed out waiting for AX control matching {needle:?}"))
}

/// Two-phase visual settle:
/// 1) If `before` is provided (sampled right before the batch ran), wait briefly for pixels to
///    actually change vs `before` (up to `change_wait_ms`) so apps/compositors that take 60-200ms
///    to repaint (LibreOffice Calc, Chrome, Electron) don't trigger a false "quiet" on stale pre-action pixels.
/// 2) Once the display has changed (or the change window expires for no-op inputs), wait until two
///    consecutive 45ms luma samples stabilize (< 0.25 mean diff) or `max_ms` elapses.
fn settle_visual(
    driver: &dyn DesktopDriver,
    max_ms: u64,
    min_initial_ms: u64,
    before: Option<&crate::platform::LumaSample>,
) -> u64 {
    if max_ms == 0 {
        return 0;
    }
    let settle_start = Instant::now();
    let cap = Duration::from_millis(max_ms.min(3000));

    // Phase 1: wait for first visible paint change if we have a pre-action frame.
    let mut saw_change = false;
    let mut prev: Option<crate::platform::LumaSample> = None;
    if let Some(base) = before {
        let change_cap = Duration::from_millis(min_initial_ms.max(240).min(max_ms).min(450));
        // Brief initial floor so XTest/CGEvent reaches the app before the first poll
        std::thread::sleep(Duration::from_millis(35.min(max_ms)));
        while settle_start.elapsed() < change_cap {
            if let Ok(Some(curr)) = driver.sample_luma() {
                if base.diff(&curr) >= 0.30 {
                    saw_change = true;
                    prev = Some(curr);
                    break;
                }
                prev = Some(curr);
            } else {
                break;
            }
            std::thread::sleep(Duration::from_millis(35));
        }
    } else {
        let init_wait = min_initial_ms.min(max_ms);
        if init_wait > 0 {
            std::thread::sleep(Duration::from_millis(init_wait));
        }
    }

    if settle_start.elapsed() >= cap {
        return settle_start.elapsed().as_millis() as u64;
    }

    // Phase 2: once paint started (or if no baseline was supplied), wait for animation/paint to quiet down.
    // If we had a baseline and saw zero change across the whole change window (e.g. clicking an already-focused field),
    // one quick quiet check is enough so we don't burn the entire max_ms budget.
    let required_quiet: u8 = if before.is_some() && !saw_change { 1 } else { 2 };
    let first = match prev {
        Some(p) => Some(p),
        None => driver.sample_luma().ok().flatten(),
    };
    if let Some(mut last) = first {
        let mut quiet = 0u8;
        while settle_start.elapsed() < cap {
            std::thread::sleep(Duration::from_millis(45));
            if let Ok(Some(curr)) = driver.sample_luma() {
                let d = last.diff(&curr);
                last = curr;
                if d < 0.25 {
                    quiet += 1;
                    if quiet >= required_quiet {
                        break;
                    }
                } else {
                    quiet = 0;
                }
            } else {
                break;
            }
        }
    } else {
        std::thread::sleep(Duration::from_millis(max_ms.saturating_sub(min_initial_ms).min(150)));
    }
    settle_start.elapsed().as_millis() as u64
}

fn execute_run(
    driver: &dyn DesktopDriver,
    req: RunRequest,
    last_view: &std::sync::RwLock<Option<LastView>>,
    last_ax_hash: &std::sync::RwLock<Option<u64>>,
) -> Result<RunResponse> {
    let t0 = Instant::now();
    let mut results = Vec::with_capacity(req.steps.len());
    let mut all_ok = true;
    let has_input = req.steps.iter().any(is_input_step);
    let initial_screen = driver.status()?.screen;
    let lv_snapshot = last_view.read().ok().and_then(|g| *g);
    let mapper = CoordMapper::resolve(
        req.coord_space,
        req.coord_width,
        req.coord_height,
        initial_screen,
        lv_snapshot,
    )?;
    let pre_luma = if req.see && has_input && req.settle_ms > 0 {
        driver.sample_luma().ok().flatten()
    } else {
        None
    };
    let mut cdp_session: Option<crate::platform::cdp::CdpWebSession> = None;

    for (index, step) in req.steps.iter().enumerate() {
        let op = step_name(step).to_string();

        let precheck: Result<()> = if is_input_step(step) {
            check_human_yield(driver, req.yield_human_ms)
                .and_then(|()| check_focus_guard(driver, req.expect_window.as_deref(), req.expect_app.as_deref()))
        } else {
            Ok(())
        };

        let outcome: Result<Option<String>> = match precheck {
            Err(e) => Err(e),
            Ok(()) => (|| -> Result<Option<String>> {
                match step {
                Step::Click { x, y, text, id, window, button, clicks, count, gap_ms, modifiers } => {
                    let plain_primary = *button == 1 && *clicks == 1 && *count == 1 && modifiers.is_empty();
                    let resolved: Result<Result<Option<String>, (i32, i32, Option<String>)>> = match (x, y) {
                        (Some(px), Some(py)) => {
                            let (mx, my) = mapper.map_xy(*px, *py);
                            Ok(Err((mx, my, None)))
                        }
                        _ => (|| {
                            let lookup_q = if id.is_some() { None } else { text.as_deref() };
                            let (_, ctrls, _) = driver.ax_controls(lookup_q, *window)?;
                            let matched = if let Some(exact_id) = id.as_deref() {
                                ctrls.into_iter().find(|c| c.id == exact_id)
                            } else if let Some(q) = text.as_deref() {
                                let q_lc = q.to_ascii_lowercase();
                                // Prefer actionable controls (buttons, tabs, links, inputs) over passive static text,
                                // then enabled, exact name match, and on-screen bounds.
                                ctrls
                                    .into_iter()
                                    .filter(|c| c.bounds.is_some() || plain_primary)
                                    .max_by_key(|c| {
                                        let exact = c.name.to_ascii_lowercase() == q_lc;
                                        let is_actionable = !matches!(c.role.as_str(), "static" | "label" | "paragraph" | "heading" | "document web");
                                        let on_screen = c.bounds.is_some_and(|b| {
                                            let cx = b.x + b.w / 2;
                                            let cy = b.y + b.h / 2;
                                            cx >= 0 && cy >= 0 && cx < i32::from(initial_screen.0) && cy < i32::from(initial_screen.1)
                                        });
                                        (is_actionable, c.enabled, exact, on_screen, c.bounds.is_some())
                                    })
                            } else {
                                bail!("click requires either (x, y) or 'text'/'id'");
                            };
                            let ctrl = matched.ok_or_else(|| match (text.as_deref(), id.as_deref()) {
                                (Some(t), Some(i)) => anyhow!("no accessibility control matching text {t:?} or id {i:?}"),
                                (Some(t), None) => anyhow!("no accessibility control matching text {t:?}"),
                                (None, Some(i)) => anyhow!("no accessibility control with id {i:?}"),
                                (None, None) => anyhow!("click requires either (x, y) or 'text'/'id'"),
                            })?;
                            // For plain primary clicks on buttons/checkboxes/menu items/tabs/links/CDP controls,
                            // try native AX press first (which also scrolls off-screen controls into view).
                            let prefer_native_press = plain_primary
                                && (ctrl.id.starts_with("cdp:")
                                    || matches!(
                                        ctrl.role.as_str(),
                                        "button" | "push button" | "toggle button" | "check box" | "checkbox"
                                            | "checkbutton" | "radio button" | "radiobutton" | "menu item"
                                            | "check menu item" | "radio menu item" | "switch"
                                            | "link" | "page tab" | "list item" | "menu"
                                            | "AXButton" | "AXCheckBox" | "AXRadioButton" | "AXMenuItem" | "AXLink" | "AXTab"
                                    ));
                            if prefer_native_press && driver.ax_press(&ctrl.id, *window).unwrap_or(false) {
                                return Ok(Ok(Some(format!("pressed {:?} [{}] ({})", ctrl.name, ctrl.role, ctrl.id))));
                            }
                            let b = ctrl.bounds.ok_or_else(|| {
                                anyhow!("control {:?} ({}) has no screen bounds", ctrl.name, ctrl.id)
                            })?;
                            let cx = b.x + b.w / 2;
                            let cy = b.y + b.h / 2;
                            if cx < 0 || cy < 0 || cx >= i32::from(initial_screen.0) || cy >= i32::from(initial_screen.1) {
                                bail!(
                                    "control {:?} [{}] ({}) is off-screen at ({cx},{cy}); scroll it into view or target an interactive button/input",
                                    ctrl.name, ctrl.role, ctrl.id
                                );
                            }
                            Ok(Err((cx, cy, Some(format!("clicked {:?} [{}] at ({cx},{cy})", ctrl.name, ctrl.role)))))
                        })(),
                    };
                    match resolved? {
                        Ok(note) => Ok(note),
                        Err((tx, ty, target_note)) => {
                            let n = (*count).clamp(1, 50);
                            let mut out = Ok(target_note);
                            for i in 0..n {
                                if let Err(e) = driver.click(tx, ty, *button, *clicks, modifiers) {
                                    out = Err(e);
                                    break;
                                }
                                if i + 1 < n && *gap_ms > 0 {
                                    std::thread::sleep(Duration::from_millis((*gap_ms).min(2000)));
                                }
                            }
                            out
                        }
                    }
                }
                Step::Move { x, y, instant } => {
                    let (mx, my) = mapper.map_xy(*x, *y);
                    driver.move_cursor(mx, my, *instant).map(|()| None)
                }
                Step::Drag { x1, y1, x2, y2, button, ms, count, gap_ms, modifiers } => {
                    let (mx1, my1) = mapper.map_xy(*x1, *y1);
                    let (mx2, my2) = mapper.map_xy(*x2, *y2);
                    let n = (*count).clamp(1, 20);
                    let mut out = Ok(None);
                    for i in 0..n {
                        if let Err(e) = driver.drag(mx1, my1, mx2, my2, *button, *ms, modifiers) {
                            out = Err(e);
                            break;
                        }
                        if i + 1 < n && *gap_ms > 0 {
                            std::thread::sleep(Duration::from_millis((*gap_ms).min(2000)));
                        }
                    }
                    out
                }
                Step::Scroll { x, y, dx, dy, modifiers } => {
                    let (sx, sy) = match (x, y) {
                        (Some(px), Some(py)) => mapper.map_xy(*px, *py),
                        _ => {
                            let (fx, fy) = if let Some(p) = driver.pointer() {
                                (p.x, p.y)
                            } else if let Ok((Some(a), _)) = driver.windows() {
                                (a.bounds.x + a.bounds.w / 2, a.bounds.y + a.bounds.h / 2)
                            } else {
                                let st = driver.status()?;
                                (i32::from(st.screen.0) / 2, i32::from(st.screen.1) / 2)
                            };
                            let mx = x.map(|px| mapper.map_xy(px, 0).0).unwrap_or(fx);
                            let my = y.map(|py| mapper.map_xy(0, py).1).unwrap_or(fy);
                            (mx, my)
                        }
                    };
                    driver.scroll(sx, sy, *dx, *dy, modifiers).map(|()| None)
                }
                Step::Key { combo, count } => driver.key(combo, *count).map(|()| None),
                Step::KeyHold { key, ms } => driver.key_hold(key, *ms).map(|()| None),
                Step::Type { text, enter } => driver.type_text(text, *enter).map(|()| None),
                Step::Paste { text, enter } => driver.paste_text(text, *enter).map(|()| None),
                Step::PasteLines { lines, enter, gap_ms } => {
                    ensure!(!lines.is_empty() && lines.len() <= 64, "paste_lines needs 1..=64 items");
                    let mut out = Ok(Some(format!("pasted {} lines", lines.len())));
                    for (i, line) in lines.iter().enumerate() {
                        if let Err(e) = driver.paste_text(line, *enter) {
                            out = Err(e);
                            break;
                        }
                        if i + 1 < lines.len() && *gap_ms > 0 {
                            std::thread::sleep(Duration::from_millis((*gap_ms).min(2000)));
                        }
                    }
                    out
                }
                Step::Open { target, wait, app, timeout_ms } => {
                    cdp_session = None;
                    let prev_active = driver.windows().ok().and_then(|(a, _)| a);
                    let note = driver.open(target)?;
                    if let Some(w) = wait {
                        let matched = wait_after_open(driver, target, w, app.as_deref(), prev_active.as_ref(), *timeout_ms)?;
                        Ok(Some(format!("{note} (matched {matched:?})")))
                    } else {
                        Ok(Some(note))
                    }
                }
                Step::Focus { id, query } => {
                    cdp_session = None;
                    driver.focus(*id, query.as_deref()).map(|w| {
                        w.map(|info| format!("focused {} [{}] ({})", info.title, info.app, info.id))
                    })
                }
                Step::WebFill { .. } | Step::WebClick { .. } | Step::WebWait { .. } => {
                    driver.windows().and_then(|(active, _)| {
                        let win = active.context("no active browser window")?;
                        let need_new = cdp_session.as_ref().is_none_or(|s| !s.matches_window(&win));
                        if need_new {
                            cdp_session = Some(crate::platform::cdp::CdpWebSession::connect(&win)?);
                        }
                        let res = cdp_session.as_mut().unwrap().run_step(step);
                        if res.is_err() {
                            // Drop cached socket on error so subsequent steps reconnect cleanly
                            cdp_session = None;
                        }
                        res?;
                        Ok(None)
                    })
                }
                Step::Press { id, query, window } => {
                    if let Some(exact_id) = id {
                        let ok = driver.ax_press(exact_id, *window)?;
                        ensure!(ok, "AX control {exact_id} not found");
                        Ok(Some(format!("pressed {exact_id}")))
                    } else if let Some(q) = query {
                        let (_, ctrls, _) = driver.ax_controls(Some(q), *window)?;
                        let q_lc = q.to_ascii_lowercase();
                        let target = ctrls
                            .into_iter()
                            .filter(|c| c.enabled)
                            .max_by_key(|c| (c.name.to_ascii_lowercase() == q_lc, c.bounds.is_some()))
                            .ok_or_else(|| anyhow!("no enabled AX control matching {q:?}"))?;
                        let ok = driver.ax_press(&target.id, *window)?;
                        ensure!(ok, "AXPress failed for {} ({})", target.name, target.id);
                        Ok(Some(format!("pressed {:?} ({})", target.name, target.id)))
                    } else {
                        bail!("press step requires either 'id' or 'query'")
                    }
                }
                Step::AxFill { id, query, text, enter, window } => {
                    let target_id = if let Some(exact_id) = id {
                        exact_id.clone()
                    } else if let Some(q) = query {
                        let (_, ctrls, _) = driver.ax_controls(Some(q), *window)?;
                        let q_lc = q.to_ascii_lowercase();
                        let target = ctrls
                            .into_iter()
                            .filter(|c| c.enabled)
                            .max_by_key(|c| {
                                let is_text = matches!(
                                    c.role.as_str(),
                                    "entry" | "textbox" | "text" | "spin button" | "spinbutton" | "combo box" | "combobox" | "AXTextField" | "AXTextArea"
                                );
                                (is_text, c.name.to_ascii_lowercase() == q_lc, c.bounds.is_some())
                            })
                            .ok_or_else(|| anyhow!("no enabled AX control matching {q:?}"))?;
                        target.id
                    } else {
                        bail!("fill step requires 'selector', 'id', or 'query'")
                    };
                    let note = driver.ax_fill(&target_id, text, *enter, *window)?;
                    Ok(Some(note))
                }
                Step::Expect { window, app } => {
                    check_focus_guard(driver, window.as_deref(), app.as_deref())?;
                    Ok(Some("focus verified".into()))
                }
                Step::Sleep { ms } => {
                    std::thread::sleep(Duration::from_millis((*ms).min(15_000)));
                    Ok(None)
                }
                Step::Settle { max_ms } => {
                    let ms = settle_visual(driver, *max_ms, 120, None);
                    Ok(Some(format!("settled in {ms}ms")))
                }
                Step::Wait { window, app, ax, ms, timeout_ms } => {
                    if let Some(needle) = window {
                        let title = wait_for_window(driver, needle, app.as_deref(), None, *timeout_ms)?;
                        Ok(Some(format!("matched window {title:?}")))
                    } else if let Some(needle) = ax {
                        let ctrl = wait_for_ax(driver, needle, *timeout_ms)?;
                        Ok(Some(format!("matched ax {:?} ({})", ctrl.name, ctrl.id)))
                    } else if let Some(delay) = ms {
                        let d = (*delay).min(15_000);
                        if d > 0 {
                            std::thread::sleep(Duration::from_millis(d));
                        }
                        Ok(Some(format!("waited {d}ms")))
                    } else {
                        let d = (*timeout_ms).min(5_000);
                        std::thread::sleep(Duration::from_millis(d));
                        Ok(Some(format!("waited {d}ms")))
                    }
                }
                }
            })(),
        };

        match outcome {
            Ok(note) => results.push(StepResult { index, op, ok: true, note, error: None }),
            Err(e) => {
                all_ok = false;
                results.push(StepResult { index, op, ok: false, note: None, error: Some(format!("{e:#}")) });
                if !req.continue_on_error {
                    break;
                }
            }
        }
    }

    // Skip post-run visual settle captures when no screenshot is requested or no input was dispatched.
    let effective_settle = if !req.see || !has_input { 0 } else { req.settle_ms };
    let last_was_web_wait = matches!(req.steps.last(), Some(Step::WebWait { .. }));
    let min_initial = if effective_settle == 0 || last_was_web_wait {
        0
    } else {
        240
    };
    let settled_ms = settle_visual(driver, effective_settle, min_initial, pre_luma.as_ref());
    let st = driver.status()?;
    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
    let pointer = driver.pointer();
    let mut capture_err: Option<String> = None;
    let (jpeg_b64, image_format, image_size, scale_x, scale_y) = if req.see {
        match driver.capture(req.max_width, req.quality, req.format, req.region, req.cursor) {
            Ok(c) => {
                if c.region.is_none() {
                    if let Ok(mut lv) = last_view.write() {
                        *lv = Some(LastView {
                            screen: st.screen,
                            width: c.width,
                            height: c.height,
                            scale_x: c.scale_x,
                            scale_y: c.scale_y,
                            region: None,
                        });
                    }
                }
                (
                    Some(B64.encode(&c.bytes)),
                    Some(c.format),
                    Some((c.width, c.height)),
                    Some(c.scale_x),
                    Some(c.scale_y),
                )
            }
            Err(e) => {
                capture_err = Some(format!("post-run capture failed: {e:#}"));
                (None, None, None, None, None)
            }
        }
    } else {
        (None, None, None, None, None)
    };

    let (ax, ax_unchanged, ax_note) = collect_inline_ax(driver, req.ax, req.ax_limit, last_ax_hash);

    let first_err = results.iter().find(|r| !r.ok);
    let failed_step = first_err.map(|r| r.index);
    let error = first_err
        .map(|r| {
            format!(
                "step {} [{}]: {}",
                r.index,
                r.op,
                r.error.as_deref().unwrap_or("unknown error")
            )
        })
        .or(capture_err);
    let final_ok = all_ok && error.is_none();

    Ok(RunResponse {
        ok: final_ok,
        error,
        failed_step,
        steps_done: results.iter().filter(|r| r.ok).count(),
        results,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        settled_ms,
        screen: st.screen,
        active,
        pointer,
        jpeg_b64,
        format: image_format,
        image_size,
        scale_x,
        scale_y,
        ax,
        ax_unchanged,
        ax_note,
    })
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
    if bridge_listener.is_some() {
        eprintln!("  bridge:    http://127.0.0.1:{bridge_port} (mods + HUD, token in ~/.local/state/world/bridge.token)");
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
        let _ = std::fs::remove_file(&sock_path);
        let _ = std::fs::remove_file(&pid_path);
    }
    Ok(())
}

/// Start detached background server (like `rex server start`).
/// If a local server is already running without requested flags (e.g. local-only when
/// `--tailscale` was requested) or on a different binary version, restarts it cleanly.
pub async fn start_background(opts: ServeOptions) -> Result<PathBuf> {
    let sock = opts.socket.unwrap_or_else(config::default_socket_path);
    if !opts.no_prompt && !prompt_disabled_by_env() && prompt_enabled_by_env() {
        clear_tcc_prompt_stamp();
    }
    if sock.exists() {
        if let Ok(st) = crate::client::Client::local().status().await {
            let ts_active = st.tailscale_ip.is_some() || st.tailscale_auth_url.is_some();
            let mode_mismatch = opts.tailscale
                && match opts.tailscale_mode {
                    TailscaleMode::Node => !st.tailscale_mode.as_deref().unwrap_or("").starts_with("node"),
                    TailscaleMode::Serve => st.tailscale_mode.as_deref() != Some("tailnet-serve"),
                    TailscaleMode::Host => st.tailscale_mode.as_deref() != Some("host-tailnet"),
                    TailscaleMode::Auto => false,
                };
            let needs_restart = (opts.tailscale && !ts_active)
                || (!opts.tailscale && ts_active)
                || mode_mismatch
                || (opts.no_exec && st.exec_enabled)
                || (!opts.no_exec && !st.exec_enabled)
                || st.version != env!("CARGO_PKG_VERSION");
            if !needs_restart {
                return Ok(sock);
            }
            let _ = stop_background();
            if sock.exists() {
                let _ = std::fs::remove_file(&sock);
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }
    let exe = std::env::current_exe().context("cannot determine current executable")?;
    let log_path = config::default_log_path();
    if let Some(p) = log_path.parent() {
        config::ensure_private_dir(p)?;
    }
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| format!("cannot open log {}", log_path.display()))?;
    let err_file = log_file.try_clone()?;

    let mut cmd = std::process::Command::new(exe);
    cmd.arg("server").arg("run");
    if opts.tailscale {
        cmd.arg("--tailscale");
        cmd.arg("--port").arg(opts.port.to_string());
        let mode_str = match opts.tailscale_mode {
            TailscaleMode::Auto => "auto",
            TailscaleMode::Host => "host",
            TailscaleMode::Serve => "serve",
            TailscaleMode::Node => "node",
        };
        cmd.arg("--tailscale-mode").arg(mode_str);
        if let Some(ref hn) = opts.tailscale_hostname {
            cmd.arg("--tailscale-hostname").arg(hn);
        }
    }
    if opts.allow_members {
        cmd.arg("--tailscale-allow-members");
    }
    if opts.no_exec {
        cmd.arg("--no-exec");
    }
    if opts.no_prompt {
        cmd.arg("--no-prompt");
    }
    if let Some(ref d) = opts.display {
        cmd.arg("--display").arg(d);
    }
    if let Some(ref k) = opts.tailscale_auth_key {
        cmd.env("WORLD_TS_AUTHKEY", k);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc_setsid();
                Ok(())
            });
        }
    }
    let child = cmd.spawn().context("failed to spawn detached world server")?;
    let expected_pid = child.id();

    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok(st) = crate::client::Client::local().status().await {
            if st.pid == expected_pid {
                return Ok(sock);
            }
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    bail!("world server did not come up in 12s (check {})", log_path.display())
}

#[cfg(unix)]
fn libc_setsid() {
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        let _ = setsid();
    }
}

pub fn stop_background() -> Result<bool> {
    let pid_path = config::default_pid_path();
    let Ok(raw) = std::fs::read_to_string(&pid_path) else {
        return Ok(false);
    };
    let pid: i32 = raw.trim().parse().context("invalid server.pid")?;
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let rc = unsafe { kill(pid, 15) };
        if rc != 0 {
            let _ = std::fs::remove_file(&pid_path);
            return Ok(false);
        }
    }
    for _ in 0..30 {
        if !pid_path.exists() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&pid_path);
    Ok(true)
}

/// Install a native login daemon (launchd LaunchAgent on macOS, systemd --user on Linux).
#[allow(unused_variables)]
pub fn install_service(
    tailscale: bool,
    tailscale_mode: TailscaleMode,
    tailscale_hostname: Option<&str>,
    port: u16,
    allow_members: bool,
    no_exec: bool,
    no_prompt: bool,
) -> Result<String> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let exe_str = exe.display().to_string();
    let mode_str = match tailscale_mode {
        TailscaleMode::Auto => "auto",
        TailscaleMode::Host => "host",
        TailscaleMode::Serve => "serve",
        TailscaleMode::Node => "node",
    };

    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let uid = unsafe { geteuid() };
        ensure!(
            uid != 0,
            "do not run `world server install` with sudo — a macOS LaunchAgent runs in your user GUI session (run `world server install` without sudo)"
        );

        // Stop any detached server first so launchd owns the socket and Tailscale port cleanly.
        let _ = stop_background();
        if !no_prompt && !prompt_disabled_by_env() {
            clear_tcc_prompt_stamp();
        }

        let home = std::env::var("HOME").context("HOME not set")?;
        let agents_dir = PathBuf::from(&home).join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents_dir)?;
        let plist_path = agents_dir.join("dev.world.server.plist");
        let log_path = config::default_log_path();
        if let Some(p) = log_path.parent() {
            config::ensure_private_dir(p)?;
        }
        let mut args = vec![
            format!("        <string>{exe_str}</string>"),
            "        <string>server</string>".to_string(),
            "        <string>run</string>".to_string(),
        ];
        if tailscale {
            args.push("        <string>--tailscale</string>".to_string());
            args.push("        <string>--tailscale-mode</string>".to_string());
            args.push(format!("        <string>{mode_str}</string>"));
            args.push("        <string>--port</string>".to_string());
            args.push(format!("        <string>{port}</string>"));
            if let Some(hn) = tailscale_hostname {
                args.push("        <string>--tailscale-hostname</string>".to_string());
                args.push(format!("        <string>{hn}</string>"));
            }
        }
        if allow_members {
            args.push("        <string>--tailscale-allow-members</string>".to_string());
        }
        if no_exec {
            args.push("        <string>--no-exec</string>".to_string());
        }
        if no_prompt {
            args.push("        <string>--no-prompt</string>".to_string());
        }
        let launch_path = format!(
            "{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/Applications/Tailscale.app/Contents/MacOS:/usr/bin:/bin:/usr/sbin:/sbin"
        );
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
    <key>Label</key>\n\
    <string>dev.world.server</string>\n\
    <key>ProgramArguments</key>\n\
    <array>\n\
{}\n\
    </array>\n\
    <key>EnvironmentVariables</key>\n\
    <dict>\n\
        <key>PATH</key>\n\
        <string>{}</string>\n\
    </dict>\n\
    <key>ProcessType</key>\n\
    <string>Interactive</string>\n\
    <key>RunAtLoad</key>\n\
    <true/>\n\
    <key>KeepAlive</key>\n\
    <true/>\n\
    <key>StandardOutPath</key>\n\
    <string>{}</string>\n\
    <key>StandardErrorPath</key>\n\
    <string>{}</string>\n\
</dict>\n\
</plist>\n",
            args.join("\n"),
            launch_path,
            log_path.display(),
            log_path.display()
        );
        std::fs::write(&plist_path, plist)?;

        let domain = format!("gui/{uid}");
        let service = format!("{domain}/dev.world.server");
        // Quietly clear any prior registration without spamming "Unload failed: 5"
        let _ = std::process::Command::new("launchctl")
            .args(["bootout", &service])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = std::process::Command::new("launchctl")
            .args(["enable", &service])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();

        let out = std::process::Command::new("launchctl")
            .args(["bootstrap", &domain])
            .arg(&plist_path)
            .stdin(std::process::Stdio::null())
            .output()
            .context("failed to run launchctl bootstrap")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            // Fallback: if already bootstrapped (race), kickstart it cleanly
            let ks = std::process::Command::new("launchctl")
                .args(["kickstart", "-k", &service])
                .stdin(std::process::Stdio::null())
                .output();
            let ks_ok = ks.as_ref().map(|o| o.status.success()).unwrap_or(false);
            ensure!(
                ks_ok,
                "launchctl bootstrap {domain} {} failed: {stderr}",
                plist_path.display()
            );
        } else {
            let _ = std::process::Command::new("launchctl")
                .args(["kickstart", "-k", &service])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        Ok(format!("installed and started macOS LaunchAgent {} ({service})", plist_path.display()))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let unit_dir = PathBuf::from(&home).join(".config/systemd/user");
        std::fs::create_dir_all(&unit_dir)?;
        let unit_path = unit_dir.join("world.service");
        let mut flags = String::from("server run");
        if tailscale {
            flags.push_str(&format!(" --tailscale --tailscale-mode {mode_str} --port {port}"));
            if let Some(hn) = tailscale_hostname {
                flags.push_str(&format!(" --tailscale-hostname {hn}"));
            }
        }
        if allow_members {
            flags.push_str(" --tailscale-allow-members");
        }
        if no_exec {
            flags.push_str(" --no-exec");
        }
        let mut env_lines = Vec::new();
        if let Some(d) = std::env::var("DISPLAY").ok().filter(|s| !s.is_empty()) {
            env_lines.push(format!("Environment=DISPLAY={d}"));
        }
        if let Some(xa) = std::env::var("XAUTHORITY").ok().filter(|s| !s.is_empty()) {
            env_lines.push(format!("Environment=XAUTHORITY={xa}"));
        }
        let env_block = if env_lines.is_empty() {
            String::new()
        } else {
            format!("{}\n", env_lines.join("\n"))
        };
        let unit = format!(
            "[Unit]\nDescription=World native desktop control server\nAfter=network-online.target graphical-session.target\nPartOf=graphical-session.target\n\n[Service]\n{env_block}ExecStart={exe_str} {flags}\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=graphical-session.target default.target\n"
        );
        std::fs::write(&unit_path, unit)?;
        let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        let st = std::process::Command::new("systemctl").args(["--user", "enable", "--now", "world.service"]).status()?;
        ensure!(st.success(), "systemctl --user enable --now world.service failed");
        Ok(format!("installed systemd user service {}", unit_path.display()))
    }
}

pub fn uninstall_service() -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let uid = unsafe { geteuid() };
        ensure!(
            uid != 0,
            "do not run `world server uninstall` with sudo — run it as your normal user"
        );
        let home = std::env::var("HOME").context("HOME not set")?;
        let plist_path = PathBuf::from(&home).join("Library/LaunchAgents/dev.world.server.plist");
        let service = format!("gui/{uid}/dev.world.server");
        let _ = std::process::Command::new("launchctl")
            .args(["bootout", &service])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = std::fs::remove_file(&plist_path);
        Ok(format!("removed {}", plist_path.display()))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let unit_path = PathBuf::from(&home).join(".config/systemd/user/world.service");
        let _ = std::process::Command::new("systemctl").args(["--user", "disable", "--now", "world.service"]).status();
        let _ = std::fs::remove_file(&unit_path);
        let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        Ok(format!("removed {}", unit_path.display()))
    }
}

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
