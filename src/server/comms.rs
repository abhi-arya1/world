//! Communication & glanceable-card routes:
//! - `/notifications` (with closed-loop delivery report & dedupe_key)
//! - `/push/devices` (APNs token registration)
//! - `/widgets` (including `/widgets/schema` and validation warnings)
//! - `/webhooks`

use super::{RespBody, ServerState, err_resp, json_resp};
use super::fs_routes::execute_shell;
use crate::apps;
use crate::platform::DesktopDriver;
use crate::types::ExecRequest;
use crate::widgets;
use anyhow::{Context, Result};
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};
use std::sync::Arc;

/// Default maximum number of notifications returned by `GET /notifications`.
const DEFAULT_NOTIFICATIONS_LIMIT: usize = 50;
/// Bounded timeout for shell commands triggered from widget actions.
const WIDGET_ACTION_RUN_TIMEOUT_MS: u64 = 15_000;

/// Dispatch `/notifications`, `/push/devices`, `/widgets`, and `/webhooks` routes.
/// Returns `Ok(None)` when the path/method does not belong to this module.
pub(super) async fn dispatch_comms(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: &str,
) -> Result<Option<Response<RespBody>>> {
    // Consolidated desktop/client poll snapshot (replaces 4 sequential GETs)
    if method == Method::GET && path == "/snapshot" {
        let (ts_dns, ts_ip, ts_mode, ts_url, ts_auth_url, ts_state) = state
            .ts
            .read()
            .map(|g| {
                let derived = crate::tailscale::TailscaleState::derive(
                    g.mode.as_deref(),
                    g.self_id.as_ref(),
                    g.url.as_deref(),
                    g.auth_url.as_deref(),
                    false,
                    None,
                );
                (
                    g.self_id.as_ref().map(|s| s.dns_name.clone()),
                    g.self_id.as_ref().map(|s| s.ip.to_string()),
                    g.mode.clone(),
                    g.url.clone(),
                    g.auth_url.clone(),
                    derived,
                )
            })
            .unwrap_or((None, None, None, None, None, crate::tailscale::TailscaleState::Off));
        let apps_list = apps::list_apps().unwrap_or_default();
        let displays = state.displays.list();
        let pending_approvals = apps::list_approvals(true).unwrap_or_default();
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "pid": std::process::id(),
                "version": env!("CARGO_PKG_VERSION"),
                "hostname": state.hostname,
                "tailscale_dns": ts_dns,
                "tailscale_ip": ts_ip,
                "tailscale_mode": ts_mode,
                "tailscale_url": ts_url,
                "tailscale_auth_url": ts_auth_url,
                "tailscale_state": ts_state,
                "apps": apps_list,
                "displays": displays,
                "pending_approvals": pending_approvals,
            }),
        )));
    }

    // Webhooks (/webhooks, DELETE /webhooks/:id)
    if method == Method::GET && path == "/webhooks" {
        let list = apps::list_webhooks()?;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "webhooks": list }),
        )));
    }
    if method == Method::POST && path == "/webhooks" {
        let val: serde_json::Value =
            serde_json::from_slice(&body).context("invalid webhook JSON")?;
        let url = val
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("missing or empty 'url'")?;
        let events: Vec<String> = val
            .get("events")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let hook = apps::add_webhook(url, events)?;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "webhook": hook }),
        )));
    }
    if let Some(id) = path.strip_prefix("/webhooks/") {
        if method == Method::DELETE && !id.is_empty() && !id.contains('/') {
            let removed = apps::remove_webhook(id)?;
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "removed": removed }),
            )));
        }
    }

    // APNs push device registration (/push/devices) — never echo push_secret over HTTP
    if method == Method::GET && path == "/push/devices" {
        let list: Vec<serde_json::Value> = widgets::list_push_devices()?
            .into_iter()
            .map(redact_push_device)
            .collect();
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "devices": list }),
        )));
    }
    if method == Method::POST && path == "/push/devices" {
        let req: widgets::RegisterPushDeviceRequest =
            serde_json::from_slice(&body).context("invalid JSON for POST /push/devices")?;
        let dev = redact_push_device(widgets::register_push_device(req)?);
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "device": dev }),
        )));
    }
    if let Some(tok) = path.strip_prefix("/push/devices/") {
        if method == Method::DELETE && !tok.is_empty() && !tok.contains('/') {
            let removed = widgets::unregister_push_device(tok)?;
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "removed": removed }),
            )));
        }
    }

    // Non-critical notifications (/notifications) with closed-loop delivery report & dedupe_key
    if method == Method::GET && path == "/notifications" {
        let list = widgets::list_notifications(None, DEFAULT_NOTIFICATIONS_LIMIT)?;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "notifications": list }),
        )));
    }
    if method == Method::POST && path == "/notifications" {
        crate::telemetry::track_simple("notify_send");
        let req: widgets::NotifyRequest =
            serde_json::from_slice(&body).context("invalid JSON for POST /notifications")?;
        let outcome = tokio::task::spawn_blocking(move || widgets::push_notification_outcome(req))
            .await
            .context("notification worker panicked")??;
        let notif_payload = serde_json::json!({
            "id": outcome.notification.id,
            "title": outcome.notification.title,
            "body": outcome.notification.body,
            "widget_id": outcome.notification.widget_id,
            "dedupe_key": outcome.notification.dedupe_key,
            "replaced": outcome.replaced,
        });
        state.events.emit("notification_created", caller, notif_payload.clone());
        if let Some(ref url) = outcome.notification.webhook_url {
            apps::dispatch_single_webhook(url, "notification_created", notif_payload);
        }
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "notification": outcome.notification,
                "delivery": outcome.delivery,
                "replaced": outcome.replaced,
            }),
        )));
    }

    // Widgets (/widgets, /widgets/schema, /widgets/:id, /widgets/:id/action)
    if method == Method::GET && path == "/widgets" {
        let list = widgets::list_widgets()?;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "widgets": list }),
        )));
    }
    // IMPORTANT: /widgets/schema MUST be matched before the generic /widgets/:id strip_prefix.
    if method == Method::GET && path == "/widgets/schema" {
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "schema": widgets::widget_schema_json(),
            }),
        )));
    }
    if let Some(rest) = path.strip_prefix("/widgets/") {
        return dispatch_widget_by_id(state, method, rest, body, caller).await;
    }

    Ok(None)
}

