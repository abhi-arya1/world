//! Window enumeration, active window detection, focus activation, and window positioning.

use super::ax::{ax_bounds, ax_copy_attr, ax_string, bounds_dist, live_ax_focus};
use super::ffi::{
    AXIsProcessTrusted, AXUIElementCreateApplication, AXUIElementCreateSystemWide,
    AXUIElementPerformAction, AXUIElementRef, AXUIElementSetAttributeValue, AXValueCreate,
    AutoreleasePool, CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex,
    CFDictionaryGetTypeID, CFDictionaryGetValue, CFGetTypeID, CFNumberGetValue, CFRetain,
    CFTypeRef, CGPoint, CGSize, CGWindowListCopyWindowInfo, CfOwned, K_AX_ERROR_SUCCESS,
    K_CF_NUMBER_FLOAT64_TYPE, K_CG_NULL_WINDOW_ID, K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
    K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY, NS_APP_ACTIVATE_IGNORING_OTHER_APPS, ObjcId,
    cf_number_to_i64, cf_rect_from_dict, cf_string, cf_string_to_rust, kCFBooleanTrue, msg_0_i32,
    msg_0_id, msg_1_i32_id, msg_1_usize_bool, objc_class, objc_sel,
};
use crate::types::WindowInfo;
use anyhow::{Context, Result, bail, ensure};
use std::process::Command;
use std::ptr;
use std::thread;
use std::time::Duration;

pub(super) fn frontmost_app_pid() -> Option<u32> {
    let _pool = AutoreleasePool::new();
    let ws_cls = objc_class("NSWorkspace").ok()? as ObjcId;
    let ws = unsafe { msg_0_id(ws_cls, objc_sel("sharedWorkspace").ok()?) };
    if ws.is_null() {
        return None;
    }
    let app = unsafe { msg_0_id(ws, objc_sel("frontmostApplication").ok()?) };
    if app.is_null() {
        return None;
    }
    let pid = unsafe { msg_0_i32(app, objc_sel("processIdentifier").ok()?) };
    (pid > 0).then_some(pid as u32)
}

pub(super) fn activate_pid(pid: u32) -> Result<()> {
    ensure!(pid > 0 && pid <= i32::MAX as u32, "invalid PID {pid}");
    let _pool = AutoreleasePool::new();
    let cls = objc_class("NSRunningApplication")? as ObjcId;
    let app = unsafe {
        msg_1_i32_id(cls, objc_sel("runningApplicationWithProcessIdentifier:")?, pid as i32)
    };
    ensure!(!app.is_null(), "no running macOS app for PID {pid}");
    let _ = unsafe {
        msg_1_usize_bool(
            app,
            objc_sel("activateWithOptions:")?,
            NS_APP_ACTIVATE_IGNORING_OTHER_APPS,
        )
    };
    Ok(())
}

/// Fallback for macOS 14/15 cooperative activation when NSRunningApplication.activateWithOptions:
/// is silently ignored for background daemons: use AXFrontmost + AppleScript System Events + open -a.
pub(super) fn activate_pid_fallback(pid: u32, app_name: &str) {
    // 1. AXFrontmost on the target AXUIElement application (fast, no subprocess)
    if unsafe { AXIsProcessTrusted() } != 0 {
        if let Some(app_el) = CfOwned::new(unsafe { AXUIElementCreateApplication(pid as i32) }) {
            if let Ok(front_a) = cf_string("AXFrontmost") {
                unsafe {
                    let _ = AXUIElementSetAttributeValue(
                        app_el.as_ptr(),
                        front_a.as_ptr(),
                        kCFBooleanTrue,
                    );
                }
            }
        }
    }
    if frontmost_app_pid() == Some(pid) {
        return;
    }
    // 2. System Events AppleScript targeting exact unix id (respects multiple windows/spaces cleanly)
    let script = format!(
        "tell application \"System Events\" to set frontmost of (first process whose unix id is {pid}) to true"
    );
    let _ = Command::new("/usr/bin/osascript").args(["-e", &script]).output();
    if frontmost_app_pid() == Some(pid) {
        return;
    }
    // 3. Final fallback: open -a <app_name> (always granted activation token by LaunchServices)
    if !app_name.trim().is_empty() {
        let _ = Command::new("/usr/bin/open").args(["-a", app_name]).output();
    }
}

