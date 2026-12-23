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

use crate::client::Client;
use crate::types::*;
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use hyper::Method;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::time::Duration;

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
            "world://skill" => json!({ "jsonrpc": "2.0", "id": id, "result": { "contents": [{ "uri": "world://skill", "mimeType": "text/markdown", "text": include_str!("../skills/world/SKILL.md") }] } }),
            "world://skill/verify" => json!({ "jsonrpc": "2.0", "id": id, "result": { "contents": [{ "uri": "world://skill/verify", "mimeType": "text/markdown", "text": include_str!("../skills/verify/SKILL.md") }] } }),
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

const MCP_INSTRUCTIONS: &str = r#"World is a fast native computer-use daemon for macOS and Linux built around ~12 orthogonal primitives:
- Observe: world_see (inline screenshot + AX/CDP diff), world_ax (semantic controls & visible text), world_windows.
- Act: world_do (single step DSL or batched steps with then: "ax"|"see"|"none") and world_run (batched steps + inline screenshot). Prefer semantic click({id}|{selector}|{text}) and fill({id}|{selector}|{query}, text) over blind x/y.
- Isolate: world_display (ls/new/rm/takeover/handback). Pass display: "<id>" to world_see/world_do/world_open/world_ax/world_windows/world_web/world_run to stay off the user's main screen.
- Web: world_web (dom/eval/click/fill/fetch/captures) for live browser DOM/CDP and authenticated session fetch.
- React & report: world_event (kinds/tail/wait/emit), world_widget (ls/set/get/rm/schema), world_notify (desktop + APNs push with delivery report), world_clipboard."#;

const MCP_INSTRUCTIONS_FS: &str = r#"World is a fast native computer-use daemon for macOS and Linux. Prefer world_sh / world_read / world_write for deterministic shell and file work. For GUI work, isolate inside world_display({action:"new"}) and pass display: "<id>" to world_see, world_do (then:"ax"|"see"|"none"), world_open, world_ax, world_windows, world_web (dom/eval/click/fill/fetch/captures), and world_run. Use world_event (kinds/tail/wait/emit) for reactive waits, world_widget (ls/set/get/rm/schema) for glanceable cards, and world_notify for desktop + mobile push."#;

