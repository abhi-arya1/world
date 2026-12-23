//! Web / CDP routes (`/web/dom`, `/web/eval`, `/web/click`, `/web/fill`)
//! and Chrome extension browser-fetch routes (`/browser/fetch`, `/browser/jobs/*`).

use super::displays_routes::{
    check_and_handoff_if_sensitive, check_approve_action_gate, check_display_control_locked,
};
use super::fs_routes::BrowserFetchJob;
use super::{RespBody, ServerState, err_resp, json_resp};
use crate::platform::{DesktopDriver, cdp};
use crate::types::Step;
use anyhow::{Context, Result};
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_DOM_LIMIT: usize = 120;
const MAX_DOM_LIMIT: usize = 500;
const PAGE_TEXT_MAX_CHARS: usize = 12_000;
const BROWSER_FETCH_DEFAULT_TIMEOUT_MS: u64 = 15_000;
const BROWSER_FETCH_MIN_TIMEOUT_MS: u64 = 1_000;
const BROWSER_FETCH_MAX_TIMEOUT_MS: u64 = 60_000;
const BROWSER_JOB_LONG_POLL_SECS: u64 = 20;

#[derive(Debug, Default, Deserialize)]
struct WebDomRequest {
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    text: bool,
}

#[derive(Debug, Deserialize)]
struct WebEvalRequest {
    expr: String,
}

#[derive(Debug, Deserialize)]
struct WebClickRequest {
    selector: String,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct WebFillRequest {
    selector: String,
    #[serde(alias = "text")]
    value: String,
    #[serde(default)]
    enter: bool,
}

/// Resolve the active Chrome DevTools Protocol port for either a targeted virtual display
/// or the main desktop driver's active Chromium window.
pub(super) fn resolve_cdp_port(
    state: &ServerState,
    driver: &dyn DesktopDriver,
    target_display: Option<&str>,
) -> std::result::Result<u16, (StatusCode, String)> {
    if let Some(did) = target_display {
        if let Some(port) = state.displays.cdp_port_for_display(did) {
            return Ok(port);
        }
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "display '{did}' has no active Chrome DevTools Protocol (CDP) port; open a URL in this display first (e.g. `world open -D {did} https://...`)"
            ),
        ));
    }

    let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
    let pid = active
        .as_ref()
        .filter(|w| cdp::is_chromium_app(&w.app))
        .map(|w| w.pid);
    if let Some(port) = cdp::detect_port_for_windows(pid, &wins) {
        return Ok(port);
    }

    Err((
        StatusCode::SERVICE_UNAVAILABLE,
        "no active Chromium window with Chrome DevTools Protocol (CDP) found; launch Chrome with --remote-debugging-port or open a URL in a virtual display (`world display new` + `world open -D <id> <url>`)".to_string(),
    ))
}

/// Best-effort lookup of a DOM element's visible text, aria-label, type, name, and placeholder via CDP
/// so display policies (`--approve-actions` and `--redact-secrets`) can inspect the real target before clicking/filling.
fn resolve_web_element_label(port: u16, selector: &str) -> Option<String> {
    let sel_json = serde_json::to_string(selector).ok()?;
    let expr = format!(
        r#"(function(){{
          const el = document.querySelector({sel_json});
          if (!el) return "";
          const parts = [
            el.getAttribute("type") || "",
            el.getAttribute("aria-label") || "",
            el.getAttribute("name") || "",
            el.getAttribute("placeholder") || "",
            el.getAttribute("title") || "",
            (el.innerText || el.value || "").slice(0, 120)
          ].filter(Boolean);
          return parts.join(" ").replace(/s+/g, " ").trim();
        }})()"#
    );
    cdp::eval_on_port(port, &expr)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
}

