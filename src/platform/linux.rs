//! Native Linux X11 desktop driver (pure Rust x11rb: XTest, XGetImage, XFixes, EWMH, CLIPBOARD).
use super::{CapturedImage, DesktopDriver, LumaSample, PlatformStatus, linux_atspi};
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::{Context, Result, bail, ensure};
use image::{RgbImage, imageops::FilterType};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{self, ConnectionExt as XFixesExt};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageData, ClientMessageEvent, ConnectionExt, CreateWindowAux,
    EventMask, ImageFormat, Keycode, MapState, PropMode, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

const LUMA_STEP: u32 = 4;

// ---------------------------------------------------------------------------
// In-process pure-Rust X11 CLIPBOARD selection owner
// ---------------------------------------------------------------------------

enum ClipboardCmd {
    Set { bytes: Vec<u8>, ack: mpsc::Sender<Result<()>> },
    Get { ack: mpsc::Sender<Result<String>> },
}

struct ClipboardOwner {
    tx: mpsc::Sender<ClipboardCmd>,
}

impl ClipboardOwner {
    fn spawn(display: &str) -> Result<Self> {
        let disp = display.to_string();
        let (tx, rx) = mpsc::channel::<ClipboardCmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        thread::Builder::new()
            .name("world-x11-clipboard".into())
            .spawn(move || {
                let init = (|| -> Result<_> {
                    let (conn, screen_num) = RustConnection::connect(Some(&disp))?;
                    let root = conn.setup().roots[screen_num].root;
                    let win = conn.generate_id()?;
                    conn.create_window(
                        x11rb::COPY_DEPTH_FROM_PARENT,
                        win,
                        root,
                        0, 0, 1, 1, 0,
                        WindowClass::INPUT_ONLY,
                        0,
                        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
                    )?;
                    let intern = |n: &[u8]| -> Result<Atom> {
                        Ok(conn.intern_atom(false, n)?.reply()?.atom)
                    };
                    let clipboard = intern(b"CLIPBOARD")?;
                    let targets = intern(b"TARGETS")?;
                    let utf8 = intern(b"UTF8_STRING")?;
                    let text_plain = intern(b"text/plain;charset=utf-8")?;
                    let prop = intern(b"WORLD_CLIPBOARD_PROP")?;
                    let incr = intern(b"INCR")?;
                    conn.flush()?;
                    Ok((conn, win, clipboard, targets, utf8, text_plain, prop, incr))
                })();
                let (conn, win, clipboard, targets, utf8, text_plain, prop, incr) = match init {
                    Ok(v) => {
                        let _ = ready_tx.send(Ok(()));
                        v
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let mut payload: Vec<u8> = Vec::new();
                loop {
                    loop {
                        match rx.try_recv() {
                            Ok(ClipboardCmd::Set { bytes, ack }) => {
                                payload = bytes;
                                let r = conn
                                    .set_selection_owner(win, clipboard, x11rb::CURRENT_TIME)
                                    .and_then(|_| conn.flush())
                                    .map_err(anyhow::Error::from);
                                let _ = ack.send(r);
                            }
                            Ok(ClipboardCmd::Get { ack }) => {
                                let res = read_x11_clipboard_selection(
                                    &conn, win, clipboard, targets, utf8, text_plain, prop, incr, &payload,
                                );
                                let _ = ack.send(res);
                            }
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => return,
                        }
                    }
                    loop {
                        match conn.poll_for_event() {
                            Ok(Some(Event::SelectionRequest(req))) => {
                                handle_selection_request(
                                    &conn, &req, clipboard, targets, utf8, text_plain, &payload,
                                );
                            }
                            Ok(Some(_)) => continue,
                            Ok(None) => break,
                            Err(_) => return,
                        }
                    }
                    thread::sleep(Duration::from_millis(4));
                }
            })?;
        ready_rx.recv().context("clipboard thread failed")??;
        Ok(Self { tx })
    }

    fn set(&self, text: &str) -> Result<()> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(ClipboardCmd::Set { bytes: text.as_bytes().to_vec(), ack: ack_tx })
            .map_err(|_| anyhow::anyhow!("clipboard thread exited"))?;
        ack_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| anyhow::anyhow!("clipboard thread ack timed out"))?
    }

    fn get(&self) -> Result<String> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(ClipboardCmd::Get { ack: ack_tx })
            .map_err(|_| anyhow::anyhow!("clipboard thread exited"))?;
        ack_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| anyhow::anyhow!("clipboard thread get timed out"))?
    }
}