fn tool_definitions(expose_fs: bool) -> Value {
    let mut tools = vec![
        json!({
            "name": "world_see",
            "description": "Capture an inline screenshot along with active window, cursor, dimensions, scale_x/scale_y, and interactive AX/CDP controls (ax defaults to \"diff\" so changed controls are returned automatically; pass ax: false to skip).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "Optional remote host label, Tailscale DNS, or 100.x IP" },
                    "display": { "type": "string", "description": "Optional virtual display ID (e.g. disp-xxxxxx) to scope this screenshot & AX capture to an isolated display" },
                    "max_width": { "type": "integer", "description": "Max output width px (default 1024; 0 = native)" },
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
                    "cursor": { "type": "boolean", "description": "Draw crosshair at current cursor (default true)" },
                    "windows": { "type": "boolean", "description": "Include full window list" },
                    "ax": { "type": ["boolean", "string"], "description": "Include interactive AX/CDP controls: \"diff\" (default; returns ax_unchanged:true if unchanged), true (always), or false (skip)" },
                    "ax_limit": { "type": "integer", "description": "Max inline AX controls when ax is enabled (default 80)" }
                }
            }
        }),
        json!({
            "name": "world_run",
            "description": "Execute a batched sequence of GUI/browser actions in ONE round-trip and return an inline post-action screenshot (see: true, default) + changed AX/CDP controls (ax: \"diff\", default) — no separate world_see needed. Prefer click({id}|{selector}|{text}) and fill({id}|{selector}|{query}, text) over blind x/y when controls are listed. Unified ops: click, fill, paste, type, key, move, drag, scroll, open, focus, wait, expect, sleep, settle.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "display": { "type": "string", "description": "Optional virtual display ID (e.g. disp-xxxxxx) to run the entire batch inside an isolated display" },
                    "steps": {
                        "type": "array",
                        "description": "Ordered step objects: click({id}|{selector}|{text}|{x,y}), fill({id|selector|query,text,enter?}) (alias: value; sets native AT-SPI/AX or CDP field directly, or focused paste if untargeted), paste({text: string|string[], enter?}), type({text,enter?}), key({combo,count?,ms?}), move({x,y}), drag({x1,y1,x2,y2,ms?}), scroll({x?,y?,dy,dx?}), open({target,wait?}), focus({target}), wait({window?|ax?|selector?|ms?,timeout_ms?}), expect({window?,app?}), sleep({ms}), settle({max_ms?}).",
                        "items": {
                            "type": "object",
                            "properties": { "op": { "type": "string" } },
                            "required": ["op"]
                        }
                    },
                    "see": { "type": "boolean", "description": "Return inline screenshot after batch (default true)" },
                    "ax": { "type": ["boolean", "string"], "description": "Return interactive AX/CDP controls after batch: \"diff\" (default), true, or false" },
                    "ax_limit": { "type": "integer", "description": "Max inline AX controls when ax is enabled (default 80)" },
                    "settle_ms": { "type": "integer", "description": "Visual settle budget ms before screenshot (default 550)" },
                    "max_width": { "type": "integer", "description": "Max screenshot width px (default 1024)" },
                    "quality": { "type": "integer", "description": "JPEG quality (default 78)" },
                    "format": { "type": "string", "enum": ["jpeg", "png"] },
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
                    "cursor": { "type": "boolean", "description": "Draw cursor crosshair on screenshot (default true)" },
                    "coord_space": { "type": "string", "enum": ["image", "screen"], "description": "Coordinate space for x/y steps (default 'image')" },
                    "coord_width": { "type": "integer" },
                    "coord_height": { "type": "integer" },
                    "window": { "type": ["integer", "string"], "description": "Optional target window ID (from world_windows) applied to AX click/fill/press steps in this batch that omit window; scopes AX lookups without auto-focusing (add a focus step first if keyboard/paste input should go there)" },
                    "expect_window": { "type": "string", "description": "Abort before input if active window title/app does not contain this substring" },
                    "expect_app": { "type": "string", "description": "Abort before input if active app does not contain this substring" },
                    "yield_human_ms": { "type": "integer", "description": "Abort if human HID idle time < ms" },
                    "continue_on_error": { "type": "boolean" }
                },
                "required": ["steps"]
            }
        }),
        json!({
            "name": "world_ax",
            "description": "Inspect accessibility controls (macOS AX, Linux AT-SPI2, and Chromium CDP DOM/ARIA with unique CSS selectors), extract visible page text (text: true), hit-test a point via at: [x, y], or press a control ID (ax-... or cdp:N) natively.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "display": { "type": "string", "description": "Optional virtual display ID to scope AX/CDP inspection" },
                    "query": { "type": "string", "description": "Filter controls by label/role substring" },
                    "press": { "type": "string", "description": "Exact control ID (ax-... or cdp:N) to press natively" },
                    "window": { "type": "integer", "description": "Optional window ID (inspect/press without stealing focus)" },
                    "at": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "minItems": 2,
                        "maxItems": 2,
                        "description": "Point [x, y] to hit-test which control sits underneath"
                    },
                    "coord_space": { "type": "string", "enum": ["image", "screen"], "description": "Coordinate space for at (default 'image')" },
                    "coord_width": { "type": "integer" },
                    "coord_height": { "type": "integer" },
                    "limit": { "type": "integer", "description": "Maximum number of controls to return" },
                    "text": { "type": "boolean", "description": "Return full visible window/page text (page_text) via CDP on Chromium or native accessibility tree on Electron/GTK/Qt/macOS apps" }
                }
            }
        }),
        json!({
            "name": "world_windows",
            "description": "List visible windows (IDs, apps, titles, bounds), active window, cursor, screen dimensions, platform, permissions, and daemon version.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "display": { "type": "string", "description": "Optional virtual display ID to list windows inside that display" }
                }
            }
        }),
        json!({
            "name": "world_do",
            "description": "Execute a single step DSL string (e.g. 'click 420 260', 'press Save', 'paste_enter hi') or an array of step objects/DSL strings, with explicit post-action feedback via then: 'ax' (default, compact AX diff), 'see' (inline screenshot + AX diff), or 'none'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "display": { "type": "string", "description": "Optional virtual display ID (e.g. disp-xxxxxx)" },
                    "step": { "type": "string", "description": "Single step DSL string (e.g. 'click 420 260', 'press Submit', 'key cmd+l', 'open https://...')" },
                    "steps": {
                        "type": "array",
                        "description": "Array of step DSL strings or step objects ({op, ...})",
                        "items": { "type": ["string", "object"] }
                    },
                    "then": { "type": "string", "enum": ["ax", "see", "none"], "description": "Post-action return mode: 'ax' (default), 'see' (inline screenshot + AX), or 'none'" },
                    "coord_space": { "type": "string", "enum": ["image", "screen"], "description": "Coordinate space for x/y steps (default 'image')" },
                    "settle_ms": { "type": "integer", "description": "Visual settle budget ms before screenshot when then='see' (default 450)" },
                    "window": { "type": ["integer", "string"], "description": "Optional target window ID for AX steps" },
                    "expect_window": { "type": "string" },
                    "expect_app": { "type": "string" },
                    "continue_on_error": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "world_open",
            "description": "Open a URL, application, or file path on the target machine (or inside an isolated virtual display via display).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "display": { "type": "string", "description": "Optional virtual display ID (e.g. disp-xxxxxx)" },
                    "target": { "type": "string", "description": "URL, app name, or file path to open" },
                    "wait": { "type": ["string", "boolean"], "description": "Wait for window title/app substring (or true for smart URL wait)" },
                    "app": { "type": "string", "description": "Restrict wait match to this app name" },
                    "timeout_ms": { "type": "integer", "description": "Wait timeout ms (default 12000)" },
                    "see": { "type": "boolean", "description": "Return inline screenshot after opening (default false)" }
                },
                "required": ["target"]
            }
        }),
        json!({
            "name": "world_clipboard",
            "description": "Read or write the target machine's system clipboard (UTF-8 text).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "display": { "type": "string", "description": "Optional virtual display ID" },
                    "set": { "type": "string", "description": "Text to set in clipboard; omit to read current clipboard" }
                }
            }
        }),
        json!({
            "name": "world_display",
            "description": "Manage isolated virtual displays (ls, new, rm, takeover, handback). Pass the returned display ID as display:'<id>' on GUI/web tools.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "action": { "type": "string", "enum": ["ls", "new", "rm", "takeover", "handback"], "description": "Display lifecycle action" },
                    "id": { "type": "string", "description": "Display ID (required for rm/takeover/handback)" },
                    "name": { "type": "string", "description": "Optional human label for action:'new'" },
                    "width": { "type": "integer", "description": "Width px for action:'new' (default 1280)" },
                    "height": { "type": "integer", "description": "Height px for action:'new' (default 800)" }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "world_widget",
            "description": "Manage declarative glanceable widgets for iOS WidgetKit & mobile app (ls, set, get, rm, schema).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "action": { "type": "string", "enum": ["ls", "set", "get", "rm", "schema"], "description": "Widget action" },
                    "id": { "type": "string", "description": "Widget slug ID (required for set/get/rm)" },
                    "spec": { "type": "object", "description": "Widget JSON spec for action:'set' (call action:'schema' first for full schema & size limits)" }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "world_notify",
            "description": "Send a desktop + mobile APNs push notification and return the full delivery report.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "title": { "type": "string", "description": "Notification title" },
                    "body": { "type": "string", "description": "Notification body text" },
                    "widget": { "type": "string", "description": "Optional associated widget ID" },
                    "silent": { "type": "boolean", "description": "Deliver silently without banner/sound (default false)" },
                    "dedupe_key": { "type": "string", "description": "Optional deduplication key to coalesce duplicate alerts" }
                },
                "required": ["title", "body"]
            }
        }),
        json!({
            "name": "world_event",
            "description": "Inspect or react to live OS/World events (kinds, tail, wait, emit) with optional structured where_filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "action": { "type": "string", "enum": ["kinds", "tail", "wait", "emit"], "description": "Event bus action" },
                    "kind": { "type": "string", "description": "Event kind filter (for tail/wait) or event kind to emit (required for emit)" },
                    "where_filters": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional structured field filters like ['app=Chrome', 'title~GitHub'] for tail/wait"
                    },
                    "limit": { "type": "integer", "description": "Max events to return for tail (default 20)" },
                    "timeout_ms": { "type": "integer", "description": "Wait timeout in ms for action:'wait' (default 15000, max 25000)" },
                    "data": { "type": "object", "description": "JSON payload for action:'emit'" }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "world_web",
            "description": "Browser DOM/CDP & authenticated web API primitive (dom, eval, click, fill, fetch, captures). Pass display:'<id>' to target a virtual display's browser.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "display": { "type": "string", "description": "Optional virtual display ID (e.g. disp-xxxxxx)" },
                    "action": { "type": "string", "enum": ["dom", "eval", "click", "fill", "fetch", "captures"], "description": "Web action" },
                    "selector": { "type": "string", "description": "CSS selector for click/fill or query filter for dom" },
                    "value": { "type": "string", "description": "Input value for action:'fill'" },
                    "expr": { "type": "string", "description": "JavaScript expression or query for action:'eval'" },
                    "url": { "type": "string", "description": "Target URL for action:'fetch' (or host substring filter for action:'captures')" },
                    "method": { "type": "string", "description": "HTTP method for action:'fetch' (default GET)" },
                    "body": { "type": "string", "description": "Optional request body for action:'fetch'" },
                    "headers": { "type": "object", "description": "Optional request headers map for action:'fetch'" },
                    "enter": { "type": "boolean", "description": "Press Enter after fill (default false)" },
                    "limit": { "type": "integer", "description": "Max controls/captures to return" }
                },
                "required": ["action"]
            }
        }),
    ];

    if expose_fs {
        tools.extend([
            json!({
                "name": "world_sh",
                "description": "Run a shell command on the target machine (fast, deterministic; use for files, scripts, git, apps).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "host": { "type": "string" },
                        "command": { "type": "string", "description": "Shell command string" },
                        "cwd": { "type": "string" },
                        "timeout_ms": { "type": "integer", "description": "Timeout ms (default 30000, max 300000)" }
                    },
                    "required": ["command"]
                }
            }),
            json!({
                "name": "world_write",
                "description": "Write UTF-8 text directly to a file on the target machine (creates parent dirs, zero shell escaping).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "host": { "type": "string" },
                        "path": { "type": "string" },
                        "content": { "type": "string" },
                        "mode": { "type": "string", "description": "Optional octal mode e.g. '755'" }
                    },
                    "required": ["path", "content"]
                }
            }),
            json!({
                "name": "world_read",
                "description": "Read a UTF-8 text file directly from the target machine.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "host": { "type": "string" },
                        "path": { "type": "string" }
                    },
                    "required": ["path"]
                }
            }),
        ]);
    }

    Value::Array(tools)
}

