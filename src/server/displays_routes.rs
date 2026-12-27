//! Virtual display HTTP routes: lifecycle, frames, windows, open, input, takeover/handback, and recording.

use super::display_viewer::{display_viewer_url, render_index_page, render_viewer_page, stream_mjpeg, wants_html};
use super::{RespBody, ServerState, err_resp, full_body, json_resp};
use crate::displays::{
    CreateDisplayRequest, DisplayControl, DisplayInputRequest, DisplayOpenRequest,
};
use crate::types::ImageFormatKind;
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};
use std::sync::Arc;

const FRAME_JPEG_MAX_WIDTH: u32 = 1280;
const FRAME_JPEG_QUALITY: u8 = 72;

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
                "display '{did}' is under human takeover (control=human); hand control back before mutating it"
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

fn parse_query_u32(query: &str, key: &str) -> Option<u32> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| v.parse::<u32>().ok()).flatten()
    })
}

pub(super) async fn dispatch_displays(
    state: &Arc<ServerState>,
    method: Method,
    path: &str,
    query: &str,
    accept: Option<&str>,
    body: Bytes,
) -> Result<Option<Response<RespBody>>> {
    if path == "/displays" || path == "/displays/" {
        if method == Method::GET {
            let displays = state.displays.list();
            if wants_html(accept) {
                return Ok(Some(render_index_page(&displays, &state.hostname)));
            }
            let base = state
                .ts
                .read()
                .ok()
                .and_then(|g| g.url.clone())
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({
                    "ok": true,
                    "displays": displays,
                    "viewer_base": base,
                }),
            )));
        }
        if method == Method::POST {
            let req: CreateDisplayRequest = if body.is_empty() {
                CreateDisplayRequest::default()
            } else {
                serde_json::from_slice(&body).context("invalid JSON for POST /displays")?
            };
            let mgr = state.displays.clone();
            let info = tokio::task::spawn_blocking(move || mgr.create(req)).await??;
            let url = display_viewer_url(state, &info.id);
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "display": info, "url": url }),
            )));
        }
        return Ok(None);
    }

    let Some(rest) = path.strip_prefix("/displays/") else {
        return Ok(None);
    };
    let (disp_id, sub) = match rest.split_once('/') {
        Some((id, s)) => (id, s),
        None => (rest, ""),
    };
    if disp_id.is_empty() {
        return Ok(None);
    }

    if sub.is_empty() {
        if method == Method::GET {
            let info = match state.displays.get(disp_id) {
                Ok(d) => d,
                Err(e) => return Ok(Some(err_resp(StatusCode::NOT_FOUND, format!("{e:#}")))),
            };
            if wants_html(accept) {
                return Ok(Some(render_viewer_page(&info, &state.hostname)));
            }
            let url = display_viewer_url(state, &info.id);
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "display": info, "url": url }),
            )));
        }
        if method == Method::DELETE {
            let recorder = state.recorder.clone();
            let mgr = state.displays.clone();
            let did = disp_id.to_string();
            let res = tokio::task::spawn_blocking(move || {
                let _ = recorder.stop(&did);
                mgr.destroy(&did)
            })
            .await?;
            match res {
                Ok(info) => {
                    return Ok(Some(json_resp(
                        StatusCode::OK,
                        &serde_json::json!({ "ok": true, "display": info }),
                    )));
                }
                Err(e) => return Ok(Some(err_resp(StatusCode::NOT_FOUND, format!("{e:#}")))),
            }
        }
        return Ok(None);
    }

    if method == Method::GET && sub == "stream" {
        let fps = parse_query_u32(query, "fps");
        let max_w = parse_query_u32(query, "max_width");
        let quality = parse_query_u32(query, "quality").map(|q| q.clamp(20, 92) as u8);
        return Ok(Some(stream_mjpeg(
            state.clone(),
            disp_id.to_string(),
            fps,
            max_w,
            quality,
        )));
    }

    if method == Method::GET && sub == "frame" {
        let max_w = parse_query_u32(query, "max_width").unwrap_or(FRAME_JPEG_MAX_WIDTH);
        let quality = parse_query_u32(query, "quality")
            .map(|q| q.clamp(10, 95) as u8)
            .unwrap_or(FRAME_JPEG_QUALITY);
        let mgr = state.displays.clone();
        let did = disp_id.to_string();
        let img = tokio::task::spawn_blocking(move || {
            mgr.capture_frame(&did, max_w, quality, ImageFormatKind::Jpeg)
        })
        .await??;
        return Ok(Some(
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "image/jpeg")
                .header("cache-control", "no-store")
                .header("x-world-width", img.width.to_string())
                .header("x-world-height", img.height.to_string())
                .body(full_body(img.bytes))
                .unwrap(),
        ));
    }

    if method == Method::GET && sub == "frame.json" {
        let max_w = parse_query_u32(query, "max_width").unwrap_or(FRAME_JPEG_MAX_WIDTH);
        let quality = parse_query_u32(query, "quality")
            .map(|q| q.clamp(10, 95) as u8)
            .unwrap_or(FRAME_JPEG_QUALITY);
        let mgr = state.displays.clone();
        let did = disp_id.to_string();
        let img = tokio::task::spawn_blocking(move || {
            mgr.capture_frame(&did, max_w, quality, ImageFormatKind::Jpeg)
        })
        .await??;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "id": disp_id,
                "width": img.width,
                "height": img.height,
                "jpeg_b64": B64.encode(&img.bytes),
            }),
        )));
    }

    if method == Method::GET && sub == "windows" {
        let mgr = state.displays.clone();
        let did = disp_id.to_string();
        let (active, windows) =
            tokio::task::spawn_blocking(move || mgr.windows(&did)).await??;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "active": active, "windows": windows }),
        )));
    }

    if method == Method::POST && sub == "open" {
        let req: DisplayOpenRequest =
            serde_json::from_slice(&body).context("invalid JSON for POST /displays/:id/open")?;
        if let Some(locked) = check_display_control_locked(state, Some(disp_id)) {
            return Ok(Some(locked));
        }
        state.recorder.record_action_event(
            disp_id,
            "open",
            serde_json::json!({ "target": req.target }),
        );
        let mgr = state.displays.clone();
        let did = disp_id.to_string();
        let res = tokio::task::spawn_blocking(move || mgr.open_in_display(&did, &req.target))
            .await??;
        return Ok(Some(json_resp(StatusCode::OK, &res)));
    }

    if method == Method::POST && sub == "input" {
        let req: DisplayInputRequest = match serde_json::from_slice(&body) {
            Ok(r) => r,
            Err(e) => {
                return Ok(Some(err_resp(
                    StatusCode::BAD_REQUEST,
                    format!("invalid JSON for POST /displays/:id/input: {e}"),
                )));
            }
        };
        state.recorder.record_action_event(
            disp_id,
            "input",
            serde_json::json!({ "op": req.op, "human": req.human, "x": req.x, "y": req.y }),
        );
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
        state.recorder.record_action_event(
            disp_id,
            "display_takeover",
            serde_json::json!({ "control": "human" }),
        );
        let url = display_viewer_url(state, &info.id);
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "display": info, "url": url }),
        )));
    }

    if method == Method::POST && sub == "handback" {
        let info = state.displays.set_control(disp_id, DisplayControl::Agent)?;
        state.recorder.record_action_event(
            disp_id,
            "display_handback",
            serde_json::json!({ "control": "agent" }),
        );
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "display": info }),
        )));
    }

    if method == Method::POST && sub == "record/start" {
        state.displays.touch_activity(disp_id, Some("record:start"));
        let req: crate::display_record::StartRecordRequest = if body.is_empty() {
            crate::display_record::StartRecordRequest::default()
        } else {
            serde_json::from_slice(&body)
                .context("invalid JSON for POST /displays/:id/record/start")?
        };
        let info = state.recorder.start(state.displays.clone(), disp_id, req)?;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "recording": info }),
        )));
    }

    if method == Method::POST && sub == "record/stop" {
        let recorder = state.recorder.clone();
        let did = disp_id.to_string();
        let info = tokio::task::spawn_blocking(move || recorder.stop(&did)).await??;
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

    Ok(None)
}