/// Pure-Rust X11 CLIPBOARD selection reader (handles own-ownership, UTF8_STRING/text/plain/STRING, and INCR transfers).
fn read_x11_clipboard_selection(
    conn: &RustConnection,
    win: Window,
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    text_plain: Atom,
    prop: Atom,
    incr: Atom,
    own_payload: &[u8],
) -> Result<String> {
    let owner = conn.get_selection_owner(clipboard)?.reply()?.owner;
    if owner == x11rb::NONE {
        return Ok(String::new());
    }
    if owner == win {
        return Ok(String::from_utf8_lossy(own_payload).into_owned());
    }

    let candidate_targets = [utf8, text_plain, Atom::from(AtomEnum::STRING)];
    for &target in &candidate_targets {
        let _ = conn.delete_property(win, prop);
        conn.convert_selection(win, clipboard, target, prop, x11rb::CURRENT_TIME)?;
        conn.flush()?;

        let deadline = Instant::now() + Duration::from_millis(600);
        let mut notified_prop: Option<Atom> = None;
        while Instant::now() < deadline {
            match conn.poll_for_event()? {
                Some(Event::SelectionRequest(req)) => {
                    handle_selection_request(conn, &req, clipboard, targets, utf8, text_plain, own_payload);
                }
                Some(Event::SelectionNotify(ev)) if ev.selection == clipboard => {
                    notified_prop = Some(ev.property);
                    break;
                }
                Some(_) => continue,
                None => thread::sleep(Duration::from_millis(3)),
            }
        }

        let Some(p) = notified_prop else {
            continue;
        };
        if p == Atom::from(AtomEnum::NONE) {
            continue;
        }

        let reply = conn.get_property(true, win, p, AtomEnum::ANY, 0, 1024 * 1024)?.reply()?;
        if reply.type_ == incr {
            let mut acc = Vec::new();
            let incr_deadline = Instant::now() + Duration::from_millis(2000);
            while Instant::now() < incr_deadline {
                match conn.poll_for_event()? {
                    Some(Event::SelectionRequest(req)) => {
                        handle_selection_request(conn, &req, clipboard, targets, utf8, text_plain, own_payload);
                    }
                    Some(Event::PropertyNotify(pe))
                        if pe.window == win
                            && pe.atom == p
                            && pe.state == x11rb::protocol::xproto::Property::NEW_VALUE =>
                    {
                        let chunk = conn.get_property(true, win, p, AtomEnum::ANY, 0, 1024 * 1024)?.reply()?;
                        if chunk.value.is_empty() {
                            break;
                        }
                        acc.extend_from_slice(&chunk.value);
                        if acc.len() > 8 * 1024 * 1024 {
                            break;
                        }
                    }
                    Some(_) => continue,
                    None => thread::sleep(Duration::from_millis(3)),
                }
            }
            return Ok(String::from_utf8_lossy(&acc).into_owned());
        }
        return Ok(String::from_utf8_lossy(&reply.value).into_owned());
    }
    Ok(String::new())
}

fn handle_selection_request(
    conn: &RustConnection,
    req: &SelectionRequestEvent,
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    text_plain: Atom,
    payload: &[u8],
) {
    let mut property = if req.property == Atom::from(AtomEnum::NONE) {
        req.target
    } else {
        req.property
    };
    if req.selection != clipboard {
        property = Atom::from(AtomEnum::NONE);
    } else if req.target == targets {
        let supported = [targets, utf8, text_plain, Atom::from(AtomEnum::STRING)];
        if conn
            .change_property32(PropMode::REPLACE, req.requestor, property, AtomEnum::ATOM, &supported)
            .is_err()
        {
            property = Atom::from(AtomEnum::NONE);
        }
    } else if req.target == utf8
        || req.target == text_plain
        || req.target == Atom::from(AtomEnum::STRING)
    {
        if conn
            .change_property8(PropMode::REPLACE, req.requestor, property, req.target, payload)
            .is_err()
        {
            property = Atom::from(AtomEnum::NONE);
        }
    } else {
        property = Atom::from(AtomEnum::NONE);
    }
    let notify = SelectionNotifyEvent {
        response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: req.time,
        requestor: req.requestor,
        selection: req.selection,
        target: req.target,
        property,
    };
    let _ = conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
    let _ = conn.flush();
}

// ---------------------------------------------------------------------------
// X11 Engine
// ---------------------------------------------------------------------------

struct Atoms {
    net_active_window: Atom,
    net_client_list_stacking: Atom,
    net_client_list: Atom,
    net_wm_name: Atom,
    wm_name: Atom,
    net_wm_pid: Atom,
    net_wm_window_type: Atom,
    net_wm_window_type_desktop: Atom,
    net_wm_window_type_dock: Atom,
    at_spi_bus: Atom,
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

struct X11State {
    conn: RustConnection,
    root: Window,
    width: u16,
    height: u16,
    atoms: Atoms,
    keysym_map: HashMap<u32, (Keycode, bool)>,
    shift_kc: Keycode,
    has_xfixes: bool,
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

    fn pointer_pos(&self) -> Option<(i32, i32, bool, bool)> {
        let q = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        let m = u16::from(q.mask);
        let buttons = (m & (0x100 | 0x200 | 0x400)) != 0;
        let mods = (m & (0x1 | 0x4 | 0x8 | 0x40)) != 0;
        Some((i32::from(q.root_x), i32::from(q.root_y), buttons, mods))
    }

    fn cursor_name(&self) -> Option<String> {
        if !self.has_xfixes {
            return None;
        }
        let img = self.conn.xfixes_get_cursor_image_and_name().ok()?.reply().ok()?;
        let name = String::from_utf8_lossy(&img.name).trim().to_string();
        (!name.is_empty()).then_some(name)
    }

    fn glide_to(&self, tx: i32, ty: i32, instant: bool) -> Result<()> {
        let cx = tx.clamp(0, i32::from(self.width).saturating_sub(1));
        let cy = ty.clamp(0, i32::from(self.height).saturating_sub(1));
        if instant || std::env::var_os("WORLD_INSTANT_CURSOR").is_some() {
            self.conn.xtest_fake_input(6, 0, 0, self.root, cx as i16, cy as i16, 0)?;
            self.conn.sync()?;
            return Ok(());
        }
        let Some((sx, sy, _, _)) = self.pointer_pos() else {
            self.conn.xtest_fake_input(6, 0, 0, self.root, cx as i16, cy as i16, 0)?;
            self.conn.sync()?;
            return Ok(());
        };
        let dx = f64::from(cx - sx);
        let dy = f64::from(cy - sy);
        let dist = dx.hypot(dy);
        if dist < 6.0 {
            self.conn.xtest_fake_input(6, 0, 0, self.root, cx as i16, cy as i16, 0)?;
            self.conn.sync()?;
            return Ok(());
        }
        let steps = ((dist / 45.0).ceil() as u32).clamp(4, 16);
        let step_ms = (100 / u64::from(steps)).clamp(4, 10);
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let ease = 1.0 - (1.0 - t).powi(3);
            let px = (f64::from(sx) + dx * ease).round() as i16;
            let py = (f64::from(sy) + dy * ease).round() as i16;
            self.conn.xtest_fake_input(6, 0, 0, self.root, px, py, 0)?;
            self.conn.flush()?;
            if i < steps {
                thread::sleep(Duration::from_millis(step_ms));
            }
        }
        self.conn.sync()?;
        Ok(())
    }

