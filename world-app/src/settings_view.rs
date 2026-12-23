//! Rex-inspired Settings view inside World.app:
//! - Server & Tailscale (live status, Start/Stop/Restart daemon, Tailscale on/off, Sign In URL)
//! - Appearance & Themes (System / Dark / Light + curated theme swatches with live preview)
//! - Shortcuts (Command Palette, Toggle Sidebar, Pop-out Window, Settings, OS Inspector, App keys)

use rune::{Color, ColorScheme, El, Icon, ScrollSpec, Tx, col, el, icon, row, text};

use crate::design::{
    Palette, primary_button, quiet_button, rad, shortcut_badge, ty, ui_icon,
};
use crate::icons;
#[cfg(target_os = "macos")]
use crate::inspector;
use crate::settings::{AppearanceMode, ThemePreset};
use crate::HostState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    Server,
    Themes,
    Shortcuts,
}

impl Default for SettingsSection {
    fn default() -> Self {
        Self::Themes
    }
}

fn nav_row(
    p: Palette,
    key: &str,
    label: &str,
    sub: Option<&str>,
    ic: &'static Icon,
    active: bool,
    section: SettingsSection,
) -> El {
    let mut inner = col().gap(1.0).child(
        text(label)
            .font(ty::CONTROL)
            .color(if active { p.ink } else { p.ink_secondary }),
    );
    if let Some(s) = sub {
        inner = inner.child(text(s).font(ty::LABEL).color(p.ink_tertiary));
    }

    row()
        .key(key)
        .role("button")
        .label(label)
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(9.0)
        .center_y()
        .radius(rad::ROW)
        .continuous_corners()
        .fill(if active { p.press } else { Color::TRANSPARENT })
        .hover(if active { p.press } else { p.hover })
        .on_press(move |s: &mut HostState, _tx: &mut Tx| {
            s.settings_section = section;
        })
        .child(ui_icon(ic, if active { p.ink } else { p.ink_secondary }))
        .child(inner)
}

fn section_card(p: Palette, key: &str, inner: El) -> El {
    el().key(key)
        .w_full()
        .radius(rad::CARD)
        .continuous_corners()
        .clip_rounded(rad::CARD)
        .fill(p.surface)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(inner)
}

fn appearance_chip(p: Palette, mode: AppearanceMode, active: bool) -> El {
    let mut chip = row()
        .key(format!("appearance-{:?}", mode))
        .role("button")
        .label(mode.label())
        .h(24.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .continuous_corners()
        .fill(if active { p.surface } else { Color::TRANSPARENT })
        .hover(if active { p.surface } else { p.hover })
        .on_press(move |s: &mut HostState, tx: &mut Tx| {
            s.settings.appearance = mode;
            s.settings.save();
            let cs = match mode {
                AppearanceMode::System => ColorScheme::System,
                AppearanceMode::Dark => ColorScheme::Dark,
                AppearanceMode::Light => ColorScheme::Light,
            };
            tx.set_color_scheme(cs);
            if let Some(h) = &s.self_handle {
                h.set_color_scheme(cs);
            }
            if let Some(pal) = &s.launcher {
                pal.set_color_scheme(cs);
            }
            s.sync_script_palettes();
        })
        .child(
            text(mode.label())
                .font(ty::LABEL)
                .color(if active { p.ink } else { p.ink_secondary }),
        );
    if active {
        chip = chip.border_gradient(0.5, p.rim_top, p.rim_bottom);
    }
    chip
}

fn theme_preview_card(p: Palette, preset: ThemePreset, active: bool) -> El {
    let preview = Palette::themed(p.dark, preset);
    let dots: [Color; 5] = [
        preview.accent,
        preview.live,
        preview.pending,
        preview.danger,
        preview.ink_secondary,
    ];
    let mut dot_row = row().gap(5.0).center_y();
    for c in dots {
        dot_row = dot_row.child(el().w(7.0).h(7.0).radius(rad::PILL).fill(c));
    }

    let _ = active;

    col()
        .key(format!("theme-card-{:?}", preset))
        .role("button")
        .label(preset.name())
        .grow(1.0)
        .px(12.0)
        .py(11.0)
        .gap(9.0)
        .radius(rad::CARD)
        .continuous_corners()
        .fill(p.surface)
        .hover(p.hover)
        .border(
            if active { 1.5 } else { 0.5 },
            if active { p.accent } else { p.hairline_strong },
        )
        .on_press(move |s: &mut HostState, _tx: &mut Tx| {
            s.settings.theme = preset;
            s.settings.save();
            s.sync_script_palettes();
        })
        // Rex-style mini live preview window inside the card
        .child(
            col()
                .w_full()
                .h(58.0)
                .px(10.0)
                .py(8.0)
                .gap(6.0)
                .radius(rad::CONTROL)
                .continuous_corners()
                .fill(preview.bg_deep)
                .border(0.5, preview.hairline_strong)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(text("Aa").font(ty::TITLE).color(preview.ink))
                        .child(text("~/world").font(ty::MONO).color(preview.accent))
                        .child(el().grow(1.0))
                        .child(
                            el().w(14.0)
                                .h(14.0)
                                .radius(4.0)
                                .fill(preview.surface)
                                .border(0.5, preview.hairline_strong),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            el().w(44.0)
                                .h(6.0)
                                .radius(3.0)
                                .fill(preview.surface),
                        )
                        .child(
                            el().w(26.0)
                                .h(6.0)
                                .radius(3.0)
                                .fill(preview.accent.alpha(0.45)),
                        )
                        .child(el().grow(1.0))
                        .child(dot_row),
                ),
        )
        // Footer: theme name + subtitle (selected state shown by card border)
        .child(
            col()
                .w_full()
                .gap(1.0)
                .child(text(preset.name()).font(ty::CONTROL).color(p.ink))
                .child(text(preset.subtitle()).font(ty::LABEL).color(p.ink_tertiary)),
        )
}