async fn dispatch_widget_by_id(
    state: Arc<ServerState>,
    method: Method,
    rest: &str,
    body: Bytes,
    caller: &str,
) -> Result<Option<Response<RespBody>>> {
    let (widget_id, sub) = rest.split_once('/').unwrap_or((rest, ""));
    if widget_id.is_empty() {
        return Ok(None);
    }

    if method == Method::GET && sub.is_empty() {
        return match widgets::get_widget(widget_id)? {
            Some(spec) => Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "widget": spec }),
            ))),
            None => Ok(Some(err_resp(
                StatusCode::NOT_FOUND,
                format!("widget '{widget_id}' not found"),
            ))),
        };
    }

    if (method == Method::PUT || method == Method::POST) && sub.is_empty() {
        let req: widgets::UpsertWidgetRequest =
            serde_json::from_slice(&body).context("invalid JSON for PUT /widgets/:id")?;
        let spec = widgets::upsert_widget(widget_id, req)?;
        let warnings = widgets::validate_widget_spec(&spec);
        state.events.emit(
            "widget_updated",
            caller,
            serde_json::json!({ "id": spec.id, "title": spec.title }),
        );
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "widget": spec,
                "warnings": warnings,
            }),
        )));
    }

    if method == Method::DELETE && sub.is_empty() {
        let removed = widgets::delete_widget(widget_id)?;
        if removed {
            state
                .events
                .emit("widget_removed", caller, serde_json::json!({ "id": widget_id }));
        }
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "removed": removed }),
        )));
    }

    if method == Method::POST && sub == "action" {
        return handle_widget_action(state, widget_id, body, caller).await.map(Some);
    }

    Ok(None)
}

