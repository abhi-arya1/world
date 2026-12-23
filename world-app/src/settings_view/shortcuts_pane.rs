use rune::{El, col, el, row, text};

use super::section_card;
use crate::design::{Palette, quiet_button, shortcut_badge, ty};
use crate::icons;
use crate::HostState;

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

pub(super) fn shortcuts_pane(s: &HostState, p: Palette) -> El {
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

