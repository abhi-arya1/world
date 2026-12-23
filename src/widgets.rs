//! Widgets primitive — declarative, glanceable cards with 1-tap actions stored at `~/.world/widgets/<id>.json`.
//!
//! Agents create or update widgets with `world widgets set <id> --json ...`, and paired clients
//! (iOS WidgetKit, iOS app, macOS desktop widgets) render them natively and POST actions back
//! to `POST /widgets/:id/action`.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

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

fn default_sizes() -> Vec<WidgetSize> {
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

/// Non-critical notification sent to paired mobile apps (stored in ~/.world/notifications.jsonl).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationRecord {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default)]
    pub silent: bool,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateNotificationRequest {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub widget_id: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub silent: bool,
}

pub fn notifications_path() -> PathBuf {
    config::world_dir().join("notifications.jsonl")
}

pub fn push_notification(req: CreateNotificationRequest) -> Result<NotificationRecord> {
    ensure!(!req.title.trim().is_empty(), "notification title must not be empty");
    ensure!(!req.body.trim().is_empty(), "notification body must not be empty");
    config::ensure_private_dir(&config::world_dir())?;
    let now = now_ms();
    let rec = NotificationRecord {
        id: format!("ntf-{now:x}-{}", std::process::id()),
        title: req.title.trim().to_string(),
        body: req.body.trim().to_string(),
        source: req.source.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        widget_id: req.widget_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        target: req.target.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        silent: req.silent,
        created_at_ms: now,
    };
    let path = notifications_path();
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    writeln!(f, "{}", serde_json::to_string(&rec)?)?;
    if !cfg!(test) {
        let rec_for_desktop = rec.clone();
        std::thread::spawn(move || {
            deliver_desktop_notification(&rec_for_desktop);
        });
        let rec_for_push = rec.clone();
        std::thread::spawn(move || {
            deliver_apns_push(&rec_for_push);
        });
    }
    Ok(rec)
}

/// Registered mobile device token for instant APNs push via world.abhia.dev/push relay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushDevice {
    pub token: String,
    #[serde(default = "default_push_platform")]
    pub platform: String,
    #[serde(default)]
    pub sandbox: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    pub updated_at_ms: u64,
}

fn default_push_platform() -> String {
    "ios".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterPushDeviceRequest {
    pub token: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub sandbox: bool,
    #[serde(default)]
    pub device_name: Option<String>,
}

pub fn push_devices_path() -> PathBuf {
    config::world_dir().join("push-devices.json")
}

pub fn list_push_devices() -> Result<Vec<PushDevice>> {
    let path = push_devices_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let list: Vec<PushDevice> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(list)
}

fn save_push_devices(devices: &[PushDevice]) -> Result<()> {
    config::ensure_private_dir(&config::world_dir())?;
    let path = push_devices_path();
    let tmp = config::world_dir().join(".push-devices.json.tmp");
    let body = serde_json::to_string_pretty(devices)?;
    std::fs::write(&tmp, format!("{body}\n"))?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn register_push_device(req: RegisterPushDeviceRequest) -> Result<PushDevice> {
    let token = req.token.trim().to_ascii_lowercase();
    ensure!(
        token.len() >= 32 && token.len() <= 256 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid APNs device token"
    );
    let mut devices = list_push_devices().unwrap_or_default();
    devices.retain(|d| d.token != token);
    let entry = PushDevice {
        token,
        platform: req
            .platform
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(default_push_platform),
        sandbox: req.sandbox,
        device_name: req
            .device_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        updated_at_ms: now_ms(),
    };
    devices.push(entry.clone());
    if devices.len() > 20 {
        devices.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        devices.truncate(20);
    }
    save_push_devices(&devices)?;
    Ok(entry)
}

pub fn unregister_push_device(token: &str) -> Result<bool> {
    let tok = token.trim().to_ascii_lowercase();
    let mut devices = list_push_devices().unwrap_or_default();
    let before = devices.len();
    devices.retain(|d| d.token != tok);
    if devices.len() != before {
        save_push_devices(&devices)?;
        return Ok(true);
    }
    Ok(false)
}

fn push_relay_url() -> String {
    std::env::var("WORLD_PUSH_RELAY_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://world.abhia.dev/push".to_string())
}

fn current_host_label() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|s| s.trim().trim_end_matches(".local").to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "World".to_string())
}

/// Fire-and-forget APNs push delivery for every paired mobile device via the stateless relay.
pub fn deliver_apns_push(rec: &NotificationRecord) {
    let devices = match list_push_devices() {
        Ok(d) if !d.is_empty() => d,
        _ => return,
    };
    let relay = push_relay_url();
    let server_name = current_host_label();
    let mut to_prune: Vec<String> = Vec::new();
    for dev in devices {
        if dev.platform != "ios" {
            continue;
        }
        let payload = serde_json::json!({
            "token": dev.token,
            "sandbox": dev.sandbox,
            "id": rec.id,
            "title": rec.title,
            "body": rec.body,
            "source": rec.source,
            "widget_id": rec.widget_id,
            "target": rec.target,
            "silent": rec.silent,
            "server_name": server_name,
        });
        let Ok(body_str) = serde_json::to_string(&payload) else {
            continue;
        };
        let out = std::process::Command::new("curl")
            .args([
                "-sS",
                "--max-time",
                "8",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
                "-X",
                "POST",
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                &body_str,
                &relay,
            ])
            .output();
        if let Ok(o) = out {
            let code = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if code == "410" {
                to_prune.push(dev.token);
            }
        }
    }
    for stale in to_prune {
        let _ = unregister_push_device(&stale);
    }
}

