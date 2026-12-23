use super::preview::truncate_str;
use super::spec::default_sizes;
use super::{WidgetItem, WidgetSize, WidgetSpec, validate_widget_id};

/// Canonical JSON Schema, size budgets, and working examples for World widgets.
///
/// Designed to be printed directly by world widget schema / world widgets schema so agents
/// and humans can author valid, well-proportioned widgets without reading source code.
pub fn widget_schema_json() -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://world.abhia.dev/schemas/widget-spec.v1.json",
        "title": "World WidgetSpec",
        "description": "Declarative, glanceable card rendered natively by World iOS WidgetKit and in-app views.",
        "size_budgets": {
            "small": {
                "ios_grid": "2x2 (square)",
                "recommended_max_items": 2,
                "hard_max_items": 3,
                "recommended_max_actions": 1,
                "hard_max_actions": 2,
                "max_list_items": 3,
                "max_title_chars": 24,
                "max_label_chars": 22,
                "max_value_chars": 16,
                "max_text_chars": 80,
                "renderer": "iOS renders small in compact mode: hard-caps at 3 items, 2 actions, 3 list bullets, hides status.detail and server name, clamps text to 2 lines.",
                "notes": "Small widgets are 2x2 squares; prefer 1 hero stat + 1 status/row or a short 2-3 item list."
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
                "renderer": "iOS renders medium in full mode: up to 6 recommended items (hard cap 8), 4 actions, 6 list bullets, shows status.detail and server name, text up to 4 lines.",
                "notes": "Medium widgets are 4x2 wide rectangles; great for a stat + 2-3 status/rows + 1-2 quick action buttons."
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
                "renderer": "iOS renders large in full mode: up to 8 items, 4 actions, 6 list bullets, shows status.detail and server name, text up to 4 lines.",
                "notes": "Large widgets are 4x4 squares (full dashboards); combine stats, progress bars, rows, checklists, and up to 4 actions."
            }
        },
        "type": "object",
        "required": ["title"],
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "pattern": "^[A-Za-z0-9_-]{1,64}$",
                "description": "Filename-safe slug (supplied via URL path or CLI arg on upsert)."
            },
            "title": {
                "type": "string",
                "minLength": 1,
                "maxLength": 48,
                "description": "Header title shown at the top of the widget."
            },
            "subtitle": {
                "type": "string",
                "maxLength": 32,
                "description": "Optional short muted subtitle beside the title (e.g. 'prod', 'main')."
            },
            "icon": {
                "type": "string",
                "description": "Optional SF Symbol name rendered in the header (e.g. 'bolt.fill', 'cpu', 'tray.fill', 'sparkles')."
            },
            "accent": {
                "type": "string",
                "description": "Accent color token: 'blue' | 'green' | 'orange' | 'red' | 'purple' | 'neutral' | '#RRGGBB'."
            },
            "sizes": {
                "type": "array",
                "items": { "type": "string", "enum": ["small", "medium", "large"] },
                "default": ["small", "medium"],
                "description": "WidgetKit size families this widget is designed for."
            },
            "items": {
                "type": "array",
                "description": "Ordered content blocks rendered inside the widget body.",
                "items": { "$ref": "#/$defs/WidgetItem" }
            },
            "actions": {
                "type": "array",
                "maxItems": 4,
                "description": "Optional 1-tap interactive buttons (iOS 17+ WidgetKit + in-app).",
                "items": { "$ref": "#/$defs/WidgetAction" }
            },
            "open_target": {
                "type": "string",
                "description": "Optional deep link when tapping the widget body (e.g. 'app:triage-deck', 'display:disp-1')."
            },
            "refresh_secs": {
                "type": "integer",
                "minimum": 15,
                "description": "Suggested WidgetKit timeline refresh interval in seconds."
            },
            "notify": {
                "type": "string",
                "description": "Optional non-critical notification banner emitted when this widget is upserted."
            },
            "updated_at_ms": {
                "type": "integer",
                "readOnly": true,
                "description": "Server-assigned Unix timestamp in milliseconds."
            }
        },
        "$defs": {
            "Tone": {
                "type": "string",
                "enum": ["ok", "good", "green", "warn", "warning", "pending", "orange", "err", "error", "bad", "red", "info", "blue", "neutral"],
                "description": "Semantic color tone for deltas, badges, and status dots."
            },
            "WidgetItem": {
                "oneOf": [
                    {
                        "title": "stat",
                        "description": "Big hero metric with label and optional delta (alias: 'metric').",
                        "type": "object",
                        "required": ["kind", "label", "value"],
                        "properties": {
                            "kind": { "type": "string", "enum": ["stat", "metric"] },
                            "label": { "type": "string" },
                            "value": { "type": "string" },
                            "delta": { "type": "string" },
                            "tone": { "$ref": "#/$defs/Tone" }
                        }
                    },
                    {
                        "title": "row",
                        "description": "Key-value row with optional right-aligned value and badge (aliases: 'key_value', 'kv').",
                        "type": "object",
                        "required": ["kind", "label"],
                        "properties": {
                            "kind": { "type": "string", "enum": ["row", "key_value", "kv"] },
                            "label": { "type": "string" },
                            "value": { "type": "string" },
                            "badge": { "type": "string" },
                            "tone": { "$ref": "#/$defs/Tone" }
                        }
                    },
                    {
                        "title": "list",
                        "description": "Compact bullet list with optional section heading.",
                        "type": "object",
                        "required": ["kind", "items"],
                        "properties": {
                            "kind": { "type": "string", "const": "list" },
                            "heading": { "type": "string" },
                            "items": { "type": "array", "items": { "type": "string" } }
                        }
                    },
                    {
                        "title": "status",
                        "description": "Status dot + label + state + optional detail.",
                        "type": "object",
                        "required": ["kind", "label", "state"],
                        "properties": {
                            "kind": { "type": "string", "const": "status" },
                            "label": { "type": "string" },
                            "state": { "type": "string" },
                            "detail": { "type": "string" },
                            "tone": { "$ref": "#/$defs/Tone" }
                        }
                    },
                    {
                        "title": "progress",
                        "description": "Horizontal progress bar with value in 0.0..=1.0 and optional detail label.",
                        "type": "object",
                        "required": ["kind", "label", "value"],
                        "properties": {
                            "kind": { "type": "string", "const": "progress" },
                            "label": { "type": "string" },
                            "value": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "detail": { "type": "string" }
                        }
                    },
                    {
                        "title": "text",
                        "description": "Plain body text or muted status note.",
                        "type": "object",
                        "required": ["kind", "text"],
                        "properties": {
                            "kind": { "type": "string", "const": "text" },
                            "text": { "type": "string" },
                            "muted": { "type": "boolean" }
                        }
                    }
                ]
            },
            "WidgetAction": {
                "type": "object",
                "required": ["id", "label"],
                "description": "Interactive 1-tap button; provide at least one of 'ask', 'open', 'run', or 'payload'.",
                "properties": {
                    "id": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "label": { "type": "string", "minLength": 1, "maxLength": 24 },
                    "icon": { "type": "string", "description": "Optional SF Symbol name." },
                    "style": { "type": "string", "enum": ["primary", "secondary", "destructive"], "default": "secondary" },
                    "ask": { "type": "string", "description": "Prompt submitted to /ask when tapped (async agent turn)." },
                    "open": { "type": "string", "description": "App, URL, or target to open on the desktop server (not iOS Safari; no-op on headless Linux without a display)." },
                    "run": { "type": "string", "description": "Shell command to run immediately on the server (best for instant Refresh buttons that re-run 'world widget set')." },
                    "payload": { "description": "Arbitrary JSON payload forwarded with widget.action." }
                }
            }
        },
        "examples": {
            "small": {
                "title": "CI",
                "subtitle": "main",
                "icon": "checkmark.seal.fill",
                "accent": "green",
                "sizes": ["small"],
                "items": [
                    { "kind": "stat", "label": "Passing", "value": "52/52", "delta": "100%", "tone": "ok" },
                    { "kind": "status", "label": "Release", "state": "Live", "tone": "ok" }
                ],
                "actions": [
                    { "id": "rerun", "label": "Rerun", "icon": "arrow.clockwise", "style": "primary", "ask": "Rerun latest CI workflow" }
                ]
            },
            "medium": {
                "title": "Deploys",
                "subtitle": "prod",
                "icon": "bolt.fill",
                "accent": "blue",
                "sizes": ["medium"],
                "items": [
                    { "kind": "stat", "label": "Healthy", "value": "4/4", "delta": "+0", "tone": "ok" },
                    { "kind": "row", "label": "world.abhia.dev", "value": "18ms", "badge": "200", "tone": "ok" },
                    { "kind": "progress", "label": "Rollout", "value": 0.75, "detail": "3/4 regions" }
                ],
                "actions": [
                    { "id": "deploy", "label": "Deploy", "icon": "paperplane.fill", "style": "primary", "ask": "Deploy latest main to prod" },
                    { "id": "logs", "label": "Logs", "icon": "doc.text", "open": "https://world.abhia.dev" }
                ],
                "refresh_secs": 60
            },
            "large": {
                "title": "Agent Cockpit",
                "subtitle": "linux-box",
                "icon": "sparkles",
                "accent": "purple",
                "sizes": ["large"],
                "items": [
                    { "kind": "stat", "label": "Active Tasks", "value": "3", "delta": "2 green", "tone": "ok" },
                    { "kind": "status", "label": "Display :125", "state": "Agent", "detail": "Chrome CDP", "tone": "ok" },
                    { "kind": "progress", "label": "E2E Suite", "value": 0.85, "detail": "17/20" },
                    { "kind": "row", "label": "Queue", "value": "1 pending", "badge": "low", "tone": "info" },
                    { "kind": "list", "heading": "Recent", "items": ["v0.4.2 CLI slim-down", "APNs push verified", "Widget schema shipped"] },
                    { "kind": "text", "text": "All systems nominal. Tap an action to intervene.", "muted": true }
                ],
                "actions": [
                    { "id": "status", "label": "Status", "icon": "waveform.path.ecg", "style": "primary", "ask": "Summarize current agent status" },
                    { "id": "pause", "label": "Pause", "icon": "pause.fill", "style": "secondary", "ask": "Pause background agent tasks" },
                    { "id": "stop", "label": "Stop", "icon": "stop.fill", "style": "destructive", "ask": "Stop active virtual displays" }
                ],
                "open_target": "app:triage-deck",
                "refresh_secs": 30
            }
        }
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SizeBudget {
    pub(super) name: &'static str,
    pub(super) max_items: usize,
    pub(super) max_actions: usize,
    pub(super) max_list_items: usize,
    max_title: usize,
    max_label: usize,
    max_value: usize,
    max_text: usize,
}

