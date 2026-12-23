//! macOS CGVirtualDisplay private CoreGraphics ObjC runtime backend.

use anyhow::{Result, ensure};
use std::ffi::{CString, c_char, c_void};

type ObjcId = *mut c_void;
type ObjcClass = *const c_void;
type ObjcSel = *const c_void;
type CGDirectDisplayID = u32;

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> ObjcClass;
    fn sel_registerName(name: *const c_char) -> ObjcSel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

type CGDisplayConfigRef = *mut c_void;
type CGError = i32;
const K_CG_ERROR_SUCCESS: CGError = 0;
const K_CG_NULL_DIRECT_DISPLAY: CGDirectDisplayID = 0;
const K_CG_CONFIGURE_FOR_SESSION: u32 = 1;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> CGDirectDisplayID;
    fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    fn CGDisplayMirrorsDisplay(display: CGDirectDisplayID) -> CGDirectDisplayID;
    fn CGDisplayIsInMirrorSet(display: CGDirectDisplayID) -> u32;
    fn CGGetOnlineDisplayList(
        max_displays: u32,
        online_displays: *mut CGDirectDisplayID,
        display_count: *mut u32,
    ) -> CGError;
    fn CGBeginDisplayConfiguration(config: *mut CGDisplayConfigRef) -> CGError;
    fn CGConfigureDisplayOrigin(
        config: CGDisplayConfigRef,
        display: CGDirectDisplayID,
        x: i32,
        y: i32,
    ) -> CGError;
    fn CGConfigureDisplayMirrorOfDisplay(
        config: CGDisplayConfigRef,
        display: CGDirectDisplayID,
        master: CGDirectDisplayID,
    ) -> CGError;
    fn CGCompleteDisplayConfiguration(config: CGDisplayConfigRef, option: u32) -> CGError;
    fn CGCancelDisplayConfiguration(config: CGDisplayConfigRef) -> CGError;
}

