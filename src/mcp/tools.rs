use serde_json::{Value, json};

pub(super) const MCP_INSTRUCTIONS: &str = r#"World is a fast native computer-use daemon for macOS and Linux built around ~12 orthogonal primitives:
- Observe: world_see (inline screenshot + AX/CDP diff), world_ax (semantic controls & visible text), world_windows.
- Act: world_do (single step DSL or batched steps with then: "ax"|"see"|"none") and world_run (batched steps + inline screenshot). Prefer semantic click({id}|{selector}|{text}) and fill({id}|{selector}|{query}, text) over blind x/y.
- Isolate: world_display (ls/new/rm/takeover/handback). Pass display: "<id>" to world_see/world_do/world_open/world_ax/world_windows/world_web/world_run to stay off the user's main screen.
- Web: world_web (dom/eval/click/fill/fetch/captures) for live browser DOM/CDP and authenticated session fetch.
- React & report: world_event (kinds/tail/wait/emit), world_widget (ls/set/get/rm/schema), world_notify (desktop + APNs push with delivery report), world_clipboard."#;

pub(super) const MCP_INSTRUCTIONS_FS: &str = r#"World is a fast native computer-use daemon for macOS and Linux. Prefer world_sh / world_read / world_write for deterministic shell and file work. For GUI work, isolate inside world_display({action:"new"}) and pass display: "<id>" to world_see, world_do (then:"ax"|"see"|"none"), world_open, world_ax, world_windows, world_web (dom/eval/click/fill/fetch/captures), and world_run. Use world_event (kinds/tail/wait/emit) for reactive waits, world_widget (ls/set/get/rm/schema) for glanceable cards, and world_notify for desktop + mobile push."#;

pub(super) fn tool_definitions(expose_fs: bool) -> Value {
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

