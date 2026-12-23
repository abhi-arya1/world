use std::sync::{Arc, Mutex};

use rune::{
    Align, AppHandle, Color, Cx, DisplayTarget, El, Key, KeyEvent, OverlayHandle, OverlayPlacement, ScreenEdge,
    TextEdit, Tx, col, el, row, text, text_input,
};

use crate::bridge::open_url_detached;
use crate::daemon::{self, ApprovalItem, WorldAppEntry};
use crate::design::{
    Palette, floating_panel, floating_panel_auto, primary_button, quiet_button, rad, send_orb,
    shortcut_badge, ty, ui_icon,
};
use crate::{HostState, icons, inspector, settings::AppSettings, user_config};

pub(crate) struct PaletteState {
    pub(crate) query: TextEdit,
    pub(crate) picked: usize,
    pub(crate) apps: Vec<WorldAppEntry>,
    pub(crate) commands: Vec<user_config::CustomCommand>,
    pub(crate) settings: AppSettings,
    pub(crate) host_rect: Arc<Mutex<Option<[f32; 4]>>>,
    pub(crate) me: AppHandle<PaletteState>,
    pub(crate) host: AppHandle<HostState>,
}

const PALETTE_W: f32 = 460.0;
const PALETTE_ANCHOR_H: f32 = 140.0;

pub(crate) fn place_palette_centered(
    pal: &AppHandle<PaletteState>,
    host: Option<&AppHandle<HostState>>,
    rect_slot: &Arc<Mutex<Option<[f32; 4]>>>,
) {
    let host_visible = host
        .map(|h| h.is_visible() && !h.is_minimized().unwrap_or(false))
        .unwrap_or(false);
    let win_rect = if host_visible {
        rect_slot.lock().ok().and_then(|g| *g)
    } else {
        None
    };

    if let Some([wx, wy, ww, wh]) = win_rect {
        if ww >= 200.0 && wh >= 160.0 {
            let x = wx + (ww - PALETTE_W) * 0.5;
            // Position near upper-center of the World window (24% down from top of window)
            let y = wy + ((wh - PALETTE_ANCHOR_H) * 0.28).max(56.0);
            pal.place(
                DisplayTarget::Primary,
                OverlayPlacement::Rect {
                    x,
                    y,
                    width: PALETTE_W,
                    height: PALETTE_ANCHOR_H,
                },
            );
            return;
        }
    }

    // Fallback when World is minimized / hidden: centered on active display
    pal.place(
        DisplayTarget::Primary,
        OverlayPlacement::Edge {
            edge: ScreenEdge::Top,
            margin: 180.0,
            align: Align::Center,
            inset: 0.0,
        },
    );
}

pub(crate) struct ApprovalOverlayState {
    pub(crate) items: Vec<ApprovalItem>,
    pub(crate) host: AppHandle<HostState>,
}

pub(crate) fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

pub(crate) fn filtered_apps<'a>(apps: &'a [WorldAppEntry], query: &str) -> Vec<&'a WorldAppEntry> {
    apps.iter()
        .filter(|a| {
            contains_ci(&a.title, query)
                || contains_ci(&a.id, query)
                || contains_ci(&a.description, query)
        })
        .collect()
}

/// Calm, single-purpose permissions onboarding (Rams / Ive / Rex).
/// Seamless single-surface window (no mismatched titlebar seam), subtle listening hint,
/// and a quiet escape hatch so you're never locked out of World.
/// Hex-style permission row inside the 440pt onboarding checklist:
/// 16px vector icon spine, title + muted description, right-aligned Allow / ✓ Allowed pill.

/// Ambient workspace context attached to Ask Anything submits (Home capsule & ⌘K palette)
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

