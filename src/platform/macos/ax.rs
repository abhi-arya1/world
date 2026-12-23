//! Accessibility (AXUIElement) helpers, tree scanning, and control press/fill.

use super::ffi::{
    AXIsProcessTrusted, AXUIElementCopyAttributeValue, AXUIElementCreateApplication,
    AXUIElementCreateSystemWide, AXUIElementGetPid, AXUIElementGetTypeID, AXUIElementPerformAction,
    AXUIElementRef, AXUIElementSetAttributeValue, AXValueGetTypeID, AXValueGetValue,
    CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex, CFGetTypeID, CFRetain, CFTypeID,
    CFTypeRef, CGPoint, CGSize, CfOwned, K_AX_ERROR_SUCCESS, cf_bool_to_rust, cf_string,
    cf_string_to_rust, kCFBooleanTrue,
};
use super::input::ensure_ax;
use super::windows::snapshot_windows;
use crate::platform::cdp;
use crate::types::{ControlInfo, Rect, WindowInfo};
use anyhow::{Result, anyhow, bail};
use std::collections::HashMap;
use std::ptr;

const MAX_AX_NODES: usize = 2048;
const MAX_AX_DEPTH: usize = 28;
const MAX_AX_CONTROLS: usize = 192;

pub(super) fn ax_copy_attr(elem: AXUIElementRef, attr_name: &str) -> Option<CfOwned> {
    let attr = cf_string(attr_name).ok()?;
    let mut out: CFTypeRef = ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(elem, attr.as_ptr(), &mut out) };
    if err != K_AX_ERROR_SUCCESS {
        return None;
    }
    CfOwned::new(out)
}

fn ax_pid(elem: &CfOwned) -> Option<u32> {
    let mut pid: i32 = 0;
    if unsafe { AXUIElementGetPid(elem.as_ptr(), &mut pid) } != K_AX_ERROR_SUCCESS || pid <= 0 {
        return None;
    }
    Some(pid as u32)
}

pub(super) fn ax_bounds(elem: AXUIElementRef) -> Option<Rect> {
    let pos = ax_copy_attr(elem, "AXPosition")?;
    let size = ax_copy_attr(elem, "AXSize")?;
    let mut p = CGPoint::default();
    let mut s = CGSize::default();
    unsafe {
        if CFGetTypeID(pos.as_ptr()) != AXValueGetTypeID()
            || CFGetTypeID(size.as_ptr()) != AXValueGetTypeID()
            || AXValueGetValue(pos.as_ptr(), 1, ptr::addr_of_mut!(p).cast()) == 0
            || AXValueGetValue(size.as_ptr(), 2, ptr::addr_of_mut!(s).cast()) == 0
        {
            return None;
        }
    }
    let r = Rect {
        x: p.x.round() as i32,
        y: p.y.round() as i32,
        w: s.width.round() as i32,
        h: s.height.round() as i32,
    };
    r.is_valid().then_some(r)
}

pub(super) fn ax_string(elem: AXUIElementRef, attr: &str) -> Option<String> {
    let v = ax_copy_attr(elem, attr)?;
    let s = unsafe { cf_string_to_rust(v.as_ptr()) }?;
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn ax_bool(elem: AXUIElementRef, attr: &str) -> bool {
    ax_copy_attr(elem, attr)
        .and_then(|v| unsafe { cf_bool_to_rust(v.as_ptr()) })
        .unwrap_or(false)
}

pub(super) fn live_ax_focus() -> Option<(u32, CfOwned)> {
    if unsafe { AXIsProcessTrusted() } == 0 {
        return None;
    }
    let sys = CfOwned::new(unsafe { AXUIElementCreateSystemWide() })?;
    let app = ax_copy_attr(sys.as_ptr(), "AXFocusedApplication")?;
    let pid = ax_pid(&app)?;
    // Prefer AXFocusedWindow, fall back to AXMainWindow (sheets/alerts sometimes only expose one)
    let win = ax_copy_attr(app.as_ptr(), "AXFocusedWindow")
        .or_else(|| ax_copy_attr(app.as_ptr(), "AXMainWindow"))?;
    Some((pid, win))
}

pub(super) fn bounds_dist(a: Rect, b: Rect) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.w - b.w).abs() + (a.h - b.h).abs()
}

