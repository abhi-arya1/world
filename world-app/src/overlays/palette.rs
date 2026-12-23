use std::sync::{Arc, Mutex};

use rune::{
    Align, AppHandle, Color, Cx, DisplayTarget, El, Icon, Key, KeyEvent, OverlayPlacement,
    ScreenEdge, TextEdit, Tx, col, el, row, text, text_input,
};

use crate::bridge::open_url_detached;
use crate::daemon::WorldAppEntry;
use crate::design::{Palette, floating_panel_auto, rad, shortcut_badge, ty, ui_icon};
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

#[derive(Clone, Debug, PartialEq, Eq)]
enum PaletteAction {
    OpenApp(String),
    GoHome,
    OpenDisplays,
    OpenSettings,
    CustomCommand(String),
}

#[derive(Clone)]
struct PaletteItem {
    title: String,
    subtitle: String,
    icon: &'static Icon,
    accent_icon: bool,
    action: PaletteAction,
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
            // Position near upper-center of the World window (28% down from top of window)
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

fn build_palette_items(
    apps: &[WorldAppEntry],
    commands: &[user_config::CustomCommand],
    query: &str,
) -> Vec<PaletteItem> {
    let q = query.trim();
    let mut items = Vec::new();

    // Spaces first
    for app in apps
        .iter()
        .filter(|a| {
            contains_ci(&a.title, q) || contains_ci(&a.id, q) || contains_ci(&a.description, q)
        })
        .take(5)
    {
        items.push(PaletteItem {
            title: app.title.clone(),
            subtitle: "Space".to_string(),
            icon: icons::space_icon(&app.id),
            accent_icon: false,
            action: PaletteAction::OpenApp(app.id.clone()),
        });
    }

    // Built-in quick navigation actions
    let builtins: [(&str, &str, &'static Icon, PaletteAction); 3] = [
        ("Displays", "Virtual screens & live takeover", &icons::SCREEN, PaletteAction::OpenDisplays),
        ("Settings", "Server, Tailscale, themes & shortcuts", &icons::SETTINGS, PaletteAction::OpenSettings),
        ("Home", "Quickstart & environment status", &icons::HOME, PaletteAction::GoHome),
    ];
    for (title, sub, ic, action) in builtins {
        if contains_ci(title, q) || contains_ci(sub, q) {
            items.push(PaletteItem {
                title: title.to_string(),
                subtitle: sub.to_string(),
                icon: ic,
                accent_icon: false,
                action,
            });
        }
    }

    // User custom commands from ~/.world/config.js (excluding freeform ask: actions)
    for cmd in commands
        .iter()
        .filter(|c| {
            !c.action.starts_with("ask:")
                && (q.is_empty() || contains_ci(&c.title, q) || contains_ci(&c.id, q))
        })
        .take(4)
    {
        items.push(PaletteItem {
            title: cmd.title.clone(),
            subtitle: cmd.subtitle.clone(),
            icon: &icons::KEYBOARD,
            accent_icon: true,
            action: PaletteAction::CustomCommand(cmd.action.clone()),
        });
    }

    items
}

fn execute_palette_action(s: &mut PaletteState, action: PaletteAction, tx: &mut Tx) {
    match action {
        PaletteAction::OpenApp(id) => {
            s.host.update(move |h, _| h.open_app(&id));
            s.host.focus();
        }
        PaletteAction::GoHome => {
            s.host.update(|h, _| {
                h.active_app = None;
                h.show_settings = false;
                h.show_displays = false;
                h.script = None;
                h.script_dir = None;
                h.status_note = None;
                h.sync_stream_target();
            });
            s.host.focus();
        }
        PaletteAction::OpenDisplays => {
            s.host.update(|h, _| {
                h.active_app = None;
                h.show_settings = false;
                h.show_displays = true;
                h.script = None;
                h.script_dir = None;
                if h.selected_display.is_none() {
                    h.selected_display = h.snap.displays.first().map(|d| d.id.clone());
                }
                h.sync_stream_target();
                h.wake_poller();
            });
            s.host.focus();
        }
        PaletteAction::OpenSettings => {
            s.host.update(|h, _| {
                h.show_settings = true;
                h.show_displays = false;
                h.sync_stream_target();
            });
            s.host.focus();
        }
        PaletteAction::CustomCommand(action) => {
            if let Some(id) = action.strip_prefix("open_app:") {
                let id = id.to_string();
                s.host.update(move |h, _| h.open_app(&id));
                s.host.focus();
            } else if let Some(url) = action.strip_prefix("open_url:") {
                open_url_detached(url);
            } else if action == "reload" {
                s.host.update(|h, _| h.reload_user_config());
            }
        }
    }
    s.query.clear();
    s.picked = 0;
    tx.close_window();
}

/// Concentric Liquid Glass ⌘K Command & Space Launcher (Deadbolt / Anomaly geometry:
/// 14pt frame, 6pt pad, 8pt rows, 0.5pt top-lit rim, zero focus rings).
pub(crate) fn palette_view(s: &PaletteState, cx: &mut Cx<PaletteState>) -> El {
    cx.focus_ring(0.0, 0.0, Color::TRANSPARENT);
    let p = Palette::for_settings(&s.settings, cx.system_dark());
    let items = build_palette_items(&s.apps, &s.commands, &s.query.text);
    let picked = if items.is_empty() {
        0
    } else {
        s.picked.min(items.len() - 1)
    };

    let input_row = row()
        .w_full()
        .h(48.0)
        .pl(16.0)
        .pr(12.0)
        .center_y()
        .gap(9.0)
        .child(ui_icon(&icons::SEARCH, p.ink_tertiary))
        .child(
            text_input(&s.query, ty::INPUT)
                .key("palette-input")
                .label("Jump to space or command")
                .single_line()
                .grow(1.0)
                .color(p.ink)
                .placeholder("Jump to a Space or command…", p.ink_tertiary)
                .on_edit(|s: &mut PaletteState| &mut s.query)
                .on_input_change(|s: &mut PaletteState, _| s.picked = 0)
                .on_input_key(|s: &mut PaletteState, ev: &KeyEvent, tx: &mut Tx| {
                    let count = build_palette_items(&s.apps, &s.commands, &s.query.text).len();
                    match ev.key {
                        Key::Down if count > 0 => s.picked = (s.picked + 1) % count,
                        Key::Up if count > 0 => s.picked = (s.picked + count - 1) % count,
                        Key::Escape => tx.close_window(),
                        _ => return false,
                    }
                    true
                })
                .on_submit(|s: &mut PaletteState, tx: &mut Tx| {
                    let items = build_palette_items(&s.apps, &s.commands, &s.query.text);
                    if !items.is_empty() {
                        let idx = s.picked.min(items.len() - 1);
                        let action = items[idx].action.clone();
                        execute_palette_action(s, action, tx);
                    }
                }),
        );

    let mut content = col().w_full().child(input_row);

    if !items.is_empty() {
        content = content.child(el().w_full().h(0.5).fill(p.hairline));
        let mut rows = col().w_full().px(6.0).py(6.0).gap(1.0);
        for (idx, item) in items.into_iter().enumerate() {
            let selected = idx == picked;
            let action = item.action.clone();
            let title = item.title.clone();
            let sub = item.subtitle.clone();
            let ic_color = if item.accent_icon {
                p.accent
            } else if selected {
                p.ink
            } else {
                p.ink_secondary
            };

            let mut item_row = row()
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
                    execute_palette_action(s, action.clone(), tx);
                })
                .gap(9.0)
                .child(ui_icon(item.icon, ic_color))
                .child(text(title).font(ty::CONTROL).color(p.ink));

            if !sub.is_empty() {
                item_row = item_row.child(text(sub).font(ty::LABEL).color(p.ink_tertiary));
            }
            item_row = item_row.child(el().grow(1.0));
            if selected {
                item_row = item_row.child(shortcut_badge(p, &[&icons::RETURN_KEY], None));
            }
            rows = rows.child(item_row);
        }
        content = content.child(rows);
    }

    floating_panel_auto(p, "palette-panel", rad::FRAME, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_includes_builtins_and_filters_by_query() {
        let apps = vec![WorldAppEntry {
            id: "triage-deck".into(),
            title: "Triage Deck".into(),
            description: "Inbox".into(),
            dir: String::new(),
        }];
        let all = build_palette_items(&apps, &[], "");
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].action, PaletteAction::OpenApp("triage-deck".into()));
        assert_eq!(all[1].action, PaletteAction::OpenDisplays);
        assert_eq!(all[2].action, PaletteAction::OpenSettings);
        assert_eq!(all[3].action, PaletteAction::GoHome);

        let disp = build_palette_items(&apps, &[], "disp");
        assert_eq!(disp.len(), 1);
        assert_eq!(disp[0].action, PaletteAction::OpenDisplays);

        let space = build_palette_items(&apps, &[], "triage");
        assert_eq!(space.len(), 1);
        assert_eq!(space[0].action, PaletteAction::OpenApp("triage-deck".into()));
    }
}