fn themes_pane(s: &HostState, p: Palette) -> El {
    let mut grid = col().w_full().gap(10.0);
    for pair in ThemePreset::ALL.chunks(2) {
        let mut r = row().w_full().gap(10.0);
        for preset in pair {
            r = r.child(theme_preview_card(p, *preset, s.settings.theme == *preset));
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0));
        }
        grid = grid.child(r);
    }

    let _ = p.dark;

    col()
        .key("settings-themes-pane")
        .w_full()
        .gap(20.0)
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Appearance").font(ty::TITLE).color(p.ink))
                .child(section_card(
                    p,
                    "appearance-card",
                    row()
                        .w_full()
                        .px(14.0)
                        .py(11.0)
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(1.0)
                                .child(text("Color scheme").font(ty::CONTROL).color(p.ink))
                                .child(
                                    text("Applies to all spaces")
                                        .font(ty::LABEL)
                                        .color(p.ink_tertiary),
                                ),
                        )
                        .child(
                            row()
                                .px(2.0)
                                .py(2.0)
                                .gap(1.0)
                                .radius(8.0)
                                .continuous_corners()
                                .fill(p.bg_deep)
                                .border(0.5, p.hairline_strong)
                                .child(appearance_chip(
                                    p,
                                    AppearanceMode::System,
                                    s.settings.appearance == AppearanceMode::System,
                                ))
                                .child(appearance_chip(
                                    p,
                                    AppearanceMode::Dark,
                                    s.settings.appearance == AppearanceMode::Dark,
                                ))
                                .child(appearance_chip(
                                    p,
                                    AppearanceMode::Light,
                                    s.settings.appearance == AppearanceMode::Light,
                                )),
                        ),
                )),
        )
        .child(
            col()
                .w_full()
                .gap(10.0)
                .child(text("Color Theme").font(ty::TITLE).color(p.ink))
                .child(grid),
        )
}

