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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedupe_key: Option<String>,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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

/// Extended notification request supporting optional in-place deduplication (dedupe_key / apns-collapse-id).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NotifyRequest {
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
    #[serde(default)]
    pub dedupe_key: Option<String>,
}

impl From<CreateNotificationRequest> for NotifyRequest {
    fn from(r: CreateNotificationRequest) -> Self {
        Self {
            title: r.title,
            body: r.body,
            source: r.source,
            widget_id: r.widget_id,
            target: r.target,
            silent: r.silent,
            dedupe_key: None,
        }
    }
}

/// Closed-loop delivery truth returned when pushing a notification.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotifyDeliveryReport {
    /// Whether the native desktop notification command (osascript / notify-send) exited 0.
    pub desktop_delivered: bool,
    /// Number of iOS push devices attempted via the APNs relay.
    pub apns_attempted: usize,
    /// Number of iOS push devices that returned HTTP 200 from the APNs relay.
    pub apns_delivered: usize,
    /// Number of iOS push devices whose delivery failed (non-200 or network error).
    pub apns_failed: usize,
    /// Number of stale iOS push device tokens pruned after HTTP 410 from APNs.
    pub apns_pruned: usize,
    /// Labels (device_name or truncated token) of registered push devices targeted.
    pub devices: Vec<String>,
    /// Actionable warning when delivery could not reach any mobile device or partially failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Combined notification record and closed-loop delivery report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushNotificationOutcome {
    pub notification: NotificationRecord,
    pub delivery: NotifyDeliveryReport,
    /// True if an existing notification with the same dedupe_key was updated in place.
    #[serde(default)]
    pub replaced: bool,
}

/// Outcome of APNs relay delivery across registered push devices.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApnsDeliveryOutcome {
    pub attempted: usize,
    pub delivered: usize,
    pub failed: usize,
    pub pruned: usize,
    pub devices: Vec<String>,
}

pub fn notifications_path() -> PathBuf {
    config::world_dir().join("notifications.jsonl")
}