/// Tell Chromium/Electron apps to materialize their full web-content Accessibility tree
/// (inputs, buttons, links) without requiring VoiceOver. Best-effort, idempotent.
pub(super) fn ensure_ax_enhanced_ui(pid: u32) {
    if unsafe { AXIsProcessTrusted() } == 0 {
        return;
    }
    let Some(app_el) = CfOwned::new(unsafe { AXUIElementCreateApplication(pid as i32) }) else {
        return;
    };
    if let Ok(attr) = cf_string("AXEnhancedUserInterface") {
        let _ = unsafe {
            AXUIElementSetAttributeValue(app_el.as_ptr(), attr.as_ptr(), kCFBooleanTrue)
        };
    }
}

fn is_interactive_role(role: &str) -> bool {
    matches!(
        role,
        "AXButton"
            | "AXCheckBox"
            | "AXRadioButton"
            | "AXPopUpButton"
            | "AXMenuButton"
            | "AXMenuItem"
            | "AXTab"
            | "AXLink"
            | "AXSlider"
            | "AXSwitch"
            | "AXTextField"
            | "AXTextArea"
            | "AXComboBox"
            | "AXSearchField"
            | "AXIncrementor"
            | "AXDisclosureTriangle"
            | "AXRow"
            | "AXCell"
    )
}

fn control_id_hash(role: &str, name: &str, bounds: Option<Rect>, idx: usize) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    feed(role.as_bytes());
    feed(name.as_bytes());
    if name.trim().is_empty() {
        if let Some(b) = bounds {
            feed(&b.x.to_le_bytes());
            feed(&b.y.to_le_bytes());
            feed(&b.w.to_le_bytes());
            feed(&b.h.to_le_bytes());
        }
    }
    feed(&(idx as u64).to_le_bytes());
    format!("ax-{:08x}", (h & 0xFFFF_FFFF) as u32)
}

struct AxScanner {
    elem_type: CFTypeID,
    remaining: usize,
    controls: Vec<ControlInfo>,
    seen_counts: HashMap<(String, String, Option<(i32, i32, i32, i32)>), usize>,
}

impl AxScanner {
    fn visit(&mut self, elem: AXUIElementRef, depth: usize) {
        if self.remaining == 0 || self.controls.len() >= MAX_AX_CONTROLS || elem.is_null() {
            return;
        }
        self.remaining -= 1;
        if unsafe { CFGetTypeID(elem) } != self.elem_type {
            return;
        }
        let Some(role) = ax_string(elem, "AXRole") else { return };
        if depth > 0 && (role == "AXApplication" || role == "AXWindow") {
            return;
        }
        let sensitive = role.contains("Secure") || ax_bool(elem, "AXProtectedContent");
        if is_interactive_role(&role) {
            let name = if sensitive {
                "[redacted]".to_string()
            } else {
                ax_string(elem, "AXTitle")
                    .or_else(|| ax_string(elem, "AXDescription"))
                    .or_else(|| ax_string(elem, "AXValue"))
                    .unwrap_or_default()
            };
            let bounds = ax_bounds(elem);
            let key = (role.clone(), name.clone(), bounds.map(|b| (b.x, b.y, b.w, b.h)));
            let idx = *self.seen_counts.entry(key).and_modify(|c| *c += 1).or_insert(0);
            let id = control_id_hash(&role, &name, bounds, idx);
            self.controls.push(ControlInfo {
                id,
                role: role.clone(),
                name,
                enabled: ax_bool(elem, "AXEnabled"),
                focused: ax_bool(elem, "AXFocused"),
                bounds,
                selector: None,
            });
        }
        if sensitive
            || depth >= MAX_AX_DEPTH
            || self.remaining == 0
            || self.controls.len() >= MAX_AX_CONTROLS
        {
            return;
        }
        if let Some(children) = ax_copy_attr(elem, "AXChildren") {
            if unsafe { CFGetTypeID(children.as_ptr()) == CFArrayGetTypeID() } {
                let n = unsafe { CFArrayGetCount(children.as_ptr()) };
                for i in 0..n {
                    if self.remaining == 0 || self.controls.len() >= MAX_AX_CONTROLS {
                        break;
                    }
                    self.visit(unsafe { CFArrayGetValueAtIndex(children.as_ptr(), i) }, depth + 1);
                }
            }
        }
    }
}