    fn press_mods(&self, modifiers: &[String]) -> Result<Vec<Keycode>> {
        // Validate and resolve every modifier before pressing any so a bad token never leaks a held key.
        let mut to_press = Vec::new();
        for raw in modifiers {
            let t = raw.trim();
            if t.is_empty() { continue; }
            let sym = modifier_keysym(t).with_context(|| format!("unknown modifier {t:?}"))?;
            let (kc, _) = self.keysym_map.get(&sym).copied()
                .with_context(|| format!("unmapped X11 modifier {t:?}"))?;
            if !to_press.contains(&kc) {
                to_press.push(kc);
            }
        }
        let mut held = Vec::with_capacity(to_press.len());
        for kc in to_press {
            if let Err(e) = self.conn.xtest_fake_input(2, kc, 0, self.root, 0, 0, 0).and_then(|_| self.conn.flush()) {
                self.release_mods(&held);
                return Err(e.into());
            }
            held.push(kc);
            thread::sleep(Duration::from_millis(5));
        }
        Ok(held)
    }

    fn release_mods(&self, held: &[Keycode]) {
        for &kc in held.iter().rev() {
            let _ = self.conn.xtest_fake_input(3, kc, 0, self.root, 0, 0, 0);
            let _ = self.conn.flush();
            thread::sleep(Duration::from_millis(4));
        }
        let _ = self.conn.sync();
    }