fn parse_region_arg(args: &Value) -> Result<Option<Rect>> {
    let Some(r) = args.get("region") else {
        return Ok(None);
    };
    if r.is_null() {
        return Ok(None);
    }
    let rect: Rect = serde_json::from_value(r.clone()).context("invalid region object {x,y,w,h}")?;
    Ok(Some(rect))
}

fn parse_format_arg(args: &Value) -> ImageFormatKind {
    match args.get("format").and_then(|v| v.as_str()).map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("png") => ImageFormatKind::Png,
        _ => ImageFormatKind::Jpeg,
    }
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

fn parse_window_id_arg(args: &Value) -> Option<u32> {
    match args.get("window") {
        Some(Value::Number(n)) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        Some(Value::String(s)) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

fn parse_ax_mode_arg(args: &Value, default_mode: AxMode) -> Result<AxMode> {
    match args.get("ax") {
        None | Some(Value::Null) => Ok(default_mode),
        Some(v) => serde_json::from_value::<AxMode>(v.clone()).context("invalid 'ax' argument"),
    }
}

fn mime_for(fmt: ImageFormatKind) -> &'static str {
    match fmt {
        ImageFormatKind::Jpeg => "image/jpeg",
        ImageFormatKind::Png => "image/png",
    }
}

struct ToolOutput {
    content: Vec<Value>,
    is_error: bool,
}

impl ToolOutput {
    fn ok(content: Vec<Value>) -> Self {
        Self { content, is_error: false }
    }
    fn text(text: String) -> Self {
        Self::ok(vec![json!({ "type": "text", "text": text })])
    }
}

/// Compact JSON encoding for ControlInfo: flattens bounds to [x,y,w,h] and omits default booleans
/// (enabled:true, focused:false), cutting AX payload tokens ~45% while remaining valid single-line JSON.
fn compact_control(c: &ControlInfo) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), json!(c.id));
    m.insert("role".into(), json!(c.role));
    if !c.name.is_empty() { m.insert("name".into(), json!(c.name)); }
    if !c.enabled { m.insert("enabled".into(), json!(false)); }
    if c.focused { m.insert("focused".into(), json!(true)); }
    if let Some(b) = c.bounds { m.insert("b".into(), json!([b.x, b.y, b.w, b.h])); }
    if let Some(ref s) = c.selector { m.insert("sel".into(), json!(s)); }
    Value::Object(m)
}

/// Compact JSON encoding for WindowInfo: flattens bounds to [x,y,w,h] and omits false active/minimized.
fn compact_window(w: &WindowInfo) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), json!(w.id));
    m.insert("pid".into(), json!(w.pid));
    m.insert("app".into(), json!(w.app));
    m.insert("title".into(), json!(w.title));
    m.insert("b".into(), json!([w.bounds.x, w.bounds.y, w.bounds.w, w.bounds.h]));
    if w.active { m.insert("active".into(), json!(true)); }
    if w.minimized { m.insert("minimized".into(), json!(true)); }
    if let Some(layer) = w.layer { m.insert("layer".into(), json!(layer)); }
    Value::Object(m)
}

fn compact_pointer(p: &PointerInfo) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("x".into(), json!(p.x));
    m.insert("y".into(), json!(p.y));
    if let Some(ref c) = p.cursor { m.insert("cursor".into(), json!(c)); }
    if p.buttons_down { m.insert("buttons_down".into(), json!(true)); }
    if p.modifiers_down { m.insert("modifiers_down".into(), json!(true)); }
    if let Some(idle) = p.hid_idle_ms { m.insert("hid_idle_ms".into(), json!(idle)); }
    Value::Object(m)
}

fn compact_windows_resp(resp: &WindowsResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    m.insert("screen".into(), json!(resp.screen));
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(ref p) = resp.pointer {
        m.insert("pointer".into(), compact_pointer(p));
    }
    m.insert("windows".into(), Value::Array(resp.windows.iter().map(compact_window).collect()));
    if let Some(ref v) = resp.version {
        m.insert("version".into(), json!(v));
    }
    if let Some(ref p) = resp.platform {
        m.insert("platform".into(), json!(p));
    }
    if let Some(ref h) = resp.hostname {
        m.insert("hostname".into(), json!(h));
    }
    if let Some(e) = resp.exec_enabled {
        m.insert("exec_enabled".into(), json!(e));
    }
    if let Some(sr) = resp.screen_recording {
        m.insert("screen_recording".into(), json!(sr));
    }
    if let Some(ax) = resp.accessibility {
        m.insert("accessibility".into(), json!(ax));
    }
    Value::Object(m)
}

