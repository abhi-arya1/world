//! Rex-inspired Settings view inside World.app:
//! - Server & Tailscale (live status, Start/Stop/Restart daemon, Tailscale on/off, Sign In URL)
//! - Appearance & Themes (System / Dark / Light + curated theme swatches with live preview)
//! - Shortcuts (Command Palette, Toggle Sidebar, Pop-out Window, Settings, OS Inspector, App keys)

use rune::{Color, ColorScheme, El, Icon, ScrollSpec, Tx, col, el, row, text};

use crate::daemon::DaemonSupervisor;
use crate::design::{
    Palette, calm_transition, primary_button, quiet_button, rad, shortcut_badge, ty, ui_icon,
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
    row()
        .key(format!("appearance-{:?}", mode))
        .role("button")
        .label(mode.label())
        .h(32.0)
        .px(14.0)
        .center()
        .radius(rad::CONTROL)
        .continuous_corners()
        .fill(if active { p.primary_bg } else { Color::TRANSPARENT })
        .hover(if active { p.primary_hover } else { p.hover })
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
        })
        .child(
            text(mode.label())
                .font(ty::CONTROL)
                .color(if active { p.primary_ink } else { p.ink_secondary }),
        )
}

fn theme_swatch_row(p: Palette, preset: ThemePreset, active: bool) -> El {
    let preview = Palette::themed(p.dark, preset);
    row()
        .key(format!("theme-{:?}", preset))
        .role("button")
        .label(preset.name())
        .w_full()
        .px(14.0)
        .py(11.0)
        .gap(12.0)
        .center_y()
        .hover(p.hover)
        .on_press(move |s: &mut HostState, _tx: &mut Tx| {
            s.settings.theme = preset;
            s.settings.save();
        })
        .child(
            // Mini 2-layer swatch showing canvas + accent dot
            row()
                .w(32.0)
                .h(24.0)
                .radius(6.0)
                .continuous_corners()
                .fill(preview.bg_deep)
                .border(1.0, if active { p.accent } else { p.hairline_strong })
                .center()
                .child(
                    el().w(10.0)
                        .h(10.0)
                        .radius(rad::PILL)
                        .fill(preview.accent),
                ),
        )
        .child(
            col()
                .grow(1.0)
                .gap(2.0)
                .child(text(preset.name()).font(ty::CONTROL).color(p.ink))
                .child(text(preset.subtitle()).font(ty::LABEL).color(p.ink_tertiary)),
        )
        .child(if active {
            row()
                .px(9.0)
                .py(4.0)
                .radius(rad::PILL)
                .fill(p.accent_wash)
                .gap(5.0)
                .center_y()
                .child(ui_icon(&icons::CHECK, p.accent))
                .child(text("Active").font(ty::LABEL).color(p.accent))
        } else {
            el().w(0.0).h(0.0)
        })
}

