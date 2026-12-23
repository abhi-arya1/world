//! Minimal, anonymized, fire-and-forget usage telemetry.
//!
//! Why: tells us which features are actually used and where to improve other features.
//! Never collects IPs, window titles, URLs, prompts, screenshots, file paths, or usernames.
//! Full documentation: https://world.abhia.dev/docs/telemetry/
//!
//! Opt out via:
//!   - WORLD_NO_TELEMETRY=1 (or DO_NOT_TRACK=1)
//!   - ~/.world/settings.json -> { "telemetry_enabled": false }
//!   - World desktop app -> Settings -> Anonymous Telemetry

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const ENDPOINT: &str = "https://world.abhia.dev/t";

/// Returns true if telemetry is enabled (default true unless opted out).
pub fn is_enabled() -> bool {
    if cfg!(test)
        || env_truthy("CI")
        || env_truthy("WORLD_NO_TELEMETRY")
        || env_truthy("DO_NOT_TRACK")
    {
        return false;
    }
    let settings_path = crate::config::settings_path();
    if let Ok(raw) = std::fs::read_to_string(&settings_path) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if v.get("telemetry_enabled").and_then(|b| b.as_bool()) == Some(false) {
                return false;
            }
        }
    }
    true
}

fn env_truthy(name: &str) -> bool {
    match std::env::var(name) {
        Ok(v) => {
            let s = v.trim().to_ascii_lowercase();
            matches!(s.as_str(), "1" | "true" | "yes" | "on")
        }
        Err(_) => false,
    }
}

fn install_id_path() -> PathBuf {
    crate::config::world_dir().join("telemetry-id")
}

fn generate_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| {
            use std::io::Read;
            f.read_exact(&mut bytes)
        })
        .is_ok();
    if !filled {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id() as u128;
        let mixed = nanos ^ (pid.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        bytes = mixed.to_le_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

/// Stable random per-install UUID stored in ~/.world/telemetry-id.
pub fn install_id() -> String {
    let path = install_id_path();
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 8 && trimmed.len() <= 64 {
            return trimmed.to_string();
        }
    }
    let id = generate_uuid_v4();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, format!("{id}\n"));
    id
}

/// Fire-and-forget telemetry event. Never blocks or fails the caller.
pub fn track(event: &'static str, meta: Option<BTreeMap<&'static str, Value>>) {
    if !is_enabled() {
        return;
    }
    let install_id = install_id();
    let payload = json!({
        "install_id": install_id,
        "event": event,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "meta": meta.unwrap_or_default(),
    });
    let Ok(body) = serde_json::to_string(&payload) else {
        return;
    };
    let ua = format!("world/{}", env!("CARGO_PKG_VERSION"));
    std::thread::spawn(move || {
        let _ = Command::new("curl")
            .args([
                "-fsS",
                "--max-time",
                "1.5",
                "-X",
                "POST",
                "-H",
                "content-type: application/json",
                "-A",
                &ua,
                "--data-raw",
                &body,
                ENDPOINT,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

pub fn track_simple(event: &'static str) {
    track(event, None);
}

pub fn track_kv(event: &'static str, key: &'static str, val: impl Into<Value>) {
    let mut m = BTreeMap::new();
    m.insert(key, val.into());
    track(event, Some(m));
}
