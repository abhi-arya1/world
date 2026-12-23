mod inspect;
mod palette;

pub(crate) use inspect::{
    ApprovalOverlayState, InspectHudState, InspectRingState, approval_overlay_view,
    clamp_hud_rect, inspect_hud_view, inspect_ring_view,
};
pub(crate) use palette::{PaletteState, palette_view, place_palette_centered};

use crate::daemon;
use crate::inspector;

/// so any connected agent immediately knows the active Space, Display, and machine state.
#[derive(Clone, Debug, Default)]
pub(crate) struct AskWorkspaceContext {
    pub(crate) source: &'static str,
    pub(crate) active_space: Option<String>,
    pub(crate) active_display: Option<String>,
    pub(crate) hostname: String,
    pub(crate) spaces_count: usize,
    pub(crate) displays_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AskDelivery {
    /// Sent to daemon and at least one enabled ask webhook is listening.
    Dispatched {
        #[allow(dead_code)]
        ask_id: Option<String>,
        webhook_count: usize,
    },
    /// Recorded in daemon (~/.world/asks.jsonl + ask_created SSE event), but no ask
    /// webhook is registered; a structured handoff prompt was copied to the clipboard if possible.
    RecordedNoWebhook {
        #[allow(dead_code)]
        ask_id: Option<String>,
        copied_to_clipboard: bool,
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
            AskDelivery::RecordedNoWebhook {
                copied_to_clipboard: true,
                ..
            } => "Saved to World · prompt copied (no agent webhook)".to_string(),
            AskDelivery::RecordedNoWebhook {
                copied_to_clipboard: false,
                ..
            } => "Saved to World · run 'world event wait ask_created' or add a webhook".to_string(),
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

/// Best-effort handoff to system clipboard when no ask webhook is configured, so the user can
/// immediately paste the structured prompt+context into Pi / Claude Code / Codex.
fn copy_text_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let candidates: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else {
        &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ]
    };

    for (bin, args) in candidates {
        if let Ok(mut child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            // Bounded wait (up to 500ms) so a hung clipboard helper can never stall the ask thread.
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        if status.success() {
                            return true;
                        }
                        break;
                    }
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
    }
    false
}

fn format_handoff_clipboard(prompt: &str, context: &serde_json::Value) -> String {
    let mut out = String::from(prompt.trim());
    let mut lines: Vec<String> = Vec::new();
    if let Some(intent) = context.get("intent").and_then(|v| v.as_str()) {
        let prim = context
            .get("suggested_primitive")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if prim.is_empty() {
            lines.push(format!("intent: {intent}"));
        } else {
            lines.push(format!("intent: {intent} ({prim})"));
        }
    }
    if let Some(app) = context
        .get("app")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        let role = context.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let label = context.get("label").and_then(|v| v.as_str()).unwrap_or("");
        lines.push(format!("target: {app} · {role} · {label}"));
    }
    if let Some(win) = context
        .get("window_title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("window: {win}"));
    }
    if let Some(url) = context
        .get("url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("url: {url}"));
    }
    if let Some(space) = context
        .get("active_space")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("active_space: {space}"));
    }
    if let Some(disp) = context
        .get("active_display")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("active_display: {disp}"));
    }
    if !lines.is_empty() {
        out.push_str("\n\n[world context]\n");
        out.push_str(&lines.join("\n"));
    }
    out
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
        let handoff = format_handoff_clipboard(prompt, &context);
        let copied = copy_text_to_clipboard(&handoff);
        AskDelivery::RecordedNoWebhook {
            ask_id,
            copied_to_clipboard: copied,
        }
    }
}

fn build_workspace_ask_context(prompt: &str, ws: &AskWorkspaceContext) -> serde_json::Value {
    let (intent, suggested_primitive) = inspector::infer_customizable_intent(prompt, false);
    serde_json::json!({
        "kind": "command_palette_ask",
        "source": ws.source,
        "intent": intent,
        "suggested_primitive": suggested_primitive,
        "active_space": ws.active_space,
        "active_display": ws.active_display,
        "hostname": ws.hostname,
        "spaces_count": ws.spaces_count,
        "displays_count": ws.displays_count,
    })
}

pub(crate) fn dispatch_palette_ask(
    prompt: String,
    ws: AskWorkspaceContext,
    on_done: Option<Box<dyn FnOnce(AskDelivery) + Send + 'static>>,
) {
    let trimmed = prompt.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let context = build_workspace_ask_context(&trimmed, &ws);
        let delivery = post_ask_and_check_delivery("command-palette", &trimmed, context);
        if let Some(cb) = on_done {
            cb(delivery);
        }
    });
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
    fn handoff_clipboard_includes_structured_target_context() {
        let ctx = serde_json::json!({
            "intent": "mod",
            "suggested_primitive": "world mod",
            "app": "Google Chrome",
            "role": "AXGroup",
            "label": "Sidebar",
            "window_title": "Linear",
            "url": "https://linear.app"
        });
        let text = format_handoff_clipboard("hide this sidebar", &ctx);
        assert!(text.starts_with("hide this sidebar"));
        assert!(text.contains("intent: mod (world mod)"));
        assert!(text.contains("target: Google Chrome · AXGroup · Sidebar"));
        assert!(text.contains("url: https://linear.app"));
    }

    #[test]
    fn workspace_ask_context_populates_intent_and_active_fields() {
        let ws = AskWorkspaceContext {
            source: "home_capsule",
            active_space: Some("triage-deck".into()),
            active_display: Some("disp-123".into()),
            hostname: "mbp".into(),
            spaces_count: 2,
            displays_count: 1,
        };
        let ctx = build_workspace_ask_context("make an iPhone widget for unread PRs", &ws);
        assert_eq!(ctx["kind"], "command_palette_ask");
        assert_eq!(ctx["source"], "home_capsule");
        assert_eq!(ctx["intent"], "widget");
        assert_eq!(ctx["suggested_primitive"], "world widget");
        assert_eq!(ctx["active_space"], "triage-deck");
        assert_eq!(ctx["active_display"], "disp-123");
    }
}


