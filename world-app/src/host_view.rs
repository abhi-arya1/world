use rune::{Color, Cx, El, Tx, col, el, row, text, text_input};

use crate::design::{
    Palette, centered_stage, orbital_mark, primary_button, rad, raised_panel, send_orb,
    shortcut_badge, ty, ui_icon,
};
use crate::bridge::open_url_detached;
use crate::overlays::place_palette_centered;
use crate::settings_view::settings_view;
use crate::{
    HostState, SIDEBAR_W, TITLEBAR_H, daemon, displays_ui, icons, inspector, updater,
};

fn permission_checklist_row(
    p: Palette,
    key: &str,
    glyph: &'static rune::Icon,
    title: &str,
    desc: &str,
    granted: bool,
    primary: bool,
    on_allow: impl Fn(&mut HostState, &mut Tx) + 'static,
) -> El {
    let control = if granted {
        row()
            .key(format!("{key}-allowed"))
            .h(28.0)
            .px(6.0)
            .gap(5.0)
            .center_y()
            .child(ui_icon(&icons::CHECK, p.live))
            .child(
                text("Allowed")
                    .font(ty::CONTROL)
                    .color(p.ink_secondary),
            )
    } else if primary {
        row()
            .key(format!("{key}-allow"))
            .role("button")
            .label(format!("Allow {title}"))
            .h(28.0)
            .px(12.0)
            .center()
            .radius(rad::CONTROL)
            .continuous_corners()
            .fill(p.primary_bg)
            .hover(p.primary_hover)
            .press(p.primary_hover)
            .on_press(on_allow)
            .child(text("Allow").font(ty::CONTROL).color(p.primary_ink))
    } else {
        row()
            .key(format!("{key}-allow"))
            .role("button")
            .label(format!("Allow {title}"))
            .h(28.0)
            .px(12.0)
            .center()
            .radius(rad::CONTROL)
            .continuous_corners()
            .fill(p.hover)
            .border_gradient(0.5, p.rim_top, p.rim_bottom)
            .hover(p.press)
            .press(p.press)
            .on_press(on_allow)
            .child(text("Allow").font(ty::CONTROL).color(p.ink))
    };

    row()
        .key(key)
        .w_full()
        .min_h(60.0)
        .px(16.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .child(ui_icon(glyph, p.ink_secondary))
        .child(
            col()
                .key("copy")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(ty::CONTROL).color(p.ink))
                .child(text(desc).font(ty::LABEL).color(p.ink_secondary).wrap()),
        )
        .child(control)
}

/// Hex-inspired permissions onboarding:
/// Heading sits outside the card; one clean 440pt raised checklist card with
/// Accessibility + Screen Recording rows separated by a hairline.
fn setup_view(s: &HostState, p: Palette) -> El {
    let ax_ok = s.perms.accessibility;
    let sr_ok = s.perms.screen_recording;

    let card = col()
        .key("setup-card")
        .w(440.0)
        .radius(rad::FRAME)
        .continuous_corners()
        .fill(p.surface)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(permission_checklist_row(
            p,
            "perm-ax",
            &icons::POINTER,
            "Accessibility",
            "Inspect any element and act across your Mac",
            ax_ok,
            !ax_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::open_accessibility_settings();
                s.perms = inspector::check_permissions();
            },
        ))
        .child(
            el().key("perm-sep")
                .h(0.5)
                .mx(16.0)
                .fill(p.hairline),
        )
        .child(permission_checklist_row(
            p,
            "perm-sr",
            &icons::SCREEN,
            "Screen Recording",
            "See the active window when you ask for help",
            sr_ok,
            ax_ok && !sr_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::request_screen_recording_prompt();
                inspector::open_screen_recording_settings();
                s.perms = inspector::check_permissions();
            },
        ));

    col()
        .key("setup-stage")
        .w_full()
        .h_full()
        .center()
        .pb(36.0)
        .gap(22.0)
        .child(
            col()
                .key("setup-head")
                .w(440.0)
                .center()
                .gap(6.0)
                .child(
                    text("Make World work everywhere")
                        .font(ty::DISPLAY)
                        .color(p.ink),
                )
                .child(
                    text("Grant macOS permissions so World can see and act across your apps.")
                        .font(ty::BODY)
                        .color(p.ink_secondary),
                ),
        )
        .child(card)
        .child(
            row()
                .key("setup-footer")
                .w(440.0)
                .px(4.0)
                .center_y()
                .justify_between()
                .child(
                    text("Updates automatically once enabled in System Settings")
                        .font(ty::LABEL)
                        .color(p.ink_tertiary),
                )
                .child(
                    row()
                        .key("setup-skip")
                        .role("button")
                        .label("Skip for now")
                        .px(10.0)
                        .py(5.0)
                        .radius(rad::CONTROL)
                        .continuous_corners()
                        .hover(p.hover)
                        .press(p.press)
                        .on_press(|s: &mut HostState, _tx: &mut Tx| {
                            s.perms_dismissed = true;
                        })
                        .child(
                            text("Not now")
                                .font(ty::CONTROL)
                                .color(p.ink_secondary),
                        ),
                ),
        )
}