    fn window_title(&self, win: Window) -> String {
        for atom in [self.atoms.net_wm_name, self.atoms.wm_name] {
            if let Ok(c) = self.conn.get_property(false, win, atom, AtomEnum::ANY, 0, 512) {
                if let Ok(r) = c.reply() {
                    let s = String::from_utf8_lossy(&r.value).trim_matches('\0').trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
        }
        String::new()
    }

    fn window_app(&self, win: Window) -> String {
        if let Ok(c) = self.conn.get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256) {
            if let Ok(r) = c.reply() {
                let raw = String::from_utf8_lossy(&r.value);
                if let Some(last) = raw.split('\0').filter(|s| !s.is_empty()).last() {
                    return last.to_string();
                }
            }
        }
        String::new()
    }

    fn window_pid(&self, win: Window) -> u32 {
        self.conn
            .get_property(false, win, self.atoms.net_wm_pid, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32()?.next())
            .unwrap_or(0)
    }

    fn window_bounds(&self, win: Window) -> Option<Rect> {
        let geom = self.conn.get_geometry(win).ok()?.reply().ok()?;
        let trans = self.conn.translate_coordinates(win, self.root, 0, 0).ok()?.reply().ok()?;
        let r = Rect {
            x: i32::from(trans.dst_x),
            y: i32::from(trans.dst_y),
            w: i32::from(geom.width),
            h: i32::from(geom.height),
        };
        r.is_valid().then_some(r)
    }

    fn is_desktop_or_dock(&self, win: Window) -> bool {
        let Ok(c) = self.conn.get_property(false, win, self.atoms.net_wm_window_type, AtomEnum::ATOM, 0, 8) else {
            return false;
        };
        let Ok(r) = c.reply() else { return false };
        r.value32().is_some_and(|mut it| {
            it.any(|a| a == self.atoms.net_wm_window_type_desktop || a == self.atoms.net_wm_window_type_dock)
        })
    }

    fn active_xid(&self) -> Option<Window> {
        self.conn
            .get_property(false, self.root, self.atoms.net_active_window, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .filter(|id| *id != 0)
    }

    fn list_windows(&self) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
        let mut active_id = self.active_xid();
        let mut ids: Vec<Window> = Vec::new();
        let mut from_query_tree = false;
        for atom in [self.atoms.net_client_list_stacking, self.atoms.net_client_list] {
            if let Ok(c) = self.conn.get_property(false, self.root, atom, AtomEnum::WINDOW, 0, 1024) {
                if let Ok(r) = c.reply() {
                    if let Some(iter) = r.value32() {
                        ids = iter.collect();
                        if atom == self.atoms.net_client_list_stacking {
                            ids.reverse(); // topmost first
                        }
                        if !ids.is_empty() {
                            break;
                        }
                    }
                }
            }
        }
        if ids.is_empty() {
            // Fallback for Xvfb / WM-less displays (or before a newly spawned WM populates EWMH):
            // walk top-level children of root in reverse stacking order (topmost first).
            if let Some(tree) = self.conn.query_tree(self.root).ok().and_then(|c| c.reply().ok()) {
                ids = tree.children;
                ids.reverse();
                from_query_tree = true;
            }
            if active_id.is_none() {
                if let Some(focus) = self.conn.get_input_focus().ok().and_then(|c| c.reply().ok()) {
                    if focus.focus != 0 && focus.focus != self.root {
                        active_id = Some(focus.focus);
                    }
                }
            }
        }
        let mut out = Vec::new();
        let mut active = None;
        for w in ids {
            if self.is_desktop_or_dock(w) { continue; }
            let attrs = self.conn.get_window_attributes(w)
                .ok()
                .and_then(|c| c.reply().ok());
            if from_query_tree {
                let Some(ref a) = attrs else { continue };
                if a.map_state != MapState::VIEWABLE || a.override_redirect {
                    continue;
                }
            }
            let minimized = attrs.is_none_or(|a| a.map_state != MapState::VIEWABLE);
            let Some(bounds) = self.window_bounds(w) else { continue };
            if from_query_tree && (bounds.w <= 1 || bounds.h <= 1) {
                continue;
            }
            let app = self.window_app(w);
            let title = self.window_title(w);
            let title = if title.is_empty() { app.clone() } else { title };
            let is_active = active_id == Some(w);
            let info = WindowInfo {
                id: w,
                pid: self.window_pid(w),
                app,
                title,
                bounds,
                active: is_active,
                minimized,
                layer: None,
            };
            if is_active {
                active = Some(info.clone());
            }
            out.push(info);
        }
        if active.is_none() && from_query_tree {
            if let Some(first) = out.first_mut() {
                first.active = true;
                active = Some(first.clone());
            }
        }
        Ok((active, out))
    }

    fn focus_window(&self, id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
        let (_, wins) = self.list_windows()?;
        let target = if let Some(wid) = id {
            wins.iter().find(|w| w.id == wid).cloned()
        } else if let Some(q) = query {
            let needle = q.trim().to_ascii_lowercase();
            wins.iter()
                .find(|w| {
                    w.title.to_ascii_lowercase().contains(&needle)
                        || w.app.to_ascii_lowercase().contains(&needle)
                })
                .cloned()
        } else {
            bail!("focus requires either a window id or query");
        };
        let Some(t) = target else {
            bail!("no matching window found");
        };
        let ev = ClientMessageEvent {
            response_type: x11rb::protocol::xproto::CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: t.id,
            type_: self.atoms.net_active_window,
            data: ClientMessageData::from([2u32, x11rb::CURRENT_TIME, 0, 0, 0]),
        };
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = self.conn.send_event(false, self.root, mask, ev);
        let _ = self.conn.set_input_focus(x11rb::protocol::xproto::InputFocus::POINTER_ROOT, t.id, x11rb::CURRENT_TIME);
        self.conn.sync()?;
        thread::sleep(Duration::from_millis(50));
        let (active, _) = self.list_windows()?;
        Ok(active)
    }

    fn at_spi_bus_prop(&self) -> Option<String> {
        let reply = self
            .conn
            .get_property(false, self.root, self.atoms.at_spi_bus, AtomEnum::ANY, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        if reply.value.is_empty() {
            return None;
        }
        let s = String::from_utf8_lossy(&reply.value)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        (!s.is_empty()).then_some(s)
    }

    fn capture(&self, max_width: u32, quality: u8, format: ImageFormatKind, region: Option<Rect>, draw_cursor: bool) -> Result<CapturedImage> {
        let crop = region.map(|r| {
            let x = r.x.clamp(0, i32::from(self.width).saturating_sub(1));
            let y = r.y.clamp(0, i32::from(self.height).saturating_sub(1));
            Rect {
                x,
                y,
                w: r.w.clamp(1, i32::from(self.width) - x),
                h: r.h.clamp(1, i32::from(self.height) - y),
            }
        });
        let (rx, ry, rw, rh) = match crop {
            Some(r) => (r.x as i16, r.y as i16, r.w as u16, r.h as u16),
            None => (0, 0, self.width, self.height),
        };
        let reply = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, rx, ry, rw, rh, u32::MAX)?.reply()?;
        let data = reply.data;
        let logical_w = u32::from(rw);
        let logical_h = u32::from(rh);
        let pixels = (logical_w as usize) * (logical_h as usize);
        let bpp = (data.len() / pixels.max(1)).max(3);
        let mut rgb = Vec::with_capacity(pixels * 3);
        for px in data.chunks_exact(bpp).take(pixels) {
            rgb.push(px[2]);
            rgb.push(px[1]);
            rgb.push(px[0]);
        }
        rgb.resize(pixels * 3, 0);
        let mut img = RgbImage::from_raw(logical_w, logical_h, rgb).context("failed to assemble X11 RGB image")?;
        if max_width > 0 && img.width() > max_width {
            let new_h = ((u64::from(img.height()) * u64::from(max_width)) / u64::from(img.width())).max(1) as u32;
            img = image::imageops::resize(&img, max_width, new_h, FilterType::Triangle);
        }
        let scale_x = (logical_w as f32) / (img.width().max(1) as f32);
        let scale_y = (logical_h as f32) / (img.height().max(1) as f32);
        if draw_cursor {
            if let Some((px, py, _, _)) = self.pointer_pos() {
                super::draw_cursor_overlay(&mut img, (px, py), crop, scale_x, scale_y);
            }
        }
        let mut buf = Vec::with_capacity(64 * 1024);
        match format {
            ImageFormatKind::Jpeg => {
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality.clamp(30, 95))
                    .encode_image(&img)?;
            }
            ImageFormatKind::Png => {
                use image::ImageEncoder;
                image::codecs::png::PngEncoder::new(&mut buf)
                    .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgb8)?;
            }
        }
        Ok(CapturedImage {
            bytes: buf,
            width: img.width(),
            height: img.height(),
            scale_x,
            scale_y,
            format,
            region: crop,
        })
    }

    fn sample_luma(&self) -> Result<Option<LumaSample>> {
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, self.width, self.height, u32::MAX)?
            .reply()?;
        let data = reply.data;
        let w = u32::from(self.width);
        let h = u32::from(self.height);
        let bpp = (data.len() / ((w as usize) * (h as usize)).max(1)).max(3);
        let sw = w.div_ceil(LUMA_STEP);
        let sh = h.div_ceil(LUMA_STEP);
        let mut luma = Vec::with_capacity((sw * sh) as usize);
        let mut y = 0u32;
        while y < h {
            let row = (y as usize) * (w as usize);
            let mut x = 0u32;
            while x < w {
                let idx = (row + x as usize) * bpp;
                if idx + 2 < data.len() {
                    let b = u32::from(data[idx]);
                    let g = u32::from(data[idx + 1]);
                    let r = u32::from(data[idx + 2]);
                    luma.push(((r * 77 + g * 150 + b * 29) >> 8) as u8);
                } else {
                    luma.push(0);
                }
                x += LUMA_STEP;
            }
            y += LUMA_STEP;
        }
        Ok(Some(LumaSample { width: sw, height: sh, luma }))
    }

    fn key_combo(&self, combo: &str, count: u8) -> Result<()> {
        let trimmed = combo.trim();
        ensure!(!trimmed.is_empty(), "empty key combo");
        let parts: Vec<&str> = if trimmed == "+" {
            vec!["plus"]
        } else if let Some(prefix) = trimmed.strip_suffix("++") {
            let mut v: Vec<&str> = prefix.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
            v.push("plus");
            v
        } else {
            trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()).collect()
        };
        let mut mods = Vec::new();
        let mut keys = Vec::new();
        for p in parts {
            if let Some(msym) = modifier_keysym(p) {
                let (kc, _) = self.keysym_map.get(&msym).copied()
                    .with_context(|| format!("unmapped modifier {p:?}"))?;
                if !mods.contains(&kc) { mods.push(kc); }
            } else {
                let ksym = key_token_to_keysym(p)
                    .with_context(|| format!("unknown key token {p:?}"))?;
                let (kc, shift) = self.keysym_map.get(&ksym).copied()
                    .with_context(|| format!("unmapped key {p:?}"))?;
                if shift && self.shift_kc != 0 && !mods.contains(&self.shift_kc) {
                    mods.push(self.shift_kc);
                }
                keys.push(kc);
            }
        }
        for _ in 0..count.clamp(1, 50) {
            for &kc in &mods {
                self.conn.xtest_fake_input(2, kc, 0, self.root, 0, 0, 0)?;
                self.conn.flush()?;
                thread::sleep(Duration::from_millis(5));
            }
            for &kc in &keys {
                self.conn.xtest_fake_input(2, kc, 0, self.root, 0, 0, 0)?;
                self.conn.flush()?;
                thread::sleep(Duration::from_millis(8));
            }
            for &kc in keys.iter().rev() {
                self.conn.xtest_fake_input(3, kc, 0, self.root, 0, 0, 0)?;
                self.conn.flush()?;
                thread::sleep(Duration::from_millis(5));
            }
            for &kc in mods.iter().rev() {
                self.conn.xtest_fake_input(3, kc, 0, self.root, 0, 0, 0)?;
                self.conn.flush()?;
                thread::sleep(Duration::from_millis(4));
            }
            self.conn.sync()?;
            thread::sleep(Duration::from_millis(12));
        }
        Ok(())
    }

    fn type_text(&self, text: &str, enter: bool) -> Result<()> {
        for ch in text.chars() {
            let sym = char_to_keysym(ch);
            if let Some(&(kc, shift)) = self.keysym_map.get(&sym) {
                let use_shift = shift && self.shift_kc != 0;
                if use_shift {
                    self.conn.xtest_fake_input(2, self.shift_kc, 0, self.root, 0, 0, 0)?;
                    self.conn.flush()?;
                    thread::sleep(Duration::from_millis(2));
                }
                self.conn.xtest_fake_input(2, kc, 0, self.root, 0, 0, 0)?;
                self.conn.flush()?;
                thread::sleep(Duration::from_millis(4));
                self.conn.xtest_fake_input(3, kc, 0, self.root, 0, 0, 0)?;
                if use_shift {
                    self.conn.xtest_fake_input(3, self.shift_kc, 0, self.root, 0, 0, 0)?;
                }
                self.conn.sync()?;
                thread::sleep(Duration::from_millis(4));
            } else {
                // Seamless Unicode fallback via clipboard paste for non-ASCII chars
                let mut s = String::new();
                s.push(ch);
                self.paste_text(&s, false)?;
            }
        }
        if enter {
            self.key_combo("enter", 1)?;
        }
        Ok(())
    }

    fn paste_text(&self, text: &str, enter: bool) -> Result<()> {
        let prev = self.clipboard.get().ok();
        self.clipboard.set(text)?;
        thread::sleep(Duration::from_millis(16));
        let res = (|| -> Result<()> {
            self.key_combo("ctrl+v", 1)?;
            thread::sleep(Duration::from_millis(50));
            if enter {
                self.key_combo("enter", 1)?;
            }
            Ok(())
        })();
        if let Some(old) = prev {
            if !old.is_empty() && old != text {
                let _ = self.clipboard.set(&old);
            }
        }
        res
    }
}