fn list_cg_windows() -> Result<Vec<WindowInfo>> {
    let arr_raw = unsafe {
        CGWindowListCopyWindowInfo(
            K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
            K_CG_NULL_WINDOW_ID,
        )
    };
    let arr = CfOwned::new(arr_raw as CFTypeRef)
        .context("CGWindowListCopyWindowInfo returned null")?;
    let k_num = cf_string("kCGWindowNumber")?;
    let k_pid = cf_string("kCGWindowOwnerPID")?;
    let k_layer = cf_string("kCGWindowLayer")?;
    let k_owner = cf_string("kCGWindowOwnerName")?;
    let k_name = cf_string("kCGWindowName")?;
    let k_bounds = cf_string("kCGWindowBounds")?;
    let k_alpha = cf_string("kCGWindowAlpha")?;

    let count = unsafe { CFArrayGetCount(arr.as_ptr()) };
    let mut out = Vec::new();
    for i in 0..count {
        let item = unsafe { CFArrayGetValueAtIndex(arr.as_ptr(), i) };
        if item.is_null() || unsafe { CFGetTypeID(item) != CFDictionaryGetTypeID() } {
            continue;
        }
        let get = |k: &CfOwned| unsafe { CFDictionaryGetValue(item, k.as_ptr()) };
        let Some(layer) = (unsafe { cf_number_to_i64(get(&k_layer)) }) else { continue };
        // Normal windows (0) + floating panels / modal sheets / NSAlerts (1..=19)
        if !(0..=19).contains(&layer) {
            continue;
        }
        // Skip fully transparent helper strips
        let alpha_ref = get(&k_alpha);
        if !alpha_ref.is_null() {
            let mut alpha: f64 = 1.0;
            if unsafe {
                CFNumberGetValue(
                    alpha_ref,
                    K_CF_NUMBER_FLOAT64_TYPE,
                    (&mut alpha as *mut f64).cast(),
                )
            } != 0
                && alpha <= 0.01
            {
                continue;
            }
        }
        let Some(id_i) = (unsafe { cf_number_to_i64(get(&k_num)) }) else { continue };
        let Some(pid_i) = (unsafe { cf_number_to_i64(get(&k_pid)) }) else { continue };
        let (Ok(id), Ok(pid)) = (u32::try_from(id_i), u32::try_from(pid_i)) else { continue };
        if id == 0 || pid == 0 {
            continue;
        }
        let Some(bounds) = (unsafe { cf_rect_from_dict(get(&k_bounds)) }) else { continue };
        // Filter tiny invisible chrome helper slivers (e.g. 1x1)
        if bounds.w < 20 || bounds.h < 20 {
            continue;
        }
        let app = unsafe { cf_string_to_rust(get(&k_owner)) }
            .unwrap_or_default()
            .trim()
            .to_string();
        let raw_title = unsafe { cf_string_to_rust(get(&k_name)) }
            .unwrap_or_default()
            .trim()
            .to_string();
        if app == "Window Server" || app == "Control Center" || app == "Dock" {
            continue;
        }
        let title = if raw_title.is_empty() { app.clone() } else { raw_title };
        out.push(WindowInfo {
            id,
            pid,
            app,
            title,
            bounds,
            active: false,
            minimized: false,
            layer: Some(layer),
        });
    }
    Ok(out)
}

