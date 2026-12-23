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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_secret: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_secret: Option<String>,
}

/// Sanitize a per-device push secret: trim whitespace, strip control chars (CR/LF/NUL),
/// and clamp to 256 chars. Returns None if empty.
pub(crate) fn sanitize_push_secret(raw: Option<String>) -> Option<String> {
    raw.map(|s| {
        s.trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(256)
            .collect::<String>()
    })
    .filter(|s| !s.is_empty())
}

/// Escape a value for curl's `-K -` config file format (double-quoted string).
fn curl_config_quote(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Build a curl `-K -` stdin payload so headers (including `X-World-Push-Secret`)
/// and the JSON request body are passed exclusively via stdin and never appear in argv.
pub(crate) fn build_curl_stdin_config(
    extra_headers: &[(&str, &str)],
    json_body: &str,
) -> String {
    let mut cfg = String::with_capacity(json_body.len() + 128);
    cfg.push_str("header = ");
    cfg.push_str(&curl_config_quote("Content-Type: application/json"));
    cfg.push('\n');
    for (name, value) in extra_headers {
        cfg.push_str("header = ");
        cfg.push_str(&curl_config_quote(&format!("{name}: {value}")));
        cfg.push('\n');
    }
    cfg.push_str("data-binary = ");
    cfg.push_str(&curl_config_quote(json_body));
    cfg.push('\n');
    cfg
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
    let existing_secret = devices
        .iter()
        .find(|d| d.token == token)
        .and_then(|d| d.push_secret.clone());
    devices.retain(|d| d.token != token);
    let push_secret = sanitize_push_secret(req.push_secret).or(existing_secret);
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
        push_secret,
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
        let push_secret = dev.push_secret.clone();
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
        let mut extra_headers: Vec<(&str, &str)> = Vec::new();
        if let Some(ref collapse) = safe_collapse {
            extra_headers.push(("apns-collapse-id", collapse.as_str()));
        }
        if let Some(ref secret) = push_secret {
            extra_headers.push(("X-World-Push-Secret", secret.as_str()));
        }
        let stdin_cfg = build_curl_stdin_config(&extra_headers, &body_str);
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
            "-K",
            "-",
            &relay,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

        let output_res = cmd.spawn().and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(stdin_cfg.as_bytes());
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
    use super::{
        PushDevice, RegisterPushDeviceRequest, build_curl_stdin_config, format_push_device_label,
        list_push_devices, register_push_device, sanitize_collapse_id, sanitize_push_secret,
    };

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

    #[test]
    fn push_secret_sanitizes_and_clamps() {
        assert_eq!(sanitize_push_secret(None), None);
        assert_eq!(sanitize_push_secret(Some("   \r\n ".into())), None);
        assert_eq!(
            sanitize_push_secret(Some("  sec_abc\r\n123  ".into())).as_deref(),
            Some("sec_abc123")
        );
        let long = "s".repeat(400);
        assert_eq!(sanitize_push_secret(Some(long)).unwrap().len(), 256);
    }

    #[test]
    fn push_device_serialization_and_reregister_preserves_secret() {
        let _guard = crate::config::TEST_ENV_LOCK.lock().unwrap();
        let tmp_home = std::env::temp_dir().join(format!("world-push-test-{}", super::now_ms()));
        let _ = std::fs::remove_dir_all(&tmp_home);
        unsafe { std::env::set_var("WORLD_HOME", &tmp_home) };

        let token = "ab".repeat(32);
        let first = register_push_device(RegisterPushDeviceRequest {
            token: token.clone(),
            platform: Some("ios".into()),
            sandbox: true,
            device_name: Some("Abhi iPhone".into()),
            push_secret: Some("  sec_secret_token_value_1234  ".into()),
        })
        .unwrap();
        assert_eq!(
            first.push_secret.as_deref(),
            Some("sec_secret_token_value_1234")
        );

        let serialized = serde_json::to_string(&first).unwrap();
        assert!(serialized.contains("\"push_secret\":\"sec_secret_token_value_1234\""));
        let roundtrip: PushDevice = serde_json::from_str(&serialized).unwrap();
        assert_eq!(roundtrip.push_secret, first.push_secret);

        // Re-registering without push_secret (e.g. older client) preserves existing secret.
        let second = register_push_device(RegisterPushDeviceRequest {
            token: token.clone(),
            platform: Some("ios".into()),
            sandbox: false,
            device_name: Some("Abhi iPhone 17".into()),
            push_secret: None,
        })
        .unwrap();
        assert_eq!(
            second.push_secret.as_deref(),
            Some("sec_secret_token_value_1234")
        );
        assert!(!second.sandbox);

        // Explicit new secret replaces the stored one.
        let third = register_push_device(RegisterPushDeviceRequest {
            token: token.clone(),
            platform: Some("ios".into()),
            sandbox: false,
            device_name: Some("Abhi iPhone 17".into()),
            push_secret: Some("sec_rotated_9999".into()),
        })
        .unwrap();
        assert_eq!(third.push_secret.as_deref(), Some("sec_rotated_9999"));
        assert_eq!(list_push_devices().unwrap().len(), 1);

        // Legacy PushDevice without push_secret omits field on serialization.
        let no_secret = PushDevice {
            token: "cd".repeat(32),
            platform: "ios".into(),
            sandbox: false,
            device_name: None,
            push_secret: None,
            updated_at_ms: 1,
        };
        assert!(!serde_json::to_string(&no_secret).unwrap().contains("push_secret"));

        unsafe { std::env::remove_var("WORLD_HOME") };
        let _ = std::fs::remove_dir_all(&tmp_home);
    }

    #[test]
    fn format_push_device_label_redacts_secret_and_full_token() {
        let secret = "sec_never_leak_this_in_labels_987654321";
        let dev = PushDevice {
            token: "0123456789abcdef0123456789abcdef".into(),
            platform: "ios".into(),
            sandbox: true,
            device_name: Some("Abhi iPhone".into()),
            push_secret: Some(secret.into()),
            updated_at_ms: 1,
        };
        let label = format_push_device_label(dev);
        assert_eq!(label, "Abhi iPhone (01234567…, sandbox)");
        assert!(!label.contains(secret));
        assert!(!label.contains("89abcdef"));
    }

    #[test]
    fn curl_stdin_config_carries_secret_header_and_escapes_body() {
        let body = serde_json::json!({"title": "hi \"world\"", "token": "aaaa"}).to_string();
        let cfg = build_curl_stdin_config(
            &[("X-World-Push-Secret", "sec_stdin_only_12345")],
            &body,
        );
        assert!(cfg.contains("header = \"Content-Type: application/json\"\n"));
        assert!(cfg.contains("header = \"X-World-Push-Secret: sec_stdin_only_12345\"\n"));
        assert!(cfg.contains(
            r#"data-binary = "{\"title\":\"hi \\\"world\\\"\",\"token\":\"aaaa\"}""#
        ));
    }
}
