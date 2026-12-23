//! Built-in stdio MCP (Model Context Protocol) server for World (`world mcp`).
//!
//! Speaks JSON-RPC 2.0 over newline-delimited stdin/stdout so any MCP-compatible agent
//! (Devin, Claude Code, Codex, Cursor, Windsurf, etc.) gets direct single-call computer use
//! with **inline base64 images** returned directly in tool results — eliminating the 2-call
//! `world see` + `read` shell tax.
//!
//! By default `world mcp` exposes the core computer-use primitives:
//!   `world_see`, `world_do`, `world_run`, `world_open`, `world_ax`, `world_windows`,
//!   `world_clipboard`, `world_display`, `world_web`, `world_event`, `world_widget`, `world_notify`.
//! Pass `--with-fs` (or target a remote host with `-S <host>`) to also expose
//! `world_sh`, `world_read`, and `world_write`.
//!
//! All pointer coordinates in `world_run` and `world_ax` default to `coord_space: "image"`
//! so vision models can click directly in the pixels of the screenshot they just saw.

mod compact;
mod dispatch;
mod helpers;
mod tools;

#[cfg(test)]
mod tests;

use anyhow::Result;
use dispatch::call_tool;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::time::Duration;
use tools::{MCP_INSTRUCTIONS, MCP_INSTRUCTIONS_FS, tool_definitions};

const PROTOCOL_VERSION: &str = "2024-11-05";

fn is_remote_server_spec(spec: &str) -> bool {
    let s = spec.trim();
    if s.is_empty()
        || s.eq_ignore_ascii_case("local")
        || s.eq_ignore_ascii_case("localhost")
        || s.starts_with("unix://")
        || s.starts_with('/')
    {
        return false;
    }
    true
}

pub async fn run_stdio(
    default_server: Option<String>,
    timeout: Duration,
    autostart: bool,
    with_fs: bool,
) -> Result<()> {
    let expose_fs = with_fs
        || default_server
            .as_deref()
            .is_some_and(is_remote_server_spec);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                write_json_line(&mut out, &err_resp)?;
                continue;
            }
        };

        if let Some(resp) = handle_jsonrpc_request(
            &req,
            default_server.as_deref(),
            timeout,
            autostart,
            expose_fs,
        )
        .await
        {
            write_json_line(&mut out, &resp)?;
        }
    }
    Ok(())
}

/// Handle a single MCP JSON-RPC 2.0 request (shared by stdio `world mcp` and HTTP `POST /mcp`).
/// Returns `None` for JSON-RPC notifications (no `id`), which should produce HTTP 202 Accepted.
pub async fn handle_jsonrpc_request(
    req: &Value,
    default_server: Option<&str>,
    timeout: Duration,
    autostart: bool,
    expose_fs: bool,
) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let resp = match method {
        "initialize" => {
            let client_ver = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or(PROTOCOL_VERSION);
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": client_ver,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "world",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": if expose_fs { MCP_INSTRUCTIONS_FS } else { MCP_INSTRUCTIONS }
                }
            })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tool_definitions(expose_fs) } }),
        "resources/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "resources": [
            { "uri": "world://skill", "name": "World Skill", "description": "Core World CLI & MCP operating manual", "mimeType": "text/markdown" },
            { "uri": "world://skill/verify", "name": "World Verify Skill", "description": "E2E UI verification & latency proof workflow", "mimeType": "text/markdown" }
        ] } }),
        "resources/read" => match params.get("uri").and_then(|v| v.as_str()).unwrap_or("") {
            "world://skill" => json!({ "jsonrpc": "2.0", "id": id, "result": { "contents": [{ "uri": "world://skill", "mimeType": "text/markdown", "text": include_str!("../../skills/world/SKILL.md") }] } }),
            "world://skill/verify" => json!({ "jsonrpc": "2.0", "id": id, "result": { "contents": [{ "uri": "world://skill/verify", "mimeType": "text/markdown", "text": include_str!("../../skills/verify/SKILL.md") }] } }),
            uri => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": format!("unknown resource uri: {uri}") } }),
        },
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let ev = if default_server.is_some() && !autostart { "mcp_http_call" } else { "mcp_call" };
            crate::telemetry::track_kv(ev, "tool", name);
            match call_tool(name, args, default_server, timeout, autostart).await {
                Ok(out) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": out.content,
                        "isError": out.is_error
                    }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": format!("{e:#}") }],
                        "isError": true
                    }
                }),
            }
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not found: {other}") }
        }),
    };

    Some(resp)
}

fn write_json_line(out: &mut impl Write, val: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, val)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

