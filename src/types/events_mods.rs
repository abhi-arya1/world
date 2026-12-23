//! Reactive Event Bus, Personal Mod Runtime & Contextual HUD types.
use serde::{Deserialize, Serialize};

use super::steps::default_true;

// ---------------------------------------------------------------------------
// Reactive Event Bus, Personal Mod Runtime & Contextual HUD types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldEvent {
    pub seq: u64,
    pub ts_ms: u64,
    pub kind: String,
    pub source: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EventsPollRequest {
    #[serde(default)]
    pub since: Option<u64>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub wait_ms: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventsPollResponse {
    pub ok: bool,
    pub events: Vec<WorldEvent>,
    pub next_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEmitRequest {
    pub kind: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEmitResponse {
    pub ok: bool,
    pub event: WorldEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModSurface {
    Browser,
    Event,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModMatch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub surface: ModSurface,
    #[serde(default)]
    pub r#match: ModMatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModInfo {
    pub path: String,
    pub updated_ms: u64,
    pub files: Vec<String>,
    pub manifest: ModManifest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserModBundle {
    pub id: String,
    pub name: String,
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub js: Option<String>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModsListResponse {
    pub ok: bool,
    pub mods_dir: String,
    pub mods: Vec<ModInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModToggleRequest {
    pub id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModInitRequest {
    pub id: String,
    pub surface: ModSurface,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub app: Option<String>,
}