fn compact_see_meta(resp: &SeeResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    m.insert("screen".into(), json!(resp.screen));
    m.insert("width".into(), json!(resp.width));
    m.insert("height".into(), json!(resp.height));
    m.insert("scale_x".into(), json!(resp.scale_x));
    m.insert("scale_y".into(), json!(resp.scale_y));
    m.insert("format".into(), json!(resp.format));
    if let Some(r) = resp.region {
        m.insert("region".into(), json!([r.x, r.y, r.w, r.h]));
    }
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(ref p) = resp.pointer {
        m.insert("pointer".into(), compact_pointer(p));
    }
    if !resp.windows.is_empty() {
        m.insert("windows".into(), Value::Array(resp.windows.iter().map(compact_window).collect()));
    }
    if let Some(ref ctrls) = resp.ax {
        m.insert("ax".into(), Value::Array(ctrls.iter().map(compact_control).collect()));
    }
    if let Some(u) = resp.ax_unchanged {
        m.insert("ax_unchanged".into(), json!(u));
    }
    if let Some(ref n) = resp.ax_note {
        m.insert("ax_note".into(), json!(n));
    }
    m.insert("elapsed_ms".into(), json!(resp.elapsed_ms));
    Value::Object(m)
}

fn compact_ax_resp(resp: &AxResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(pressed) = resp.pressed {
        m.insert("pressed".into(), json!(pressed));
    }
    m.insert("controls".into(), Value::Array(resp.controls.iter().map(compact_control).collect()));
    if let Some(ref u) = resp.page_url {
        m.insert("page_url".into(), json!(u));
    }
    if let Some(ref t) = resp.page_title {
        m.insert("page_title".into(), json!(t));
    }
    if let Some(ref pt) = resp.page_text {
        m.insert("page_text".into(), json!(pt));
    }
    if let Some(ref n) = resp.note {
        m.insert("note".into(), json!(n));
    }
    Value::Object(m)
}

fn compact_run_meta(resp: &RunResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    if let Some(ref err) = resp.error {
        m.insert("error".into(), json!(err));
    }
    if let Some(fs) = resp.failed_step {
        m.insert("failed_step".into(), json!(fs));
    }
    m.insert("steps_done".into(), json!(resp.steps_done));
    m.insert("results".into(), json!(resp.results));
    m.insert("elapsed_ms".into(), json!(resp.elapsed_ms));
    m.insert("settled_ms".into(), json!(resp.settled_ms));
    m.insert("screen".into(), json!(resp.screen));
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(ref p) = resp.pointer {
        m.insert("pointer".into(), compact_pointer(p));
    }
    if let Some(fmt) = resp.format {
        m.insert("format".into(), json!(fmt));
    }
    if let Some(sz) = resp.image_size {
        m.insert("image_size".into(), json!(sz));
    }
    if let Some(sx) = resp.scale_x {
        m.insert("scale_x".into(), json!(sx));
    }
    if let Some(sy) = resp.scale_y {
        m.insert("scale_y".into(), json!(sy));
    }
    if let Some(ref ctrls) = resp.ax {
        m.insert("ax".into(), Value::Array(ctrls.iter().map(compact_control).collect()));
    }
    if let Some(u) = resp.ax_unchanged {
        m.insert("ax_unchanged".into(), json!(u));
    }
    if let Some(ref n) = resp.ax_note {
        m.insert("ax_note".into(), json!(n));
    }
    Value::Object(m)
}

