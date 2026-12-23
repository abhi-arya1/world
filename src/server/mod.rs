//! World server: serves over local Unix socket (0600) AND optionally over Tailscale
//! with Rex-style automatic owner-only authentication via tailscaled LocalAPI / Tailscale Serve / userspace node.

mod activities_routes;
mod apps_routes;
mod bridge;
mod comms;
mod desktop_routes;
mod displays_routes;
mod fs_routes;
mod run_engine;
mod runtime;
mod security;
mod service;
mod web_routes;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, ensure};
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Method, Request, Response, StatusCode};
use serde::Serialize;
use tokio::sync::Semaphore;

use bridge::{handle_bridge_request, handle_bridge_request_authed, handle_mcp_http, sse_events_response};
use fs_routes::BrowserFetchHub;
use security::{
    constant_time_eq, is_allowed_tailscale_extension_origin, is_approval_decision_path,
};

pub use runtime::run_foreground;
pub use service::{install_service, start_background, stop_background, uninstall_service};

use crate::apps;
use crate::config;
use crate::events::EventBus;
use crate::platform::{DesktopDriver, Platform};
use crate::sdk;
use crate::tailscale::{AuthPolicy, SelfIdentity, TailscaleMode};
use crate::types::{
    AxMode, BRIDGE_TOKEN_HEADER, ControlInfo, CoordSpace, DISPLAY_HEADER, ErrorResponse,
    MAX_BODY_BYTES, NATIVE_HEADER, Rect, WindowInfo,
};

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

