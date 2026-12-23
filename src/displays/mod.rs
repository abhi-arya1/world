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
    #[serde(default, skip_serializing_if = "crate::display_policy::DisplayPolicy::is_empty")]
    pub policy: crate::display_policy::DisplayPolicy,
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
    spawned_pids: Vec<u32>,
}

impl Drop for DisplayInstance {
    fn drop(&mut self) {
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

