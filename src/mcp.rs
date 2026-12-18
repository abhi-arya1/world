//! Built-in stdio MCP (Model Context Protocol) server for World (`world mcp`).
//!
//! Speaks JSON-RPC 2.0 over newline-delimited stdin/stdout so any MCP-compatible agent
//! (Devin, Claude Code, Codex, Cursor, Windsurf, etc.) gets direct single-call computer use
//! with **inline base64 images** returned directly in tool results — eliminating the 2-call
//! `world see` + `read` shell tax.
//!
//! All pointer coordinates in `world_run` and `world_ax` accept `coord_space: "image" | "screen"`
//! (defaulting to `"image"` in MCP mode so vision models can click directly in the pixels of the
//! screenshot they just saw, with zero mental scaling).

use crate::client::Client;
use crate::types::*;
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::time::Duration;

const PROTOCOL_VERSION: &str = "2024-11-05";

pub async fn run_stdio(default_server: Option<String>, timeout: Duration, autostart: bool) -> Result<()> {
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

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no id and must not receive a response
        if id.is_none() {
            continue;
        }
        let id_val = id.unwrap();

        let resp = match method {
            "initialize" => {
                let client_ver = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or(PROTOCOL_VERSION);
                json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "protocolVersion": client_ver,
                        "capabilities": {
                            "tools": { "listChanged": false }
                        },
                        "serverInfo": {
                            "name": "world",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": MCP_INSTRUCTIONS
                    }
                })
            }
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match call_tool(name, args, default_server.as_deref(), timeout, autostart).await {
                    Ok(content) => json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "result": {
                            "content": content,
                            "isError": false
                        }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "result": {
                            "content": [{ "type": "text", "text": format!("{e:#}") }],
                            "isError": true
                        }
                    }),
                }
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "error": { "code": -32601, "message": format!("method not found: {other}") }
            }),
        };

        write_json_line(&mut out, &resp)?;
    }
    Ok(())
}

fn write_json_line(out: &mut impl Write, val: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, val)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

const MCP_INSTRUCTIONS: &str = r#"World is a fast native computer-use daemon for macOS and Linux. Prefer world_sh / world_write / world_read for deterministic file, script, and system work. For GUI work, batch multiple steps into a single world_run call with see: true (screenshots are returned inline!). By default in MCP mode, world_run and world_ax accept coordinates directly in the pixel space of the last screenshot (coord_space: "image"), so you can click directly on what you see without multiplying by scale_x/scale_y. Pass coord_space: "screen" if using logical desktop coordinates from window bounds or world_ax."#;

