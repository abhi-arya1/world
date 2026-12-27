//! Virtual-display & background window interaction on macOS:
//! MainScreenGuard focus/cursor restoration, global Quartz input, PID-targeted keyboard/mouse/scroll
//! delivery (zero-cursor-steal), and background Chrome/app launching on a virtual display rect.

use super::ffi::{
    AutoreleasePool, CGDisplayPixelsHigh, CGEventCreateKeyboardEvent,
    CGEventCreateScrollWheelEvent2, CGEventField, CGEventFlags, CGEventPostToPid, CGEventRef,
    CGEventSetFlags, CGEventSetIntegerValueField, CGEventSetLocation, CGKeyCode, CGMainDisplayID,
    CGPoint, CGWarpMouseCursorPosition, CgEvent, EventSource, K_CG_MOUSE_EVENT_BUTTON_NUMBER,
    K_CG_SCROLL_EVENT_UNIT_LINE, K_VK_RETURN, K_VK_TAB, ObjcId, ObjcSel, dlsym, msg_0_id,
    objc_class, objc_msgSend, objc_sel,
};
use super::input::{
    ModGuard, current_pointer_point, ensure_ax, glide_to, mouse_spec, parse_combo, post_mouse,
    resolve_mods,
};
use super::windows::{activate_pid, activate_pid_fallback, frontmost_app_pid};
use crate::types::Rect;
use anyhow::{Context, Result, bail, ensure};
use std::ffi::c_void;
use std::ptr;
use std::thread;
use std::time::Duration;

/// Snapshot the user's current pointer and frontmost app before performing an off-screen
/// virtual-display mouse action, and restore both immediately on Drop so the main display
/// never loses cursor position or active app focus.
struct MainScreenGuard {
    prev_cursor: Option<CGPoint>,
    prev_front_pid: Option<u32>,
}

impl MainScreenGuard {
    fn capture() -> Self {
        Self {
            prev_cursor: current_pointer_point(),
            prev_front_pid: frontmost_app_pid(),
        }
    }
}

impl Drop for MainScreenGuard {
    fn drop(&mut self) {
        if let Some(pt) = self.prev_cursor {
            unsafe {
                let _ = CGWarpMouseCursorPosition(pt);
            }
        }
        if let Some(pid) = self.prev_front_pid {
            // Give WindowServer a beat to process the click activation, then hand focus back.
            // On macOS 14+, NSRunningApplication.activateWithOptions is ignored from background
            // daemons, so use AXFrontmost (fast, zero-subprocess) via activate_pid_fallback.
            thread::sleep(Duration::from_millis(35));
            if frontmost_app_pid() != Some(pid) {
                let _ = activate_pid(pid);
                if frontmost_app_pid() != Some(pid) {
                    activate_pid_fallback(pid, "");
                }
            }
        }
    }
}

/// Click at global Quartz coordinates (supports secondary & virtual displays outside primary bounds).
/// Restores the user's main-display cursor position and frontmost app immediately after clicking.
pub(crate) fn click_global(
    x: i32,
    y: i32,
    button: u8,
    clicks: u8,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let _restore = MainScreenGuard::capture();
    let pt = CGPoint { x: f64::from(x), y: f64::from(y) };
    let spec = mouse_spec(button)?;
    let mods = resolve_mods(modifiers)?;
    let src = EventSource::create()?;
    let guard = ModGuard::acquire(&src, &mods)?;
    glide_to(&src, pt, guard.flags, true)?;
    thread::sleep(Duration::from_millis(20));
    let count = clicks.clamp(1, 3);
    for i in 0..count {
        let cs = i64::from(i + 1);
        post_mouse(&src, spec.down, pt, spec.cg_button, guard.flags, Some(cs))?;
        thread::sleep(Duration::from_millis(14));
        post_mouse(&src, spec.up, pt, spec.cg_button, guard.flags, Some(cs))?;
        if i + 1 < count {
            thread::sleep(Duration::from_millis(32));
        }
    }
    guard.release_all();
    thread::sleep(Duration::from_millis(12));
    Ok(())
}

