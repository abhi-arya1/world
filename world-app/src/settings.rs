//! Persistent World.app preferences (appearance, color theme, shortcuts, Tailscale).
//! Stored at `~/.world/settings.json` (override root with `WORLD_HOME`).

use std::path::PathBuf;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppearanceMode {
    System,
    Dark,
    Light,
}

impl Default for AppearanceMode {
    fn default() -> Self {
        Self::System
    }
}

impl AppearanceMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    pub fn resolve_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Dark => true,
            Self::Light => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
    Obsidian,
    Abyssal,
    Amber,
    Emerald,
    Dusk,
    Paper,
}

impl Default for ThemePreset {
    fn default() -> Self {
        Self::Obsidian
    }
}

impl ThemePreset {
    pub const ALL: &'static [ThemePreset] = &[
        Self::Obsidian,
        Self::Abyssal,
        Self::Amber,
        Self::Emerald,
        Self::Dusk,
        Self::Paper,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Obsidian => "Default",
            Self::Abyssal => "Nord",
            Self::Amber => "Solarized",
            Self::Emerald => "Everforest",
            Self::Dusk => "Dracula",
            Self::Paper => "Monochrome",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Obsidian => "Clean neutral with blue accent",
            Self::Abyssal => "Cool slate & arctic blue",
            Self::Amber => "Warm charcoal & soft amber",
            Self::Emerald => "Muted forest & sage green",
            Self::Dusk => "Deep purple & violet accent",
            Self::Paper => "High-contrast neutral grayscale",
        }
    }

    pub fn accent_hue(self) -> f32 {
        match self {
            Self::Obsidian => 252.0,
            Self::Abyssal => 218.0,
            Self::Amber => 64.0,
            Self::Emerald => 154.0,
            Self::Dusk => 305.0,
            Self::Paper => 250.0,
        }
    }

    pub fn accent_chroma(self) -> f32 {
        match self {
            Self::Paper => 0.03,
            _ => 0.16,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub appearance: AppearanceMode,
    pub theme: ThemePreset,
    pub sidebar_collapsed: bool,
    pub tailscale_enabled: bool,
    pub mcp_http_enabled: bool,
    pub telemetry_enabled: bool,
    pub shortcut_palette: String,
    pub shortcut_summon: String,
    pub shortcut_palette_local: String,
    pub shortcut_toggle_sidebar: String,
    pub shortcut_new_window: String,
    pub shortcut_settings: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::System,
            theme: ThemePreset::Obsidian,
            sidebar_collapsed: false,
            tailscale_enabled: true,
            mcp_http_enabled: false,
            telemetry_enabled: true,
            shortcut_palette: "cmd+shift+k".to_string(),
            shortcut_summon: "cmd+shift+\\".to_string(),
            shortcut_palette_local: "cmd+k".to_string(),
            shortcut_toggle_sidebar: "cmd+\\".to_string(),
            shortcut_new_window: "cmd+shift+o".to_string(),
            shortcut_settings: "cmd+,".to_string(),
        }
    }
}

pub fn world_home_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("WORLD_HOME") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".world")
}

pub fn settings_path() -> PathBuf {
    world_home_dir().join("settings.json")
}

impl AppSettings {
    pub fn load() -> Self {
        let p = settings_path();
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(parsed) = serde_json::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let p = settings_path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&p, raw);
        }
    }
}