/// Best-effort native desktop notification on macOS (osascript) or Linux (notify-send).
/// Skipped when WORLD_NO_DESKTOP_NOTIFY=1 or when the notification is silent.
pub fn deliver_desktop_notification(rec: &NotificationRecord) {
    if rec.silent {
        return;
    }
    if std::env::var("WORLD_NO_DESKTOP_NOTIFY")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
    {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ");
        let title = esc(&rec.title);
        let body = esc(&rec.body);
        let script = if let Some(src) = rec.source.as_deref() {
            format!(
                r#"display notification "{body}" with title "{title}" subtitle "{}" sound name "default""#,
                esc(src)
            )
        } else {
            format!(r#"display notification "{body}" with title "{title}" sound name "default""#)
        };
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("notify-send")
            .args(["-a", "World", &rec.title, &rec.body])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

pub fn list_notifications(since_ms: Option<u64>, limit: usize) -> Result<Vec<NotificationRecord>> {
    let path = notifications_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let mut items: Vec<NotificationRecord> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<NotificationRecord>(l).ok())
        .filter(|r| since_ms.map(|s| r.created_at_ms > s).unwrap_or(true))
        .collect();
    items.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms));
    items.truncate(limit.clamp(1, 200));
    Ok(items)
}

/// Request body for `POST /widgets/:id/action`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerWidgetActionRequest {
    pub action_id: String,
    #[serde(default)]
    pub payload: Option<serde_json::Value>,
    #[serde(default)]
    pub device: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn widget_path(id: &str) -> PathBuf {
    widgets_dir().join(format!("{id}.json"))
}

pub fn list_widgets() -> Result<Vec<WidgetSpec>> {
    let dir = widgets_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(spec) = serde_json::from_str::<WidgetSpec>(&raw) {
                out.push(spec);
            }
        }
    }
    out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

pub fn get_widget(id: &str) -> Result<Option<WidgetSpec>> {
    validate_widget_id(id)?;
    let path = widget_path(id);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("read widget {}", path.display()))?;
    let spec: WidgetSpec = serde_json::from_str(&raw)
        .with_context(|| format!("parse widget {}", path.display()))?;
    Ok(Some(spec))
}

pub fn upsert_widget(id: &str, req: UpsertWidgetRequest) -> Result<WidgetSpec> {
    validate_widget_id(id)?;
    ensure!(!req.title.trim().is_empty(), "widget title must not be empty");
    let dir = widgets_dir();
    config::ensure_private_dir(&dir)?;

    let spec = WidgetSpec {
        id: id.to_string(),
        title: req.title.trim().to_string(),
        subtitle: req.subtitle.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        icon: req.icon.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        accent: req.accent.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        sizes: req.sizes.filter(|v| !v.is_empty()).unwrap_or_else(default_sizes),
        items: req.items,
        actions: req.actions,
        open_target: req.open_target.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        refresh_secs: req.refresh_secs,
        notify: req.notify.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        updated_at_ms: now_ms(),
    };

    let path = widget_path(id);
    let tmp = dir.join(format!(".{id}.json.tmp"));
    let body = serde_json::to_string_pretty(&spec)?;
    std::fs::write(&tmp, format!("{body}\n"))
        .with_context(|| format!("write temp widget {}", tmp.display()))?;
    std::fs::rename(&tmp, &path)
        .with_context(|| format!("commit widget {}", path.display()))?;
    if let Some(msg) = spec.notify.clone() {
        let _ = push_notification(CreateNotificationRequest {
            title: spec.title.clone(),
            body: msg,
            source: Some("widget".to_string()),
            widget_id: Some(spec.id.clone()),
            target: spec.open_target.clone(),
            silent: false,
        });
    }
    Ok(spec)
}

pub fn delete_widget(id: &str) -> Result<bool> {
    validate_widget_id(id)?;
    let path = widget_path(id);
    if !path.is_file() {
        return Ok(false);
    }
    std::fs::remove_file(&path).with_context(|| format!("delete widget {}", path.display()))?;
    Ok(true)
}

pub fn resolve_widget_action(
    id: &str,
    req: &TriggerWidgetActionRequest,
) -> Result<(WidgetSpec, Option<WidgetAction>)> {
    let Some(spec) = get_widget(id)? else {
        bail!("widget '{id}' not found");
    };
    ensure!(!req.action_id.trim().is_empty(), "action_id must not be empty");
    let matched = spec.actions.iter().find(|a| a.id == req.action_id).cloned();
    Ok((spec, matched))
}

