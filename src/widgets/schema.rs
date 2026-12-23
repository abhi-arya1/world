/// Canonical JSON Schema, soft density hints, and distinct examples for World WidgetSpec v2.
///
/// Designed to be printed directly by `world widget schema` / `world widgets schema` so agents
/// and humans can compose expressive, design-system-consistent widgets without reading source code.
pub fn widget_schema_json() -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://world.abhia.dev/schemas/widget-spec.v2.json",
        "title": "World WidgetSpec",
        "description": "Flexible, composable declarative card rendered natively by World iOS WidgetKit and in-app views with World's design system enforced (radii, spacing rhythm, SF typography scale, semantic palette tokens). Actions are optional — omit them on read-only or auto-refreshed widgets (iOS WidgetKit reloads on its own ~15-60 min budget). Set hide_header: true for full-bleed charts, thumbnails, or custom canvases.",
        "size_budgets": size_budgets_json(),
        "type": "object",
        "additionalProperties": false,
        "properties": root_properties_json(),
        "$defs": {
            "ColorToken": {
                "type": "string",
                "description": "Semantic tone ('ok'|'good'|'green'|'warn'|'warning'|'pending'|'orange'|'err'|'error'|'bad'|'red'|'info'|'blue'|'purple'|'neutral'|'accent') or hex '#RRGGBB' / '#RRGGBBAA'."
            },
            "TextSize": {
                "type": "string",
                "enum": ["xs", "sm", "md", "lg", "xl", "hero"],
                "description": "World SF typography scale token."
            },
            "Align": {
                "type": "string",
                "enum": ["leading", "center", "trailing"]
            },
            "WidgetColumn": {
                "type": "object",
                "required": ["label", "value"],
                "properties": {
                    "label": { "type": "string" },
                    "value": { "type": "string" },
                    "delta": { "type": "string" },
                    "tone": { "$ref": "#/$defs/ColorToken" },
                    "color": { "$ref": "#/$defs/ColorToken" },
                    "progress": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                }
            },
            "WidgetPill": {
                "type": "object",
                "required": ["label"],
                "properties": {
                    "label": { "type": "string" },
                    "icon": { "type": "string" },
                    "tone": { "$ref": "#/$defs/ColorToken" },
                    "color": { "$ref": "#/$defs/ColorToken" }
                }
            },
            "WidgetItem": {
                "oneOf": widget_item_variants_json()
            },
            "WidgetAction": widget_action_def_json()
        },
        "examples": examples_json()
    })
}

fn size_budgets_json() -> serde_json::Value {
    serde_json::json!({
        "small": {
            "ios_grid": "2x2 (square)",
            "recommended_max_items": 2,
            "hard_max_items": 3,
            "recommended_max_actions": 0,
            "hard_max_actions": 2,
            "max_list_items": 3,
            "max_title_chars": 24,
            "max_label_chars": 22,
            "max_value_chars": 16,
            "max_text_chars": 80,
            "renderer": "Soft density guidance — specs are NOT rejected for exceeding item counts; iOS enforces World's typography/spacing tokens and clips naturally if a 2x2 square overflows.",
            "notes": "Small widgets are 2x2 squares; great for a full-bleed gauge + sparkline (hide_header: true), hero stat, or compact 2-up card."
        },
        "medium": {
            "ios_grid": "4x2 (wide)",
            "recommended_max_items": 4,
            "hard_max_items": 6,
            "recommended_max_actions": 2,
            "hard_max_actions": 4,
            "max_list_items": 4,
            "max_title_chars": 36,
            "max_label_chars": 36,
            "max_value_chars": 24,
            "max_text_chars": 160,
            "renderer": "Soft density guidance — freely compose columns/hstack, vstack, card tiles, sparklines, gauges, pills, and images up to nesting depth 4.",
            "notes": "Medium widgets are 4x2 wide rectangles; pair side-by-side cards or columns with a sparkline, gauge, or live thumbnail."
        },
        "large": {
            "ios_grid": "4x4 (square)",
            "recommended_max_items": 6,
            "hard_max_items": 8,
            "recommended_max_actions": 3,
            "hard_max_actions": 4,
            "max_list_items": 6,
            "max_title_chars": 40,
            "max_label_chars": 44,
            "max_value_chars": 28,
            "max_text_chars": 280,
            "renderer": "Soft density guidance — full 4x4 canvas with nested columns/vstack/card layouts, custom surface/gradient/hex accents, and optional targeted actions.",
            "notes": "Large widgets are 4x4 squares; combine nested cards, sparklines, gauges, pills, images, and targeted actions."
        }
    })
}

