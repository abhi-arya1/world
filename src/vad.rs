//! Virtual Agent Displays (VAD): isolated offscreen displays where AI agents
//! drive real GUI apps without touching the human's cursor, focus, or screen.
//!
//! - **Linux**: spawns an isolated \`Xvfb\` display (\`:90\`.. \`:149\`) and attaches
//!   World's pure-Rust \`x11rb\` \`Platform\` driver directly to it.
//! - **macOS**: hooks into CoreGraphics \`CGVirtualDisplay\` (planned native bridge;
//!   returns a clear actionable status until the macOS ObjC/CoreGraphics bridge is enabled).
//!
//! Each display supports a 1-click **Takeover** lock (\`control: "agent" | "human"\`):
//! when the human takes over via PiP, agent input calls return 423 Locked (or pause)
//! until the human hands control back.

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::platform::{CapturedImage, DesktopDriver, Platform};
use crate::types::{ImageFormatKind, WindowInfo};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VadControl {
    Agent,
    Human,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VadInfo {
    pub id: String,
    pub name: String,
    pub backend: String,
    pub display: String,
    pub width: u32,
    pub height: u32,
    pub control: VadControl,
    pub created_at_ms: u64,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VadCreateRequest {
    pub name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VadInputRequest {
    /// "click" | "double_click" | "right_click" | "move" | "type" | "key" | "scroll"
    pub op: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub text: Option<String>,
    pub key: Option<String>,
    pub dy: Option<i32>,
    /// Set true by human PiP takeover UI so input is allowed while control == Human.
    #[serde(default)]
    pub human: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VadOpenRequest {
    /// Command or URL to launch inside this virtual display (e.g. "google-chrome --no-first-run https://example.com").
    pub target: String,
}

struct VadSession {
    info: VadInfo,
    #[allow(dead_code)]
    child: Option<Child>,
    driver: Arc<Platform>,
}

impl Drop for VadSession {
    fn drop(&mut self) {
        if let Some(ref mut c) = self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

pub struct VadManager {
    sessions: Mutex<HashMap<String, VadSession>>,
}

impl VadManager {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn list(&self) -> Vec<VadInfo> {
        let guard = self.sessions.lock().unwrap();
        let mut items: Vec<VadInfo> = guard.values().map(|s| s.info.clone()).collect();
        items.sort_by_key(|v| v.created_at_ms);
        items
    }

    pub fn get(&self, id: &str) -> Option<VadInfo> {
        self.sessions
            .lock()
            .unwrap()
            .get(id)
            .map(|s| s.info.clone())
    }

    pub fn create(&self, req: VadCreateRequest) -> Result<VadInfo> {
        let width = req.width.unwrap_or(1280).clamp(640, 3840);
        let height = req.height.unwrap_or(800).clamp(480, 2160);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let id = format!("vad-{:06x}", (now_ms & 0x00ff_ffff) as u32);
        let name = req
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Workspace {}", id.trim_start_matches("vad-")));

        #[cfg(target_os = "linux")]
        {
            let mut guard = self.sessions.lock().unwrap();
            let used: std::collections::HashSet<String> =
                guard.values().map(|s| s.info.display.clone()).collect();

            let mut chosen_num = None;
            for n in 90u32..150u32 {
                let d = format!(":{n}");
                let lock_path = format!("/tmp/.X{n}-lock");
                if !used.contains(&d) && !std::path::Path::new(&lock_path).exists() {
                    chosen_num = Some(n);
                    break;
                }
            }
            let disp_num = chosen_num
                .ok_or_else(|| anyhow!("no free Xvfb display slots in :90..:149"))?;
            let display = format!(":{disp_num}");
            let screen_spec = format!("{width}x{height}x24");

            let mut child = Command::new("Xvfb")
                .args([&display, "-screen", "0", &screen_spec, "-ac", "-nolisten", "tcp"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .context("failed to spawn Xvfb (install xvfb on Linux)")?;

            let pid = child.id();
            // Wait up to 3s for X11 socket to become connectable
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut driver_opt = None;
            while Instant::now() < deadline {
                if let Ok(Some(st)) = child.try_wait() {
                    bail!("Xvfb exited immediately with status {st}");
                }
                let sock = format!("/tmp/.X11-unix/X{disp_num}");
                if std::path::Path::new(&sock).exists() {
                    if let Ok(p) = Platform::connect(Some(&display)) {
                        if p.status().map(|s| s.screen.0 > 0).unwrap_or(false) {
                            driver_opt = Some(Arc::new(p));
                            break;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            let driver = match driver_opt {
                Some(d) => d,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("timed out waiting for Xvfb {display} to accept X11 connections");
                }
            };

            let info = VadInfo {
                id: id.clone(),
                name,
                backend: "linux-xvfb".into(),
                display,
                width,
                height,
                control: VadControl::Agent,
                created_at_ms: now_ms,
                pid: Some(pid),
            };
            guard.insert(
                id,
                VadSession {
                    info: info.clone(),
                    child: Some(child),
                    driver,
                },
            );
            Ok(info)
        }

        #[cfg(target_os = "macos")]
        {
            let _ = (id, name, width, height, now_ms);
            bail!(
                "macOS CGVirtualDisplay backend is in progress (requires CoreGraphics private ObjC bridge); Linux Xvfb backend is active now"
            );
        }
    }

    pub fn destroy(&self, id: &str) -> bool {
        self.sessions.lock().unwrap().remove(id).is_some()
    }

    pub fn set_control(&self, id: &str, control: VadControl) -> Result<VadInfo> {
        let mut guard = self.sessions.lock().unwrap();
        let sess = guard
            .get_mut(id)
            .ok_or_else(|| anyhow!("virtual display '{id}' not found"))?;
        sess.info.control = control;
        Ok(sess.info.clone())
    }

    pub fn capture_frame(&self, id: &str, max_width: u32, quality: u8) -> Result<CapturedImage> {
        let driver = {
            let guard = self.sessions.lock().unwrap();
            let sess = guard
                .get(id)
                .ok_or_else(|| anyhow!("virtual display '{id}' not found"))?;
            sess.driver.clone()
        };
        driver.capture(max_width, quality, ImageFormatKind::Jpeg, None, true)
    }

    pub fn windows(&self, id: &str) -> Result<Vec<WindowInfo>> {
        let driver = {
            let guard = self.sessions.lock().unwrap();
            let sess = guard
                .get(id)
                .ok_or_else(|| anyhow!("virtual display '{id}' not found"))?;
            sess.driver.clone()
        };
        let (_, wins) = driver.windows()?;
        Ok(wins)
    }

    pub fn open_in_display(&self, id: &str, req: VadOpenRequest) -> Result<u32> {
        let (display, width, height) = {
            let guard = self.sessions.lock().unwrap();
            let sess = guard
                .get(id)
                .ok_or_else(|| anyhow!("virtual display '{id}' not found"))?;
            (sess.info.display.clone(), sess.info.width, sess.info.height)
        };
        let target = req.target.trim();
        if target.is_empty() {
            bail!("target command or URL is required");
        }
        #[cfg(target_os = "linux")]
        {
            let cmd_line = if target.starts_with("http://") || target.starts_with("https://") {
                let profile = format!("/tmp/world-vad-chrome-{id}");
                format!(
                    "google-chrome --no-first-run --no-default-browser-check --user-data-dir={profile} --window-position=0,0 --window-size={width},{height} '{}'",
                    target.replace('\'', "'\\''")
                )
            } else {
                target.to_string()
            };
            let child = Command::new("sh")
                .args(["-c", &cmd_line])
                .env("DISPLAY", &display)
                .env_remove("WAYLAND_DISPLAY")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .with_context(|| format!("failed to launch '{target}' on {display}"))?;
            Ok(child.id())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (display, width, height);
            bail!("open_in_display is currently implemented for Linux Xvfb")
        }
    }

    pub fn send_input(&self, id: &str, req: VadInputRequest) -> Result<()> {
        let (driver, control) = {
            let guard = self.sessions.lock().unwrap();
            let sess = guard
                .get(id)
                .ok_or_else(|| anyhow!("virtual display '{id}' not found"))?;
            (sess.driver.clone(), sess.info.control)
        };
        if !req.human && control == VadControl::Human {
            bail!("human takeover active on '{id}' — agent input paused until handback");
        }
        match req.op.as_str() {
            "click" => {
                let x = req.x.ok_or_else(|| anyhow!("click requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("click requires y"))?;
                driver.click(x, y, 1, 1, &[])?;
            }
            "double_click" => {
                let x = req.x.ok_or_else(|| anyhow!("double_click requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("double_click requires y"))?;
                driver.click(x, y, 1, 2, &[])?;
            }
            "right_click" => {
                let x = req.x.ok_or_else(|| anyhow!("right_click requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("right_click requires y"))?;
                driver.click(x, y, 3, 1, &[])?;
            }
            "move" => {
                let x = req.x.ok_or_else(|| anyhow!("move requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("move requires y"))?;
                driver.move_cursor(x, y, true)?;
            }
            "type" => {
                let text = req.text.ok_or_else(|| anyhow!("type requires text"))?;
                driver.type_text(&text, false)?;
            }
            "key" => {
                let key = req.key.ok_or_else(|| anyhow!("key requires key"))?;
                driver.key(&key, 1)?;
            }
            "scroll" => {
                let x = req.x.unwrap_or(640);
                let y = req.y.unwrap_or(400);
                let dy = req.dy.unwrap_or(-3);
                driver.scroll(x, y, 0, dy, &[])?;
            }
            other => bail!("unsupported vad input op '{other}'"),
        }
        Ok(())
    }
}