/// Ensure the newly created virtual display NEVER mirrors the user's physical display
/// and NEVER steals main-display status (origin 0,0) from it.
///
/// macOS WindowServer sometimes defaults a newly attached `CGVirtualDisplay` into a
/// mirror set with the built-in display (which forces the built-in display to match the
/// virtual display's resolution/scaling — "zooming in" and hijacking the whole screen),
/// or promotes the virtual display to `CGMainDisplayID()`.
fn ensure_extended_and_preserve_main(prev_main: CGDirectDisplayID, virt_id: CGDirectDisplayID) {
    // Give WindowServer a brief moment to settle its initial arrangement, then enforce twice
    // in case a late CoreGraphics topology pass re-applies a remembered mirror arrangement.
    for delay_ms in [0u64, 150u64] {
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        unsafe {
            let cur_main = CGMainDisplayID();
            let main_mirrors = CGDisplayMirrorsDisplay(prev_main);
            let virt_in_mirror = CGDisplayIsInMirrorSet(virt_id) != 0;
            let main_in_mirror = CGDisplayIsInMirrorSet(prev_main) != 0;
            let virt_bounds = CGDisplayBounds(virt_id);
            let overlaps_main = prev_main != 0
                && prev_main != virt_id
                && virt_bounds.origin.x.abs() < 1.0
                && virt_bounds.origin.y.abs() < 1.0;

            let needs_fix = (prev_main != 0 && prev_main != virt_id && cur_main == virt_id)
                || main_mirrors == virt_id
                || virt_in_mirror
                || main_in_mirror
                || overlaps_main;

            if !needs_fix {
                continue;
            }

            // 1. Dissolve any mirroring involving either the physical main display or the virtual display.
            if main_mirrors == virt_id || virt_in_mirror || main_in_mirror {
                let mut cfg: CGDisplayConfigRef = std::ptr::null_mut();
                if CGBeginDisplayConfiguration(&mut cfg) == K_CG_ERROR_SUCCESS && !cfg.is_null() {
                    let mut ok = true;
                    if main_mirrors == virt_id || main_in_mirror {
                        if CGConfigureDisplayMirrorOfDisplay(cfg, prev_main, K_CG_NULL_DIRECT_DISPLAY)
                            != K_CG_ERROR_SUCCESS
                        {
                            ok = false;
                        }
                    }
                    if virt_in_mirror {
                        let _ = CGConfigureDisplayMirrorOfDisplay(cfg, virt_id, K_CG_NULL_DIRECT_DISPLAY);
                    }
                    if ok {
                        let _ = CGCompleteDisplayConfiguration(cfg, K_CG_CONFIGURE_FOR_SESSION);
                    } else {
                        let _ = CGCancelDisplayConfiguration(cfg);
                    }
                }
            }

            // 2. Keep prev_main at (0, 0) and park the virtual display to the far right of all
            //    existing displays so it acts as an extended space and never touches the main screen.
            if prev_main != 0 && prev_main != virt_id {
                let mut max_right: i32 = 0;
                let mut ids = [0u32; 16];
                let mut count: u32 = 0;
                if CGGetOnlineDisplayList(16, ids.as_mut_ptr(), &mut count) == K_CG_ERROR_SUCCESS {
                    for &d in &ids[..(count as usize).min(16)] {
                        if d == virt_id {
                            continue;
                        }
                        let b = CGDisplayBounds(d);
                        if b.size.width.is_finite() && b.size.width > 0.0 {
                            let right = (b.origin.x + b.size.width).round() as i32;
                            if right > max_right {
                                max_right = right;
                            }
                        }
                    }
                }
                if max_right <= 0 {
                    let mb = CGDisplayBounds(prev_main);
                    max_right = mb.size.width.round().max(1920.0) as i32;
                }

                let mut cfg: CGDisplayConfigRef = std::ptr::null_mut();
                if CGBeginDisplayConfiguration(&mut cfg) == K_CG_ERROR_SUCCESS && !cfg.is_null() {
                    let e1 = CGConfigureDisplayOrigin(cfg, prev_main, 0, 0);
                    let e2 = CGConfigureDisplayOrigin(cfg, virt_id, max_right, 0);
                    if e1 == K_CG_ERROR_SUCCESS && e2 == K_CG_ERROR_SUCCESS {
                        let _ = CGCompleteDisplayConfiguration(cfg, K_CG_CONFIGURE_FOR_SESSION);
                    } else {
                        let _ = CGCancelDisplayConfiguration(cfg);
                    }
                }
            }
        }
    }
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
}

struct AutoreleasePool(*mut c_void);
impl AutoreleasePool {
    fn new() -> Self {
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}
impl Drop for AutoreleasePool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) };
    }
}

fn cls(name: &str) -> Result<ObjcClass> {
    let c = CString::new(name)?;
    let ptr = unsafe { objc_getClass(c.as_ptr()) };
    ensure!(!ptr.is_null(), "CoreGraphics class {name} unavailable on this macOS version");
    Ok(ptr)
}

fn sel(name: &str) -> Result<ObjcSel> {
    let c = CString::new(name)?;
    let ptr = unsafe { sel_registerName(c.as_ptr()) };
    ensure!(!ptr.is_null(), "ObjC selector {name} unavailable");
    Ok(ptr)
}

unsafe fn msg0_id(t: ObjcId, s: ObjcSel) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s) }
}
unsafe fn msg0_void(t: ObjcId, s: ObjcSel) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s) };
}
unsafe fn msg0_u32(t: ObjcId, s: ObjcSel) -> u32 {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> u32 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s) }
}
unsafe fn msg1_id_id(t: ObjcId, s: ObjcSel, a: ObjcId) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, a) }
}
unsafe fn msg1_id_bool(t: ObjcId, s: ObjcSel, a: ObjcId) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, a) != 0 }
}
unsafe fn msg1_id_void(t: ObjcId, s: ObjcSel, a: ObjcId) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, a) };
}
unsafe fn msg1_u32_void(t: ObjcId, s: ObjcSel, a: u32) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, u32) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, a) };
}
unsafe fn msg1_size_void(t: ObjcId, s: ObjcSel, a: CGSize) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGSize) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, a) };
}
unsafe fn msg1_point_void(t: ObjcId, s: ObjcSel, a: CGPoint) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGPoint) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, a) };
}
unsafe fn msg1_cstr_id(t: ObjcId, s: ObjcSel, a: *const c_char) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_char) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, a) }
}
unsafe fn msg3_mode_init(t: ObjcId, s: ObjcSel, w: usize, h: usize, hz: f64) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize, usize, f64) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, s, w, h, hz) }
}