/// Deadbolt / Darkline window geometry:
/// 48pt top band with macOS traffic lights centered at (16, 17).

fn sidebar_rail(s: &HostState, p: Palette) -> El {
    let mut rail = col()
        .key("sidebar-rail")
        .w(SIDEBAR_W)
        .h_full()
        .px(10.0)
        .pb(10.0);

    // Top 48pt drag band — macOS traffic lights sit at (16, 17), dead center vertically
    rail = rail.child(el().key("sidebar-drag").w_full().h(TITLEBAR_H).window_drag());

    // Compact multi-host switcher pill (Local + Tailscale / Saved remote hosts)
    rail = rail.child(crate::hosts_view::sidebar_host_switcher(s, p));

    // Quick Jump / Ask trigger (Deadbolt / Anomaly Studio sidebar pill)
    rail = rail.child(
        row()
            .key("sidebar-cmdk")
            .role("button")
            .label("Command Palette")
            .w_full()
            .h(32.0)
            .px(10.0)
            .mb(14.0)
            .center_y()
            .radius(rad::ROW)
            .continuous_corners()
            .fill(p.surface)
            .hover(p.hover)
            .press(p.press)
            .border_gradient(0.5, p.rim_top, p.rim_bottom)
            .on_press(|s: &mut HostState, _tx: &mut Tx| {
                if let Some(l) = &s.launcher {
                    let apps = s.snap.apps.clone();
                    let settings = s.settings.clone();
                    l.update(move |p, _| {
                        p.apps = apps;
                        p.settings = settings;
                        p.query.clear();
                        p.picked = 0;
                    });
                    place_palette_centered(l, s.self_handle.as_ref(), &s.window_rect);
                    l.open();
                }
            })
            .gap(7.0)
            .child(ui_icon(&icons::SEARCH, p.ink_tertiary))
            .child(text("Ask or jump…").font(ty::LABEL).color(p.ink_tertiary))
            .child(el().grow(1.0))
            .child(shortcut_badge(p, &[&icons::COMMAND], Some("K"))),
    );

    // Home nav row
    let on_home = s.active_app.is_none() && !s.show_settings && !s.show_displays;
    rail = rail.child(
        row()
            .key("nav-home")
            .role("button")
            .label("Home")
            .w_full()
            .h(32.0)
            .px(10.0)
            .mb(2.0)
            .gap(9.0)
            .center_y()
            .radius(rad::ROW)
            .continuous_corners()
            .fill(if on_home { p.press } else { Color::TRANSPARENT })
            .hover(if on_home { p.press } else { p.hover })
            .on_press(|s: &mut HostState, _tx: &mut Tx| {
                s.active_app = None;
                s.show_settings = false;
                s.show_displays = false;
                s.script = None;
                s.script_dir = None;
                s.status_note = None;
                s.home_prompt.focused = true;
                s.sync_stream_target();
            })
            .child(ui_icon(&icons::HOME, if on_home { p.ink } else { p.ink_secondary }))
            .child(
                text("Home")
                    .font(ty::CONTROL)
                    .color(if on_home { p.ink } else { p.ink_secondary }),
            ),
    );

    // Displays nav row
    let on_displays = s.show_displays && !s.show_settings;
    let disp_count = s.snap.displays.len();
    let mut disp_nav = row()
        .key("nav-displays")
        .role("button")
        .label("Displays")
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(9.0)
        .center_y()
        .radius(rad::ROW)
        .continuous_corners()
        .fill(if on_displays { p.press } else { Color::TRANSPARENT })
        .hover(if on_displays { p.press } else { p.hover })
        .on_press(|s: &mut HostState, _tx: &mut Tx| {
            s.active_app = None;
            s.show_settings = false;
            s.show_displays = true;
            s.script = None;
            s.script_dir = None;
            if s.selected_display.is_none() {
                s.selected_display = s.snap.displays.first().map(|d| d.id.clone());
            }
            s.sync_stream_target();
            s.wake_poller();
        })
        .child(ui_icon(&icons::SCREEN, if on_displays { p.ink } else { p.ink_secondary }))
        .child(
            text("Displays")
                .font(ty::CONTROL)
                .color(if on_displays { p.ink } else { p.ink_secondary }),
        )
        .child(el().grow(1.0));
    if disp_count > 0 {
        let any_human = s.snap.displays.iter().any(|d| d.control == "human");
        disp_nav = disp_nav.child(
            row()
                .center_y()
                .gap(5.0)
                .child(
                    el().size(5.0, 5.0)
                        .radius(3.0)
                        .fill(if any_human { p.pending } else { p.live }),
                )
                .child(text(disp_count.to_string()).font(ty::MONO).color(p.ink_tertiary)),
        );
    }
    rail = rail.child(disp_nav);

    // Spaces section
    if !s.snap.apps.is_empty() {
        rail = rail.child(
            row()
                .w_full()
                .px(10.0)
                .pt(16.0)
                .pb(6.0)
                .child(text("SPACES").font(ty::SECTION).color(p.ink_tertiary)),
        );

        let mut list = col().key("sidebar-spaces").w_full().gap(2.0);
        for app in s.snap.apps.iter().take(12) {
            let active = !s.show_settings && !s.show_displays && s.active_app.as_deref() == Some(app.id.as_str());
            let id = app.id.clone();
            let title = app.title.clone();
            list = list.child(
                row()
                    .key(format!("nav-space-{}", app.id))
                    .role("button")
                    .label(&title)
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .radius(rad::ROW)
                    .continuous_corners()
                    .fill(if active { p.press } else { Color::TRANSPARENT })
                    .hover(if active { p.press } else { p.hover })
                    .on_press(move |s: &mut HostState, _tx: &mut Tx| {
                        s.show_displays = false;
                        s.open_app(&id);
                    })
                    .child(ui_icon(
                        icons::space_icon(&app.id),
                        if active { p.ink } else { p.ink_secondary },
                    ))
                    .child(
                        text(title)
                            .font(ty::CONTROL)
                            .color(if active { p.ink } else { p.ink_secondary }),
                    ),
            );
        }
        rail = rail.child(list);
    }

    rail = rail.child(el().grow(1.0));

    // "What's new" — only shown on first open after an update
    if s.show_whats_new {
        rail = rail.child(
            row()
                .key("nav-whats-new")
                .role("button")
                .label("What's new")
                .w_full()
                .h(32.0)
                .px(10.0)
                .mb(2.0)
                .gap(9.0)
                .center_y()
                .radius(rad::ROW)
                .continuous_corners()
                .fill(Color::TRANSPARENT)
                .hover(p.hover)
                .on_press(|s: &mut HostState, _tx: &mut Tx| {
                    s.show_whats_new = false;
                    open_url_detached(updater::CHANGELOG_URL);
                })
                .child(ui_icon(&icons::SPARKLES, p.accent))
                .child(text("What's new").font(ty::CONTROL).color(p.ink)),
        );
    }

    // "Restart to update" — only shown when a newer release is available or installing
    match &s.update_phase {
        updater::UpdatePhase::Available(ver) => {
            let target = ver.clone();
            rail = rail.child(
                row()
                    .key("nav-restart-update")
                    .role("button")
                    .label("Restart to update")
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .mb(4.0)
                    .gap(9.0)
                    .center_y()
                    .radius(rad::ROW)
                    .continuous_corners()
                    .fill(p.press)
                    .hover(p.hover)
                    .on_press(move |s: &mut HostState, _tx: &mut Tx| {
                        let v = target.clone();
                        s.update_phase = updater::UpdatePhase::Installing(v.clone());
                        if let Some(handle) = s.self_handle.clone() {
                            std::thread::spawn(move || {
                                if let Err(err) = updater::install_update_and_restart(&v) {
                                    handle.update(move |h, _| {
                                        h.update_phase = updater::UpdatePhase::Failed(err);
                                    });
                                }
                            });
                        }
                    })
                    .child(ui_icon(&icons::DOWNLOAD, p.accent))
                    .child(text("Restart to update").font(ty::CONTROL).color(p.accent)),
            );
        }
        updater::UpdatePhase::Installing(_) => {
            rail = rail.child(
                row().key("nav-updating").w_full().h(32.0).px(10.0).mb(4.0).gap(9.0).center_y()
                    .radius(rad::ROW).continuous_corners().fill(p.press)
                    .child(ui_icon(&icons::DOWNLOAD, p.accent))
                    .child(text("Updating…").font(ty::CONTROL).color(p.accent)),
            );
        }
        _ => {}
    }

    if s.snap.online && s.server_restart_target.is_some() {
        rail = rail.child(
            row().key("nav-restart-server").role("button").label("Restart server")
                .w_full().h(32.0).px(10.0).mb(4.0).gap(9.0).center_y()
                .radius(rad::ROW).continuous_corners().fill(p.press).hover(p.hover)
                .on_press(|s: &mut HostState, _tx: &mut Tx| {
                    if s.daemon_transition.is_some() { return; }
                    let (ts, old_pid) = (s.settings.tailscale_enabled, s.snap.pid);
                    if let Some(sup) = s.supervisor.clone() {
                        s.daemon_transition = Some((crate::DaemonTransition::Restarting { old_pid }, std::time::Instant::now()));
                        crate::wake_poll(&s.poll_waker);
                        std::thread::spawn(move || sup.restart(ts));
                    }
                })
                .child(ui_icon(&icons::DOWNLOAD, p.pending))
                .child(text("Restart server").font(ty::CONTROL).color(p.pending)),
        );
    }

    // Settings nav row
    let on_settings = s.show_settings;
    rail = rail.child(
        row()
            .key("nav-settings")
            .role("button")
            .label("Settings")
            .w_full()
            .h(32.0)
            .px(10.0)
            .mb(4.0)
            .gap(9.0)
            .center_y()
            .radius(rad::ROW)
            .continuous_corners()
            .fill(if on_settings { p.press } else { Color::TRANSPARENT })
            .hover(if on_settings { p.press } else { p.hover })
            .on_press(|s: &mut HostState, _tx: &mut Tx| {
                s.show_settings = true;
                s.sync_stream_target();
            })
            .child(ui_icon(
                &icons::SETTINGS,
                if on_settings { p.ink } else { p.ink_secondary },
            ))
            .child(
                text("Settings")
                    .font(ty::CONTROL)
                    .color(if on_settings { p.ink } else { p.ink_secondary }),
            )
            .child(el().grow(1.0))
            .child(shortcut_badge(p, &[&icons::COMMAND], Some(","))),
    );

    // Quiet footer: OS-wide inspector hint aligned with the nav rows above
    rail = rail.child(
        row()
            .w_full()
            .h(32.0)
            .px(10.0)
            .center_y()
            .gap(9.0)
            .child(ui_icon(&icons::INSPECT, p.ink_tertiary))
            .child(text("Inspect").font(ty::CONTROL).color(p.ink_tertiary))
            .child(el().grow(1.0))
            .child(shortcut_badge(
                p,
                &[&icons::OPTION, &icons::SHIFT],
                Some("Click"),
            )),
    );

    rail
}

