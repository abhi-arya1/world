//! Native macOS visual presence for World:
//! 1. **Menu bar status item** (`NSStatusBar`): subtle monochrome `globe` SF Symbol when idle;
//!    switches to highlighted `sparkles` + `World` pill while an agent is actively controlling the desktop.
//! 2. **Skydive-style cursor halo & click ripple** (floating, click-through, non-activating `NSWindow`):
//!    A crisp sky-blue / violet luminous halo + subtle pill badge that glides right with the agent's cursor
//!    during `click`/`move`/`drag`/`scroll`, flashes an expanding ripple ring on clicks, and fades away
//!    cleanly after ~900ms of inactivity — invisible in `world see` screenshots (`NSWindowSharingNone`) so it
//!    never pollutes vision models!
use std::ffi::{CString, c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

type ObjcId = *mut c_void;
type ObjcClass = *const c_void;
type ObjcSel = *const c_void;
type CGFloat = f64;

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
struct CGPoint { x: CGFloat, y: CGFloat }

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
struct CGSize { width: CGFloat, height: CGFloat }

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
struct CGRect { origin: CGPoint, size: CGSize }

#[link(name = "AppKit", kind = "framework")]
#[link(name = "QuartzCore", kind = "framework")]
#[link(name = "CoreGraphics", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> ObjcClass;
    fn sel_registerName(name: *const c_char) -> ObjcSel;
    fn objc_msgSend();
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> CGRect;
    fn CGColorCreateGenericRGB(r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat) -> *mut c_void;
    fn CFRelease(cf: *const c_void);
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *const c_void, ctx: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_after_f(when: u64, queue: *const c_void, ctx: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_time(when: u64, delta: i64) -> u64;
}

const DISPATCH_TIME_NOW: u64 = 0;
const NS_APP_ACTIVATION_POLICY_ACCESSORY: isize = 1;
const NS_WINDOW_STYLE_BORDERLESS: usize = 0;
const NS_BACKING_STORE_BUFFERED: usize = 2;
const NS_WINDOW_SHARING_NONE: usize = 0;
// CanJoinAllSpaces (1<<0) | Stationary (1<<4) | IgnoresCycle (1<<6) | FullScreenAuxiliary (1<<8)
const OVERLAY_COLLECTION_BEHAVIOR: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
// Float above normal & menu-bar windows (CGShieldingWindowLevel - 1 = 1000)
const OVERLAY_WINDOW_LEVEL: isize = 1000;
const NS_VARIABLE_STATUS_ITEM_LENGTH: CGFloat = -1.0;

const HALO_WIN_SIZE: CGFloat = 96.0;

static HUD_ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug)]
enum HudEvent {
    SetActive(bool),
    MoveCursor { x: f64, y: f64 },
    ClickPulse { x: f64, y: f64 },
    StopApp,
}

fn event_queue() -> &'static Mutex<Vec<HudEvent>> {
    static Q: OnceLock<Mutex<Vec<HudEvent>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(Vec::new()))
}

struct HudUi {
    app: ObjcId,
    status_item: ObjcId,
    idle_img: ObjcId,
    active_img: ObjcId,
    halo_win: ObjcId,
    outer_ring: ObjcId,
    inner_ring: ObjcId,
    ripple_ring: ObjcId,
    badge_layer: ObjcId,
    active_count: usize,
    hide_gen: u64,
    ripple_gen: u64,
    visible: bool,
}

// Only ever touched on the macOS AppKit main thread!
static mut UI_SINGLETON: Option<HudUi> = None;

unsafe fn cls(name: &str) -> ObjcId {
    let c = CString::new(name).unwrap();
    unsafe { objc_getClass(c.as_ptr()) as ObjcId }
}
unsafe fn sel(name: &str) -> ObjcSel {
    let c = CString::new(name).unwrap();
    unsafe { sel_registerName(c.as_ptr()) }
}

