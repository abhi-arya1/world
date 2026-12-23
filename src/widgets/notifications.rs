use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::config;
use super::{
    PushDevice, deliver_apns_push, deliver_desktop_notification, list_push_devices, now_ms,
};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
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
            webhook_url: r.webhook_url,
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
    let webhook_url = match req.webhook_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => Some(crate::apps::validate_webhook_url(u)?),
        None => None,
    };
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
        webhook_url,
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

