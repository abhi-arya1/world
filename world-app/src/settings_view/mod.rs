//! Rex-inspired Settings view inside World.app:
//! - Server & Tailscale (live status, Start/Stop/Restart daemon, Tailscale on/off, Sign In URL)
//! - Appearance & Themes (System / Dark / Light + curated theme swatches with live preview)
//! - Shortcuts (Command Palette, Toggle Sidebar, Pop-out Window, Settings, OS Inspector, App keys)

use rune::{Color, ColorScheme, El, Icon, ScrollSpec, Tx, col, el, row, text};

use crate::design::{Palette, rad, ty, ui_icon};
use crate::icons;
use crate::settings::{AppearanceMode, ThemePreset};
use crate::HostState;

mod server_pane;
mod shortcuts_pane;

use server_pane::server_pane;
use shortcuts_pane::shortcuts_pane;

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

pub(super) fn section_card(p: Palette, key: &str, inner: El) -> El {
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
