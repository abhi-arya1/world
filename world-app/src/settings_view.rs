//! Rex-inspired Settings view inside World.app:
//! - Server & Tailscale (live status, Start/Stop/Restart daemon, Tailscale on/off, Sign In URL)
//! - Appearance & Themes (System / Dark / Light + curated theme swatches with live preview)
//! - Shortcuts (Command Palette, Toggle Sidebar, Pop-out Window, Settings, OS Inspector, App keys)

use rune::{Color, ColorScheme, El, Icon, ScrollSpec, Tx, col, el, icon, row, text};

use crate::daemon::DaemonSupervisor;
use crate::design::{
    Palette, primary_button, quiet_button, rad, shortcut_badge, ty, ui_icon,
};
use crate::icons;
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
    let ver = if s.snap.version.is_empty() {
        "0.6.0".to_string()
    } else {
        s.snap.version.clone()
    };
    let ts_connected = s.snap.tailscale_ip.is_some() || s.snap.tailscale_url.is_some();
    let ts_needs_auth = s.snap.tailscale_auth_url.is_some() && !ts_connected;
    let ts_enabled = s.settings.tailscale_enabled;
    let auth_url = s.snap.tailscale_auth_url.clone();

    let ts_title = if !ts_enabled {
        "Tailscale is off"
    } else if ts_connected {
        "Connected on Tailscale"
    } else if ts_needs_auth {
        "Sign in to Tailscale"
    } else {
        "Tailscale standby"
    };

    let ts_detail = if !ts_enabled {
        "World daemon is local-only (127.0.0.1:47832).".to_string()
    } else if let Some(url) = &s.snap.tailscale_url {
        let ip = s.snap.tailscale_ip.as_deref().unwrap_or("");
        if ip.is_empty() {
            url.clone()
        } else {
            format!("{url} · {ip}")
        }
    } else if let Some(dns) = &s.snap.tailscale_dns {
        let ip = s.snap.tailscale_ip.as_deref().unwrap_or("");
        if ip.is_empty() {
            dns.clone()
        } else {
            format!("{dns} · {ip}")
        }
    } else if ts_needs_auth {
        "Serve over Tailscale is enabled, but this node needs sign-in.".to_string()
    } else {
        "Reach this Mac from other World-enabled devices on your Tailnet".to_string()
    };

    let mut ts_actions = row().gap(8.0).center_y();
    ts_actions = ts_actions.child(quiet_button(
        p,
        "ts-toggle-btn",
        if ts_enabled { "Turn Off" } else { "Turn On" },
        |s: &mut HostState, _| {
            s.settings.tailscale_enabled = !s.settings.tailscale_enabled;
            s.settings.save();
            let ts = s.settings.tailscale_enabled;
            if let Some(sup) = s.supervisor.clone() {
                std::thread::spawn(move || sup.restart(ts));
            } else {
                std::thread::spawn(move || {
                    let sup = DaemonSupervisor::start_if_needed(ts);
                    sup.restart(ts);
                });
            }
            s.status_note = Some(if ts {
                "Restarting daemon with Tailscale…".to_string()
            } else {
                "Restarting daemon in local-only mode…".to_string()
            });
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

    col()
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
                                .fill(if online { p.live } else { p.danger }),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text("World Server").font(ty::TITLE).color(p.ink))
                        .child(
                            text(if online {
                                format!("Running · v{ver} · {}", s.snap.hostname)
                            } else {
                                "Stopped".to_string()
                            })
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
                            if online { "Stop" } else { "Start" },
                            |s: &mut HostState, _| {
                                let is_online = s.snap.online;
                                let ts = s.settings.tailscale_enabled;
                                if let Some(sup) = s.supervisor.clone() {
                                    if is_online {
                                        std::thread::spawn(move || sup.stop());
                                        s.status_note = Some("Stopping World daemon…".to_string());
                                    } else {
                                        std::thread::spawn(move || sup.start(ts));
                                        s.status_note = Some("Starting World daemon…".to_string());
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
                .child(section_card(
                    p,
                    "tailscale-card",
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
                                .fill(if ts_connected {
                                    p.live.alpha(0.14)
                                } else {
                                    p.bg_deep
                                })
                                .border(
                                    0.75,
                                    if ts_connected {
                                        p.live.alpha(0.35)
                                    } else {
                                        p.hairline_strong
                                    },
                                )
                                .center()
                                .child(icon(&icons::TAILSCALE, 24.0).color(if ts_connected {
                                    p.live
                                } else {
                                    p.ink
                                })),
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
                )),
        )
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
        "Edit keybinds, theme, and custom ⌘K commands — human or agent editable".to_string()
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
                .child(text("Scripting & Keybinds").font(ty::TITLE).color(p.ink))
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
                            "Command Palette (Global)",
                            "Summon World palette from any app, even when minimized",
                            badge_from_spec(p, &s.settings.shortcut_palette),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-world-global",
                            "Summon World / Quick Ask",
                            "1Password-style global shortcut to open World palette anywhere",
                            badge_from_spec(p, &s.settings.shortcut_summon),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-inspect-global",
                            "OS-Wide Inspector",
                            "Hold ⌥⇧ to target elements, click to ask an agent",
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
                            "Quick Jump / Ask",
                            "Open palette inside World",
                            badge_from_spec(p, &s.settings.shortcut_palette_local),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-sidebar",
                            "Toggle Sidebar",
                            "Collapse sidebar to expand the active Space edge-to-edge",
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
