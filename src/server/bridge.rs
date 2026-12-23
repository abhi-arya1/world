//! Localhost/Unix bridge HTTP handler, SSE stream, and Streamable HTTP MCP endpoint.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Limited, StreamBody};
use hyper::body::Frame;
use hyper::{Method, Response, StatusCode};
use serde::Serialize;
use tokio_stream::wrappers::ReceiverStream;

use super::security::{
    attach_bridge_cors, bridge_resp, constant_time_eq, is_allowed_bridge_origin,
    is_bridge_query_token_route, is_valid_loopback_host,
};
use super::{
    RespBody, ServerState, TransportKind, dispatch, dispatch_v05, full_body, json_resp,
};
use crate::apps;
use crate::config;
use crate::events::EventBus;
use crate::mods;
use crate::platform::DesktopDriver;
use crate::sdk;
use crate::types::{
    BRIDGE_TOKEN_HEADER, ErrorResponse, EventEmitRequest, EventEmitResponse, MAX_BODY_BYTES,
};

pub(super) fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

pub(super) fn sse_events_response(bus: Arc<EventBus>) -> Response<RespBody> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Frame<Bytes>, std::convert::Infallible>>(64);
    let mut sub = bus.subscribe();
    tokio::spawn(async move {
        let _ = tx.send(Ok(Frame::data(Bytes::from_static(b": connected\n\n")))).await;
        let mut ping = tokio::time::interval(Duration::from_secs(20));
        loop {
            tokio::select! {
                ev = sub.recv() => {
                    match ev {
                        Ok(record) => {
                            if let Ok(json) = serde_json::to_string(&record) {
                                let chunk = format!("data: {json}\n\n");
                                if tx.send(Ok(Frame::data(Bytes::from(chunk)))).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = ping.tick() => {
                    if tx.send(Ok(Frame::data(Bytes::from_static(b": keepalive\n\n")))).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let stream = ReceiverStream::new(rx);
    let body = StreamBody::new(stream).boxed();
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream; charset=utf-8")
        .header("cache-control", "no-cache")
        .header("connection", "keep-alive")
        .body(body)
        .unwrap()
}

fn bridge_json<T: Serialize>(
    code: StatusCode,
    val: &T,
    origin: Option<&str>,
) -> Response<RespBody> {
    let bytes = serde_json::to_vec(val)
        .unwrap_or_else(|_| br#"{"ok":false,"error":"encode"}"#.to_vec());
    bridge_resp(code, "application/json", bytes, origin)
}

pub(super) async fn handle_bridge_request(
    state: Arc<ServerState>,
    transport: TransportKind,
    method: Method,
    path: &str,
    query: &str,
    headers: &hyper::HeaderMap,
    body_stream: hyper::body::Incoming,
) -> Response<RespBody> {
    let origin = headers
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    // Reject WebSocket/HTTP upgrade attempts on the bridge.
    if headers.contains_key("upgrade") {
        return bridge_json(
            StatusCode::FORBIDDEN,
            &ErrorResponse { ok: false, error: "upgrade requests rejected".into() },
            None,
        );
    }

    // Strict Host validation on TCP 127.0.0.1:47832 to defeat DNS rebinding.
    if transport == TransportKind::LocalBridge {
        let host_hdr = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
        if !is_valid_loopback_host(host_hdr) {
            return bridge_json(
                StatusCode::FORBIDDEN,
                &ErrorResponse { ok: false, error: "invalid Host header for localhost bridge".into() },
                None,
            );
        }
    }

    if method == Method::OPTIONS {
        if let Some(ref o) = origin {
            if !is_allowed_bridge_origin(o) {
                return bridge_json(
                    StatusCode::FORBIDDEN,
                    &ErrorResponse { ok: false, error: "cross-origin request rejected".into() },
                    None,
                );
            }
        }
        return bridge_resp(StatusCode::NO_CONTENT, "text/plain", Vec::new(), origin.as_deref());
    }

    // On TCP 127.0.0.1:47832, reject untrusted browser origins outright and require bridge_token.
    if transport == TransportKind::LocalBridge {
        if let Some(ref o) = origin {
            if !is_allowed_bridge_origin(o) {
                return bridge_json(
                    StatusCode::FORBIDDEN,
                    &ErrorResponse { ok: false, error: "cross-origin browser requests rejected".into() },
                    None,
                );
            }
        }

        let header_tok = headers
            .get(BRIDGE_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok());
        let supplied = match header_tok {
            Some(t) => Some(t),
            None if is_bridge_query_token_route(&method, path) => query_param(query, "token"),
            None => None,
        };
        if !supplied.is_some_and(|s| constant_time_eq(s.as_bytes(), state.bridge_token.as_bytes())) {
            return bridge_json(
                StatusCode::UNAUTHORIZED,
                &ErrorResponse { ok: false, error: "invalid or missing x-world-token".into() },
                origin.as_deref(),
            );
        }
    }
    // Note: TransportKind::LocalBridgeUnix (~/.world/bridge.sock, mode 0600) is OS-user-authenticated.

    // World v0.5 shell, SDK, and SSE stream
    if (method == Method::GET || method == Method::HEAD)
        && (path == "/" || path == "/ui" || path == "/app")
    {
        return bridge_resp(
            StatusCode::OK,
            "text/html; charset=utf-8",
            crate::web_ui::render_surface_host_html().as_bytes().to_vec(),
            origin.as_deref(),
        );
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/world.css" {
        let combined = match apps::read_theme_css() {
            Some(user_css) if !user_css.trim().is_empty() => {
                format!("{}\n/* --- user theme.css --- */\n{}\n", sdk::WORLD_CSS, user_css)
            }
            _ => sdk::WORLD_CSS.to_string(),
        };
        return bridge_resp(
            StatusCode::OK,
            "text/css; charset=utf-8",
            combined.into_bytes(),
            origin.as_deref(),
        );
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/theme.css" {
        let css = apps::read_theme_css().unwrap_or_default();
        return bridge_resp(
            StatusCode::OK,
            "text/css; charset=utf-8",
            css.into_bytes(),
            origin.as_deref(),
        );
    }
    if (method == Method::GET || method == Method::HEAD) && path == "/sdk/world.js" {
        return bridge_resp(
            StatusCode::OK,
            "application/javascript; charset=utf-8",
            sdk::WORLD_JS.as_bytes().to_vec(),
            origin.as_deref(),
        );
    }
    if method == Method::GET && path == "/events/stream" {
        return attach_bridge_cors(sse_events_response(state.events.clone()), origin.as_deref());
    }

    if path == "/apps"
        || path.starts_with("/apps/")
        || path.starts_with("/state/")
        || path == "/ask"
        || path == "/asks"
        || path.starts_with("/asks/")
        || path == "/webhooks"
        || path.starts_with("/webhooks/")
        || path == "/activities"
        || path.starts_with("/activities/")
        || path == "/approvals"
        || path.starts_with("/approvals/")
        || path == "/captures"
        || path.starts_with("/captures/")
        || path == "/browser/fetch"
        || path == "/browser/jobs/next"
        || path.starts_with("/browser/jobs/")
        || path == "/displays"
        || path.starts_with("/displays/")
        || path == "/widgets"
        || path.starts_with("/widgets/")
        || path == "/notifications"
        || path.starts_with("/notifications/")
        || path == "/push/devices"
        || path.starts_with("/push/devices/")
        || path == "/me"
        || path == "/snapshot"
        || path == "/events/emit"
    {
        let body_bytes = match Limited::new(body_stream, MAX_BODY_BYTES).collect().await {
            Ok(b) => b.to_bytes(),
            Err(e) => {
                let msg = format!("{e}");
                let code = if msg.contains("length limit") {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                };
                return bridge_json(
                    code,
                    &ErrorResponse { ok: false, error: format!("body error: {msg}") },
                    origin.as_deref(),
                );
            }
        };
        let caller = if transport == TransportKind::LocalBridgeUnix {
            "local-bridge-unix".to_string()
        } else {
            "local-bridge".to_string()
        };
        return match dispatch_v05(state, method, path, body_bytes, caller).await {
            Ok(Some(r)) => attach_bridge_cors(r, origin.as_deref()),
            Ok(None) => bridge_json(
                StatusCode::NOT_FOUND,
                &ErrorResponse { ok: false, error: format!("unknown route {path}") },
                origin.as_deref(),
            ),
            Err(e) => bridge_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                &ErrorResponse { ok: false, error: format!("{e:#}") },
                origin.as_deref(),
            ),
        };
    }

    handle_bridge_request_authed(state, method, path, query, origin.as_deref(), body_stream).await
}

pub(super) async fn handle_bridge_request_authed(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    query: &str,
    origin: Option<&str>,
    body_stream: hyper::body::Incoming,
) -> Response<RespBody> {
    let body = match Limited::new(body_stream, MAX_BODY_BYTES).collect().await {
        Ok(b) => b.to_bytes(),
        Err(e) => {
            let msg = format!("{e}");
            let code = if msg.contains("length limit") {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            return bridge_json(
                code,
                &ErrorResponse { ok: false, error: format!("body error: {msg}") },
                origin,
            );
        }
    };

    match (method.clone(), path) {
        (Method::GET, "/" | "/ui" | "/app") => {
            let html = crate::web_ui::render_surface_host_html();
            bridge_resp(
                StatusCode::OK,
                "text/html; charset=utf-8",
                html.as_bytes().to_vec(),
                origin,
            )
        }
        (Method::GET, "/status" | "/mods")
        | (
            Method::POST,
            "/mods/init" | "/mods/toggle" | "/mods/remove" | "/events/poll" | "/events/emit",
        ) => {
            match dispatch(state.clone(), method, path, body, "local-bridge".into(), None).await {
                Ok(r) => attach_bridge_cors(r, origin),
                Err(e) => bridge_json(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &ErrorResponse { ok: false, error: format!("{e:#}") },
                    origin,
                ),
            }
        }
        (Method::GET, "/bridge/mods/browser") => {
            let url_filter = query_param(query, "url");
            match mods::browser_bundle(url_filter) {
                Ok((version, bundle)) => bridge_json(
                    StatusCode::OK,
                    &serde_json::json!({ "ok": true, "version": version, "mods": bundle }),
                    origin,
                ),
                Err(e) => bridge_json(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &ErrorResponse { ok: false, error: format!("{e:#}") },
                    origin,
                ),
            }
        }
        (Method::POST, "/bridge/emit") => {
            let req: EventEmitRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => {
                    return bridge_json(
                        StatusCode::BAD_REQUEST,
                        &ErrorResponse { ok: false, error: format!("{e}") },
                        origin,
                    );
                }
            };
            let src = req.source.unwrap_or_else(|| "bridge".to_string());
            let ev = state.events.emit(req.kind.trim(), &src, req.data);
            bridge_json(StatusCode::OK, &EventEmitResponse { ok: true, event: ev }, origin)
        }
        (Method::POST, "/bridge/clipboard") => {
            let val: serde_json::Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(e) => {
                    return bridge_json(
                        StatusCode::BAD_REQUEST,
                        &ErrorResponse { ok: false, error: format!("{e}") },
                        origin,
                    );
                }
            };
            let text = val.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let driver = state.driver.clone();
            let res = tokio::task::spawn_blocking(move || driver.clipboard_set(&text)).await;
            match res {
                Ok(Ok(())) => bridge_json(StatusCode::OK, &serde_json::json!({ "ok": true }), origin),
                _ => bridge_json(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &ErrorResponse { ok: false, error: "clipboard write failed".into() },
                    origin,
                ),
            }
        }
        _ => bridge_json(
            StatusCode::NOT_FOUND,
            &ErrorResponse { ok: false, error: format!("unknown bridge route {path}") },
            origin,
        ),
    }
}

fn is_mcp_http_enabled() -> bool {
    if let Ok(v) = std::env::var("WORLD_MCP_HTTP") {
        let low = v.trim().to_ascii_lowercase();
        if matches!(low.as_str(), "1" | "true" | "yes" | "on") {
            return true;
        }
        if matches!(low.as_str(), "0" | "false" | "no" | "off") {
            return false;
        }
    }
    let path = config::settings_path();
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(b) = val.get("mcp_http_enabled").and_then(|v| v.as_bool()) {
                return b;
            }
        }
    }
    false
}

/// Streamable HTTP MCP handler at `POST /mcp` (also handles `GET /mcp` status/info and `DELETE /mcp`).
/// Gated by `mcp_http_enabled: true` in `~/.world/settings.json` (or `WORLD_MCP_HTTP=1`).
/// Authentication is already enforced by the transport layer (Tailscale Serve owner-only identity or local Unix socket).
pub(super) async fn handle_mcp_http(
    state: Arc<ServerState>,
    method: Method,
    body_stream: hyper::body::Incoming,
) -> Response<RespBody> {
    if !is_mcp_http_enabled() {
        return json_resp(
            StatusCode::FORBIDDEN,
            &serde_json::json!({
                "ok": false,
                "error": "mcp_http_disabled",
                "hint": "Enable HTTP MCP Endpoint (/mcp) in World.app Settings -> Server -> Tailscale (or set mcp_http_enabled: true in ~/.world/settings.json)."
            }),
        );
    }

    match method {
        Method::GET | Method::HEAD => {
            let body = if method == Method::HEAD {
                Bytes::new()
            } else {
                serde_json::to_vec(&serde_json::json!({
                    "ok": true,
                    "protocol": "mcp-streamable-http",
                    "protocolVersion": "2024-11-05",
                    "server": "world",
                    "version": env!("CARGO_PKG_VERSION"),
                    "hostname": state.hostname,
                    "exec_enabled": state.exec_enabled,
                }))
                .unwrap_or_default()
                .into()
            };
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/json; charset=utf-8")
                .header("cache-control", "no-store")
                .body(full_body(body))
                .unwrap()
        }
        Method::DELETE => Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(full_body(Bytes::new()))
            .unwrap(),
        Method::POST => {
            let body_bytes = match Limited::new(body_stream, MAX_BODY_BYTES).collect().await {
                Ok(b) => b.to_bytes(),
                Err(e) => {
                    return json_resp(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": serde_json::Value::Null,
                            "error": { "code": -32700, "message": format!("body read failed: {e}") }
                        }),
                    );
                }
            };
            let req_val: serde_json::Value = match serde_json::from_slice(&body_bytes) {
                Ok(v) => v,
                Err(e) => {
                    return json_resp(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": serde_json::Value::Null,
                            "error": { "code": -32700, "message": format!("parse error: {e}") }
                        }),
                    );
                }
            };

            let timeout = Duration::from_secs(60);
            let expose_fs = state.exec_enabled;

            if let Some(arr) = req_val.as_array() {
                let mut out = Vec::new();
                for item in arr {
                    if let Some(resp) = crate::mcp::handle_jsonrpc_request(
                        item,
                        None,
                        timeout,
                        false,
                        expose_fs,
                    )
                    .await
                    {
                        out.push(resp);
                    }
                }
                if out.is_empty() {
                    return Response::builder()
                        .status(StatusCode::ACCEPTED)
                        .body(full_body(Bytes::new()))
                        .unwrap();
                }
                return json_resp(StatusCode::OK, &serde_json::Value::Array(out));
            }

            match crate::mcp::handle_jsonrpc_request(
                &req_val,
                None,
                timeout,
                false,
                expose_fs,
            )
            .await
            {
                Some(resp) => json_resp(StatusCode::OK, &resp),
                None => Response::builder()
                    .status(StatusCode::ACCEPTED)
                    .body(full_body(Bytes::new()))
                    .unwrap(),
            }
        }
        _ => Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .header("allow", "POST, GET, DELETE, OPTIONS")
            .body(full_body(Bytes::new()))
            .unwrap(),
    }
}
