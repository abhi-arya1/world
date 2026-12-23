//! Live Displays panel + Floating PiP Takeover Tile for World.app (Rune GPU).
//!
//! - Renders a live-streaming frame from `/displays/:id/frame.rgba` via `Pixels::from_rgba`.
//! - 1-click **Take Over** / **Hand Back** button toggles human lock (`/displays/:id/takeover|handback`).
//! - While in Human Takeover mode, clicking on the live surface maps element-local coordinates
//!   proportionally to display coordinates and forwards `click` / `right_click` + keyboard input
//!   directly to `/displays/:id/input` with `human: true`.

use rune::{
    Color, Cx, El, Key, KeyEvent, Phase, Pixels, SurfaceFit, Tx, col, el, row, text,
};

use crate::daemon::{self, DisplayEntry};
use crate::design::{Palette, floating_panel, primary_button, quiet_button, rad, ty, ui_icon};
use crate::icons;
use crate::settings::AppSettings;

#[derive(Clone)]
pub(crate) struct DisplayPipState {
    pub display: Option<DisplayEntry>,
    pub frame: Option<Pixels>,
    pub settings: AppSettings,
    pub status_line: Option<String>,
}

impl Default for DisplayPipState {
    fn default() -> Self {
        Self {
            display: None,
            frame: None,
            settings: AppSettings::default(),
            status_line: None,
        }
    }
}

fn key_event_to_display_input(ev: &KeyEvent) -> Option<serde_json::Value> {
    match &ev.key {
        Key::Enter => Some(serde_json::json!({ "op": "key", "key": "Return", "human": true })),
        Key::Backspace => Some(serde_json::json!({ "op": "key", "key": "BackSpace", "human": true })),
        Key::Tab => Some(serde_json::json!({ "op": "key", "key": "Tab", "human": true })),
        Key::Escape => Some(serde_json::json!({ "op": "key", "key": "Escape", "human": true })),
        Key::Up => Some(serde_json::json!({ "op": "key", "key": "Up", "human": true })),
        Key::Down => Some(serde_json::json!({ "op": "key", "key": "Down", "human": true })),
        Key::Left => Some(serde_json::json!({ "op": "key", "key": "Left", "human": true })),
        Key::Right => Some(serde_json::json!({ "op": "key", "key": "Right", "human": true })),
        Key::Text(t) if !t.is_empty() && !ev.mods.cmd && !ev.mods.ctrl => {
            Some(serde_json::json!({ "op": "type", "text": t, "human": true }))
        }
        _ => None,
    }
}

