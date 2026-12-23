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

/// Compact metric tile rendered inside a `columns` item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetColumn {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
}

/// Compact badge/pill rendered inside a `pills` (or `badge`) item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetPill {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// A single content or layout block inside a widget.
///
/// Supports both v1 flat items (`stat`, `row`, `list`, `status`, `progress`, `text`)
/// and v2 composable primitives (`columns`/`hstack`, `vstack`, `card`, `divider`, `spacer`,
/// `pills`/`badge`, `sparkline`, `gauge`, `image`) with nesting up to depth 4.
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        /// Typography scale: "xs" | "sm" | "md" | "lg" | "xl" | "hero".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mono: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bold: Option<bool>,
        /// Horizontal alignment: "leading" | "center" | "trailing".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// Styled body text or status note.
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
        /// Typography scale: "xs" | "sm" | "md" | "lg" | "xl" | "hero".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mono: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bold: Option<bool>,
        /// Horizontal alignment: "leading" | "center" | "trailing".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        /// Semantic tone or #RRGGBB / #RRGGBBAA hex color.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// Horizontal layout: either shorthand metric `columns` tiles OR arbitrary nested `children` (alias: `hstack`).
    #[serde(alias = "hstack")]
    Columns {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        columns: Vec<WidgetColumn>,
        #[serde(default, alias = "items", skip_serializing_if = "Vec::is_empty")]
        children: Vec<WidgetItem>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spacing: Option<u8>,
    },
    /// Vertical stack of nested child items.
    VStack {
        #[serde(default, alias = "items", skip_serializing_if = "Vec::is_empty")]
        children: Vec<WidgetItem>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spacing: Option<u8>,
        /// Horizontal alignment: "leading" | "center" | "trailing".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
    },
    /// Grouped inner surface tile with World design-system radius, contrast, and optional custom bg/border.
    Card {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, alias = "items", skip_serializing_if = "Vec::is_empty")]
        children: Vec<WidgetItem>,
        /// Optional background color (semantic token or #RRGGBB / #RRGGBBAA).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bg: Option<String>,
        /// Optional border color (semantic token or #RRGGBB / #RRGGBBAA).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        border: Option<String>,
        /// Optional inner padding in points (clamped to design-system range 6..=16).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        padding: Option<u8>,
    },
    /// Subtle hairline horizontal divider.
    Divider {},
    /// Flexible vertical/horizontal spacer with optional minimum length in points.
    Spacer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_length: Option<u16>,
    },
    /// Row of compact badge pills (aliases: `badge`, `badges`).
    #[serde(alias = "badge", alias = "badges")]
    Pills {
        #[serde(default, alias = "pills")]
        items: Vec<WidgetPill>,
    },
    /// Compact trend sparkline ("line" or "bars", finite numeric series).
    Sparkline {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        values: Vec<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
    },
    /// Circular ring gauge (value in 0.0..=1.0).
    Gauge {
        label: String,
        value: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// Inline base64 data:image/... thumbnail, HTTPS image URL, or live display snapshot (`display_id`).
    Image {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u16>,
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
    /// Header title (optional when `hide_header` is true).
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Optional SF Symbol name shown in the widget header (e.g. "cpu", "tray.fill", "sparkles").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Hide the default header chrome for full-bleed charts, thumbnails, or custom layouts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_header: Option<bool>,
    /// Optional surface treatment ("default" | "tinted" | "gradient" | "terminal" | "minimal").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    /// Optional accent color token ("blue" | "green" | "orange" | "red" | "purple" | "neutral" | "#RRGGBB" | "#RRGGBBAA").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Optional custom card background color (semantic token or "#RRGGBB" | "#RRGGBBAA").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    /// Optional gradient end color when using `surface: "gradient"` or custom gradient background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_end: Option<String>,
    /// Preferred widget sizes this spec supports (defaults to [small, medium]).
    #[serde(default = "default_sizes")]
    pub sizes: Vec<WidgetSize>,
    /// Ordered content & layout blocks rendered inside the widget.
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
    /// Optional per-widget webhook URL fired whenever a widget action triggers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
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
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub hide_header: Option<bool>,
    #[serde(default)]
    pub surface: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub bg: Option<String>,
    #[serde(default)]
    pub bg_end: Option<String>,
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
    /// Optional per-widget webhook URL (validated via SSRF guard) fired on widget actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
}