struct AxPressFinder<'a> {
    elem_type: CFTypeID,
    target_id: &'a str,
    remaining: usize,
    seen_counts: HashMap<(String, String, Option<(i32, i32, i32, i32)>), usize>,
    found: Option<CfOwned>,
}

impl<'a> AxPressFinder<'a> {
    fn visit(&mut self, elem: AXUIElementRef, depth: usize) {
        if self.found.is_some() || self.remaining == 0 || elem.is_null() {
            return;
        }
        self.remaining -= 1;
        if unsafe { CFGetTypeID(elem) } != self.elem_type {
            return;
        }
        let Some(role) = ax_string(elem, "AXRole") else { return };
        if depth > 0 && (role == "AXApplication" || role == "AXWindow") {
            return;
        }
        let sensitive = role.contains("Secure") || ax_bool(elem, "AXProtectedContent");
        if is_interactive_role(&role) {
            let name = if sensitive {
                "[redacted]".to_string()
            } else {
                ax_string(elem, "AXTitle")
                    .or_else(|| ax_string(elem, "AXDescription"))
                    .or_else(|| ax_string(elem, "AXValue"))
                    .unwrap_or_default()
            };
            let bounds = ax_bounds(elem);
            let key = (role.clone(), name.clone(), bounds.map(|b| (b.x, b.y, b.w, b.h)));
            let idx = *self.seen_counts.entry(key).and_modify(|c| *c += 1).or_insert(0);
            let id = control_id_hash(&role, &name, bounds, idx);
            if id == self.target_id {
                unsafe { CFRetain(elem) };
                self.found = CfOwned::new(elem);
                return;
            }
        }
        if sensitive || depth >= MAX_AX_DEPTH || self.remaining == 0 {
            return;
        }
        if let Some(children) = ax_copy_attr(elem, "AXChildren") {
            if unsafe { CFGetTypeID(children.as_ptr()) == CFArrayGetTypeID() } {
                let n = unsafe { CFArrayGetCount(children.as_ptr()) };
                for i in 0..n {
                    if self.found.is_some() || self.remaining == 0 {
                        break;
                    }
                    self.visit(unsafe { CFArrayGetValueAtIndex(children.as_ptr(), i) }, depth + 1);
                }
            }
        }
    }
}

fn ax_window_for_id(window_id: u32, wins: &[WindowInfo]) -> Option<CfOwned> {
    let target = wins.iter().find(|w| w.id == window_id)?;
    let app_el = CfOwned::new(unsafe { AXUIElementCreateApplication(target.pid as i32) })?;
    let arr = ax_copy_attr(app_el.as_ptr(), "AXWindows")?;
    if unsafe { CFGetTypeID(arr.as_ptr()) != CFArrayGetTypeID() } {
        return None;
    }
    let n = unsafe { CFArrayGetCount(arr.as_ptr()) };
    let mut best: Option<(AXUIElementRef, i32)> = None;
    for i in 0..n {
        let w = unsafe { CFArrayGetValueAtIndex(arr.as_ptr(), i) };
        if let Some(b) = ax_bounds(w) {
            let d = bounds_dist(b, target.bounds);
            if d <= 96 && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((w, d));
            }
        }
    }
    let (win_el, _) = best.or_else(|| {
        (n > 0).then(|| (unsafe { CFArrayGetValueAtIndex(arr.as_ptr(), 0) }, 0))
    })?;
    unsafe { CFRetain(win_el) };
    CfOwned::new(win_el)
}