impl Platform {
    /// Inspect windows already running on this X11 display; if one is a Chromium-family
    /// browser, construct a Command that opens `url` in that exact browser profile.
    fn build_existing_browser_open_cmd(&self, url: &str) -> Option<Command> {
        let (_, wins) = self.windows().ok()?;
        for w in wins {
            let app_lc = w.app.to_ascii_lowercase();
            let is_chromium = app_lc.contains("chrome")
                || app_lc.contains("chromium")
                || app_lc.contains("brave")
                || app_lc.contains("msedge")
                || app_lc.contains("vivaldi");
            if !is_chromium || w.pid == 0 {
                continue;
            }
            let raw = std::fs::read(format!("/proc/{}/cmdline", w.pid)).ok()?;
            let args: Vec<String> = raw
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect();
            let bin = args.first()?.clone();
            if bin.is_empty() || !std::path::Path::new(&bin).exists() {
                continue;
            }
            let mut user_data_dir: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                if let Some(val) = args[i].strip_prefix("--user-data-dir=") {
                    user_data_dir = Some(val.to_string());
                    break;
                } else if args[i] == "--user-data-dir" && i + 1 < args.len() {
                    user_data_dir = Some(args[i + 1].clone());
                    break;
                }
                i += 1;
            }
            let mut c = Command::new(&bin);
            if let Some(dir) = user_data_dir {
                c.arg(format!("--user-data-dir={dir}"));
            }
            c.arg("--new-tab").arg(url);
            return Some(c);
        }
        None
    }

    /// Fallback when xdg-open fails (e.g. headless Linux VM with no default HTTPS handler):
    /// find an installed browser binary on PATH or common Chrome-for-Testing locations.
    fn build_fallback_browser_open_cmd(&self, url: &str) -> Option<(String, Command)> {
        let candidates = [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "brave-browser",
            "firefox",
        ];
        let path_env = std::env::var("PATH").unwrap_or_default();
        for name in candidates {
            for dir in path_env.split(':').filter(|d| !d.is_empty()) {
                let p = std::path::Path::new(dir).join(name);
                if p.is_file() {
                    let mut c = Command::new(&p);
                    c.arg(url);
                    return Some((name.to_string(), c));
                }
            }
        }
        None
    }
}