unsafe fn m0_id(t: ObjcId, s: &str) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s)) }
}
unsafe fn m0_void(t: ObjcId, s: &str) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s)) }
}
unsafe fn m1_id_id(t: ObjcId, s: &str, a: ObjcId) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> ObjcId = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn m1_id_void(t: ObjcId, s: &str, a: ObjcId) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn m2_id_id(t: ObjcId, s: &str, a: ObjcId, b: ObjcId) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId, ObjcId) -> ObjcId = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a, b) }
}
unsafe fn m1_bool_void(t: ObjcId, s: &str, a: bool) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, u8) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), if a { 1 } else { 0 }) }
}
unsafe fn m1_isize_bool(t: ObjcId, s: &str, a: isize) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, isize) -> u8 = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) != 0 }
}
unsafe fn m1_isize_void(t: ObjcId, s: &str, a: isize) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, isize) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn m1_usize_void(t: ObjcId, s: &str, a: usize) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn m1_f64_id(t: ObjcId, s: &str, a: CGFloat) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGFloat) -> ObjcId = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn m1_f64_void(t: ObjcId, s: &str, a: CGFloat) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGFloat) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn m1_f32_void(t: ObjcId, s: &str, a: f32) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, f32) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn m1_rect_void(t: ObjcId, s: &str, r: CGRect) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGRect) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), r) }
}
unsafe fn m1_size_void(t: ObjcId, s: &str, sz: CGSize) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGSize) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), sz) }
}
unsafe fn m1_pt_void(t: ObjcId, s: &str, pt: CGPoint) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGPoint) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), pt) }
}
unsafe fn m1_cstr_id(t: ObjcId, s: &str, a: *const c_char) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_char) -> ObjcId = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(t, sel(s), a) }
}
unsafe fn init_window(win: ObjcId, rect: CGRect, style: usize, backing: usize, defer: bool) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, CGRect, usize, usize, u8) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(win, sel("initWithContentRect:styleMask:backing:defer:"), rect, style, backing, if defer { 1 } else { 0 }) }
}

unsafe fn ns_str(s: &str) -> ObjcId {
    let c = CString::new(s).unwrap();
    unsafe { m1_cstr_id(cls("NSString"), "stringWithUTF8String:", c.as_ptr()) }
}

unsafe fn make_circle_layer(rect: CGRect, fill: (f64, f64, f64, f64), stroke: Option<(f64, f64, f64, f64, f64)>, shadow: Option<(f64, f64, f64, f32, f64)>) -> ObjcId {
    let layer = unsafe { m0_id(cls("CALayer"), "layer") };
    unsafe {
        m1_rect_void(layer, "setFrame:", rect);
        m1_f64_void(layer, "setCornerRadius:", rect.size.width * 0.5);
        let bg = CGColorCreateGenericRGB(fill.0, fill.1, fill.2, fill.3);
        m1_id_void(layer, "setBackgroundColor:", bg);
        CFRelease(bg);
        if let Some((r, g, b, a, bw)) = stroke {
            let bc = CGColorCreateGenericRGB(r, g, b, a);
            m1_id_void(layer, "setBorderColor:", bc);
            m1_f64_void(layer, "setBorderWidth:", bw);
            CFRelease(bc);
        }
        if let Some((sr, sg, sb, op, rad)) = shadow {
            let sc = CGColorCreateGenericRGB(sr, sg, sb, 1.0);
            m1_id_void(layer, "setShadowColor:", sc);
            m1_f32_void(layer, "setShadowOpacity:", op);
            m1_f64_void(layer, "setShadowRadius:", rad);
            m1_size_void(layer, "setShadowOffset:", CGSize { width: 0.0, height: 0.0 });
            CFRelease(sc);
        }
    }
    layer
}

/// Convert top-left logical screen coordinates (CoreGraphics) into bottom-left AppKit coordinates.
unsafe fn cg_to_appkit_origin(cx: f64, cy: f64) -> CGPoint {
    let b = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    let screen_h = b.size.height;
    CGPoint {
        x: cx - HALO_WIN_SIZE * 0.5,
        y: (screen_h - cy) - HALO_WIN_SIZE * 0.5,
    }
}