pub(super) fn snapshot_windows() -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
    let mut wins = list_cg_windows()?;
    let front_pid = frontmost_app_pid();
    let ax = live_ax_focus();

    let mut active_idx: Option<usize> = None;

    // 1. Best match from AXFocusedWindow geometry/title within same PID
    if let Some((ax_pid, ref ax_win)) = ax {
        let ax_b = ax_bounds(ax_win.as_ptr());
        let ax_t = ax_string(ax_win.as_ptr(), "AXTitle");
        if let Some(b) = ax_b {
            let mut best: Option<(usize, i32)> = None;
            for (i, w) in wins.iter().enumerate() {
                if w.pid != ax_pid {
                    continue;
                }
                let d = bounds_dist(w.bounds, b);
                if d <= 96 {
                    // Prefer title match or closest bounds; modals/sheets often have slightly different frame
                    let score = if ax_t.as_deref().is_some_and(|t| t == w.title) {
                        d - 20
                    } else {
                        d
                    };
                    if best.is_none_or(|(_, bd)| score < bd) {
                        best = Some((i, score));
                    }
                }
            }
            if let Some((idx, _)) = best {
                active_idx = Some(idx);
            }
        }
        // If AX focused a modal/sheet that didn't match bounds closely, pick topmost window of that PID
        if active_idx.is_none() {
            active_idx = wins.iter().position(|w| w.pid == ax_pid);
        }
    }

    // 2. Always fall back gracefully to the topmost CGWindow of NSWorkspace.frontmostApplication
    // (fixes the Chrome "Reload site?" NSAlert sheet deadlock completely!)
    if active_idx.is_none() {
        if let Some(fpid) = front_pid {
            // Skip tiny fullscreen menu-bar strips (h <= 100) if a main content window exists right below
            let main_match = wins
                .iter()
                .position(|w| w.pid == fpid && (w.layer.unwrap_or(0) > 0 || w.bounds.h > 150));
            active_idx = main_match.or_else(|| wins.iter().position(|w| w.pid == fpid));
        }
    }

    // 3. Final fallback: topmost visible window
    if active_idx.is_none() && !wins.is_empty() {
        active_idx = Some(0);
    }

    let active = if let Some(idx) = active_idx {
        wins[idx].active = true;
        Some(wins[idx].clone())
    } else {
        None
    };
    Ok((active, wins))
}