/// Move cursor to global Quartz coordinates (supports virtual displays).
pub(crate) fn move_cursor_global(x: i32, y: i32, instant: bool) -> Result<()> {
    ensure_ax()?;
    let pt = CGPoint { x: f64::from(x), y: f64::from(y) };
    let src = EventSource::create()?;
    glide_to(&src, pt, 0, instant)
}

/// Scroll at global Quartz coordinates (supports virtual displays).
pub(crate) fn scroll_global(
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let _restore = MainScreenGuard::capture();
    let pt = CGPoint { x: f64::from(x), y: f64::from(y) };
    let mods = resolve_mods(modifiers)?;
    let src = EventSource::create()?;
    let guard = ModGuard::acquire(&src, &mods)?;
    glide_to(&src, pt, guard.flags, true)?;
    thread::sleep(Duration::from_millis(20));
    if dy != 0 {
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

/// Drag between global Quartz coordinates (supports secondary & virtual displays).
pub(crate) fn drag_global(
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    button: u8,
    ms: u32,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let _restore = MainScreenGuard::capture();
    let start = CGPoint { x: f64::from(x1), y: f64::from(y1) };
    let end = CGPoint { x: f64::from(x2), y: f64::from(y2) };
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

/// Send a key combo directly to a specific macOS process via CGEventPostToPid so keystrokes
/// inside a virtual display never leak into the user's main focused browser or editor.
pub(crate) fn key_to_pid(pid: u32, combo: &str, count: u8) -> Result<()> {
    ensure_ax()?;
    let (mods, keys) = parse_combo(combo)?;
    let src = EventSource::create()?;
    let pid_i32 = pid as i32;
    let mut flags: CGEventFlags = 0;
    for m in &mods {
        flags |= m.flag;
    }
    let n = count.clamp(1, 50);
    for i in 0..n {
        for m in &mods {
            let ev = CgEvent::wrap(
                unsafe { CGEventCreateKeyboardEvent(src.0, m.keycode, true) },
                "CGEventCreateKeyboardEvent(mod down)",
            )?;
            ev.set_flags(flags);
            ev.post_to_pid(pid_i32);
            thread::sleep(Duration::from_millis(6));
        }
        for &kc in &keys {
            let ev = CgEvent::wrap(
                unsafe { CGEventCreateKeyboardEvent(src.0, kc, true) },
                "CGEventCreateKeyboardEvent(down)",
            )?;
            ev.set_flags(flags);
            ev.post_to_pid(pid_i32);
            thread::sleep(Duration::from_millis(10));
        }
        for &kc in keys.iter().rev() {
            let ev = CgEvent::wrap(
                unsafe { CGEventCreateKeyboardEvent(src.0, kc, false) },
                "CGEventCreateKeyboardEvent(up)",
            )?;
            ev.set_flags(flags);
            ev.post_to_pid(pid_i32);
            thread::sleep(Duration::from_millis(6));
        }
        for m in mods.iter().rev() {
            let ev = CgEvent::wrap(
                unsafe { CGEventCreateKeyboardEvent(src.0, m.keycode, false) },
                "CGEventCreateKeyboardEvent(mod up)",
            )?;
            ev.set_flags(0);
            ev.post_to_pid(pid_i32);
            thread::sleep(Duration::from_millis(4));
        }
        if i + 1 < n {
            thread::sleep(Duration::from_millis(18));
        }
    }
    Ok(())
}

/// Hold a key directly on a specific macOS process via CGEventPostToPid.
pub(crate) fn key_hold_to_pid(pid: u32, key: &str, ms: u64) -> Result<()> {
    ensure_ax()?;
    let (mods, keys) = parse_combo(key)?;
    let kc = keys.first().copied().context("key_hold requires a non-modifier key")?;
    let src = EventSource::create()?;
    let pid_i32 = pid as i32;
    let mut flags: CGEventFlags = 0;
    for m in &mods {
        flags |= m.flag;
    }
    let down = CgEvent::wrap(
        unsafe { CGEventCreateKeyboardEvent(src.0, kc, true) },
        "CGEventCreateKeyboardEvent(hold down)",
    )?;
    down.set_flags(flags);
    down.post_to_pid(pid_i32);
    thread::sleep(Duration::from_millis(ms.clamp(20, 5000)));
    let up = CgEvent::wrap(
        unsafe { CGEventCreateKeyboardEvent(src.0, kc, false) },
        "CGEventCreateKeyboardEvent(hold up)",
    )?;
    up.set_flags(flags);
    up.post_to_pid(pid_i32);
    Ok(())
}

/// Type unicode text directly to a specific macOS process via CGEventPostToPid so typing
/// inside a virtual display never lands in the user's main browser or terminal.
pub(crate) fn type_text_to_pid(pid: u32, text: &str, enter: bool) -> Result<()> {
    ensure_ax()?;
    let src = EventSource::create()?;
    let pid_i32 = pid as i32;
    let post_vk = |kc: CGKeyCode, down: bool| -> Result<()> {
        let ev = CgEvent::wrap(
            unsafe { CGEventCreateKeyboardEvent(src.0, kc, down) },
            "CGEventCreateKeyboardEvent",
        )?;
        ev.set_flags(0);
        ev.post_to_pid(pid_i32);
        Ok(())
    };
    for ch in text.chars() {
        match ch {
            '\n' | '\r' => {
                post_vk(K_VK_RETURN, true)?;
                thread::sleep(Duration::from_millis(6));
                post_vk(K_VK_RETURN, false)?;
            }
            '\t' => {
                post_vk(K_VK_TAB, true)?;
                thread::sleep(Duration::from_millis(6));
                post_vk(K_VK_TAB, false)?;
            }
            other => {
                let mut buf = [0u16; 2];
                let u16s = other.encode_utf16(&mut buf);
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
                down.post_to_pid(pid_i32);
                thread::sleep(Duration::from_millis(2));
                up.post_to_pid(pid_i32);
            }
        }
        thread::sleep(Duration::from_millis(4));
    }
    if enter {
        thread::sleep(Duration::from_millis(12));
        post_vk(K_VK_RETURN, true)?;
        thread::sleep(Duration::from_millis(8));
        post_vk(K_VK_RETURN, false)?;
    }
    Ok(())
}

/// Resolve private CGEventSetWindowLocation(CGEventRef, CGPoint) via dlsym(RTLD_DEFAULT, ...)
/// once so background window-targeted clicks carry accurate window-local coordinates.
fn cg_event_set_window_location(event: CGEventRef, local_pt: CGPoint) {
    type SetWinLocFn = unsafe extern "C" fn(CGEventRef, CGPoint);
    static FN_PTR: std::sync::OnceLock<Option<SetWinLocFn>> = std::sync::OnceLock::new();
    let func = FN_PTR.get_or_init(|| unsafe {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        let sym = dlsym(RTLD_DEFAULT, c"CGEventSetWindowLocation".as_ptr());
        if sym.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*mut c_void, SetWinLocFn>(sym))
        }
    });
    if let Some(f) = func {
        unsafe { f(event, local_pt) };
    }
}

/// Resolve SLEventPostToPid(pid, event) from SkyLight if already loaded in the process.
/// Falls back cleanly to public CGEventPostToPid when unavailable.
fn post_event_to_pid_bg(pid: i32, event: CGEventRef) {
    type SlPostFn = unsafe extern "C" fn(i32, CGEventRef);
    static SL_FN: std::sync::OnceLock<Option<SlPostFn>> = std::sync::OnceLock::new();
    let func = SL_FN.get_or_init(|| unsafe {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        let sym = dlsym(RTLD_DEFAULT, c"SLEventPostToPid".as_ptr());
        if sym.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*mut c_void, SlPostFn>(sym))
        }
    });
    if let Some(f) = func {
        unsafe { f(pid, event) };
    } else {
        unsafe { CGEventPostToPid(pid, event) };
    }
}