/// Dispatch `/web/dom`, `/web/eval`, `/web/click`, and `/web/fill`.
/// Returns `Ok(None)` when the path/method does not belong to this module.
pub(super) async fn dispatch_web(
    state: Arc<ServerState>,
    driver: Arc<dyn DesktopDriver>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: &str,
    target_display: Option<&str>,
) -> Result<Option<Response<RespBody>>> {
    if method != Method::POST || !path.starts_with("/web/") {
        return Ok(None);
    }
    if let Some(did) = target_display {
        state.displays.touch_activity(did, Some(path));
    }

    match path {
        "/web/dom" => {
            let req: WebDomRequest = if body.is_empty() {
                WebDomRequest::default()
            } else {
                serde_json::from_slice(&body).context("invalid JSON for POST /web/dom")?
            };
            let port = match resolve_cdp_port(&state, &*driver, target_display) {
                Ok(p) => p,
                Err((code, msg)) => return Ok(Some(err_resp(code, msg))),
            };
            let limit = req.limit.unwrap_or(DEFAULT_DOM_LIMIT).clamp(1, MAX_DOM_LIMIT);
            let query = req.query;
            let want_text = req.text;
            let (controls, page_url, page_title, page_text) =
                tokio::task::spawn_blocking(move || -> Result<_> {
                    let controls = cdp::list_ax_on_port(port, query.as_deref(), limit)?;
                    let (page_url, page_title, page_text) = if want_text {
                        match cdp::read_page_text(port, None, PAGE_TEXT_MAX_CHARS) {
                            Ok((u, t, txt)) => (
                                (!u.is_empty()).then_some(u),
                                (!t.is_empty()).then_some(t),
                                Some(txt),
                            ),
                            Err(_) => (None, None, None),
                        }
                    } else {
                        match cdp::read_page_meta(port, None) {
                            Ok((u, t)) => (
                                (!u.is_empty()).then_some(u),
                                (!t.is_empty()).then_some(t),
                                None,
                            ),
                            Err(_) => (None, None, None),
                        }
                    };
                    Ok((controls, page_url, page_title, page_text))
                })
                .await??;
            let handoff = target_display.and_then(|did| {
                check_and_handoff_if_sensitive(
                    &state,
                    did,
                    page_url.as_deref(),
                    page_title.as_deref(),
                    &controls,
                )
            });
            let mut res = serde_json::json!({
                "ok": true,
                "cdp_port": port,
                "controls": controls,
                "page_url": page_url,
                "page_title": page_title,
                "page_text": page_text,
            });
            if let Some(sig) = handoff {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("secret_handoff".into(), serde_json::Value::Bool(true));
                    obj.insert("secret_handoff_kind".into(), serde_json::Value::String(sig.kind));
                    obj.insert("secret_handoff_reason".into(), serde_json::Value::String(sig.reason));
                    obj.insert("control".into(), serde_json::Value::String("human".into()));
                }
            }
            Ok(Some(json_resp(StatusCode::OK, &res)))
        }
        "/web/eval" => {
            let req: WebEvalRequest =
                serde_json::from_slice(&body).context("invalid JSON for POST /web/eval")?;
            let expr = req.expr.trim().to_string();
            if expr.is_empty() {
                return Ok(Some(err_resp(
                    StatusCode::BAD_REQUEST,
                    "expr cannot be empty",
                )));
            }
            let port = match resolve_cdp_port(&state, &*driver, target_display) {
                Ok(p) => p,
                Err((code, msg)) => return Ok(Some(err_resp(code, msg))),
            };
            let result = tokio::task::spawn_blocking(move || cdp::eval_on_port(port, &expr))
                .await??;
            Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({
                    "ok": true,
                    "cdp_port": port,
                    "result": result,
                }),
            )))
        }
        "/web/click" => {
            if let Some(locked) = check_display_control_locked(&state, target_display) {
                return Ok(Some(locked));
            }
            let req: WebClickRequest =
                serde_json::from_slice(&body).context("invalid JSON for POST /web/click")?;
            let selector = req.selector.trim().to_string();
            if selector.is_empty() {
                return Ok(Some(err_resp(
                    StatusCode::BAD_REQUEST,
                    "selector cannot be empty",
                )));
            }
            let port = match resolve_cdp_port(&state, &*driver, target_display) {
                Ok(p) => p,
                Err((code, msg)) => return Ok(Some(err_resp(code, msg))),
            };
            if let Some(did) = target_display {
                let policy = state.displays.policy_for_display(did);
                let has_approve = policy.as_ref().is_some_and(|p| !p.approve_actions.is_empty());
                let has_redact = policy.as_ref().is_some_and(|p| p.redact_secrets);
                if has_approve || has_redact {
                    let sel_probe = selector.clone();
                    let probe_label = tokio::task::spawn_blocking(move || {
                        resolve_web_element_label(port, &sel_probe)
                    })
                    .await
                    .ok()
                    .flatten();
                    let combined_label = match probe_label {
                        Some(ref txt) if !txt.is_empty() => format!("{selector} {txt}"),
                        _ => selector.clone(),
                    };
                    if has_redact {
                        let synthetic = crate::types::ControlInfo {
                            id: "web:click".to_string(),
                            role: "button".to_string(),
                            name: combined_label.clone(),
                            enabled: true,
                            focused: false,
                            bounds: None,
                            selector: Some(selector.clone()),
                        };
                        if let Some(sig) = check_and_handoff_if_sensitive(
                            &state,
                            did,
                            None,
                            None,
                            &[synthetic],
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
                    if let Some(resp) = check_approve_action_gate(
                        &state,
                        did,
                        caller,
                        "web_click",
                        &combined_label,
                        serde_json::json!({ "selector": selector, "port": port }),
                    ) {
                        return Ok(Some(resp));
                    }
                }
            }
            let sel_for_task = selector.clone();
            let timeout_ms = req.timeout_ms;
            tokio::task::spawn_blocking(move || -> Result<()> {
                let mut session = cdp::CdpWebSession::connect_on_port(port, None, 0)?;
                if let Some(ms) = timeout_ms {
                    session.run_step(&Step::WebWait {
                        selector: sel_for_task.clone(),
                        timeout_ms: ms,
                    })?;
                }
                session.run_step(&Step::WebClick {
                    selector: sel_for_task,
                })?;
                Ok(())
            })
            .await??;
            Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({
                    "ok": true,
                    "cdp_port": port,
                    "selector": selector,
                }),
            )))
        }
        "/web/fill" => {
            if let Some(locked) = check_display_control_locked(&state, target_display) {
                return Ok(Some(locked));
            }
            let req: WebFillRequest =
                serde_json::from_slice(&body).context("invalid JSON for POST /web/fill")?;
            let selector = req.selector.trim().to_string();
            if selector.is_empty() {
                return Ok(Some(err_resp(
                    StatusCode::BAD_REQUEST,
                    "selector cannot be empty",
                )));
            }
            let port = match resolve_cdp_port(&state, &*driver, target_display) {
                Ok(p) => p,
                Err((code, msg)) => return Ok(Some(err_resp(code, msg))),
            };
            if let Some(did) = target_display {
                if state
                    .displays
                    .policy_for_display(did)
                    .is_some_and(|p| p.redact_secrets)
                {
                    let sel_probe = selector.clone();
                    let probe_label = tokio::task::spawn_blocking(move || {
                        resolve_web_element_label(port, &sel_probe)
                    })
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                    let synthetic = crate::types::ControlInfo {
                        id: "web:fill".to_string(),
                        role: "textbox".to_string(),
                        name: probe_label,
                        enabled: true,
                        focused: false,
                        bounds: None,
                        selector: Some(selector.clone()),
                    };
                    if let Some(sig) = check_and_handoff_if_sensitive(
                        &state,
                        did,
                        None,
                        None,
                        &[synthetic],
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
            let sel_for_task = selector.clone();
            let text = req.value;
            let enter = req.enter;
            tokio::task::spawn_blocking(move || -> Result<()> {
                let mut session = cdp::CdpWebSession::connect_on_port(port, None, 0)?;
                session.run_step(&Step::WebFill {
                    selector: sel_for_task,
                    text,
                    enter,
                })?;
                Ok(())
            })
            .await??;
            Ok(Some(json_resp(
                StatusCode::OK,
                &serde_json::json!({
                    "ok": true,
                    "cdp_port": port,
                    "selector": selector,
                }),
            )))
        }
        _ => Ok(None),
    }
}

/// Dispatch Chrome-extension browser fetch routes (`/browser/fetch`, `/browser/jobs/*`).
pub(super) async fn dispatch_browser_fetch(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
) -> Result<Option<Response<RespBody>>> {
    if method == Method::POST && path == "/browser/fetch" {
        let val: serde_json::Value =
            serde_json::from_slice(&body).context("invalid browser fetch JSON")?;
        let url = val
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("missing 'url'")?
            .to_string();
        let method_str = val
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("GET")
            .to_uppercase();
        let headers: BTreeMap<String, String> = val
            .get("headers")
            .and_then(|v| v.as_object())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let req_body = val.get("body").map(|v| {
            if let Some(s) = v.as_str() {
                s.to_string()
            } else {
                v.to_string()
            }
        });
        let host_match = val
            .get("host_match")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let timeout_ms = val
            .get("timeout_ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(BROWSER_FETCH_DEFAULT_TIMEOUT_MS)
            .clamp(BROWSER_FETCH_MIN_TIMEOUT_MS, BROWSER_FETCH_MAX_TIMEOUT_MS);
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
        return match tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await {
            Ok(Ok(res)) => Ok(Some(json_resp(StatusCode::OK, &res))),
            _ => {
                state.browser_fetch.cancel(&job_id).await;
                Ok(Some(err_resp(
                    StatusCode::GATEWAY_TIMEOUT,
                    "browser_fetch timed out waiting for Chrome extension (is Chrome open with the World v0.6 extension loaded?)",
                )))
            }
        };
    }

    if method == Method::GET && path == "/browser/jobs/next" {
        let job = state
            .browser_fetch
            .next_job(Duration::from_secs(BROWSER_JOB_LONG_POLL_SECS))
            .await;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "job": job }),
        )));
    }

    if method == Method::POST && path.starts_with("/browser/jobs/") && path.ends_with("/reply") {
        let id = path
            .trim_start_matches("/browser/jobs/")
            .trim_end_matches("/reply")
            .trim_matches('/');
        let val: serde_json::Value =
            serde_json::from_slice(&body).context("invalid browser job reply JSON")?;
        let matched = state.browser_fetch.complete(id, val).await;
        return Ok(Some(json_resp(
            StatusCode::OK,
            &serde_json::json!({ "ok": true, "matched": matched }),
        )));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_request_deserialization_and_aliases() {
        let dom: WebDomRequest = serde_json::from_str(r#"{"query":"Sign in","limit":25,"text":true}"#).unwrap();
        assert_eq!(dom.query.as_deref(), Some("Sign in"));
        assert_eq!(dom.limit, Some(25));
        assert!(dom.text);

        let eval: WebEvalRequest = serde_json::from_str(r#"{"expr":"document.title"}"#).unwrap();
        assert_eq!(eval.expr, "document.title");

        let click: WebClickRequest = serde_json::from_str(r##"{"selector":"#submit","timeout_ms":1500}"##).unwrap();
        assert_eq!(click.selector, "#submit");
        assert_eq!(click.timeout_ms, Some(1500));

        // WebFillRequest accepts both "value" and "text" alias
        let fill_v: WebFillRequest = serde_json::from_str(r##"{"selector":"#email","value":"a@b.com","enter":true}"##).unwrap();
        assert_eq!(fill_v.value, "a@b.com");
        assert!(fill_v.enter);

        let fill_t: WebFillRequest = serde_json::from_str(r##"{"selector":"#email","text":"c@d.com"}"##).unwrap();
        assert_eq!(fill_t.value, "c@d.com");
        assert!(!fill_t.enter);
    }
}