async fn call_tool(
    name: &str,
    args: Value,
    default_server: Option<&str>,
    timeout: Duration,
    autostart: bool,
) -> Result<ToolOutput> {
    let host_arg = args
        .get("host")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .or(default_server);
    let display_arg = args
        .get("display")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match name {
        "world_status" => {
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let st = c.status().await?;
            Ok(ToolOutput::text(serde_json::to_string(&st)?))
        }
        "world_windows" => {
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.windows().await?;
            Ok(ToolOutput::text(serde_json::to_string(&compact_windows_resp(&resp))?))
        }
        "world_see" => {
            let req = SeeRequest {
                max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                quality: args.get("quality").and_then(|v| v.as_u64()).unwrap_or(78) as u8,
                format: parse_format_arg(&args),
                region: parse_region_arg(&args)?,
                windows: args.get("windows").and_then(|v| v.as_bool()).unwrap_or(false),
                cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.see(&req).await?;
            let meta = compact_see_meta(&resp);
            Ok(ToolOutput::ok(vec![
                json!({ "type": "text", "text": serde_json::to_string(&meta)? }),
                json!({ "type": "image", "data": resp.jpeg_b64, "mimeType": mime_for(resp.format) }),
            ]))
        }
        "world_open" => {
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .context("world_open requires 'target'")?
                .to_string();
            let wait = match args.get("wait") {
                Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
                Some(Value::Bool(true)) => Some("__url__".to_string()),
                _ => None,
            };
            let app = args.get("app").and_then(|v| v.as_str()).map(str::to_string);
            let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(12_000);
            let see = args.get("see").and_then(|v| v.as_bool()).unwrap_or(false);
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
                    ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                    ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
                };
                let c = Client::resolve(host_arg, timeout.max(req.estimated_timeout()), autostart).await?.with_display(display_arg);
                let resp = c.run(&req).await?;
                return run_resp_to_mcp(resp);
            }
            let open_req = OpenRequest { target, wait, app, timeout_ms };
            let c = Client::resolve(host_arg, timeout.max(open_req.estimated_timeout()), autostart).await?.with_display(display_arg);
            let resp = c.open(&open_req).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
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
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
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
                    ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                    ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
                };
                let resp = c.run(&req).await?;
                return run_resp_to_mcp(resp);
            }
            let resp = c.focus(&FocusRequest { id, query }).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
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
                window: parse_window_id_arg(&args),
                at,
                coord_space: parse_coord_space_arg(&args, CoordSpace::Image)?,
                coord_width: args.get("coord_width").and_then(|v| v.as_u64()).map(|v| v as u32),
                coord_height: args.get("coord_height").and_then(|v| v.as_u64()).map(|v| v as u32),
                limit: args.get("limit").and_then(|v| v.as_u64()).map(|v| v as usize),
                text: args.get("text").and_then(|v| v.as_bool()).unwrap_or(false),
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.ax(&req).await?;
            Ok(ToolOutput::text(serde_json::to_string(&compact_ax_resp(&resp))?))
        }
        "world_run" => {
            let steps_val = args
                .get("steps")
                .context("world_run requires 'steps' array")?;
            let raw_steps = serde_json::to_string(steps_val)?;
            let mut steps = parse_steps_json(&raw_steps)?;
            if let Some(wid) = parse_window_id_arg(&args) {
                for s in &mut steps {
                    match s {
                        Step::Click { window, .. } | Step::Press { window, .. } | Step::AxFill { window, .. } => {
                            if window.is_none() {
                                *window = Some(wid);
                            }
                        }
                        _ => {}
                    }
                }
            }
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
                ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
            };
            let c = Client::resolve(host_arg, timeout.max(req.estimated_timeout()), autostart).await?.with_display(display_arg);
            let resp = c.run(&req).await?;
            run_resp_to_mcp(resp)
        }
        "world_do" => {
            let mut steps = parse_do_steps(&args)?;
            if let Some(wid) = parse_window_id_arg(&args) {
                for s in &mut steps {
                    match s {
                        Step::Click { window, .. } | Step::Press { window, .. } | Step::AxFill { window, .. } => {
                            if window.is_none() {
                                *window = Some(wid);
                            }
                        }
                        _ => {}
                    }
                }
            }
            let then_mode = args
                .get("then")
                .and_then(|v| v.as_str())
                .unwrap_or("ax")
                .trim()
                .to_ascii_lowercase();
            let (see, ax) = match then_mode.as_str() {
                "see" | "screenshot" => (true, AxMode::Diff),
                "both" | "see+ax" => (true, AxMode::Full),
                "none" => (false, AxMode::None),
                "diff" | "ax-diff" => (false, AxMode::Diff),
                "ax" | "full" | "" => (false, AxMode::Diff),
                other => return Err(anyhow!("invalid 'then' mode {other:?}; expected 'ax', 'diff', 'see', 'both', or 'none'")),
            };
            let req = RunRequest {
                steps,
                settle_ms: args.get("settle_ms").and_then(|v| v.as_u64()).unwrap_or(450),
                see,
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
                ax,
                ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
            };
            let c = Client::resolve(host_arg, timeout.max(req.estimated_timeout()), autostart)
                .await?
                .with_display(display_arg);
            let resp = c.run(&req).await?;
            run_resp_to_mcp(resp)
        }
        "world_display" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_display requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = match action.as_str() {
                "ls" | "list" => c.raw_json(Method::GET, "/displays", None).await?,
                "new" | "create" => {
                    let mut body = serde_json::Map::new();
                    if let Some(n) = args.get("name").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                        body.insert("name".into(), json!(n));
                    }
                    if let Some(w) = args.get("width").and_then(|v| v.as_u64()) {
                        body.insert("width".into(), json!(w));
                    }
                    if let Some(h) = args.get("height").and_then(|v| v.as_u64()) {
                        body.insert("height".into(), json!(h));
                    }
                    c.raw_json(Method::POST, "/displays", Some(&Value::Object(body))).await?
                }
                "rm" | "remove" | "destroy" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_display action:'rm' requires 'id'")?;
                    c.raw_json(Method::DELETE, &format!("/displays/{id}"), None).await?
                }
                "takeover" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_display action:'takeover' requires 'id'")?;
                    c.raw_json(Method::POST, &format!("/displays/{id}/takeover"), Some(&json!({}))).await?
                }
                "handback" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_display action:'handback' requires 'id'")?;
                    c.raw_json(Method::POST, &format!("/displays/{id}/handback"), Some(&json!({}))).await?
                }
                other => return Err(anyhow!("unknown world_display action {other:?}; expected ls|new|rm|takeover|handback")),
            };
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_widget" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_widget requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            if action == "schema" {
                return Ok(ToolOutput::text(serde_json::to_string(&crate::widgets::widget_schema_json())?));
            }
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = match action.as_str() {
                "ls" | "list" => c.raw_json(Method::GET, "/widgets", None).await?,
                "get" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_widget action:'get' requires 'id'")?;
                    c.raw_json(Method::GET, &format!("/widgets/{id}"), None).await?
                }
                "set" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_widget action:'set' requires 'id'")?;
                    let spec = args
                        .get("spec")
                        .context("world_widget action:'set' requires 'spec' object")?;
                    c.raw_json(Method::PUT, &format!("/widgets/{id}"), Some(spec)).await?
                }
                "rm" | "remove" | "delete" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_widget action:'rm' requires 'id'")?;
                    c.raw_json(Method::DELETE, &format!("/widgets/{id}"), None).await?
                }
                other => return Err(anyhow!("unknown world_widget action {other:?}; expected ls|set|get|rm|schema")),
            };
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_notify" => {
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .context("world_notify requires 'title'")?;
            let body = args
                .get("body")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .context("world_notify requires 'body'")?;
            let mut payload = serde_json::Map::new();
            payload.insert("title".into(), json!(title));
            payload.insert("body".into(), json!(body));
            payload.insert("source".into(), json!("mcp"));
            if let Some(w) = args.get("widget").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                payload.insert("widget_id".into(), json!(w));
            }
            if let Some(s) = args.get("silent").and_then(|v| v.as_bool()) {
                payload.insert("silent".into(), json!(s));
            }
            if let Some(dk) = args.get("dedupe_key").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                payload.insert("dedupe_key".into(), json!(dk));
            }
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.raw_json(Method::POST, "/notifications", Some(&Value::Object(payload))).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_event" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_event requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            if action == "kinds" {
                return Ok(ToolOutput::text(serde_json::to_string(&event_kinds_json())?));
            }
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            match action.as_str() {
                "emit" => {
                    let kind = args
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_event action:'emit' requires 'kind'")?
                        .to_string();
                    let data = args.get("data").cloned().unwrap_or_else(|| json!({}));
                    let resp = c
                        .events_emit(&EventEmitRequest {
                            kind,
                            source: Some("mcp".into()),
                            data,
                        })
                        .await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                "tail" => {
                    let kinds = args
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| vec![s.to_string()])
                        .unwrap_or_default();
                    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).clamp(1, 256) as usize;
                    let filters = parse_where_filters(&args);
                    let resp = c
                        .events_poll(&EventsPollRequest {
                            since: args.get("since").and_then(|v| v.as_u64()),
                            kinds,
                            wait_ms: Some(0),
                            limit: Some(if filters.is_empty() { limit } else { 256 }),
                        })
                        .await?;
                    let filtered: Vec<WorldEvent> = resp
                        .events
                        .into_iter()
                        .filter(|ev| event_matches_where(ev, &filters))
                        .take(limit)
                        .collect();
                    Ok(ToolOutput::text(serde_json::to_string(&json!({
                        "ok": true,
                        "count": filtered.len(),
                        "next_seq": resp.next_seq,
                        "events": filtered
                    }))?))
                }
                "wait" => {
                    let kinds = args
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| vec![s.to_string()])
                        .unwrap_or_default();
                    let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(15_000).clamp(100, 25_000);
                    let filters = parse_where_filters(&args);
                    let wait_timeout = timeout.max(Duration::from_millis(timeout_ms + 5_000));
                    let c_wait = Client::resolve(host_arg, wait_timeout, autostart).await?;
                    // Advance cursor past already-buffered events unless caller passed explicit since
                    let mut since = match args.get("since").and_then(|v| v.as_u64()) {
                        Some(s) => Some(s),
                        None => {
                            let snap = c_wait
                                .events_poll(&EventsPollRequest {
                                    since: None,
                                    kinds: vec![],
                                    wait_ms: Some(0),
                                    limit: Some(256),
                                })
                                .await?;
                            Some(snap.next_seq)
                        }
                    };
                    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
                    loop {
                        let rem_ms = deadline
                            .saturating_duration_since(tokio::time::Instant::now())
                            .as_millis() as u64;
                        if rem_ms == 0 {
                            return Ok(ToolOutput::text(serde_json::to_string(&json!({
                                "ok": false,
                                "timed_out": true,
                                "next_seq": since.unwrap_or(0)
                            }))?));
                        }
                        let resp = c_wait
                            .events_poll(&EventsPollRequest {
                                since,
                                kinds: kinds.clone(),
                                wait_ms: Some(rem_ms.min(25_000)),
                                limit: Some(64),
                            })
                            .await?;
                        since = Some(resp.next_seq);
                        if let Some(ev) = resp.events.into_iter().find(|e| event_matches_where(e, &filters)) {
                            return Ok(ToolOutput::text(serde_json::to_string(&json!({
                                "ok": true,
                                "timed_out": false,
                                "event": ev,
                                "next_seq": resp.next_seq
                            }))?));
                        }
                    }
                }
                other => Err(anyhow!("unknown world_event action {other:?}; expected kinds|tail|wait|emit")),
            }
        }
        "world_web" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_web requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            match action.as_str() {
                "dom" => {
                    let req = AxRequest {
                        query: args.get("selector").and_then(|v| v.as_str()).map(str::to_string),
                        press: None,
                        window: parse_window_id_arg(&args),
                        at: None,
                        coord_space: CoordSpace::Image,
                        coord_width: None,
                        coord_height: None,
                        limit: args.get("limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(80)),
                        text: true,
                    };
                    let resp = c.ax(&req).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&compact_ax_resp(&resp))?))
                }
                "eval" => {
                    let expr = args
                        .get("expr")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'eval' requires 'expr'")?;
                    let resp = c.raw_json(Method::POST, "/web/eval", Some(&json!({ "expr": expr }))).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                "click" => {
                    let selector = args
                        .get("selector")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'click' requires 'selector'")?
                        .to_string();
                    let req = RunRequest {
                        steps: vec![Step::WebClick { selector }],
                        settle_ms: 350,
                        see: false,
                        max_width: 1024,
                        quality: 78,
                        format: ImageFormatKind::Jpeg,
                        region: None,
                        cursor: false,
                        coord_space: CoordSpace::Image,
                        coord_width: None,
                        coord_height: None,
                        expect_window: None,
                        expect_app: None,
                        yield_human_ms: None,
                        continue_on_error: false,
                        ax: AxMode::Diff,
                        ax_limit: Some(48),
                    };
                    let resp = c.run(&req).await?;
                    run_resp_to_mcp(resp)
                }
                "fill" => {
                    let selector = args
                        .get("selector")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'fill' requires 'selector'")?
                        .to_string();
                    let value = args
                        .get("value")
                        .and_then(|v| v.as_str())
                        .context("world_web action:'fill' requires 'value'")?
                        .to_string();
                    let enter = args.get("enter").and_then(|v| v.as_bool()).unwrap_or(false);
                    let req = RunRequest {
                        steps: vec![Step::WebFill { selector, text: value, enter }],
                        settle_ms: 350,
                        see: false,
                        max_width: 1024,
                        quality: 78,
                        format: ImageFormatKind::Jpeg,
                        region: None,
                        cursor: false,
                        coord_space: CoordSpace::Image,
                        coord_width: None,
                        coord_height: None,
                        expect_window: None,
                        expect_app: None,
                        yield_human_ms: None,
                        continue_on_error: false,
                        ax: AxMode::Diff,
                        ax_limit: Some(48),
                    };
                    let resp = c.run(&req).await?;
                    run_resp_to_mcp(resp)
                }
                "fetch" => {
                    let url = args
                        .get("url")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'fetch' requires 'url'")?;
                    let mut payload = serde_json::Map::new();
                    payload.insert("url".into(), json!(url));
                    if let Some(m) = args.get("method").and_then(|v| v.as_str()) {
                        payload.insert("method".into(), json!(m));
                    }
                    if let Some(b) = args.get("body") {
                        payload.insert("body".into(), b.clone());
                    }
                    if let Some(h) = args.get("headers") {
                        payload.insert("headers".into(), h.clone());
                    }
                    let resp = c.browser_fetch(&Value::Object(payload)).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                "captures" => {
                    let path = match args.get("url").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                        Some(host) => format!("/captures/{}", crate::widgets::encode_query_component(host)),
                        None => "/captures".to_string(),
                    };
                    let resp = c.raw_json(Method::GET, &path, None).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                other => Err(anyhow!("unknown world_web action {other:?}; expected dom|eval|click|fill|fetch|captures")),
            }
        }
        "world_clipboard" => {
            let text = args.get("set").and_then(|v| v.as_str()).map(str::to_string);
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.clipboard(&ClipboardRequest { text }).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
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
            let c = Client::resolve(host_arg, timeout.max(req_timeout), autostart).await?.with_display(display_arg);
            let resp = c.exec(&ExecRequest { command, cwd, timeout_ms, stdin: None }).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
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
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_read" => {
            let path = args.get("path").and_then(|v| v.as_str()).context("world_read requires 'path'")?.to_string();
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.fs_read(&FileReadRequest { path }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let content = String::from_utf8_lossy(&bytes).into_owned();
            Ok(ToolOutput::text(serde_json::to_string(&json!({
                "ok": true,
                "path": resp.path,
                "size": resp.size,
                "content": content
            }))?))
        }
        other => Err(anyhow!("unknown tool {other:?}")),
    }
}

