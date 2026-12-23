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

use crate::platform::{CapturedImage, DesktopDriver, LumaSample, PlatformStatus};
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::process::Child;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::time::Duration;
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

pub struct DisplayManager {
    inner: Mutex<HashMap<String, Arc<Mutex<DisplayInstance>>>>,
    #[cfg(target_os = "linux")]
    next_display_num: Mutex<u32>,
    #[cfg(target_os = "macos")]
    next_serial: Mutex<u32>,
}

impl Default for DisplayManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            #[cfg(target_os = "linux")]
            next_display_num: Mutex::new(90),
            #[cfg(target_os = "macos")]
            next_serial: Mutex::new(1001),
        }
    }

    pub fn list(&self) -> Vec<DisplayInfo> {
        let map = self.inner.lock().unwrap();
        let mut items: Vec<DisplayInfo> = map
            .values()
            .filter_map(|inst| inst.lock().ok().map(|g| g.info.clone()))
            .collect();
        items.sort_by_key(|i| i.created_at_ms);
        items
    }

    pub fn get(&self, id: &str) -> Result<DisplayInfo> {
        let inst = self.get_instance(id)?;
        let g = inst.lock().unwrap();
        Ok(g.info.clone())
    }

    fn get_instance(&self, id: &str) -> Result<Arc<Mutex<DisplayInstance>>> {
        let map = self.inner.lock().unwrap();
        map.get(id)
            .cloned()
            .ok_or_else(|| anyhow!("display {id:?} not found"))
    }

    pub fn create(&self, req: CreateDisplayRequest) -> Result<DisplayInfo> {
        let width = req.width.unwrap_or(1280).clamp(640, 3840);
        let height = req.height.unwrap_or(800).clamp(480, 2160);
        let now = now_unix_ms();
        let id = format!("disp-{:06x}", (now ^ ((width as u64) << 8)) & 0x00ff_ffff);
        let policy = crate::display_policy::DisplayPolicy {
            allow_domains: req.allow_domains,
            approve_actions: req.approve_actions,
            redact_secrets: req.redact_secrets,
        };
        let name = req.name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("Display {id}"));

        #[cfg(target_os = "linux")]
        {
            let xvfb_bin = which_bin("Xvfb").ok_or_else(|| {
                anyhow!("Xvfb not found in PATH — install xvfb to create virtual displays on Linux")
            })?;
            let display_num = self.alloc_linux_display_num()?;
            let display_ref = format!(":{display_num}");
            let screen_spec = format!("{width}x{height}x24");
            let mut child = Command::new(xvfb_bin)
                .args([&display_ref, "-screen", "0", &screen_spec, "-ac", "-nolisten", "tcp"])
                .stdout(Stdio::null()).stderr(Stdio::null())
                .spawn().context("failed to spawn Xvfb")?;
            let pid = child.id();

            let sock_path = format!("/tmp/.X11-unix/X{display_num}");
            let mut ready = false;
            for _ in 0..40 {
                if std::path::Path::new(&sock_path).exists() {
                    ready = true;
                    break;
                }
                if let Ok(Some(st)) = child.try_wait() {
                    bail!("Xvfb exited immediately with {st}");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            if !ready {
                let _ = child.kill();
                let _ = child.wait();
                bail!("timed out waiting for Xvfb socket {sock_path}");
            }

            // Best-effort lightweight EWMH window manager so _NET_CLIENT_LIST / focus / maximize work
            let wm = spawn_linux_wm(&display_ref);
            let cdp_port = alloc_free_tcp_port();
            let chrome_profile_dir = crate::config::world_dir().join("displays").join(&id).join("chrome-profile");
            let driver = crate::platform::Platform::connect_with_cdp_port(Some(&display_ref), cdp_port)?;
            let _ = driver.status();

            let info = DisplayInfo {
                id: id.clone(),
                name,
                backend: "xvfb".to_string(),
                display_ref,
                width,
                height,
                control: DisplayControl::Agent,
                created_at_ms: now,
                last_activity_ms: now,
                last_action: Some("created".to_string()),
                pid: Some(pid),
                cg_display_id: None,
                origin_x: Some(0),
                origin_y: Some(0),
                cdp_port,
                policy,
            };
            let inst = Arc::new(Mutex::new(DisplayInstance {
                info: info.clone(),
                xvfb: Some(child),
                wm,
                chrome_profile_dir,
                driver,
                spawned_pids: Vec::new(),
            }));
            self.inner.lock().unwrap().insert(id, inst);
            Ok(info)
        }

        #[cfg(target_os = "macos")]
        {
            let serial = {
                let mut guard = self.next_serial.lock().unwrap();
                let s = *guard;
                *guard = guard.wrapping_add(1);
                s
            };
            let mac_virtual = macos_virtual::VirtualDisplayHandle::create(&name, width, height, serial)?;
            let cg_id = mac_virtual.display_id();
            let (ox, oy, rw, rh) = macos_virtual::display_bounds(cg_id).unwrap_or((0, 0, width, height));
            let driver = crate::platform::Platform::connect(None)?;
            let info = DisplayInfo {
                id: id.clone(),
                name,
                backend: "cgvirtualdisplay".to_string(),
                display_ref: format!("CGDisplay:{cg_id}"),
                width: rw,
                height: rh,
                control: DisplayControl::Agent,
                created_at_ms: now,
                last_activity_ms: now,
                last_action: Some("created".to_string()),
                pid: None,
                cg_display_id: Some(cg_id),
                origin_x: Some(ox),
                origin_y: Some(oy),
                cdp_port: None,
                policy,
            };
            let inst = Arc::new(Mutex::new(DisplayInstance {
                info: info.clone(),
                mac_virtual,
                driver,
                chrome_window_ids: Vec::new(),
                spawned_pids: Vec::new(),
            }));
            self.inner.lock().unwrap().insert(id, inst);
            Ok(info)
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (width, height, name, id, policy);
            bail!("virtual displays are only supported on Linux and macOS")
        }
    }

    #[cfg(target_os = "linux")]
    fn alloc_linux_display_num(&self) -> Result<u32> {
        let mut guard = self.next_display_num.lock().unwrap();
        for _ in 0..60 {
            let n = *guard;
            *guard = if n >= 149 { 90 } else { n + 1 };
            let sock = format!("/tmp/.X11-unix/X{n}");
            let lock = format!("/tmp/.X{n}-lock");
            if !std::path::Path::new(&sock).exists() && !std::path::Path::new(&lock).exists() {
                return Ok(n);
            }
        }
        bail!("no free Xvfb display numbers in :90..:149")
    }

    pub fn destroy(&self, id: &str) -> Result<DisplayInfo> {
        let inst = self
            .inner
            .lock()
            .unwrap()
            .remove(id)
            .ok_or_else(|| anyhow!("display {id:?} not found"))?;
        let info = inst.lock().unwrap().info.clone();
        Ok(info)
    }

    pub fn set_control(&self, id: &str, control: DisplayControl) -> Result<DisplayInfo> {
        let inst = self.get_instance(id)?;
        let mut g = inst.lock().unwrap();
        g.info.control = control;
        g.info.last_activity_ms = now_unix_ms();
        g.info.last_action = Some(match control {
            DisplayControl::Human => "human_takeover".to_string(),
            DisplayControl::Agent => "agent_handback".to_string(),
        });
        Ok(g.info.clone())
    }

    pub fn capture_frame(
        &self,
        id: &str,
        max_width: u32,
        quality: u8,
        format: ImageFormatKind,
    ) -> Result<CapturedImage> {
        let inst = self.get_instance(id)?;
        let g = inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.capture(max_width, quality, format, None, true)
        }
        #[cfg(target_os = "macos")]
        {
            let cg_id = g.mac_virtual.display_id();
            crate::platform::capture_display_image(cg_id, max_width, quality, format, None, true)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (max_width, quality, format, &g);
            bail!("unsupported platform")
        }
    }

    /// Fast-path raw RGBA capture for local desktop streaming (avoids JPEG encode + decode roundtrip on macOS).
    pub fn capture_frame_rgba(&self, id: &str, max_width: u32) -> Result<(u32, u32, Vec<u8>)> {
        let inst = self.get_instance(id)?;
        let g = inst.lock().unwrap();
        #[cfg(target_os = "macos")]
        {
            let cg_id = g.mac_virtual.display_id();
            crate::platform::capture_display_rgba(cg_id, max_width)
        }
        #[cfg(target_os = "linux")]
        {
            let img = g.driver.capture(max_width, 75, ImageFormatKind::Jpeg, None, false)?;
            let dec = image::load_from_memory(&img.bytes)?.to_rgba8();
            let (w, h) = dec.dimensions();
            Ok((w, h, dec.into_raw()))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (max_width, &g);
            bail!("unsupported platform")
        }
    }

    pub fn windows(&self, id: &str) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
        let inst = self.get_instance(id)?;
        let g = inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.windows()
        }
        #[cfg(target_os = "macos")]
        {
            // Filter global macOS window list to windows whose center lies inside this virtual display
            let (focused, all) = g.driver.windows()?;
            let (ox, oy, rw, rh) = macos_virtual::display_bounds(g.mac_virtual.display_id())
                .unwrap_or((
                    g.info.origin_x.unwrap_or(0),
                    g.info.origin_y.unwrap_or(0),
                    g.info.width,
                    g.info.height,
                ));
            let in_disp = |w: &WindowInfo| -> bool {
                let cx = w.bounds.x + w.bounds.w / 2;
                let cy = w.bounds.y + w.bounds.h / 2;
                cx >= ox && cx < ox + rw as i32 && cy >= oy && cy < oy + rh as i32
            };
            let filtered: Vec<WindowInfo> = all.into_iter().filter(|w| in_disp(w)).collect();
            let foc = focused.filter(|w| in_disp(w));
            Ok((foc, filtered))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = &g;
            bail!("unsupported platform")
        }
    }

    pub fn open_in_display(&self, id: &str, target: &str) -> Result<serde_json::Value> {
        let target = target.trim();
        ensure!(!target.is_empty(), "target cannot be empty");
        let inst = self.get_instance(id)?;
        let mut g = inst.lock().unwrap();
        if let Err(msg) = g.info.policy.check_url(target) {
            bail!("{msg}");
        }
        let display_ref = g.info.display_ref.clone();
        let w = g.info.width;
        let h = g.info.height;

        #[cfg(target_os = "linux")]
        {
            let (pid, cdp_ready) = launch_linux_in_display(&mut g, target, w, h)?;
            g.info.last_activity_ms = now_unix_ms();
            g.info.last_action = Some(format!("open:{target}"));
            Ok(serde_json::json!({
                "ok": true,
                "id": g.info.id,
                "display": display_ref,
                "target": target,
                "pid": pid,
                "cdp_port": g.info.cdp_port,
                "cdp_ready": cdp_ready,
            }))
        }

        #[cfg(target_os = "macos")]
        {
            let (ox, oy, rw, rh) = macos_virtual::display_bounds(g.mac_virtual.display_id())
                .unwrap_or((g.info.origin_x.unwrap_or(0), g.info.origin_y.unwrap_or(0), w, h));
            let is_url = target.starts_with("http://") || target.starts_with("https://");
            if is_url {
                let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
                if std::path::Path::new(chrome).exists() {
                    if let Ok((msg, pid, win_id)) =
                        crate::platform::open_real_chrome_window_on_rect(target, ox, oy, rw, rh)
                    {
                        if let Some(wid) = win_id {
                            g.chrome_window_ids.push(wid);
                        }
                        g.info.last_activity_ms = now_unix_ms();
                        g.info.last_action = Some(format!("open:{target}"));
                        return Ok(serde_json::json!({
                            "ok": true,
                            "id": g.info.id,
                            "display": display_ref,
                            "target": target,
                            "pid": pid,
                            "chrome_window_id": win_id,
                            "message": msg,
                            "origin": [ox, oy],
                        }));
                    }
                }
            }
            let (msg, pid, moved) =
                crate::platform::open_background_on_rect(target, ox, oy, rw, rh)?;
            if let Some(p) = pid {
                g.spawned_pids.push(p);
            }
            g.info.last_activity_ms = now_unix_ms();
            g.info.last_action = Some(format!("open:{target}"));
            Ok(serde_json::json!({
                "ok": true,
                "id": g.info.id,
                "display": display_ref,
                "target": target,
                "pid": pid,
                "message": msg,
                "origin": [ox, oy],
                "placed": moved,
            }))
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (display_ref, w, h, &mut g);
            bail!("unsupported platform")
        }
    }

    pub fn send_input(&self, id: &str, req: DisplayInputRequest) -> Result<serde_json::Value> {
        let inst = self.get_instance(id)?;
        let mut g = inst.lock().unwrap();
        if g.info.control == DisplayControl::Human && !req.human {
            bail!("human takeover active on display {} — agent input paused until handback", g.info.id);
        }

        // On macOS, translate display-local (x, y) into global Quartz display coordinates
        #[cfg(target_os = "macos")]
        let (ox, oy) = macos_virtual::display_bounds(g.mac_virtual.display_id())
            .map(|(x, y, _, _)| (x, y))
            .unwrap_or((g.info.origin_x.unwrap_or(0), g.info.origin_y.unwrap_or(0)));
        #[cfg(not(target_os = "macos"))]
        let (ox, oy) = (0i32, 0i32);

        let gx = |x: i32| x + ox;
        let gy = |y: i32| y + oy;

        match req.op.as_str() {
            "click" => {
                let x = req.x.ok_or_else(|| anyhow!("click requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("click requires y"))?;
                let btn = match req.button.as_deref() {
                    Some("right") => 3u8,
                    Some("middle") => 2u8,
                    _ => 1u8,
                };
                #[cfg(target_os = "macos")]
                crate::platform::click_global(gx(x), gy(y), btn, 1, &req.modifiers)?;
                #[cfg(not(target_os = "macos"))]
                g.driver.click(gx(x), gy(y), btn, 1, &req.modifiers)?;
            }
            "double_click" => {
                let x = req.x.ok_or_else(|| anyhow!("double_click requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("double_click requires y"))?;
                #[cfg(target_os = "macos")]
                crate::platform::click_global(gx(x), gy(y), 1, 2, &req.modifiers)?;
                #[cfg(not(target_os = "macos"))]
                g.driver.click(gx(x), gy(y), 1, 2, &req.modifiers)?;
            }
            "right_click" => {
                let x = req.x.ok_or_else(|| anyhow!("right_click requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("right_click requires y"))?;
                #[cfg(target_os = "macos")]
                crate::platform::click_global(gx(x), gy(y), 3, 1, &req.modifiers)?;
                #[cfg(not(target_os = "macos"))]
                g.driver.click(gx(x), gy(y), 3, 1, &req.modifiers)?;
            }
            "move" => {
                let x = req.x.ok_or_else(|| anyhow!("move requires x"))?;
                let y = req.y.ok_or_else(|| anyhow!("move requires y"))?;
                #[cfg(target_os = "macos")]
                crate::platform::move_cursor_global(gx(x), gy(y), true)?;
                #[cfg(not(target_os = "macos"))]
                g.driver.move_cursor(gx(x), gy(y), true)?;
            }
            "type" => {
                let text = req.text.as_deref().unwrap_or("");
                ensure!(!text.is_empty(), "type requires non-empty text");
                #[cfg(target_os = "macos")]
                {
                    let pid = DisplayDriver::mac_target_pid(&g)?;
                    crate::platform::type_text_to_pid(pid, text, false)?;
                }
                #[cfg(not(target_os = "macos"))]
                g.driver.type_text(text, false)?;
            }
            "key" => {
                let key = req.key.as_deref().unwrap_or("");
                ensure!(!key.is_empty(), "key requires non-empty key");
                #[cfg(target_os = "macos")]
                {
                    let pid = DisplayDriver::mac_target_pid(&g)?;
                    crate::platform::key_to_pid(pid, key, 1)?;
                }
                #[cfg(not(target_os = "macos"))]
                g.driver.key(key, 1)?;
            }
            "scroll" => {
                let x = req.x.unwrap_or((g.info.width / 2) as i32);
                let y = req.y.unwrap_or((g.info.height / 2) as i32);
                let dx = req.dx.unwrap_or(0);
                let dy = req.dy.unwrap_or(0);
                #[cfg(target_os = "macos")]
                crate::platform::scroll_global(gx(x), gy(y), dx, dy, &req.modifiers)?;
                #[cfg(not(target_os = "macos"))]
                g.driver.scroll(gx(x), gy(y), dx, dy, &req.modifiers)?;
            }
            other => bail!("unsupported display input op: {other:?}"),
        }

        g.info.last_activity_ms = now_unix_ms();
        g.info.last_action = Some(format!("{}:{}", if req.human { "human" } else { "agent" }, req.op));
        Ok(serde_json::json!({
            "ok": true,
            "id": g.info.id,
            "op": req.op,
            "control": g.info.control,
        }))
    }

    /// Return a `DesktopDriver` adapter scoped to the given virtual display so every CUA
    /// operation (`see`, `windows`, `focus`, `open`, `ax`, `run`, `clipboard`) works
    /// identically inside a display while respecting Human Takeover.
    pub fn driver_for(&self, id: &str) -> Result<Arc<dyn DesktopDriver>> {
        let inst = self.get_instance(id)?;
        Ok(Arc::new(DisplayDriver { inst }))
    }

    /// Return the OS display string (e.g. `:90` on Linux) for `world sh --display`.
    pub fn display_ref_for(&self, id: &str) -> Result<String> {
        let inst = self.get_instance(id)?;
        let g = inst.lock().unwrap();
        Ok(g.info.display_ref.clone())
    }

    /// Return the allocated Chrome DevTools Protocol port for a display, if any.
    #[allow(dead_code)]
    pub fn cdp_port_for_display(&self, id: &str) -> Option<u16> {
        let inst = self.get_instance(id).ok()?;
        let g = inst.lock().ok()?;
        g.info.cdp_port
    }

    #[allow(dead_code)]
    pub fn control_for_display(&self, id: &str) -> Option<DisplayControl> {
        Some(self.get_instance(id).ok()?.lock().ok()?.info.control)
    }

    pub fn policy_for_display(&self, id: &str) -> Option<crate::display_policy::DisplayPolicy> {
        Some(self.get_instance(id).ok()?.lock().ok()?.info.policy.clone())
    }
}

/// Full `DesktopDriver` implementation scoped to a single virtual display.
///
/// - On **Linux**, every operation runs directly against the display's isolated Xvfb `Platform` driver.
/// - On **macOS**, captures, luma sampling, pointer coordinates, window listing, and AX hit-testing
///   are scoped to the display's `CGDirectDisplayID` and translated between display-local and global
///   Quartz coordinates automatically.
/// - All mutating agent actions are blocked when `DisplayControl::Human` (Take Over) is active.
struct DisplayDriver {
    inst: Arc<Mutex<DisplayInstance>>,
}

impl DisplayDriver {
    fn ensure_agent_control(g: &DisplayInstance) -> Result<()> {
        if g.info.control == DisplayControl::Human {
            bail!(
                "display {} is currently under human takeover; hand control back before running agent actions",
                g.info.id
            );
        }
        Ok(())
    }

    fn note_action(g: &mut DisplayInstance, label: &str) {
        g.info.last_activity_ms = now_unix_ms();
        g.info.last_action = Some(format!("agent:{label}"));
    }

    #[cfg(target_os = "macos")]
    fn mac_bounds(g: &DisplayInstance) -> (i32, i32, u32, u32) {
        macos_virtual::display_bounds(g.mac_virtual.display_id()).unwrap_or((
            g.info.origin_x.unwrap_or(0),
            g.info.origin_y.unwrap_or(0),
            g.info.width,
            g.info.height,
        ))
    }

    #[cfg(target_os = "macos")]
    fn mac_windows_in_display(g: &DisplayInstance) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
        let (focused, all) = g.driver.windows()?;
        let (ox, oy, rw, rh) = Self::mac_bounds(g);
        let in_disp = |w: &WindowInfo| -> bool {
            let cx = w.bounds.x + w.bounds.w / 2;
            let cy = w.bounds.y + w.bounds.h / 2;
            cx >= ox && cx < ox + rw as i32 && cy >= oy && cy < oy + rh as i32
        };
        let to_local = |mut w: WindowInfo| -> WindowInfo {
            w.bounds.x -= ox;
            w.bounds.y -= oy;
            w
        };
        let filtered: Vec<WindowInfo> = all.into_iter().filter(|w| in_disp(w)).map(to_local).collect();
        let foc = focused.filter(|w| in_disp(w)).map(to_local);
        Ok((foc, filtered))
    }

    #[cfg(target_os = "macos")]
    fn mac_default_window_id(g: &DisplayInstance, requested: Option<u32>) -> Option<u32> {
        if requested.is_some() {
            return requested;
        }
        let Ok((foc, wins)) = Self::mac_windows_in_display(g) else {
            return None;
        };
        foc.map(|w| w.id).or_else(|| wins.first().map(|w| w.id))
    }

    /// Resolve the PID of the active/topmost window living inside this virtual display so
    /// keyboard events can be delivered directly to it via CGEventPostToPid without ever
    /// leaking into the user's main browser or focused app on the physical display.
    #[cfg(target_os = "macos")]
    fn mac_target_pid(g: &DisplayInstance) -> Result<u32> {
        if let Ok((foc, wins)) = Self::mac_windows_in_display(g) {
            if let Some(w) = foc {
                return Ok(w.pid);
            }
            if let Some(w) = wins.first() {
                return Ok(w.pid);
            }
        }
        if let Some(&pid) = g.spawned_pids.last() {
            return Ok(pid);
        }
        bail!(
            "no window is open inside virtual display {} — open an app/URL inside the display first",
            g.info.id
        )
    }
}

impl DesktopDriver for DisplayDriver {
    fn status(&self) -> Result<PlatformStatus> {
        let g = self.inst.lock().unwrap();
        let mut st = g.driver.status()?;
        #[cfg(target_os = "macos")]
        {
            let (_, _, rw, rh) = Self::mac_bounds(&g);
            st.screen = (rw.min(u16::MAX as u32) as u16, rh.min(u16::MAX as u32) as u16);
        }
        #[cfg(target_os = "linux")]
        {
            st.screen = (
                g.info.width.min(u16::MAX as u32) as u16,
                g.info.height.min(u16::MAX as u32) as u16,
            );
        }
        Ok(st)
    }

    fn capture(
        &self,
        max_width: u32,
        quality: u8,
        format: ImageFormatKind,
        region: Option<Rect>,
        draw_cursor: bool,
    ) -> Result<CapturedImage> {
        let g = self.inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.capture(max_width, quality, format, region, draw_cursor)
        }
        #[cfg(target_os = "macos")]
        {
            let cg_id = g.mac_virtual.display_id();
            crate::platform::capture_display_image(cg_id, max_width, quality, format, region, draw_cursor)
        }
    }

    fn sample_luma(&self) -> Result<Option<LumaSample>> {
        let g = self.inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.sample_luma()
        }
        #[cfg(target_os = "macos")]
        {
            let cg_id = g.mac_virtual.display_id();
            crate::platform::capture_display_luma(cg_id)
        }
    }

    fn windows(&self) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
        let g = self.inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.windows()
        }
        #[cfg(target_os = "macos")]
        {
            Self::mac_windows_in_display(&g)
        }
    }

    fn pointer(&self) -> Option<PointerInfo> {
        let g = self.inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.pointer()
        }
        #[cfg(target_os = "macos")]
        {
            let (ox, oy, _, _) = Self::mac_bounds(&g);
            g.driver.pointer().map(|mut p| {
                p.x -= ox;
                p.y -= oy;
                p
            })
        }
    }

    fn focus(&self, id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "focus");
        #[cfg(target_os = "linux")]
        {
            g.driver.focus(id, query)
        }
        #[cfg(target_os = "macos")]
        {
            let (ox, oy, _, _) = Self::mac_bounds(&g);
            let target_id = if let Some(explicit) = id {
                Some(explicit)
            } else if let Some(q) = query {
                let q_lc = q.to_ascii_lowercase();
                let (_, wins) = Self::mac_windows_in_display(&g)?;
                wins.into_iter()
                    .find(|w| {
                        w.title.to_ascii_lowercase().contains(&q_lc)
                            || w.app.to_ascii_lowercase().contains(&q_lc)
                    })
                    .map(|w| w.id)
            } else {
                None
            };
            // Never fall back to focusing a window outside this virtual display!
            let Some(wid) = target_id else {
                bail!(
                    "no matching window inside virtual display {} (refusing to focus main desktop windows)",
                    g.info.id
                );
            };
            let focused = g.driver.focus(Some(wid), None)?;
            Ok(focused.map(|mut w| {
                w.bounds.x -= ox;
                w.bounds.y -= oy;
                w
            }))
        }
    }

    fn open(&self, target: &str) -> Result<String> {
        let target = target.trim();
        ensure!(!target.is_empty(), "open target cannot be empty");
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        let display_ref = g.info.display_ref.clone();
        let w = g.info.width;
        let h = g.info.height;

        #[cfg(target_os = "linux")]
        {
            let _ = &display_ref;
            let (pid, _) = launch_linux_in_display(&mut g, target, w, h)?;
            Self::note_action(&mut g, &format!("open:{target}"));
            Ok(match pid {
                Some(p) => format!("opened {target} in display {} (pid {p})", g.info.id),
                None => format!("opened {target} in display {} via CDP", g.info.id),
            })
        }

        #[cfg(target_os = "macos")]
        {
            let (ox, oy, rw, rh) = Self::mac_bounds(&g);
            let is_url = target.starts_with("http://") || target.starts_with("https://");
            if is_url {
                let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
                if std::path::Path::new(chrome).exists() {
                    // Use the user's real signed-in Chrome (cookies, sessions, extensions) by
                    // opening a new background window directly on the virtual display rect.
                    // Never push Chrome's shared PID into spawned_pids so destroying the display
                    // does not kill the user's main Chrome browser.
                    if let Ok((msg, _pid, win_id)) =
                        crate::platform::open_real_chrome_window_on_rect(target, ox, oy, rw, rh)
                    {
                        if let Some(wid) = win_id {
                            g.chrome_window_ids.push(wid);
                        }
                        Self::note_action(&mut g, &format!("open:{target}"));
                        return Ok(msg);
                    }
                }
            }
            let (msg, pid, _moved) =
                crate::platform::open_background_on_rect(target, ox, oy, rw, rh)?;
            if let Some(p) = pid {
                g.spawned_pids.push(p);
            }
            Self::note_action(&mut g, &format!("open:{target}"));
            Ok(msg)
        }
    }

    fn click(&self, x: i32, y: i32, button: u8, clicks: u8, modifiers: &[String]) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "click");
        #[cfg(target_os = "linux")]
        {
            g.driver.click(x, y, button, clicks, modifiers)
        }
        #[cfg(target_os = "macos")]
        {
            let (ox, oy, _, _) = Self::mac_bounds(&g);
            let gx = ox + x;
            let gy = oy + y;
            // Zero-cursor, zero-focus-steal path: find the window inside this virtual display
            // containing (x, y) and deliver a window-bound NSEvent -> CGEvent directly to its PID.
            if let Ok((foc, wins)) = Self::mac_windows_in_display(&g) {
                let target_win = wins
                    .iter()
                    .find(|w| {
                        x >= w.bounds.x
                            && x < w.bounds.x + w.bounds.w
                            && y >= w.bounds.y
                            && y < w.bounds.y + w.bounds.h
                    })
                    .or(foc.as_ref())
                    .or_else(|| wins.first());
                if let Some(win) = target_win {
                    let global_win_bounds = Rect {
                        x: win.bounds.x + ox,
                        y: win.bounds.y + oy,
                        w: win.bounds.w,
                        h: win.bounds.h,
                    };
                    if crate::platform::click_in_window_background(
                        win.pid,
                        win.id,
                        global_win_bounds,
                        gx,
                        gy,
                        button,
                        clicks,
                        modifiers,
                    )
                    .is_ok()
                    {
                        return Ok(());
                    }
                }
            }
            crate::platform::click_global(gx, gy, button, clicks, modifiers)
        }
    }

    fn move_cursor(&self, x: i32, y: i32, instant: bool) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "move");
        #[cfg(target_os = "linux")]
        {
            g.driver.move_cursor(x, y, instant)
        }
        #[cfg(target_os = "macos")]
        {
            let (ox, oy, _, _) = Self::mac_bounds(&g);
            crate::platform::move_cursor_global(ox + x, oy + y, instant)
        }
    }

    fn drag(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        button: u8,
        ms: u32,
        modifiers: &[String],
    ) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "drag");
        #[cfg(target_os = "linux")]
        {
            g.driver.drag(x1, y1, x2, y2, button, ms, modifiers)
        }
        #[cfg(target_os = "macos")]
        {
            let (ox, oy, _, _) = Self::mac_bounds(&g);
            crate::platform::drag_global(ox + x1, oy + y1, ox + x2, oy + y2, button, ms, modifiers)
        }
    }

    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, modifiers: &[String]) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "scroll");
        #[cfg(target_os = "linux")]
        {
            g.driver.scroll(x, y, dx, dy, modifiers)
        }
        #[cfg(target_os = "macos")]
        {
            let (ox, oy, _, _) = Self::mac_bounds(&g);
            let gx = ox + x;
            let gy = oy + y;
            if let Ok((foc, wins)) = Self::mac_windows_in_display(&g) {
                let target_win = wins
                    .iter()
                    .find(|w| {
                        x >= w.bounds.x
                            && x < w.bounds.x + w.bounds.w
                            && y >= w.bounds.y
                            && y < w.bounds.y + w.bounds.h
                    })
                    .or(foc.as_ref())
                    .or_else(|| wins.first());
                if let Some(win) = target_win {
                    let global_win_bounds = Rect {
                        x: win.bounds.x + ox,
                        y: win.bounds.y + oy,
                        w: win.bounds.w,
                        h: win.bounds.h,
                    };
                    if crate::platform::scroll_in_window_background(
                        win.pid,
                        win.id,
                        global_win_bounds,
                        gx,
                        gy,
                        dx,
                        dy,
                        modifiers,
                    )
                    .is_ok()
                    {
                        return Ok(());
                    }
                }
            }
            crate::platform::scroll_global(gx, gy, dx, dy, modifiers)
        }
    }

    fn key(&self, combo: &str, count: u8) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "key");
        #[cfg(target_os = "macos")]
        {
            let pid = Self::mac_target_pid(&g)?;
            crate::platform::key_to_pid(pid, combo, count)
        }
        #[cfg(not(target_os = "macos"))]
        g.driver.key(combo, count)
    }

    fn key_hold(&self, key: &str, ms: u64) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "key_hold");
        #[cfg(target_os = "macos")]
        {
            let pid = Self::mac_target_pid(&g)?;
            crate::platform::key_hold_to_pid(pid, key, ms)
        }
        #[cfg(not(target_os = "macos"))]
        g.driver.key_hold(key, ms)
    }

    fn type_text(&self, text: &str, enter: bool) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "type");
        #[cfg(target_os = "macos")]
        {
            let pid = Self::mac_target_pid(&g)?;
            crate::platform::type_text_to_pid(pid, text, enter)
        }
        #[cfg(not(target_os = "macos"))]
        g.driver.type_text(text, enter)
    }

    fn paste_text(&self, text: &str, enter: bool) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "paste");
        #[cfg(target_os = "macos")]
        {
            let pid = Self::mac_target_pid(&g)?;
            // Snapshot and restore the user's real clipboard so virtual-display pastes
            // never clobber what the user has copied on their main screen.
            let prev_clip = g.driver.clipboard_get().ok();
            g.driver.clipboard_set(text)?;
            let paste_res = crate::platform::key_to_pid(pid, "cmd+v", 1);
            if paste_res.is_ok() && enter {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let _ = crate::platform::key_to_pid(pid, "return", 1);
            }
            if let Some(prev) = prev_clip {
                // Give the target app a beat to read the pasteboard before restoring.
                std::thread::sleep(std::time::Duration::from_millis(80));
                let _ = g.driver.clipboard_set(&prev);
            }
            paste_res
        }
        #[cfg(not(target_os = "macos"))]
        g.driver.paste_text(text, enter)
    }

    fn clipboard_get(&self) -> Result<String> {
        let g = self.inst.lock().unwrap();
        g.driver.clipboard_get()
    }

    fn clipboard_set(&self, text: &str) -> Result<()> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "clipboard");
        g.driver.clipboard_set(text)
    }

    fn ax_controls(
        &self,
        query: Option<&str>,
        window_id: Option<u32>,
    ) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)> {
        let g = self.inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.ax_controls(query, window_id)
        }
        #[cfg(target_os = "macos")]
        {
            let (ox, oy, _, _) = Self::mac_bounds(&g);
            let wid = Self::mac_default_window_id(&g, window_id);
            let (active, mut controls, note) = g.driver.ax_controls(query, wid)?;
            let active = active.map(|mut w| {
                w.bounds.x -= ox;
                w.bounds.y -= oy;
                w
            });
            for c in &mut controls {
                if let Some(ref mut b) = c.bounds {
                    b.x -= ox;
                    b.y -= oy;
                }
            }
            Ok((active, controls, note))
        }
    }

    fn ax_press(&self, id: &str, window_id: Option<u32>) -> Result<bool> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "ax_press");
        #[cfg(target_os = "linux")]
        {
            g.driver.ax_press(id, window_id)
        }
        #[cfg(target_os = "macos")]
        {
            let wid = Self::mac_default_window_id(&g, window_id);
            g.driver.ax_press(id, wid)
        }
    }

    fn ax_fill(&self, id: &str, text: &str, enter: bool, window_id: Option<u32>) -> Result<String> {
        let mut g = self.inst.lock().unwrap();
        Self::ensure_agent_control(&g)?;
        Self::note_action(&mut g, "ax_fill");
        #[cfg(target_os = "linux")]
        {
            g.driver.ax_fill(id, text, enter, window_id)
        }
        #[cfg(target_os = "macos")]
        {
            let wid = Self::mac_default_window_id(&g, window_id);
            g.driver.ax_fill(id, text, enter, wid)
        }
    }

    fn ax_text(&self, window_id: Option<u32>, max_chars: usize) -> Result<Option<String>> {
        let g = self.inst.lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            g.driver.ax_text(window_id, max_chars)
        }
        #[cfg(target_os = "macos")]
        {
            let wid = Self::mac_default_window_id(&g, window_id);
            g.driver.ax_text(wid, max_chars)
        }
    }
}

