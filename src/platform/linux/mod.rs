//! Native Linux X11 desktop driver (pure Rust x11rb: XTest, XGetImage, XFixes, EWMH, CLIPBOARD).

mod apps;
mod ax;
mod capture;
mod clipboard;
mod input;
mod windows;

use super::{CapturedImage, DesktopDriver, LumaSample, PlatformStatus, linux_atspi};
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::{Context, Result, bail, ensure};
use clipboard::ClipboardOwner;
use input::{build_keysym_map, key_token_to_keysym, modifier_keysym};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Keycode, Window};
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

pub(super) struct Atoms {
    pub(super) net_active_window: Atom,
    pub(super) net_client_list_stacking: Atom,
    pub(super) net_client_list: Atom,
    pub(super) net_wm_name: Atom,
    pub(super) wm_name: Atom,
    pub(super) net_wm_pid: Atom,
    pub(super) net_wm_window_type: Atom,
    pub(super) net_wm_window_type_desktop: Atom,
    pub(super) net_wm_window_type_dock: Atom,
    pub(super) at_spi_bus: Atom,
}

impl Atoms {
    fn intern(conn: &RustConnection) -> Result<Self> {
        let get = |n: &[u8]| -> Result<Atom> { Ok(conn.intern_atom(false, n)?.reply()?.atom) };
        Ok(Self {
            net_active_window: get(b"_NET_ACTIVE_WINDOW")?,
            net_client_list_stacking: get(b"_NET_CLIENT_LIST_STACKING")?,
            net_client_list: get(b"_NET_CLIENT_LIST")?,
            net_wm_name: get(b"_NET_WM_NAME")?,
            wm_name: Atom::from(AtomEnum::WM_NAME),
            net_wm_pid: get(b"_NET_WM_PID")?,
            net_wm_window_type: get(b"_NET_WM_WINDOW_TYPE")?,
            net_wm_window_type_desktop: get(b"_NET_WM_WINDOW_TYPE_DESKTOP")?,
            net_wm_window_type_dock: get(b"_NET_WM_WINDOW_TYPE_DOCK")?,
            at_spi_bus: get(b"AT_SPI_BUS")?,
        })
    }
}

pub(super) struct X11State {
    pub(super) conn: RustConnection,
    pub(super) root: Window,
    pub(super) width: u16,
    pub(super) height: u16,
    pub(super) atoms: Atoms,
    pub(super) keysym_map: HashMap<u32, (Keycode, bool)>,
    pub(super) shift_kc: Keycode,
    pub(super) has_xfixes: bool,
    clipboard: ClipboardOwner,
}

impl X11State {
    fn connect(display: &str) -> Result<Self> {
        let (conn, screen_num) = RustConnection::connect(Some(display))
            .with_context(|| format!("failed to connect to X11 display {display}"))?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;
        let atoms = Atoms::intern(&conn)?;
        let (keysym_map, shift_kc) = build_keysym_map(&conn)?;
        let has_xfixes = xfixes::query_version(&conn, 4, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some();
        let clipboard = ClipboardOwner::spawn(display)?;
        Ok(Self {
            conn,
            root,
            width,
            height,
            atoms,
            keysym_map,
            shift_kc,
            has_xfixes,
            clipboard,
        })
    }
}

pub struct Platform {
    pub(super) display: String,
    state: Arc<Mutex<Option<X11State>>>,
    cdp_port: Option<u16>,
}

impl Platform {
    pub fn connect(display: Option<&str>) -> Result<Self> {
        Self::connect_with_cdp_port(display, None)
    }

    pub fn connect_with_cdp_port(display: Option<&str>, cdp_port: Option<u16>) -> Result<Self> {
        let disp = display
            .map(str::to_string)
            .or_else(|| std::env::var("DISPLAY").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| ":0".to_string());
        // Try eager connect; if no X11 display is active yet, keep lazy so 'world server status' still works.
        let initial = X11State::connect(&disp).ok();
        Ok(Self {
            display: disp,
            state: Arc::new(Mutex::new(initial)),
            cdp_port,
        })
    }

    pub(super) fn resolve_cdp_port(&self, target_pid: Option<u32>, wins: &[WindowInfo]) -> Option<u16> {
        self.cdp_port
            .or_else(|| super::cdp::detect_port_for_windows(target_pid, wins))
    }

