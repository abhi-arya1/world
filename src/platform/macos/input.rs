//! Primary-display input synthesis: pointer queries, eased mouse glide, key combos,
//! scroll, drag, typing, and clipboard paste.

use super::capture::display_dimensions;
use super::ffi::{
    AXIsProcessTrusted, CFRelease, CGEventCreate, CGEventCreateKeyboardEvent,
    CGEventCreateMouseEvent, CGEventCreateScrollWheelEvent2, CGEventFlags, CGEventGetLocation,
    CGEventSourceButtonState, CGEventSourceFlagsState, CGEventSourceSecondsSinceLastEventType,
    CGEventType, CGKeyCode, CGMouseButton, CGPoint, CgEvent, EventSource,
    K_CG_ANY_INPUT_EVENT_TYPE, K_CG_EVENT_FLAG_MASK_ALTERNATE, K_CG_EVENT_FLAG_MASK_COMMAND,
    K_CG_EVENT_FLAG_MASK_CONTROL, K_CG_EVENT_FLAG_MASK_SHIFT, K_CG_EVENT_LEFT_MOUSE_DOWN,
    K_CG_EVENT_LEFT_MOUSE_DRAGGED, K_CG_EVENT_LEFT_MOUSE_UP, K_CG_EVENT_MOUSE_MOVED,
    K_CG_EVENT_OTHER_MOUSE_DOWN, K_CG_EVENT_OTHER_MOUSE_DRAGGED, K_CG_EVENT_OTHER_MOUSE_UP,
    K_CG_EVENT_RIGHT_MOUSE_DOWN, K_CG_EVENT_RIGHT_MOUSE_DRAGGED, K_CG_EVENT_RIGHT_MOUSE_UP,
    K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE, K_CG_MOUSE_BUTTON_CENTER, K_CG_MOUSE_BUTTON_LEFT,
    K_CG_MOUSE_BUTTON_RIGHT, K_CG_MOUSE_EVENT_BUTTON_NUMBER, K_CG_MOUSE_EVENT_CLICK_STATE,
    K_CG_SCROLL_EVENT_UNIT_LINE, K_VK_CAPS_LOCK, K_VK_COMMAND, K_VK_CONTROL, K_VK_DELETE,
    K_VK_DOWN_ARROW, K_VK_END, K_VK_ESCAPE, K_VK_FORWARD_DELETE, K_VK_HELP, K_VK_HOME,
    K_VK_LEFT_ARROW, K_VK_OPTION, K_VK_PAGE_DOWN, K_VK_PAGE_UP, K_VK_RETURN, K_VK_RIGHT_ARROW,
    K_VK_RIGHT_COMMAND, K_VK_RIGHT_CONTROL, K_VK_RIGHT_OPTION, K_VK_RIGHT_SHIFT, K_VK_SHIFT,
    K_VK_SPACE, K_VK_TAB, K_VK_UP_ARROW,
};
use super::pasteboard::{pasteboard_restore, pasteboard_set_string, pasteboard_snapshot};
use crate::types::PointerInfo;
use anyhow::{Context, Result, bail, ensure};
use std::ptr;
use std::thread;
use std::time::Duration;

#[derive(Copy, Clone)]
pub(super) struct MouseSpec {
    pub(super) cg_button: CGMouseButton,
    pub(super) down: CGEventType,
    pub(super) up: CGEventType,
    pub(super) dragged: CGEventType,
}

#[derive(Copy, Clone)]
pub(super) struct ModSpec {
    pub(super) keycode: CGKeyCode,
    pub(super) flag: CGEventFlags,
}

pub(super) struct ModGuard<'a> {
    src: &'a EventSource,
    pressed: Vec<(CGKeyCode, CGEventFlags)>,
    pub(super) flags: CGEventFlags,
}