unsafe fn setup_hud_on_main_thread() {
    let pool = unsafe { m0_id(m0_id(cls("NSAutoreleasePool"), "alloc"), "init") };
    let app = unsafe { m0_id(cls("NSApplication"), "sharedApplication") };
    // Accessory app: lives in menu bar & floating overlay, NEVER steals focus or adds a Dock icon!
    unsafe { let _ = m1_isize_bool(app, "setActivationPolicy:", NS_APP_ACTIVATION_POLICY_ACCESSORY); }

    // 1. Menu bar status item
    let status_bar = unsafe { m0_id(cls("NSStatusBar"), "systemStatusBar") };
    let status_item = unsafe { m1_f64_id(status_bar, "statusItemWithLength:", NS_VARIABLE_STATUS_ITEM_LENGTH) };
    unsafe { let _ = m0_id(status_item, "retain"); }
    let idle_img = unsafe {
        let img = m2_id_id(
            cls("NSImage"),
            "imageWithSystemSymbolName:accessibilityDescription:",
            ns_str("globe"),
            ns_str("World"),
        );
        if !img.is_null() {
            m1_bool_void(img, "setTemplate:", true);
            let _ = m0_id(img, "retain");
        }
        img
    };
    let active_img = unsafe {
        let img = m2_id_id(
            cls("NSImage"),
            "imageWithSystemSymbolName:accessibilityDescription:",
            ns_str("sparkles"),
            ns_str("World active"),
        );
        if !img.is_null() {
            m1_bool_void(img, "setTemplate:", true);
            let _ = m0_id(img, "retain");
        }
        img
    };
    let btn = unsafe { m0_id(status_item, "button") };
    if !btn.is_null() {
        if !idle_img.is_null() {
            unsafe { m1_id_void(btn, "setImage:", idle_img); }
        } else {
            unsafe { m1_id_void(btn, "setTitle:", ns_str("World")); }
        }
        unsafe { m1_id_void(btn, "setToolTip:", ns_str("World desktop agent — ready")); }
    }

    // 2. Floating click-through, non-activating Skydive-style luminous cursor halo window
    let init_rect = CGRect {
        origin: CGPoint { x: -500.0, y: -500.0 },
        size: CGSize { width: HALO_WIN_SIZE, height: HALO_WIN_SIZE },
    };
    let halo_win = unsafe {
        let w = m0_id(cls("NSWindow"), "alloc");
        init_window(w, init_rect, NS_WINDOW_STYLE_BORDERLESS, NS_BACKING_STORE_BUFFERED, false)
    };
    unsafe {
        let clear = m0_id(cls("NSColor"), "clearColor");
        m1_id_void(halo_win, "setBackgroundColor:", clear);
        m1_bool_void(halo_win, "setOpaque:", false);
        m1_bool_void(halo_win, "setHasShadow:", false);
        m1_bool_void(halo_win, "setIgnoresMouseEvents:", true);
        m1_isize_void(halo_win, "setLevel:", OVERLAY_WINDOW_LEVEL);
        m1_usize_void(halo_win, "setCollectionBehavior:", OVERLAY_COLLECTION_BEHAVIOR);
        // Exclude from screenshots so vision models see the pure desktop with zero halo artifacts!
        m1_usize_void(halo_win, "setSharingType:", NS_WINDOW_SHARING_NONE);
        m1_bool_void(halo_win, "setReleasedWhenClosed:", false);
    }

    let content = unsafe { m0_id(halo_win, "contentView") };
    unsafe { m1_bool_void(content, "setWantsLayer:", true); }
    let root_layer = unsafe { m0_id(content, "layer") };

    // Outer luminous aura (soft cyan-indigo glow around cursor, Skydive style)
    let c = HALO_WIN_SIZE * 0.5;
    let outer_ring = unsafe {
        make_circle_layer(
            CGRect { origin: CGPoint { x: c - 22.0, y: c - 22.0 }, size: CGSize { width: 44.0, height: 44.0 } },
            (0.22, 0.56, 1.0, 0.16),
            Some((0.36, 0.72, 1.0, 0.78, 2.0)),
            Some((0.20, 0.62, 1.0, 0.75, 10.0)),
        )
    };
    // Inner crisp highlight ring
    let inner_ring = unsafe {
        make_circle_layer(
            CGRect { origin: CGPoint { x: c - 12.0, y: c - 12.0 }, size: CGSize { width: 24.0, height: 24.0 } },
            (0.55, 0.85, 1.0, 0.10),
            Some((0.88, 0.96, 1.0, 0.85, 1.25)),
            None,
        )
    };
    // Click ripple ring (expands & flashes on click)
    let ripple_ring = unsafe {
        let l = make_circle_layer(
            CGRect { origin: CGPoint { x: c - 14.0, y: c - 14.0 }, size: CGSize { width: 28.0, height: 28.0 } },
            (0.32, 0.68, 1.0, 0.0),
            Some((0.45, 0.82, 1.0, 0.95, 2.5)),
            Some((0.30, 0.75, 1.0, 0.8, 8.0)),
        );
        m1_f32_void(l, "setOpacity:", 0.0);
        l
    };
    // Tiny luminous accent dot bottom-right of pointer
    let badge_layer = unsafe {
        make_circle_layer(
            CGRect { origin: CGPoint { x: c + 13.0, y: c - 19.0 }, size: CGSize { width: 8.0, height: 8.0 } },
            (0.30, 0.75, 1.0, 0.95),
            Some((1.0, 1.0, 1.0, 0.95, 1.0)),
            Some((0.20, 0.65, 1.0, 0.85, 4.0)),
        )
    };

    unsafe {
        m1_id_void(root_layer, "addSublayer:", outer_ring);
        m1_id_void(root_layer, "addSublayer:", inner_ring);
        m1_id_void(root_layer, "addSublayer:", ripple_ring);
        m1_id_void(root_layer, "addSublayer:", badge_layer);
    }

    unsafe {
        UI_SINGLETON = Some(HudUi {
            app,
            status_item,
            idle_img,
            active_img,
            halo_win,
            outer_ring,
            inner_ring,
            ripple_ring,
            badge_layer,
            active_count: 0,
            hide_gen: 0,
            ripple_gen: 0,
            visible: false,
        });
        m0_void(pool, "drain");
    }
    HUD_ENABLED.store(true, Ordering::Release);
}

