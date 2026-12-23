use super::compact::{ToolOutput, compact_run_meta, mime_for};
use crate::types::*;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};

pub(super) fn parse_do_steps(args: &Value) -> Result<Vec<Step>> {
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

pub(super) fn parse_where_filters(args: &Value) -> Vec<(String, char, String)> {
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

pub(super) fn lookup_event_field(ev: &WorldEvent, key: &str) -> Option<String> {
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

pub(super) fn event_matches_where(ev: &WorldEvent, filters: &[(String, char, String)]) -> bool {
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

pub(super) fn event_kinds_json() -> Value {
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

pub(super) fn run_resp_to_mcp(resp: RunResponse) -> Result<ToolOutput> {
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