/// Deadbolt / Darkline SplitView shell: deep left rail (208pt) with traffic lights
/// centered in the 48pt band, beside a raised rounded content panel with top-lit 0.5pt rim.
fn header_icon_btn(
    p: Palette,
    key: &str,
    label: &str,
    ic: &'static rune::Icon,
    on_press: impl Fn(&mut HostState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .w(28.0)
        .h(28.0)
        .center()
        .radius(rad::ROW)
        .continuous_corners()
        .fill(Color::TRANSPARENT)
        .hover(p.hover)
        .press(p.press)
        .on_press(on_press)
        .child(ui_icon(ic, p.ink_secondary))
}

pub(crate) fn host_view(s: &HostState, cx: &mut Cx<HostState>) -> El {
    cx.focus_ring(0.0, 0.0, Color::TRANSPARENT);
    let p = Palette::for_settings(&s.settings, cx.system_dark());
    let collapsed = s.settings.sidebar_collapsed;

    if !s.perms.all_granted() && !s.perms_dismissed {
        return col()
            .key("setup-shell")
            .w_full()
            .h_full()
            .fill(p.canvas)
            .child(el().w_full().h(TITLEBAR_H).window_drag())
            .child(el().w_full().grow(1.0).child(setup_view(s, p)));
    }

    let header_left_pad = if collapsed { 82.0 } else { 12.0 };
    let sidebar_btn = header_icon_btn(
        p,
        "toggle-sidebar-btn",
        if collapsed { "Show Sidebar" } else { "Hide Sidebar" },
        &icons::SIDEBAR,
        |s: &mut HostState, _| {
            s.settings.sidebar_collapsed = !s.settings.sidebar_collapsed;
            s.settings.save();
        },
    );

    let content_body = if s.show_settings {
        col()
            .key("settings-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .key("settings-panel-header")
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(14.0)
                    .gap(8.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(text("Settings").font(ty::CONTROL).color(p.ink))
                    .child(el().grow(1.0)),
            )
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(el().w_full().grow(1.0).child(settings_view(s, p)))
    } else if s.show_displays {
        col()
            .key("displays-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .key("displays-panel-header")
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(14.0)
                    .gap(8.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(text("Displays").font(ty::CONTROL).color(p.ink))
                    .child(el().grow(1.0)),
            )
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(el().w_full().grow(1.0).child(displays_ui::displays_panel_view(s, p)))
    } else if let Some(script) = &s.script {
        let active_id = s.active_app.clone().unwrap_or_default();
        let active_title = s
            .active_app
            .as_ref()
            .and_then(|id| s.snap.apps.iter().find(|a| &a.id == id))
            .map(|a| a.title.clone())
            .unwrap_or_else(|| "Space".to_string());

        col()
            .key("app-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .key("app-panel-header")
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(12.0)
                    .gap(8.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(text(active_title).font(ty::CONTROL).color(p.ink))
                    .child(el().grow(1.0))
                    .child(header_icon_btn(
                        p,
                        "popout-space-btn",
                        "Open in New Window",
                        &icons::EXTERNAL_WINDOW,
                        move |s: &mut HostState, tx: &mut Tx| {
                            s.open_app_window(&active_id, tx);
                        },
                    )),
            )
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(el().w_full().grow(1.0).child(script.view(cx)))
    } else if let Some(app_id) = &s.active_app {
        let url = daemon::app_web_url(app_id);
        let title = s
            .snap
            .apps
            .iter()
            .find(|a| &a.id == app_id)
            .map(|a| a.title.clone())
            .unwrap_or_else(|| app_id.clone());
        centered_stage(p, "html-app-stage")
            .child(
                col()
                    .center()
                    .gap(14.0)
                    .child(text(title).font(ty::DISPLAY).color(p.ink))
                    .child(primary_button(
                        p,
                        "open-browser-btn",
                        "Open in Browser",
                        move |_: &mut HostState, _| open_url_detached(&url),
                    )),
            )
    } else {
        // Quiet, intentional Home inside the raised panel
        let has_prompt = !s.home_prompt.text.trim().is_empty();
        let capsule = row()
            .key("home-capsule")
            .w(480.0)
            .h(46.0)
            .pl(16.0)
            .pr(7.0)
            .center_y()
            .gap(8.0)
            .radius(rad::FRAME)
            .continuous_corners()
            .fill(p.surface)
            .border_gradient(0.5, p.rim_top, p.rim_bottom)
            .child(
                text_input(&s.home_prompt, ty::INPUT)
                    .key("home-prompt-input")
                    .label("Ask anything")
                    .single_line()
                    .grow(1.0)
                    .color(p.ink)
                    .placeholder("Ask anything…", p.ink_tertiary)
                    .on_edit(|s: &mut HostState| &mut s.home_prompt)
                    .on_submit(|s: &mut HostState, _| {
                        s.submit_home_ask();
                    }),
            )
            .child(send_orb(p, "home-send", has_prompt, |s: &mut HostState, _| {
                s.submit_home_ask();
            }));

        let mut home = col()
            .key("home-column")
            .center()
            .gap(18.0)
            .child(orbital_mark(34.0, p.dark))
            .child(capsule);

        if let Some(note) = &s.status_note {
            home = home.child(text(note.clone()).font(ty::LABEL).color(p.ink_tertiary));
        }

        col()
            .key("home-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(12.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(el().grow(1.0)),
            )
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .pb(36.0)
                    .center()
                    .child(home),
            )
    };

    if collapsed {
        return el()
            .key("world-full-shell")
            .w_full()
            .h_full()
            .fill(p.canvas)
            .on_screen_layout(|s: &mut HostState, rect| {
                if let Ok(mut g) = s.window_rect.lock() {
                    *g = Some(rect);
                }
            })
            .child(content_body);
    }

    row()
        .key("world-split-shell")
        .w_full()
        .h_full()
        .fill(p.bg_deep)
        .on_screen_layout(|s: &mut HostState, rect| {
            if let Ok(mut g) = s.window_rect.lock() {
                *g = Some(rect);
            }
        })
        .child(sidebar_rail(s, p))
        .child(
            el().key("panel-well")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pt(8.0)
                .pr(8.0)
                .pb(8.0)
                .child(raised_panel(p, "content-panel", content_body)),
        )
}