pub(super) fn budget_for_size(size: WidgetSize) -> SizeBudget {
    match size {
        WidgetSize::Small => SizeBudget {
            name: "small",
            max_items: 3,
            max_actions: 2,
            max_list_items: 3,
            max_title: 24,
            max_label: 22,
            max_value: 16,
            max_text: 80,
        },
        WidgetSize::Medium => SizeBudget {
            name: "medium",
            max_items: 6,
            max_actions: 4,
            max_list_items: 4,
            max_title: 36,
            max_label: 36,
            max_value: 24,
            max_text: 160,
        },
        WidgetSize::Large => SizeBudget {
            name: "large",
            max_items: 8,
            max_actions: 4,
            max_list_items: 6,
            max_title: 40,
            max_label: 44,
            max_value: 28,
            max_text: 280,
        },
    }
}

fn is_valid_accent(accent: &str) -> bool {
    let a = accent.trim();
    if matches!(
        a.to_ascii_lowercase().as_str(),
        "blue" | "green" | "orange" | "red" | "purple" | "neutral"
    ) {
        return true;
    }
    a.len() == 7 && a.starts_with('#') && a[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validate a WidgetSpec against WidgetKit layout budgets and structural constraints.
/// Returns human- and agent-readable warnings (empty Vec means clean).
pub fn validate_widget_spec(spec: &WidgetSpec) -> Vec<String> {
    let mut warnings = Vec::new();

    if let Err(e) = validate_widget_id(&spec.id) {
        warnings.push(format!("invalid widget id: {e}"));
    }
    if spec.title.trim().is_empty() {
        warnings.push("title must not be empty".to_string());
    }
    if spec.sizes.is_empty() {
        warnings.push("sizes is empty; iOS defaults to [small, medium]".to_string());
    }
    if let Some(ref accent) = spec.accent {
        if !is_valid_accent(accent) {
            warnings.push(format!(
                "accent '{accent}' is not a standard token (blue|green|orange|red|purple|neutral|#RRGGBB)"
            ));
        }
    }
    if let Some(secs) = spec.refresh_secs {
        if secs < 15 {
            warnings.push(format!(
                "refresh_secs={secs} is below 15s; iOS WidgetKit throttles rapid reloads"
            ));
        }
    }
    if spec.items.is_empty() && spec.actions.is_empty() {
        warnings.push("widget has no items and no actions; card will render empty".to_string());
    }

    let sizes = if spec.sizes.is_empty() {
        default_sizes()
    } else {
        spec.sizes.clone()
    };
    let tightest = if sizes.contains(&WidgetSize::Small) {
        WidgetSize::Small
    } else if sizes.contains(&WidgetSize::Medium) {
        WidgetSize::Medium
    } else {
        WidgetSize::Large
    };
    let budget = budget_for_size(tightest);

    let title_len = spec.title.chars().count();
    if title_len > budget.max_title {
        warnings.push(format!(
            "title is {title_len} chars (recommended <= {} for {} widgets; will truncate)",
            budget.max_title, budget.name
        ));
    }
    if spec.items.len() > budget.max_items {
        warnings.push(format!(
            "widget has {} items, exceeding {} budget of {} (extra items will be clipped on iOS)",
            spec.items.len(),
            budget.name,
            budget.max_items
        ));
    }
    if spec.actions.len() > budget.max_actions {
        warnings.push(format!(
            "widget has {} actions, exceeding {} budget of {} (extra actions will be hidden on iOS)",
            spec.actions.len(),
            budget.name,
            budget.max_actions
        ));
    }

    for (idx, item) in spec.items.iter().enumerate() {
        match item {
            WidgetItem::Stat { label, value, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (stat): label is empty"));
                } else if label.chars().count() > budget.max_label {
                    warnings.push(format!(
                        "items[{idx}] (stat): label '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(label, 20),
                        label.chars().count(),
                        budget.max_label,
                        budget.name
                    ));
                }
                if value.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (stat): value is empty"));
                } else if value.chars().count() > budget.max_value {
                    warnings.push(format!(
                        "items[{idx}] (stat): value '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(value, 16),
                        value.chars().count(),
                        budget.max_value,
                        budget.name
                    ));
                }
            }
            WidgetItem::Row { label, value, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (row): label is empty"));
                } else if label.chars().count() > budget.max_label {
                    warnings.push(format!(
                        "items[{idx}] (row): label '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(label, 20),
                        label.chars().count(),
                        budget.max_label,
                        budget.name
                    ));
                }
                if let Some(v) = value {
                    if v.chars().count() > budget.max_value {
                        warnings.push(format!(
                            "items[{idx}] (row): value '{}' is {} chars (recommended <= {} for {})",
                            truncate_str(v, 16),
                            v.chars().count(),
                            budget.max_value,
                            budget.name
                        ));
                    }
                }
            }
            WidgetItem::List { items, .. } => {
                if items.is_empty() {
                    warnings.push(format!("items[{idx}] (list): items array is empty"));
                } else if items.len() > budget.max_list_items {
                    warnings.push(format!(
                        "items[{idx}] (list): has {} entries, exceeding {} limit of {} (rest clipped)",
                        items.len(),
                        budget.name,
                        budget.max_list_items
                    ));
                }
            }
            WidgetItem::Status { label, state, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (status): label is empty"));
                } else if label.chars().count() > budget.max_label {
                    warnings.push(format!(
                        "items[{idx}] (status): label '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(label, 20),
                        label.chars().count(),
                        budget.max_label,
                        budget.name
                    ));
                }
                if state.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (status): state is empty"));
                }
            }
            WidgetItem::Progress { label, value, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (progress): label is empty"));
                }
                if !value.is_finite() || *value < 0.0 || *value > 1.0 {
                    warnings.push(format!(
                        "items[{idx}] (progress): value {value} is outside 0.0..=1.0 (will be clamped)"
                    ));
                }
            }
            WidgetItem::Text { text, .. } => {
                if text.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (text): text is empty"));
                } else if text.chars().count() > budget.max_text {
                    warnings.push(format!(
                        "items[{idx}] (text): text is {} chars (recommended <= {} for {})",
                        text.chars().count(),
                        budget.max_text,
                        budget.name
                    ));
                }
            }
        }
    }

    let mut seen_action_ids = std::collections::HashSet::new();
    for (idx, act) in spec.actions.iter().enumerate() {
        let aid = act.id.trim();
        if aid.is_empty() {
            warnings.push(format!("actions[{idx}]: id must not be empty"));
        } else if !seen_action_ids.insert(aid.to_string()) {
            warnings.push(format!("actions[{idx}]: duplicate action id '{aid}'"));
        }
        if act.label.trim().is_empty() {
            warnings.push(format!("actions[{idx}] ('{aid}'): label must not be empty"));
        } else if act.label.chars().count() > 24 {
            warnings.push(format!(
                "actions[{idx}] ('{aid}'): label is {} chars (recommended <= 24)",
                act.label.chars().count()
            ));
        }
        if let Some(ref style) = act.style {
            if !matches!(
                style.trim().to_ascii_lowercase().as_str(),
                "primary" | "secondary" | "destructive"
            ) {
                warnings.push(format!(
                    "actions[{idx}] ('{aid}'): unknown style '{style}' (expected primary|secondary|destructive)"
                ));
            }
        }
        if act.ask.is_none() && act.open.is_none() && act.run.is_none() && act.payload.is_none() {
            warnings.push(format!(
                "actions[{idx}] ('{aid}'): has no ask/open/run/payload handler"
            ));
        }
    }

    warnings
}