    pub(super) fn with_x11<T>(&self, f: impl FnOnce(&X11State) -> Result<T>) -> Result<T> {
        let mut guard = self.state.lock().map_err(|_| anyhow::anyhow!("X11 mutex poisoned"))?;
        if guard.is_none() {
            *guard = Some(X11State::connect(&self.display)?);
        }
        let res = f(guard.as_ref().unwrap());
        if let Err(ref e) = res {
            let msg = format!("{e:#}");
            if msg.contains("Connection") || msg.contains("Broken pipe") || msg.contains("EOF") || msg.contains("connection") || msg.contains("clipboard thread") {
                *guard = None;
            }
        }
        res
    }
}


impl DesktopDriver for Platform {
    fn status(&self) -> Result<PlatformStatus> {
        match self.with_x11(|x| Ok(((x.width, x.height), x.at_spi_bus_prop()))) {
            Ok((screen, bus_prop)) => Ok(PlatformStatus {
                platform: "linux-x11",
                screen,
                screen_recording: true,
                accessibility: linux_atspi::check_available(bus_prop),
            }),
            Err(_) => Ok(PlatformStatus {
                platform: "linux",
                screen: (0, 0),
                screen_recording: false,
                accessibility: false,
            }),
        }
    }

    fn capture(&self, max_width: u32, quality: u8, format: ImageFormatKind, region: Option<Rect>, draw_cursor: bool) -> Result<CapturedImage> {
        self.with_x11(|x| x.capture(max_width, quality, format, region, draw_cursor))
    }

    fn sample_luma(&self) -> Result<Option<LumaSample>> {
        self.with_x11(|x| x.sample_luma())
    }

    fn windows(&self) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
        self.with_x11(|x| x.list_windows())
    }

    fn pointer(&self) -> Option<PointerInfo> {
        self.with_x11(|x| {
            let Some((px, py, buttons_down, modifiers_down)) = x.pointer_pos() else {
                bail!("pointer query failed");
            };
            Ok(PointerInfo {
                x: px,
                y: py,
                cursor: x.cursor_name(),
                buttons_down,
                modifiers_down,
                hid_idle_ms: None,
            })
        })
        .ok()
    }

    fn focus(&self, id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
        self.with_x11(|x| x.focus_window(id, query))
    }

    fn open(&self, target: &str) -> Result<String> {
        self.open_target(target)
    }

    fn click(&self, x: i32, y: i32, button: u8, clicks: u8, modifiers: &[String]) -> Result<()> {
        self.with_x11(|s| {
            let held = s.press_mods(modifiers)?;
            let res = (|| -> Result<()> {
                let moved = s
                    .pointer_pos()
                    .map(|(px, py, _, _)| (px - x).abs() > 2 || (py - y).abs() > 2)
                    .unwrap_or(true);
                s.glide_to(x, y, false)?;
                // Let X11 / Chrome / GTK process EnterNotify + hover hit-testing before ButtonPress
                thread::sleep(Duration::from_millis(if moved { 45 } else { 15 }));
                let n = clicks.clamp(1, 3);
                for i in 0..n {
                    s.conn.xtest_fake_input(4, button, 0, s.root, 0, 0, 0)?;
                    s.conn.flush()?;
                    thread::sleep(Duration::from_millis(20));
                    s.conn.xtest_fake_input(5, button, 0, s.root, 0, 0, 0)?;
                    s.conn.sync()?;
                    if i + 1 < n {
                        thread::sleep(Duration::from_millis(40));
                    }
                }
                Ok(())
            })();
            s.release_mods(&held);
            res
        })
    }

    fn move_cursor(&self, x: i32, y: i32, instant: bool) -> Result<()> {
        self.with_x11(|s| s.glide_to(x, y, instant))
    }