/// Construct a window-bound NSEvent mouse event, convert it to a CGEvent, stamp
/// window-under-mouse fields (3, 7, 91, 92) + window-local location, and post directly
/// to pid via CGEventPostToPid / SLEventPostToPid.
///
/// This NEVER moves the hardware cursor and NEVER changes the frontmost app or active window.
#[allow(clippy::too_many_arguments)]
pub(crate) fn click_in_window_background(
    pid: u32,
    window_id: u32,
    win_bounds: Rect,
    screen_x: i32,
    screen_y: i32,
    button: u8,
    clicks: u8,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let _pool = AutoreleasePool::new();
    let ns_event_cls = objc_class("NSEvent")? as ObjcId;
    let sel_mouse = objc_sel(
        "mouseEventWithType:location:modifierFlags:timestamp:windowNumber:context:eventNumber:clickCount:pressure:",
    )?;
    let sel_cgevent = objc_sel("CGEvent")?;

    type MouseEventFn = unsafe extern "C" fn(
        ObjcId,
        ObjcSel,
        usize,   // NSEventType
        CGPoint, // location
        usize,   // NSEventModifierFlags
        f64,     // timestamp
        isize,   // windowNumber
        ObjcId,  // context (nil)
        isize,   // eventNumber
        isize,   // clickCount
        f32,     // pressure
    ) -> ObjcId;
    let make_ns_mouse: MouseEventFn = unsafe { std::mem::transmute(objc_msgSend as *const ()) };

    let (ns_down, ns_up, cg_btn_idx): (usize, usize, i64) = match button {
        1 => (1, 2, 0),   // NSEventTypeLeftMouseDown / Up
        3 => (3, 4, 1),   // NSEventTypeRightMouseDown / Up
        2 => (25, 26, 2), // NSEventTypeOtherMouseDown / Up
        other => bail!("unsupported mouse button {other}"),
    };

    let mods = resolve_mods(modifiers)?;
    let mut cg_flags: CGEventFlags = 0;
    for m in &mods {
        cg_flags |= m.flag;
    }

    let screen_pt = CGPoint {
        x: f64::from(screen_x),
        y: f64::from(screen_y),
    };
    let local_x = f64::from(screen_x - win_bounds.x);
    let local_y_top = f64::from(screen_y - win_bounds.y);
    let local_pt = CGPoint { x: local_x, y: local_y_top };

    let primary_h = unsafe { CGDisplayPixelsHigh(CGMainDisplayID()) } as f64;
    let ns_loc = CGPoint {
        x: local_x,
        y: (primary_h - local_y_top).max(0.0),
    };

    const K_CG_MOUSE_EVENT_SUBTYPE: CGEventField = 7;
    const K_CG_MOUSE_EVENT_WINDOW_UNDER_MOUSE: CGEventField = 91;
    const K_CG_MOUSE_EVENT_WINDOW_CAN_HANDLE: CGEventField = 92;

    let count = clicks.clamp(1, 3);
    for i in 0..count {
        let click_num = isize::from(i + 1);
        for (ev_type, pressure) in [(ns_down, 1.0f32), (ns_up, 0.0f32)] {
            let ns_ev = unsafe {
                make_ns_mouse(
                    ns_event_cls,
                    sel_mouse,
                    ev_type,
                    ns_loc,
                    cg_flags as usize,
                    0.0,
                    window_id as isize,
                    ptr::null_mut(),
                    0,
                    click_num,
                    pressure,
                )
            };
            ensure!(!ns_ev.is_null(), "NSEvent mouseEventWithType returned nil");
            let cg_ev = unsafe { msg_0_id(ns_ev, sel_cgevent) } as CGEventRef;
            ensure!(!cg_ev.is_null(), "NSEvent.CGEvent returned null");
            unsafe {
                CGEventSetIntegerValueField(cg_ev, K_CG_MOUSE_EVENT_BUTTON_NUMBER, cg_btn_idx);
                CGEventSetIntegerValueField(cg_ev, K_CG_MOUSE_EVENT_SUBTYPE, 3);
                CGEventSetIntegerValueField(
                    cg_ev,
                    K_CG_MOUSE_EVENT_WINDOW_UNDER_MOUSE,
                    i64::from(window_id),
                );
                CGEventSetIntegerValueField(
                    cg_ev,
                    K_CG_MOUSE_EVENT_WINDOW_CAN_HANDLE,
                    i64::from(window_id),
                );
                CGEventSetLocation(cg_ev, screen_pt);
                cg_event_set_window_location(cg_ev, local_pt);
                CGEventSetFlags(cg_ev, cg_flags);
            }
            post_event_to_pid_bg(pid as i32, cg_ev);
            thread::sleep(Duration::from_millis(14));
        }
        if i + 1 < count {
            thread::sleep(Duration::from_millis(32));
        }
    }
    Ok(())
}