fn root_properties_json() -> serde_json::Value {
    serde_json::json!({
        "id": { "type": "string", "pattern": "^[A-Za-z0-9_-]{1,64}$", "description": "Filename-safe slug (supplied via URL path or CLI arg on upsert)." },
        "title": { "type": "string", "description": "Header title (optional when hide_header is true)." },
        "subtitle": { "type": "string", "description": "Optional short muted subtitle beside the title." },
        "icon": { "type": "string", "description": "Optional SF Symbol name rendered in the header." },
        "hide_header": { "type": "boolean", "default": false, "description": "Omit the default top header chrome for full-bleed charts, live display thumbnails, hero stats, or custom layouts." },
        "surface": { "type": "string", "enum": ["default", "tinted", "gradient", "terminal", "minimal"], "default": "default", "description": "Card surface treatment: default, tinted (accent wash), gradient (bg -> bg_end or accent wash), terminal (monospace cockpit), or minimal." },
        "accent": { "$ref": "#/$defs/ColorToken", "description": "Accent color token or #RRGGBB / #RRGGBBAA hex." },
        "bg": { "$ref": "#/$defs/ColorToken", "description": "Optional custom card background color (token or #RRGGBB / #RRGGBBAA)." },
        "bg_end": { "$ref": "#/$defs/ColorToken", "description": "Optional gradient end color (token or #RRGGBB / #RRGGBBAA)." },
        "sizes": { "type": "array", "items": { "type": "string", "enum": ["small", "medium", "large"] }, "default": ["small", "medium"] },
        "items": { "type": "array", "description": "Ordered content & composable layout blocks (nesting depth <= 4; total JSON <= 64KB).", "items": { "$ref": "#/$defs/WidgetItem" } },
        "actions": { "type": "array", "description": "Optional 1-tap interactive buttons. Omit on read-only or auto-refreshed widgets — do NOT add filler 'Refresh' buttons; WidgetKit refreshes on its own ~15-60 min budget.", "items": { "$ref": "#/$defs/WidgetAction" } },
        "open_target": { "type": "string", "description": "Optional deep link when tapping the widget body (e.g. 'app:triage-deck', 'display:disp-1')." },
        "refresh_secs": { "type": "integer", "minimum": 15, "description": "Suggested WidgetKit timeline refresh interval in seconds (iOS enforces its own ~15-60 min reload budget)." },
        "notify": { "type": "string", "description": "Optional non-critical notification banner emitted when this widget is upserted." },
        "updated_at_ms": { "type": "integer", "readOnly": true }
    })
}