extern "C" fn auto_hide_cb(ctx: *mut c_void) {
    let expected_gen = ctx as u64;
    unsafe {
        if let Some(ref mut ui) = UI_SINGLETON {
            if ui.hide_gen == expected_gen && ui.active_count == 0 && ui.visible {
                m1_id_void(ui.halo_win, "orderOut:", ptr::null_mut());
                ui.visible = false;
            }
        }
    }
}

extern "C" fn fade_ripple_cb(ctx: *mut c_void) {
    let expected_gen = ctx as u64;
    unsafe {
        if let Some(ref mut ui) = UI_SINGLETON {
            if ui.ripple_gen == expected_gen {
                m1_f32_void(ui.ripple_ring, "setOpacity:", 0.0);
            }
        }
    }
}

unsafe fn update_menubar(ui: &HudUi) {
    let btn = unsafe { m0_id(ui.status_item, "button") };
    if btn.is_null() {
        return;
    }
    if ui.active_count > 0 {
        if !ui.active_img.is_null() {
            unsafe { m1_id_void(btn, "setImage:", ui.active_img); }
        }
        unsafe {
            m1_id_void(btn, "setTitle:", ns_str(" World"));
            m1_id_void(btn, "setToolTip:", ns_str("World agent is actively controlling this Mac"));
        }
    } else {
        if !ui.idle_img.is_null() {
            unsafe { m1_id_void(btn, "setImage:", ui.idle_img); }
        }
        unsafe {
            m1_id_void(btn, "setTitle:", ns_str(""));
            m1_id_void(btn, "setToolTip:", ns_str("World desktop agent — ready"));
        }
    }
}

unsafe fn show_halo_at(ui: &mut HudUi, x: f64, y: f64) {
    let pt = unsafe { cg_to_appkit_origin(x, y) };
    unsafe {
        m1_pt_void(ui.halo_win, "setFrameOrigin:", pt);
        if !ui.visible {
            m0_void(ui.halo_win, "orderFrontRegardless");
            ui.visible = true;
        }
    }
    ui.hide_gen = ui.hide_gen.wrapping_add(1);
    let hgen = ui.hide_gen;
    unsafe {
        let when = dispatch_time(DISPATCH_TIME_NOW, 1_100_000_000); // auto-fade 1.1s after last motion
        dispatch_after_f(when, &raw const _dispatch_main_q, hgen as *mut c_void, auto_hide_cb);
    }
}

