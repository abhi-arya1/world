#[cfg(target_os = "linux")]
use super::linux_xvfb::{alloc_free_tcp_port, launch_linux_in_display, spawn_linux_wm, which_bin};
#[cfg(target_os = "macos")]
use super::macos_vd as macos_virtual;
use super::egress_proxy::{BlockCallback, EgressProxyHandle};
use super::{
    CreateDisplayRequest, DisplayControl, DisplayDriver, DisplayInfo, DisplayInputRequest,
    DisplayInstance, compute_expires_at_ms, default_idle_ttl_secs, now_unix_ms,
};
use crate::platform::{CapturedImage, DesktopDriver};
use crate::types::{ImageFormatKind, WindowInfo};
#[cfg(target_os = "linux")]
use anyhow::Context;
use anyhow::{Result, anyhow, bail, ensure};
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::time::Duration;

pub struct DisplayManager {
    inner: Mutex<HashMap<String, Arc<Mutex<DisplayInstance>>>>,
    on_egress_block: Mutex<Option<BlockCallback>>,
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
            on_egress_block: Mutex::new(None),
            #[cfg(target_os = "linux")]
            next_display_num: Mutex::new(90),
            #[cfg(target_os = "macos")]
            next_serial: Mutex::new(1001),
        }
    }

    pub fn set_egress_block_callback(&self, cb: BlockCallback) {
        if let Ok(mut guard) = self.on_egress_block.lock() {
            *guard = Some(cb);
        }
    }

    pub fn has_displays(&self) -> bool {
        self.inner.lock().map(|m| !m.is_empty()).unwrap_or(false)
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
        let ttl_secs = req.ttl_secs.filter(|&s| s > 0);
        let idle_ttl_secs = match req.idle_ttl_secs {
            Some(0) => None,
            Some(v) => Some(v),
            None => {
                // If user explicitly passed ttl_secs = Some(0) ("--ttl 0" / no TTL), disable default idle TTL too
                if req.ttl_secs == Some(0) {
                    None
                } else {
                    default_idle_ttl_secs()
                }
            }
        };
        let expires_at = compute_expires_at_ms(now, now, ttl_secs, idle_ttl_secs);
        let on_block = self.on_egress_block.lock().ok().and_then(|g| g.clone());
        let egress_proxy = if !policy.allow_domains.is_empty() {
            Some(EgressProxyHandle::start(id.clone(), policy.clone(), on_block)?)
        } else {
            None
        };
        let egress_proxy_port = egress_proxy.as_ref().map(|p| p.port());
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
                egress_proxy_port,
                ttl_secs,
                idle_ttl_secs,
                expires_at,
                policy,
            };
            let inst = Arc::new(Mutex::new(DisplayInstance {
                info: info.clone(),
                xvfb: Some(child),
                wm,
                chrome_profile_dir,
                driver,
                egress_proxy,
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
                egress_proxy_port,
                ttl_secs,
                idle_ttl_secs,
                expires_at,
                policy,
            };
            let inst = Arc::new(Mutex::new(DisplayInstance {
                info: info.clone(),
                mac_virtual,
                driver,
                chrome_window_ids: Vec::new(),
                egress_proxy,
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
        let now = now_unix_ms();
        g.info.last_activity_ms = now;
        g.info.expires_at = compute_expires_at_ms(g.info.created_at_ms, now, g.info.ttl_secs, g.info.idle_ttl_secs);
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
            let now = now_unix_ms();
            g.info.last_activity_ms = now;
            g.info.expires_at = compute_expires_at_ms(g.info.created_at_ms, now, g.info.ttl_secs, g.info.idle_ttl_secs);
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
                if let Some(proxy_port) = g.info.egress_proxy_port {
                    let (msg, pid) = macos_virtual::launch_proxied_chrome_on_rect(
                        &g.info.id, target, proxy_port, ox, oy, rw, rh,
                    )?;
                    g.spawned_pids.push(pid);
                    let now = now_unix_ms();
                    g.info.last_activity_ms = now;
                    g.info.expires_at = compute_expires_at_ms(g.info.created_at_ms, now, g.info.ttl_secs, g.info.idle_ttl_secs);
                    g.info.last_action = Some(format!("open:{target}"));
                    return Ok(serde_json::json!({
                        "ok": true,
                        "id": g.info.id,
                        "display": display_ref,
                        "target": target,
                        "pid": pid,
                        "egress_proxy_port": proxy_port,
                        "message": msg,
                        "origin": [ox, oy],
                    }));
                }
                let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
                if std::path::Path::new(chrome).exists() {
                    if let Ok((msg, pid, win_id)) =
                        crate::platform::open_real_chrome_window_on_rect(target, ox, oy, rw, rh)
                    {
                        if let Some(wid) = win_id {
                            g.chrome_window_ids.push(wid);
                        }
                        let now = now_unix_ms();
                        g.info.last_activity_ms = now;
                        g.info.expires_at = compute_expires_at_ms(g.info.created_at_ms, now, g.info.ttl_secs, g.info.idle_ttl_secs);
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

        let now = now_unix_ms();
        g.info.last_activity_ms = now;
        g.info.expires_at = compute_expires_at_ms(g.info.created_at_ms, now, g.info.ttl_secs, g.info.idle_ttl_secs);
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

    /// Return the local egress allowlist proxy port for a display, if any.
    pub fn egress_proxy_port_for(&self, id: &str) -> Option<u16> {
        self.get_instance(id).ok()?.lock().ok()?.info.egress_proxy_port
    }

    /// Record activity on a display (refreshing `last_activity_ms` and recomputing `expires_at`).
    pub fn touch_activity(&self, id: &str, action: Option<&str>) {
        if let Ok(inst) = self.get_instance(id) {
            if let Ok(mut g) = inst.lock() {
                let now = now_unix_ms();
                g.info.last_activity_ms = now;
                g.info.expires_at = compute_expires_at_ms(
                    g.info.created_at_ms,
                    now,
                    g.info.ttl_secs,
                    g.info.idle_ttl_secs,
                );
                if let Some(a) = action {
                    g.info.last_action = Some(a.to_string());
                }
            }
        }
    }

    /// Remove and drop all displays whose `expires_at <= now_ms`. Returns `(info, reason)` for each reaped display.
    pub fn reap_expired(&self, now_ms: u64) -> Vec<(DisplayInfo, &'static str)> {
        let mut expired_ids: Vec<(String, &'static str)> = Vec::new();
        {
            let map = self.inner.lock().unwrap();
            for (id, inst) in map.iter() {
                if let Ok(g) = inst.lock() {
                    if let Some(exp) = g.info.expires_at {
                        if exp <= now_ms {
                            let reason = match g.info.ttl_secs.filter(|&s| s > 0) {
                                Some(ttl) if g.info.created_at_ms.saturating_add(ttl.saturating_mul(1000)) <= now_ms => "ttl_exceeded",
                                _ => "idle_timeout",
                            };
                            expired_ids.push((id.clone(), reason));
                        }
                    }
                }
            }
        }
        let mut reaped = Vec::with_capacity(expired_ids.len());
        for (id, reason) in expired_ids {
            if let Ok(info) = self.destroy(&id) {
                reaped.push((info, reason));
            }
        }
        reaped
    }
}