fn widget_item_variants_json() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "title": "stat",
            "description": "Hero metric with label, optional delta, and typography hints (alias: 'metric').",
            "type": "object",
            "required": ["kind", "label", "value"],
            "properties": {
                "kind": { "type": "string", "enum": ["stat", "metric"] },
                "label": { "type": "string" },
                "value": { "type": "string" },
                "delta": { "type": "string" },
                "tone": { "$ref": "#/$defs/ColorToken" },
                "color": { "$ref": "#/$defs/ColorToken" },
                "size": { "$ref": "#/$defs/TextSize" },
                "mono": { "type": "boolean" },
                "bold": { "type": "boolean" },
                "align": { "$ref": "#/$defs/Align" }
            }
        }),
        serde_json::json!({
            "title": "row",
            "description": "Key-value row with optional right-aligned value and badge (aliases: 'key_value', 'kv').",
            "type": "object",
            "required": ["kind", "label"],
            "properties": {
                "kind": { "type": "string", "enum": ["row", "key_value", "kv"] },
                "label": { "type": "string" },
                "value": { "type": "string" },
                "badge": { "type": "string" },
                "tone": { "$ref": "#/$defs/ColorToken" }
            }
        }),
        serde_json::json!({
            "title": "list",
            "description": "Compact bullet list with optional section heading.",
            "type": "object",
            "required": ["kind", "items"],
            "properties": {
                "kind": { "type": "string", "const": "list" },
                "heading": { "type": "string" },
                "items": { "type": "array", "items": { "type": "string" } }
            }
        }),
        serde_json::json!({
            "title": "status",
            "description": "Status dot + label + state + optional detail.",
            "type": "object",
            "required": ["kind", "label", "state"],
            "properties": {
                "kind": { "type": "string", "const": "status" },
                "label": { "type": "string" },
                "state": { "type": "string" },
                "detail": { "type": "string" },
                "tone": { "$ref": "#/$defs/ColorToken" }
            }
        }),
        serde_json::json!({
            "title": "progress",
            "description": "Horizontal progress bar (0.0..=1.0) with optional detail and color/tone.",
            "type": "object",
            "required": ["kind", "label", "value"],
            "properties": {
                "kind": { "type": "string", "const": "progress" },
                "label": { "type": "string" },
                "value": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                "detail": { "type": "string" },
                "tone": { "$ref": "#/$defs/ColorToken" },
                "color": { "$ref": "#/$defs/ColorToken" }
            }
        }),
        serde_json::json!({
            "title": "text",
            "description": "Styled body text with optional size, mono, bold, align, and hex/tone color.",
            "type": "object",
            "required": ["kind", "text"],
            "properties": {
                "kind": { "type": "string", "const": "text" },
                "text": { "type": "string" },
                "muted": { "type": "boolean" },
                "size": { "$ref": "#/$defs/TextSize" },
                "mono": { "type": "boolean" },
                "bold": { "type": "boolean" },
                "align": { "$ref": "#/$defs/Align" },
                "color": { "$ref": "#/$defs/ColorToken" }
            }
        }),
        serde_json::json!({
            "title": "columns",
            "description": "Horizontal layout (alias: 'hstack'): pass 'columns' metric tiles and/or arbitrary nested 'children' items.",
            "type": "object",
            "required": ["kind"],
            "properties": {
                "kind": { "type": "string", "enum": ["columns", "hstack"] },
                "columns": { "type": "array", "items": { "$ref": "#/$defs/WidgetColumn" } },
                "children": { "type": "array", "items": { "$ref": "#/$defs/WidgetItem" } },
                "spacing": { "type": "integer", "minimum": 0, "maximum": 24 }
            }
        }),
        serde_json::json!({
            "title": "vstack",
            "description": "Vertical stack of nested child items with optional spacing and alignment.",
            "type": "object",
            "required": ["kind", "children"],
            "properties": {
                "kind": { "type": "string", "const": "vstack" },
                "children": { "type": "array", "items": { "$ref": "#/$defs/WidgetItem" } },
                "spacing": { "type": "integer", "minimum": 0, "maximum": 24 },
                "align": { "$ref": "#/$defs/Align" }
            }
        }),
        serde_json::json!({
            "title": "card",
            "description": "Grouped inner tile with World design-system radius, contrast, and optional custom bg/border/padding.",
            "type": "object",
            "required": ["kind", "children"],
            "properties": {
                "kind": { "type": "string", "const": "card" },
                "title": { "type": "string" },
                "children": { "type": "array", "items": { "$ref": "#/$defs/WidgetItem" } },
                "bg": { "$ref": "#/$defs/ColorToken" },
                "border": { "$ref": "#/$defs/ColorToken" },
                "padding": { "type": "integer", "minimum": 6, "maximum": 16 }
            }
        }),
        serde_json::json!({
            "title": "divider",
            "description": "Subtle hairline horizontal divider.",
            "type": "object",
            "required": ["kind"],
            "properties": { "kind": { "type": "string", "const": "divider" } }
        }),
        serde_json::json!({
            "title": "spacer",
            "description": "Flexible spacer with optional min_length in points.",
            "type": "object",
            "required": ["kind"],
            "properties": {
                "kind": { "type": "string", "const": "spacer" },
                "min_length": { "type": "integer", "minimum": 0, "maximum": 64 }
            }
        }),
        serde_json::json!({
            "title": "pills",
            "description": "Row of compact badge pills (aliases: 'badge', 'badges').",
            "type": "object",
            "required": ["kind", "items"],
            "properties": {
                "kind": { "type": "string", "enum": ["pills", "badge", "badges"] },
                "items": { "type": "array", "items": { "$ref": "#/$defs/WidgetPill" } }
            }
        }),
        serde_json::json!({
            "title": "sparkline",
            "description": "Compact trend sparkline ('line' with gradient fill or 'bars').",
            "type": "object",
            "required": ["kind", "values"],
            "properties": {
                "kind": { "type": "string", "const": "sparkline" },
                "label": { "type": "string" },
                "values": { "type": "array", "minItems": 2, "items": { "type": "number" } },
                "value": { "type": "string" },
                "delta": { "type": "string" },
                "tone": { "$ref": "#/$defs/ColorToken" },
                "color": { "$ref": "#/$defs/ColorToken" },
                "style": { "type": "string", "enum": ["line", "bars"], "default": "line" }
            }
        }),
        serde_json::json!({
            "title": "gauge",
            "description": "Circular ring meter (0.0..=1.0) with centered display value, label, and optional subtitle.",
            "type": "object",
            "required": ["kind", "label", "value"],
            "properties": {
                "kind": { "type": "string", "const": "gauge" },
                "label": { "type": "string" },
                "value": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                "display": { "type": "string" },
                "subtitle": { "type": "string" },
                "tone": { "$ref": "#/$defs/ColorToken" },
                "color": { "$ref": "#/$defs/ColorToken" }
            }
        }),
        serde_json::json!({
            "title": "image",
            "description": "Inline base64 data:image/... thumbnail, https:// image URL, or live virtual display snapshot ('display_id').",
            "type": "object",
            "required": ["kind"],
            "properties": {
                "kind": { "type": "string", "const": "image" },
                "display_id": { "type": "string" },
                "data_url": { "type": "string" },
                "url": { "type": "string" },
                "caption": { "type": "string" },
                "height": { "type": "integer", "minimum": 24, "maximum": 280 }
            }
        }),
    ]
}

