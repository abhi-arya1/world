mod inspect;
mod palette;

pub(crate) use inspect::{
    ApprovalOverlayState, InspectHudState, InspectRingState, approval_overlay_view,
    clamp_hud_rect, inspect_hud_view, inspect_ring_view,
};
pub(crate) use palette::{PaletteState, palette_view, place_palette_centered};

use crate::daemon;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AskDelivery {
    /// Sent to daemon and at least one enabled ask webhook is listening.
    Dispatched {
        #[allow(dead_code)]
        ask_id: Option<String>,
        webhook_count: usize,
    },
    /// Recorded in daemon (~/.world/asks.jsonl + ask_created event) so any
    /// connected agent (e.g. Pi auto-listener or `world event watch ask_created`) picks it up.
    Recorded {
        #[allow(dead_code)]
        ask_id: Option<String>,
    },
    /// Local World daemon did not accept the request.
    Failed,
}

impl AskDelivery {
    pub(crate) fn status_line(&self) -> String {
        match self {
            AskDelivery::Dispatched { webhook_count, .. } => {
                if *webhook_count == 1 {
                    "Sent to agent".to_string()
                } else {
                    format!("Sent to {webhook_count} agents")
                }
            }
            AskDelivery::Recorded { .. } => "Sent to World".to_string(),
            AskDelivery::Failed => "World server offline — couldn't send".to_string(),
        }
    }
}

/// Count enabled webhooks subscribed to ask (or * / all events) from GET /webhooks.
fn count_ask_webhooks() -> usize {
    let Some(raw) = daemon::http_get("/webhooks") else {
        return 0;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return 0;
    };
    count_ask_webhooks_from_json(&val)
}

fn count_ask_webhooks_from_json(val: &serde_json::Value) -> usize {
    val.get("webhooks")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|w| {
                    let enabled = w.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true);
                    if !enabled {
                        return false;
                    }
                    let events = w.get("events").and_then(|e| e.as_array());
                    match events {
                        None => true,
                        Some(list) if list.is_empty() => true,
                        Some(list) => list.iter().any(|ev| {
                            ev.as_str()
                                .map(|s| s == "*" || s.eq_ignore_ascii_case("ask"))
                                .unwrap_or(false)
                        }),
                    }
                })
                .count()
        })
        .unwrap_or(0)
}



fn post_ask_and_check_delivery(
    app: &str,
    prompt: &str,
    context: serde_json::Value,
) -> AskDelivery {
    let body = serde_json::json!({
        "app": app,
        "prompt": prompt,
        "context": context,
    })
    .to_string();

    let Some(resp_raw) = daemon::http_post_json("/ask", &body) else {
        return AskDelivery::Failed;
    };
    let resp_json = serde_json::from_str::<serde_json::Value>(&resp_raw).ok();
    let ok = resp_json
        .as_ref()
        .and_then(|v| v.get("ok").and_then(|b| b.as_bool()))
        .unwrap_or(false);
    if !ok {
        return AskDelivery::Failed;
    }
    let ask_id = resp_json
        .as_ref()
        .and_then(|v| v.pointer("/ask/id"))
        .and_then(|s| s.as_str())
        .map(str::to_string);

    let webhook_count = count_ask_webhooks();
    if webhook_count > 0 {
        AskDelivery::Dispatched {
            ask_id,
            webhook_count,
        }
    } else {
        AskDelivery::Recorded { ask_id }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_counter_respects_enabled_and_event_filter() {
        let val = serde_json::json!({
            "ok": true,
            "webhooks": [
                { "enabled": true, "events": ["ask"] },
                { "enabled": true, "events": ["*"] },
                { "enabled": true, "events": [] },
                { "enabled": false, "events": ["ask"] },
                { "enabled": true, "events": ["approval"] }
            ]
        });
        assert_eq!(count_ask_webhooks_from_json(&val), 3);
    }

    #[test]
    fn ask_delivery_status_lines_are_clean_and_never_claim_clipboard_copy() {
        assert_eq!(
            AskDelivery::Recorded { ask_id: Some("a1".into()) }.status_line(),
            "Sent to World"
        );
        assert_eq!(
            AskDelivery::Dispatched { ask_id: None, webhook_count: 1 }.status_line(),
            "Sent to agent"
        );
        assert_eq!(
            AskDelivery::Dispatched { ask_id: None, webhook_count: 2 }.status_line(),
            "Sent to 2 agents"
        );
    }
}