pub(super) fn list_controls(
    query: Option<&str>,
    window_id: Option<u32>,
) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)> {
    let (active, wins) = snapshot_windows()?;
    let inspected_info = if let Some(wid) = window_id {
        wins.iter().find(|w| w.id == wid).cloned().or(active.clone())
    } else {
        active.clone()
    };
    let try_cdp = |tw: &WindowInfo| -> Option<(Vec<ControlInfo>, String)> {
        if !cdp::is_chromium_app(&tw.app) {
            return None;
        }
        let port = cdp::detect_port_for_windows(Some(tw.pid), &wins)?;
        let (ctrls, note) = cdp::list_controls(port, Some(tw), query).ok()?;
        (!ctrls.is_empty()).then_some((ctrls, note))
    };
    if unsafe { AXIsProcessTrusted() } == 0 {
        if let Some(ref tw) = inspected_info {
            if let Some((cdp_controls, cdp_note)) = try_cdp(tw) {
                return Ok((inspected_info, cdp_controls, Some(cdp_note)));
            }
        }
        return Ok((
            inspected_info,
            Vec::new(),
            Some("Accessibility permission not granted".into()),
        ));
    }
    if let Some(ref tw) = inspected_info {
        if cdp::is_chromium_app(&tw.app) {
            ensure_ax_enhanced_ui(tw.pid);
        }
    }
    let target_win = if let Some(wid) = window_id {
        ax_window_for_id(wid, &wins)
    } else {
        live_ax_focus().map(|(_, w)| w)
    };
    let Some(win) = target_win else {
        if let Some(ref tw) = inspected_info {
            if let Some((cdp_controls, cdp_note)) = try_cdp(tw) {
                return Ok((inspected_info, cdp_controls, Some(cdp_note)));
            }
        }
        let msg = if let Some(wid) = window_id {
            format!("Window {wid} did not expose an Accessibility element")
        } else {
            "Focused app did not expose an Accessibility window".into()
        };
        return Ok((inspected_info, Vec::new(), Some(msg)));
    };
    let mut scanner = AxScanner {
        elem_type: unsafe { AXUIElementGetTypeID() },
        remaining: MAX_AX_NODES,
        controls: Vec::new(),
        seen_counts: HashMap::new(),
    };
    scanner.visit(win.as_ptr(), 0);
    if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let needle = q.to_ascii_lowercase();
        scanner.controls.retain(|c| {
            c.name.to_ascii_lowercase().contains(&needle)
                || c.role.to_ascii_lowercase().contains(&needle)
                || c.id.eq_ignore_ascii_case(&needle)
        });
    }
    if let Some(ref tw) = inspected_info {
        if let Some((cdp_controls, cdp_note)) = try_cdp(tw) {
            if scanner.controls.is_empty() {
                return Ok((inspected_info, cdp_controls, Some(cdp_note)));
            }
            scanner.controls.extend(cdp_controls);
            return Ok((inspected_info, scanner.controls, Some(format!("macOS AX + {cdp_note}"))));
        }
    }
    Ok((inspected_info, scanner.controls, None))
}

pub(super) fn press_control(
    id: &str,
    window_id: Option<u32>,
    click_fallback: impl FnOnce(i32, i32) -> Result<()>,
) -> Result<bool> {
    if id.starts_with("cdp:") {
        let (active, wins) = snapshot_windows()?;
        let target = window_id
            .and_then(|wid| wins.iter().find(|w| w.id == wid).cloned())
            .or(active);
        if let Some(port) = cdp::detect_port_for_windows(target.as_ref().map(|w| w.pid), &wins) {
            return cdp::press_control(port, target.as_ref(), id);
        }
        return Ok(false);
    }
    ensure_ax()?;
    let target_win = if let Some(wid) = window_id {
        let (_, wins) = snapshot_windows()?;
        ax_window_for_id(wid, &wins)
    } else {
        live_ax_focus().map(|(_, w)| w)
    };
    let Some(win) = target_win else {
        return Ok(false);
    };
    let mut finder = AxPressFinder {
        elem_type: unsafe { AXUIElementGetTypeID() },
        target_id: id.trim(),
        remaining: MAX_AX_NODES,
        seen_counts: HashMap::new(),
        found: None,
    };
    finder.visit(win.as_ptr(), 0);
    let Some(elem) = finder.found else {
        return Ok(false);
    };
    let action = cf_string("AXPress")?;
    let err = unsafe { AXUIElementPerformAction(elem.as_ptr(), action.as_ptr()) };
    if err == K_AX_ERROR_SUCCESS {
        return Ok(true);
    }
    // Fallback: some macOS controls (AXTab, AXRow, AXCell) reject AXPress; click their bounds center instead
    if let Some(b) = ax_bounds(elem.as_ptr()) {
        click_fallback(b.x + b.w / 2, b.y + b.h / 2)?;
        return Ok(true);
    }
    bail!("AXPress failed with AXError {err} and control has no bounds")
}