fn env_truthy(key: &str) -> bool {
    std::env::var(key)
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

/// Clear the TCC prompt stamp so the next explicit permission check can re-prompt.
pub fn clear_tcc_prompt_stamp() {
    let _ = std::fs::remove_file(config::default_tcc_prompt_stamp_path());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransportKind {
    LocalUnix,
    TailscaleTcp,
    TailscaleServeUnix,
    LocalBridge,
    LocalBridgeUnix,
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
        let wants_image =
            coord_space == CoordSpace::Image || coord_width.is_some() || coord_height.is_some();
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
        let out_h =
            ((u64::from(screen.1) * u64::from(out_w)) / u64::from(screen.0.max(1))).max(1) as u32;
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
    recorder: Arc<crate::display_record::DisplayRecorder>,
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
    let bytes = serde_json::to_vec(body)
        .unwrap_or_else(|_| br#"{"ok":false,"error":"encode"}"#.to_vec());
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

    if transport == TransportKind::LocalBridge || transport == TransportKind::LocalBridgeUnix {
        return Ok(handle_bridge_request(
            state,
            transport,
            method,
            &path,
            &query,
            &headers,
            req.into_body(),
        )
        .await);
    }

    // Handle browser origins on Tailscale Serve: allow same-origin (dashboard served at https://<world-device>.ts.net/)
    // and allowlisted chrome-extension:// / moz-extension:// origins; block unrelated third-party sites.
    let origin = headers
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let target_display = headers
        .get(DISPLAY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let host_hdr = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    let is_ext_origin = origin
        .as_deref()
        .map(is_allowed_tailscale_extension_origin)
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
        return Ok(err_resp(
            StatusCode::FORBIDDEN,
            "cross-origin browser requests rejected",
        ));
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
        let body = if method == Method::HEAD {
            Bytes::new()
        } else {
            Bytes::from(html.as_bytes().to_vec())
        };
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
        let body = if method == Method::HEAD {
            Bytes::new()
        } else {
            Bytes::from(combined.into_bytes())
        };
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/css; charset=utf-8")
            .header("cache-control", "no-store")
            .body(full_body(body))
            .unwrap());
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/theme.css" {
        let css = apps::read_theme_css().unwrap_or_default();
        let body = if method == Method::HEAD {
            Bytes::new()
        } else {
            Bytes::from(css.into_bytes())
        };
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/css; charset=utf-8")
            .header("cache-control", "no-store")
            .body(full_body(body))
            .unwrap());
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/world.js" {
        let body = if method == Method::HEAD {
            Bytes::new()
        } else {
            Bytes::from(sdk::WORLD_JS.as_bytes().to_vec())
        };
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
        let resp = handle_bridge_request_authed(
            state,
            method,
            &path,
            &query,
            origin.as_deref(),
            req.into_body(),
        )
        .await;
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
        (&Method::POST, "/run" | "/focus" | "/open" | "/clipboard" | "/web/click" | "/web/fill")
    );
    let _permit = if needs_lock {
        match state.exec_lock.clone().acquire_owned().await {
            Ok(p) => Some(p),
            Err(_) => {
                return Ok(err_resp(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "server shutting down",
                ));
            }
        }
    } else {
        None
    };

    // Non-self-approvable approvals: an untrusted agent talking over the main Unix socket
    // cannot call POST /approvals/:id/approve or /deny unless it presents the bridge token.
    if transport == TransportKind::LocalUnix
        && method == Method::POST
        && is_approval_decision_path(&path)
    {
        let supplied = headers
            .get(BRIDGE_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !constant_time_eq(supplied.as_bytes(), state.bridge_token.as_bytes()) {
            return Ok(err_resp(
                StatusCode::FORBIDDEN,
                "approval decisions require a trusted human surface (World.app, iOS, Tailscale Serve, or valid x-world-token)",
            ));
        }
    }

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

    if let Some(resp) = desktop_routes::dispatch_desktop(
        state.clone(),
        driver.clone(),
        method.clone(),
        path,
        body.clone(),
        caller.clone(),
        target_display.clone(),
    )
    .await?
    {
        return Ok(resp);
    }
    if let Some(resp) = fs_routes::dispatch_fs(
        state.clone(),
        method.clone(),
        path,
        body.clone(),
        exec_display_override,
        target_display.as_deref(),
    )
    .await?
    {
        return Ok(resp);
    }
    if let Some(resp) =
        apps_routes::dispatch_mods(state.clone(), method.clone(), path, body.clone()).await?
    {
        return Ok(resp);
    }
    if let Some(resp) = web_routes::dispatch_web(
        state.clone(),
        driver,
        method.clone(),
        path,
        body.clone(),
        &caller,
        target_display.as_deref(),
    )
    .await?
    {
        return Ok(resp);
    }
    if let Some(resp) = dispatch_v05(state, method, path, body, caller).await? {
        return Ok(resp);
    }
    Ok(err_resp(StatusCode::NOT_FOUND, format!("unknown route {path}")))
}

async fn dispatch_v05(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: String,
) -> Result<Option<Response<RespBody>>> {
    if let Some(resp) =
        apps_routes::dispatch_apps(state.clone(), method.clone(), path, body.clone(), &caller)
            .await?
    {
        return Ok(Some(resp));
    }
    if let Some(resp) =
        web_routes::dispatch_browser_fetch(state.clone(), method.clone(), path, body.clone())
            .await?
    {
        return Ok(Some(resp));
    }
    if let Some(resp) = displays_routes::dispatch_displays(
        state.clone(),
        method.clone(),
        path,
        body.clone(),
        &caller,
    )
    .await?
    {
        return Ok(Some(resp));
    }
    if let Some(resp) = activities_routes::dispatch_activities(
        state.clone(),
        method.clone(),
        path,
        body.clone(),
        &caller,
    )
    .await?
    {
        return Ok(Some(resp));
    }
    if let Some(resp) = comms::dispatch_comms(state, method, path, body, &caller).await? {
        return Ok(Some(resp));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coord_mapper_screen_and_image_spaces() {
        // Screen space is identity
        let id =
            CoordMapper::resolve(CoordSpace::Screen, None, None, (2560, 1920), None).unwrap();
        assert_eq!(id.map_xy(500, 300), (500, 300));

        // Explicit WxH scales directly (2560x1920 / 1024x768 = 2.5x)
        let explicit =
            CoordMapper::resolve(CoordSpace::Image, Some(1024), Some(768), (2560, 1920), None)
                .unwrap();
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
        let from_lv =
            CoordMapper::resolve(CoordSpace::Image, None, None, (1800, 1169), Some(lv)).unwrap();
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
        let from_crop =
            CoordMapper::resolve(CoordSpace::Image, None, None, (2560, 1920), Some(lv_crop))
                .unwrap();
        assert_eq!(from_crop.map_xy(50, 75), (450, 275));

        // Fallback before any see call assumes default max_width=1024
        let fb =
            CoordMapper::resolve(CoordSpace::Image, None, None, (2560, 1920), None).unwrap();
        assert_eq!(fb.map_xy(100, 200), (250, 500));
    }
}