fn server_pane(s: &HostState, p: Palette) -> El {
    let online = s.snap.online;
    let transition = s.daemon_transition.map(|(k, _)| k);
    let ver = if s.snap.version.is_empty() {
        env!("CARGO_PKG_VERSION").to_string()
    } else {
        s.snap.version.clone()
    };
    let ts_connected = s.snap.tailscale_ip.is_some() || s.snap.tailscale_url.is_some();
    let ts_needs_auth = s.snap.tailscale_auth_url.is_some() && !ts_connected;
    let ts_enabled = s.settings.tailscale_enabled;
    let is_switching_ts = matches!(
        transition,
        Some(crate::DaemonTransition::SwitchingTailscale { .. })
    );
    let ts_connecting = ts_enabled
        && !ts_connected
        && !ts_needs_auth
        && (s.snap.tailscale_mode.is_some()
            || is_switching_ts
            || matches!(transition, Some(crate::DaemonTransition::Starting)));
    let auth_url = s.snap.tailscale_auth_url.clone();
    let has_node_info = s.snap.tailscale_url.is_some()
        || s.snap.tailscale_dns.is_some()
        || s.snap.tailscale_ip.is_some();

    let (server_dot, server_status_text, server_btn_label) = match transition {
        Some(crate::DaemonTransition::Starting) => {
            (p.pending, "Starting World Server…".to_string(), "Starting…")
        }
        Some(crate::DaemonTransition::Stopping) => {
            (p.pending, "Stopping World Server…".to_string(), "Stopping…")
        }
        _ if online => (
            p.live,
            format!("Running · v{ver} · {}", s.snap.hostname),
            "Stop",
        ),
        _ => (p.danger, "Stopped".to_string(), "Start"),
    };

    let ts_title = if !ts_enabled {
        "Tailscale is off"
    } else if ts_connected {
        "Connected on Tailscale"
    } else if ts_needs_auth {
        "Sign in to Tailscale"
    } else if ts_connecting {
        "Connecting to Tailscale…"
    } else if online {
        "Tailscale not connected"
    } else {
        "Tailscale standby"
    };

    // Plain-language summary of what Tailscale does; node details live in the expandable Info section.
    let ts_detail = if !ts_enabled {
        "This computer only. Turn on to connect from your phone or other computers over Tailscale."
    } else if ts_needs_auth {
        "Sign in once to connect this computer to your Tailscale network."
    } else {
        "Connect to this computer from your phone or other computers over Tailscale."
    };

    let mut ts_actions = row().gap(8.0).center_y();
    if has_node_info {
        ts_actions = ts_actions.child(quiet_button(
            p,
            "ts-info-btn",
            if s.tailscale_info_open { "Hide Info" } else { "Info" },
            |s: &mut HostState, _| {
                s.tailscale_info_open = !s.tailscale_info_open;
            },
        ));
    }
    ts_actions = ts_actions.child(quiet_button(
        p,
        "ts-toggle-btn",
        if is_switching_ts {
            "Applying…"
        } else if ts_enabled {
            "Turn Off"
        } else {
            "Turn On"
        },
        |s: &mut HostState, _| {
            if s.daemon_transition.is_some() {
                return;
            }
            let was_online = s.snap.online;
            let old_pid = s.snap.pid;
            s.settings.tailscale_enabled = !s.settings.tailscale_enabled;
            s.settings.save();
            let ts = s.settings.tailscale_enabled;
            if !was_online {
                // Server is stopped: persist the preference without starting the server.
                return;
            }
            s.daemon_transition = Some((
                crate::DaemonTransition::SwitchingTailscale {
                    old_pid,
                    target_enabled: ts,
                },
                std::time::Instant::now(),
            ));
            if let Some(sup) = s.supervisor.clone() {
                std::thread::spawn(move || sup.restart_if_running(ts));
            }
        },
    ));
    if let Some(url) = auth_url {
        ts_actions = ts_actions.child(primary_button(
            p,
            "ts-signin-btn",
            "Sign In",
            move |_: &mut HostState, _| crate::open_url_detached(&url),
        ));
    }

    let ts_icon_color = if ts_connected {
        p.live
    } else if ts_connecting {
        p.pending
    } else {
        p.ink
    };
    let ts_badge_fill = if ts_connected {
        p.live.alpha(0.14)
    } else if ts_connecting {
        p.pending.alpha(0.14)
    } else {
        p.bg_deep
    };
    let ts_badge_border = if ts_connected {
        p.live.alpha(0.35)
    } else if ts_connecting {
        p.pending.alpha(0.35)
    } else {
        p.hairline_strong
    };

    let mut ts_card_body = col().w_full().child(
        row()
            .w_full()
            .px(16.0)
            .py(14.0)
            .gap(12.0)
            .center_y()
            .child(
                el().w(44.0)
                    .h(44.0)
                    .radius(12.0)
                    .continuous_corners()
                    .fill(ts_badge_fill)
                    .border(0.75, ts_badge_border)
                    .center()
                    .child(icon(&icons::TAILSCALE, 24.0).color(ts_icon_color)),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(ts_title).font(ty::CONTROL).color(p.ink))
                    .child(
                        text(ts_detail)
                            .font(ty::LABEL)
                            .color(p.ink_tertiary)
                            .wrap(),
                    ),
            )
            .child(ts_actions),
    );

    if s.tailscale_info_open && has_node_info {
        let mut info_rows = col()
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(6.0);
        if let Some(url) = &s.snap.tailscale_url {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("URL").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(
                        text(url.clone())
                            .font(ty::MONO)
                            .color(p.ink_secondary)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            );
        }
        if let Some(dns) = &s.snap.tailscale_dns {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("Node").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(
                        text(dns.clone())
                            .font(ty::MONO)
                            .color(p.ink_secondary)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            );
        }
        if let Some(ip) = &s.snap.tailscale_ip {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("Tailnet IP").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(text(ip.clone()).font(ty::MONO).color(p.ink_secondary)),
            );
        }
        if let Some(mode) = &s.snap.tailscale_mode {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("Mode").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(text(mode.clone()).font(ty::MONO).color(p.ink_secondary)),
            );
        }
        ts_card_body = ts_card_body.child(el().w_full().h(1.0).fill(p.hairline)).child(info_rows);
    }

    if ts_enabled {
        let mcp_enabled = s.settings.mcp_http_enabled;
        let mcp_endpoint = s
            .snap
            .tailscale_url
            .as_deref()
            .map(|u| format!("{}/mcp", u.trim_end_matches('/')))
            .unwrap_or_else(|| "https://world-<device>.tailnet.ts.net/mcp".to_string());
        let mcp_detail = if mcp_enabled {
            format!("Available at {mcp_endpoint} — only your Tailscale account can connect.")
        } else {
            "Let remote agents connect to this computer over Tailscale at /mcp.".to_string()
        };

        ts_card_body = ts_card_body
            .child(el().w_full().h(1.0).fill(p.hairline))
            .child(
                row()
                    .w_full()
                    .px(16.0)
                    .py(12.0)
                    .gap(12.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text("Remote Agent Access (/mcp)").font(ty::CONTROL).color(p.ink))
                            .child(
                                text(mcp_detail)
                                    .font(ty::LABEL)
                                    .color(p.ink_tertiary)
                                    .wrap(),
                            ),
                    )
                    .child(quiet_button(
                        p,
                        "mcp-http-toggle-btn",
                        if mcp_enabled { "Turn Off" } else { "Turn On" },
                        |s: &mut HostState, _| {
                            s.settings.mcp_http_enabled = !s.settings.mcp_http_enabled;
                            s.settings.save();
                        },
                    )),
            );
    }

    #[allow(unused_mut)]
    let mut pane = col()
        .key("settings-server-pane")
        .w_full()
        .gap(20.0)
        .child(section_card(
            p,
            "server-status-card",
            row()
                .w_full()
                .px(16.0)
                .py(14.0)
                .gap(12.0)
                .child(
                    col()
                        .pt(5.0)
                        .child(
                            el().w(9.0)
                                .h(9.0)
                                .radius(rad::PILL)
                                .fill(server_dot),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text("World Server").font(ty::TITLE).color(p.ink))
                        .child(
                            text(server_status_text)
                                .font(ty::LABEL)
                                .color(p.ink_tertiary)
                                .wrap(),
                        ),
                )
                .child(
                    col()
                        .center_y()
                        .child(quiet_button(
                            p,
                            "server-toggle-btn",
                            server_btn_label,
                            |s: &mut HostState, _| {
                                if s.daemon_transition.is_some() {
                                    return;
                                }
                                let is_online = s.snap.online;
                                let ts = s.settings.tailscale_enabled;
                                if let Some(sup) = s.supervisor.clone() {
                                    if is_online {
                                        s.daemon_transition = Some((
                                            crate::DaemonTransition::Stopping,
                                            std::time::Instant::now(),
                                        ));
                                        std::thread::spawn(move || sup.stop());
                                    } else {
                                        s.daemon_transition = Some((
                                            crate::DaemonTransition::Starting,
                                            std::time::Instant::now(),
                                        ));
                                        std::thread::spawn(move || sup.start(ts));
                                    }
                                }
                            },
                        )),
                ),
        ))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Tailscale").font(ty::TITLE).color(p.ink))
                .child(section_card(p, "tailscale-card", ts_card_body)),
        );
    #[cfg(target_os = "macos")]
    {
        pane = pane.child(permissions_card(s, p));
    }
    pane
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Privacy").font(ty::TITLE).color(p.ink))
                .child(section_card(
                    p,
                    "telemetry-card",
                    row()
                        .w_full()
                        .px(16.0)
                        .py(12.0)
                        .gap(12.0)
                        .center_y()
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(text("Usage Stats").font(ty::CONTROL).color(p.ink))
                                .child(
                                    text("Sends anonymous usage counts so we know what's working. Read the docs to see everything collected.")
                                        .font(ty::LABEL)
                                        .color(p.ink_tertiary)
                                        .wrap(),
                                ),
                        )
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(quiet_button(
                                    p,
                                    "telemetry-docs-btn",
                                    "Docs",
                                    |_: &mut HostState, _| {
                                        crate::open_url_detached("https://world.abhia.dev/docs/telemetry/");
                                    },
                                ))
                                .child(quiet_button(
                                    p,
                                    "telemetry-toggle-btn",
                                    if s.settings.telemetry_enabled { "Turn Off" } else { "Turn On" },
                                    |s: &mut HostState, _| {
                                        s.settings.telemetry_enabled = !s.settings.telemetry_enabled;
                                        s.settings.save();
                                    },
                                )),
                        ),
                )),
        )
        .child(updates_card(s, p))
}