/// Concentric Liquid Glass ⌘K palette (Deadbolt / Anomaly geometry:
/// 14pt frame, 6pt pad, 8pt rows, 0.5pt top-lit rim, zero focus rings).
pub(crate) fn palette_view(s: &PaletteState, cx: &mut Cx<PaletteState>) -> El {
    cx.focus_ring(0.0, 0.0, Color::TRANSPARENT);
    let p = Palette::for_settings(&s.settings, cx.system_dark());
    let matches = filtered_apps(&s.apps, &s.query.text);
    let trimmed = s.query.text.trim().to_string();
    let has_text = !trimmed.is_empty();
    let visible_apps = matches.len().min(5);

    let input_row = row()
        .w_full()
        .h(48.0)
        .pl(16.0)
        .pr(8.0)
        .center_y()
        .gap(8.0)
        .child(
            text_input(&s.query, ty::INPUT)
                .key("palette-input")
                .label("Ask anything or jump to space")
                .single_line()
                .grow(1.0)
                .color(p.ink)
                .placeholder("Ask anything…", p.ink_tertiary)
                .on_edit(|s: &mut PaletteState| &mut s.query)
                .on_input_change(|s: &mut PaletteState, _| s.picked = 0)
                .on_input_key(|s: &mut PaletteState, ev: &KeyEvent, tx: &mut Tx| {
                    let count = filtered_apps(&s.apps, &s.query.text).len().min(5);
                    match ev.key {
                        Key::Down if count > 0 => s.picked = (s.picked + 1) % count,
                        Key::Up if count > 0 => s.picked = (s.picked + count - 1) % count,
                        Key::Escape => tx.close_window(),
                        _ => return false,
                    }
                    true
                })
                .on_submit(|s: &mut PaletteState, tx: &mut Tx| {
                    let matches = filtered_apps(&s.apps, &s.query.text);
                    let trimmed = s.query.text.trim().to_string();
                    if !matches.is_empty() && s.picked < matches.len().min(5) && !trimmed.contains(' ') {
                        let id = matches[s.picked].id.clone();
                        s.host.update(move |h, _| h.open_app(&id));
                        s.host.focus();
                        s.query.clear();
                        tx.close_window();
                    } else if !trimmed.is_empty() {
                        let ws = AskWorkspaceContext {
                            source: "command_palette",
                            spaces_count: s.apps.len(),
                            ..Default::default()
                        };
                        let host = s.host.clone();
                        dispatch_palette_ask(
                            trimmed,
                            ws,
                            Some(Box::new(move |delivery| {
                                let line = delivery.status_line();
                                host.update(move |h, _| h.set_status_note(line));
                            })),
                        );
                        s.query.clear();
                        tx.close_window();
                    }
                }),
        )
        .child(send_orb(p, "palette-send", has_text, |s: &mut PaletteState, tx: &mut Tx| {
            let prompt = s.query.text.trim().to_string();
            if !prompt.is_empty() {
                let ws = AskWorkspaceContext {
                    source: "command_palette",
                    spaces_count: s.apps.len(),
                    ..Default::default()
                };
                let host = s.host.clone();
                dispatch_palette_ask(
                    prompt,
                    ws,
                    Some(Box::new(move |delivery| {
                        let line = delivery.status_line();
                        host.update(move |h, _| h.set_status_note(line));
                    })),
                );
                s.query.clear();
                tx.close_window();
            }
        }));

    let mut content = col().w_full().child(input_row);

    let matching_cmds: Vec<_> = s
        .commands
        .iter()
        .filter(|c| {
            let q = trimmed.to_lowercase();
            q.is_empty() || c.title.to_lowercase().contains(&q) || c.id.to_lowercase().contains(&q)
        })
        .take(4)
        .cloned()
        .collect();

    if visible_apps > 0 || !matching_cmds.is_empty() {
        content = content.child(el().w_full().h(0.5).fill(p.hairline));
        let mut rows = col().w_full().px(6.0).py(6.0).gap(1.0);
        for (idx, app) in matches.iter().take(5).enumerate() {
            let selected = idx == s.picked && !trimmed.contains(' ');
            let app_id = app.id.clone();
            let title = app.title.clone();
            rows = rows.child(
                row()
                    .key(format!("pal-row-{idx}"))
                    .role("button")
                    .label(&title)
                    .w_full()
                    .h(34.0)
                    .px(10.0)
                    .center_y()
                    .radius(rad::ROW)
                    .continuous_corners()
                    .fill(if selected { p.hover } else { Color::TRANSPARENT })
                    .hover(p.hover)
                    .on_press(move |s: &mut PaletteState, tx: &mut Tx| {
                        let id = app_id.clone();
                        s.host.update(move |h, _| h.open_app(&id));
                        s.host.focus();
                        s.query.clear();
                        tx.close_window();
                    })
                    .gap(9.0)
                    .child(ui_icon(
                        icons::space_icon(&app.id),
                        if selected { p.ink } else { p.ink_secondary },
                    ))
                    .child(text(title).font(ty::CONTROL).color(p.ink))
                    .child(el().grow(1.0))
                    .child(shortcut_badge(p, &[&icons::RETURN_KEY], None)),
            );
        }
        for (cidx, cmd) in matching_cmds.into_iter().enumerate() {
            let action = cmd.action.clone();
            let title = cmd.title.clone();
            let sub = cmd.subtitle.clone();
            rows = rows.child(
                row()
                    .key(format!("pal-cmd-{cidx}"))
                    .role("button")
                    .label(&title)
                    .w_full()
                    .h(34.0)
                    .px(10.0)
                    .center_y()
                    .radius(rad::ROW)
                    .continuous_corners()
                    .fill(Color::TRANSPARENT)
                    .hover(p.hover)
                    .on_press(move |s: &mut PaletteState, tx: &mut Tx| {
                        if let Some(id) = action.strip_prefix("open_app:") {
                            let id = id.to_string();
                            s.host.update(move |h, _| h.open_app(&id));
                            s.host.focus();
                        } else if let Some(prompt) = action.strip_prefix("ask:") {
                            let ws = AskWorkspaceContext {
                                source: "custom_command",
                                spaces_count: s.apps.len(),
                                ..Default::default()
                            };
                            let host = s.host.clone();
                            dispatch_palette_ask(
                                prompt.to_string(),
                                ws,
                                Some(Box::new(move |delivery| {
                                    let line = delivery.status_line();
                                    host.update(move |h, _| h.set_status_note(line));
                                })),
                            );
                        } else if let Some(url) = action.strip_prefix("open_url:") {
                            open_url_detached(url);
                        } else if action == "reload" {
                            s.host.update(|h, _| h.reload_user_config());
                        }
                        s.query.clear();
                        tx.close_window();
                    })
                    .gap(9.0)
                    .child(ui_icon(&icons::KEYBOARD, p.accent))
                    .child(text(title).font(ty::CONTROL).color(p.ink))
                    .child(text(sub).font(ty::LABEL).color(p.ink_tertiary))
                    .child(el().grow(1.0)),
            );
        }
        content = content.child(rows);
    }

    floating_panel_auto(p, "palette-panel", rad::FRAME, content)
}