fn tool_definitions() -> Value {
    json!([
        {
            "name": "world_status",
            "description": "Inspect screen dimensions, active window, open apps, cursor position, permissions, and Tailscale status on the target machine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "Optional target host label, Tailscale MagicDNS name, or 100.x IP" }
                }
            }
        },
        {
            "name": "world_windows",
            "description": "List all visible windows with numeric IDs, app names, titles, and logical bounds, plus the active window and cursor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" }
                }
            }
        },
        {
            "name": "world_see",
            "description": "Capture a screenshot (returned inline as an image!) along with active window, cursor, image dimensions, and scale_x/scale_y.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "max_width": { "type": "integer", "description": "Max output width in pixels (default 1024; 0 = native)" },
                    "quality": { "type": "integer", "description": "JPEG quality 30..95 (default 78)" },
                    "format": { "type": "string", "enum": ["jpeg", "png"], "description": "Image format (default jpeg)" },
                    "region": {
                        "type": "object",
                        "description": "Optional crop region in logical desktop coordinates",
                        "properties": {
                            "x": { "type": "integer" },
                            "y": { "type": "integer" },
                            "w": { "type": "integer" },
                            "h": { "type": "integer" }
                        },
                        "required": ["x", "y", "w", "h"]
                    },
                    "cursor": { "type": "boolean", "description": "Draw a high-contrast crosshair at the current cursor position (default true in MCP)" },
                    "windows": { "type": "boolean", "description": "Include full window list in metadata" }
                }
            }
        },
        {
            "name": "world_open",
            "description": "Open a URL, file path, or installed application natively, with optional window wait and inline screenshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "URL (https://...), file path, or app name" },
                    "host": { "type": "string" },
                    "wait": { "type": ["string", "boolean"], "description": "Window title/app substring to wait for, or true for smart URL browser wait" },
                    "app": { "type": "string", "description": "Optional app substring filter for wait" },
                    "timeout_ms": { "type": "integer", "description": "Wait timeout ms (default 12000)" },
                    "settle_ms": { "type": "integer", "description": "Visual settle ms before screenshot (default 450)" },
                    "see": { "type": "boolean", "description": "Return an inline screenshot after opening/waiting" },
                    "cursor": { "type": "boolean", "description": "Draw cursor overlay on screenshot (default true)" },
                    "max_width": { "type": "integer" }
                },
                "required": ["target"]
            }
        },
        {
            "name": "world_focus",
            "description": "Bring a window to the front by numeric ID or title/app substring, with optional inline screenshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": ["string", "integer"], "description": "Window ID or title/app substring" },
                    "host": { "type": "string" },
                    "see": { "type": "boolean" },
                    "cursor": { "type": "boolean" },
                    "max_width": { "type": "integer" }
                },
                "required": ["target"]
            }
        },
        {
            "name": "world_ax",
            "description": "Inspect native accessibility controls (macOS AX / Linux AT-SPI2), hit-test a point via at: [x, y], or press a control ID natively.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "query": { "type": "string", "description": "Filter controls by label/role substring" },
                    "press": { "type": "string", "description": "Exact control ID (ax-...) to press natively" },
                    "window": { "type": "integer", "description": "Optional window ID (inspect/press without stealing focus)" },
                    "at": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "minItems": 2,
                        "maxItems": 2,
                        "description": "[x, y] point to hit-test"
                    },
                    "coord_space": { "type": "string", "enum": ["image", "screen"], "description": "Coordinate space for 'at' (default 'image' in MCP)" },
                    "coord_width": { "type": "integer" },
                    "coord_height": { "type": "integer" }
                }
            }
        },
        {
            "name": "world_run",
            "description": "Execute a batched sequence of GUI steps in ONE round-trip with optional focus guard, automatic visual settle, and inline post-action screenshot. Defaults to coord_space: 'image' so click/drag/scroll coordinates match the last screenshot directly.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "description": "Array of step objects with 'op' (click, move, drag, scroll, key, key_hold, type, paste, paste_lines, open, focus, press, expect, sleep, settle, wait). With focused Chromium and CDP: web_fill (selector, text, optional enter), web_click (selector), web_wait (selector, optional timeout_ms, default 12000). Use a unique CSS selector.",
                        "items": { "type": "object" }
                    },
                    "host": { "type": "string" },
                    "coord_space": { "type": "string", "enum": ["image", "screen"], "description": "Coordinate space for x/y steps (default 'image' = last screenshot pixels; use 'screen' for logical desktop coords)" },
                    "coord_width": { "type": "integer", "description": "Optional explicit reference width (implies coord_space: 'image')" },
                    "coord_height": { "type": "integer", "description": "Optional explicit reference height (implies coord_space: 'image')" },
                    "expect_window": { "type": "string" },
                    "expect_app": { "type": "string" },
                    "yield_human_ms": { "type": "integer" },
                    "settle_ms": { "type": "integer", "description": "Visual settle budget in ms (default 550)" },
                    "see": { "type": "boolean", "description": "Return an inline screenshot after the batch (default true)" },
                    "cursor": { "type": "boolean", "description": "Draw cursor overlay on screenshot (default true)" },
                    "format": { "type": "string", "enum": ["jpeg", "png"] },
                    "max_width": { "type": "integer", "description": "Screenshot max width (default 1024; 0 = native)" },
                    "region": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "integer" },
                            "y": { "type": "integer" },
                            "w": { "type": "integer" },
                            "h": { "type": "integer" }
                        },
                        "required": ["x", "y", "w", "h"]
                    },
                    "continue_on_error": { "type": "boolean" }
                },
                "required": ["steps"]
            }
        },
        {
            "name": "world_clipboard",
            "description": "Read or write the target machine's system clipboard (UTF-8 text). Pure-Rust on both macOS and Linux X11.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "set": { "type": "string", "description": "If provided, writes this text to the clipboard; omit to read" },
                    "host": { "type": "string" }
                }
            }
        },
        {
            "name": "world_sh",
            "description": "Run a shell command directly on the target machine (inherits DISPLAY and a11y env on Linux).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "cwd": { "type": "string" },
                    "timeout_ms": { "type": "integer", "description": "Timeout ms (default 30000, max 300000)" },
                    "host": { "type": "string" }
                },
                "required": ["command"]
            }
        },
        {
            "name": "world_write",
            "description": "Write UTF-8 text directly to a file on the target machine with zero shell escaping.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" },
                    "mode": { "type": "string", "description": "Optional octal file mode e.g. '755'" },
                    "host": { "type": "string" }
                },
                "required": ["path", "content"]
            }
        },
        {
            "name": "world_read",
            "description": "Read a UTF-8 text file directly from the target machine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "host": { "type": "string" }
                },
                "required": ["path"]
            }
        }
    ])
}