#[cfg(target_os = "macos")]
fn permissions_card(s: &HostState, p: Palette) -> El {
    let ax_ok = s.perms.accessibility;
    let sr_ok = s.perms.screen_recording;

    let perm_row = |key: &'static str,
                    allow_key: &'static str,
                    ic: &'static Icon,
                    title: &'static str,
                    desc: &'static str,
                    granted: bool,
                    on_allow: fn(&mut HostState, &mut Tx)| {
        let control = if granted {
            row()
                .key(format!("{key}-granted"))
                .h(28.0)
                .px(6.0)
                .gap(5.0)
                .center_y()
                .child(ui_icon(&icons::CHECK, p.live))
                .child(text("Allowed").font(ty::CONTROL).color(p.ink_secondary))
        } else {
            primary_button(p, allow_key, "Allow", on_allow)
        };

        row()
            .key(key)
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(12.0)
            .center_y()
            .child(ui_icon(ic, if granted { p.ink_secondary } else { p.pending }))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(title).font(ty::CONTROL).color(p.ink))
                    .child(text(desc).font(ty::LABEL).color(p.ink_tertiary).wrap()),
            )
            .child(control)
    };

    let mut header = row().w_full().center_y().justify_between().child(
        text("Permissions").font(ty::TITLE).color(p.ink),
    );
    if !ax_ok || !sr_ok {
        header = header.child(
            row()
                .gap(6.0)
                .center_y()
                .child(el().w(7.0).h(7.0).radius(rad::PILL).fill(p.pending))
                .child(
                    text("Action needed")
                        .font(ty::LABEL)
                        .color(p.pending),
                ),
        );
    }

    let body = col()
        .w_full()
        .child(perm_row(
            "settings-perm-ax",
            "settings-perm-ax-allow",
            &icons::POINTER,
            "Accessibility",
            "Inspect elements and act across your apps.",
            ax_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::open_accessibility_settings();
                s.perms = inspector::check_permissions();
            },
        ))
        .child(el().w_full().h(1.0).fill(p.hairline))
        .child(perm_row(
            "settings-perm-sr",
            "settings-perm-sr-allow",
            &icons::SCREEN,
            "Screen Recording",
            "See windows and displays when you ask for help.",
            sr_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::request_screen_recording_prompt();
                inspector::open_screen_recording_settings();
                s.perms = inspector::check_permissions();
            },
        ));

    col()
        .w_full()
        .gap(8.0)
        .child(header)
        .child(section_card(p, "permissions-card", body))
}