/// Calm, unmistakable floating approval card.
pub(crate) fn approval_overlay_view(s: &ApprovalOverlayState, cx: &mut Cx<ApprovalOverlayState>) -> El {
    let p = Palette::of(cx.system_dark());
    let Some(first) = s.items.first() else {
        return el().size(1.0, 1.0);
    };

    let id_approve = first.id.clone();
    let id_deny = first.id.clone();

    let content = col()
        .w_full()
        .h_full()
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .child(
            text(first.action.clone())
                .w_full()
                .wrap()
                .font(ty::BODY)
                .color(p.ink),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(quiet_button(
                    p,
                    "apr-deny",
                    "Deny",
                    move |s: &mut ApprovalOverlayState, _| {
                        let id = id_deny.clone();
                        let id2 = id.clone();
                        s.items.retain(|a| a.id != id);
                        std::thread::spawn(move || {
                            let _ = daemon::decide_approval(&id, false);
                        });
                        s.host.update(move |h, _| {
                            h.snap.pending_approvals.retain(|a| a.id != id2);
                        });
                    },
                ))
                .child(primary_button(
                    p,
                    "apr-approve",
                    "Approve",
                    move |s: &mut ApprovalOverlayState, _| {
                        let id = id_approve.clone();
                        let id2 = id.clone();
                        s.items.retain(|a| a.id != id);
                        std::thread::spawn(move || {
                            let _ = daemon::decide_approval(&id, true);
                        });
                        s.host.update(move |h, _| {
                            h.snap.pending_approvals.retain(|a| a.id != id2);
                        });
                    },
                )),
        );

    floating_panel(p, "approval-panel", rad::CARD, content)
}

pub(crate) struct InspectRingState {
    pub(crate) visible: bool,
}

pub(crate) fn inspect_ring_view(s: &InspectRingState, cx: &mut Cx<InspectRingState>) -> El {
    if !s.visible {
        return el().size(1.0, 1.0);
    }
    let p = Palette::of(cx.system_dark());
    el().key("inspect-ring")
        .w_full()
        .h_full()
        .radius(8.0)
        .continuous_corners()
        .fill(p.accent.alpha(0.06))
        .border(1.5, p.accent.alpha(0.88))
}

pub(crate) struct InspectHudState {
    pub(crate) target: inspector::InspectTarget,
    pub(crate) prompt: TextEdit,
    pub(crate) sending: bool,
    pub(crate) last_error: Option<String>,
    pub(crate) me: AppHandle<InspectHudState>,
    pub(crate) host: AppHandle<HostState>,
    pub(crate) ring: OverlayHandle<InspectRingState>,
}