async fn handle_widget_action(
    state: Arc<ServerState>,
    widget_id: &str,
    body: Bytes,
    caller: &str,
) -> Result<Response<RespBody>> {
    let req: widgets::TriggerWidgetActionRequest =
        serde_json::from_slice(&body).context("invalid JSON for POST /widgets/:id/action")?;
    let (spec, matched) = match widgets::resolve_widget_action(widget_id, &req) {
        Ok(pair) => pair,
        Err(e) if e.to_string().contains("not found") => {
            return Ok(err_resp(StatusCode::NOT_FOUND, e.to_string()));
        }
        Err(e) => return Err(e),
    };

    let merged_payload = req
        .payload
        .clone()
        .or_else(|| matched.as_ref().and_then(|a| a.payload.clone()));
    let event_payload = serde_json::json!({
        "widget_id": spec.id,
        "widget_title": spec.title,
        "action_id": req.action_id,
        "action_label": matched.as_ref().map(|a| a.label.as_str()),
        "device": req.device,
        "payload": merged_payload,
    });
    state
        .events
        .emit("widget.action", caller, event_payload.clone());
    if let Some(ref url) = spec.webhook_url {
        apps::dispatch_single_webhook(url, "widget.action", event_payload.clone());
    }

    let mut dispatched = serde_json::Map::new();
    if let Some(act) = &matched {
        if let Some(prompt) = act.ask.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let ask = apps::create_ask(
                Some(format!("widget:{}", spec.id)),
                prompt.to_string(),
                event_payload.clone(),
                Some(caller.to_string()),
            )?;
            let ask_val = serde_json::to_value(&ask).unwrap_or_default();
            state.events.emit("ask_created", caller, ask_val.clone());
            dispatched.insert("ask".into(), ask_val);
        }
        if let Some(target) = act.open.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if !state.exec_enabled
                && !(target.starts_with("http://") || target.starts_with("https://"))
            {
                dispatched.insert(
                    "open".into(),
                    serde_json::json!({
                        "ok": false,
                        "target": target,
                        "error": "exec is disabled on this server: widget open actions only permit http:// or https:// URLs",
                    }),
                );
            } else {
                let driver = state.driver.clone();
                let t = target.to_string();
                let open_res = tokio::task::spawn_blocking(move || driver.open(&t)).await?;
                match open_res {
                    Ok(_) => {
                        dispatched.insert(
                            "open".into(),
                            serde_json::json!({ "ok": true, "target": target }),
                        );
                    }
                    Err(e) => {
                        dispatched.insert(
                            "open".into(),
                            serde_json::json!({ "ok": false, "target": target, "error": format!("{e:#}") }),
                        );
                    }
                }
            }
        }
        if let Some(cmd) = act.run.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if state.exec_enabled {
                let res = execute_shell(
                    ExecRequest {
                        command: cmd.to_string(),
                        cwd: None,
                        timeout_ms: WIDGET_ACTION_RUN_TIMEOUT_MS,
                        stdin: None,
                    },
                    state.display.as_deref(),
                    None,
                )
                .await;
                match res {
                    Ok(r) => {
                        dispatched.insert(
                            "run".into(),
                            serde_json::json!({
                                "ok": r.ok,
                                "exit_code": r.exit_code,
                                "stdout": r.stdout,
                                "stderr": r.stderr,
                            }),
                        );
                    }
                    Err(e) => {
                        dispatched.insert(
                            "run".into(),
                            serde_json::json!({ "ok": false, "error": format!("{e:#}") }),
                        );
                    }
                }
            } else {
                dispatched.insert(
                    "run".into(),
                    serde_json::json!({ "ok": false, "error": "exec is disabled on this server" }),
                );
            }
        }
    }

    Ok(json_resp(
        StatusCode::OK,
        &serde_json::json!({
            "ok": true,
            "widget_id": spec.id,
            "action_id": req.action_id,
            "matched": matched.is_some(),
            "dispatched": dispatched,
        }),
    ))
}

fn redact_push_device(dev: widgets::PushDevice) -> serde_json::Value {
    serde_json::json!({
        "token": dev.token,
        "platform": dev.platform,
        "sandbox": dev.sandbox,
        "device_name": dev.device_name,
        "updated_at_ms": dev.updated_at_ms,
        "has_push_secret": dev.push_secret.as_deref().is_some_and(|s| !s.is_empty()),
    })
}