#[cfg(target_os = "linux")]
fn which_bin(name: &str) -> Option<String> {
    let out = Command::new("which").arg(name).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

#[cfg(target_os = "linux")]
fn alloc_free_tcp_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .ok()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
}

/// Spawn a lightweight EWMH window manager inside the given Xvfb display, trying candidates
/// in priority order. Returns `None` gracefully if no supported WM is installed.
#[cfg(target_os = "linux")]
fn spawn_linux_wm(display_ref: &str) -> Option<Child> {
    const CANDIDATES: &[(&str, &[&str])] = &[
        ("openbox", &[]),
        ("fluxbox", &[]),
        ("xfwm4", &["--compositor=off"]),
        ("metacity", &[]),
        ("icewm", &[]),
    ];
    for (bin, args) in CANDIDATES {
        let Some(path) = which_bin(bin) else { continue };
        let Ok(mut child) = Command::new(path)
            .args(*args)
            .env("DISPLAY", display_ref)
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        // Give the WM a short beat to claim the screen or fail fast
        std::thread::sleep(Duration::from_millis(80));
        if matches!(child.try_wait(), Ok(Some(_))) {
            continue;
        }
        return Some(child);
    }
    None
}

/// Launch a URL (via managed Chrome with CDP + persistent display profile) or shell command
/// inside a Linux virtual display. Returns `(spawned_pid, cdp_ready)`.
#[cfg(target_os = "linux")]
fn launch_linux_in_display(
    g: &mut DisplayInstance,
    target: &str,
    w: u32,
    h: u32,
) -> Result<(Option<u32>, bool)> {
    let display_ref = g.info.display_ref.clone();
    let is_url = target.starts_with("http://") || target.starts_with("https://");

    if is_url {
        // Fast path: if managed Chrome is already running on this display's CDP port, navigate directly
        if let Some(port) = g.info.cdp_port {
            if crate::platform::cdp::open_url(port, target).is_ok() {
                return Ok((None, true));
            }
        }
    }

    let mut is_chromium = false;
    let mut cmd = if is_url {
        let browser = which_bin("google-chrome")
            .or_else(|| which_bin("chromium"))
            .or_else(|| which_bin("chromium-browser"))
            .or_else(|| which_bin("firefox"))
            .ok_or_else(|| anyhow!("no browser binary found in PATH"))?;
        let mut c = Command::new(&browser);
        if browser.contains("chrome") || browser.contains("chromium") {
            is_chromium = true;
            let _ = std::fs::create_dir_all(&g.chrome_profile_dir);
            let profile = g.chrome_profile_dir.to_string_lossy().into_owned();
            c.args([
                &format!("--user-data-dir={profile}"),
                "--password-store=basic",
                "--use-mock-keychain",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-gpu",
                "--disable-dev-shm-usage",
                "--use-gl=angle",
                "--use-angle=swiftshader-webgl",
                "--enable-unsafe-swiftshader",
                "--window-position=0,0",
                &format!("--window-size={w},{h}"),
                "--new-window",
            ]);
            if let Some(port) = g.info.cdp_port {
                c.arg(format!("--remote-debugging-port={port}"));
            }
            c.arg(target);
        } else {
            c.arg(target);
        }
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", target]);
        c
    };

    cmd.env("DISPLAY", &display_ref)
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let child = cmd
        .spawn()
        .with_context(|| format!("failed to open {target:?} in {display_ref}"))?;
    let pid = child.id();
    g.spawned_pids.push(pid);

    let cdp_ready = if is_chromium {
        if let Some(port) = g.info.cdp_port {
            crate::platform::cdp::wait_for_port(port, Duration::from_secs(3))
        } else {
            false
        }
    } else {
        false
    };

    Ok((Some(pid), cdp_ready))
}

