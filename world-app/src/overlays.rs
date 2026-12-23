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

pub(crate) fn dispatch_palette_ask(prompt: String) {
    if prompt.trim().is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let body = serde_json::json!({
            "app": "command-palette",
            "prompt": prompt,
            "context": { "kind": "command_palette_ask" },
        })
        .to_string();
        let _ = daemon::http_post_json("/ask", &body);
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
                        dispatch_palette_ask(trimmed);
                        s.query.clear();
                        tx.close_window();
                    }
                }),
        )
        .child(send_orb(p, "palette-send", has_text, |s: &mut PaletteState, tx: &mut Tx| {
            let prompt = s.query.text.trim().to_string();
            if !prompt.is_empty() {
                dispatch_palette_ask(prompt);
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
                            dispatch_palette_ask(prompt.to_string());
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
    pub(crate) me: AppHandle<InspectHudState>,
    pub(crate) ring: OverlayHandle<InspectRingState>,
}

fn submit_inspect_ask(s: &mut InspectHudState, tx: &mut Tx) {
    let prompt_text = s.prompt.text.trim().to_string();
    if prompt_text.is_empty() || s.sending {
        return;
    }
    s.sending = true;
    let target = s.target.clone();
    let me = s.me.clone();
    let ring = s.ring.clone();
    std::thread::spawn(move || {
        let body = serde_json::json!({
            "app": "os-inspector",
            "prompt": prompt_text,
            "context": target.to_context_json(),
        })
        .to_string();
        let ok = daemon::http_post_json("/ask", &body).is_some();
        me.update(move |st, tx| {
            st.sending = false;
            if ok {
                st.prompt.clear();
                ring.hide();
                tx.close_window();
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
                .placeholder("Ask anything…", p.ink_tertiary)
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