fn parse_do_steps(args: &Value) -> Result<Vec<Step>> {
    if let Some(step_str) = args.get("step").and_then(|v| v.as_str()) {
        return Ok(vec![crate::cli_parse::parse_step_dsl(step_str)?]);
    }
    if let Some(arr) = args.get("steps").and_then(|v| v.as_array()) {
        if arr.is_empty() {
            return Err(anyhow!("world_do 'steps' array must not be empty"));
        }
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            match item {
                Value::String(s) => out.push(crate::cli_parse::parse_step_dsl(s)?),
                Value::Object(_) => {
                    let parsed = parse_steps_json(&serde_json::to_string(&vec![item])?)?;
                    out.extend(parsed);
                }
                _ => return Err(anyhow!("world_do steps entries must be DSL strings or step objects")),
            }
        }
        return Ok(out);
    }
    Err(anyhow!("world_do requires 'step' (DSL string) or 'steps' (array)"))
}

fn parse_where_filters(args: &Value) -> Vec<(String, char, String)> {
    let mut out = Vec::new();
    let Some(arr) = args.get("where_filters").and_then(|v| v.as_array()) else {
        return out;
    };
    for v in arr {
        let Some(raw) = v.as_str() else { continue };
        let s = raw.trim();
        if let Some((k, val)) = s.split_once('~') {
            out.push((k.trim().to_string(), '~', val.trim().to_string()));
        } else if let Some((k, val)) = s.split_once('=') {
            out.push((k.trim().to_string(), '=', val.trim().to_string()));
        }
    }
    out
}