fn themes_pane(s: &HostState, p: Palette) -> El {
    let mut preset_list = col().w_full();
    for (idx, preset) in ThemePreset::ALL.iter().enumerate() {
        if idx > 0 {
            preset_list = preset_list.child(el().w_full().h(0.5).fill(p.hairline));
        }
        preset_list = preset_list.child(theme_swatch_row(p, *preset, s.settings.theme == *preset));
    }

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
                        .py(12.0)
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text("Color scheme").font(ty::CONTROL).color(p.ink))
                                .child(
                                    text("Applies to World, floating panels, and native Spaces.")
                                        .font(ty::LABEL)
                                        .color(p.ink_tertiary),
                                ),
                        )
                        .child(
                            row()
                                .px(3.0)
                                .py(3.0)
                                .gap(2.0)
                                .radius(rad::PANEL)
                                .continuous_corners()
                                .fill(p.bg_deep)
                                .border(0.5, p.hairline)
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
                .gap(8.0)
                .child(text("Themes").font(ty::TITLE).color(p.ink))
                .child(section_card(p, "themes-card", preset_list)),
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
        "Start daemon with Tailscale to reach this Mac from your tailnet.".to_string()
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
                .center_y()
                .child(
                    el().w(10.0)
                        .h(10.0)
                        .radius(rad::PILL)
                        .fill(if online { p.live } else { p.danger }),
                )
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text("World Server").font(ty::TITLE).color(p.ink))
                        .child(
                            text(if online {
                                format!("Running · v{ver} · {}", s.snap.hostname)
                            } else {
                                "Stopped — click Restart to launch".to_string()
                            })
                            .font(ty::LABEL)
                            .color(p.ink_tertiary),
                        ),
                )
                .child(quiet_button(
                    p,
                    "server-restart-btn",
                    if online { "Restart" } else { "Start" },
                    |s: &mut HostState, _| {
                        let ts = s.settings.tailscale_enabled;
                        if let Some(sup) = s.supervisor.clone() {
                            std::thread::spawn(move || sup.restart(ts));
                        }
                        s.status_note = Some("Restarting World daemon…".to_string());
                    },
                )),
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
                            el().w(34.0)
                                .h(34.0)
                                .radius(rad::PILL)
                                .fill(p.bg_deep)
                                .border(0.5, p.hairline)
                                .center()
                                .child(ui_icon(
                                    &icons::TAILSCALE,
                                    if ts_connected { p.live } else { p.ink_secondary },
                                )),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text(ts_title).font(ty::CONTROL).color(p.ink))
                                .child(text(ts_detail).font(ty::LABEL).color(p.ink_tertiary)),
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
                .gap(2.0)
                .child(text(label).font(ty::CONTROL).color(p.ink))
                .child(text(desc).font(ty::LABEL).color(p.ink_tertiary)),
        )
        .child(badge)
}

fn shortcuts_pane(p: Palette) -> El {
    col()
        .key("settings-shortcuts-pane")
        .w_full()
        .gap(20.0)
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
                            "Open World palette from any app",
                            shortcut_badge(p, &[&icons::COMMAND, &icons::SHIFT], Some("K")),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-inspect-global",
                            "OS-Wide Inspector",
                            "Click any UI element across macOS to ask an agent",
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
                            shortcut_badge(p, &[&icons::COMMAND], Some("K")),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-sidebar",
                            "Toggle Sidebar",
                            "Collapse sidebar to expand the active Space edge-to-edge",
                            shortcut_badge(p, &[&icons::COMMAND], Some("\\")),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-popout",
                            "Open Space in New Window",
                            "Pop the active Space into its own resizable native window",
                            shortcut_badge(p, &[&icons::COMMAND, &icons::SHIFT], Some("O")),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-settings",
                            "Settings",
                            "Open World preferences",
                            shortcut_badge(p, &[&icons::COMMAND], Some(",")),
                        )),
                )),
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Inside Spaces (e.g. Triage Deck)").font(ty::TITLE).color(p.ink))
                .child(section_card(
                    p,
                    "shortcuts-apps",
                    col()
                        .w_full()
                        .child(shortcut_row(
                            p,
                            "sc-app-nav",
                            "Navigate Queue",
                            "Move selection up / down through items",
                            shortcut_badge(p, &[], Some("↑ / ↓ or J / K")),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-app-tabs",
                            "Switch Filter Tabs",
                            "Cycle between Focus, All, Gmail, Slack, GitHub",
                            shortcut_badge(p, &[], Some("← / →")),
                        ))
                        .child(el().w_full().h(0.5).fill(p.hairline))
                        .child(shortcut_row(
                            p,
                            "sc-app-archive",
                            "Archive / Open",
                            "Archive selected item or open source link",
                            shortcut_badge(p, &[], Some("E / Enter")),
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
        SettingsSection::Shortcuts => shortcuts_pane(p),
    };

    row()
        .key("settings-root")
        .w_full()
        .h_full()
        .transition(calm_transition())
        .child(left)
        .child(el().w(0.5).h_full().fill(p.hairline))
        .child(
            col()
                .key("settings-scroll")
                .grow(1.0)
                .h_full()
                .scroll(ScrollSpec::default())
                .px(24.0)
                .py(20.0)
                .child(el().w_full().max_w(600.0).child(body)),
        )
}
