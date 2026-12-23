//! Virtual Agent Displays (`world displays`) — isolated off-screen displays
//! where agents work without touching the user's real monitor or cursor, with
//! live frame streaming and 1-click Human Takeover / Hand Back.
//!
//! - **Linux**: spawns an isolated `Xvfb` on a free display (`:90`..`:149`) and
//!   attaches World's pure-Rust `x11rb` `Platform` driver directly to it.
//! - **macOS**: uses CoreGraphics' private `CGVirtualDisplay` ObjC runtime API
//!   (`CGVirtualDisplayDescriptor`, `CGVirtualDisplayMode`, `CGVirtualDisplaySettings`,
//!   `CGVirtualDisplay`) via dynamic `objc_msgSend` lookup so no private headers
//!   or drivers are needed. Retains the `CGVirtualDisplay` object for the lifetime
//!   of the display and captures / targets that display's `CGDirectDisplayID`.

mod driver;
pub(crate) mod egress_proxy;
#[cfg(target_os = "linux")]
mod linux_xvfb;
#[cfg(target_os = "macos")]
mod macos_vd;
mod manager;

use driver::DisplayDriver;
#[cfg(target_os = "macos")]
use macos_vd as macos_virtual;
pub use manager::DisplayManager;

use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use std::process::Child;
#[cfg(unix)]
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayControl {
    Agent,
    Human,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub backend: String,
    pub display_ref: String,
    pub width: u32,
    pub height: u32,
    pub control: DisplayControl,
    pub created_at_ms: u64,
    pub last_activity_ms: u64,
    pub last_action: Option<String>,
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cg_display_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_y: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdp_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress_proxy_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ttl_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "crate::display_policy::DisplayPolicy::is_empty")]
    pub policy: crate::display_policy::DisplayPolicy,
}

/// Default idle timeout for agent-created displays (30 minutes) unless overridden by
/// `WORLD_DISPLAY_DEFAULT_IDLE_TTL_SECS` or explicit `idle_ttl_secs: Some(0)`.
pub const DEFAULT_IDLE_TTL_SECS: u64 = 1800;

/// Resolve default idle TTL from `WORLD_DISPLAY_DEFAULT_IDLE_TTL_SECS` (0 disables default idle TTL).
pub fn default_idle_ttl_secs() -> Option<u64> {
    match std::env::var("WORLD_DISPLAY_DEFAULT_IDLE_TTL_SECS") {
        Ok(raw) => match raw.trim().parse::<u64>() {
            Ok(0) => None,
            Ok(v) => Some(v),
            Err(_) => Some(DEFAULT_IDLE_TTL_SECS),
        },
        Err(_) => Some(DEFAULT_IDLE_TTL_SECS),
    }
}