/// Deliver a zero-cursor, zero-focus-steal scroll wheel event directly to a window's PID
/// on a virtual display by tagging the CGEvent with window location and fields 91/92.
#[allow(clippy::too_many_arguments)]
pub(crate) fn scroll_in_window_background(
    pid: u32,
    window_id: u32,
    win_bounds: Rect,
    screen_x: i32,
    screen_y: i32,
    dx: i32,
    dy: i32,
    modifiers: &[String],
) -> Result<()> {
    ensure_ax()?;
    let mods = resolve_mods(modifiers)?;
    let mut cg_flags: CGEventFlags = 0;
    for m in &mods {
        cg_flags |= m.flag;
    }
    let src = EventSource::create()?;
    let screen_pt = CGPoint {
        x: f64::from(screen_x),
        y: f64::from(screen_y),
    };
    let local_pt = CGPoint {
        x: f64::from(screen_x - win_bounds.x),
        y: f64::from(screen_y - win_bounds.y),
    };
    const K_CG_MOUSE_EVENT_WINDOW_UNDER_MOUSE: CGEventField = 91;
    const K_CG_MOUSE_EVENT_WINDOW_CAN_HANDLE: CGEventField = 92;

    let post_scroll = |v_delta: i32, h_delta: i32| -> Result<()> {
        let ev = CgEvent::wrap(
            unsafe {
                CGEventCreateScrollWheelEvent2(
                    src.0,
                    K_CG_SCROLL_EVENT_UNIT_LINE,
                    2,
                    v_delta,
                    h_delta,
                    0,
                )
            },
            "CGEventCreateScrollWheelEvent2",
        )?;
        unsafe {
            CGEventSetLocation(ev.0, screen_pt);
            cg_event_set_window_location(ev.0, local_pt);
            CGEventSetIntegerValueField(
                ev.0,
                K_CG_MOUSE_EVENT_WINDOW_UNDER_MOUSE,
                i64::from(window_id),
            );
            CGEventSetIntegerValueField(
                ev.0,
                K_CG_MOUSE_EVENT_WINDOW_CAN_HANDLE,
                i64::from(window_id),
            );
            CGEventSetFlags(ev.0, cg_flags);
        }
        post_event_to_pid_bg(pid as i32, ev.0);
        thread::sleep(Duration::from_millis(8));
        Ok(())
    };

    if dy != 0 {
        let dir = if dy > 0 { -1 } else { 1 };
        let count = dy.unsigned_abs().min(60);
        for _ in 0..count {
            post_scroll(dir, 0)?;
        }
    }
    if dx != 0 {
        let dir = if dx > 0 { -1 } else { 1 };
        let count = dx.unsigned_abs().min(60);
        for _ in 0..count {
            post_scroll(0, dir)?;
        }
    }
    Ok(())
}

