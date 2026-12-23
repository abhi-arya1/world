//! Isolated Displays HTTP routes (`/displays` and `/displays/:id/*`).
//! Keeps lifecycle, frame streaming, windows, open, input, takeover, and handback
//! cleanly separated from the core server router.

use super::{RespBody, ServerState, err_resp, full_body, json_resp};
use crate::displays::{CreateDisplayRequest, DisplayControl, DisplayInputRequest, DisplayOpenRequest};
use crate::types::ImageFormatKind;
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};
use std::sync::Arc;

/// Default JPEG capture width and quality for `/displays/:id/frame` and `frame.json`.
const FRAME_JPEG_MAX_WIDTH: u32 = 1280;
const FRAME_JPEG_QUALITY: u8 = 72;
/// Default RGBA capture width for `/displays/:id/frame.rgba` live desktop tiles.
const FRAME_RGBA_MAX_WIDTH: u32 = 960;

/// Return a `423 Locked` response if `target_display` is currently under Human Takeover.
pub(super) fn check_display_control_locked(
    state: &ServerState,
    target_display: Option<&str>,
) -> Option<Response<RespBody>> {
    let did = target_display?;
    if state.displays.control_for_display(did) == Some(DisplayControl::Human) {
        return Some(err_resp(
            StatusCode::LOCKED,
            format!(
                "display '{did}' is under human takeover (control=human); wait for handback before mutating it"
            ),
        ));
    }
    None
}

/// Return the canonical control label (`"agent"` or `"human"`) for a targeted display, if any.
pub(super) fn display_control_label(
    state: &ServerState,
    target_display: Option<&str>,
) -> Option<&'static str> {
    let did = target_display?;
    match state.displays.control_for_display(did)? {
        DisplayControl::Agent => Some("agent"),
        DisplayControl::Human => Some("human"),
    }
}

/// Zero-Secret Handoff: if `redact_secrets` is enabled on `disp_id` and the display is under
/// `Agent` control, detect sensitive auth/CAPTCHA surfaces, flip to `Human`, emit
/// `display_handoff_needed`, and send a best-effort notification to the user's phone/desktop.
#[allow(dead_code)]
pub(super) fn check_and_handoff_if_sensitive(
    state: &ServerState,
    disp_id: &str,
    url: Option<&str>,
    window_title: Option<&str>,
    controls: &[crate::types::ControlInfo],
) -> Option<crate::display_policy::SensitiveSignal> {
    let policy = state.displays.policy_for_display(disp_id)?;
    if !policy.redact_secrets
        || state.displays.control_for_display(disp_id) != Some(DisplayControl::Agent)
    {
        return None;
    }
    let signal = crate::display_policy::detect_sensitive_context(url, window_title, controls)?;
    let _ = state.displays.set_control(disp_id, DisplayControl::Human);
    state.events.emit(
        "display_handoff_needed",
        "policy",
        serde_json::json!({
            "id": disp_id,
            "kind": signal.kind,
            "reason": signal.reason,
            "url": url,
            "window_title": window_title,
            "control": "human",
        }),
    );
    let _ = crate::widgets::push_notification(crate::widgets::CreateNotificationRequest {
        title: format!("Human handoff needed ({})", signal.kind),
        body: format!("Display {disp_id} paused for {}: {}", signal.kind, signal.reason),
        source: Some("world.policy".to_string()),
        widget_id: None,
        target: Some(format!("world://displays/{disp_id}")),
        silent: false,
    });
    Some(signal)
}