fn updates_card(s: &HostState, p: Palette) -> El {
    let subtitle = match &s.update_phase {
        crate::updater::UpdatePhase::Idle => {
            format!("Version v{} · checks automatically for new releases", crate::updater::CURRENT_VERSION)
        }
        crate::updater::UpdatePhase::Checking => "Checking for updates…".to_string(),
        crate::updater::UpdatePhase::UpToDate => {
            format!("World v{} is up to date", crate::updater::CURRENT_VERSION)
        }
        crate::updater::UpdatePhase::Available(v) => {
            format!("Version v{v} is ready to install (current: v{})", crate::updater::CURRENT_VERSION)
        }
        crate::updater::UpdatePhase::Installing(v) => {
            format!("Installing v{v} and restarting…")
        }
        crate::updater::UpdatePhase::Failed(err) => format!("Update check failed: {err}"),
    };

    let mut actions = row().gap(8.0).center_y();
    actions = actions.child(quiet_button(
        p,
        "updates-changelog-btn",
        "Changelog",
        |_: &mut HostState, _| {
            crate::bridge::open_url_detached(crate::updater::CHANGELOG_URL);
        },
    ));

    match &s.update_phase {
        crate::updater::UpdatePhase::Available(v) => {
            let target = v.clone();
            actions = actions.child(quiet_button(
                p,
                "updates-action-btn",
                "Restart to update",
                move |s: &mut HostState, _| {
                    let ver = target.clone();
                    s.update_phase = crate::updater::UpdatePhase::Installing(ver.clone());
                    if let Some(handle) = s.self_handle.clone() {
                        std::thread::spawn(move || {
                            if let Err(err) = crate::updater::install_update_and_restart(&ver) {
                                handle.update(move |h, _| {
                                    h.update_phase = crate::updater::UpdatePhase::Failed(err);
                                });
                            }
                        });
                    }
                },
            ));
        }
        crate::updater::UpdatePhase::Checking => {
            actions = actions.child(
                quiet_button(p, "updates-action-btn", "Checking…", |_: &mut HostState, _| {})
                    .opacity(0.6),
            );
        }
        crate::updater::UpdatePhase::Installing(_) => {
            actions = actions.child(
                quiet_button(p, "updates-action-btn", "Updating…", |_: &mut HostState, _| {})
                    .opacity(0.6),
            );
        }
        _ => {
            actions = actions.child(quiet_button(
                p,
                "updates-action-btn",
                "Check now",
                |s: &mut HostState, _| {
                    s.update_phase = crate::updater::UpdatePhase::Checking;
                    if let Some(handle) = s.self_handle.clone() {
                        std::thread::spawn(move || {
                            let phase = crate::updater::check_for_update(true);
                            handle.update(move |h, _| {
                                h.update_phase = phase;
                            });
                        });
                    }
                },
            ));
        }
    }

    col()
        .w_full()
        .gap(8.0)
        .child(text("Updates").font(ty::TITLE).color(p.ink))
        .child(section_card(
            p,
            "updates-card",
            row()
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(format!("World v{}", crate::updater::CURRENT_VERSION))
                                .font(ty::CONTROL)
                                .color(p.ink),
                        )
                        .child(
                            text(subtitle)
                                .font(ty::LABEL)
                                .color(p.ink_tertiary)
                                .wrap(),
                        ),
                )
                .child(actions),
        ))
}

