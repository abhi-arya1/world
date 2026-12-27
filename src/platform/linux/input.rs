//! X11 pointer movement, XTest mouse/keyboard synthesis, and keysym mapping.

use super::X11State;
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::{ConnectionExt, Keycode};
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

impl X11State {
    pub(super) fn pointer_pos(&self) -> Option<(i32, i32, bool, bool)> {
        let q = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        let m = u16::from(q.mask);
        let buttons = (m & (0x100 | 0x200 | 0x400)) != 0;
        let mods = (m & (0x1 | 0x4 | 0x8 | 0x40)) != 0;
        Some((i32::from(q.root_x), i32::from(q.root_y), buttons, mods))
    }

    pub(super) fn cursor_name(&self) -> Option<String> {
        if !self.has_xfixes {
            return None;
        }
        let img = self.conn.xfixes_get_cursor_image_and_name().ok()?.reply().ok()?;
        let name = String::from_utf8_lossy(&img.name).trim().to_string();
        (!name.is_empty()).then_some(name)
    }

    pub(super) fn glide_to(&self, tx: i32, ty: i32, instant: bool) -> Result<()> {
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

    pub(super) fn press_mods(&self, modifiers: &[String]) -> Result<Vec<Keycode>> {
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

    pub(super) fn release_mods(&self, held: &[Keycode]) {
        for &kc in held.iter().rev() {
            let _ = self.conn.xtest_fake_input(3, kc, 0, self.root, 0, 0, 0);
            let _ = self.conn.flush();
            thread::sleep(Duration::from_millis(4));
        }
        let _ = self.conn.sync();
    }


    pub(super) fn key_combo(&self, combo: &str, count: u8) -> Result<()> {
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

    pub(super) fn type_text(&self, text: &str, enter: bool) -> Result<()> {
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

    pub(super) fn paste_text(&self, text: &str, enter: bool) -> Result<()> {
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
        if let Some(old) = prev
            && !old.is_empty() && old != text {
                let _ = self.clipboard.set(&old);
            }
        res
    }
}

pub(super) type KeysymMap = HashMap<u32, (Keycode, bool)>;

pub(super) fn build_keysym_map(conn: &RustConnection) -> Result<(KeysymMap, Keycode)> {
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

pub(super) fn modifier_keysym(name: &str) -> Option<u32> {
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

pub(super) fn char_to_keysym(ch: char) -> u32 {
    match ch {
        '\n' | '\r' => 0xFF0D,
        '\t' => 0xFF09,
        c if (0x20..=0x7E).contains(&(c as u32)) => c as u32,
        c => 0x0100_0000 | (c as u32),
    }
}

pub(super) fn key_token_to_keysym(tok: &str) -> Option<u32> {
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