/// Compute the effective expiration timestamp (Unix ms) from creation time, last activity time,
/// optional max lifetime `ttl_secs`, and optional idle timeout `idle_ttl_secs`.
pub fn compute_expires_at_ms(
    created_at_ms: u64,
    last_activity_ms: u64,
    ttl_secs: Option<u64>,
    idle_ttl_secs: Option<u64>,
) -> Option<u64> {
    let abs_exp = ttl_secs
        .filter(|&s| s > 0)
        .map(|s| created_at_ms.saturating_add(s.saturating_mul(1000)));
    let idle_exp = idle_ttl_secs
        .filter(|&s| s > 0)
        .map(|s| last_activity_ms.saturating_add(s.saturating_mul(1000)));
    match (abs_exp, idle_exp) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Parse a human duration string like `30m`, `2h`, `900s`, `3600`, or `0` (disabled).
pub fn parse_duration_secs(raw: &str) -> anyhow::Result<u64> {
    let s = raw.trim().to_ascii_lowercase();
    anyhow::ensure!(!s.is_empty(), "duration cannot be empty");
    if s == "0" || s == "none" || s == "off" {
        return Ok(0);
    }
    let (num_str, mult) = if let Some(n) = s.strip_suffix("ms") {
        let ms: u64 = n.trim().parse().map_err(|_| anyhow::anyhow!("invalid duration '{raw}'"))?;
        return Ok(ms / 1000);
    } else if let Some(n) = s.strip_suffix('s') {
        (n, 1u64)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 60u64)
    } else if let Some(n) = s.strip_suffix('h') {
        (n, 3600u64)
    } else if let Some(n) = s.strip_suffix('d') {
        (n, 86400u64)
    } else {
        (s.as_str(), 1u64)
    };
    let val: u64 = num_str
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid duration '{raw}' (expected e.g. 30m, 2h, 900s, 0)"))?;
    Ok(val.saturating_mul(mult))
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CreateDisplayRequest {
    pub name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(default)]
    pub allow_domains: Vec<String>,
    #[serde(default)]
    pub approve_actions: Vec<String>,
    #[serde(default)]
    pub redact_secrets: bool,
    /// Optional max lifetime in seconds (`Some(0)` = no max TTL).
    #[serde(default)]
    pub ttl_secs: Option<u64>,
    /// Optional idle timeout in seconds (`Some(0)` = disable idle TTL; `None` = default 1800s).
    #[serde(default)]
    pub idle_ttl_secs: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DisplayOpenRequest {
    pub target: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DisplayInputRequest {
    pub op: String,
    #[serde(default)]
    pub human: bool,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub dx: Option<i32>,
    pub dy: Option<i32>,
    pub text: Option<String>,
    pub key: Option<String>,
    pub button: Option<String>,
    #[serde(default)]
    pub modifiers: Vec<String>,
}

struct DisplayInstance {
    info: DisplayInfo,
    #[cfg(target_os = "linux")]
    xvfb: Option<Child>,
    #[cfg(target_os = "linux")]
    wm: Option<Child>,
    #[cfg(target_os = "linux")]
    chrome_profile_dir: std::path::PathBuf,
    #[cfg(target_os = "linux")]
    driver: crate::platform::Platform,
    #[cfg(target_os = "macos")]
    mac_virtual: macos_virtual::VirtualDisplayHandle,
    #[cfg(target_os = "macos")]
    driver: crate::platform::Platform,
    #[cfg(target_os = "macos")]
    chrome_window_ids: Vec<i64>,
    egress_proxy: Option<egress_proxy::EgressProxyHandle>,
    spawned_pids: Vec<u32>,
}

impl Drop for DisplayInstance {
    fn drop(&mut self) {
        self.egress_proxy.take();
        #[cfg(unix)]
        for pid in &self.spawned_pids {
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(target_os = "linux")]
        if let Some(mut wm) = self.wm.take() {
            let _ = wm.kill();
            let _ = wm.wait();
        }
        #[cfg(target_os = "linux")]
        if let Some(mut child) = self.xvfb.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(target_os = "linux")]
        if let Some(parent) = self.chrome_profile_dir.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
        #[cfg(target_os = "macos")]
        for wid in &self.chrome_window_ids {
            crate::platform::close_real_chrome_window(*wid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_duration_secs_handles_units_and_zero() {
        assert_eq!(parse_duration_secs("30m").unwrap(), 1800);
        assert_eq!(parse_duration_secs("2h").unwrap(), 7200);
        assert_eq!(parse_duration_secs("900s").unwrap(), 900);
        assert_eq!(parse_duration_secs("3600").unwrap(), 3600);
        assert_eq!(parse_duration_secs("1d").unwrap(), 86400);
        assert_eq!(parse_duration_secs("0").unwrap(), 0);
        assert_eq!(parse_duration_secs("none").unwrap(), 0);
        assert!(parse_duration_secs("abc").is_err());
        assert!(parse_duration_secs("").is_err());
    }

    #[test]
    fn compute_expires_at_ms_picks_earliest_and_respects_activity() {
        let created = 1_000_000;
        let active = 1_060_000; // +60s later
        // Only idle TTL (120s): expires at active + 120s
        assert_eq!(compute_expires_at_ms(created, active, None, Some(120)), Some(1_180_000));
        // Only max TTL (300s): expires at created + 300s
        assert_eq!(compute_expires_at_ms(created, active, Some(300), None), Some(1_300_000));
        // Both: idle (1_180_000) < max (1_300_000) -> 1_180_000
        assert_eq!(compute_expires_at_ms(created, active, Some(300), Some(120)), Some(1_180_000));
        // Activity pushed near max TTL: max (1_300_000) < idle (1_250_000 + 120_000 = 1_370_000) -> 1_300_000
        assert_eq!(compute_expires_at_ms(created, 1_250_000, Some(300), Some(120)), Some(1_300_000));
        // Disabled (0 or None)
        assert_eq!(compute_expires_at_ms(created, active, Some(0), Some(0)), None);
        assert_eq!(compute_expires_at_ms(created, active, None, None), None);
    }

    #[test]
    fn reap_expired_empty_manager_is_noop() {
        let mgr = DisplayManager::new();
        assert!(!mgr.has_displays());
        assert!(mgr.reap_expired(now_unix_ms()).is_empty());
    }
}