fn persist_notification_record(rec: &NotificationRecord) -> Result<bool> {
    let path = notifications_path();
    if let Some(ref key) = rec.dedupe_key {
        if path.is_file() {
            let raw = std::fs::read_to_string(&path)
                .with_context(|| format!("read {}", path.display()))?;
            let mut records: Vec<NotificationRecord> = raw
                .lines()
                .filter_map(|l| serde_json::from_str::<NotificationRecord>(l).ok())
                .collect();
            let mut replaced = false;
            for existing in &mut records {
                if existing.dedupe_key.as_deref() == Some(key.as_str()) {
                    *existing = rec.clone();
                    replaced = true;
                }
            }
            if replaced {
                let mut seen_key = false;
                let mut deduped = Vec::with_capacity(records.len());
                for item in records.into_iter().rev() {
                    if item.dedupe_key.as_deref() == Some(key.as_str()) {
                        if seen_key {
                            continue;
                        }
                        seen_key = true;
                    }
                    deduped.push(item);
                }
                deduped.reverse();
                let tmp = config::world_dir().join(".notifications.jsonl.tmp");
                let mut buf = String::new();
                for item in &deduped {
                    buf.push_str(&serde_json::to_string(item)?);
                    buf.push('\n');
                }
                std::fs::write(&tmp, buf)
                    .with_context(|| format!("write temp {}", tmp.display()))?;
                std::fs::rename(&tmp, &path)
                    .with_context(|| format!("commit {}", path.display()))?;
                return Ok(true);
            }
        }
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    writeln!(f, "{}", serde_json::to_string(rec)?)?;
    Ok(false)
}

fn build_notification_record(req: NotifyRequest) -> Result<NotificationRecord> {
    ensure!(!req.title.trim().is_empty(), "notification title must not be empty");
    ensure!(!req.body.trim().is_empty(), "notification body must not be empty");
    let now = now_ms();
    Ok(NotificationRecord {
        id: format!("ntf-{now:x}-{}", std::process::id()),
        title: req.title.trim().to_string(),
        body: req.body.trim().to_string(),
        source: req.source.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        widget_id: req.widget_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        target: req.target.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        silent: req.silent,
        dedupe_key: req.dedupe_key.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        created_at_ms: now,
    })
}

/// Push a notification, persist it (honoring optional dedupe_key), synchronously deliver to
/// desktop and APNs relay (with short timeouts), and return a closed-loop delivery report.
pub fn push_notification_with_report(
    req: impl Into<NotifyRequest>,
) -> Result<(NotificationRecord, NotifyDeliveryReport)> {
    let outcome = push_notification_outcome(req)?;
    Ok((outcome.notification, outcome.delivery))
}

/// Push a notification and return the full structured outcome (record, delivery report, replaced flag).
pub fn push_notification_outcome(req: impl Into<NotifyRequest>) -> Result<PushNotificationOutcome> {
    let rec = build_notification_record(req.into())?;
    config::ensure_private_dir(&config::world_dir())?;
    let replaced = persist_notification_record(&rec)?;

    let (desktop_delivered, apns) = if cfg!(test) {
        let devices: Vec<String> = list_push_devices()
            .unwrap_or_default()
            .into_iter()
            .filter(|d| d.platform == "ios")
            .map(format_push_device_label)
            .collect();
        (
            false,
            ApnsDeliveryOutcome {
                attempted: 0,
                delivered: 0,
                failed: 0,
                pruned: 0,
                devices,
            },
        )
    } else {
        let rec_for_desktop = rec.clone();
        let desktop_handle = std::thread::spawn(move || deliver_desktop_notification(&rec_for_desktop));
        let apns = deliver_apns_push(&rec);
        let desktop_delivered = desktop_handle.join().unwrap_or(false);
        (desktop_delivered, apns)
    };

    let warning = build_delivery_warning(&apns);
    let delivery = NotifyDeliveryReport {
        desktop_delivered,
        apns_attempted: apns.attempted,
        apns_delivered: apns.delivered,
        apns_failed: apns.failed,
        apns_pruned: apns.pruned,
        devices: apns.devices,
        warning,
    };

    Ok(PushNotificationOutcome {
        notification: rec,
        delivery,
        replaced,
    })
}

fn build_delivery_warning(apns: &ApnsDeliveryOutcome) -> Option<String> {
    if apns.devices.is_empty() && apns.attempted == 0 {
        return Some(
            "no paired mobile devices registered for push — open World on iOS and grant notifications, then pull to refresh"
                .to_string(),
        );
    }
    if apns.attempted > 0 && apns.delivered == 0 {
        return Some(format!(
            "APNs push failed for all {} registered device(s) ({} failed, {} pruned)",
            apns.attempted, apns.failed, apns.pruned
        ));
    }
    if apns.failed > 0 {
        return Some(format!(
            "APNs push partially failed: {}/{} delivered ({} failed, {} pruned)",
            apns.delivered, apns.attempted, apns.failed, apns.pruned
        ));
    }
    None
}

fn format_push_device_label(dev: PushDevice) -> String {
    let short_tok: String = dev.token.chars().take(8).collect();
    match dev.device_name {
        Some(name) if !name.is_empty() => format!("{name} ({short_tok}…)"),
        _ => format!("{} ({short_tok}…)", dev.platform),
    }
}

/// Backwards-compatible wrapper that pushes a notification and returns only the persisted record.
pub fn push_notification(req: CreateNotificationRequest) -> Result<NotificationRecord> {
    let (rec, _report) = push_notification_with_report(req)?;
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

/// Deliver APNs push notifications to every paired mobile device via the stateless relay.
/// Uses a short 5s timeout per device and returns actual delivery/failure/pruning counts.
pub fn deliver_apns_push(rec: &NotificationRecord) -> ApnsDeliveryOutcome {
    let mut outcome = ApnsDeliveryOutcome::default();
    let devices = match list_push_devices() {
        Ok(d) if !d.is_empty() => d,
        _ => return outcome,
    };
    let relay = push_relay_url();
    let server_name = current_host_label();
    let mut to_prune: Vec<String> = Vec::new();
    for dev in devices {
        if dev.platform != "ios" {
            continue;
        }
        let token = dev.token.clone();
        let sandbox = dev.sandbox;
        outcome.devices.push(format_push_device_label(dev));
        outcome.attempted += 1;

        let mut payload = serde_json::json!({
            "token": token,
            "sandbox": sandbox,
            "id": rec.id,
            "title": rec.title,
            "body": rec.body,
            "source": rec.source,
            "widget_id": rec.widget_id,
            "target": rec.target,
            "silent": rec.silent,
            "server_name": server_name,
        });
        if let Some(ref collapse) = rec.dedupe_key {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("collapse_id".to_string(), serde_json::json!(collapse));
                obj.insert("apns_collapse_id".to_string(), serde_json::json!(collapse));
            }
        }
        let Ok(body_str) = serde_json::to_string(&payload) else {
            outcome.failed += 1;
            continue;
        };
        let mut cmd = std::process::Command::new("curl");
        cmd.args([
            "-sS",
            "--max-time",
            "5",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
        ]);
        if let Some(ref collapse) = rec.dedupe_key {
            cmd.args(["-H", &format!("apns-collapse-id: {collapse}")]);
        }
        cmd.args(["--data-binary", &body_str, &relay]);

        match cmd.output() {
            Ok(o) => {
                let code = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if o.status.success() && code == "200" {
                    outcome.delivered += 1;
                } else {
                    outcome.failed += 1;
                    if code == "410" {
                        to_prune.push(token);
                    }
                }
            }
            Err(_) => {
                outcome.failed += 1;
            }
        }
    }
    for stale in to_prune {
        if unregister_push_device(&stale).unwrap_or(false) {
            outcome.pruned += 1;
        }
    }
    outcome
}

/// Native desktop notification on macOS (osascript) or Linux (notify-send).
/// Returns true iff the notification command exited with status 0.
/// Skipped (returns false) when WORLD_NO_DESKTOP_NOTIFY=1 or when the notification is silent.
pub fn deliver_desktop_notification(rec: &NotificationRecord) -> bool {
    if rec.silent {
        return false;
    }
    if std::env::var("WORLD_NO_DESKTOP_NOTIFY")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
    {
        return false;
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
        return std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    #[cfg(target_os = "linux")]
    {
        return std::process::Command::new("notify-send")
            .args(["-a", "World", &rec.title, &rec.body])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        false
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

/// Canonical JSON Schema, size budgets, and working examples for World widgets.
///
/// Designed to be printed directly by world widget schema / world widgets schema so agents
/// and humans can author valid, well-proportioned widgets without reading source code.
pub fn widget_schema_json() -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://world.abhia.dev/schemas/widget-spec.v1.json",
        "title": "World WidgetSpec",
        "description": "Declarative, glanceable card rendered natively by World iOS WidgetKit and in-app views.",
        "size_budgets": {
            "small": {
                "grid_units": "2U (2x2)",
                "recommended_max_items": 2,
                "hard_max_items": 3,
                "recommended_max_actions": 1,
                "hard_max_actions": 2,
                "max_list_items": 3,
                "max_title_chars": 24,
                "max_label_chars": 22,
                "max_value_chars": 16,
                "max_text_chars": 80,
                "notes": "Small widgets are square and compact; prefer 1 hero stat + 1 status/row or a short 2-3 item list."
            },
            "medium": {
                "grid_units": "4U (4x2)",
                "recommended_max_items": 4,
                "hard_max_items": 6,
                "recommended_max_actions": 2,
                "hard_max_actions": 4,
                "max_list_items": 4,
                "max_title_chars": 36,
                "max_label_chars": 36,
                "max_value_chars": 24,
                "max_text_chars": 160,
                "notes": "Medium widgets are wide; great for a stat + 2-3 status/rows + 1-2 quick action buttons."
            },
            "large": {
                "grid_units": "6U (4x4)",
                "recommended_max_items": 6,
                "hard_max_items": 8,
                "recommended_max_actions": 3,
                "hard_max_actions": 4,
                "max_list_items": 6,
                "max_title_chars": 40,
                "max_label_chars": 44,
                "max_value_chars": 28,
                "max_text_chars": 280,
                "notes": "Large widgets are full dashboards; combine stats, progress bars, rows, checklists, and up to 4 actions."
            }
        },
        "type": "object",
        "required": ["title"],
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "pattern": "^[A-Za-z0-9_-]{1,64}$",
                "description": "Filename-safe slug (supplied via URL path or CLI arg on upsert)."
            },
            "title": {
                "type": "string",
                "minLength": 1,
                "maxLength": 48,
                "description": "Header title shown at the top of the widget."
            },
            "subtitle": {
                "type": "string",
                "maxLength": 32,
                "description": "Optional short muted subtitle beside the title (e.g. 'prod', 'main')."
            },
            "icon": {
                "type": "string",
                "description": "Optional SF Symbol name rendered in the header (e.g. 'bolt.fill', 'cpu', 'tray.fill', 'sparkles')."
            },
            "accent": {
                "type": "string",
                "description": "Accent color token: 'blue' | 'green' | 'orange' | 'red' | 'purple' | 'neutral' | '#RRGGBB'."
            },
            "sizes": {
                "type": "array",
                "items": { "type": "string", "enum": ["small", "medium", "large"] },
                "default": ["small", "medium"],
                "description": "WidgetKit size families this widget is designed for."
            },
            "items": {
                "type": "array",
                "description": "Ordered content blocks rendered inside the widget body.",
                "items": { "$ref": "#/$defs/WidgetItem" }
            },
            "actions": {
                "type": "array",
                "maxItems": 4,
                "description": "Optional 1-tap interactive buttons (iOS 17+ WidgetKit + in-app).",
                "items": { "$ref": "#/$defs/WidgetAction" }
            },
            "open_target": {
                "type": "string",
                "description": "Optional deep link when tapping the widget body (e.g. 'app:triage-deck', 'display:disp-1')."
            },
            "refresh_secs": {
                "type": "integer",
                "minimum": 15,
                "description": "Suggested WidgetKit timeline refresh interval in seconds."
            },
            "notify": {
                "type": "string",
                "description": "Optional non-critical notification banner emitted when this widget is upserted."
            },
            "updated_at_ms": {
                "type": "integer",
                "readOnly": true,
                "description": "Server-assigned Unix timestamp in milliseconds."
            }
        },
        "$defs": {
            "Tone": {
                "type": "string",
                "enum": ["ok", "good", "green", "warn", "warning", "pending", "orange", "err", "error", "bad", "red", "info", "blue", "neutral"],
                "description": "Semantic color tone for deltas, badges, and status dots."
            },
            "WidgetItem": {
                "oneOf": [
                    {
                        "title": "stat",
                        "description": "Big hero metric with label and optional delta (alias: 'metric').",
                        "type": "object",
                        "required": ["kind", "label", "value"],
                        "properties": {
                            "kind": { "type": "string", "enum": ["stat", "metric"] },
                            "label": { "type": "string" },
                            "value": { "type": "string" },
                            "delta": { "type": "string" },
                            "tone": { "$ref": "#/$defs/Tone" }
                        }
                    },
                    {
                        "title": "row",
                        "description": "Key-value row with optional right-aligned value and badge (aliases: 'key_value', 'kv').",
                        "type": "object",
                        "required": ["kind", "label"],
                        "properties": {
                            "kind": { "type": "string", "enum": ["row", "key_value", "kv"] },
                            "label": { "type": "string" },
                            "value": { "type": "string" },
                            "badge": { "type": "string" },
                            "tone": { "$ref": "#/$defs/Tone" }
                        }
                    },
                    {
                        "title": "list",
                        "description": "Compact bullet list with optional section heading.",
                        "type": "object",
                        "required": ["kind", "items"],
                        "properties": {
                            "kind": { "type": "string", "const": "list" },
                            "heading": { "type": "string" },
                            "items": { "type": "array", "items": { "type": "string" } }
                        }
                    },
                    {
                        "title": "status",
                        "description": "Status dot + label + state + optional detail.",
                        "type": "object",
                        "required": ["kind", "label", "state"],
                        "properties": {
                            "kind": { "type": "string", "const": "status" },
                            "label": { "type": "string" },
                            "state": { "type": "string" },
                            "detail": { "type": "string" },
                            "tone": { "$ref": "#/$defs/Tone" }
                        }
                    },
                    {
                        "title": "progress",
                        "description": "Horizontal progress bar with value in 0.0..=1.0 and optional detail label.",
                        "type": "object",
                        "required": ["kind", "label", "value"],
                        "properties": {
                            "kind": { "type": "string", "const": "progress" },
                            "label": { "type": "string" },
                            "value": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "detail": { "type": "string" }
                        }
                    },
                    {
                        "title": "text",
                        "description": "Plain body text or muted status note.",
                        "type": "object",
                        "required": ["kind", "text"],
                        "properties": {
                            "kind": { "type": "string", "const": "text" },
                            "text": { "type": "string" },
                            "muted": { "type": "boolean" }
                        }
                    }
                ]
            },
            "WidgetAction": {
                "type": "object",
                "required": ["id", "label"],
                "description": "Interactive 1-tap button; provide at least one of 'ask', 'open', 'run', or 'payload'.",
                "properties": {
                    "id": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "label": { "type": "string", "minLength": 1, "maxLength": 24 },
                    "icon": { "type": "string", "description": "Optional SF Symbol name." },
                    "style": { "type": "string", "enum": ["primary", "secondary", "destructive"], "default": "secondary" },
                    "ask": { "type": "string", "description": "Prompt submitted to /ask when tapped." },
                    "open": { "type": "string", "description": "App, URL, or target to open on the server." },
                    "run": { "type": "string", "description": "Shell command to run on the server." },
                    "payload": { "description": "Arbitrary JSON payload forwarded with widget.action." }
                }
            }
        },
        "examples": {
            "small": {
                "title": "CI",
                "subtitle": "main",
                "icon": "checkmark.seal.fill",
                "accent": "green",
                "sizes": ["small"],
                "items": [
                    { "kind": "stat", "label": "Passing", "value": "52/52", "delta": "100%", "tone": "ok" },
                    { "kind": "status", "label": "Release", "state": "Live", "tone": "ok" }
                ],
                "actions": [
                    { "id": "rerun", "label": "Rerun", "icon": "arrow.clockwise", "style": "primary", "ask": "Rerun latest CI workflow" }
                ]
            },
            "medium": {
                "title": "Deploys",
                "subtitle": "prod",
                "icon": "bolt.fill",
                "accent": "blue",
                "sizes": ["medium"],
                "items": [
                    { "kind": "stat", "label": "Healthy", "value": "4/4", "delta": "+0", "tone": "ok" },
                    { "kind": "row", "label": "world.abhia.dev", "value": "18ms", "badge": "200", "tone": "ok" },
                    { "kind": "progress", "label": "Rollout", "value": 0.75, "detail": "3/4 regions" }
                ],
                "actions": [
                    { "id": "deploy", "label": "Deploy", "icon": "paperplane.fill", "style": "primary", "ask": "Deploy latest main to prod" },
                    { "id": "logs", "label": "Logs", "icon": "doc.text", "open": "https://world.abhia.dev" }
                ],
                "refresh_secs": 60
            },
            "large": {
                "title": "Agent Cockpit",
                "subtitle": "linux-box",
                "icon": "sparkles",
                "accent": "purple",
                "sizes": ["large"],
                "items": [
                    { "kind": "stat", "label": "Active Tasks", "value": "3", "delta": "2 green", "tone": "ok" },
                    { "kind": "status", "label": "Display :125", "state": "Agent", "detail": "Chrome CDP", "tone": "ok" },
                    { "kind": "progress", "label": "E2E Suite", "value": 0.85, "detail": "17/20" },
                    { "kind": "row", "label": "Queue", "value": "1 pending", "badge": "low", "tone": "info" },
                    { "kind": "list", "heading": "Recent", "items": ["v0.4.2 CLI slim-down", "APNs push verified", "Widget schema shipped"] },
                    { "kind": "text", "text": "All systems nominal. Tap an action to intervene.", "muted": true }
                ],
                "actions": [
                    { "id": "status", "label": "Status", "icon": "waveform.path.ecg", "style": "primary", "ask": "Summarize current agent status" },
                    { "id": "pause", "label": "Pause", "icon": "pause.fill", "style": "secondary", "ask": "Pause background agent tasks" },
                    { "id": "stop", "label": "Stop", "icon": "stop.fill", "style": "destructive", "ask": "Stop active virtual displays" }
                ],
                "open_target": "app:triage-deck",
                "refresh_secs": 30
            }
        }
    })
}