impl<'a> ModGuard<'a> {
    pub(super) fn acquire(src: &'a EventSource, mods: &[ModSpec]) -> Result<Self> {
        let mut g = Self { src, pressed: Vec::new(), flags: 0 };
        for &m in mods {
            let prev = g.flags;
            let next = prev | m.flag;
            post_key(src, m.keycode, true, next)?;
            g.flags = next;
            g.pressed.push((m.keycode, prev));
            thread::sleep(Duration::from_millis(5));
        }
        Ok(g)
    }
    pub(super) fn release_all(mut self) {
        self.release_inner();
    }
    fn release_inner(&mut self) {
        for (kc, after) in self.pressed.drain(..).rev() {
            let _ = post_key(self.src, kc, false, after);
            self.flags = after;
            thread::sleep(Duration::from_millis(4));
        }
    }
}
impl Drop for ModGuard<'_> {
    fn drop(&mut self) {
        self.release_inner();
    }
}

pub(super) fn ensure_ax() -> Result<()> {
    ensure!(
        unsafe { AXIsProcessTrusted() } != 0,
        "macOS Accessibility permission required (System Settings -> Privacy & Security -> Accessibility)"
    );
    Ok(())
}

fn clamp_point(x: i32, y: i32) -> Result<CGPoint> {
    let (w, h) = display_dimensions()?;
    Ok(CGPoint {
        x: f64::from(x.clamp(0, i32::from(w).saturating_sub(1))),
        y: f64::from(y.clamp(0, i32::from(h).saturating_sub(1))),
    })
}

pub(super) fn current_pointer_point() -> Option<CGPoint> {
    let ev = unsafe { CGEventCreate(ptr::null_mut()) };
    if ev.is_null() {
        return None;
    }
    let pt = unsafe { CGEventGetLocation(ev) };
    unsafe { CFRelease(ev.cast()) };
    Some(pt)
}

pub(super) fn read_pointer_info() -> Option<PointerInfo> {
    let pt = current_pointer_point()?;
    let buttons_down = unsafe {
        CGEventSourceButtonState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE, K_CG_MOUSE_BUTTON_LEFT)
            || CGEventSourceButtonState(
                K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE,
                K_CG_MOUSE_BUTTON_RIGHT,
            )
            || CGEventSourceButtonState(
                K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE,
                K_CG_MOUSE_BUTTON_CENTER,
            )
    };
    let flags = unsafe { CGEventSourceFlagsState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE) };
    let modifiers_down = (flags
        & (K_CG_EVENT_FLAG_MASK_SHIFT
            | K_CG_EVENT_FLAG_MASK_CONTROL
            | K_CG_EVENT_FLAG_MASK_ALTERNATE
            | K_CG_EVENT_FLAG_MASK_COMMAND))
        != 0;
    let idle_s = unsafe {
        CGEventSourceSecondsSinceLastEventType(
            K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE,
            K_CG_ANY_INPUT_EVENT_TYPE,
        )
    };
    let hid_idle_ms = (idle_s.is_finite() && idle_s >= 0.0)
        .then(|| (idle_s * 1000.0).min(u64::MAX as f64) as u64);
    Some(PointerInfo {
        x: pt.x.round() as i32,
        y: pt.y.round() as i32,
        cursor: None,
        buttons_down,
        modifiers_down,
        hid_idle_ms,
    })
}

pub(super) fn post_mouse(
    src: &EventSource,
    ev_type: CGEventType,
    pt: CGPoint,
    btn: CGMouseButton,
    flags: CGEventFlags,
    click_state: Option<i64>,
) -> Result<()> {
    let ev = CgEvent::wrap(
        unsafe { CGEventCreateMouseEvent(src.0, ev_type, pt, btn) },
        "CGEventCreateMouseEvent",
    )?;
    ev.set_flags(flags);
    if let Some(cs) = click_state {
        ev.set_int_field(K_CG_MOUSE_EVENT_CLICK_STATE, cs);
    }
    if btn == K_CG_MOUSE_BUTTON_CENTER {
        ev.set_int_field(K_CG_MOUSE_EVENT_BUTTON_NUMBER, i64::from(btn));
    }
    ev.post();
    Ok(())
}