/// Percent-encode a query parameter value for `world://pair?url=...&name=...`.
pub fn encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Build a direct iOS pairing deep link: `world://pair?url=<encoded>&name=<encoded>`.
pub fn build_pair_url(server_url: &str, name: &str) -> String {
    let url = server_url.trim().trim_end_matches('/');
    let name = name.trim();
    format!(
        "world://pair?url={}&name={}",
        encode_query_component(url),
        encode_query_component(name)
    )
}

/// Render a QR code as compact UTF-8 half-block art for terminal display.
pub fn render_terminal_qr(payload: &str) -> Result<String> {
    let code = qrcode::QrCode::new(payload.as_bytes()).context("encode pairing QR code")?;
    let width = code.width();
    let quiet = 2usize;
    let total = width + quiet * 2;
    let is_dark = |x: usize, y: usize| -> bool {
        if x < quiet || y < quiet || x >= width + quiet || y >= width + quiet {
            return false;
        }
        code[(x - quiet, y - quiet)] == qrcode::Color::Dark
    };

    let mut out = String::new();
    let mut y = 0usize;
    while y < total {
        for x in 0..total {
            let top = is_dark(x, y);
            let bottom = if y + 1 < total { is_dark(x, y + 1) } else { false };
            let ch = match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            };
            out.push(ch);
        }
        out.push('\n');
        y += 2;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn widget_id_validation() {
        assert!(validate_widget_id("inbox-count").is_ok());
        assert!(validate_widget_id("ci_status_1").is_ok());
        assert!(validate_widget_id("").is_err());
        assert!(validate_widget_id("../etc").is_err());
        assert!(validate_widget_id("has space").is_err());
    }

    #[test]
    fn widget_crud_roundtrip() {
        let _g = ENV_LOCK.lock().unwrap();
        let tmp = std::env::temp_dir().join(format!("world-widgets-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        unsafe { std::env::set_var("WORLD_HOME", &tmp); }

        let spec = upsert_widget(
            "deploy-status",
            UpsertWidgetRequest {
                title: "Deploys".into(),
                subtitle: Some("prod".into()),
                icon: Some("bolt.fill".into()),
                accent: Some("green".into()),
                sizes: None,
                items: vec![
                    WidgetItem::Stat {
                        label: "Healthy".into(),
                        value: "4/4".into(),
                        delta: Some("100%".into()),
                        tone: Some("ok".into()),
                    },
                    WidgetItem::Row {
                        label: "world.abhia.dev".into(),
                        value: Some("200".into()),
                        badge: Some("live".into()),
                        tone: Some("ok".into()),
                    },
                    WidgetItem::Status {
                        label: "Worker".into(),
                        state: "Healthy".into(),
                        detail: Some("us-west".into()),
                        tone: Some("ok".into()),
                    },
                    WidgetItem::List {
                        heading: Some("Recent".into()),
                        items: vec!["v0.3.1 live".into(), "iOS pairing ready".into()],
                    },
                ],
                actions: vec![WidgetAction {
                    id: "redeploy".into(),
                    label: "Redeploy".into(),
                    icon: Some("arrow.clockwise".into()),
                    style: Some("primary".into()),
                    ask: Some("Redeploy prod worker".into()),
                    open: None,
                    run: None,
                    payload: Some(serde_json::json!({ "env": "prod" })),
                }],
                open_target: Some("app:triage-deck".into()),
                refresh_secs: Some(60),
                notify: Some("Deploy healthy: 4/4 live".into()),
            },
        )
        .unwrap();

        assert_eq!(spec.id, "deploy-status");
        assert_eq!(spec.sizes, vec![WidgetSize::Small, WidgetSize::Medium]);

        let fetched = get_widget("deploy-status").unwrap().unwrap();
        assert_eq!(fetched.title, "Deploys");
        assert_eq!(fetched.items.len(), 4);
        assert_eq!(fetched.actions.len(), 1);
        assert_eq!(fetched.actions[0].ask.as_deref(), Some("Redeploy prod worker"));

        let all = list_widgets().unwrap();
        assert_eq!(all.len(), 1);

        let (_, act) = resolve_widget_action(
            "deploy-status",
            &TriggerWidgetActionRequest {
                action_id: "redeploy".into(),
                payload: None,
                device: Some("iphone".into()),
            },
        )
        .unwrap();
        assert!(act.is_some());

        assert!(delete_widget("deploy-status").unwrap());
        assert!(!delete_widget("deploy-status").unwrap());
        assert!(get_widget("deploy-status").unwrap().is_none());

        let _ = std::fs::remove_dir_all(&tmp);
        unsafe { std::env::remove_var("WORLD_HOME"); }
    }

    #[test]
    fn pair_url_and_qr_generation() {
        let pair = build_pair_url("https://world-mbp.tail1234.ts.net/", "Abhi's MacBook Pro");
        assert_eq!(
            pair,
            "world://pair?url=https%3A%2F%2Fworld-mbp.tail1234.ts.net&name=Abhi%27s%20MacBook%20Pro"
        );
        let qr = render_terminal_qr(&pair).unwrap();
        assert!(qr.lines().count() >= 10);
        assert!(qr.contains('█') || qr.contains('▀') || qr.contains('▄'));
    }
}