fn parse_coord_space_arg(args: &Value, default_space: CoordSpace) -> Result<CoordSpace> {
    match args.get("coord_space").and_then(|v| v.as_str()) {
        None => Ok(default_space),
        Some(s) => match s.trim().to_ascii_lowercase().as_str() {
            "image" | "img" => Ok(CoordSpace::Image),
            "screen" | "logical" => Ok(CoordSpace::Screen),
            other => Err(anyhow!("invalid coord_space {other:?}; expected 'image' or 'screen'")),
        },
    }
}

fn parse_format_arg(args: &Value) -> ImageFormatKind {
    match args.get("format").and_then(|v| v.as_str()) {
        Some(s) if s.eq_ignore_ascii_case("png") => ImageFormatKind::Png,
        _ => ImageFormatKind::Jpeg,
    }
}

fn parse_region_arg(args: &Value) -> Result<Option<Rect>> {
    match args.get("region") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let r: Rect = serde_json::from_value(v.clone()).context("invalid region {x,y,w,h}")?;
            anyhow::ensure!(r.is_valid(), "region width and height must be positive");
            Ok(Some(r))
        }
    }
}

fn mime_for(fmt: ImageFormatKind) -> &'static str {
    match fmt {
        ImageFormatKind::Jpeg => "image/jpeg",
        ImageFormatKind::Png => "image/png",
    }
}