pub(super) fn post_key(
    src: &EventSource,
    kc: CGKeyCode,
    down: bool,
    flags: CGEventFlags,
) -> Result<()> {
    let ev = CgEvent::wrap(
        unsafe { CGEventCreateKeyboardEvent(src.0, kc, down) },
        "CGEventCreateKeyboardEvent",
    )?;
    ev.set_flags(flags);
    ev.post();
    Ok(())
}

fn post_unicode(src: &EventSource, ch: char) -> Result<()> {
    let mut buf = [0u16; 2];
    let u16s = ch.encode_utf16(&mut buf);
    let down = CgEvent::wrap(
        unsafe { CGEventCreateKeyboardEvent(src.0, 0, true) },
        "CGEventCreateKeyboardEvent(unicode down)",
    )?;
    down.set_flags(0);
    down.set_unicode(u16s);
    let up = CgEvent::wrap(
        unsafe { CGEventCreateKeyboardEvent(src.0, 0, false) },
        "CGEventCreateKeyboardEvent(unicode up)",
    )?;
    up.set_flags(0);
    up.set_unicode(u16s);
    down.post();
    thread::sleep(Duration::from_millis(2));
    up.post();
    Ok(())
}

pub(super) fn glide_to(
    src: &EventSource,
    target: CGPoint,
    flags: CGEventFlags,
    instant: bool,
) -> Result<()> {
    if instant || std::env::var_os("WORLD_INSTANT_CURSOR").is_some() {
        return post_mouse(src, K_CG_EVENT_MOUSE_MOVED, target, K_CG_MOUSE_BUTTON_LEFT, flags, None);
    }
    let Some(start) = current_pointer_point() else {
        return post_mouse(src, K_CG_EVENT_MOUSE_MOVED, target, K_CG_MOUSE_BUTTON_LEFT, flags, None);
    };
    let dx = target.x - start.x;
    let dy = target.y - start.y;
    let dist = dx.hypot(dy);
    if dist < 6.0 {
        return post_mouse(src, K_CG_EVENT_MOUSE_MOVED, target, K_CG_MOUSE_BUTTON_LEFT, flags, None);
    }
    let steps = ((dist / 45.0).ceil() as u32).clamp(4, 18);
    let step_ms = (110 / u64::from(steps)).clamp(4, 10);
    for i in 1..=steps {
        let t = f64::from(i) / f64::from(steps);
        let ease = 1.0 - (1.0 - t).powi(3);
        let pt = CGPoint {
            x: (start.x + dx * ease).round(),
            y: (start.y + dy * ease).round(),
        };
        post_mouse(src, K_CG_EVENT_MOUSE_MOVED, pt, K_CG_MOUSE_BUTTON_LEFT, flags, None)?;
        if i < steps {
            thread::sleep(Duration::from_millis(step_ms));
        }
    }
    Ok(())
}

pub(super) fn mouse_spec(button: u8) -> Result<MouseSpec> {
    match button {
        1 => Ok(MouseSpec {
            cg_button: K_CG_MOUSE_BUTTON_LEFT,
            down: K_CG_EVENT_LEFT_MOUSE_DOWN,
            up: K_CG_EVENT_LEFT_MOUSE_UP,
            dragged: K_CG_EVENT_LEFT_MOUSE_DRAGGED,
        }),
        2 => Ok(MouseSpec {
            cg_button: K_CG_MOUSE_BUTTON_CENTER,
            down: K_CG_EVENT_OTHER_MOUSE_DOWN,
            up: K_CG_EVENT_OTHER_MOUSE_UP,
            dragged: K_CG_EVENT_OTHER_MOUSE_DRAGGED,
        }),
        3 => Ok(MouseSpec {
            cg_button: K_CG_MOUSE_BUTTON_RIGHT,
            down: K_CG_EVENT_RIGHT_MOUSE_DOWN,
            up: K_CG_EVENT_RIGHT_MOUSE_UP,
            dragged: K_CG_EVENT_RIGHT_MOUSE_DRAGGED,
        }),
        _ => bail!("unsupported mouse button {button} (use 1=left, 2=middle, 3=right)"),
    }
}