// ---------------------------------------------------------------------------
// macOS CGVirtualDisplay private CoreGraphics ObjC runtime backend
// ---------------------------------------------------------------------------
#[cfg(target_os = "macos")]
mod macos_virtual {
    use anyhow::{Result, ensure};
    use std::ffi::{CString, c_char, c_void};

    type ObjcId = *mut c_void;
    type ObjcClass = *const c_void;
    type ObjcSel = *const c_void;
    type CGDirectDisplayID = u32;

    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> ObjcClass;
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    type CGDisplayConfigRef = *mut c_void;
    type CGError = i32;
    const K_CG_ERROR_SUCCESS: CGError = 0;
    const K_CG_NULL_DIRECT_DISPLAY: CGDirectDisplayID = 0;
    const K_CG_CONFIGURE_FOR_SESSION: u32 = 1;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> CGDirectDisplayID;
        fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
        fn CGDisplayMirrorsDisplay(display: CGDirectDisplayID) -> CGDirectDisplayID;
        fn CGDisplayIsInMirrorSet(display: CGDirectDisplayID) -> u32;
        fn CGGetOnlineDisplayList(
            max_displays: u32,
            online_displays: *mut CGDirectDisplayID,
            display_count: *mut u32,
        ) -> CGError;
        fn CGBeginDisplayConfiguration(config: *mut CGDisplayConfigRef) -> CGError;
        fn CGConfigureDisplayOrigin(
            config: CGDisplayConfigRef,
            display: CGDirectDisplayID,
            x: i32,
            y: i32,
        ) -> CGError;
        fn CGConfigureDisplayMirrorOfDisplay(
            config: CGDisplayConfigRef,
            display: CGDirectDisplayID,
            master: CGDirectDisplayID,
        ) -> CGError;
        fn CGCompleteDisplayConfiguration(config: CGDisplayConfigRef, option: u32) -> CGError;
        fn CGCancelDisplayConfiguration(config: CGDisplayConfigRef) -> CGError;
    }

    /// Ensure the newly created virtual display NEVER mirrors the user's physical display
    /// and NEVER steals main-display status (origin 0,0) from it.
    ///
    /// macOS WindowServer sometimes defaults a newly attached `CGVirtualDisplay` into a
    /// mirror set with the built-in display (which forces the built-in display to match the
    /// virtual display's resolution/scaling — "zooming in" and hijacking the whole screen),
    /// or promotes the virtual display to `CGMainDisplayID()`.
    fn ensure_extended_and_preserve_main(prev_main: CGDirectDisplayID, virt_id: CGDirectDisplayID) {
        // Give WindowServer a brief moment to settle its initial arrangement, then enforce twice
        // in case a late CoreGraphics topology pass re-applies a remembered mirror arrangement.
        for delay_ms in [0u64, 150u64] {
            if delay_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            }
            unsafe {
                let cur_main = CGMainDisplayID();
                let main_mirrors = CGDisplayMirrorsDisplay(prev_main);
                let virt_in_mirror = CGDisplayIsInMirrorSet(virt_id) != 0;
                let main_in_mirror = CGDisplayIsInMirrorSet(prev_main) != 0;
                let virt_bounds = CGDisplayBounds(virt_id);
                let overlaps_main = prev_main != 0
                    && prev_main != virt_id
                    && virt_bounds.origin.x.abs() < 1.0
                    && virt_bounds.origin.y.abs() < 1.0;

                let needs_fix = (prev_main != 0 && prev_main != virt_id && cur_main == virt_id)
                    || main_mirrors == virt_id
                    || virt_in_mirror
                    || main_in_mirror
                    || overlaps_main;

                if !needs_fix {
                    continue;
                }

                // 1. Dissolve any mirroring involving either the physical main display or the virtual display.
                if main_mirrors == virt_id || virt_in_mirror || main_in_mirror {
                    let mut cfg: CGDisplayConfigRef = std::ptr::null_mut();
                    if CGBeginDisplayConfiguration(&mut cfg) == K_CG_ERROR_SUCCESS && !cfg.is_null() {
                        let mut ok = true;
                        if main_mirrors == virt_id || main_in_mirror {
                            if CGConfigureDisplayMirrorOfDisplay(cfg, prev_main, K_CG_NULL_DIRECT_DISPLAY)
                                != K_CG_ERROR_SUCCESS
                            {
                                ok = false;
                            }
                        }
                        if virt_in_mirror {
                            let _ = CGConfigureDisplayMirrorOfDisplay(cfg, virt_id, K_CG_NULL_DIRECT_DISPLAY);
                        }
                        if ok {
                            let _ = CGCompleteDisplayConfiguration(cfg, K_CG_CONFIGURE_FOR_SESSION);
                        } else {
                            let _ = CGCancelDisplayConfiguration(cfg);
                        }
                    }
                }

                // 2. Keep prev_main at (0, 0) and park the virtual display to the far right of all
                //    existing displays so it acts as an extended space and never touches the main screen.
                if prev_main != 0 && prev_main != virt_id {
                    let mut max_right: i32 = 0;
                    let mut ids = [0u32; 16];
                    let mut count: u32 = 0;
                    if CGGetOnlineDisplayList(16, ids.as_mut_ptr(), &mut count) == K_CG_ERROR_SUCCESS {
                        for &d in &ids[..(count as usize).min(16)] {
                            if d == virt_id {
                                continue;
                            }
                            let b = CGDisplayBounds(d);
                            if b.size.width.is_finite() && b.size.width > 0.0 {
                                let right = (b.origin.x + b.size.width).round() as i32;
                                if right > max_right {
                                    max_right = right;
                                }
                            }
                        }
                    }
                    if max_right <= 0 {
                        let mb = CGDisplayBounds(prev_main);
                        max_right = mb.size.width.round().max(1920.0) as i32;
                    }

                    let mut cfg: CGDisplayConfigRef = std::ptr::null_mut();
                    if CGBeginDisplayConfiguration(&mut cfg) == K_CG_ERROR_SUCCESS && !cfg.is_null() {
                        let e1 = CGConfigureDisplayOrigin(cfg, prev_main, 0, 0);
                        let e2 = CGConfigureDisplayOrigin(cfg, virt_id, max_right, 0);
                        if e1 == K_CG_ERROR_SUCCESS && e2 == K_CG_ERROR_SUCCESS {
                            let _ = CGCompleteDisplayConfiguration(cfg, K_CG_CONFIGURE_FOR_SESSION);
                        } else {
                            let _ = CGCancelDisplayConfiguration(cfg);
                        }
                    }
                }
            }
        }
    }

    unsafe extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
        fn dispatch_release(object: *mut c_void);
    }

    struct AutoreleasePool(*mut c_void);
    impl AutoreleasePool {
        fn new() -> Self {
            Self(unsafe { objc_autoreleasePoolPush() })
        }
    }
    impl Drop for AutoreleasePool {
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) };
        }
    }

    fn cls(name: &str) -> Result<ObjcClass> {
        let c = CString::new(name)?;
        let ptr = unsafe { objc_getClass(c.as_ptr()) };
        ensure!(!ptr.is_null(), "CoreGraphics class {name} unavailable on this macOS version");
        Ok(ptr)
    }

    fn sel(name: &str) -> Result<ObjcSel> {
        let c = CString::new(name)?;
        let ptr = unsafe { sel_registerName(c.as_ptr()) };
        ensure!(!ptr.is_null(), "ObjC selector {name} unavailable");
        Ok(ptr)
    }

    unsafe fn msg0_id(t: ObjcId, s: ObjcSel) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s) }
    }
    unsafe fn msg0_void(t: ObjcId, s: ObjcSel) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s) };
    }
    unsafe fn msg0_u32(t: ObjcId, s: ObjcSel) -> u32 {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> u32 =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s) }
    }
    unsafe fn msg1_id_id(t: ObjcId, s: ObjcSel, a: ObjcId) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> ObjcId =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, a) }
    }
    unsafe fn msg1_id_bool(t: ObjcId, s: ObjcSel, a: ObjcId) -> bool {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> u8 =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, a) != 0 }
    }
    unsafe fn msg1_id_void(t: ObjcId, s: ObjcSel, a: ObjcId) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, a) };
    }
    unsafe fn msg1_u32_void(t: ObjcId, s: ObjcSel, a: u32) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, u32) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, a) };
    }
    unsafe fn msg1_size_void(t: ObjcId, s: ObjcSel, a: CGSize) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGSize) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, a) };
    }
    unsafe fn msg1_point_void(t: ObjcId, s: ObjcSel, a: CGPoint) {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGPoint) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, a) };
    }
    unsafe fn msg1_cstr_id(t: ObjcId, s: ObjcSel, a: *const c_char) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_char) -> ObjcId =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, a) }
    }
    unsafe fn msg3_mode_init(t: ObjcId, s: ObjcSel, w: usize, h: usize, hz: f64) -> ObjcId {
        let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize, usize, f64) -> ObjcId =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(t, s, w, h, hz) }
    }

    pub struct VirtualDisplayHandle {
        /// Retained CGVirtualDisplay ObjC instance; dropping releases it and removes the virtual monitor.
        display_obj: ObjcId,
        queue: *mut c_void,
        display_id: CGDirectDisplayID,
    }

    // CGVirtualDisplay is retained by handle and dropped cleanly when the display is destroyed.
    unsafe impl Send for VirtualDisplayHandle {}
    unsafe impl Sync for VirtualDisplayHandle {}

    impl VirtualDisplayHandle {
        pub fn create(name: &str, width: u32, height: u32, serial: u32) -> Result<Self> {
            let prev_main = unsafe { CGMainDisplayID() };
            let _pool = AutoreleasePool::new();
            let sel_alloc = sel("alloc")?;
            let sel_init = sel("init")?;

            // 1. CGVirtualDisplayDescriptor
            let desc_cls = cls("CGVirtualDisplayDescriptor")? as ObjcId;
            let desc = unsafe { msg0_id(msg0_id(desc_cls, sel_alloc), sel_init) };
            ensure!(!desc.is_null(), "failed to allocate CGVirtualDisplayDescriptor");

            let ns_cls = cls("NSString")? as ObjcId;
            let c_name = CString::new(name)?;
            let ns_name = unsafe { msg1_cstr_id(ns_cls, sel("stringWithUTF8String:")?, c_name.as_ptr()) };

            let q_label = CString::new(format!("dev.world.display.{serial}"))?;
            let queue = unsafe { dispatch_queue_create(q_label.as_ptr(), std::ptr::null()) };
            ensure!(!queue.is_null(), "dispatch_queue_create failed");

            let mm = CGSize {
                width: (f64::from(width) / 110.0) * 25.4,
                height: (f64::from(height) / 110.0) * 25.4,
            };

            unsafe {
                msg1_id_void(desc, sel("setName:")?, ns_name);
                msg1_u32_void(desc, sel("setMaxPixelsWide:")?, width);
                msg1_u32_void(desc, sel("setMaxPixelsHigh:")?, height);
                msg1_size_void(desc, sel("setSizeInMillimeters:")?, mm);
                msg1_u32_void(desc, sel("setVendorID:")?, 0x5752); // "WR"
                msg1_u32_void(desc, sel("setProductID:")?, 0x0001);
                msg1_u32_void(desc, sel("setSerialNum:")?, serial);
                msg1_point_void(desc, sel("setRedPrimary:")?, CGPoint { x: 0.6797, y: 0.3203 });
                msg1_point_void(desc, sel("setGreenPrimary:")?, CGPoint { x: 0.2559, y: 0.6983 });
                msg1_point_void(desc, sel("setBluePrimary:")?, CGPoint { x: 0.1494, y: 0.0557 });
                msg1_point_void(desc, sel("setWhitePoint:")?, CGPoint { x: 0.3125, y: 0.3291 });
                msg1_id_void(desc, sel("setQueue:")?, queue);
            }

            // 2. CGVirtualDisplay
            let disp_cls = cls("CGVirtualDisplay")? as ObjcId;
            let disp_alloc = unsafe { msg0_id(disp_cls, sel_alloc) };
            let display_obj = unsafe { msg1_id_id(disp_alloc, sel("initWithDescriptor:")?, desc) };
            unsafe { msg0_void(desc, sel("release")?) };
            if display_obj.is_null() {
                unsafe { dispatch_release(queue) };
                anyhow::bail!("CGVirtualDisplay initWithDescriptor: returned nil");
            }

            // 3. CGVirtualDisplayMode + CGVirtualDisplaySettings
            let mode_cls = cls("CGVirtualDisplayMode")? as ObjcId;
            let mode_alloc = unsafe { msg0_id(mode_cls, sel_alloc) };
            let mode = unsafe {
                msg3_mode_init(
                    mode_alloc,
                    sel("initWithWidth:height:refreshRate:")?,
                    width as usize,
                    height as usize,
                    60.0,
                )
            };
            let arr_cls = cls("NSArray")? as ObjcId;
            let modes_arr = unsafe { msg1_id_id(arr_cls, sel("arrayWithObject:")?, mode) };

            let settings_cls = cls("CGVirtualDisplaySettings")? as ObjcId;
            let settings = unsafe { msg0_id(msg0_id(settings_cls, sel_alloc), sel_init) };
            unsafe {
                msg1_u32_void(settings, sel("setHiDPI:")?, 0);
                msg1_id_void(settings, sel("setModes:")?, modes_arr);
            }

            let applied = unsafe { msg1_id_bool(display_obj, sel("applySettings:")?, settings) };
            unsafe {
                msg0_void(mode, sel("release")?);
                msg0_void(settings, sel("release")?);
            }
            if !applied {
                unsafe {
                    msg0_void(display_obj, sel("release")?);
                    dispatch_release(queue);
                }
                anyhow::bail!("CGVirtualDisplay applySettings: returned false");
            }

            let display_id = unsafe { msg0_u32(display_obj, sel("displayID")?) };
            ensure!(display_id != 0, "CGVirtualDisplay returned displayID 0");
            ensure_extended_and_preserve_main(prev_main, display_id);
            Ok(Self {
                display_obj,
                queue,
                display_id,
            })
        }

        pub fn display_id(&self) -> CGDirectDisplayID {
            self.display_id
        }
    }

    impl Drop for VirtualDisplayHandle {
        fn drop(&mut self) {
            if !self.display_obj.is_null() {
                if let Ok(rel) = sel("release") {
                    unsafe { msg0_void(self.display_obj, rel) };
                }
                self.display_obj = std::ptr::null_mut();
            }
            if !self.queue.is_null() {
                unsafe { dispatch_release(self.queue) };
                self.queue = std::ptr::null_mut();
            }
        }
    }

    pub fn display_bounds(display_id: CGDirectDisplayID) -> Option<(i32, i32, u32, u32)> {
        let b = unsafe { CGDisplayBounds(display_id) };
        if !b.size.width.is_finite() || !b.size.height.is_finite() || b.size.width < 1.0 || b.size.height < 1.0 {
            return None;
        }
        Some((
            b.origin.x.round() as i32,
            b.origin.y.round() as i32,
            b.size.width.round() as u32,
            b.size.height.round() as u32,
        ))
    }
}