/// Floating PiP tile (always-on-top overlay in bottom-right corner) with 1-click Take Over / Hand Back.
pub(crate) fn display_pip_view(s: &DisplayPipState, cx: &mut Cx<DisplayPipState>) -> El {
    let p = Palette::for_settings(&s.settings, cx.system_dark());
    let Some(disp) = &s.display else {
        return el().size(1.0, 1.0).fill(Color::TRANSPARENT);
    };

    let human = disp.control == "human";
    let disp_id = disp.id.clone();
    let disp_w = disp.width.max(1) as f32;
    let disp_h = disp.height.max(1) as f32;

    let status_dot = el()
        .size(7.0, 7.0)
        .radius(4.0)
        .fill(if human { p.pending } else { p.live });

    let mode_label = if human {
        "You have control"
    } else {
        "Agent active"
    };

    let toggle_id = disp_id.clone();
    let toggle_btn = if human {
        primary_button(p, "pip-handback", "Hand Back", move |st: &mut DisplayPipState, _| {
            let id = toggle_id.clone();
            if let Some(d) = &mut st.display {
                d.control = "agent".to_string();
            }
            st.status_line = Some("Handed back to agent".to_string());
            std::thread::spawn(move || {
                daemon::set_display_control(&id, false);
            });
        })
    } else {
        quiet_button(p, "pip-takeover", "Take Over", move |st: &mut DisplayPipState, _| {
            let id = toggle_id.clone();
            if let Some(d) = &mut st.display {
                d.control = "human".to_string();
            }
            st.status_line = Some("Human takeover active — click or type".to_string());
            std::thread::spawn(move || {
                daemon::set_display_control(&id, true);
            });
        })
    };

    let header = row()
        .w_full()
        .h(38.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .child(status_dot)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(text(disp.name.clone()).font(ty::CONTROL).color(p.ink))
                .child(
                    text(format!("{} · {}×{}", mode_label, disp.width, disp.height))
                        .font(ty::LABEL)
                        .color(if human { p.pending } else { p.ink_tertiary }),
                ),
        )
        .child(toggle_btn);

    let click_id = disp_id.clone();
    let rclick_id = disp_id.clone();
    let key_id = disp_id.clone();

    let mut viewport = el()
        .key("pip-viewport")
        .w_full()
        .h(220.0)
        .radius(rad::CARD)
        .continuous_corners()
        .fill(p.bg_deep)
        .border(
            if human { 1.5 } else { 0.5 },
            if human { p.pending } else { p.hairline },
        )
        .on_drag(move |st: &mut DisplayPipState, drag, _tx| {
            if drag.phase != Phase::Up || drag.cancelled {
                return;
            }
            if drag.w <= 1.0 || drag.h <= 1.0 {
                return;
            }
            let is_human = st.display.as_ref().is_some_and(|d| d.control == "human");
            if !is_human {
                // Clicking while agent is running automatically takes over so 1 click works!
                if let Some(d) = &mut st.display {
                    d.control = "human".to_string();
                }
                let id_take = click_id.clone();
                std::thread::spawn(move || {
                    daemon::set_display_control(&id_take, true);
                });
            }
            let tx = ((drag.x / drag.w).clamp(0.0, 1.0) * disp_w).round() as i32;
            let ty_px = ((drag.y / drag.h).clamp(0.0, 1.0) * disp_h).round() as i32;
            let op = if drag.clicks >= 2 { "double_click" } else { "click" };
            st.status_line = Some(format!("Click ({tx}, {ty_px})"));
            let id = click_id.clone();
            std::thread::spawn(move || {
                daemon::send_display_input(
                    &id,
                    serde_json::json!({ "op": op, "x": tx, "y": ty_px, "human": true }),
                );
            });
        })
        .on_secondary_press_local(move |st: &mut DisplayPipState, ev, _tx| {
            let is_human = st.display.as_ref().is_some_and(|d| d.control == "human");
            if !is_human {
                return;
            }
            let tx = ((ev.x / 376.0).clamp(0.0, 1.0) * disp_w).round() as i32;
            let ty_px = ((ev.y / 220.0).clamp(0.0, 1.0) * disp_h).round() as i32;
            let id = rclick_id.clone();
            std::thread::spawn(move || {
                daemon::send_display_input(
                    &id,
                    serde_json::json!({ "op": "right_click", "x": tx, "y": ty_px, "human": true }),
                );
            });
        })
        .on_key(move |st: &mut DisplayPipState, ev: &KeyEvent, _tx: &mut Tx| {
            let is_human = st.display.as_ref().is_some_and(|d| d.control == "human");
            if !is_human {
                return false;
            }
            if let Some(payload) = key_event_to_display_input(ev) {
                let id = key_id.clone();
                std::thread::spawn(move || {
                    daemon::send_display_input(&id, payload);
                });
                return true;
            }
            false
        });

    if let Some(px) = &s.frame {
        viewport = viewport.pixels_fit(px, SurfaceFit::Fit);
    } else {
        viewport = viewport.child(
            col()
                .w_full()
                .h_full()
                .center()
                .gap(6.0)
                .child(ui_icon(&icons::SCREEN, p.ink_tertiary))
                .child(text("Streaming display…").font(ty::LABEL).color(p.ink_tertiary)),
        );
    }

    let body = col()
        .w_full()
        .h_full()
        .child(header)
        .child(el().w_full().h(0.5).fill(p.hairline))
        .child(el().w_full().grow(1.0).px(8.0).py(8.0).child(viewport));

    floating_panel(p, "display-pip-card", rad::CARD, body)
}