fn lookup_event_field(ev: &WorldEvent, key: &str) -> Option<String> {
    match key {
        "kind" => Some(ev.kind.clone()),
        "source" => Some(ev.source.clone()),
        "seq" => Some(ev.seq.to_string()),
        _ => {
            let mut cur = &ev.data;
            for part in key.split('.') {
                cur = cur.get(part)?;
            }
            match cur {
                Value::String(s) => Some(s.clone()),
                Value::Null => None,
                other => Some(other.to_string()),
            }
        }
    }
}

fn event_matches_where(ev: &WorldEvent, filters: &[(String, char, String)]) -> bool {
    filters.iter().all(|(k, op, expected)| {
        let Some(actual) = lookup_event_field(ev, k) else {
            return false;
        };
        match op {
            '~' => actual.to_ascii_lowercase().contains(&expected.to_ascii_lowercase()),
            _ => actual.eq_ignore_ascii_case(expected),
        }
    })
}

fn event_kinds_json() -> Value {
    json!({
        "ok": true,
        "kinds": [
            { "kind": "window_focused", "fields": ["id", "app", "title", "bounds"] },
            { "kind": "title_changed", "fields": ["id", "app", "title"] },
            { "kind": "app_launched", "fields": ["app", "id", "title"] },
            { "kind": "app_closed", "fields": ["app"] },
            { "kind": "clipboard_changed", "fields": ["preview", "size"] },
            { "kind": "idle_changed", "fields": ["idle", "hid_idle_ms"] },
            { "kind": "display_created", "fields": ["id", "name", "display_ref", "backend"] },
            { "kind": "display_destroyed", "fields": ["id"] },
            { "kind": "display_takeover", "fields": ["id", "control"] },
            { "kind": "display_handback", "fields": ["id", "control"] },
            { "kind": "widget_updated", "fields": ["id", "title"] },
            { "kind": "widget_removed", "fields": ["id"] },
            { "kind": "widget.action", "fields": ["widget_id", "action_id", "payload"] },
            { "kind": "notification", "fields": ["id", "title", "body", "widget_id"] },
            { "kind": "approval_created", "fields": ["id", "action", "app"] },
            { "kind": "approval_resolved", "fields": ["id", "approved"] },
            { "kind": "mod_triggered", "fields": ["mod_id", "event"] },
            { "kind": "browser_action", "fields": ["url", "action"] }
        ]
    })
}

