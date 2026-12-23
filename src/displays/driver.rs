#[cfg(target_os = "linux")]
use super::linux_xvfb::launch_linux_in_display;
#[cfg(target_os = "macos")]
use super::macos_vd as macos_virtual;
use super::{DisplayControl, DisplayInstance, compute_expires_at_ms, now_unix_ms};
use crate::platform::{CapturedImage, DesktopDriver, LumaSample, PlatformStatus};
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::{Result, bail, ensure};
use std::sync::{Arc, Mutex};

/// Full `DesktopDriver` implementation scoped to a single virtual display.
///
/// - On **Linux**, every operation runs directly against the display's isolated Xvfb `Platform` driver.
/// - On **macOS**, captures, luma sampling, pointer coordinates, window listing, and AX hit-testing
///   are scoped to the display's `CGDirectDisplayID` and translated between display-local and global
///   Quartz coordinates automatically.
/// - All mutating agent actions are blocked when `DisplayControl::Human` (Take Over) is active.
pub(super) struct DisplayDriver {
    pub(super) inst: Arc<Mutex<DisplayInstance>>,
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
        let now = now_unix_ms();
        g.info.last_activity_ms = now;
        g.info.expires_at = compute_expires_at_ms(
            g.info.created_at_ms,
            now,
            g.info.ttl_secs,
            g.info.idle_ttl_secs,
        );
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
    pub(super) fn mac_target_pid(g: &DisplayInstance) -> Result<u32> {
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
        #[cfg(target_os = "linux")]
        {
            let w = g.info.width;
            let h = g.info.height;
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
                if let Some(proxy_port) = g.info.egress_proxy_port {
                    let (msg, pid) = macos_virtual::launch_proxied_chrome_on_rect(
                        &g.info.id, target, proxy_port, ox, oy, rw, rh,
                    )?;
                    g.spawned_pids.push(pid);
                    Self::note_action(&mut g, &format!("open:{target}"));
                    return Ok(msg);
                }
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