    fn drag(&self, x1: i32, y1: i32, x2: i32, y2: i32, button: u8, ms: u32, modifiers: &[String]) -> Result<()> {
        self.with_x11(|s| {
            let held = s.press_mods(modifiers)?;
            let res = (|| -> Result<()> {
                s.glide_to(x1, y1, false)?;
                thread::sleep(Duration::from_millis(10));
                s.conn.xtest_fake_input(4, button, 0, s.root, 0, 0, 0)?;
                s.conn.sync()?;
                let drag_res = (|| -> Result<()> {
                    let steps = (ms / 10).clamp(8, 120);
                    let delay = u64::from(ms.clamp(40, 3000)) / u64::from(steps);
                    let max_x = i32::from(s.width.saturating_sub(1));
                    let max_y = i32::from(s.height.saturating_sub(1));
                    let sx1 = x1.clamp(0, max_x);
                    let sy1 = y1.clamp(0, max_y);
                    let sx2 = x2.clamp(0, max_x);
                    let sy2 = y2.clamp(0, max_y);
                    for i in 1..=steps {
                        let t = f64::from(i) / f64::from(steps);
                        let ease = if t < 0.5 { 2.0 * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(2) / 2.0 };
                        let px = (f64::from(sx1) + f64::from(sx2 - sx1) * ease).round() as i16;
                        let py = (f64::from(sy1) + f64::from(sy2 - sy1) * ease).round() as i16;
                        s.conn.xtest_fake_input(6, 0, 0, s.root, px, py, 0)?;
                        s.conn.flush()?;
                        thread::sleep(Duration::from_millis(delay.max(4)));
                    }
                    Ok(())
                })();
                let rel_res: Result<()> = s
                    .conn
                    .xtest_fake_input(5, button, 0, s.root, 0, 0, 0)
                    .map_err(anyhow::Error::from)
                    .and_then(|_| s.conn.sync().map_err(anyhow::Error::from));
                drag_res?;
                rel_res?;
                Ok(())
            })();
            s.release_mods(&held);
            res
        })
    }

    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, modifiers: &[String]) -> Result<()> {
        self.with_x11(|s| {
            let held = s.press_mods(modifiers)?;
            let res = (|| -> Result<()> {
                let moved = s
                    .pointer_pos()
                    .map(|(px, py, _, _)| (px - x).abs() > 2 || (py - y).abs() > 2)
                    .unwrap_or(true);
                s.glide_to(x, y, false)?;
                thread::sleep(Duration::from_millis(if moved { 45 } else { 15 }));
                if dy != 0 {
                    let btn = if dy > 0 { 5 } else { 4 };
                    for _ in 0..dy.unsigned_abs().min(60) {
                        s.conn.xtest_fake_input(4, btn, 0, s.root, 0, 0, 0)?;
                        s.conn.xtest_fake_input(5, btn, 0, s.root, 0, 0, 0)?;
                        s.conn.flush()?;
                        thread::sleep(Duration::from_millis(8));
                    }
                }
                if dx != 0 {
                    let btn = if dx > 0 { 7 } else { 6 };
                    for _ in 0..dx.unsigned_abs().min(60) {
                        s.conn.xtest_fake_input(4, btn, 0, s.root, 0, 0, 0)?;
                        s.conn.xtest_fake_input(5, btn, 0, s.root, 0, 0, 0)?;
                        s.conn.flush()?;
                        thread::sleep(Duration::from_millis(8));
                    }
                }
                s.conn.sync()?;
                Ok(())
            })();
            s.release_mods(&held);
            res
        })
    }

    fn key(&self, combo: &str, count: u8) -> Result<()> {
        self.with_x11(|s| s.key_combo(combo, count))
    }

    fn key_hold(&self, key: &str, ms: u64) -> Result<()> {
        self.with_x11(|s| {
            let trimmed = key.trim();
            ensure!(!trimmed.is_empty(), "empty key");
            let mut held_kcs: Vec<Keycode> = Vec::new();
            let parts: Vec<&str> = if trimmed == "+" {
                vec!["plus"]
            } else {
                trimmed.split('+').map(str::trim).filter(|p| !p.is_empty()).collect()
            };
            // Resolve all tokens before sending any KeyPress
            for tok in parts {
                let ksym = modifier_keysym(tok)
                    .or_else(|| key_token_to_keysym(tok))
                    .with_context(|| format!("unknown key {tok:?} in {key:?}"))?;
                let (kc, _) = s.keysym_map.get(&ksym).copied()
                    .with_context(|| format!("unmapped key {tok:?} in {key:?}"))?;
                if !held_kcs.contains(&kc) {
                    held_kcs.push(kc);
                }
            }
            let mut pressed = Vec::with_capacity(held_kcs.len());
            for kc in held_kcs {
                if let Err(e) = s.conn.xtest_fake_input(2, kc, 0, s.root, 0, 0, 0).and_then(|_| s.conn.flush()) {
                    s.release_mods(&pressed);
                    return Err(e.into());
                }
                pressed.push(kc);
            }
            let _ = s.conn.sync();
            thread::sleep(Duration::from_millis(ms.clamp(20, 5000)));
            s.release_mods(&pressed);
            Ok(())
        })
    }

    fn type_text(&self, text: &str, enter: bool) -> Result<()> {
        self.with_x11(|s| s.type_text(text, enter))
    }

    fn paste_text(&self, text: &str, enter: bool) -> Result<()> {
        self.with_x11(|s| s.paste_text(text, enter))
    }

    fn clipboard_get(&self) -> Result<String> {
        self.with_x11(|s| s.clipboard.get())
    }

    fn clipboard_set(&self, text: &str) -> Result<()> {
        self.with_x11(|s| s.clipboard.set(text))
    }

    fn ax_controls(&self, query: Option<&str>, window_id: Option<u32>) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)> {
        self.ax_controls_impl(query, window_id)
    }

    fn ax_press(&self, id: &str, window_id: Option<u32>) -> Result<bool> {
        self.ax_press_impl(id, window_id)
    }

    fn ax_fill(&self, id: &str, text: &str, enter: bool, window_id: Option<u32>) -> Result<String> {
        self.ax_fill_impl(id, text, enter, window_id)
    }

    fn ax_text(&self, window_id: Option<u32>, max_chars: usize) -> Result<Option<String>> {
        self.ax_text_impl(window_id, max_chars)
    }
}
