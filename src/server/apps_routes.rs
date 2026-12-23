//! Apps, mods, state, asks, approvals, and API capture routes.

use std::sync::Arc;

use anyhow::{Context, Result};
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};

use super::{RespBody, ServerState, err_resp, full_body, json_resp};
use crate::apps;
use crate::mods;
use crate::types::{
    EventEmitRequest, EventEmitResponse, ModInitRequest, ModToggleRequest, ModsListResponse,
};

pub(super) async fn dispatch_mods(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
) -> Result<Option<Response<RespBody>>> {
    match (method, path) {
        (Method::GET, "/mods") => {
            let mods_list = mods::list_mods()?;
            Ok(Some(json_resp(
                StatusCode::OK,
                &ModsListResponse {
                    ok: true,
                    mods_dir: mods::mods_dir().display().to_string(),
                    mods: mods_list,
                    bridge_url: Some(format!("http://127.0.0.1:{}", state.bridge_port)),
                },
            )))
        }
        (Method::POST, "/mods/init") => {
            let req: ModInitRequest =
                serde_json::from_slice(&body).context("invalid ModInitRequest")?;
            let info = mods::init_mod(
                &req.id,
                req.surface,
                req.name.as_deref(),
                req.urls,
                req.events,
                req.app,
            )?;
            Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "mod": info }),
            )))
        }
        (Method::POST, "/mods/toggle") => {
            let req: ModToggleRequest =
                serde_json::from_slice(&body).context("invalid ModToggleRequest")?;
            let info = mods::set_mod_enabled(&req.id, req.enabled)?;
            Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "mod": info }),
            )))
        }
        (Method::POST, "/mods/remove") => {
            let val: serde_json::Value =
                serde_json::from_slice(&body).context("invalid request")?;
            let id = val.get("id").and_then(|v| v.as_str()).context("missing 'id'")?;
            let removed = mods::remove_mod(id)?;
            Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "removed": removed }),
            )))
        }
        _ => Ok(None),
    }
}