fn resolve_mod(s: &str) -> Option<ModSpec> {
    match s.to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "control_l" => {
            Some(ModSpec { keycode: K_VK_CONTROL, flag: K_CG_EVENT_FLAG_MASK_CONTROL })
        }
        "rctrl" | "control_r" => {
            Some(ModSpec { keycode: K_VK_RIGHT_CONTROL, flag: K_CG_EVENT_FLAG_MASK_CONTROL })
        }
        "shift" | "shift_l" => {
            Some(ModSpec { keycode: K_VK_SHIFT, flag: K_CG_EVENT_FLAG_MASK_SHIFT })
        }
        "rshift" | "shift_r" => {
            Some(ModSpec { keycode: K_VK_RIGHT_SHIFT, flag: K_CG_EVENT_FLAG_MASK_SHIFT })
        }
        "alt" | "alt_l" | "option" | "opt" | "option_l" => {
            Some(ModSpec { keycode: K_VK_OPTION, flag: K_CG_EVENT_FLAG_MASK_ALTERNATE })
        }
        "ralt" | "alt_r" | "ropt" | "option_r" => {
            Some(ModSpec { keycode: K_VK_RIGHT_OPTION, flag: K_CG_EVENT_FLAG_MASK_ALTERNATE })
        }
        "cmd" | "command" | "command_l" | "super" | "super_l" | "meta" | "win" => {
            Some(ModSpec { keycode: K_VK_COMMAND, flag: K_CG_EVENT_FLAG_MASK_COMMAND })
        }
        "rcmd" | "command_r" | "super_r" | "meta_r" => {
            Some(ModSpec { keycode: K_VK_RIGHT_COMMAND, flag: K_CG_EVENT_FLAG_MASK_COMMAND })
        }
        _ => None,
    }
}

pub(super) fn resolve_mods(raw: &[String]) -> Result<Vec<ModSpec>> {
    let mut out = Vec::new();
    for r in raw {
        let t = r.trim();
        if t.is_empty() {
            continue;
        }
        let m = resolve_mod(t).with_context(|| format!("unknown modifier {t:?}"))?;
        if !out.iter().any(|x: &ModSpec| x.keycode == m.keycode) {
            out.push(m);
        }
    }
    Ok(out)
}

fn ascii_key(ch: char) -> Option<(CGKeyCode, bool)> {
    Some(match ch {
        'a' => (0x00, false), 's' => (0x01, false), 'd' => (0x02, false), 'f' => (0x03, false),
        'h' => (0x04, false), 'g' => (0x05, false), 'z' => (0x06, false), 'x' => (0x07, false),
        'c' => (0x08, false), 'v' => (0x09, false), 'b' => (0x0B, false), 'q' => (0x0C, false),
        'w' => (0x0D, false), 'e' => (0x0E, false), 'r' => (0x0F, false), 'y' => (0x10, false),
        't' => (0x11, false), '1' => (0x12, false), '!' => (0x12, true),  '2' => (0x13, false),
        '@' => (0x13, true),  '3' => (0x14, false), '#' => (0x14, true),  '4' => (0x15, false),
        '$' => (0x15, true),  '6' => (0x16, false), '^' => (0x16, true),  '5' => (0x17, false),
        '%' => (0x17, true),  '=' => (0x18, false), '+' => (0x18, true),  '9' => (0x19, false),
        '(' => (0x19, true),  '7' => (0x1A, false), '&' => (0x1A, true),  '-' => (0x1B, false),
        '_' => (0x1B, true),  '8' => (0x1C, false), '*' => (0x1C, true),  '0' => (0x1D, false),
        ')' => (0x1D, true),  ']' => (0x1E, false), '}' => (0x1E, true),  'o' => (0x1F, false),
        'u' => (0x20, false), '[' => (0x21, false), '{' => (0x21, true),  'i' => (0x22, false),
        'p' => (0x23, false), 'l' => (0x25, false), 'j' => (0x26, false), '\'' => (0x27, false),
        '"' => (0x27, true),  'k' => (0x28, false), ';' => (0x29, false), ':' => (0x29, true),
        '\\' => (0x2A, false), '|' => (0x2A, true), ',' => (0x2B, false), '<' => (0x2B, true),
        '/' => (0x2C, false), '?' => (0x2C, true),  'n' => (0x2D, false), 'm' => (0x2E, false),
        '.' => (0x2F, false), '>' => (0x2F, true),  '\x60' => (0x32, false), '~' => (0x32, true),
        ' ' => (K_VK_SPACE, false),
        _ => return None,
    })
}

