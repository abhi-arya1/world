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
/// `secret_handoff` + `display_takeover`, and send a best-effort notification to the user's phone/desktop.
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
    let payload = serde_json::json!({
        "id": disp_id,
        "kind": signal.kind,
        "reason": signal.reason,
        "url": url,
        "window_title": window_title,
        "control": "human",
    });
    state.events.emit("secret_handoff", "policy", payload.clone());
    state.events.emit("display_takeover", "policy", payload);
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

/// Check `policy.approve_actions` against a target action label/selector on `disp_id`.
/// When matched, creates a real pending approval via `crate::apps::create_approval`, emits
/// `approval_requested`, and returns an HTTP 403 JSON response instead of executing the action.
pub(super) fn check_approve_action_gate(
    state: &ServerState,
    disp_id: &str,
    caller: &str,
    action_kind: &str,
    label: &str,
    detail: serde_json::Value,
) -> Option<Response<RespBody>> {
    let policy = state.displays.policy_for_display(disp_id)?;
    let matched_rule = policy.matches_approve_action(label)?;
    let action_desc = format!("{action_kind}: {label}");
    let rec = match crate::apps::create_approval(
        Some(format!("display:{disp_id}")),
        action_desc,
        serde_json::json!({
            "display_id": disp_id,
            "matched_rule": matched_rule,
            "label": label,
            "detail": detail,
        }),
        Some(caller.to_string()),
    ) {
        Ok(r) => r,
        Err(e) => {
            return Some(err_resp(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to create approval for policy rule '{matched_rule}': {e:#}"),
            ));
        }
    };
    state.events.emit(
        "approval_requested",
        caller,
        serde_json::to_value(&rec).unwrap_or_default(),
    );
    crate::apps::dispatch_webhooks("approval", serde_json::to_value(&rec).unwrap_or_default());
    Some(json_resp(
        StatusCode::FORBIDDEN,
        &serde_json::json!({
            "ok": false,
            "approval_required": true,
            "approval_id": rec.id,
            "matched_rule": matched_rule,
            "error": format!("action '{label}' matches display approve_actions rule '{matched_rule}'; human approval required ({})", rec.id),
        }),
    ))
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
            CreateDisplayRequest::default()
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
        state.displays.touch_activity(disp_id, None);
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
        state.displays.touch_activity(disp_id, None);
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
        state.displays.touch_activity(disp_id, None);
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
        let req: DisplayInputRequest = match serde_json::from_slice(&body) {
            Ok(r) => r,
            Err(e) => {
                return Ok(Some(err_resp(
                    StatusCode::BAD_REQUEST,
                    format!("invalid JSON for POST /displays/:id/input: {e}"),
                )));
            }
        };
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
        state.displays.touch_activity(disp_id, Some("record:start"));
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

/// Pre-flight display policy enforcement for `POST /run` steps:
/// 1. `--allow-domains`: blocks `Step::Open` targeting a disallowed URL with 403 `policy_blocked: true`.
/// 2. `--redact-secrets`: inspects current AX/CDP controls before typing/clicking/filling; flips display
///    to `human` and returns 423 `secret_handoff: true` if a sensitive password/OTP/2FA/CVV/SSN/CAPTCHA surface is present.
/// 3. `--approve-actions`: inspects `Click`, `Press`, and `WebClick` targets (resolving `@cdp:N`/`@ax:N` refs
///    or selectors against current controls); creates a pending approval and returns 403 `approval_required: true`.
pub(super) async fn preflight_run_display_policy(
    state: &Arc<ServerState>,
    driver: &Arc<dyn crate::platform::DesktopDriver>,
    disp_id: &str,
    caller: &str,
    steps: &[crate::types::Step],
) -> Result<Option<Response<RespBody>>> {
    use crate::types::Step;

    let Some(policy) = state.displays.policy_for_display(disp_id) else {
        return Ok(None);
    };
    if policy.is_empty() {
        return Ok(None);
    }

    // 1. Check any Step::Open against allow_domains
    if !policy.allow_domains.is_empty() {
        for step in steps {
            if let Step::Open { target, .. } = step {
                let t = target.trim();
                if let Err(err_msg) = policy.check_url(t) {
                    let domain = crate::display_policy::extract_http_host(t)
                        .unwrap_or_else(|| t.to_string());
                    state.events.emit(
                        "policy_blocked",
                        caller,
                        serde_json::json!({
                            "id": disp_id,
                            "domain": domain,
                            "target": t,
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
        }
    }

    let needs_controls = policy.redact_secrets
        || (!policy.approve_actions.is_empty()
            && steps.iter().any(|s| {
                matches!(
                    s,
                    Step::Click { .. } | Step::Press { .. } | Step::WebClick { .. }
                )
            }));
    if !needs_controls {
        return Ok(None);
    }

    let drv = driver.clone();
    let (active_title, controls) = tokio::task::spawn_blocking(move || {
        let (act, ctrls, _) = drv.ax_controls(None, None).unwrap_or((None, Vec::new(), None));
        (act.map(|w| w.title), ctrls)
    })
    .await
    .unwrap_or((None, Vec::new()));

    // 2. Zero-Secret Handoff before mutating input steps (type/paste/fill/click/press)
    if policy.redact_secrets {
        let mut has_sensitive_mutation = false;
        let mut extra_controls: Vec<crate::types::ControlInfo> = Vec::new();
        for step in steps {
            match step {
                Step::Type { .. }
                | Step::Paste { .. }
                | Step::PasteLines { .. }
                | Step::AxFill { .. }
                | Step::WebFill { .. }
                | Step::Click { .. }
                | Step::Press { .. }
                | Step::WebClick { .. } => {
                    has_sensitive_mutation = true;
                    if let Step::WebFill { selector, .. } | Step::WebClick { selector, .. } = step {
                        extra_controls.push(crate::types::ControlInfo {
                            id: "step:web".into(),
                            role: "textbox".into(),
                            name: selector.clone(),
                            enabled: true,
                            focused: false,
                            bounds: None,
                            selector: Some(selector.clone()),
                        });
                    }
                    if let Step::AxFill { query: Some(q), .. } = step {
                        extra_controls.push(crate::types::ControlInfo {
                            id: "step:ax".into(),
                            role: "textbox".into(),
                            name: q.clone(),
                            enabled: true,
                            focused: false,
                            bounds: None,
                            selector: None,
                        });
                    }
                }
                _ => {}
            }
        }
        if has_sensitive_mutation {
            let mut combined = controls.clone();
            combined.extend(extra_controls);
            if let Some(sig) = check_and_handoff_if_sensitive(
                state,
                disp_id,
                None,
                active_title.as_deref(),
                &combined,
            ) {
                return Ok(Some(json_resp(
                    StatusCode::LOCKED,
                    &serde_json::json!({
                        "ok": false,
                        "secret_handoff": true,
                        "kind": sig.kind,
                        "error": format!("secret handoff triggered ({}): {}", sig.kind, sig.reason),
                    }),
                )));
            }
        }
    }

    // 3. Approval-gated actions on Click / Press / WebClick
    if !policy.approve_actions.is_empty() {
        for step in steps {
            let candidate: Option<(&str, String)> = match step {
                Step::WebClick { selector } => {
                    let resolved = controls
                        .iter()
                        .find(|c| c.selector.as_deref() == Some(selector.as_str()))
                        .map(|c| format!("{selector} {}", c.name))
                        .unwrap_or_else(|| selector.clone());
                    Some(("web_click", resolved))
                }
                Step::Click { text, id, .. } => {
                    let label = resolve_click_or_press_label(id.as_deref(), text.as_deref(), &controls);
                    label.map(|l| ("click", l))
                }
                Step::Press { id, query, .. } => {
                    let label = resolve_click_or_press_label(id.as_deref(), query.as_deref(), &controls);
                    label.map(|l| ("press", l))
                }
                _ => None,
            };
            if let Some((kind, label)) = candidate {
                if let Some(resp) = check_approve_action_gate(
                    state,
                    disp_id,
                    caller,
                    kind,
                    &label,
                    serde_json::json!({ "step": kind, "target": label }),
                ) {
                    return Ok(Some(resp));
                }
            }
        }
    }

    Ok(None)
}

fn resolve_click_or_press_label(
    id: Option<&str>,
    query: Option<&str>,
    controls: &[crate::types::ControlInfo],
) -> Option<String> {
    if let Some(raw_id) = id {
        let norm = raw_id.strip_prefix('@').unwrap_or(raw_id);
        if let Some(c) = controls.iter().find(|c| c.id == norm || c.id == raw_id) {
            let sel = c.selector.as_deref().unwrap_or("");
            return Some(format!("{} {} {}", c.name, sel, raw_id).trim().to_string());
        }
        return Some(raw_id.to_string());
    }
    query.map(|q| q.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_policy::DisplayPolicy;
    use crate::types::ControlInfo;

    #[test]
    fn approve_actions_gating_resolves_cdp_refs_selectors_and_queries() {
        let policy = DisplayPolicy {
            approve_actions: vec!["pay".into(), "delete".into(), "submit".into()],
            ..Default::default()
        };
        let controls = vec![
            ControlInfo {
                id: "cdp:12".into(),
                role: "button".into(),
                name: "Pay $42.00".into(),
                enabled: true,
                focused: false,
                bounds: None,
                selector: Some("#pay".into()),
            },
            ControlInfo {
                id: "ax:4".into(),
                role: "button".into(),
                name: "Delete Account".into(),
                enabled: true,
                focused: false,
                bounds: None,
                selector: Some("#del".into()),
            },
            ControlInfo {
                id: "cdp:20".into(),
                role: "button".into(),
                name: "Cancel".into(),
                enabled: true,
                focused: false,
                bounds: None,
                selector: Some("#cancel".into()),
            },
        ];

        // @cdp:12 resolves to "Pay $42.00 #pay @cdp:12" -> matches "pay"
        let pay_label = resolve_click_or_press_label(Some("@cdp:12"), None, &controls).unwrap();
        assert_eq!(policy.matches_approve_action(&pay_label), Some("pay".into()));

        // @ax:4 resolves to "Delete Account #del @ax:4" -> matches "delete"
        let del_label = resolve_click_or_press_label(Some("@ax:4"), None, &controls).unwrap();
        assert_eq!(policy.matches_approve_action(&del_label), Some("delete".into()));

        // Selector-only "#pay" matches "pay"
        assert_eq!(policy.matches_approve_action("#pay"), Some("pay".into()));

        // Query "Submit Order" matches "submit"
        let sub_label = resolve_click_or_press_label(None, Some("Submit Order"), &controls).unwrap();
        assert_eq!(policy.matches_approve_action(&sub_label), Some("submit".into()));

        // Safe button does NOT match
        let cancel_label = resolve_click_or_press_label(Some("@cdp:20"), None, &controls).unwrap();
        assert_eq!(policy.matches_approve_action(&cancel_label), None);
    }
}