pub struct VirtualDisplayHandle {
    /// Retained CGVirtualDisplay ObjC instance; dropping releases it and removes the virtual monitor.
    display_obj: ObjcId,
    queue: *mut c_void,
    display_id: CGDirectDisplayID,
}

// CGVirtualDisplay is retained by handle and dropped cleanly when the display is destroyed.
unsafe impl Send for VirtualDisplayHandle {}
unsafe impl Sync for VirtualDisplayHandle {}

impl VirtualDisplayHandle {
    pub fn create(name: &str, width: u32, height: u32, serial: u32) -> Result<Self> {
        let prev_main = unsafe { CGMainDisplayID() };
        let _pool = AutoreleasePool::new();
        let sel_alloc = sel("alloc")?;
        let sel_init = sel("init")?;

        // 1. CGVirtualDisplayDescriptor
        let desc_cls = cls("CGVirtualDisplayDescriptor")? as ObjcId;
        let desc = unsafe { msg0_id(msg0_id(desc_cls, sel_alloc), sel_init) };
        ensure!(!desc.is_null(), "failed to allocate CGVirtualDisplayDescriptor");

        let ns_cls = cls("NSString")? as ObjcId;
        let c_name = CString::new(name)?;
        let ns_name = unsafe { msg1_cstr_id(ns_cls, sel("stringWithUTF8String:")?, c_name.as_ptr()) };

        let q_label = CString::new(format!("dev.world.display.{serial}"))?;
        let queue = unsafe { dispatch_queue_create(q_label.as_ptr(), std::ptr::null()) };
        ensure!(!queue.is_null(), "dispatch_queue_create failed");

        let mm = CGSize {
            width: (f64::from(width) / 110.0) * 25.4,
            height: (f64::from(height) / 110.0) * 25.4,
        };

        unsafe {
            msg1_id_void(desc, sel("setName:")?, ns_name);
            msg1_u32_void(desc, sel("setMaxPixelsWide:")?, width);
            msg1_u32_void(desc, sel("setMaxPixelsHigh:")?, height);
            msg1_size_void(desc, sel("setSizeInMillimeters:")?, mm);
            msg1_u32_void(desc, sel("setVendorID:")?, 0x5752); // "WR"
            msg1_u32_void(desc, sel("setProductID:")?, 0x0001);
            msg1_u32_void(desc, sel("setSerialNum:")?, serial);
            msg1_point_void(desc, sel("setRedPrimary:")?, CGPoint { x: 0.6797, y: 0.3203 });
            msg1_point_void(desc, sel("setGreenPrimary:")?, CGPoint { x: 0.2559, y: 0.6983 });
            msg1_point_void(desc, sel("setBluePrimary:")?, CGPoint { x: 0.1494, y: 0.0557 });
            msg1_point_void(desc, sel("setWhitePoint:")?, CGPoint { x: 0.3125, y: 0.3291 });
            msg1_id_void(desc, sel("setQueue:")?, queue);
        }

        // 2. CGVirtualDisplay
        let disp_cls = cls("CGVirtualDisplay")? as ObjcId;
        let disp_alloc = unsafe { msg0_id(disp_cls, sel_alloc) };
        let display_obj = unsafe { msg1_id_id(disp_alloc, sel("initWithDescriptor:")?, desc) };
        unsafe { msg0_void(desc, sel("release")?) };
        if display_obj.is_null() {
            unsafe { dispatch_release(queue) };
            anyhow::bail!("CGVirtualDisplay initWithDescriptor: returned nil");
        }

        // 3. CGVirtualDisplayMode + CGVirtualDisplaySettings
        let mode_cls = cls("CGVirtualDisplayMode")? as ObjcId;
        let mode_alloc = unsafe { msg0_id(mode_cls, sel_alloc) };
        let mode = unsafe {
            msg3_mode_init(
                mode_alloc,
                sel("initWithWidth:height:refreshRate:")?,
                width as usize,
                height as usize,
                60.0,
            )
        };
        let arr_cls = cls("NSArray")? as ObjcId;
        let modes_arr = unsafe { msg1_id_id(arr_cls, sel("arrayWithObject:")?, mode) };

        let settings_cls = cls("CGVirtualDisplaySettings")? as ObjcId;
        let settings = unsafe { msg0_id(msg0_id(settings_cls, sel_alloc), sel_init) };
        unsafe {
            msg1_u32_void(settings, sel("setHiDPI:")?, 0);
            msg1_id_void(settings, sel("setModes:")?, modes_arr);
        }

        let applied = unsafe { msg1_id_bool(display_obj, sel("applySettings:")?, settings) };
        unsafe {
            msg0_void(mode, sel("release")?);
            msg0_void(settings, sel("release")?);
        }
        if !applied {
            unsafe {
                msg0_void(display_obj, sel("release")?);
                dispatch_release(queue);
            }
            anyhow::bail!("CGVirtualDisplay applySettings: returned false");
        }

        let display_id = unsafe { msg0_u32(display_obj, sel("displayID")?) };
        ensure!(display_id != 0, "CGVirtualDisplay returned displayID 0");
        ensure_extended_and_preserve_main(prev_main, display_id);
        Ok(Self {
            display_obj,
            queue,
            display_id,
        })
    }

