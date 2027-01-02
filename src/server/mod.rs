//! World server: serves over local Unix socket (0600) AND optionally over Tailscale
//! with automatic owner-only authentication via tailscaled LocalAPI / Tailscale Serve / userspace node.

mod desktop_routes;
mod display_viewer;
mod displays_routes;
mod fs_routes;
mod run_engine;
mod runtime;
pub(crate) mod service;
pub(crate) mod tar_stream;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, ensure};
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Method, Request, Response, StatusCode};
use serde::Serialize;
use tokio::sync::Semaphore;

pub use runtime::run_foreground;
pub use service::{
    install_service, restart_background, start_background, start_or_resume_local, stop_background,
    uninstall_service,
};

use crate::config;
use crate::platform::{DesktopDriver, Platform};
use crate::tailscale::{AuthPolicy, SelfIdentity, TailscaleMode};
use crate::types::{
    AxMode, ControlInfo, CoordSpace, DISPLAY_HEADER, ErrorResponse, MAX_BODY_BYTES, NATIVE_HEADER,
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
}

struct TsRuntime {
    self_id: Option<SelfIdentity>,
    mode: Option<String>,
    url: Option<String>,
    auth_url: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CoordMapper {
    scale_x: f32,
    scale_y: f32,
}

impl CoordMapper {
    fn identity() -> Self {
        Self { scale_x: 1.0, scale_y: 1.0 }
    }

    fn resolve(
        coord_space: CoordSpace,
        coord_width: Option<u32>,
        coord_height: Option<u32>,
        screen: (u16, u16),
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
            });
        }
        if let Some(cw) = coord_width {
            ensure!(cw > 0, "coord_width must be > 0");
            let s = sw / (cw as f32);
            return Ok(Self { scale_x: s, scale_y: s });
        }
        if let Some(ch) = coord_height {
            ensure!(ch > 0, "coord_height must be > 0");
            let s = sh / (ch as f32);
            return Ok(Self { scale_x: s, scale_y: s });
        }
        // Explicit deterministic default when coord_space=image is passed without dimensions:
        // scale from standard max_width=1024 full-screen image space.
        let out_w = (screen.0 as u32).clamp(1, 1024);
        let out_h =
            ((u64::from(screen.1) * u64::from(out_w)) / u64::from(screen.0.max(1))).max(1) as u32;
        Ok(Self {
            scale_x: sw / (out_w as f32),
            scale_y: sh / (out_h as f32),
        })
    }

    fn map_xy(&self, x: i32, y: i32) -> (i32, i32) {
        let sx = (x as f32 * self.scale_x).round() as i32;
        let sy = (y as f32 * self.scale_y).round() as i32;
        (sx, sy)
    }
}

pub(super) struct ServerState {
    driver: Arc<Platform>,
    exec_lock: Arc<Semaphore>,
    hostname: String,
    ts: std::sync::RwLock<TsRuntime>,
    auth_policy: AuthPolicy,
    exec_enabled: bool,
    display: Option<String>,
    displays: Arc<crate::displays::DisplayManager>,
    recorder: Arc<crate::display_record::DisplayRecorder>,
}

