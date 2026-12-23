use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::config;

/// Directory where widget JSON specs live: `~/.world/widgets/`.
pub fn widgets_dir() -> PathBuf {
    config::world_dir().join("widgets")
}

/// Validate a widget ID (safe filename slug: alphanumeric, `-`, `_`, 1..=64 chars).
pub fn validate_widget_id(id: &str) -> Result<()> {
    let id = id.trim();
    ensure!(!id.is_empty(), "widget id must not be empty");
    ensure!(id.len() <= 64, "widget id must be <= 64 characters");
    ensure!(
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "widget id '{id}' may only contain ASCII letters, digits, '-' or '_'"
    );
    Ok(())
}

/// Supported widget size families (maps directly to WidgetKit families).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetSize {
    Small,
    Medium,
    Large,
}

impl Default for WidgetSize {
    fn default() -> Self {
        Self::Medium
    }
}

/// A single content block inside a widget.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WidgetItem {
    /// Big hero metric (e.g. "42" with label "Open PRs" and optional delta "+3").
    #[serde(alias = "metric")]
    Stat {
        label: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
    },
    /// Key-value row with optional right-aligned badge.
    #[serde(alias = "key_value", alias = "kv")]
    Row {
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        badge: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
    },
    /// Compact bullet/checklist items.
    List {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heading: Option<String>,
        items: Vec<String>,
    },
    /// Status pill / health indicator.
    Status {
        label: String,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
    },
    /// Progress bar (0.0..=1.0).
    Progress {
        label: String,
        value: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// Plain body text / status note.
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
    },
}

/// Interactive 1-tap button rendered on iOS 17+ interactive widgets and inside the app.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetAction {
    pub id: String,
    pub label: String,
    /// Optional SF Symbol name (e.g. "play.fill", "checkmark", "arrow.clockwise").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Visual emphasis: "primary" | "secondary" | "destructive" (default secondary).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Optional prompt to create an agent `/ask` when triggered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
    /// Optional app/URL/target to open on the server when triggered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// Optional shell command to run on the server when triggered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// Arbitrary JSON payload forwarded with the `widget.action` event / ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
}

/// Full declarative widget specification stored at `~/.world/widgets/<id>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetSpec {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Optional SF Symbol name shown in the widget header (e.g. "cpu", "tray.fill", "sparkles").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional accent color token ("blue" | "green" | "orange" | "red" | "purple" | "neutral" | "#RRGGBB").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Preferred widget sizes this spec supports (defaults to [small, medium]).
    #[serde(default = "default_sizes")]
    pub sizes: Vec<WidgetSize>,
    /// Ordered content blocks rendered inside the widget.
    #[serde(default)]
    pub items: Vec<WidgetItem>,
    /// Optional 1-tap buttons (iOS interactive widgets + in-app card).
    #[serde(default)]
    pub actions: Vec<WidgetAction>,
    /// Optional deep link when tapping the widget body (e.g. "app:triage-deck" or "display:disp-1").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_target: Option<String>,
    /// Suggested refresh interval in seconds (hint for WidgetKit timeline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_secs: Option<u64>,
    /// Optional non-critical notification banner emitted when this widget updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<String>,
    /// Unix timestamp (ms) when this widget was last written.
    #[serde(default)]
    pub updated_at_ms: u64,
}

pub(super) fn default_sizes() -> Vec<WidgetSize> {
    vec![WidgetSize::Small, WidgetSize::Medium]
}

/// Input payload accepted by `PUT /widgets/:id` and `POST /widgets/:id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertWidgetRequest {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub sizes: Option<Vec<WidgetSize>>,
    #[serde(default)]
    pub items: Vec<WidgetItem>,
    #[serde(default)]
    pub actions: Vec<WidgetAction>,
    #[serde(default)]
    pub open_target: Option<String>,
    #[serde(default)]
    pub refresh_secs: Option<u64>,
    /// Optional non-critical notification message to also send to paired mobile apps.
    #[serde(default)]
    pub notify: Option<String>,
}