#[derive(Debug, Clone, Copy)]
struct SizeBudget {
    name: &'static str,
    max_items: usize,
    max_actions: usize,
    max_list_items: usize,
    max_title: usize,
    max_label: usize,
    max_value: usize,
    max_text: usize,
}

fn budget_for_size(size: WidgetSize) -> SizeBudget {
    match size {
        WidgetSize::Small => SizeBudget {
            name: "small",
            max_items: 3,
            max_actions: 2,
            max_list_items: 3,
            max_title: 24,
            max_label: 22,
            max_value: 16,
            max_text: 80,
        },
        WidgetSize::Medium => SizeBudget {
            name: "medium",
            max_items: 6,
            max_actions: 4,
            max_list_items: 4,
            max_title: 36,
            max_label: 36,
            max_value: 24,
            max_text: 160,
        },
        WidgetSize::Large => SizeBudget {
            name: "large",
            max_items: 8,
            max_actions: 4,
            max_list_items: 6,
            max_title: 40,
            max_label: 44,
            max_value: 28,
            max_text: 280,
        },
    }
}

fn is_valid_accent(accent: &str) -> bool {
    let a = accent.trim();
    if matches!(
        a.to_ascii_lowercase().as_str(),
        "blue" | "green" | "orange" | "red" | "purple" | "neutral"
    ) {
        return true;
    }
    a.len() == 7 && a.starts_with('#') && a[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validate a WidgetSpec against WidgetKit layout budgets and structural constraints.
/// Returns human- and agent-readable warnings (empty Vec means clean).
pub fn validate_widget_spec(spec: &WidgetSpec) -> Vec<String> {
    let mut warnings = Vec::new();

    if let Err(e) = validate_widget_id(&spec.id) {
        warnings.push(format!("invalid widget id: {e}"));
    }
    if spec.title.trim().is_empty() {
        warnings.push("title must not be empty".to_string());
    }
    if spec.sizes.is_empty() {
        warnings.push("sizes is empty; iOS defaults to [small, medium]".to_string());
    }
    if let Some(ref accent) = spec.accent {
        if !is_valid_accent(accent) {
            warnings.push(format!(
                "accent '{accent}' is not a standard token (blue|green|orange|red|purple|neutral|#RRGGBB)"
            ));
        }
    }
    if let Some(secs) = spec.refresh_secs {
        if secs < 15 {
            warnings.push(format!(
                "refresh_secs={secs} is below 15s; iOS WidgetKit throttles rapid reloads"
            ));
        }
    }
    if spec.items.is_empty() && spec.actions.is_empty() {
        warnings.push("widget has no items and no actions; card will render empty".to_string());
    }

    let sizes = if spec.sizes.is_empty() {
        default_sizes()
    } else {
        spec.sizes.clone()
    };
    let tightest = if sizes.contains(&WidgetSize::Small) {
        WidgetSize::Small
    } else if sizes.contains(&WidgetSize::Medium) {
        WidgetSize::Medium
    } else {
        WidgetSize::Large
    };
    let budget = budget_for_size(tightest);

    let title_len = spec.title.chars().count();
    if title_len > budget.max_title {
        warnings.push(format!(
            "title is {title_len} chars (recommended <= {} for {} widgets; will truncate)",
            budget.max_title, budget.name
        ));
    }
    if spec.items.len() > budget.max_items {
        warnings.push(format!(
            "widget has {} items, exceeding {} budget of {} (extra items will be clipped on iOS)",
            spec.items.len(),
            budget.name,
            budget.max_items
        ));
    }
    if spec.actions.len() > budget.max_actions {
        warnings.push(format!(
            "widget has {} actions, exceeding {} budget of {} (extra actions will be hidden on iOS)",
            spec.actions.len(),
            budget.name,
            budget.max_actions
        ));
    }

    for (idx, item) in spec.items.iter().enumerate() {
        match item {
            WidgetItem::Stat { label, value, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (stat): label is empty"));
                } else if label.chars().count() > budget.max_label {
                    warnings.push(format!(
                        "items[{idx}] (stat): label '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(label, 20),
                        label.chars().count(),
                        budget.max_label,
                        budget.name
                    ));
                }
                if value.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (stat): value is empty"));
                } else if value.chars().count() > budget.max_value {
                    warnings.push(format!(
                        "items[{idx}] (stat): value '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(value, 16),
                        value.chars().count(),
                        budget.max_value,
                        budget.name
                    ));
                }
            }
            WidgetItem::Row { label, value, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (row): label is empty"));
                } else if label.chars().count() > budget.max_label {
                    warnings.push(format!(
                        "items[{idx}] (row): label '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(label, 20),
                        label.chars().count(),
                        budget.max_label,
                        budget.name
                    ));
                }
                if let Some(v) = value {
                    if v.chars().count() > budget.max_value {
                        warnings.push(format!(
                            "items[{idx}] (row): value '{}' is {} chars (recommended <= {} for {})",
                            truncate_str(v, 16),
                            v.chars().count(),
                            budget.max_value,
                            budget.name
                        ));
                    }
                }
            }
            WidgetItem::List { items, .. } => {
                if items.is_empty() {
                    warnings.push(format!("items[{idx}] (list): items array is empty"));
                } else if items.len() > budget.max_list_items {
                    warnings.push(format!(
                        "items[{idx}] (list): has {} entries, exceeding {} limit of {} (rest clipped)",
                        items.len(),
                        budget.name,
                        budget.max_list_items
                    ));
                }
            }
            WidgetItem::Status { label, state, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (status): label is empty"));
                } else if label.chars().count() > budget.max_label {
                    warnings.push(format!(
                        "items[{idx}] (status): label '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(label, 20),
                        label.chars().count(),
                        budget.max_label,
                        budget.name
                    ));
                }
                if state.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (status): state is empty"));
                }
            }
            WidgetItem::Progress { label, value, .. } => {
                if label.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (progress): label is empty"));
                }
                if !value.is_finite() || *value < 0.0 || *value > 1.0 {
                    warnings.push(format!(
                        "items[{idx}] (progress): value {value} is outside 0.0..=1.0 (will be clamped)"
                    ));
                }
            }
            WidgetItem::Text { text, .. } => {
                if text.trim().is_empty() {
                    warnings.push(format!("items[{idx}] (text): text is empty"));
                } else if text.chars().count() > budget.max_text {
                    warnings.push(format!(
                        "items[{idx}] (text): text is {} chars (recommended <= {} for {})",
                        text.chars().count(),
                        budget.max_text,
                        budget.name
                    ));
                }
            }
        }
    }

    let mut seen_action_ids = std::collections::HashSet::new();
    for (idx, act) in spec.actions.iter().enumerate() {
        let aid = act.id.trim();
        if aid.is_empty() {
            warnings.push(format!("actions[{idx}]: id must not be empty"));
        } else if !seen_action_ids.insert(aid.to_string()) {
            warnings.push(format!("actions[{idx}]: duplicate action id '{aid}'"));
        }
        if act.label.trim().is_empty() {
            warnings.push(format!("actions[{idx}] ('{aid}'): label must not be empty"));
        } else if act.label.chars().count() > 24 {
            warnings.push(format!(
                "actions[{idx}] ('{aid}'): label is {} chars (recommended <= 24)",
                act.label.chars().count()
            ));
        }
        if let Some(ref style) = act.style {
            if !matches!(
                style.trim().to_ascii_lowercase().as_str(),
                "primary" | "secondary" | "destructive"
            ) {
                warnings.push(format!(
                    "actions[{idx}] ('{aid}'): unknown style '{style}' (expected primary|secondary|destructive)"
                ));
            }
        }
        if act.ask.is_none() && act.open.is_none() && act.run.is_none() && act.payload.is_none() {
            warnings.push(format!(
                "actions[{idx}] ('{aid}'): has no ask/open/run/payload handler"
            ));
        }
    }

    warnings
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn pad_box_line(content: &str, inner_width: usize) -> String {
    let clipped = truncate_str(content, inner_width);
    let len = clipped.chars().count();
    let pad = inner_width.saturating_sub(len);
    format!("│ {clipped}{} │", " ".repeat(pad))
}