extern "C" fn drain_hud_events(_ctx: *mut c_void) {
    let events: Vec<HudEvent> = {
        let Ok(mut q) = event_queue().lock() else { return };
        std::mem::take(&mut *q)
    };
    if events.is_empty() {
        return;
    }
    let pool = unsafe { m0_id(m0_id(cls("NSAutoreleasePool"), "alloc"), "init") };
    unsafe {
        if let Some(ref mut ui) = UI_SINGLETON {
            let _ = (&ui.outer_ring, &ui.inner_ring, &ui.badge_layer);
            for ev in events {
                match ev {
                    HudEvent::SetActive(on) => {
                        if on {
                            ui.active_count = ui.active_count.saturating_add(1);
                        } else {
                            ui.active_count = ui.active_count.saturating_sub(1);
                            if ui.active_count == 0 {
                                ui.hide_gen = ui.hide_gen.wrapping_add(1);
                                let hgen = ui.hide_gen;
                                let when = dispatch_time(DISPATCH_TIME_NOW, 750_000_000);
                                dispatch_after_f(when, &raw const _dispatch_main_q, hgen as *mut c_void, auto_hide_cb);
                            }
                        }
                        update_menubar(ui);
                    }
                    HudEvent::MoveCursor { x, y } => {
                        show_halo_at(ui, x, y);
                    }
                    HudEvent::ClickPulse { x, y } => {
                        show_halo_at(ui, x, y);
                        let c = HALO_WIN_SIZE * 0.5;
                        // Pop expanding ripple ring around cursor on click
                        m1_rect_void(
                            ui.ripple_ring,
                            "setFrame:",
                            CGRect { origin: CGPoint { x: c - 34.0, y: c - 34.0 }, size: CGSize { width: 68.0, height: 68.0 } },
                        );
                        m1_f64_void(ui.ripple_ring, "setCornerRadius:", 34.0);
                        m1_f32_void(ui.ripple_ring, "setOpacity:", 0.95);
                        ui.ripple_gen = ui.ripple_gen.wrapping_add(1);
                        let rgen = ui.ripple_gen;
                        let when = dispatch_time(DISPATCH_TIME_NOW, 240_000_000);
                        dispatch_after_f(when, &raw const _dispatch_main_q, rgen as *mut c_void, fade_ripple_cb);
                    }
                    HudEvent::StopApp => {
                        m1_id_void(ui.app, "terminate:", ptr::null_mut());
                    }
                }
            }
        }
        m0_void(pool, "drain");
    }
}

fn enqueue(ev: HudEvent) {
    if !HUD_ENABLED.load(Ordering::Acquire) {
        return;
    }
    if let Ok(mut q) = event_queue().lock() {
        // Coalesce back-to-back MoveCursor events so fast glides never backlog the main queue
        if matches!(ev, HudEvent::MoveCursor { .. }) && matches!(q.last(), Some(HudEvent::MoveCursor { .. })) {
            *q.last_mut().unwrap() = ev;
        } else {
            q.push(ev);
        }
    }
    unsafe {
        dispatch_async_f(&raw const _dispatch_main_q, ptr::null_mut(), drain_hud_events);
    }
}

pub fn set_active(on: bool) {
    enqueue(HudEvent::SetActive(on));
}

pub fn notify_move(x: f64, y: f64) {
    enqueue(HudEvent::MoveCursor { x, y });
}

pub fn notify_click(x: f64, y: f64) {
    enqueue(HudEvent::ClickPulse { x, y });
}

pub fn stop_main_loop() {
    enqueue(HudEvent::StopApp);
}

/// Run the macOS AppKit event loop on the main thread (required for NSStatusItem + floating halo window)
/// while the Tokio server executes on a worker thread. Returns cleanly when the server shuts down.
pub fn run_server_with_appkit<F>(server_fn: F) -> anyhow::Result<()>
where
    F: FnOnce() -> anyhow::Result<()> + Send + 'static,
{
    // Opt-out via WORLD_NO_HUD=1 (e.g. headless CI)
    if std::env::var_os("WORLD_NO_HUD").is_some() {
        return server_fn();
    }
    unsafe { setup_hud_on_main_thread(); }
    let (tx, rx) = std::sync::mpsc::channel::<anyhow::Result<()>>();
    std::thread::Builder::new()
        .name("world-server-rt".into())
        .spawn(move || {
            let res = server_fn();
            let _ = tx.send(res);
            stop_main_loop();
        })?;

    // Blocks on main thread driving menu bar + cursor halo until `stop_main_loop()` fires
    unsafe {
        if let Some(ref ui) = UI_SINGLETON {
            m0_void(ui.app, "run");
        }
    }
    rx.recv().unwrap_or(Ok(()))
}