    pub fn display_id(&self) -> CGDirectDisplayID {
        self.display_id
    }
}

impl Drop for VirtualDisplayHandle {
    fn drop(&mut self) {
        if !self.display_obj.is_null() {
            if let Ok(rel) = sel("release") {
                unsafe { msg0_void(self.display_obj, rel) };
            }
            self.display_obj = std::ptr::null_mut();
        }
        if !self.queue.is_null() {
            unsafe { dispatch_release(self.queue) };
            self.queue = std::ptr::null_mut();
        }
    }
}

/// Launch an isolated macOS Google Chrome instance routed through `egress_proxy_port`
/// on the virtual display rect so `--allow-domains` is enforced at the network egress layer.
pub(super) fn launch_proxied_chrome_on_rect(
    display_id: &str,
    url: &str,
    proxy_port: u16,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Result<(String, u32)> {
    let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
    ensure!(
        std::path::Path::new(chrome).exists(),
        "Google Chrome not found at {chrome}"
    );
    let profile_dir = crate::config::world_dir()
        .join("displays")
        .join(display_id)
        .join("chrome-profile");
    let _ = std::fs::create_dir_all(&profile_dir);
    let profile = profile_dir.to_string_lossy().into_owned();
    let child = std::process::Command::new(chrome)
        .args([
            &format!("--user-data-dir={profile}"),
            &format!("--proxy-server=http://127.0.0.1:{proxy_port}"),
            "--no-first-run",
            "--no-default-browser-check",
            &format!("--window-position={x},{y}"),
            &format!("--window-size={w},{h}"),
            "--new-window",
            url,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let pid = child.id();
    Ok((
        format!("opened {url} in isolated Chrome via egress proxy 127.0.0.1:{proxy_port}"),
        pid,
    ))
}

pub fn display_bounds(display_id: CGDirectDisplayID) -> Option<(i32, i32, u32, u32)> {
    let b = unsafe { CGDisplayBounds(display_id) };
    if !b.size.width.is_finite() || !b.size.height.is_finite() || b.size.width < 1.0 || b.size.height < 1.0 {
        return None;
    }
    Some((
        b.origin.x.round() as i32,
        b.origin.y.round() as i32,
        b.size.width.round() as u32,
        b.size.height.round() as u32,
    ))
}