fn build_keysym_map(conn: &RustConnection) -> Result<(HashMap<u32, (Keycode, bool)>, Keycode)> {
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let count = max_kc.saturating_sub(min_kc).saturating_add(1);
    let reply = conn.get_keyboard_mapping(min_kc, count)?.reply()?;
    let per = usize::from(reply.keysyms_per_keycode).max(1);
    let mut map = HashMap::new();
    let mut shift_kc = 0u8;
    for i in 0..usize::from(count) {
        let kc = min_kc.wrapping_add(i as u8);
        let base = i * per;
        for col in 0..per.min(2) {
            let sym = reply.keysyms.get(base + col).copied().unwrap_or(0);
            if sym == 0 { continue; }
            if sym == 0xFFE1 && shift_kc == 0 {
                shift_kc = kc;
            }
            map.entry(sym).or_insert((kc, col == 1));
        }
    }
    Ok((map, shift_kc))
}

fn modifier_keysym(name: &str) -> Option<u32> {
    Some(match name.to_ascii_lowercase().as_str() {
        "shift" | "shift_l" => 0xFFE1,
        "rshift" | "shift_r" => 0xFFE2,
        "ctrl" | "control" | "control_l" => 0xFFE3,
        "rctrl" | "control_r" => 0xFFE4,
        "alt" | "alt_l" | "option" | "opt" => 0xFFE9,
        "ralt" | "alt_r" => 0xFFEA,
        "super" | "super_l" | "meta" | "cmd" | "command" | "win" => 0xFFEB,
        "rsuper" | "super_r" => 0xFFEC,
        _ => return None,
    })
}

fn char_to_keysym(ch: char) -> u32 {
    match ch {
        '\n' | '\r' => 0xFF0D,
        '\t' => 0xFF09,
        c if (0x20..=0x7E).contains(&(c as u32)) => c as u32,
        c => 0x0100_0000 | (c as u32),
    }
}