pub(super) fn collect_inline_ax(
    driver: &dyn DesktopDriver,
    mode: AxMode,
    limit: Option<usize>,
) -> (Option<Vec<ControlInfo>>, Option<String>) {
    if !mode.is_enabled() {
        return (None, None);
    }
    let cap = limit.unwrap_or(80).clamp(1, 500);
    match driver.ax_controls(None, None) {
        Ok((_, mut ctrls, note)) => {
            ctrls.truncate(cap);
            (Some(ctrls), note)
        }
        Err(e) => (None, Some(format!("ax error: {e:#}"))),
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

/// Allow browser `Origin` headers only when they match this server's own Tailscale URL
/// (or the verified forwarded Host on the Tailscale Serve socket), blocking cross-site CSRF.
fn is_same_origin_request(
    origin: &str,
    headers: &hyper::HeaderMap,
    state: &ServerState,
) -> bool {
    let origin = origin.trim().trim_end_matches('/');
    if origin.is_empty() {
        return false;
    }
    if let Ok(g) = state.ts.read()
        && let Some(ref url) = g.url
        && origin.eq_ignore_ascii_case(url.trim_end_matches('/'))
    {
        return true;
    }
    let forwarded_host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get("host"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.eq_ignore_ascii_case("world.local"));
    let Some(host) = forwarded_host else {
        return false;
    };
    let origin_host = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"));
    origin_host.is_some_and(|oh| oh.eq_ignore_ascii_case(host))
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

    if headers.contains_key("upgrade") {
        return Ok(err_resp(StatusCode::FORBIDDEN, "upgrade requests rejected"));
    }
    if let Some(origin) = headers.get("origin").and_then(|v| v.to_str().ok()) {
        let allowed = transport == TransportKind::TailscaleServeUnix
            && is_same_origin_request(origin, &headers, &state);
        if !allowed {
            return Ok(err_resp(
                StatusCode::FORBIDDEN,
                "cross-origin browser requests rejected",
            ));
        }
    }

    let target_display = headers
        .get(DISPLAY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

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

    // Streaming binary file & tar directory routes bypass MAX_BODY_BYTES buffering completely (O(64 KiB) RAM).
    if path == "/fs/raw" || path == "/fs/tar" {
        if !state.exec_enabled {
            return Ok(err_resp(
                StatusCode::FORBIDDEN,
                "file transfer is disabled on this server (--no-exec)",
            ));
        }
        let res = match (path.as_str(), method) {
            ("/fs/raw", Method::GET) => fs_routes::stream_fs_read(&query).await,
            ("/fs/raw", Method::PUT) => fs_routes::stream_fs_write(&query, req.into_body()).await,
            ("/fs/tar", Method::GET) => tar_stream::stream_fs_tar_read(&query).await,
            ("/fs/tar", Method::PUT) => tar_stream::stream_fs_tar_write(&query, req.into_body()).await,
            _ => Ok(err_resp(
                StatusCode::METHOD_NOT_ALLOWED,
                "use GET or PUT on /fs/raw or /fs/tar",
            )),
        };
        return Ok(match res {
            Ok(r) => r,
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
        });
    }

    let body = match Limited::new(req.into_body(), MAX_BODY_BYTES).collect().await {
        Ok(b) => b.to_bytes(),
        Err(e) => {
            return Ok(err_resp(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("request body error: {e}"),
            ));
        }
    };

    let accept = headers
        .get("accept")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let res = dispatch(
        state,
        method,
        &path,
        &query,
        accept.as_deref(),
        body,
        effective_caller,
        target_display,
        transport == TransportKind::LocalUnix,
    )
    .await;
    Ok(match res {
        Ok(r) => r,
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    })
}

#[allow(clippy::too_many_arguments)]
async fn dispatch(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    query: &str,
    accept: Option<&str>,
    body: Bytes,
    caller: String,
    target_display: Option<String>,
    is_local_unix: bool,
) -> Result<Response<RespBody>> {
    // 1. Virtual display management, live viewer & recording routes
    if let Some(resp) = displays_routes::dispatch_displays(&state, method.clone(), path, query, accept, body.clone()).await? {
        return Ok(resp);
    }

    // 2. Shell & file transfer routes
    let exec_display_override = if let Some(ref did) = target_display {
        match state.displays.display_ref_for(did) {
            Ok(dref) => Some(dref),
            Err(e) => return Ok(err_resp(StatusCode::NOT_FOUND, format!("{e:#}"))),
        }
    } else {
        state.display.clone()
    };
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

    // 3. Desktop & GUI routes (main desktop or scoped to X-World-Display)
    let driver: Arc<dyn DesktopDriver> = if let Some(ref did) = target_display {
        match state.displays.driver_for(did) {
            Ok(d) => d,
            Err(e) => return Ok(err_resp(StatusCode::NOT_FOUND, format!("{e:#}"))),
        }
    } else {
        state.driver.clone()
    };

    if let Some(resp) = desktop_routes::dispatch_desktop(
        state,
        driver,
        method,
        path,
        body,
        caller,
        target_display,
        is_local_unix,
    )
    .await?
    {
        return Ok(resp);
    }

    Ok(err_resp(StatusCode::NOT_FOUND, format!("unknown route {path}")))
}