pub(super) async fn dispatch_apps(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: &str,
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
            let req: EventEmitRequest =
                serde_json::from_slice(&body).context("invalid EventEmitRequest")?;
            let src = req.source.unwrap_or_else(|| caller.to_string());
            let ev = state.events.emit(req.kind.trim(), &src, req.data);
            return Ok(Some(json_resp(
                StatusCode::OK,
                &EventEmitResponse { ok: true, event: ev },
            )));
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
            let val: serde_json::Value =
                serde_json::from_slice(&body).context("invalid request")?;
            let id = val.get("id").and_then(|v| v.as_str()).context("missing 'id'")?;
            let title = val.get("title").and_then(|v| v.as_str());
            let description = val.get("description").and_then(|v| v.as_str());
            let (manifest, dir) = apps::init_app(id, title, description)?;
            state.events.emit(
                "app_reloaded",
                caller,
                serde_json::json!({ "app": manifest.id }),
            );
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "app": manifest, "path": dir.display().to_string() }),
            )));
        }
        (Method::POST, "/apps/fork") => {
            let val: serde_json::Value =
                serde_json::from_slice(&body).context("invalid request")?;
            let from = val.get("from").and_then(|v| v.as_str()).context("missing 'from'")?;
            let to = val.get("to").and_then(|v| v.as_str()).context("missing 'to'")?;
            let title = val.get("title").and_then(|v| v.as_str());
            let (manifest, dir) = apps::fork_app(from, to, title)?;
            state.events.emit(
                "app_reloaded",
                caller,
                serde_json::json!({ "app": manifest.id, "forked_from": from }),
            );
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "app": manifest, "path": dir.display().to_string() }),
            )));
        }
        (Method::POST, "/apps/remove") => {
            let val: serde_json::Value =
                serde_json::from_slice(&body).context("invalid request")?;
            let id = val.get("id").and_then(|v| v.as_str()).context("missing 'id'")?;
            let removed = apps::remove_app(id)?;
            if removed {
                state.events.emit(
                    "app_reloaded",
                    caller,
                    serde_json::json!({ "app": id, "removed": true }),
                );
            }
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "removed": removed }),
            )));
        }
        (Method::POST, "/ask") => {
            let val: serde_json::Value =
                serde_json::from_slice(&body).context("invalid /ask JSON")?;
            let app = val.get("app").and_then(|v| v.as_str()).unwrap_or("world");
            let prompt = val
                .get("prompt")
                .and_then(|v| v.as_str())
                .context("missing 'prompt'")?;
            let ctx = val
                .get("context")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            let rec = apps::create_ask(
                Some(app.to_string()),
                prompt.to_string(),
                ctx,
                Some(caller.to_string()),
            )?;
            state.events.emit(
                "ask_created",
                caller,
                serde_json::to_value(&rec).unwrap_or_default(),
            );
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "ask": rec }),
            )));
        }
        (Method::GET, "/asks") => {
            let list = apps::list_asks(false, 50)?;
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "asks": list }),
            )));
        }
        (Method::GET, "/approvals") => {
            let list = apps::list_approvals(false)?;
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "approvals": list }),
            )));
        }
        (Method::POST, "/approvals") => {
            let val: serde_json::Value =
                serde_json::from_slice(&body).context("invalid approval JSON")?;
            let action = val
                .get("action")
                .and_then(|v| v.as_str())
                .context("missing 'action'")?
                .to_string();
            let app = val.get("app").and_then(|v| v.as_str()).map(|s| s.to_string());
            let detail = val
                .get("detail")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            let rec = apps::create_approval(app, action, detail, Some(caller.to_string()))?;
            state.events.emit(
                "approval_requested",
                caller,
                serde_json::to_value(&rec).unwrap_or_default(),
            );
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "approval": rec }),
            )));
        }
        (Method::GET, "/captures") => {
            let list = apps::list_api_captures(60)?;
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "captures": list }),
            )));
        }
        (Method::GET, p) if p.starts_with("/captures/") => {
            let needle = p
                .trim_start_matches("/captures/")
                .trim_matches('/')
                .to_lowercase();
            let mut list = apps::list_api_captures(100)?;
            list.retain(|c| {
                c.host.to_lowercase().contains(&needle) || c.id.to_lowercase().contains(&needle)
            });
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "captures": list }),
            )));
        }
        (Method::POST, "/captures") => {
            let val: serde_json::Value =
                serde_json::from_slice(&body).context("invalid capture JSON")?;
            let host = val
                .get("host")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let title = val
                .get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let page_url = val
                .get("page_url")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let merge = val.get("merge").and_then(|v| v.as_bool()).unwrap_or(true);
            let endpoints: Vec<apps::CapturedEndpoint> = val
                .get("endpoints")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let cap = apps::upsert_api_capture(host, title, page_url, endpoints, merge)?;
            state.events.emit(
                "api_captured",
                caller,
                serde_json::json!({
                    "id": cap.id,
                    "host": cap.host,
                    "count": cap.endpoints.len(),
                }),
            );
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "capture": cap }),
            )));
        }
        _ => {}
    }

    // Dynamic prefix routes: /apps/<id>/..., /state/<id>, /asks/<id>/reply, /activities/<id>, /approvals/<id>/(approve|deny)
    if let Some(rest) = path.strip_prefix("/state/") {
        let app_id = rest.trim_matches('/');
        if !app_id.is_empty() && !app_id.contains('/') {
            return match method {
                Method::GET => {
                    let val = apps::get_state(app_id)?;
                    Ok(Some(json_resp(
                        StatusCode::OK,
                        &serde_json::json!({ "ok": true, "app": app_id, "state": val }),
                    )))
                }
                Method::PUT | Method::POST => {
                    let val: serde_json::Value =
                        serde_json::from_slice(&body).context("invalid state JSON")?;
                    let saved = apps::set_state(app_id, val)?;
                    state.events.emit(
                        "state_changed",
                        caller,
                        serde_json::json!({ "app": app_id, "state": saved }),
                    );
                    Ok(Some(json_resp(
                        StatusCode::OK,
                        &serde_json::json!({ "ok": true, "app": app_id, "state": saved }),
                    )))
                }
                Method::PATCH => {
                    let patch: serde_json::Value =
                        serde_json::from_slice(&body).context("invalid patch JSON")?;
                    let saved = apps::patch_state(app_id, patch)?;
                    state.events.emit(
                        "state_changed",
                        caller,
                        serde_json::json!({ "app": app_id, "state": saved }),
                    );
                    Ok(Some(json_resp(
                        StatusCode::OK,
                        &serde_json::json!({ "ok": true, "app": app_id, "state": saved }),
                    )))
                }
                _ => Ok(None),
            };
        }
    }

    if let Some(rest) = path.strip_prefix("/asks/") {
        if let Some(id) = rest.strip_suffix("/reply") {
            if method == Method::POST {
                let val: serde_json::Value =
                    serde_json::from_slice(&body).context("invalid reply JSON")?;
                let reply = val
                    .get("reply")
                    .and_then(|v| v.as_str())
                    .context("missing 'reply'")?;
                let rec = apps::reply_ask(id, reply.to_string())?;
                state.events.emit(
                    "ask_replied",
                    caller,
                    serde_json::to_value(&rec).unwrap_or_default(),
                );
                return Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({ "ok": true, "ask": rec }),
                )));
            }
        }
    }

    if let Some(id) = path.strip_prefix("/activities/") {
        if method == Method::DELETE && !id.is_empty() && !id.contains('/') {
            let removed = apps::remove_activity(id)?;
            state.events.emit(
                "activity_updated",
                caller,
                serde_json::json!({ "id": id, "removed": removed }),
            );
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "removed": removed }),
            )));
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
                return Ok(Some(err_resp(
                    StatusCode::NOT_FOUND,
                    format!("approval '{apr_id}' not found"),
                )));
            };
            if let Ok(resolved) = crate::activities::resolve_activities_for_approval(apr_id, approved) {
                for act in resolved {
                    let act_payload = serde_json::json!({
                        "id": act.id,
                        "title": act.title,
                        "status": act.status,
                        "progress": act.progress,
                        "display_id": act.display_id,
                        "approval_id": act.approval_id,
                        "needs_human": act.needs_human,
                        "tone": act.tone,
                    });
                    state.events.emit("activity_updated", caller, act_payload.clone());
                    if let Some(ref url) = act.webhook_url {
                        apps::dispatch_single_webhook(url, "activity_updated", act_payload);
                    }
                }
            }
            state.events.emit(
                "approval_decided",
                caller,
                serde_json::to_value(&rec).unwrap_or_default(),
            );
            return Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "approval": rec }),
            )));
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
                let msg = val
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("checkpoint");
                let commit = apps::checkpoint_app(app_id, msg)?;
                return Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({ "ok": true, "commit": commit }),
                )));
            }
            if method == Method::POST && sub == "undo" {
                let summary = apps::undo_app(app_id)?;
                state.events.emit(
                    "app_reloaded",
                    caller,
                    serde_json::json!({ "app": app_id, "undone": true }),
                );
                return Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({ "ok": true, "summary": summary }),
                )));
            }
            if method == Method::GET && sub == "history" {
                let commits = apps::app_history(app_id, 30)?;
                return Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({ "ok": true, "commits": commits }),
                )));
            }
            if method == Method::POST && sub == "reveal" {
                let dir = apps::app_dir(app_id)?;
                if !dir.is_dir() {
                    return Ok(Some(err_resp(
                        StatusCode::NOT_FOUND,
                        format!("app '{app_id}' not found"),
                    )));
                }
                #[cfg(target_os = "macos")]
                {
                    let _ = std::process::Command::new("open").arg(&dir).spawn();
                }
                #[cfg(target_os = "linux")]
                {
                    let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                }
                return Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({
                        "ok": true,
                        "path": dir.display().to_string(),
                    }),
                )));
            }
            if method == Method::GET || method == Method::HEAD {
                let rel = if sub.is_empty() { "index.html" } else { sub };
                let Some((file_path, ct)) = apps::resolve_app_asset(app_id, rel)? else {
                    return Ok(Some(err_resp(
                        StatusCode::NOT_FOUND,
                        format!("app file not found: {rel}"),
                    )));
                };
                let raw = std::fs::read(&file_path)
                    .with_context(|| format!("failed to read {}", file_path.display()))?;
                let payload = if ct.starts_with("text/html") {
                    let s = String::from_utf8_lossy(&raw);
                    apps::inject_sdk_into_html(app_id, &s).into_bytes()
                } else {
                    raw
                };
                let body_bytes = if method == Method::HEAD {
                    Bytes::new()
                } else {
                    Bytes::from(payload)
                };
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