fn key_token_to_keysym(tok: &str) -> Option<u32> {
    if tok.len() == 1 {
        let ch = tok.chars().next()?;
        let norm = if ch.is_ascii_uppercase() { ch.to_ascii_lowercase() } else { ch };
        return Some(char_to_keysym(norm));
    }
    Some(match tok.to_ascii_lowercase().as_str() {
        "enter" | "return" => 0xFF0D,
        "tab" => 0xFF09,
        "space" => 0x0020,
        "backspace" | "bksp" => 0xFF08,
        "esc" | "escape" => 0xFF1B,
        "delete" | "del" => 0xFFFF,
        "insert" | "ins" => 0xFF63,
        "home" => 0xFF50,
        "end" => 0xFF57,
        "pageup" | "page_up" | "pgup" | "prior" => 0xFF55,
        "pagedown" | "page_down" | "pgdn" | "pgdown" | "next" => 0xFF56,
        "left" => 0xFF51,
        "up" => 0xFF52,
        "right" => 0xFF53,
        "down" => 0xFF54,
        "f1" => 0xFFBE, "f2" => 0xFFBF, "f3" => 0xFFC0, "f4" => 0xFFC1,
        "f5" => 0xFFC2, "f6" => 0xFFC3, "f7" => 0xFFC4, "f8" => 0xFFC5,
        "f9" => 0xFFC6, "f10" => 0xFFC7, "f11" => 0xFFC8, "f12" => 0xFFC9,
        "plus" => 0x002B, "minus" => 0x002D, "equal" => 0x003D,
        "slash" => 0x002F, "backslash" => 0x005C, "period" | "dot" => 0x002E, "comma" => 0x002C,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Platform wrapper (lazy X11 connect so CLI/server startup works even on headless boxes without DISPLAY until needed)
// ---------------------------------------------------------------------------

pub struct Platform {
    display: String,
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

    fn resolve_cdp_port(&self, target_pid: Option<u32>, wins: &[WindowInfo]) -> Option<u16> {
        self.cdp_port
            .or_else(|| super::cdp::detect_port_for_windows(target_pid, wins))
    }

    fn with_x11<T>(&self, f: impl FnOnce(&X11State) -> Result<T>) -> Result<T> {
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
        let t = target.trim();
        ensure!(!t.is_empty(), "open target cannot be empty");
        let is_http = t.starts_with("http://") || t.starts_with("https://");
        let is_url = t.contains("://");
        let is_path = t.starts_with('/') || t.starts_with('~') || t.starts_with("./");
        let expanded = if let Some(rest) = t.strip_prefix("~/") {
            let home = std::env::var("HOME").unwrap_or_default();
            format!("{home}/{rest}")
        } else {
            t.to_string()
        };

        let configure_env = |c: &mut Command| {
            c.env("DISPLAY", &self.display)
                .env_remove("WAYLAND_DISPLAY")
                .env("GDK_BACKEND", "x11")
                .env("QT_QPA_PLATFORM", "xcb")
                .env("GTK_MODULES", "gail:atk-bridge")
                .env("SAL_USE_VCLPLUGIN", "gtk3")
                .env("QT_ACCESSIBILITY", "1")
                .env("ACCESSIBILITY_ENABLED", "1")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped());
        };

        let spawn_and_check_fast_fail = |mut c: Command, label: &str| -> Result<()> {
            configure_env(&mut c);
            let mut child = c.spawn().with_context(|| format!("failed to launch {label}"))?;
            // Poll briefly (up to 300ms) so fast-failing launchers like xdg-open without a default
            // handler fail immediately instead of burning a 12s --wait timeout.
            let check_deadline = Instant::now() + Duration::from_millis(300);
            while Instant::now() < check_deadline {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        if status.success() {
                            return Ok(());
                        }
                        let mut err_buf = String::new();
                        if let Some(mut se) = child.stderr.take() {
                            use std::io::Read;
                            let _ = se.read_to_string(&mut err_buf);
                        }
                        let detail = err_buf.trim();
                        if detail.is_empty() {
                            bail!("{label} exited with status {status}");
                        } else {
                            bail!("{label} exited with status {status}: {detail}");
                        }
                    }
                    Ok(None) => thread::sleep(Duration::from_millis(20)),
                    Err(_) => break,
                }
            }
            let stderr_pipe = child.stderr.take();
            let _ = thread::Builder::new()
                .name("world-open-reap".into())
                .spawn(move || {
                    if let Some(mut se) = stderr_pipe {
                        let _ = std::io::copy(&mut se, &mut std::io::sink());
                    }
                    let _ = child.wait();
                });
            Ok(())
        };

        if is_http {
            // Optional zero-config Chrome CDP fast path: if a Chromium browser on this display/machine
            // exposes --remote-debugging-port, open tabs via /json/new so SingletonLock never blocks.
            if let Some(port) = self.cdp_port {
                if let Ok(msg) = super::cdp::open_url(port, &expanded) {
                    return Ok(msg);
                }
            }
            if let Ok((active, wins)) = self.windows() {
                if let Some(port) = self.resolve_cdp_port(active.as_ref().map(|w| w.pid), &wins) {
                    if let Ok(msg) = super::cdp::open_url(port, &expanded) {
                        return Ok(msg);
                    }
                }
            }
            if let Some(c) = self.build_existing_browser_open_cmd(&expanded) {
                spawn_and_check_fast_fail(c, &format!("existing browser for {t:?}"))?;
                return Ok(format!("opened {t}"));
            }
            let mut xdg = Command::new("xdg-open");
            xdg.arg(&expanded);
            match spawn_and_check_fast_fail(xdg, &format!("xdg-open {t:?}")) {
                Ok(()) => return Ok(format!("opened {t}")),
                Err(xdg_err) => {
                    if let Some((bin_name, c)) = self.build_fallback_browser_open_cmd(&expanded) {
                        spawn_and_check_fast_fail(c, &format!("{bin_name} {t:?}"))?;
                        return Ok(format!("opened {t} via {bin_name}"));
                    }
                    return Err(xdg_err.context("no default HTTPS handler or installed browser found"));
                }
            }
        } else if is_url || is_path {
            let mut c = Command::new("xdg-open");
            c.arg(&expanded);
            spawn_and_check_fast_fail(c, &format!("xdg-open {t:?}"))?;
            Ok(format!("opened {t}"))
        } else {
            let mut parts = t.split_whitespace();
            let bin = parts.next().context("empty command")?;
            let mut c = Command::new(bin);
            c.args(parts);
            spawn_and_check_fast_fail(c, bin)?;
            Ok(format!("opened {t}"))
        }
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
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        let (win, mut controls, note) = linux_atspi::list_controls(bus_prop, target.clone(), query)?;
        let is_chromium = target.as_ref().is_some_and(|tw| super::cdp::is_chromium_app(&tw.app));
        let explicit_cdp_fallback = self.cdp_port.is_some() && controls.is_empty();
        if is_chromium || explicit_cdp_fallback {
            if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
                if let Ok((cdp_controls, cdp_note)) = super::cdp::list_controls(port, target.as_ref(), query) {
                    if !cdp_controls.is_empty() {
                        if controls.is_empty() {
                            return Ok((win.or(target), cdp_controls, Some(cdp_note)));
                        }
                        // AT-SPI on Chromium without --force-renderer-accessibility often exposes only
                        // browser toolbar chrome and 0 page controls; append CDP DOM controls so web elements are visible.
                        let merged_note = match note {
                            Some(n) => Some(format!("{n}; +{cdp_note}")),
                            None => Some(format!("AT-SPI2 + {cdp_note}")),
                        };
                        controls.extend(cdp_controls);
                        return Ok((win.or(target), controls, merged_note));
                    }
                }
            } else if is_chromium && controls.is_empty() && note.is_none() {
                let diag = if query.is_some() {
                    "0 matching controls (query missed or Chromium has no --remote-debugging-port)".to_string()
                } else {
                    "0 interactive controls exposed (Chromium without --force-renderer-accessibility or --remote-debugging-port)".to_string()
                };
                return Ok((win.or(target), controls, Some(diag)));
            }
        }
        Ok((win, controls, note))
    }

    fn ax_press(&self, id: &str, window_id: Option<u32>) -> Result<bool> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        if id.starts_with("cdp:") {
            if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
                return super::cdp::press_control(port, target.as_ref(), id);
            }
            return Ok(false);
        }
        match linux_atspi::press_control(bus_prop, target, id)? {
            Some((ctrl, acted)) => {
                if acted {
                    return Ok(true);
                }
                if let Some(b) = ctrl.bounds {
                    let cx = b.x + b.w / 2;
                    let cy = b.y + b.h / 2;
                    self.click(cx, cy, 1, 1, &[])?;
                    return Ok(true);
                }
                bail!("AT-SPI DoAction failed for {:?} ({}) and control has no bounds", ctrl.name, ctrl.id)
            }
            None => Ok(false),
        }
    }

    fn ax_fill(&self, id: &str, text: &str, enter: bool, window_id: Option<u32>) -> Result<String> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        if id.starts_with("cdp:") {
            if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
                let (ctrls, _) = super::cdp::list_controls(port, target.as_ref(), None)?;
                let ctrl = ctrls
                    .into_iter()
                    .find(|c| c.id == id)
                    .ok_or_else(|| anyhow::anyhow!("CDP control {id} not found"))?;
                if let Some(sel) = ctrl.selector {
                    let title = target.as_ref().map(|tw| tw.title.as_str());
                    let wid = target.as_ref().map(|tw| tw.id).unwrap_or(0);
                    if let Ok(mut sess) = super::cdp::CdpWebSession::connect_on_port(port, title, wid) {
                        sess.run_step(&crate::types::Step::WebFill {
                            selector: sel.clone(),
                            text: text.to_string(),
                            enter,
                        })?;
                        return Ok(format!("filled {id} ({sel}) via CDP"));
                    }
                }
                if let Some(b) = ctrl.bounds {
                    let cx = b.x + b.w / 2;
                    let cy = b.y + b.h / 2;
                    self.click(cx, cy, 1, 1, &[])?;
                    self.key("ctrl+a", 1)?;
                    self.paste_text(text, enter)?;
                    return Ok(format!("filled {id} via click+paste"));
                }
                bail!("CDP control {id} has no selector or bounds");
            }
            bail!("CDP port not detected for {id}");
        }
        match linux_atspi::fill_control(bus_prop, target, id, text)? {
            Some((ctrl, true)) => {
                if enter {
                    if let Some(b) = ctrl.bounds {
                        let _ = self.click(b.x + b.w / 2, b.y + b.h / 2, 1, 1, &[]);
                    }
                    self.key("enter", 1)?;
                }
                Ok(format!("filled {:?} ({}) via AT-SPI EditableText", ctrl.name, ctrl.id))
            }
            Some((ctrl, false)) => {
                if !ctrl.focused {
                    let b = ctrl.bounds.ok_or_else(|| {
                        anyhow::anyhow!(
                            "AT-SPI EditableText/GrabFocus unavailable for {:?} ({}) and control has no bounds",
                            ctrl.name, ctrl.id
                        )
                    })?;
                    let (sw, sh) = self.with_x11(|s| Ok((s.width, s.height)))?;
                    let cx = b.x + b.w / 2;
                    let cy = b.y + b.h / 2;
                    if cx >= 0 && cy >= 0 && cx < sw as i32 && cy < sh as i32 {
                        self.click(cx, cy, 1, 1, &[])?;
                    } else {
                        bail!(
                            "AT-SPI control {:?} ({}) is offscreen ({},{}) and GrabFocus failed",
                            ctrl.name, ctrl.id, cx, cy
                        );
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(25));
                }
                self.key("ctrl+a", 1)?;
                self.paste_text(text, enter)?;
                Ok(format!("filled {:?} ({}) via focus+paste", ctrl.name, ctrl.id))
            }
            None => bail!("AX control {id} not found"),
        }
    }

    fn ax_text(&self, window_id: Option<u32>, max_chars: usize) -> Result<Option<String>> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        let atspi = linux_atspi::extract_window_text(bus_prop, target.clone(), max_chars)?;
        if atspi.as_ref().is_some_and(|s| !s.trim().is_empty()) {
            return Ok(atspi);
        }
        if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
            if let Ok((_url, _title, text)) = super::cdp::read_page_text(port, target.as_ref(), max_chars) {
                if !text.trim().is_empty() {
                    return Ok(Some(text));
                }
            }
        }
        Ok(atspi)
    }
}