fn submit_inspect_ask(s: &mut InspectHudState, tx: &mut Tx) {
    let prompt_text = s.prompt.text.trim().to_string();
    if prompt_text.is_empty() || s.sending {
        return;
    }
    s.sending = true;
    s.last_error = None;
    let target = s.target.clone();
    let me = s.me.clone();
    let host = s.host.clone();
    let ring = s.ring.clone();
    std::thread::spawn(move || {
        let context = target.to_ask_context_json(&prompt_text);
        let delivery = post_ask_and_check_delivery("os-inspector", &prompt_text, context);
        let status_line = delivery.status_line();
        let succeeded = !matches!(delivery, AskDelivery::Failed);
        host.update(move |h, _| h.set_status_note(status_line));
        me.update(move |st, tx| {
            st.sending = false;
            if succeeded {
                st.last_error = None;
                st.prompt.clear();
                ring.hide();
                tx.close_window();
            } else {
                st.last_error = Some("World server offline".to_string());
            }
        });
    });
    let _ = tx;
}

/// Minimal Liquid Glass floating pill: just a cursor and ↑.
pub(crate) fn inspect_hud_view(s: &InspectHudState, cx: &mut Cx<InspectHudState>) -> El {
    let p = Palette::of(cx.system_dark());
    let has_text = !s.prompt.text.trim().is_empty();

    let content = row()
        .w_full()
        .h_full()
        .pl(16.0)
        .pr(7.0)
        .center_y()
        .gap(8.0)
        .child(
            text_input(&s.prompt, ty::INPUT)
                .key("inspect-prompt")
                .label("Ask")
                .single_line()
                .grow(1.0)
                .color(p.ink)
                .placeholder(
                    s.last_error.as_deref().unwrap_or("Ask anything…"),
                    if s.last_error.is_some() { p.danger } else { p.ink_tertiary },
                )
                .on_edit(|s: &mut InspectHudState| &mut s.prompt)
                .on_input_key(|s: &mut InspectHudState, ev: &KeyEvent, tx: &mut Tx| {
                    if ev.key == Key::Escape {
                        s.ring.hide();
                        tx.close_window();
                        return true;
                    }
                    false
                })
                .on_submit(|s: &mut InspectHudState, tx: &mut Tx| {
                    submit_inspect_ask(s, tx);
                }),
        )
        .child(send_orb(
            p,
            "inspect-send",
            has_text && !s.sending,
            |s: &mut InspectHudState, tx: &mut Tx| {
                submit_inspect_ask(s, tx);
            },
        ));

    floating_panel(p, "inspect-pill", rad::FRAME, content)
}

pub(crate) fn clamp_hud_rect(
    target: &inspector::InspectTarget,
    displays: &[rune::Display],
) -> (f32, f32, f32, f32) {
    let hud_w = 340.0_f32;
    let hud_h = 48.0_f32;
    let pad = 12.0_f32;

    let (el_x, el_y, el_w, el_h) = target
        .frame
        .unwrap_or((target.click_x - 20.0, target.click_y - 20.0, 40.0, 40.0));

    // Use native_bounds() (logical points on macOS) rather than physical Retina pixels!
    let (dx, dy, dw, dh) = displays
        .iter()
        .find(|d| {
            let [px, py, sw, sh] = d.native_bounds();
            let (px, py, sw, sh) = (px as f32, py as f32, sw as f32, sh as f32);
            target.click_x >= px
                && target.click_x <= px + sw
                && target.click_y >= py
                && target.click_y <= py + sh
        })
        .or_else(|| displays.first())
        .map(|d| {
            let [px, py, sw, sh] = d.native_bounds();
            (px as f32, py as f32, sw as f32, sh as f32)
        })
        .unwrap_or((0.0, 0.0, 1440.0, 900.0));

    let min_x = dx + pad;
    let max_x = (dx + dw - hud_w - pad).max(min_x);
    let min_y = dy + pad + 28.0;
    let max_y = (dy + dh - hud_h - pad).max(min_y);

    // If inspecting a large container (e.g. AXScrollArea / window), anchor right beside the click point.
    let (raw_x, raw_y) = if el_w > 480.0 || el_h > 240.0 {
        let prefer_x = if target.click_x + 16.0 + hud_w <= dx + dw - pad {
            target.click_x + 16.0
        } else {
            target.click_x - hud_w - 16.0
        };
        (prefer_x, target.click_y - hud_h * 0.5)
    } else if el_x + el_w + pad + hud_w <= dx + dw - pad {
        (el_x + el_w + pad, el_y + (el_h - hud_h) * 0.5)
    } else if el_x - pad - hud_w >= dx + pad {
        (el_x - pad - hud_w, el_y + (el_h - hud_h) * 0.5)
    } else if el_y + el_h + pad + hud_h <= dy + dh - pad {
        (el_x + (el_w - hud_w) * 0.5, el_y + el_h + pad)
    } else {
        (el_x + (el_w - hud_w) * 0.5, el_y - pad - hud_h)
    };

    let x = raw_x.clamp(min_x, max_x);
    let y = raw_y.clamp(min_y, max_y);

    (x, y, hud_w, hud_h)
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

