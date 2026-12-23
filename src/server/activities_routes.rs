//! Live Activities HTTP routes (`/activities` and `/activities/:id/*`).
//!
//! Exposes agent lifecycle endpoints (`GET /activities`, `POST /activities`,
//! `POST /activities/:id/update`, `POST /activities/:id/end`, `POST /activities/:id/token`)
//! and emits structured events on every state transition.

use super::{RespBody, ServerState, err_resp, json_resp};
use crate::activities::{
    self, EndActivityRequest, RegisterActivityTokenRequest, StartActivityRequest,
    UpdateActivityRequest,
};
use anyhow::{Context, Result};
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};
use std::sync::Arc;

/// Dispatch `/activities` and `/activities/:id/*` routes.
/// Returns `Ok(None)` when the path/method does not belong to this module.
pub(super) async fn dispatch_activities(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: &str,
) -> Result<Option<Response<RespBody>>> {
    if method == Method::POST && path == "/activities/push-to-start-token" {
        let req: RegisterActivityTokenRequest = serde_json::from_slice(&body)
            .context("invalid JSON for POST /activities/push-to-start-token")?;
        let entry = tokio::task::spawn_blocking(move || activities::register_push_to_start_token(req))
            .await
            .context("push-to-start token worker panicked")??;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "kind": "push_to_start",
                "sandbox": entry.sandbox,
                "device_name": entry.device_name,
                "has_push_secret": entry.push_secret.is_some(),
            }),
        )));
    }

    if method == Method::GET && path == "/activities" {
        let list = activities::list_activities()?;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "activities": list }),
        )));
    }

    if method == Method::POST && path == "/activities" {
        let req: StartActivityRequest =
            serde_json::from_slice(&body).context("invalid JSON for POST /activities")?;
        let (rec, delivery) = tokio::task::spawn_blocking(move || activities::start_activity(req))
            .await
            .context("activity start worker panicked")??;
        let ev_payload = serde_json::json!({
            "id": rec.id,
            "title": rec.title,
            "status": rec.status,
            "progress": rec.progress,
            "display_id": rec.display_id,
            "approval_id": rec.approval_id,
            "needs_human": rec.needs_human,
            "tone": rec.tone,
        });
        state.events.emit("activity_started", caller, ev_payload.clone());
        if let Some(ref url) = rec.webhook_url {
            crate::apps::dispatch_single_webhook(url, "activity_started", ev_payload);
        }
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "activity": rec,
                "delivery": delivery,
            }),
        )));
    }

    let Some(rest) = path.strip_prefix("/activities/") else {
        return Ok(None);
    };
    let (raw_id, sub) = rest.split_once('/').unwrap_or((rest, ""));
    if raw_id.is_empty() {
        return Ok(None);
    }

    if method == Method::GET && sub.is_empty() {
        return match activities::get_activity(raw_id)? {
            Some(rec) => Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({ "ok": true, "activity": rec }),
            ))),
            None => Ok(Some(err_resp(
                StatusCode::NOT_FOUND,
                format!("activity '{raw_id}' not found"),
            ))),
        };
    }

    if method == Method::POST && sub == "update" {
        let req: UpdateActivityRequest = if body.is_empty() {
            UpdateActivityRequest::default()
        } else {
            serde_json::from_slice(&body).context("invalid JSON for POST /activities/:id/update")?
        };
        let id = raw_id.to_string();
        let res = tokio::task::spawn_blocking(move || activities::update_activity(&id, req))
            .await
            .context("activity update worker panicked")?;
        return match res {
            Ok((rec, delivery)) => {
                let ev_payload = serde_json::json!({
                    "id": rec.id,
                    "title": rec.title,
                    "status": rec.status,
                    "progress": rec.progress,
                    "display_id": rec.display_id,
                    "approval_id": rec.approval_id,
                    "needs_human": rec.needs_human,
                    "tone": rec.tone,
                });
                state.events.emit("activity_updated", caller, ev_payload.clone());
                if let Some(ref url) = rec.webhook_url {
                    crate::apps::dispatch_single_webhook(url, "activity_updated", ev_payload);
                }
                Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({
                        "ok": true,
                        "activity": rec,
                        "delivery": delivery,
                    }),
                )))
            }
            Err(e) if e.to_string().contains("not found") => {
                Ok(Some(err_resp(StatusCode::NOT_FOUND, e.to_string())))
            }
            Err(e) => Err(e),
        };
    }

    if method == Method::POST && sub == "end" {
        let req: EndActivityRequest = if body.is_empty() {
            EndActivityRequest::default()
        } else {
            serde_json::from_slice(&body).context("invalid JSON for POST /activities/:id/end")?
        };
        let id = raw_id.to_string();
        let res = tokio::task::spawn_blocking(move || activities::end_activity(&id, req))
            .await
            .context("activity end worker panicked")?;
        return match res {
            Ok((rec, delivery)) => {
                let ev_payload = serde_json::json!({
                    "id": rec.id,
                    "title": rec.title,
                    "status": rec.status,
                    "tone": rec.tone,
                });
                state.events.emit("activity_ended", caller, ev_payload.clone());
                if let Some(ref url) = rec.webhook_url {
                    crate::apps::dispatch_single_webhook(url, "activity_ended", ev_payload);
                }
                Ok(Some(json_resp(
                    StatusCode::OK,
                    &serde_json::json!({
                        "ok": true,
                        "activity": rec,
                        "delivery": delivery,
                    }),
                )))
            }
            Err(e) if e.to_string().contains("not found") => {
                Ok(Some(err_resp(StatusCode::NOT_FOUND, e.to_string())))
            }
            Err(e) => Err(e),
        };
    }

    if method == Method::POST && sub == "token" {
        let req: RegisterActivityTokenRequest =
            serde_json::from_slice(&body).context("invalid JSON for POST /activities/:id/token")?;
        let id = raw_id.to_string();
        let tok = tokio::task::spawn_blocking(move || activities::register_activity_token(&id, req))
            .await
            .context("activity token worker panicked")??;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({
                "ok": true,
                "activity_id": raw_id,
                "sandbox": tok.sandbox,
                "device_name": tok.device_name,
                "has_push_secret": tok.push_secret.is_some(),
                "updated_at_ms": tok.updated_at_ms,
            }),
        )));
    }

    Ok(None)
}