fn render_progress_bar(value: f32, width: usize) -> String {
    let clamped = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((clamped * width as f32).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

/// Render a crisp ASCII box preview of how a widget will appear on iOS (small/medium/large),
/// including any budget/validation warnings below the card.
pub fn render_widget_ascii_preview(spec: &WidgetSpec) -> String {
    let preview_size = spec
        .sizes
        .first()
        .copied()
        .unwrap_or(WidgetSize::Medium);
    let budget = budget_for_size(preview_size);
    let inner_width: usize = match preview_size {
        WidgetSize::Small => 26,
        WidgetSize::Medium => 46,
        WidgetSize::Large => 46,
    };

    let mut lines: Vec<String> = Vec::new();
    let size_badge = match preview_size {
        WidgetSize::Small => "SMALL 2U",
        WidgetSize::Medium => "MEDIUM 4U",
        WidgetSize::Large => "LARGE 6U",
    };

    let top_label = format!(" {} ({}) ", spec.id, size_badge);
    let top_label_len = top_label.chars().count();
    let border_total = inner_width + 2;
    let top_line = if top_label_len < border_total {
        let rem = border_total - top_label_len;
        format!("╭{}{}╮", top_label, "─".repeat(rem))
    } else {
        format!("╭{}╮", "─".repeat(border_total))
    };
    lines.push(top_line);

    let mut header = String::new();
    if let Some(ref icon) = spec.icon {
        header.push_str(&format!("[{}] ", truncate_str(icon, 8)));
    }
    header.push_str(&spec.title);
    if let Some(ref sub) = spec.subtitle {
        header.push_str(&format!(" · {sub}"));
    }
    lines.push(pad_box_line(&header, inner_width));
    lines.push(format!("├{}┤", "─".repeat(border_total)));

    if spec.items.is_empty() {
        lines.push(pad_box_line("(no items)", inner_width));
    } else {
        for item in spec.items.iter().take(budget.max_items) {
            match item {
                WidgetItem::Stat {
                    label,
                    value,
                    delta,
                    ..
                } => {
                    let mut s = format!("{value}  {label}");
                    if let Some(d) = delta {
                        s.push_str(&format!(" ({d})"));
                    }
                    lines.push(pad_box_line(&s, inner_width));
                }
                WidgetItem::Row {
                    label,
                    value,
                    badge,
                    ..
                } => {
                    let mut right = String::new();
                    if let Some(v) = value {
                        right.push_str(v);
                    }
                    if let Some(b) = badge {
                        if !right.is_empty() {
                            right.push(' ');
                        }
                        right.push_str(&format!("[{b}]"));
                    }
                    let line = if right.is_empty() {
                        label.clone()
                    } else {
                        let avail_label = inner_width.saturating_sub(right.chars().count() + 1);
                        let l = truncate_str(label, avail_label);
                        let gap = inner_width
                            .saturating_sub(l.chars().count() + right.chars().count())
                            .max(1);
                        format!("{l}{}{right}", " ".repeat(gap))
                    };
                    lines.push(pad_box_line(&line, inner_width));
                }
                WidgetItem::List { heading, items } => {
                    if let Some(h) = heading {
                        lines.push(pad_box_line(&h.to_ascii_uppercase(), inner_width));
                    }
                    for entry in items.iter().take(budget.max_list_items) {
                        lines.push(pad_box_line(&format!("• {entry}"), inner_width));
                    }
                    if items.len() > budget.max_list_items {
                        lines.push(pad_box_line(
                            &format!("… +{} more clipped", items.len() - budget.max_list_items),
                            inner_width,
                        ));
                    }
                }
                WidgetItem::Status {
                    label,
                    state,
                    detail,
                    ..
                } => {
                    let mut right = state.clone();
                    if let Some(d) = detail {
                        if preview_size != WidgetSize::Small {
                            right.push_str(&format!(" · {d}"));
                        }
                    }
                    let left = format!("● {label}");
                    let avail_left = inner_width.saturating_sub(right.chars().count() + 1);
                    let l = truncate_str(&left, avail_left);
                    let gap = inner_width
                        .saturating_sub(l.chars().count() + right.chars().count())
                        .max(1);
                    lines.push(pad_box_line(&format!("{l}{}{right}", " ".repeat(gap)), inner_width));
                }
                WidgetItem::Progress {
                    label,
                    value,
                    detail,
                } => {
                    let pct = detail
                        .clone()
                        .unwrap_or_else(|| format!("{}%", (value.clamp(0.0, 1.0) * 100.0).round() as u32));
                    let avail_l = inner_width.saturating_sub(pct.chars().count() + 1);
                    let l = truncate_str(label, avail_l);
                    let gap = inner_width
                        .saturating_sub(l.chars().count() + pct.chars().count())
                        .max(1);
                    lines.push(pad_box_line(&format!("{l}{}{pct}", " ".repeat(gap)), inner_width));
                    lines.push(pad_box_line(&render_progress_bar(*value, inner_width), inner_width));
                }
                WidgetItem::Text { text, .. } => {
                    lines.push(pad_box_line(text, inner_width));
                }
            }
        }
        if spec.items.len() > budget.max_items {
            lines.push(pad_box_line(
                &format!("… +{} clipped ({})", spec.items.len() - budget.max_items, budget.name),
                inner_width,
            ));
        }
    }

    if !spec.actions.is_empty() {
        lines.push(format!("├{}┤", "─".repeat(border_total)));
        let bar: String = spec
            .actions
            .iter()
            .take(budget.max_actions)
            .map(|a| format!("[ {} ]", a.label))
            .collect::<Vec<_>>()
            .join(" ");
        lines.push(pad_box_line(&bar, inner_width));
    }

    lines.push(format!("╰{}╯", "─".repeat(border_total)));

    let warnings = validate_widget_spec(spec);
    if !warnings.is_empty() {
        lines.push(format!("Warnings ({}):", warnings.len()));
        for w in warnings {
            lines.push(format!("  ! {w}"));
        }
    }

    lines.join("\n")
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

    #[test]
    fn widget_schema_is_complete_and_examples_validate() {
        let schema = widget_schema_json();
        assert_eq!(schema["title"], "World WidgetSpec");

        for size in ["small", "medium", "large"] {
            assert!(
                schema["size_budgets"][size].is_object(),
                "missing size budget for {size}"
            );
            let ex = &schema["examples"][size];
            assert!(ex.is_object(), "missing example for {size}");

            let req: UpsertWidgetRequest =
                serde_json::from_value(ex.clone()).expect("example should deserialize");
            let spec = WidgetSpec {
                id: format!("example-{size}"),
                title: req.title,
                subtitle: req.subtitle,
                icon: req.icon,
                accent: req.accent,
                sizes: req.sizes.unwrap_or_else(default_sizes),
                items: req.items,
                actions: req.actions,
                open_target: req.open_target,
                refresh_secs: req.refresh_secs,
                notify: req.notify,
                updated_at_ms: 0,
            };
            let warnings = validate_widget_spec(&spec);
            assert!(
                warnings.is_empty(),
                "example '{size}' should have 0 warnings, got: {warnings:?}"
            );
        }

        let kinds: Vec<&str> = schema["$defs"]["WidgetItem"]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["title"].as_str())
            .collect();
        assert_eq!(kinds, vec!["stat", "row", "list", "status", "progress", "text"]);
    }

    #[test]
    fn validate_widget_spec_catches_budget_and_field_errors() {
        let bad = WidgetSpec {
            id: "bad-widget".into(),
            title: "This title is way too long for a small iOS widget card".into(),
            subtitle: None,
            icon: None,
            accent: Some("neon-pink".into()),
            sizes: vec![WidgetSize::Small],
            items: vec![
                WidgetItem::Stat {
                    label: "A".into(),
                    value: "1".into(),
                    delta: None,
                    tone: None,
                },
                WidgetItem::Progress {
                    label: "Build".into(),
                    value: 1.5,
                    detail: None,
                },
                WidgetItem::List {
                    heading: None,
                    items: vec!["1".into(), "2".into(), "3".into(), "4".into()],
                },
                WidgetItem::Text {
                    text: "overflow fourth item".into(),
                    muted: None,
                },
            ],
            actions: vec![
                WidgetAction {
                    id: "".into(),
                    label: "Empty ID".into(),
                    icon: None,
                    style: Some("weird".into()),
                    ask: None,
                    open: None,
                    run: None,
                    payload: None,
                },
                WidgetAction {
                    id: "dup".into(),
                    label: "One".into(),
                    icon: None,
                    style: None,
                    ask: Some("hi".into()),
                    open: None,
                    run: None,
                    payload: None,
                },
                WidgetAction {
                    id: "dup".into(),
                    label: "Two".into(),
                    icon: None,
                    style: None,
                    ask: Some("hi".into()),
                    open: None,
                    run: None,
                    payload: None,
                },
            ],
            open_target: None,
            refresh_secs: Some(5),
            notify: None,
            updated_at_ms: 0,
        };

        let warnings = validate_widget_spec(&bad);
        assert!(warnings.iter().any(|w| w.contains("accent")));
        assert!(warnings.iter().any(|w| w.contains("refresh_secs")));
        assert!(warnings.iter().any(|w| w.contains("title is")));
        assert!(warnings.iter().any(|w| w.contains("exceeding small budget of 3")));
        assert!(warnings.iter().any(|w| w.contains("exceeding small budget of 2")));
        assert!(warnings.iter().any(|w| w.contains("outside 0.0..=1.0")));
        assert!(warnings.iter().any(|w| w.contains("exceeding small limit of 3")));
        assert!(warnings.iter().any(|w| w.contains("id must not be empty")));
        assert!(warnings.iter().any(|w| w.contains("duplicate action id 'dup'")));
        assert!(warnings.iter().any(|w| w.contains("unknown style")));
        assert!(warnings.iter().any(|w| w.contains("no ask/open/run/payload")));
    }

    #[test]
    fn render_widget_ascii_preview_renders_box_and_warnings() {
        let spec = WidgetSpec {
            id: "deploy-box".into(),
            title: "Deploys".into(),
            subtitle: Some("prod".into()),
            icon: Some("bolt.fill".into()),
            accent: Some("green".into()),
            sizes: vec![WidgetSize::Medium],
            items: vec![
                WidgetItem::Stat {
                    label: "Healthy".into(),
                    value: "4/4".into(),
                    delta: Some("100%".into()),
                    tone: Some("ok".into()),
                },
                WidgetItem::Progress {
                    label: "Rollout".into(),
                    value: 0.5,
                    detail: Some("2/4".into()),
                },
                WidgetItem::Status {
                    label: "Worker".into(),
                    state: "Live".into(),
                    detail: Some("us-west".into()),
                    tone: Some("ok".into()),
                },
            ],
            actions: vec![WidgetAction {
                id: "redeploy".into(),
                label: "Redeploy".into(),
                icon: None,
                style: Some("primary".into()),
                ask: Some("Redeploy prod".into()),
                open: None,
                run: None,
                payload: None,
            }],
            open_target: None,
            refresh_secs: Some(60),
            notify: None,
            updated_at_ms: 0,
        };

        let preview = render_widget_ascii_preview(&spec);
        assert!(preview.contains("deploy-box (MEDIUM 4U)"));
        assert!(preview.contains("Deploys · prod"));
        assert!(preview.contains("4/4  Healthy (100%)"));
        assert!(preview.contains("█"));
        assert!(preview.contains("[ Redeploy ]"));
        assert!(!preview.contains("Warnings"));

        let mut overflow = spec.clone();
        overflow.sizes = vec![WidgetSize::Small];
        overflow.items.push(WidgetItem::Text {
            text: "extra".into(),
            muted: None,
        });
        let preview_warn = render_widget_ascii_preview(&overflow);
        assert!(preview_warn.contains("SMALL 2U"));
        assert!(preview_warn.contains("Warnings ("));
        assert!(preview_warn.contains("+1 clipped (small)"));
    }

    #[test]
    fn notification_dedupe_key_replaces_in_place_and_reports_warning() {
        let _g = ENV_LOCK.lock().unwrap();
        let tmp = std::env::temp_dir().join(format!(
            "world-notify-dedupe-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        unsafe {
            std::env::set_var("WORLD_HOME", &tmp);
        }

        let out1 = push_notification_outcome(NotifyRequest {
            title: "Build".into(),
            body: "Step 1/3".into(),
            source: Some("ci".into()),
            widget_id: None,
            target: None,
            silent: false,
            dedupe_key: Some("ci-run-42".into()),
        })
        .unwrap();
        assert!(!out1.replaced);
        assert_eq!(out1.notification.dedupe_key.as_deref(), Some("ci-run-42"));
        assert_eq!(out1.delivery.apns_attempted, 0);
        assert!(
            out1.delivery
                .warning
                .as_deref()
                .unwrap_or("")
                .contains("no paired mobile devices registered for push")
        );

        let _other = push_notification_outcome(CreateNotificationRequest {
            title: "Other".into(),
            body: "Unrelated".into(),
            ..Default::default()
        })
        .unwrap();

        let out2 = push_notification_outcome(NotifyRequest {
            title: "Build".into(),
            body: "Step 3/3 passed".into(),
            source: Some("ci".into()),
            widget_id: None,
            target: None,
            silent: false,
            dedupe_key: Some("ci-run-42".into()),
        })
        .unwrap();
        assert!(out2.replaced);

        let all = list_notifications(None, 50).unwrap();
        assert_eq!(all.len(), 2, "expected 2 notifications after dedupe, got {all:?}");
        let ci_rec = all
            .iter()
            .find(|r| r.dedupe_key.as_deref() == Some("ci-run-42"))
            .expect("deduped record should exist");
        assert_eq!(ci_rec.body, "Step 3/3 passed");

        let _ = std::fs::remove_dir_all(&tmp);
        unsafe {
            std::env::remove_var("WORLD_HOME");
        }
    }
}
