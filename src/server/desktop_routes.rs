//! Core desktop HTTP routes: /status, /windows, /see, /clipboard, /focus, /open, /ax, /run.

use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};

use super::displays_routes;
use super::run_engine::{execute_run, wait_after_open};
use super::{CoordMapper, RespBody, ServerState, collect_inline_ax, json_resp};
use crate::platform::DesktopDriver;
use crate::types::{
    AxMode, AxRequest, AxResponse, ClipboardRequest, ClipboardResponse, CoordSpace, FocusRequest,
    ImageFormatKind, OpenRequest, RunRequest, SeeRequest, SeeResponse, StatusResponse,
    WindowsResponse,
};

#[allow(clippy::too_many_arguments)]
pub(super) async fn dispatch_desktop(
    state: Arc<ServerState>,
    driver: Arc<dyn DesktopDriver>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: String,
    target_display: Option<String>,
    is_local_unix: bool,
) -> Result<Option<Response<RespBody>>> {
    let needs_lock = matches!(
        (method.clone(), path),
        (Method::POST, "/run" | "/focus" | "/open")
    );
    let _permit = if needs_lock {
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

    match (method, path) {
        (Method::GET, "/status") => {
            let (st, active, open_apps, pointer) =
                tokio::task::spawn_blocking(move || -> Result<_> {
                    let st = driver.status()?;
                    let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
                    let mut open_apps = Vec::new();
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
            Ok(Some(json_resp(
                StatusCode::OK,
                &StatusResponse {
                    ok: true,
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    platform: st.platform.to_string(),
                    hostname: state.hostname.clone(),
                    screen: st.screen,
                    screen_recording: st.screen_recording,
                    accessibility: st.accessibility,
                    full_disk_access: st.full_disk_access,
                    tcc_identity: st.tcc_identity,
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
            )))
        }
        (Method::POST, "/permissions/prompt") => {
            if !is_local_unix {
                return Ok(Some(super::err_resp(
                    StatusCode::FORBIDDEN,
                    "permission prompts can only be triggered from the local machine",
                )));
            }
            #[cfg(target_os = "macos")]
            let resp = tokio::task::spawn_blocking(move || {
                let r = crate::platform::prompt_missing_permissions();
                let tcc = crate::platform::current_tcc_identity();
                serde_json::json!({
                    "ok": true,
                    "platform": "macos",
                    "screen_recording": r.screen_recording_granted,
                    "accessibility": r.accessibility_granted,
                    "full_disk_access": r.full_disk_access_granted,
                    "tcc_identity": tcc,
                    "prompted_screen_recording": r.prompted_screen_recording,
                    "prompted_accessibility": r.prompted_accessibility,
                })
            })
            .await?;
            #[cfg(not(target_os = "macos"))]
            let resp = serde_json::json!({
                "ok": true,
                "platform": std::env::consts::OS,
                "screen_recording": true,
                "accessibility": true,
                "prompted_screen_recording": false,
                "prompted_accessibility": false,
            });
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::GET, "/windows") => {
            let hostname = state.hostname.clone();
            let exec_enabled = state.exec_enabled;
            let control =
                displays_routes::display_control_label(&state, target_display.as_deref());
            let (st, active, windows, pointer) =
                tokio::task::spawn_blocking(move || -> Result<_> {
                    let st = driver.status()?;
                    let (active, windows) = driver.windows()?;
                    let pointer = driver.pointer();
                    Ok((st, active, windows, pointer))
                })
                .await??;
            let mut val = serde_json::to_value(&WindowsResponse {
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
            })?;
            if let (Some(ctrl), Some(obj)) = (control, val.as_object_mut()) {
                obj.insert("control".into(), serde_json::Value::String(ctrl.to_string()));
            }
            Ok(Some(json_resp(StatusCode::OK, &val)))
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
            let control =
                displays_routes::display_control_label(&state, target_display.as_deref());
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("see"));
            }
            let resp = tokio::task::spawn_blocking(move || -> Result<SeeResponse> {
                let st = driver.status()?;
                let cap = driver.capture(
                    req.max_width,
                    req.quality,
                    req.format,
                    req.region,
                    req.cursor,
                )?;
                let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
                let pointer = driver.pointer();
                let (ax, ax_note) = collect_inline_ax(&*driver, req.ax, req.ax_limit);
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
                    ax_note,
                    jpeg_b64: B64.encode(&cap.bytes),
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                })
            })
            .await??;
            if let Some(ctrl) = control {
                let mut val = serde_json::to_value(&resp)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("control".into(), serde_json::Value::String(ctrl.to_string()));
                }
                Ok(Some(json_resp(StatusCode::OK, &val)))
            } else {
                Ok(Some(json_resp(StatusCode::OK, &resp)))
            }
        }
        (Method::GET, "/clipboard") => {
            let resp = tokio::task::spawn_blocking(move || -> Result<ClipboardResponse> {
                let text = driver.clipboard_get()?;
                let size = text.len();
                Ok(ClipboardResponse { ok: true, text, size })
            })
            .await??;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::POST, "/clipboard") => {
            let req: ClipboardRequest = if body.is_empty() {
                ClipboardRequest { text: None }
            } else {
                serde_json::from_slice(&body).context("invalid ClipboardRequest JSON")?
            };
            if req.text.is_some()
                && let Some(locked) = displays_routes::check_display_control_locked(
                    &state,
                    target_display.as_deref(),
                ) {
                    return Ok(Some(locked));
                }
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
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::POST, "/focus") => {
            if let Some(locked) =
                displays_routes::check_display_control_locked(&state, target_display.as_deref())
            {
                return Ok(Some(locked));
            }
            let req: FocusRequest = serde_json::from_slice(&body).context("invalid FocusRequest")?;
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("focus"));
                state.recorder.record_action_event(
                    did,
                    "focus",
                    serde_json::json!({ "id": req.id, "query": req.query }),
                );
            }
            let (screen, active, pointer) = tokio::task::spawn_blocking(move || -> Result<_> {
                let active = driver.focus(req.id, req.query.as_deref())?;
                let st = driver.status()?;
                let pointer = driver.pointer();
                Ok((st.screen, active, pointer))
            })
            .await??;
            Ok(Some(json_resp(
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
            )))
        }
        (Method::POST, "/open") => {
            if let Some(locked) =
                displays_routes::check_display_control_locked(&state, target_display.as_deref())
            {
                return Ok(Some(locked));
            }
            let req: OpenRequest = serde_json::from_slice(&body).context("invalid OpenRequest")?;
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("open"));
                state.recorder.record_action_event(
                    did,
                    "open",
                    serde_json::json!({ "target": req.target }),
                );
            }
            let res = tokio::task::spawn_blocking(move || -> Result<serde_json::Value> {
                let prev_active = driver.windows().ok().and_then(|(a, _)| a);
                let note = driver.open(&req.target)?;
                let matched = if let Some(ref w) = req.wait {
                    Some(wait_after_open(
                        &*driver,
                        &req.target,
                        w,
                        req.app.as_deref(),
                        prev_active.as_ref(),
                        req.timeout_ms,
                    )?)
                } else {
                    None
                };
                let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                Ok(serde_json::json!({
                    "ok": true,
                    "note": note,
                    "matched": matched,
                    "active": active,
                }))
            })
            .await??;
            Ok(Some(json_resp(StatusCode::OK, &res)))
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
            if req.press.is_some()
                && let Some(locked) = displays_routes::check_display_control_locked(
                    &state,
                    target_display.as_deref(),
                ) {
                    return Ok(Some(locked));
                }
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
            let control =
                displays_routes::display_control_label(&state, target_display.as_deref());
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("ax"));
                if let Some(ref pid) = req.press {
                    state.recorder.record_action_event(
                        did,
                        "ax_press",
                        serde_json::json!({ "id": pid }),
                    );
                }
            }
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
                        note: if pressed {
                            None
                        } else {
                            Some(format!("control {pid} not found"))
                        },
                    });
                }
                let (active, mut controls, note) =
                    driver.ax_controls(req.query.as_deref(), req.window)?;
                if let Some((raw_x, raw_y)) = req.at {
                    let st = driver.status()?;
                    let mapper = CoordMapper::resolve(
                        req.coord_space,
                        req.coord_width,
                        req.coord_height,
                        st.screen,
                    )?;
                    let (px, py) = mapper.map_xy(raw_x, raw_y);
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
                let page_text = if req.text {
                    driver.ax_text(req.window, 12_000).ok().flatten()
                } else {
                    None
                };
                Ok(AxResponse {
                    ok: true,
                    active,
                    pressed: None,
                    controls,
                    page_text,
                    page_url: None,
                    page_title: None,
                    note,
                })
            })
            .await??;
            if let Some(ctrl) = control {
                let mut val = serde_json::to_value(&resp)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("control".into(), serde_json::Value::String(ctrl.to_string()));
                }
                Ok(Some(json_resp(StatusCode::OK, &val)))
            } else {
                Ok(Some(json_resp(StatusCode::OK, &resp)))
            }
        }
        (Method::POST, "/run") => {
            if let Some(locked) =
                displays_routes::check_display_control_locked(&state, target_display.as_deref())
            {
                return Ok(Some(locked));
            }
            let req: RunRequest = serde_json::from_slice(&body).context("invalid RunRequest")?;
            ensure!(
                !req.steps.is_empty() && req.steps.len() <= 256,
                "steps must be 1..=256"
            );
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("run"));
                state.recorder.record_action_event(
                    did,
                    "run",
                    serde_json::json!({ "steps": req.steps.len() }),
                );
            }
            let resp = tokio::task::spawn_blocking(move || execute_run(&*driver, req)).await??;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        _ => Ok(None),
    }
}