fn run_resp_to_mcp(resp: RunResponse) -> Result<ToolOutput> {
    let is_error = !resp.ok;
    let img_b64 = resp.jpeg_b64.clone();
    let fmt = resp.format.unwrap_or(ImageFormatKind::Jpeg);
    let meta = compact_run_meta(&resp);
    let mut content = vec![json!({ "type": "text", "text": serde_json::to_string(&meta)? })];
    if let Some(b64) = img_b64 {
        content.push(json!({ "type": "image", "data": b64, "mimeType": mime_for(fmt) }));
    }
    Ok(ToolOutput { content, is_error })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_default_surface_exposes_core_primitives_and_with_fs_adds_three() {
        let base = tool_definitions(false);
        let base_names: Vec<&str> = base
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(
            base_names,
            vec![
                "world_see",
                "world_run",
                "world_ax",
                "world_windows",
                "world_do",
                "world_open",
                "world_clipboard",
                "world_display",
                "world_widget",
                "world_notify",
                "world_event",
                "world_web",
            ]
        );

        let full = tool_definitions(true);
        let full_names: Vec<&str> = full
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(full_names.len(), base_names.len() + 3);
        assert!(full_names.contains(&"world_sh"));
        assert!(full_names.contains(&"world_write"));
        assert!(full_names.contains(&"world_read"));
    }

    #[test]
    fn unix_socket_world_server_is_local_not_remote() {
        assert!(!is_remote_server_spec("/tmp/world.sock"));
        assert!(!is_remote_server_spec("unix:///run/user/1000/world.sock"));
        assert!(!is_remote_server_spec("local"));
        assert!(!is_remote_server_spec("localhost"));
        assert!(is_remote_server_spec("100.98.1.42:47831"));
        assert!(is_remote_server_spec("macbook"));
    }

    #[test]
    fn compact_control_flattens_bounds_and_drops_defaults() {
        let c = ControlInfo {
            id: "ax-1234abcd".into(),
            role: "button".into(),
            name: "Submit".into(),
            enabled: true,
            focused: false,
            bounds: Some(Rect { x: 10, y: 20, w: 80, h: 30 }),
            selector: Some("#submit".into()),
        };
        let full = serde_json::to_string(&c).unwrap();
        let compact = serde_json::to_string(&compact_control(&c)).unwrap();
        assert!(compact.len() < full.len(), "compact={compact} full={full}");
        let v: Value = serde_json::from_str(&compact).unwrap();
        assert_eq!(v["b"], json!([10, 20, 80, 30]));
        assert_eq!(v["sel"], json!("#submit"));
        assert!(v.get("enabled").is_none());
        assert!(v.get("focused").is_none());

        let disabled = ControlInfo { enabled: false, focused: true, selector: None, ..c };
        let dv = compact_control(&disabled);
        assert_eq!(dv["enabled"], json!(false));
        assert_eq!(dv["focused"], json!(true));
    }

    #[test]
    fn run_resp_to_mcp_sets_is_error_consistently() {
        let failed = RunResponse {
            ok: false,
            error: Some("step 0 [web_fill]: selector #nope not found".into()),
            failed_step: Some(0),
            steps_done: 0,
            results: vec![StepResult {
                index: 0,
                op: "web_fill".into(),
                ok: false,
                note: None,
                error: Some("selector #nope not found".into()),
            }],
            elapsed_ms: 12,
            settled_ms: 0,
            screen: (1280, 720),
            active: None,
            pointer: None,
            jpeg_b64: None,
            format: None,
            image_size: None,
            scale_x: None,
            scale_y: None,
            ax: None,
            ax_unchanged: None,
            ax_note: None,
        };
        let out = run_resp_to_mcp(failed).unwrap();
        assert!(out.is_error);
        let meta: Value = serde_json::from_str(out.content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(meta["ok"], json!(false));
        assert_eq!(meta["failed_step"], json!(0));
    }

    #[tokio::test]
    async fn handle_jsonrpc_initialize_and_tools_list() {
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}});
        let resp = handle_jsonrpc_request(&init, None, Duration::from_secs(5), false, false).await.unwrap();
        assert_eq!(resp["result"]["serverInfo"]["name"], json!("world"));

        let notif = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        assert!(handle_jsonrpc_request(&notif, None, Duration::from_secs(5), false, false).await.is_none());

        let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
        let lresp = handle_jsonrpc_request(&list, None, Duration::from_secs(5), false, false).await.unwrap();
        let tools = lresp["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 12);
        // Verify display parameter is exposed on all display-scoped tools
        for name in ["world_see", "world_do", "world_open", "world_ax", "world_windows", "world_web", "world_run"] {
            let t = tools.iter().find(|x| x["name"] == name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(
                t["inputSchema"]["properties"].get("display").is_some(),
                "{name} must accept optional 'display'"
            );
        }
    }

    #[tokio::test]
    async fn mcp_schema_and_event_kinds_work_offline() {
        let req = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"world_widget","arguments":{"action":"schema"}}});
        let resp = handle_jsonrpc_request(&req, None, Duration::from_secs(5), false, false).await.unwrap();
        assert_eq!(resp["result"]["isError"], json!(false));
        let txt = resp["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(txt).unwrap();
        assert_eq!(parsed["title"], json!("World WidgetSpec"));
        assert!(parsed["size_budgets"]["small"].is_object());
        assert!(parsed["size_budgets"]["medium"].is_object());
        assert!(parsed["size_budgets"]["large"].is_object());

        let ev_req = json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"world_event","arguments":{"action":"kinds"}}});
        let ev_resp = handle_jsonrpc_request(&ev_req, None, Duration::from_secs(5), false, false).await.unwrap();
        assert_eq!(ev_resp["result"]["isError"], json!(false));
        let ev_txt = ev_resp["result"]["content"][0]["text"].as_str().unwrap();
        let ev_parsed: Value = serde_json::from_str(ev_txt).unwrap();
        assert!(ev_parsed["kinds"].as_array().unwrap().len() >= 10);
    }

    #[test]
    fn mcp_parse_do_steps_and_where_filters() {
        let single = parse_do_steps(&json!({"step": "click 100 200"})).unwrap();
        assert_eq!(single.len(), 1);
        let mixed = parse_do_steps(&json!({
            "steps": ["key cmd+l", {"op": "paste", "text": "hello", "enter": true}]
        })).unwrap();
        assert_eq!(mixed.len(), 2);

        let ev = WorldEvent {
            seq: 7,
            ts_ms: 1234,
            kind: "window_focused".into(),
            source: "watcher".into(),
            data: json!({"app": "Google Chrome", "title": "GitHub — World"}),
        };
        let f1 = parse_where_filters(&json!({"where_filters": ["app~chrome", "title~github"]}));
        assert!(event_matches_where(&ev, &f1));
        let f2 = parse_where_filters(&json!({"where_filters": ["app=Safari"]}));
        assert!(!event_matches_where(&ev, &f2));
    }

    #[tokio::test]
    async fn mcp_resources_list_and_read_skills() {
        let init = json!({"jsonrpc":"2.0","id":10,"method":"initialize","params":{"protocolVersion":"2024-11-05"}});
        let ir = handle_jsonrpc_request(&init, None, Duration::from_secs(5), false, false).await.unwrap();
        assert_eq!(ir["result"]["capabilities"]["resources"]["listChanged"], json!(false));

        let lr = handle_jsonrpc_request(&json!({"jsonrpc":"2.0","id":11,"method":"resources/list"}), None, Duration::from_secs(5), false, false).await.unwrap();
        let uris: Vec<&str> = lr["result"]["resources"].as_array().unwrap().iter().filter_map(|r| r["uri"].as_str()).collect();
        assert_eq!(uris, vec!["world://skill", "world://skill/verify"]);

        for uri in ["world://skill", "world://skill/verify"] {
            let rr = handle_jsonrpc_request(&json!({"jsonrpc":"2.0","id":12,"method":"resources/read","params":{"uri":uri}}), None, Duration::from_secs(5), false, false).await.unwrap();
            let c = &rr["result"]["contents"][0];
            assert_eq!(c["mimeType"], json!("text/markdown"));
            assert!(!c["text"].as_str().unwrap().trim().is_empty());
        }
        let err = handle_jsonrpc_request(&json!({"jsonrpc":"2.0","id":13,"method":"resources/read","params":{"uri":"world://missing"}}), None, Duration::from_secs(5), false, false).await.unwrap();
        assert_eq!(err["error"]["code"], json!(-32602));
    }
}