pub(super) fn focus_window(id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
    let (_, wins) = snapshot_windows()?;
    let target = if let Some(wid) = id {
        wins.iter().find(|w| w.id == wid).cloned()
    } else if let Some(q) = query {
        let needle = q.trim().to_ascii_lowercase();
        // Prefer exact app/title match, then substring match, preferring main windows over thin strips
        wins.iter()
            .filter(|w| {
                w.title.to_ascii_lowercase().contains(&needle)
                    || w.app.to_ascii_lowercase().contains(&needle)
            })
            .max_by_key(|w| {
                let exact = usize::from(
                    w.app.eq_ignore_ascii_case(&needle) || w.title.eq_ignore_ascii_case(&needle),
                );
                let area = (w.bounds.w as usize).saturating_mul(w.bounds.h as usize);
                (exact, area)
            })
            .cloned()
    } else {
        bail!("focus requires either a window id or query");
    };

    let Some(t) = target else {
        bail!(
            "no matching window found for {}",
            id.map(|i| i.to_string())
                .or_else(|| query.map(str::to_string))
                .unwrap_or_default()
        );
    };

    activate_pid(t.pid)?;

    // Best-effort AXRaise for exact window; NEVER fails on modal sheets or native fullscreen!
    if unsafe { AXIsProcessTrusted() } != 0 {
        if let Some(app_el) = CfOwned::new(unsafe { AXUIElementCreateApplication(t.pid as i32) }) {
            if let Some(arr) = ax_copy_attr(app_el.as_ptr(), "AXWindows") {
                if unsafe { CFGetTypeID(arr.as_ptr()) == CFArrayGetTypeID() } {
                    let n = unsafe { CFArrayGetCount(arr.as_ptr()) };
                    let mut best: Option<(AXUIElementRef, i32)> = None;
                    for i in 0..n {
                        let w = unsafe { CFArrayGetValueAtIndex(arr.as_ptr(), i) };
                        if let Some(b) = ax_bounds(w) {
                            let d = bounds_dist(b, t.bounds);
                            if d <= 96 && best.is_none_or(|(_, bd)| d < bd) {
                                best = Some((w, d));
                            }
                        }
                    }
                    if let Some((win_el, _)) = best {
                        if let (Ok(raise_a), Ok(main_a), Ok(foc_a)) = (
                            cf_string("AXRaise"),
                            cf_string("AXMain"),
                            cf_string("AXFocused"),
                        ) {
                            unsafe {
                                let _ = AXUIElementPerformAction(win_el, raise_a.as_ptr());
                                let _ = AXUIElementSetAttributeValue(
                                    win_el,
                                    main_a.as_ptr(),
                                    kCFBooleanTrue,
                                );
                                let _ = AXUIElementSetAttributeValue(
                                    win_el,
                                    foc_a.as_ptr(),
                                    kCFBooleanTrue,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // Poll up to 180ms for NSRunningApplication.activateWithOptions: + AXRaise to take effect
    let mut active = None;
    for _ in 0..6 {
        thread::sleep(Duration::from_millis(30));
        let (a, _) = snapshot_windows()?;
        if a.as_ref().is_some_and(|w| w.pid == t.pid) {
            active = a;
            break;
        }
        active = a;
    }

    // If macOS 14/15 cooperative activation ignored activateWithOptions:, escalate to AXFrontmost / osascript / open -a
    if !active.as_ref().is_some_and(|w| w.pid == t.pid) {
        activate_pid_fallback(t.pid, &t.app);
        for _ in 0..8 {
            thread::sleep(Duration::from_millis(35));
            let (a, _) = snapshot_windows()?;
            if a.as_ref().is_some_and(|w| w.pid == t.pid) {
                active = a;
                break;
            }
            active = a;
        }
    }

    // Never silently return ok:true when another app (e.g. Slack) is still frontmost!
    if !active.as_ref().is_some_and(|w| w.pid == t.pid) {
        let got = active
            .as_ref()
            .map(|a| format!("{:?} ({}, id {})", a.title, a.app, a.id))
            .unwrap_or_else(|| "none".to_string());
        bail!(
            "focus_failed: requested {:?} ({}, id {}), but active window is still {got}",
            t.title,
            t.app,
            t.id
        );
    }

    Ok(active)
}

/// Move and resize the currently focused macOS window onto the given global rect (e.g. a virtual display).
#[allow(dead_code)]
pub(crate) fn move_focused_window_to_rect(x: i32, y: i32, w: u32, h: u32) -> bool {
    let Some(sys) = CfOwned::new(unsafe { AXUIElementCreateSystemWide() }) else {
        return false;
    };
    let Some(app) = ax_copy_attr(sys.as_ptr(), "AXFocusedApplication") else {
        return false;
    };
    let win = ax_copy_attr(app.as_ptr(), "AXFocusedWindow")
        .or_else(|| ax_copy_attr(app.as_ptr(), "AXMainWindow"));
    let Some(win) = win else {
        return false;
    };
    set_ax_window_rect(win.as_ptr(), x, y, w, h)
}

/// Move and resize a specific process's topmost window onto the given global rect.
pub(crate) fn move_pid_window_to_rect(pid: u32, x: i32, y: i32, w: u32, h: u32) -> bool {
    let Some(app) = CfOwned::new(unsafe { AXUIElementCreateApplication(pid as i32) }) else {
        return false;
    };
    let win = ax_copy_attr(app.as_ptr(), "AXFocusedWindow")
        .or_else(|| ax_copy_attr(app.as_ptr(), "AXMainWindow"))
        .or_else(|| {
            let arr = ax_copy_attr(app.as_ptr(), "AXWindows")?;
            if unsafe { CFGetTypeID(arr.as_ptr()) != CFArrayGetTypeID() } {
                return None;
            }
            if unsafe { CFArrayGetCount(arr.as_ptr()) } <= 0 {
                return None;
            }
            let raw = unsafe { CFArrayGetValueAtIndex(arr.as_ptr(), 0) };
            if raw.is_null() {
                return None;
            }
            unsafe { CFRetain(raw) };
            CfOwned::new(raw)
        });
    let Some(win) = win else {
        return false;
    };
    set_ax_window_rect(win.as_ptr(), x, y, w, h)
}

fn set_ax_window_rect(win: AXUIElementRef, x: i32, y: i32, w: u32, h: u32) -> bool {
    let pt = CGPoint { x: f64::from(x), y: f64::from(y) };
    let sz = CGSize { width: f64::from(w), height: f64::from(h) };
    let Some(pos_val) = CfOwned::new(unsafe { AXValueCreate(1, ptr::addr_of!(pt).cast()) }) else {
        return false;
    };
    let Some(size_val) = CfOwned::new(unsafe { AXValueCreate(2, ptr::addr_of!(sz).cast()) })
    else {
        return false;
    };
    let Ok(pos_attr) = cf_string("AXPosition") else { return false };
    let Ok(size_attr) = cf_string("AXSize") else { return false };
    unsafe {
        let e1 = AXUIElementSetAttributeValue(win, pos_attr.as_ptr(), pos_val.as_ptr());
        let e2 = AXUIElementSetAttributeValue(win, size_attr.as_ptr(), size_val.as_ptr());
        e1 == K_AX_ERROR_SUCCESS || e2 == K_AX_ERROR_SUCCESS
    }
}