/// Main window **Displays** view (sidebar tab) — manage displays, preview live stream,
/// pop out the floating PiP tile, or take over directly inline.
pub(crate) fn displays_panel_view(
    s: &crate::HostState,
    p: Palette,
) -> El {
    let displays = &s.snap.displays;

    let create_btn = primary_button(p, "new-display-btn", "New Display", |s: &mut crate::HostState, _| {
        s.status_note = Some("Creating display…".to_string());
        std::thread::spawn(move || {
            let _ = daemon::create_display("Agent Display", 1280, 800);
        });
    });

    if displays.is_empty() {
        return col()
            .key("displays-empty")
            .w_full()
            .h_full()
            .center()
            .gap(12.0)
            .px(32.0)
            .child(
                el().size(44.0, 44.0)
                    .radius(12.0)
                    .continuous_corners()
                    .fill(p.surface)
                    .border(0.5, p.hairline)
                    .center()
                    .child(ui_icon(&icons::SCREEN, p.ink_secondary)),
            )
            .child(text("No isolated displays running").font(ty::TITLE).color(p.ink))
            .child(
                text("Give an agent its own off-screen display so it never touches your real monitor or cursor. Pop out a PiP tile anytime to watch or take over in one click.")
                    .font(ty::BODY)
                    .color(p.ink_secondary)
                    .wrap()
                    .max_w(420.0),
            )
            .child(el().h(4.0))
            .child(create_btn);
    }

    let selected = s
        .selected_display
        .as_deref()
        .and_then(|id| displays.iter().find(|d| d.id == id))
        .or_else(|| displays.first())
        .cloned();

    let mut list_row = row().w_full().gap(8.0).px(20.0).pt(14.0).pb(10.0).center_y();
    for d in displays.iter().take(6) {
        let active = selected.as_ref().is_some_and(|sel| sel.id == d.id);
        let human = d.control == "human";
        let id = d.id.clone();
        list_row = list_row.child(
            row()
                .key(format!("disp-chip-{}", d.id))
                .role("button")
                .h(30.0)
                .px(10.0)
                .gap(7.0)
                .center_y()
                .radius(rad::CONTROL)
                .continuous_corners()
                .fill(if active { p.press } else { p.surface })
                .hover(p.hover)
                .border(0.5, if active { p.hairline_strong } else { p.hairline })
                .on_press(move |s: &mut crate::HostState, _tx: &mut Tx| {
                    s.selected_display = Some(id.clone());
                })
                .child(
                    el().size(6.0, 6.0)
                        .radius(3.0)
                        .fill(if human { p.pending } else { p.live }),
                )
                .child(text(d.name.clone()).font(ty::CONTROL).color(p.ink))
                .child(
                    text(d.display_ref.clone())
                        .font(ty::LABEL)
                        .color(p.ink_tertiary),
                ),
        );
    }
    list_row = list_row.child(el().grow(1.0)).child(create_btn);

    let Some(disp) = selected else {
        return col().w_full().h_full().child(list_row);
    };

    let human = disp.control == "human";
    let disp_id = disp.id.clone();
    let disp_w = disp.width.max(1) as f32;
    let disp_h = disp.height.max(1) as f32;

    let toggle_id = disp_id.clone();
    let takeover_btn = if human {
        primary_button(p, "disp-handback", "Hand Back", move |s: &mut crate::HostState, _| {
            let id = toggle_id.clone();
            if let Some(d) = s.snap.displays.iter_mut().find(|d| d.id == id) {
                d.control = "agent".to_string();
            }
            std::thread::spawn(move || {
                daemon::set_display_control(&id, false);
            });
        })
    } else {
        quiet_button(p, "disp-takeover", "Take Over", move |s: &mut crate::HostState, _| {
            let id = toggle_id.clone();
            if let Some(d) = s.snap.displays.iter_mut().find(|d| d.id == id) {
                d.control = "human".to_string();
            }
            std::thread::spawn(move || {
                daemon::set_display_control(&id, true);
            });
        })
    };

    let pip_btn = quiet_button(
        p,
        "disp-pip-toggle",
        if s.pip_visible { "Hide PiP" } else { "Float PiP" },
        |s: &mut crate::HostState, _| {
            s.pip_visible = !s.pip_visible;
            if let Some(ov) = &s.pip_overlay {
                if s.pip_visible {
                    ov.show();
                } else {
                    ov.hide();
                }
            }
        },
    );

    let destroy_id = disp_id.clone();
    let destroy_btn = quiet_button(p, "disp-destroy", "Close", move |s: &mut crate::HostState, _| {
        let id = destroy_id.clone();
        s.snap.displays.retain(|d| d.id != id);
        if s.selected_display.as_deref() == Some(id.as_str()) {
            s.selected_display = s.snap.displays.first().map(|d| d.id.clone());
        }
        std::thread::spawn(move || {
            daemon::destroy_display(&id);
        });
    });

    let toolbar = row()
        .w_full()
        .min_w(0.0)
        .px(20.0)
        .pb(12.0)
        .gap(8.0)
        .center_y()
        .child(
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(if human { p.pending } else { p.live }),
        )
        .child(
            el().grow(1.0)
                .min_w(0.0)
                .child(
                    text(if human {
                        "Human Takeover · agent input paused".to_string()
                    } else {
                        format!("Agent Active · {} ({}×{})", disp.backend, disp.width, disp.height)
                    })
                    .font(ty::LABEL)
                    .color(if human { p.pending } else { p.ink_secondary }),
                ),
        )
        .child(takeover_btn)
        .child(pip_btn)
        .child(destroy_btn);

    let click_id = disp_id.clone();
    let key_id = disp_id.clone();
    let mut stage = el()
        .key("display-live-stage")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .radius(rad::CARD)
        .continuous_corners()
        .fill(p.bg_deep)
        .border(
            if human { 1.5 } else { 0.5 },
            if human { p.pending } else { p.hairline },
        )
        .on_drag(move |s: &mut crate::HostState, drag, _tx| {
            if drag.phase != Phase::Up || drag.cancelled || drag.w <= 1.0 || drag.h <= 1.0 {
                return;
            }
            let is_human = s
                .snap
                .displays
                .iter()
                .find(|d| d.id == click_id)
                .is_some_and(|d| d.control == "human");
            if !is_human {
                if let Some(d) = s.snap.displays.iter_mut().find(|d| d.id == click_id) {
                    d.control = "human".to_string();
                }
                let id_take = click_id.clone();
                std::thread::spawn(move || {
                    daemon::set_display_control(&id_take, true);
                });
            }
            let tx = ((drag.x / drag.w).clamp(0.0, 1.0) * disp_w).round() as i32;
            let ty_px = ((drag.y / drag.h).clamp(0.0, 1.0) * disp_h).round() as i32;
            let op = if drag.clicks >= 2 { "double_click" } else { "click" };
            let id = click_id.clone();
            std::thread::spawn(move || {
                daemon::send_display_input(
                    &id,
                    serde_json::json!({ "op": op, "x": tx, "y": ty_px, "human": true }),
                );
            });
        })
        .on_key(move |s: &mut crate::HostState, ev: &KeyEvent, _tx: &mut Tx| {
            let is_human = s
                .snap
                .displays
                .iter()
                .find(|d| d.id == key_id)
                .is_some_and(|d| d.control == "human");
            if !is_human {
                return false;
            }
            if let Some(payload) = key_event_to_display_input(ev) {
                let id = key_id.clone();
                std::thread::spawn(move || {
                    daemon::send_display_input(&id, payload);
                });
                return true;
            }
            false
        });

    if let Some(px) = &s.display_frame {
        stage = stage.pixels_fit(px, SurfaceFit::Fit);
    } else {
        stage = stage.child(
            col()
                .w_full()
                .h_full()
                .center()
                .gap(8.0)
                .child(ui_icon(&icons::SCREEN, p.ink_tertiary))
                .child(text("Waiting for live display frame…").font(ty::LABEL).color(p.ink_tertiary)),
        );
    }

    col()
        .key("displays-panel")
        .w_full()
        .h_full()
        .min_w(0.0)
        .child(list_row.min_w(0.0))
        .child(toolbar)
        .child(el().w_full().min_w(0.0).min_h(0.0).grow(1.0).px(20.0).pb(20.0).child(stage))
}