fn resolve_key(tok: &str) -> Option<(CGKeyCode, bool)> {
    if tok.len() == 1 {
        let ch = tok.chars().next()?;
        let norm = if ch.is_ascii_uppercase() { ch.to_ascii_lowercase() } else { ch };
        return ascii_key(norm);
    }
    Some(match tok.to_ascii_lowercase().as_str() {
        "enter" | "return" => (K_VK_RETURN, false),
        "tab" => (K_VK_TAB, false),
        "space" => (K_VK_SPACE, false),
        "backspace" | "bksp" => (K_VK_DELETE, false),
        "esc" | "escape" => (K_VK_ESCAPE, false),
        "delete" | "del" | "forwarddelete" => (K_VK_FORWARD_DELETE, false),
        "insert" | "ins" | "help" => (K_VK_HELP, false),
        "capslock" | "caps_lock" => (K_VK_CAPS_LOCK, false),
        "home" => (K_VK_HOME, false),
        "end" => (K_VK_END, false),
        "pageup" | "page_up" | "pgup" | "prior" => (K_VK_PAGE_UP, false),
        "pagedown" | "page_down" | "pgdn" | "pgdown" | "next" => (K_VK_PAGE_DOWN, false),
        "left" => (K_VK_LEFT_ARROW, false),
        "right" => (K_VK_RIGHT_ARROW, false),
        "down" => (K_VK_DOWN_ARROW, false),
        "up" => (K_VK_UP_ARROW, false),
        "f1" => (0x7A, false), "f2" => (0x78, false), "f3" => (0x63, false), "f4" => (0x76, false),
        "f5" => (0x60, false), "f6" => (0x61, false), "f7" => (0x62, false), "f8" => (0x64, false),
        "f9" => (0x65, false), "f10" => (0x6D, false), "f11" => (0x67, false), "f12" => (0x6F, false),
        "plus" => (0x18, true), "equal" => (0x18, false), "minus" => (0x1B, false),
        "slash" => (0x2C, false), "backslash" => (0x2A, false),
        "period" | "dot" => (0x2F, false), "comma" => (0x2B, false),
        _ => return None,
    })
}

pub(super) fn parse_combo(combo: &str) -> Result<(Vec<ModSpec>, Vec<CGKeyCode>)> {
    let trimmed = combo.trim();
    ensure!(!trimmed.is_empty(), "empty key combo");
    let parts: Vec<&str> = if trimmed == "+" {
        vec!["plus"]
    } else if let Some(prefix) = trimmed.strip_suffix("++") {
        let mut v: Vec<&str> =
            prefix.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
        v.push("plus");
        v
    } else {
        trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()).collect()
    };
    let mut mods = Vec::new();
    let mut keys = Vec::new();
    for p in parts {
        if let Some(m) = resolve_mod(p) {
            if !mods.iter().any(|x: &ModSpec| x.keycode == m.keycode) {
                mods.push(m);
            }
        } else if let Some((kc, shift)) = resolve_key(p) {
            if shift && !mods.iter().any(|x: &ModSpec| x.keycode == K_VK_SHIFT) {
                mods.push(ModSpec { keycode: K_VK_SHIFT, flag: K_CG_EVENT_FLAG_MASK_SHIFT });
            }
            keys.push(kc);
        } else {
            bail!("unknown key token {p:?} in combo {combo:?}");
        }
    }
    ensure!(!mods.is_empty() || !keys.is_empty(), "empty key combo");
    Ok((mods, keys))
}

