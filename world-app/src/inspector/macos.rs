use super::{capture_screen_crop, InspectEvent, InspectTarget};
use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFMachPortRef = *const c_void;
type CFRunLoopRef = *const c_void;
type CFRunLoopSourceRef = *const c_void;
type CGEventTapProxy = *const c_void;
type CGEventRef = *mut c_void;
type AXUIElementRef = *const c_void;
type AXValueRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CGSize {
    width: f64,
    height: f64,
}

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
const K_CG_EVENT_FLAGS_CHANGED: u32 = 12;
const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFFFFFE;
const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFFFFFF;
const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x00020000;
const K_CG_EVENT_FLAG_MASK_ALTERNATE: u64 = 0x00080000;
const K_CG_EVENT_FLAG_MASK_CONTROL: u64 = 0x00040000;
const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x00100000;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x08000100;
const K_AX_ERROR_SUCCESS: i32 = 0;
const K_AX_VALUE_CGPOINT_TYPE: u32 = 1;
const K_AX_VALUE_CGSIZE_TYPE: u32 = 2;

type CGEventTapCallBack = extern "C" fn(
    proxy: CGEventTapProxy,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetFlags(event: CGEventRef) -> u64;
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;

    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCopyElementAtPosition(
        application: AXUIElementRef,
        x: f32,
        y: f32,
        element: *mut AXUIElementRef,
    ) -> i32;
    fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXValueGetValue(value: AXValueRef, value_type: u32, value_ptr: *mut c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: CFStringRef;
    fn CFMachPortCreateRunLoopSource(
        allocator: CFAllocatorRef,
        port: CFMachPortRef,
        order: isize,
    ) -> CFRunLoopSourceRef;
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRun();
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external_representation: bool,
    ) -> CFStringRef;
    fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> bool;
}

struct TapContext {
    enabled: Arc<AtomicBool>,
    on_event: Arc<dyn Fn(InspectEvent) + Send + Sync + 'static>,
    tap_port: std::sync::atomic::AtomicPtr<c_void>,
    hovering: AtomicBool,
    last_hover_at: Mutex<Instant>,
}

