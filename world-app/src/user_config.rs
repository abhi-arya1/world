//! Malleable user configuration & scripting layer for World.app.
//!
//! Lives at `~/.world/config.js` (created with a clean starter template if missing).
//! Executed via Rune's embedded `rune-psychoscript` VM — zero extra runtime dependencies,
//! sandboxed, instant reload, and directly readable/editable by both humans and AI agents.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rune::{Key, KeyEvent};
use rune_psychoscript::{Data, Script, ScriptOptions, Sources, Val};

use crate::settings::{AppSettings, AppearanceMode, ThemePreset};

#[derive(Clone, Debug)]
pub struct CustomCommand {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// Action string: "open_app:<id>" | "ask:<prompt>" | "open_url:<url>" | "reload"
    pub action: String,
}

#[derive(Clone, Debug, Default)]
pub struct KeybindOverrides {
    pub palette_global: Option<String>,
    pub palette_summon: Option<String>,
    pub palette_local: Option<String>,
    pub sidebar_toggle: Option<String>,
    pub space_popout: Option<String>,
    pub settings_open: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct UserScriptOverlay {
    pub appearance: Option<AppearanceMode>,
    pub theme: Option<ThemePreset>,
    pub keybinds: KeybindOverrides,
    pub commands: Vec<CustomCommand>,
    #[allow(dead_code)]
    pub loaded_from: Option<PathBuf>,
    pub error: Option<String>,
}

pub fn config_dir() -> PathBuf {
    crate::settings::world_home_dir()
}

pub fn init_script_path() -> PathBuf {
    config_dir().join("config.js")
}

const STARTER_CONFIG_JS: &str = r#"// World configuration (~/.world/config.js)
// Edit directly or ask your agent to customize keybinds, theme, or custom ⌘K commands.
// Reload live from Settings → Shortcuts → Reload config.js.

const world = require("@world/config");

// Optional: override theme ("default" | "nord" | "solarized" | "everforest" | "dracula" | "monochrome")
// and appearance ("system" | "dark" | "light"):
// world.theme("default", "system");

// Override any shortcut ("cmd+k", "cmd+\", "cmd+shift+o", "cmd+,", "ctrl+space", etc.)
world.keybinds({
  "palette.global": "cmd+shift+k",
  "palette.summon": "cmd+shift+\\",
  "palette.local": "cmd+k",
  "sidebar.toggle": "cmd+\\",
  "space.popout": "cmd+shift+o",
  "settings.open": "cmd+,",
});

// Register custom commands in ⌘K:
//   actions: "open_app:<id>" | "ask:<prompt>" | "open_url:<url>" | "reload"
// world.command("daily-brief", "Daily Brief", "ask:Summarize my open triage items and calendar");
"#;

/// Ensure `~/.world/config.js` exists so users and agents always have an obvious file to edit.
/// Also auto-repairs the unescaped backslash typo from an earlier starter template.
pub fn ensure_starter_script() -> PathBuf {
    let path = init_script_path();
    if !path.exists() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, STARTER_CONFIG_JS);
    } else if let Ok(src) = std::fs::read_to_string(&path) {
        let bad_summon = r#""palette.summon": "cmd+shift+","#;
        let bad_toggle = r#""sidebar.toggle": "cmd+","#;
        if src.contains(bad_summon) || src.contains(bad_toggle) {
            let fixed = src
                .replace(bad_summon, r#""palette.summon": "cmd+shift+\","#)
                .replace(bad_toggle, r#""sidebar.toggle": "cmd+\","#);
            let _ = std::fs::write(&path, fixed);
        }
    }
    path
}

/// Evaluate `~/.world/config.js` using the embedded psychoscript runtime.
pub fn load_user_script() -> UserScriptOverlay {
    let path = ensure_starter_script();
    let Ok(src) = std::fs::read_to_string(&path) else {
        return UserScriptOverlay::default();
    };

    let overlay = Arc::new(Mutex::new(UserScriptOverlay {
        loaded_from: Some(path.clone()),
        ..Default::default()
    }));

    let ov_setup = overlay.clone();
    let ov_err = overlay.clone();
    let opts = ScriptOptions::new()
        .on_log(move |level, msg| {
            if matches!(level, rune_psychoscript::LogLevel::Error) {
                if let Ok(mut o) = ov_err.lock() {
                    if o.error.is_none() {
                        o.error = Some(msg.to_string());
                    }
                }
            }
        })
        .setup(move |host| {
        let ctx = host.ctx();
        let ov_kb = ov_setup.clone();
        let keybinds_fn = ctx.new_local_fn("keybinds", move |ctx, args| {
            if let Data::Map(entries) = Data::from_val(ctx, args.get(0)) {
                if let Ok(mut o) = ov_kb.lock() {
                    for (k, v) in entries {
                        let Data::String(raw) = v else { continue };
                        let val = raw.trim().to_lowercase();
                        if val.is_empty() {
                            continue;
                        }
                        match k.as_str() {
                            "palette.global" => o.keybinds.palette_global = Some(val),
                            "palette.summon" => o.keybinds.palette_summon = Some(val),
                            "palette.local" => o.keybinds.palette_local = Some(val),
                            "sidebar.toggle" => o.keybinds.sidebar_toggle = Some(val),
                            "space.popout" => o.keybinds.space_popout = Some(val),
                            "settings.open" => o.keybinds.settings_open = Some(val),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Val::UNDEFINED)
        });

        let ov_cmd = ov_setup.clone();
        let command_fn = ctx.new_local_fn("command", move |ctx, args| {
            let id = match Data::from_val(ctx, args.get(0)) {
                Data::String(s) => s,
                _ => String::new(),
            };
            let title = match Data::from_val(ctx, args.get(1)) {
                Data::String(s) => s,
                _ => String::new(),
            };
            let action = match Data::from_val(ctx, args.get(2)) {
                Data::String(s) => s,
                _ => String::new(),
            };
            let subtitle = match Data::from_val(ctx, args.get(3)) {
                Data::String(s) if !s.trim().is_empty() => s,
                _ => "Custom · config.js".to_string(),
            };
            if !id.is_empty() && !title.is_empty() {
                if let Ok(mut o) = ov_cmd.lock() {
                    o.commands.push(CustomCommand {
                        id,
                        title,
                        subtitle,
                        action,
                    });
                }
            }
            Ok(Val::UNDEFINED)
        });

        let ov_theme = ov_setup.clone();
        let theme_fn = ctx.new_local_fn("theme", move |ctx, args| {
            if let Data::String(name) = Data::from_val(ctx, args.get(0)) {
                let lower = name.trim().to_lowercase();
                if let Ok(mut o) = ov_theme.lock() {
                    o.theme = match lower.as_str() {
                        "default" | "default dark" | "obsidian" => Some(ThemePreset::Obsidian),
                        "nord" | "abyssal" | "whitby bay" => Some(ThemePreset::Abyssal),
                        "solarized" | "amber" | "sonoran dusk" => Some(ThemePreset::Amber),
                        "everforest" | "emerald" | "verdant" => Some(ThemePreset::Emerald),
                        "dracula" | "dusk" | "velvet dusk" => Some(ThemePreset::Dusk),
                        "monochrome" | "paper" | "static noir" => Some(ThemePreset::Paper),
                        _ => o.theme,
                    };
                }
            }
            if let Data::String(mode) = Data::from_val(ctx, args.get(1)) {
                if let Ok(mut o) = ov_theme.lock() {
                    o.appearance = match mode.trim().to_lowercase().as_str() {
                        "system" => Some(AppearanceMode::System),
                        "dark" => Some(AppearanceMode::Dark),
                        "light" => Some(AppearanceMode::Light),
                        _ => o.appearance,
                    };
                }
            }
            Ok(Val::UNDEFINED)
        });

        let obj = ctx.new_object(3);
        ctx.obj_set_str(obj, "keybinds", keybinds_fn);
        ctx.obj_set_str(obj, "command", command_fn);
        ctx.obj_set_str(obj, "theme", theme_fn);
        host.register_module("@world/config", obj);
        Ok(())
    });

    let sources = Sources::single(src);
    let _script = Script::with_options("world-user-config", sources, opts);
    overlay.lock().map(|o| o.clone()).unwrap_or_default()
}

/// Apply `config.js` overrides on top of `AppSettings`.
pub fn apply_overlay(settings: &mut AppSettings, overlay: &UserScriptOverlay) {
    if let Some(a) = overlay.appearance {
        settings.appearance = a;
    }
    if let Some(t) = overlay.theme {
        settings.theme = t;
    }
    if let Some(ref k) = overlay.keybinds.palette_global {
        settings.shortcut_palette = k.clone();
    }
    if let Some(ref k) = overlay.keybinds.palette_summon {
        settings.shortcut_summon = k.clone();
    }
    if let Some(ref k) = overlay.keybinds.palette_local {
        settings.shortcut_palette_local = k.clone();
    }
    if let Some(ref k) = overlay.keybinds.sidebar_toggle {
        settings.shortcut_toggle_sidebar = k.clone();
    }
    if let Some(ref k) = overlay.keybinds.space_popout {
        settings.shortcut_new_window = k.clone();
    }
    if let Some(ref k) = overlay.keybinds.settings_open {
        settings.shortcut_settings = k.clone();
    }
}

/// Convert a human shortcut string like `"cmd+shift+\\"` to Rune's global shortcut format
/// (`"cmd+shift+backslash"`).
pub fn to_rune_accelerator(spec: &str) -> String {
    spec.split('+')
        .map(|part| match part.trim().to_lowercase().as_str() {
            "\\" => "backslash".to_string(),
            "," => "comma".to_string(),
            "." => "period".to_string(),
            "space" => "space".to_string(),
            "opt" | "option" => "alt".to_string(),
            "command" | "super" | "meta" => "cmd".to_string(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Match a window-local `KeyEvent` against a shortcut string like `"cmd+k"`, `"cmd+\\"`,
/// `"cmd+shift+o"`, `"cmd+,"`.
pub fn matches_key_event(ev: &KeyEvent, spec: &str) -> bool {
    let mut want_cmd = false;
    let mut want_shift = false;
    let mut want_alt = false;
    let mut want_ctrl = false;
    let mut want_key: Option<String> = None;

    for raw in spec.split('+') {
        let p = raw.trim().to_lowercase();
        match p.as_str() {
            "cmd" | "command" | "meta" | "super" => want_cmd = true,
            "shift" => want_shift = true,
            "alt" | "opt" | "option" => want_alt = true,
            "ctrl" | "control" => want_ctrl = true,
            "backslash" => want_key = Some("\\".to_string()),
            "comma" => want_key = Some(",".to_string()),
            "period" => want_key = Some(".".to_string()),
            "" => {}
            other => want_key = Some(other.to_string()),
        }
    }

    let Some(target) = want_key else {
        return false;
    };

    if want_shift != ev.mods.shift || want_alt != ev.mods.alt || want_ctrl != ev.mods.ctrl {
        return false;
    }

    if want_cmd {
        if let Key::Command(c) = ev.key {
            return c.to_lowercase().to_string() == target;
        }
        return false;
    }

    match &ev.key {
        Key::Text(t) => t.to_lowercase() == target,
        Key::Tab => target == "tab",
        Key::Enter => target == "enter" || target == "return",
        Key::Escape => target == "escape" || target == "esc",
        Key::Backspace => target == "backspace",
        _ => false,
    }
}

/// Parse a shortcut spec like `"cmd+shift+\\"` into modifier icon keys + trailing label.
pub fn parse_badge_parts(spec: &str) -> (Vec<&'static str>, Option<String>) {
    let mut mods: Vec<&'static str> = Vec::new();
    let mut key_label: Option<String> = None;
    for raw in spec.split('+') {
        let p = raw.trim().to_lowercase();
        match p.as_str() {
            "cmd" | "command" | "meta" | "super" => mods.push("cmd"),
            "shift" => mods.push("shift"),
            "alt" | "opt" | "option" => mods.push("opt"),
            "ctrl" | "control" => mods.push("ctrl"),
            "backslash" | "\\" => key_label = Some("\\".to_string()),
            "comma" | "," => key_label = Some(",".to_string()),
            "period" | "." => key_label = Some(".".to_string()),
            "space" => key_label = Some("Space".to_string()),
            "" => {}
            other => key_label = Some(other.to_uppercase()),
        }
    }
    (mods, key_label)
}