pub(super) fn click_primary(
    x: i32,
    y: i32,
    button: u8,
    clicks: u8,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let pt = clamp_point(x, y)?;
    let spec = mouse_spec(button)?;
    let mods = resolve_mods(modifiers)?;
    let src = EventSource::create()?;
    let guard = ModGuard::acquire(&src, &mods)?;
    glide_to(&src, pt, guard.flags, false)?;
    thread::sleep(Duration::from_millis(35));
    let count = clicks.clamp(1, 3);
    for i in 0..count {
        let cs = i64::from(i + 1);
        post_mouse(&src, spec.down, pt, spec.cg_button, guard.flags, Some(cs))?;
        thread::sleep(Duration::from_millis(16));
        post_mouse(&src, spec.up, pt, spec.cg_button, guard.flags, Some(cs))?;
        if i + 1 < count {
            thread::sleep(Duration::from_millis(38));
        }
    }
    guard.release_all();
    Ok(())
}

pub(super) fn move_cursor_primary(x: i32, y: i32, instant: bool) -> Result<()> {
    ensure_ax()?;
    let pt = clamp_point(x, y)?;
    let src = EventSource::create()?;
    glide_to(&src, pt, 0, instant)
}

pub(super) fn drag_primary(
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    button: u8,
    ms: u32,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let start = clamp_point(x1, y1)?;
    let end = clamp_point(x2, y2)?;
    let spec = mouse_spec(button)?;
    let mods = resolve_mods(modifiers)?;
    let src = EventSource::create()?;
    let guard = ModGuard::acquire(&src, &mods)?;
    glide_to(&src, start, guard.flags, false)?;
    thread::sleep(Duration::from_millis(10));
    post_mouse(&src, spec.down, start, spec.cg_button, guard.flags, Some(1))?;
    thread::sleep(Duration::from_millis(12));
    let steps = (ms / 10).clamp(8, 120);
    let delay = u64::from(ms.clamp(40, 3000)) / u64::from(steps);
    for i in 1..=steps {
        let t = f64::from(i) / f64::from(steps);
        let ease = if t < 0.5 { 2.0 * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(2) / 2.0 };
        let pt = CGPoint {
            x: (start.x + (end.x - start.x) * ease).round(),
            y: (start.y + (end.y - start.y) * ease).round(),
        };
        let _ = post_mouse(&src, spec.dragged, pt, spec.cg_button, guard.flags, None);
        thread::sleep(Duration::from_millis(delay.max(4)));
    }
    post_mouse(&src, spec.up, end, spec.cg_button, guard.flags, Some(1))?;
    guard.release_all();
    Ok(())
}