pub(super) fn fill_control(
    id: &str,
    text: &str,
    enter: bool,
    window_id: Option<u32>,
    click_paste_fallback: impl FnOnce(i32, i32) -> Result<()>,
    press_enter: impl FnOnce() -> Result<()>,
) -> Result<String> {
    if id.starts_with("cdp:") {
        let (active, wins) = snapshot_windows()?;
        let target = window_id
            .and_then(|wid| wins.iter().find(|w| w.id == wid).cloned())
            .or(active);
        if let Some(port) = cdp::detect_port_for_windows(target.as_ref().map(|w| w.pid), &wins) {
            let (ctrls, _) = cdp::list_controls(port, target.as_ref(), None)?;
            let ctrl = ctrls
                .into_iter()
                .find(|c| c.id == id)
                .ok_or_else(|| anyhow!("CDP control {id} not found"))?;
            if let Some(sel) = ctrl.selector {
                if let Some(ref tw) = target {
                    let mut sess = cdp::CdpWebSession::connect(tw)?;
                    sess.run_step(&crate::types::Step::WebFill {
                        selector: sel.clone(),
                        text: text.to_string(),
                        enter,
                    })?;
                    return Ok(format!("filled {id} ({sel}) via CDP"));
                }
            }
            if let Some(b) = ctrl.bounds {
                click_paste_fallback(b.x + b.w / 2, b.y + b.h / 2)?;
                return Ok(format!("filled {id} via click+paste"));
            }
        }
        bail!("CDP control {id} not found");
    }
    ensure_ax()?;
    let target_win = if let Some(wid) = window_id {
        let (_, wins) = snapshot_windows()?;
        ax_window_for_id(wid, &wins)
    } else {
        live_ax_focus().map(|(_, w)| w)
    };
    let Some(win) = target_win else {
        bail!("no Accessibility window available for {id}");
    };
    let mut finder = AxPressFinder {
        elem_type: unsafe { AXUIElementGetTypeID() },
        target_id: id.trim(),
        remaining: MAX_AX_NODES,
        seen_counts: HashMap::new(),
        found: None,
    };
    finder.visit(win.as_ptr(), 0);
    let Some(elem) = finder.found else {
        bail!("AX control {id} not found");
    };
    // Try native AXValue first; verify readback, else fall back to click + Cmd+A + paste.
    let attr = cf_string("AXValue")?;
    let val = cf_string(text)?;
    let err = unsafe { AXUIElementSetAttributeValue(elem.as_ptr(), attr.as_ptr(), val.as_ptr()) };
    if err == K_AX_ERROR_SUCCESS && ax_string(elem.as_ptr(), "AXValue").as_deref() == Some(text) {
        if enter {
            press_enter()?;
        }
        return Ok(format!("filled {id} via macOS AXValue"));
    }
    if let Some(b) = ax_bounds(elem.as_ptr()) {
        click_paste_fallback(b.x + b.w / 2, b.y + b.h / 2)?;
        return Ok(format!("filled {id} via click+paste"));
    }
    bail!("macOS AXValue set failed (AXError {err}) and control {id} has no bounds")
}

pub(super) fn read_ax_text(window_id: Option<u32>, max_chars: usize) -> Result<Option<String>> {
    if unsafe { AXIsProcessTrusted() } == 0 {
        return Ok(None);
    }
    let (_, ctrls, _) = list_controls(None, window_id)?;
    let mut lines: Vec<String> = Vec::new();
    let mut total = 0usize;
    let cap = max_chars.clamp(256, 32_000);
    for c in ctrls {
        let t = c.name.trim();
        if t.is_empty() || lines.last().is_some_and(|p| p == t) {
            continue;
        }
        let rem = cap.saturating_sub(total);
        if rem == 0 {
            break;
        }
        let clipped: String = t.chars().take(rem).collect();
        total += clipped.len() + 1;
        lines.push(clipped);
    }
    Ok((!lines.is_empty()).then(|| lines.join("\n")))
}