fn widget_action_def_json() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "required": ["id", "label"],
        "description": "Optional 1-tap button; provide at least one of 'ask', 'open', 'run', or 'payload'. Omit actions entirely for read-only widgets.",
        "properties": {
            "id": { "type": "string", "minLength": 1, "maxLength": 64 },
            "label": { "type": "string", "minLength": 1, "maxLength": 24 },
            "icon": { "type": "string" },
            "style": { "type": "string", "enum": ["primary", "secondary", "destructive"], "default": "secondary" },
            "ask": { "type": "string" },
            "open": { "type": "string", "description": "App, URL, or target to open on the desktop server (not iOS Safari)." },
            "run": { "type": "string", "description": "Shell command to run immediately on the server." },
            "payload": {}
        }
    })
}

fn examples_json() -> serde_json::Value {
    serde_json::json!({
        "small": {
            "hide_header": true,
            "surface": "tinted",
            "accent": "#4BC188",
            "sizes": ["small"],
            "items": [
                { "kind": "gauge", "label": "GPU Load", "value": 0.72, "display": "72%", "subtitle": "61°C", "tone": "ok" },
                { "kind": "sparkline", "label": "15m", "values": [42, 48, 55, 61, 68, 74, 70, 72], "delta": "+8%", "tone": "ok", "style": "line" }
            ],
            "refresh_secs": 900
        },
        "medium": {
            "title": "Cashflow",
            "subtitle": "30d",
            "icon": "chart.bar.fill",
            "surface": "minimal",
            "accent": "blue",
            "sizes": ["medium"],
            "items": [
                {
                    "kind": "columns",
                    "columns": [
                        { "label": "Checking", "value": "$48.2k", "delta": "+6%", "tone": "ok", "progress": 0.78 },
                        { "label": "Burn", "value": "$6.1k", "delta": "-4%", "tone": "ok", "progress": 0.32 }
                    ]
                },
                {
                    "kind": "sparkline",
                    "label": "Daily Net",
                    "values": [12, 19, 15, 24, 21, 29, 27, 34, 31, 38],
                    "value": "+$12.4k",
                    "delta": "+14%",
                    "tone": "ok",
                    "style": "bars"
                }
            ],
            "refresh_secs": 1800
        },
        "large": {
            "title": "Agent Cockpit",
            "subtitle": "linux-box",
            "icon": "terminal.fill",
            "surface": "terminal",
            "accent": "purple",
            "sizes": ["large"],
            "items": [
                {
                    "kind": "columns",
                    "children": [
                        {
                            "kind": "card",
                            "title": "Cluster",
                            "children": [
                                { "kind": "gauge", "label": "E2E", "value": 0.85, "display": "17/20", "tone": "ok" }
                            ]
                        },
                        {
                            "kind": "card",
                            "title": "Throughput",
                            "children": [
                                { "kind": "stat", "label": "Tokens/m", "value": "67k", "delta": "+12%", "tone": "ok", "size": "lg", "mono": true },
                                { "kind": "sparkline", "values": [18, 29, 41, 38, 52, 61, 64, 67], "tone": "ok", "style": "line" }
                            ]
                        }
                    ]
                },
                { "kind": "divider" },
                { "kind": "status", "label": "Display :125", "state": "Agent", "detail": "Chrome CDP", "tone": "ok" },
                {
                    "kind": "pills",
                    "items": [
                        { "label": "Tailscale", "icon": "network", "tone": "ok" },
                        { "label": "0 alerts", "tone": "neutral" }
                    ]
                }
            ],
            "actions": [
                { "id": "pause", "label": "Pause", "icon": "pause.fill", "style": "secondary", "ask": "Pause background agent tasks" },
                { "id": "stop", "label": "Stop", "icon": "stop.fill", "style": "destructive", "ask": "Stop active virtual displays" }
            ],
            "open_target": "app:triage-deck",
            "refresh_secs": 300
        }
    })
}
