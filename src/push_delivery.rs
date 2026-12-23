//! APNs push device registry, stateless relay delivery, and native desktop notifications.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::config;
use crate::widgets::{ApnsDeliveryOutcome, NotificationRecord};

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn format_push_device_label(dev: PushDevice) -> String {
    let prefix = if dev.token.len() >= 8 {
        &dev.token[..8]
    } else {
        dev.token.as_str()
    };
    let name = dev.device_name.unwrap_or_else(|| dev.platform.clone());
    if dev.sandbox {
        format!("{name} ({prefix}…, sandbox)")
    } else {
        format!("{name} ({prefix}…)")
    }
}

/// Sanitize a collapse/dedupe key to safe APNs header characters: [A-Za-z0-9._-]{1,64}.
pub(crate) fn sanitize_collapse_id(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(64)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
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
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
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

pub(crate) fn push_relay_url() -> String {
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
/// Uses a short 5s timeout per device, passes the JSON body via stdin (never argv),
/// and returns actual delivery/failure/pruning counts.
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
        let safe_collapse = rec.dedupe_key.as_deref().and_then(sanitize_collapse_id);
        if let Some(ref collapse) = safe_collapse {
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
        if let Some(ref collapse) = safe_collapse {
            cmd.args(["-H", &format!("apns-collapse-id: {collapse}")]);
        }
        cmd.args(["--data-binary", "@-", &relay])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        let output_res = cmd.spawn().and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(body_str.as_bytes());
            }
            child.wait_with_output()
        });
        match output_res {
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

#[cfg(test)]
mod tests {
    use super::sanitize_collapse_id;

    #[test]
    fn collapse_id_strips_crlf_and_bounds_length() {
        assert_eq!(
            sanitize_collapse_id("deploy-42\r\nX-Injected: bad").as_deref(),
            Some("deploy-42X-Injectedbad")
        );
        assert_eq!(sanitize_collapse_id("   \r\n  "), None);
        let long = "a".repeat(100);
        assert_eq!(sanitize_collapse_id(&long).unwrap().len(), 64);
    }
}