async fn call_tool(
    name: &str,
    args: Value,
    default_server: Option<&str>,
    timeout: Duration,
    autostart: bool,
) -> Result<Vec<Value>> {
    let host_arg = args
        .get("host")
        .and_then(|v| v.as_str())
        .or(default_server);

    match name {
        "world_status" => {
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let st = c.status().await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&st)? })])
        }
        "world_windows" => {
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let w = c.windows().await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&w)? })])
        }
        "world_see" => {
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let req = SeeRequest {
                max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                quality: args.get("quality").and_then(|v| v.as_u64()).unwrap_or(78) as u8,
                format: parse_format_arg(&args),
                region: parse_region_arg(&args)?,
                windows: args.get("windows").and_then(|v| v.as_bool()).unwrap_or(false),
                cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
            };
            let resp = c.see(&req).await?;
            let mut meta = serde_json::to_value(&resp)?;
            if let Some(obj) = meta.as_object_mut() {
                obj.remove("jpeg_b64");
            }
            Ok(vec![
                json!({ "type": "text", "text": serde_json::to_string_pretty(&meta)? }),
                json!({ "type": "image", "data": resp.jpeg_b64, "mimeType": mime_for(resp.format) }),
            ])
        }
        "world_open" => {
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .context("world_open requires 'target'")?
                .to_string();
            let wait = match args.get("wait") {
                Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                Some(Value::Bool(true)) => {
                    let t = target.trim();
                    if t.starts_with("http://") || t.starts_with("https://") {
                        Some("__url__".to_string())
                    } else {
                        Some(
                            args.get("app")
                                .and_then(|v| v.as_str())
                                .map(str::to_string)
                                .unwrap_or_else(|| t.to_string()),
                        )
                    }
                }
                _ => None,
            };
            let app = args.get("app").and_then(|v| v.as_str()).map(str::to_string);
            let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(12_000);
            let see = args.get("see").and_then(|v| v.as_bool()).unwrap_or(false);
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            if see {
                let req = RunRequest {
                    steps: vec![Step::Open { target, wait, app, timeout_ms }],
                    settle_ms: args.get("settle_ms").and_then(|v| v.as_u64()).unwrap_or(450),
                    see: true,
                    max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                    quality: 78,
                    format: ImageFormatKind::Jpeg,
                    region: None,
                    cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                    coord_space: CoordSpace::Image,
                    coord_width: None,
                    coord_height: None,
                    expect_window: None,
                    expect_app: None,
                    yield_human_ms: None,
                    continue_on_error: false,
                };
                let resp = c.run(&req).await?;
                return run_resp_to_mcp(resp);
            }
            let resp = c.open(&OpenRequest { target, wait, app, timeout_ms }).await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&resp)? })])
        }
        "world_focus" => {
            let (id, query) = match args.get("target") {
                Some(Value::Number(n)) => (n.as_u64().map(|v| v as u32), None),
                Some(Value::String(s)) => match s.trim().parse::<u32>() {
                    Ok(i) => (Some(i), None),
                    Err(_) => (None, Some(s.clone())),
                },
                _ => return Err(anyhow!("world_focus requires 'target'")),
            };
            let see = args.get("see").and_then(|v| v.as_bool()).unwrap_or(false);
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            if see {
                let req = RunRequest {
                    steps: vec![Step::Focus { id, query }],
                    settle_ms: 250,
                    see: true,
                    max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                    quality: 78,
                    format: ImageFormatKind::Jpeg,
                    region: None,
                    cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                    coord_space: CoordSpace::Image,
                    coord_width: None,
                    coord_height: None,
                    expect_window: None,
                    expect_app: None,
                    yield_human_ms: None,
                    continue_on_error: false,
                };
                let resp = c.run(&req).await?;
                return run_resp_to_mcp(resp);
            }
            let resp = c.focus(&FocusRequest { id, query }).await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&resp)? })])
        }
        "world_ax" => {
            let at = match args.get("at") {
                Some(Value::Array(arr)) if arr.len() == 2 => {
                    let x = arr[0].as_i64().context("at[0] must be integer")? as i32;
                    let y = arr[1].as_i64().context("at[1] must be integer")? as i32;
                    Some((x, y))
                }
                _ => None,
            };
            let req = AxRequest {
                query: args.get("query").and_then(|v| v.as_str()).map(str::to_string),
                press: args.get("press").and_then(|v| v.as_str()).map(str::to_string),
                window: args.get("window").and_then(|v| v.as_u64()).map(|v| v as u32),
                at,
                coord_space: parse_coord_space_arg(&args, CoordSpace::Image)?,
                coord_width: args.get("coord_width").and_then(|v| v.as_u64()).map(|v| v as u32),
                coord_height: args.get("coord_height").and_then(|v| v.as_u64()).map(|v| v as u32),
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.ax(&req).await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&resp)? })])
        }
        "world_run" => {
            let steps_val = args
                .get("steps")
                .context("world_run requires 'steps' array")?;
            let raw_steps = serde_json::to_string(steps_val)?;
            let steps = parse_steps_json(&raw_steps)?;
            let req = RunRequest {
                steps,
                settle_ms: args.get("settle_ms").and_then(|v| v.as_u64()).unwrap_or(550),
                see: args.get("see").and_then(|v| v.as_bool()).unwrap_or(true),
                max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                quality: args.get("quality").and_then(|v| v.as_u64()).unwrap_or(78) as u8,
                format: parse_format_arg(&args),
                region: parse_region_arg(&args)?,
                cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                coord_space: parse_coord_space_arg(&args, CoordSpace::Image)?,
                coord_width: args.get("coord_width").and_then(|v| v.as_u64()).map(|v| v as u32),
                coord_height: args.get("coord_height").and_then(|v| v.as_u64()).map(|v| v as u32),
                expect_window: args.get("expect_window").and_then(|v| v.as_str()).map(str::to_string),
                expect_app: args.get("expect_app").and_then(|v| v.as_str()).map(str::to_string),
                yield_human_ms: args.get("yield_human_ms").and_then(|v| v.as_u64()),
                continue_on_error: args.get("continue_on_error").and_then(|v| v.as_bool()).unwrap_or(false),
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.run(&req).await?;
            run_resp_to_mcp(resp)
        }
        "world_clipboard" => {
            let text = args.get("set").and_then(|v| v.as_str()).map(str::to_string);
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.clipboard(&ClipboardRequest { text }).await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&resp)? })])
        }
        "world_sh" => {
            let command = args
                .get("command")
                .and_then(|v| v.as_str())
                .context("world_sh requires 'command'")?
                .to_string();
            let cwd = args.get("cwd").and_then(|v| v.as_str()).map(str::to_string);
            let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(30_000);
            let req_timeout = Duration::from_millis(timeout_ms.clamp(1000, 300_000) + 5000);
            let c = Client::resolve(host_arg, timeout.max(req_timeout), autostart).await?;
            let resp = c.exec(&ExecRequest { command, cwd, timeout_ms, stdin: None }).await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&resp)? })])
        }
        "world_write" => {
            let path = args.get("path").and_then(|v| v.as_str()).context("world_write requires 'path'")?.to_string();
            let content = args.get("content").and_then(|v| v.as_str()).context("world_write requires 'content'")?;
            let mode = match args.get("mode").and_then(|v| v.as_str()) {
                Some(m) => Some(u32::from_str_radix(m.trim_start_matches("0o"), 8).context("invalid octal mode")?),
                None => None,
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path,
                    data_b64: B64.encode(content.as_bytes()),
                    mkdirs: true,
                    mode,
                })
                .await?;
            Ok(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&resp)? })])
        }
        "world_read" => {
            let path = args.get("path").and_then(|v| v.as_str()).context("world_read requires 'path'")?.to_string();
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.fs_read(&FileReadRequest { path }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let content = String::from_utf8_lossy(&bytes).into_owned();
            Ok(vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&json!({
                    "ok": true,
                    "path": resp.path,
                    "size": resp.size,
                    "content": content
                }))?
            })])
        }
        other => Err(anyhow!("unknown tool {other:?}")),
    }
}

fn run_resp_to_mcp(resp: RunResponse) -> Result<Vec<Value>> {
    let img_b64 = resp.jpeg_b64.clone();
    let fmt = resp.format.unwrap_or(ImageFormatKind::Jpeg);
    let mut meta = serde_json::to_value(&resp)?;
    if let Some(obj) = meta.as_object_mut() {
        obj.remove("jpeg_b64");
    }
    let mut content = vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&meta)? })];
    if let Some(b64) = img_b64 {
        content.push(json!({ "type": "image", "data": b64, "mimeType": mime_for(fmt) }));
    }
    Ok(content)
}
