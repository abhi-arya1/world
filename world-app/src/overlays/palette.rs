use std::sync::{Arc, Mutex};

use rune::{
    Align, AppHandle, Color, Cx, DisplayTarget, El, Key, KeyEvent, OverlayPlacement, ScreenEdge,
    TextEdit, Tx, col, el, row, text, text_input,
};

use super::{AskWorkspaceContext, dispatch_palette_ask};
use crate::bridge::open_url_detached;
use crate::daemon::WorldAppEntry;
use crate::design::{
    Palette, floating_panel_auto, rad, send_orb, shortcut_badge, ty, ui_icon,
};
use crate::{HostState, icons, settings::AppSettings, user_config};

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

