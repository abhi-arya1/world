//! Built-in stdio MCP (Model Context Protocol) server for World (`world mcp`).
//!
//! Speaks JSON-RPC 2.0 over newline-delimited stdin/stdout so any MCP-compatible agent
//! (Devin, Claude Code, Codex, Cursor, Windsurf, etc.) gets direct single-call computer use
//! with **inline base64 images** returned directly in tool results — eliminating the 2-call
//! `world see` + `read` shell tax.
//!
//! By default `world mcp` exposes a tight **5-tool** GUI surface:
//!   `world_see`, `world_run`, `world_ax`, `world_windows` (includes status/platform fields),
//!   and `world_clipboard`.
//! Pass `--with-fs` (or target a remote host with `-S <host>`) to also expose
//! `world_sh`, `world_read`, and `world_write`.
//!
//! All pointer coordinates in `world_run` and `world_ax` default to `coord_space: "image"`
//! so vision models can click directly in the pixels of the screenshot they just saw.

use crate::client::Client;
use crate::types::*;
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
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
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "world",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": if expose_fs { MCP_INSTRUCTIONS_FS } else { MCP_INSTRUCTIONS }
                }
            })
        }
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_definitions(expose_fs) }
        }),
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

const MCP_INSTRUCTIONS: &str = r#"World is a fast native computer-use daemon for macOS and Linux. world_see and world_run return an inline screenshot AND changed interactive AX/CDP controls (ax: "diff" by default) in a single round-trip — do NOT call world_see alongside world_run. Prefer semantic targeting when controls are listed: click({id}|{selector}|{text}) and fill({id}|{selector}|{query}, text) survive layout shifts and execute natively; use image-space x/y coordinates for canvas, drag, hover, or unlabeled widgets. Use world_ax({text: true}) to read full visible text from browser or desktop apps without scrolling."#;

const MCP_INSTRUCTIONS_FS: &str = r#"World is a fast native computer-use daemon for macOS and Linux. Prefer world_sh / world_write / world_read for deterministic remote file, script, and system work. For GUI work, world_see and world_run return an inline screenshot AND changed interactive AX/CDP controls (ax: "diff" by default) in ONE round-trip — prefer semantic click({id}|{selector}|{text}) and fill({id}|{selector}|{query}, text) when controls are listed, and x/y image coordinates for canvas/drag/hover."#;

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
            "name": "world_clipboard",
            "description": "Read or write the target machine's system clipboard (UTF-8 text).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "set": { "type": "string", "description": "Text to set in clipboard; omit to read current clipboard" }
                }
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
    if !c.name.is_empty() {
        m.insert("name".into(), json!(c.name));
    }
    if !c.enabled {
        m.insert("enabled".into(), json!(false));
    }
    if c.focused {
        m.insert("focused".into(), json!(true));
    }
    if let Some(b) = c.bounds {
        m.insert("b".into(), json!([b.x, b.y, b.w, b.h]));
    }
    if let Some(ref s) = c.selector {
        m.insert("sel".into(), json!(s));
    }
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
    if w.active {
        m.insert("active".into(), json!(true));
    }
    if w.minimized {
        m.insert("minimized".into(), json!(true));
    }
    if let Some(layer) = w.layer {
        m.insert("layer".into(), json!(layer));
    }
    Value::Object(m)
}

fn compact_pointer(p: &PointerInfo) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("x".into(), json!(p.x));
    m.insert("y".into(), json!(p.y));
    if let Some(ref c) = p.cursor {
        m.insert("cursor".into(), json!(c));
    }
    if p.buttons_down {
        m.insert("buttons_down".into(), json!(true));
    }
    if p.modifiers_down {
        m.insert("modifiers_down".into(), json!(true));
    }
    if let Some(idle) = p.hid_idle_ms {
        m.insert("hid_idle_ms".into(), json!(idle));
    }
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
    fn mcp_default_surface_is_five_tools_and_with_fs_adds_three() {
        let base = tool_definitions(false);
        let base_names: Vec<&str> = base
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(
            base_names,
            vec!["world_see", "world_run", "world_ax", "world_windows", "world_clipboard"]
        );

        let full = tool_definitions(true);
        let full_names: Vec<&str> = full
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(full_names.len(), 8);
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
        assert!(lresp["result"]["tools"].as_array().unwrap().len() >= 5);
    }
}