/// Dispatch `/displays` and `/displays/:id/*` routes.
/// Returns `Ok(None)` when the path/method does not belong to this module.
pub(super) async fn dispatch_displays(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: &str,
) -> Result<Option<Response<RespBody>>> {
    if method == Method::GET && path == "/displays" {
        let displays = state.displays.list();
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "displays": displays }),
        )));
    }
    if method == Method::POST && path == "/displays" {
        crate::telemetry::track_simple("display_create");
        let req: CreateDisplayRequest = if body.is_empty() {
            CreateDisplayRequest {
                name: None,
                width: None,
                height: None,
                allow_domains: Vec::new(),
                approve_actions: Vec::new(),
                redact_secrets: false,
            }
        } else {
            serde_json::from_slice(&body).context("invalid JSON for POST /displays")?
        };
        let mgr = state.displays.clone();
        let info = tokio::task::spawn_blocking(move || mgr.create(req)).await??;
        state.events.emit(
            "display_created",
            caller,
            serde_json::json!({
                "id": info.id,
                "name": info.name,
                "display_ref": info.display_ref,
                "backend": info.backend,
                "cdp_port": info.cdp_port,
            }),
        );
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "display": info }),
        )));
    }

    let Some(rest) = path.strip_prefix("/displays/") else {
        return Ok(None);
    };
    let (disp_id, sub) = rest.split_once('/').unwrap_or((rest, ""));
    if disp_id.is_empty() {
        return Ok(None);
    }

    if method == Method::GET && sub.is_empty() {
        return match state.displays.get(disp_id) {
            Ok(info) => Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "display": info }),
            ))),
            Err(_) => Ok(Some(err_resp(
                StatusCode::NOT_FOUND,
                format!("display '{disp_id}' not found"),
            ))),
        };
    }

    if method == Method::DELETE && sub.is_empty() {
        return match state.displays.destroy(disp_id) {
            Ok(info) => {
                state.events.emit(
                    "display_destroyed",
                    caller,
                    serde_json::json!({ "id": disp_id }),
                );
                Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({ "ok": true, "removed": true, "display": info }),
                )))
            }
            Err(_) => Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "removed": false }),
            ))),
        };
    }

    if method == Method::GET && sub == "frame" {
        let mgr = state.displays.clone();
        let did = disp_id.to_string();
        let img = tokio::task::spawn_blocking(move || {
            mgr.capture_frame(&did, FRAME_JPEG_MAX_WIDTH, FRAME_JPEG_QUALITY, ImageFormatKind::Jpeg)
        })
        .await??;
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
        let (w, h, rgba) = tokio::task::spawn_blocking(move || {
            mgr.capture_frame_rgba(&did, FRAME_RGBA_MAX_WIDTH)
        })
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
        let img = tokio::task::spawn_blocking(move || {
            mgr.capture_frame(&did, FRAME_JPEG_MAX_WIDTH, FRAME_JPEG_QUALITY, ImageFormatKind::Jpeg)
        })
        .await??;
        let b64 = B64.encode(&img.bytes);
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
        let control = display_control_label(&state, Some(disp_id));
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "focused": focused,
                "windows": windows,
                "control": control,
            }),
        )));
    }

    if method == Method::POST && sub == "open" {
        if let Some(locked) = check_display_control_locked(&state, Some(disp_id)) {
            return Ok(Some(locked));
        }
        let req: DisplayOpenRequest =
            serde_json::from_slice(&body).context("invalid JSON for POST /displays/:id/open")?;
        let target_trimmed = req.target.trim();
        if !state.exec_enabled
            && !(target_trimmed.starts_with("http://") || target_trimmed.starts_with("https://"))
        {
            return Ok(Some(err_resp(
                StatusCode::FORBIDDEN,
                "server started with --no-exec: POST /displays/:id/open only permits http:// or https:// URLs",
            )));
        }
        if let Some(policy) = state.displays.policy_for_display(disp_id) {
            if let Err(err_msg) = policy.check_url(target_trimmed) {
                let domain = crate::display_policy::extract_http_host(target_trimmed)
                    .unwrap_or_else(|| target_trimmed.to_string());
                state.events.emit(
                    "policy_blocked",
                    caller,
                    serde_json::json!({
                        "id": disp_id,
                        "domain": domain,
                        "target": target_trimmed,
                        "error": err_msg,
                    }),
                );
                return Ok(Some(json_resp(
                    StatusCode::FORBIDDEN,
                    &serde_json::json!({
                        "ok": false,
                        "error": err_msg,
                        "policy_blocked": true,
                        "domain": domain,
                    }),
                )));
            }
        }
        let mgr = state.displays.clone();
        let did = disp_id.to_string();
        let res = tokio::task::spawn_blocking(move || mgr.open_in_display(&did, &req.target))
            .await??;
        return Ok(Some(json_resp(StatusCode::OK, &res)));
    }

    if method == Method::POST && sub == "input" {
        let req: DisplayInputRequest =
            serde_json::from_slice(&body).context("invalid JSON for POST /displays/:id/input")?;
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
        let info = state.displays.set_control(disp_id, DisplayControl::Human)?;
        state.events.emit(
            "display_takeover",
            caller,
            serde_json::json!({ "id": disp_id, "control": "human" }),
        );
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "display": info }),
        )));
    }

    if method == Method::POST && sub == "record/start" {
        let req: crate::display_record::StartRecordRequest = if body.is_empty() {
            crate::display_record::StartRecordRequest::default()
        } else {
            serde_json::from_slice(&body)
                .context("invalid JSON for POST /displays/:id/record/start")?
        };
        let info = state.recorder.start(state.displays.clone(), disp_id, req)?;
        state.events.emit(
            "display_record_started",
            caller,
            serde_json::json!({ "id": disp_id, "recording_id": info.id, "fps": info.fps }),
        );
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "recording": info }),
        )));
    }

    if method == Method::POST && sub == "record/stop" {
        let recorder = state.recorder.clone();
        let did = disp_id.to_string();
        let info = tokio::task::spawn_blocking(move || recorder.stop(&did)).await??;
        state.events.emit(
            "display_record_stopped",
            caller,
            serde_json::json!({
                "id": disp_id,
                "recording_id": info.id,
                "frames": info.frames_captured,
                "mp4_path": info.mp4_path,
            }),
        );
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "recording": info }),
        )));
    }

    if method == Method::GET && sub == "record" {
        let info = state.recorder.status(disp_id);
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "recording": info }),
        )));
    }

    if method == Method::POST && sub == "handback" {
        let info = state.displays.set_control(disp_id, DisplayControl::Agent)?;
        state.events.emit(
            "display_handback",
            caller,
            serde_json::json!({ "id": disp_id, "control": "agent" }),
        );
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "display": info }),
        )));
    }

    Ok(None)
}