extern "C" fn tap_callback(
    _proxy: CGEventTapProxy,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    if user_info.is_null() {
        return event;
    }
    let ctx = unsafe { &*(user_info as *const TapContext) };

    if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
        || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
    {
        let port = ctx.tap_port.load(Ordering::Relaxed) as CFMachPortRef;
        if !port.is_null() {
            unsafe { CGEventTapEnable(port, true) };
        }
        return event;
    }

    if !ctx.enabled.load(Ordering::Relaxed) {
        return event;
    }

    let flags = unsafe { CGEventGetFlags(event) };
    let has_alt = (flags & K_CG_EVENT_FLAG_MASK_ALTERNATE) != 0;
    let has_shift = (flags & K_CG_EVENT_FLAG_MASK_SHIFT) != 0;
    let has_cmd_or_ctrl = (flags & (K_CG_EVENT_FLAG_MASK_COMMAND | K_CG_EVENT_FLAG_MASK_CONTROL)) != 0;
    let chord_held = has_alt && has_shift && !has_cmd_or_ctrl;

    if event_type == K_CG_EVENT_LEFT_MOUSE_DOWN && chord_held {
        let loc = unsafe { CGEventGetLocation(event) };
        ctx.hovering.store(false, Ordering::Relaxed);
        let on_event = ctx.on_event.clone();
        std::thread::spawn(move || {
            let target = inspect_at_point(loc.x as f32, loc.y as f32);
            on_event(InspectEvent::Select(target));
        });
        // Swallow the ⌥+⇧+Click so it doesn't trigger an unintended action in the target app
        return ptr::null_mut();
    }

    if event_type == K_CG_EVENT_FLAGS_CHANGED {
        if chord_held {
            let loc = unsafe { CGEventGetLocation(event) };
            ctx.hovering.store(true, Ordering::Relaxed);
            let on_event = ctx.on_event.clone();
            std::thread::spawn(move || {
                let (frame, label) = quick_hit_test(loc.x as f32, loc.y as f32);
                on_event(InspectEvent::Hover { frame, label });
            });
        } else if ctx.hovering.swap(false, Ordering::Relaxed) {
            (ctx.on_event)(InspectEvent::Clear);
        }
        return event;
    }

    if event_type == K_CG_EVENT_MOUSE_MOVED && chord_held {
        let should_sample = ctx
            .last_hover_at
            .lock()
            .map(|mut last| {
                if last.elapsed() >= Duration::from_millis(38) {
                    *last = Instant::now();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if should_sample {
            ctx.hovering.store(true, Ordering::Relaxed);
            let loc = unsafe { CGEventGetLocation(event) };
            let on_event = ctx.on_event.clone();
            std::thread::spawn(move || {
                let (frame, label) = quick_hit_test(loc.x as f32, loc.y as f32);
                on_event(InspectEvent::Hover { frame, label });
            });
        }
        return event;
    }

    event
}

pub fn check_permissions() -> super::PermissionsStatus {
    unsafe {
        super::PermissionsStatus {
            accessibility: AXIsProcessTrusted(),
            screen_recording: CGPreflightScreenCaptureAccess(),
        }
    }
}

pub fn request_screen_recording() {
    unsafe {
        let _ = CGRequestScreenCaptureAccess();
    }
}

pub fn spawn_event_tap(
    enabled: Arc<AtomicBool>,
    on_event: Arc<dyn Fn(InspectEvent) + Send + Sync + 'static>,
) {
    std::thread::spawn(move || unsafe {
        let mask: u64 = (1u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_MOUSE_MOVED)
            | (1u64 << K_CG_EVENT_FLAGS_CHANGED);
        let ctx = Box::new(TapContext {
            enabled,
            on_event,
            tap_port: std::sync::atomic::AtomicPtr::new(ptr::null_mut()),
            hovering: AtomicBool::new(false),
            last_hover_at: Mutex::new(Instant::now() - Duration::from_secs(1)),
        });
        let ctx_ptr = Box::into_raw(ctx);

        // Retry silently until Accessibility is granted so toggling it in System Settings
        // activates the OS-wide inspector immediately without needing a restart.
        let tap = loop {
            let port = CGEventTapCreate(
                K_CG_HID_EVENT_TAP,
                K_CG_HEAD_INSERT_EVENT_TAP,
                K_CG_EVENT_TAP_OPTION_DEFAULT,
                mask,
                tap_callback,
                ctx_ptr as *mut c_void,
            );
            if !port.is_null() {
                break port;
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        };

        (*ctx_ptr)
            .tap_port
            .store(tap as *mut c_void, Ordering::Relaxed);

        let source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
        if source.is_null() {
            CFRelease(tap);
            let _ = Box::from_raw(ctx_ptr);
            return;
        }

        let rl = CFRunLoopGetCurrent();
        CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
        CFRunLoopRun();
    });
}

unsafe fn cf_str(s: &str) -> CFStringRef {
    unsafe {
        CFStringCreateWithBytes(
            ptr::null(),
            s.as_ptr(),
            s.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            false,
        )
    }
}

unsafe fn cf_to_string(cf: CFTypeRef) -> Option<String> {
    if cf.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(cf) != CFStringGetTypeID() {
            return None;
        }
        let mut buf = [0i8; 2048];
        if CFStringGetCString(cf, buf.as_mut_ptr(), buf.len() as isize, K_CF_STRING_ENCODING_UTF8) {
            return Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned());
        }
    }
    None
}

unsafe fn ax_string(el: AXUIElementRef, attr: &str) -> String {
    unsafe {
        let key = cf_str(attr);
        let mut val: CFTypeRef = ptr::null();
        let err = AXUIElementCopyAttributeValue(el, key, &mut val);
        CFRelease(key);
        if err != K_AX_ERROR_SUCCESS || val.is_null() {
            return String::new();
        }
        let out = cf_to_string(val).unwrap_or_default();
        CFRelease(val);
        out
    }
}

unsafe fn ax_element(el: AXUIElementRef, attr: &str) -> Option<AXUIElementRef> {
    unsafe {
        let key = cf_str(attr);
        let mut val: CFTypeRef = ptr::null();
        let err = AXUIElementCopyAttributeValue(el, key, &mut val);
        CFRelease(key);
        if err != K_AX_ERROR_SUCCESS || val.is_null() {
            return None;
        }
        Some(val as AXUIElementRef)
    }
}

/// Walk up the AX parent chain (bounded to 12 hops) to discover the enclosing window title
/// and any browser/document URL (AXDocument or AXURL) without spawning any subprocesses.
unsafe fn ax_enclosing_window_and_url(
    hit: AXUIElementRef,
    app_el: Option<AXUIElementRef>,
) -> (String, Option<String>) {
    let mut window_title = String::new();
    let mut found_url: Option<String> = None;

    unsafe {
        let try_url = |node: AXUIElementRef| -> Option<String> {
            for attr in ["AXURL", "AXDocument"] {
                let s = ax_string(node, attr);
                let trimmed = s.trim();
                if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                    return Some(trimmed.to_string());
                }
            }
            None
        };

        if let Some(u) = try_url(hit) {
            found_url = Some(u);
        }

        if let Some(win) = ax_element(hit, "AXWindow") {
            let t = ax_string(win, "AXTitle");
            if !t.is_empty() {
                window_title = t;
            }
            if found_url.is_none() {
                found_url = try_url(win);
            }
            CFRelease(win);
        }

        // Bounded parent walk (max 12 hops) to find web-area AXURL or window title.
        let mut cur = ax_element(hit, "AXParent");
        for _ in 0..12 {
            let Some(node) = cur else { break };
            if found_url.is_none() {
                found_url = try_url(node);
            }
            if window_title.is_empty() && ax_string(node, "AXRole") == "AXWindow" {
                let t = ax_string(node, "AXTitle");
                if !t.is_empty() {
                    window_title = t;
                }
            }
            let next = if found_url.is_some() && !window_title.is_empty() {
                None
            } else {
                ax_element(node, "AXParent")
            };
            CFRelease(node);
            cur = next;
        }
        if let Some(leftover) = cur {
            CFRelease(leftover);
        }

        if (window_title.is_empty() || found_url.is_none())
            && let Some(app) = app_el
            && let Some(win) = ax_element(app, "AXFocusedWindow")
        {
            if window_title.is_empty() {
                let t = ax_string(win, "AXTitle");
                if !t.is_empty() {
                    window_title = t;
                }
            }
            if found_url.is_none() {
                found_url = try_url(win);
            }
            CFRelease(win);
        }
    }

    (window_title, found_url)
}

unsafe fn ax_frame(el: AXUIElementRef) -> Option<(f32, f32, f32, f32)> {
    unsafe {
        let pos_key = cf_str("AXPosition");
        let mut pos_val: CFTypeRef = ptr::null();
        let e1 = AXUIElementCopyAttributeValue(el, pos_key, &mut pos_val);
        CFRelease(pos_key);
        if e1 != K_AX_ERROR_SUCCESS || pos_val.is_null() {
            return None;
        }
        let mut pt = CGPoint::default();
        let ok1 = AXValueGetValue(pos_val, K_AX_VALUE_CGPOINT_TYPE, &mut pt as *mut _ as *mut c_void);
        CFRelease(pos_val);
        if !ok1 {
            return None;
        }

        let size_key = cf_str("AXSize");
        let mut size_val: CFTypeRef = ptr::null();
        let e2 = AXUIElementCopyAttributeValue(el, size_key, &mut size_val);
        CFRelease(size_key);
        if e2 != K_AX_ERROR_SUCCESS || size_val.is_null() {
            return None;
        }
        let mut sz = CGSize::default();
        let ok2 = AXValueGetValue(size_val, K_AX_VALUE_CGSIZE_TYPE, &mut sz as *mut _ as *mut c_void);
        CFRelease(size_val);
        if !ok2 || sz.width <= 0.0 || sz.height <= 0.0 {
            return None;
        }
        Some((pt.x as f32, pt.y as f32, sz.width as f32, sz.height as f32))
    }
}

/// Fast AX hit-test for live ⌥⇧ hover targeting (no screenshot capture).
fn quick_hit_test(x: f32, y: f32) -> (Option<(f32, f32, f32, f32)>, String) {
    unsafe {
        let sys = AXUIElementCreateSystemWide();
        if sys.is_null() {
            return (None, String::new());
        }
        let mut hit: AXUIElementRef = ptr::null_mut();
        let err = AXUIElementCopyElementAtPosition(sys, x, y, &mut hit);
        CFRelease(sys);
        if err != K_AX_ERROR_SUCCESS || hit.is_null() {
            return (None, String::new());
        }
        let frame = ax_frame(hit);
        let role = ax_string(hit, "AXRole");
        let role_clean = role.trim_start_matches("AX").to_string();
        let title = ax_string(hit, "AXTitle");
        let desc = ax_string(hit, "AXDescription");
        CFRelease(hit);
        let primary = if !title.is_empty() { title } else { desc };
        let label = match (role_clean.is_empty(), primary.is_empty()) {
            (false, false) => format!(
                "{} · {}",
                role_clean,
                primary.chars().take(32).collect::<String>()
            ),
            (false, true) => role_clean,
            (true, false) => primary.chars().take(32).collect(),
            (true, true) => String::new(),
        };
        (frame, label)
    }
}

fn inspect_at_point(x: f32, y: f32) -> InspectTarget {
    let mut target = InspectTarget {
        click_x: x,
        click_y: y,
        ..InspectTarget::default()
    };

    unsafe {
        let sys = AXUIElementCreateSystemWide();
        if !sys.is_null() {
            let mut hit: AXUIElementRef = ptr::null();
            let err = AXUIElementCopyElementAtPosition(sys, x, y, &mut hit);
            CFRelease(sys);

            if err == K_AX_ERROR_SUCCESS && !hit.is_null() {
                let mut pid: i32 = 0;
                let mut app_el: AXUIElementRef = ptr::null();
                if AXUIElementGetPid(hit, &mut pid) == K_AX_ERROR_SUCCESS && pid > 0 {
                    target.pid = pid;
                    app_el = AXUIElementCreateApplication(pid);
                    if !app_el.is_null() {
                        target.app_name = ax_string(app_el, "AXTitle");
                        target.bundle_id = ax_string(app_el, "AXIdentifier");
                    }
                }

                target.role = ax_string(hit, "AXRole");
                target.subrole = ax_string(hit, "AXSubrole");
                target.identifier = ax_string(hit, "AXIdentifier");
                target.title = ax_string(hit, "AXTitle");
                target.description = ax_string(hit, "AXDescription");
                target.value = ax_string(hit, "AXValue");
                target.frame = ax_frame(hit);

                let app_opt = if app_el.is_null() { None } else { Some(app_el) };
                let (win_title, url) = ax_enclosing_window_and_url(hit, app_opt);
                target.window_title = win_title;
                target.url = url;

                if !app_el.is_null() {
                    CFRelease(app_el);
                }
                CFRelease(hit);
            }
        }
    }

    // Capture crop BEFORE Rune shows the highlight ring / HUD so the screenshot stays completely clean
    target.crop_path = capture_screen_crop(x, y, target.frame);
    target
}