pub(super) fn scroll_primary(
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let pt = clamp_point(x, y)?;
    let mods = resolve_mods(modifiers)?;
    let src = EventSource::create()?;
    let guard = ModGuard::acquire(&src, &mods)?;
    glide_to(&src, pt, guard.flags, false)?;
    thread::sleep(Duration::from_millis(35));
    if dy != 0 {
        // Positive dy in World = scroll down (macOS negative wheel1)
        let dir = if dy > 0 { -1 } else { 1 };
        let count = dy.unsigned_abs().min(60);
        for _ in 0..count {
            let ev = CgEvent::wrap(
                unsafe {
                    CGEventCreateScrollWheelEvent2(src.0, K_CG_SCROLL_EVENT_UNIT_LINE, 1, dir, 0, 0)
                },
                "CGEventCreateScrollWheelEvent2",
            )?;
            ev.set_flags(guard.flags);
            ev.post();
            thread::sleep(Duration::from_millis(8));
        }
    }
    if dx != 0 {
        let dir = if dx > 0 { -1 } else { 1 };
        let count = dx.unsigned_abs().min(60);
        for _ in 0..count {
            let ev = CgEvent::wrap(
                unsafe {
                    CGEventCreateScrollWheelEvent2(src.0, K_CG_SCROLL_EVENT_UNIT_LINE, 2, 0, dir, 0)
                },
                "CGEventCreateScrollWheelEvent2",
            )?;
            ev.set_flags(guard.flags);
            ev.post();
            thread::sleep(Duration::from_millis(8));
        }
    }
    guard.release_all();
    Ok(())
}

pub(super) fn send_key(combo: &str, count: u8) -> Result<()> {
    ensure_ax()?;
    let (mods, keys) = parse_combo(combo)?;
    let src = EventSource::create()?;
    let n = count.clamp(1, 50);
    for i in 0..n {
        let guard = ModGuard::acquire(&src, &mods)?;
        for &kc in &keys {
            post_key(&src, kc, true, guard.flags)?;
            thread::sleep(Duration::from_millis(10));
        }
        for &kc in keys.iter().rev() {
            post_key(&src, kc, false, guard.flags)?;
            thread::sleep(Duration::from_millis(6));
        }
        guard.release_all();
        if i + 1 < n {
            thread::sleep(Duration::from_millis(18));
        }
    }
    Ok(())
}

pub(super) fn send_key_hold(key: &str, ms: u64) -> Result<()> {
    ensure_ax()?;
    let (mods, keys) = parse_combo(key)?;
    let kc = keys.first().copied().context("key_hold requires a non-modifier key")?;
    let src = EventSource::create()?;
    let guard = ModGuard::acquire(&src, &mods)?;
    post_key(&src, kc, true, guard.flags)?;
    thread::sleep(Duration::from_millis(ms.clamp(20, 5000)));
    post_key(&src, kc, false, guard.flags)?;
    guard.release_all();
    Ok(())
}

pub(super) fn send_type_text(text: &str, enter: bool) -> Result<()> {
    ensure_ax()?;
    let src = EventSource::create()?;
    for ch in text.chars() {
        match ch {
            '\n' | '\r' => {
                post_key(&src, K_VK_RETURN, true, 0)?;
                thread::sleep(Duration::from_millis(6));
                post_key(&src, K_VK_RETURN, false, 0)?;
            }
            '\t' => {
                post_key(&src, K_VK_TAB, true, 0)?;
                thread::sleep(Duration::from_millis(6));
                post_key(&src, K_VK_TAB, false, 0)?;
            }
            other => post_unicode(&src, other)?,
        }
        thread::sleep(Duration::from_millis(4));
    }
    if enter {
        thread::sleep(Duration::from_millis(12));
        post_key(&src, K_VK_RETURN, true, 0)?;
        thread::sleep(Duration::from_millis(8));
        post_key(&src, K_VK_RETURN, false, 0)?;
    }
    Ok(())
}

pub(super) fn send_paste_text(text: &str, enter: bool) -> Result<()> {
    ensure_ax()?;
    let previous = pasteboard_snapshot();
    pasteboard_set_string(text)?;
    thread::sleep(Duration::from_millis(18));
    send_key("cmd+v", 1)?;
    thread::sleep(Duration::from_millis(45));
    if enter {
        send_key("enter", 1)?;
        thread::sleep(Duration::from_millis(20));
    }
    if let Some(ref prev) = previous {
        let _ = pasteboard_restore(prev);
    }
    Ok(())
}