fn shortcut_row(
    p: Palette,
    key: &str,
    label: &str,
    desc: &str,
    badge: El,
) -> El {
    row()
        .key(key)
        .w_full()
        .px(16.0)
        .py(11.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(label).font(ty::CONTROL).color(p.ink))
                .child(
                    text(desc)
                        .font(ty::LABEL)
                        .color(p.ink_tertiary)
                        .wrap(),
                ),
        )
        .child(badge)
}

fn badge_from_spec(p: Palette, spec: &str) -> El {
    let (mods, key_label) = crate::user_config::parse_badge_parts(spec);
    let mut icon_refs: Vec<&'static rune::Icon> = Vec::new();
    for m in mods {
        match m {
            "cmd" => icon_refs.push(&icons::COMMAND),
            "shift" => icon_refs.push(&icons::SHIFT),
            "opt" => icon_refs.push(&icons::OPTION),
            _ => {}
        }
    }
    shortcut_badge(p, &icon_refs, key_label.as_deref())
}

fn shortcuts_pane(s: &HostState, p: Palette) -> El {
    let cfg_path = crate::user_config::init_script_path()
        .display()
        .to_string();
    let cfg_status = if let Some(ref err) = s.user_overlay.error {
        format!("Error: {err}")
    } else if s.user_overlay.commands.is_empty() {
        "Customize shortcuts, theme, and ⌘K commands in one file.".to_string()
    } else {
        format!(
            "Loaded · {} custom command{}",
            s.user_overlay.commands.len(),
            if s.user_overlay.commands.len() == 1 { "" } else { "s" }
        )
    };

    col()
        .key("settings-shortcuts-pane")
        .w_full()
        .gap(20.0)
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Config File").font(ty::TITLE).color(p.ink))
                .child(section_card(
                    p,
                    "shortcuts-init-js",
                    row()
                        .w_full()
                        .px(14.0)
                        .py(12.0)
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(text("~/.world/config.js").font(ty::MONO).color(p.ink))
                                .child(
                                    text(cfg_status)
                                        .font(ty::LABEL)
                                        .color(
                                            if s.user_overlay.error.is_some() { p.danger } else { p.ink_tertiary },
                                        )
                                        .wrap(),
                                ),
                        )
                        .child(quiet_button(p, "init-js-open", "Open", move |_: &mut HostState, _| {
                            let path = cfg_path.clone();
                            std::thread::spawn(move || {
                                #[cfg(target_os = "macos")]
                                let _ = std::process::Command::new("open").arg(&path).spawn();
                                #[cfg(not(target_os = "macos"))]
                                let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
                            });
                        }))
                        .child(quiet_button(p, "init-js-reload", "Reload", |s: &mut HostState, _| {
                            s.reload_user_config();
                        })),
                )),
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Global").font(ty::TITLE).color(p.ink))
                .child(section_card(
                    p,
                    "shortcuts-global",
                    col()
                        .w_full()
                        .child(shortcut_row(
                            p,
                            "sc-palette-global",
                            "Command Palette",
                            "Open World's command bar from any app",
                            badge_from_spec(p, &s.settings.shortcut_palette),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-world-global",
                            "Quick Ask",
                            "Open the command bar anywhere, even when World is hidden",
                            badge_from_spec(p, &s.settings.shortcut_summon),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-inspect-global",
                            "Inspect Anything",
                            "Hold ⌥⇧ and click anything on screen to ask an agent about it",
                            shortcut_badge(p, &[&icons::OPTION, &icons::SHIFT], Some("Click")),
                        )),
                )),
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Window & Spaces").font(ty::TITLE).color(p.ink))
                .child(section_card(
                    p,
                    "shortcuts-window",
                    col()
                        .w_full()
                        .child(shortcut_row(
                            p,
                            "sc-palette-local",
                            "Quick Jump",
                            "Open the command bar inside World",
                            badge_from_spec(p, &s.settings.shortcut_palette_local),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-sidebar",
                            "Toggle Sidebar",
                            "Show or hide the sidebar",
                            badge_from_spec(p, &s.settings.shortcut_toggle_sidebar),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-popout",
                            "Open Space in New Window",
                            "Pop the active Space into its own resizable native window",
                            badge_from_spec(p, &s.settings.shortcut_new_window),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-settings",
                            "Settings",
                            "Open World preferences",
                            badge_from_spec(p, &s.settings.shortcut_settings),
                        )),
                )),
        )
}

