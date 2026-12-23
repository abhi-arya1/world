//! X11 EWMH window enumeration, focus, and AT-SPI bus property lookup.

use super::X11State;
use crate::types::{Rect, WindowInfo};
use anyhow::{Result, bail};
use std::thread;
use std::time::Duration;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageData, ClientMessageEvent, ConnectionExt, EventMask, MapState, Window,
};
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

impl X11State {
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

    pub(super) fn list_windows(&self) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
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

    pub(super) fn focus_window(&self, id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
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

    pub(super) fn at_spi_bus_prop(&self) -> Option<String> {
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

}