pub fn settings_view(s: &HostState, p: Palette) -> El {
    let server_sub = if s.snap.online { "Running" } else { "Stopped" };

    let left = col()
        .key("settings-nav")
        .w(188.0)
        .h_full()
        .px(10.0)
        .py(14.0)
        .gap(3.0)
        .child(nav_row(
            p,
            "settings-nav-server",
            "Server",
            Some(server_sub),
            &icons::SERVER,
            s.settings_section == SettingsSection::Server,
            SettingsSection::Server,
        ))
        .child(nav_row(
            p,
            "settings-nav-themes",
            "Themes",
            Some(s.settings.theme.name()),
            &icons::PALETTE,
            s.settings_section == SettingsSection::Themes,
            SettingsSection::Themes,
        ))
        .child(nav_row(
            p,
            "settings-nav-shortcuts",
            "Shortcuts",
            None,
            &icons::KEYBOARD,
            s.settings_section == SettingsSection::Shortcuts,
            SettingsSection::Shortcuts,
        ));

    let body = match s.settings_section {
        SettingsSection::Server => server_pane(s, p),
        SettingsSection::Themes => themes_pane(s, p),
        SettingsSection::Shortcuts => shortcuts_pane(s, p),
    };

    row()
        .key("settings-root")
        .w_full()
        .h_full()
        .child(left)
        .child(el().w(0.5).h_full().fill(p.hairline))
        .child(
            col()
                .key("settings-scroll")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .scroll(ScrollSpec::default())
                .px(24.0)
                .py(20.0)
                .child(el().w_full().max_w(600.0).child(body)),
        )
}
