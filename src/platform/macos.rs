//! Native macOS desktop driver using raw FFI to CoreGraphics, CoreFoundation,
//! ApplicationServices (AXUIElement), and AppKit (NSWorkspace / NSRunningApplication / NSPasteboard).
//!
//! Cross-compiles cleanly from Linux to aarch64-apple-darwin / x86_64-apple-darwin.
use super::{CapturedImage, DesktopDriver, LumaSample, PermissionPromptReport, PlatformStatus};
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::{Context, Result, anyhow, bail, ensure};
use image::RgbImage;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::process::Command;
use std::ptr::{self, NonNull};
use std::thread;
use std::time::Duration;

// ---------------------------------------------------------------------------
// CoreFoundation / CoreGraphics / AX / Objective-C types & constants
// ---------------------------------------------------------------------------

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFStringRef = *const c_void;
type CFIndex = isize;
type CFTypeID = usize;
type CFStringEncoding = u32;
type CFNumberType = c_int;

type CGDirectDisplayID = u32;
type CGFloat = f64;
type CGImageRef = *mut c_void;
type CGColorSpaceRef = *mut c_void;
type CGContextRef = *mut c_void;
type CGWindowID = u32;
type CGWindowListOption = u32;
type AXUIElementRef = *const c_void;
type AXError = i32;

type CGEventRef = *mut c_void;
type CGEventSourceRef = *mut c_void;
type CGEventType = u32;
type CGMouseButton = u32;
type CGEventTapLocation = u32;
type CGEventSourceStateID = i32;
type CGEventField = u32;
type CGScrollEventUnit = u32;
type CGEventFlags = u64;
type CGKeyCode = u16;
type UniChar = u16;

type ObjcId = *mut c_void;
type ObjcClass = *const c_void;
type ObjcSel = *const c_void;

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
struct CGPoint {
    x: CGFloat,
    y: CGFloat,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
struct CGSize {
    width: CGFloat,
    height: CGFloat,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: CFNumberType = 3;
const K_CF_NUMBER_SINT64_TYPE: CFNumberType = 4;
const K_CF_NUMBER_FLOAT64_TYPE: CFNumberType = 6;

const K_CG_IMAGE_ALPHA_NONE: u32 = 0;
const K_CG_IMAGE_ALPHA_NONE_SKIP_LAST: u32 = 5;
const K_CG_BITMAP_BYTE_ORDER_32_BIG: u32 = 4 << 12;
const K_CG_INTERPOLATION_LOW: i32 = 2;
const K_CG_INTERPOLATION_MEDIUM: i32 = 4;
const LUMA_STEP: u32 = 4;

const K_CG_NULL_WINDOW_ID: CGWindowID = 0;
const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: CGWindowListOption = 1 << 0;
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: CGWindowListOption = 1 << 4;

const K_AX_ERROR_SUCCESS: AXError = 0;
const NS_APP_ACTIVATE_IGNORING_OTHER_APPS: usize = 1 << 1;

const K_CG_HID_EVENT_TAP: CGEventTapLocation = 0;
const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE: CGEventSourceStateID = 1;
const K_CG_ANY_INPUT_EVENT_TYPE: CGEventType = !0u32;

const K_CG_EVENT_LEFT_MOUSE_DOWN: CGEventType = 1;
const K_CG_EVENT_LEFT_MOUSE_UP: CGEventType = 2;
const K_CG_EVENT_RIGHT_MOUSE_DOWN: CGEventType = 3;
const K_CG_EVENT_RIGHT_MOUSE_UP: CGEventType = 4;
const K_CG_EVENT_MOUSE_MOVED: CGEventType = 5;
const K_CG_EVENT_LEFT_MOUSE_DRAGGED: CGEventType = 6;
const K_CG_EVENT_RIGHT_MOUSE_DRAGGED: CGEventType = 7;
const K_CG_EVENT_OTHER_MOUSE_DOWN: CGEventType = 25;
const K_CG_EVENT_OTHER_MOUSE_UP: CGEventType = 26;
const K_CG_EVENT_OTHER_MOUSE_DRAGGED: CGEventType = 27;

const K_CG_MOUSE_BUTTON_LEFT: CGMouseButton = 0;
const K_CG_MOUSE_BUTTON_RIGHT: CGMouseButton = 1;
const K_CG_MOUSE_BUTTON_CENTER: CGMouseButton = 2;

const K_CG_MOUSE_EVENT_CLICK_STATE: CGEventField = 1;
const K_CG_MOUSE_EVENT_BUTTON_NUMBER: CGEventField = 3;
const K_CG_SCROLL_EVENT_UNIT_LINE: CGScrollEventUnit = 1;

const K_CG_EVENT_FLAG_MASK_SHIFT: CGEventFlags = 0x0002_0000;
const K_CG_EVENT_FLAG_MASK_CONTROL: CGEventFlags = 0x0004_0000;
const K_CG_EVENT_FLAG_MASK_ALTERNATE: CGEventFlags = 0x0008_0000;
const K_CG_EVENT_FLAG_MASK_COMMAND: CGEventFlags = 0x0010_0000;

const K_VK_RETURN: CGKeyCode = 0x24;
const K_VK_TAB: CGKeyCode = 0x30;
const K_VK_SPACE: CGKeyCode = 0x31;
const K_VK_DELETE: CGKeyCode = 0x33;
const K_VK_ESCAPE: CGKeyCode = 0x35;
const K_VK_COMMAND: CGKeyCode = 0x37;
const K_VK_SHIFT: CGKeyCode = 0x38;
const K_VK_CAPS_LOCK: CGKeyCode = 0x39;
const K_VK_OPTION: CGKeyCode = 0x3A;
const K_VK_CONTROL: CGKeyCode = 0x3B;
const K_VK_RIGHT_COMMAND: CGKeyCode = 0x36;
const K_VK_RIGHT_SHIFT: CGKeyCode = 0x3C;
const K_VK_RIGHT_OPTION: CGKeyCode = 0x3D;
const K_VK_RIGHT_CONTROL: CGKeyCode = 0x3E;
const K_VK_HELP: CGKeyCode = 0x72;
const K_VK_HOME: CGKeyCode = 0x73;
const K_VK_PAGE_UP: CGKeyCode = 0x74;
const K_VK_FORWARD_DELETE: CGKeyCode = 0x75;
const K_VK_END: CGKeyCode = 0x77;
const K_VK_PAGE_DOWN: CGKeyCode = 0x79;
const K_VK_LEFT_ARROW: CGKeyCode = 0x7B;
const K_VK_RIGHT_ARROW: CGKeyCode = 0x7C;
const K_VK_DOWN_ARROW: CGKeyCode = 0x7D;
const K_VK_UP_ARROW: CGKeyCode = 0x7E;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorDefault: CFAllocatorRef;
    static kCFBooleanTrue: CFTypeRef;

    fn CFRelease(cf: CFTypeRef);
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;

    fn CFArrayGetTypeID() -> CFTypeID;
    fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> CFTypeRef;

    fn CFDictionaryGetTypeID() -> CFTypeID;
    fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;

    fn CFStringGetTypeID() -> CFTypeID;
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: CFStringEncoding,
        is_external_representation: u8,
    ) -> CFStringRef;
    fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: CFStringEncoding) -> CFIndex;
    fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: CFStringEncoding,
    ) -> u8;

    fn CFNumberGetTypeID() -> CFTypeID;
    fn CFNumberGetValue(number: CFTypeRef, the_type: CFNumberType, value_ptr: *mut c_void) -> u8;

    fn CFBooleanGetTypeID() -> CFTypeID;
    fn CFBooleanGetValue(boolean: CFTypeRef) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> CGDirectDisplayID;
    fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    fn CGDisplayCreateImage(display: CGDirectDisplayID) -> CGImageRef;
    fn CGDisplayCreateImageForRect(display: CGDirectDisplayID, rect: CGRect) -> CGImageRef;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;

    fn CGImageGetWidth(image: CGImageRef) -> usize;
    fn CGImageGetHeight(image: CGImageRef) -> usize;
    fn CGImageRelease(image: CGImageRef);

    fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    fn CGColorSpaceCreateDeviceGray() -> CGColorSpaceRef;
    fn CGColorSpaceRelease(space: CGColorSpaceRef);

    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    fn CGContextSetInterpolationQuality(c: CGContextRef, quality: i32);
    fn CGContextDrawImage(c: CGContextRef, rect: CGRect, image: CGImageRef);
    fn CGContextRelease(c: CGContextRef);

    fn CGWindowListCopyWindowInfo(
        option: CGWindowListOption,
        relative_to_window: CGWindowID,
    ) -> CFArrayRef;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect) -> u8;

    fn CGEventSourceCreate(state_id: CGEventSourceStateID) -> CGEventSourceRef;
    fn CGEventCreateMouseEvent(
        source: CGEventSourceRef,
        mouse_type: CGEventType,
        mouse_cursor_position: CGPoint,
        mouse_button: CGMouseButton,
    ) -> CGEventRef;
    fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: CGKeyCode,
        key_down: bool,
    ) -> CGEventRef;
    fn CGEventCreateScrollWheelEvent2(
        source: CGEventSourceRef,
        units: CGScrollEventUnit,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    fn CGEventKeyboardSetUnicodeString(
        event: CGEventRef,
        string_length: usize,
        unicode_string: *const UniChar,
    );
    fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    fn CGEventSetIntegerValueField(event: CGEventRef, field: CGEventField, value: i64);
    fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    fn CGEventPostToPid(pid: i32, event: CGEventRef);
    fn CGEventCreate(source: CGEventSourceRef) -> CGEventRef;
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventSetLocation(event: CGEventRef, location: CGPoint);
    fn CGWarpMouseCursorPosition(new_cursor_position: CGPoint) -> i32;
    fn CGDisplayPixelsHigh(display: CGDirectDisplayID) -> usize;
    fn CGEventSourceSecondsSinceLastEventType(
        state_id: CGEventSourceStateID,
        event_type: CGEventType,
    ) -> f64;
    fn CGEventSourceButtonState(state_id: CGEventSourceStateID, button: CGMouseButton) -> bool;
    fn CGEventSourceFlagsState(state_id: CGEventSourceStateID) -> CGEventFlags;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    static kAXTrustedCheckOptionPrompt: CFStringRef;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXValueGetTypeID() -> CFTypeID;
    fn AXValueCreate(the_type: i32, value_ptr: *const c_void) -> CFTypeRef;
    fn AXValueGetValue(value: CFTypeRef, the_type: i32, value_ptr: *mut c_void) -> u8;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
}

#[link(name = "AppKit", kind = "framework")]
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> ObjcClass;
    fn sel_registerName(name: *const c_char) -> ObjcSel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

// ---------------------------------------------------------------------------
// RAII wrappers
// ---------------------------------------------------------------------------

struct CfOwned(NonNull<c_void>);

impl CfOwned {
    fn new(ptr: CFTypeRef) -> Option<Self> {
        NonNull::new(ptr as *mut c_void).map(Self)
    }
    fn as_ptr(&self) -> CFTypeRef {
        self.0.as_ptr() as CFTypeRef
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0.as_ptr() as CFTypeRef) };
    }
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

struct CgImage(CGImageRef);
impl Drop for CgImage {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CGImageRelease(self.0) };
        }
    }
}

struct CgColorSpace(CGColorSpaceRef);
impl Drop for CgColorSpace {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CGColorSpaceRelease(self.0) };
        }
    }
}

struct CgContext(CGContextRef);
impl Drop for CgContext {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CGContextRelease(self.0) };
        }
    }
}

struct EventSource(CGEventSourceRef);
impl EventSource {
    fn create() -> Result<Self> {
        let ptr = unsafe { CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE) };
        ensure!(!ptr.is_null(), "CGEventSourceCreate returned null");
        Ok(Self(ptr))
    }
}
impl Drop for EventSource {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0.cast()) };
        }
    }
}

struct CgEvent(CGEventRef);
impl CgEvent {
    fn wrap(ptr: CGEventRef, label: &str) -> Result<Self> {
        ensure!(!ptr.is_null(), "{label} returned null");
        Ok(Self(ptr))
    }
    fn set_flags(&self, flags: CGEventFlags) {
        unsafe { CGEventSetFlags(self.0, flags) };
    }
    fn set_int_field(&self, field: CGEventField, value: i64) {
        unsafe { CGEventSetIntegerValueField(self.0, field, value) };
    }
    fn set_unicode(&self, utf16: &[UniChar]) {
        unsafe { CGEventKeyboardSetUnicodeString(self.0, utf16.len(), utf16.as_ptr()) };
    }
    fn post(&self) {
        unsafe { CGEventPost(K_CG_HID_EVENT_TAP, self.0) };
    }
    fn post_to_pid(&self, pid: i32) {
        unsafe { CGEventPostToPid(pid, self.0) };
    }
}
impl Drop for CgEvent {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0.cast()) };
        }
    }
}

// ---------------------------------------------------------------------------
// CoreFoundation & ObjC helpers
// ---------------------------------------------------------------------------

fn cf_string(s: &str) -> Result<CfOwned> {
    let raw = unsafe {
        CFStringCreateWithBytes(
            kCFAllocatorDefault,
            s.as_ptr(),
            s.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    };
    CfOwned::new(raw).ok_or_else(|| anyhow!("CFStringCreateWithBytes returned null"))
}

unsafe fn cf_string_to_rust(value: CFTypeRef) -> Option<String> {
    if value.is_null() || unsafe { CFGetTypeID(value) != CFStringGetTypeID() } {
        return None;
    }
    let len = unsafe { CFStringGetLength(value) };
    if len == 0 {
        return Some(String::new());
    }
    let max_size = unsafe { CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) };
    if max_size <= 0 {
        return None;
    }
    let mut buf = vec![0u8; (max_size as usize).saturating_add(1)];
    let ok = unsafe {
        CFStringGetCString(
            value,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
        )
    };
    if ok == 0 {
        return None;
    }
    CStr::from_bytes_until_nul(&buf)
        .ok()
        .map(|c| c.to_string_lossy().into_owned())
}

unsafe fn cf_number_to_i64(value: CFTypeRef) -> Option<i64> {
    if value.is_null() || unsafe { CFGetTypeID(value) != CFNumberGetTypeID() } {
        return None;
    }
    let mut out: i64 = 0;
    if unsafe { CFNumberGetValue(value, K_CF_NUMBER_SINT64_TYPE, (&mut out as *mut i64).cast()) } != 0 {
        return Some(out);
    }
    let mut out32: i32 = 0;
    if unsafe { CFNumberGetValue(value, K_CF_NUMBER_SINT32_TYPE, (&mut out32 as *mut i32).cast()) } != 0 {
        return Some(i64::from(out32));
    }
    let mut outf: f64 = 0.0;
    if unsafe { CFNumberGetValue(value, K_CF_NUMBER_FLOAT64_TYPE, (&mut outf as *mut f64).cast()) } != 0
        && outf.is_finite()
    {
        return Some(outf.trunc() as i64);
    }
    None
}

unsafe fn cf_bool_to_rust(value: CFTypeRef) -> Option<bool> {
    if value.is_null() {
        return None;
    }
    if unsafe { CFGetTypeID(value) == CFBooleanGetTypeID() } {
        return Some(unsafe { CFBooleanGetValue(value) != 0 });
    }
    unsafe { cf_number_to_i64(value) }.map(|n| n != 0)
}

unsafe fn cf_rect_from_dict(value: CFTypeRef) -> Option<Rect> {
    if value.is_null() || unsafe { CFGetTypeID(value) != CFDictionaryGetTypeID() } {
        return None;
    }
    let mut cg = CGRect::default();
    if unsafe { CGRectMakeWithDictionaryRepresentation(value, &mut cg) } == 0 {
        return None;
    }
    if !cg.origin.x.is_finite()
        || !cg.origin.y.is_finite()
        || !cg.size.width.is_finite()
        || !cg.size.height.is_finite()
    {
        return None;
    }
    let r = Rect {
        x: cg.origin.x.round() as i32,
        y: cg.origin.y.round() as i32,
        w: cg.size.width.round() as i32,
        h: cg.size.height.round() as i32,
    };
    r.is_valid().then_some(r)
}

fn objc_class(name: &str) -> Result<ObjcClass> {
    let c = CString::new(name)?;
    let cls = unsafe { objc_getClass(c.as_ptr()) };
    ensure!(!cls.is_null(), "ObjC class {name} unavailable");
    Ok(cls)
}

fn objc_sel(name: &str) -> Result<ObjcSel> {
    let c = CString::new(name)?;
    let sel = unsafe { sel_registerName(c.as_ptr()) };
    ensure!(!sel.is_null(), "ObjC selector {name} unavailable");
    Ok(sel)
}

unsafe fn msg_0_id(target: ObjcId, sel: ObjcSel) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

unsafe fn msg_1_id(target: ObjcId, sel: ObjcSel, a1: ObjcId) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

unsafe fn msg_2_id_bool(target: ObjcId, sel: ObjcSel, a1: ObjcId, a2: ObjcId) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId, ObjcId) -> u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1, a2) != 0 }
}

unsafe fn msg_0_isize(target: ObjcId, sel: ObjcSel) -> isize {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> isize =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

unsafe fn msg_0_i32(target: ObjcId, sel: ObjcSel) -> i32 {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> i32 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

unsafe fn msg_0_cstr(target: ObjcId, sel: ObjcSel) -> *const c_char {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> *const c_char =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

unsafe fn msg_1_cstr_id(target: ObjcId, sel: ObjcSel, a1: *const c_char) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_char) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

unsafe fn msg_1_i32_id(target: ObjcId, sel: ObjcSel, a1: i32) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, i32) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

unsafe fn msg_1_usize_bool(target: ObjcId, sel: ObjcSel, a1: usize) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize) -> u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) != 0 }
}

unsafe fn msg_0_usize(target: ObjcId, sel: ObjcSel) -> usize {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> usize =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

unsafe fn msg_1_usize_id(target: ObjcId, sel: ObjcSel, a1: usize) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

unsafe fn msg_0_ptr(target: ObjcId, sel: ObjcSel) -> *const u8 {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> *const u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

unsafe fn msg_2_ptr_usize_id(target: ObjcId, sel: ObjcSel, ptr: *const u8, len: usize) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const u8, usize) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, ptr, len) }
}

unsafe fn msg_1_id_bool(target: ObjcId, sel: ObjcSel, a1: ObjcId) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) != 0 }
}

unsafe fn msg_1_id_void(target: ObjcId, sel: ObjcSel, a1: ObjcId) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) };
}

fn ns_string(s: &str) -> Result<ObjcId> {
    let cls = objc_class("NSString")? as ObjcId;
    let sel = objc_sel("stringWithUTF8String:")?;
    let c = CString::new(s)?;
    let obj = unsafe { msg_1_cstr_id(cls, sel, c.as_ptr()) };
    ensure!(!obj.is_null(), "NSString stringWithUTF8String: returned nil");
    Ok(obj)
}

unsafe fn ns_string_to_rust(ns: ObjcId) -> Option<String> {
    if ns.is_null() {
        return None;
    }
    let sel = objc_sel("UTF8String").ok()?;
    let ptr = unsafe { msg_0_cstr(ns, sel) };
    if ptr.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// Native NSPasteboard read/write (real clipboard paste with save/restore!)
// ---------------------------------------------------------------------------

/// Full snapshot of all NSPasteboard items and their UTI representations (text, RTF, PNG, file URLs, etc.).
struct PasteboardSnapshot {
    items: Vec<Vec<(String, Vec<u8>)>>,
}

const MAX_PASTEBOARD_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;

fn pasteboard_snapshot() -> Option<PasteboardSnapshot> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard").ok()? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard").ok()?) };
    if pb.is_null() {
        return None;
    }
    let items_arr = unsafe { msg_0_id(pb, objc_sel("pasteboardItems").ok()?) };
    if items_arr.is_null() {
        return None;
    }
    let sel_count = objc_sel("count").ok()?;
    let sel_at = objc_sel("objectAtIndex:").ok()?;
    let sel_types = objc_sel("types").ok()?;
    let sel_data = objc_sel("dataForType:").ok()?;
    let sel_bytes = objc_sel("bytes").ok()?;
    let sel_length = objc_sel("length").ok()?;

    let n_items = unsafe { msg_0_usize(items_arr, sel_count) };
    if n_items == 0 {
        return None;
    }
    let mut total_bytes = 0usize;
    let mut items = Vec::with_capacity(n_items);
    for i in 0..n_items {
        let item = unsafe { msg_1_usize_id(items_arr, sel_at, i) };
        if item.is_null() {
            continue;
        }
        let types_arr = unsafe { msg_0_id(item, sel_types) };
        if types_arr.is_null() {
            continue;
        }
        let n_types = unsafe { msg_0_usize(types_arr, sel_count) };
        let mut reps = Vec::new();
        for j in 0..n_types {
            let uti_ns = unsafe { msg_1_usize_id(types_arr, sel_at, j) };
            let Some(uti) = (unsafe { ns_string_to_rust(uti_ns) }) else { continue };
            let data = unsafe { msg_1_id(item, sel_data, uti_ns) };
            if data.is_null() {
                continue;
            }
            let len = unsafe { msg_0_usize(data, sel_length) };
            if total_bytes.saturating_add(len) > MAX_PASTEBOARD_SNAPSHOT_BYTES {
                return None;
            }
            let bytes = if len == 0 {
                Vec::new()
            } else {
                let ptr = unsafe { msg_0_ptr(data, sel_bytes) };
                if ptr.is_null() {
                    continue;
                }
                unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
            };
            total_bytes += len;
            reps.push((uti, bytes));
        }
        if !reps.is_empty() {
            items.push(reps);
        }
    }
    (!items.is_empty()).then_some(PasteboardSnapshot { items })
}

fn pasteboard_restore(snap: &PasteboardSnapshot) -> Result<()> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard")? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard")?) };
    ensure!(!pb.is_null(), "NSPasteboard.generalPasteboard returned nil");
    let _ = unsafe { msg_0_isize(pb, objc_sel("clearContents")?) };

    let arr_cls = objc_class("NSMutableArray")? as ObjcId;
    let out_arr = unsafe { msg_0_id(arr_cls, objc_sel("array")?) };
    ensure!(!out_arr.is_null(), "NSMutableArray.array returned nil");

    let item_cls = objc_class("NSPasteboardItem")? as ObjcId;
    let data_cls = objc_class("NSData")? as ObjcId;
    let sel_alloc = objc_sel("alloc")?;
    let sel_init = objc_sel("init")?;
    let sel_autorelease = objc_sel("autorelease")?;
    let sel_data_with = objc_sel("dataWithBytes:length:")?;
    let sel_set_data = objc_sel("setData:forType:")?;
    let sel_add = objc_sel("addObject:")?;

    for reps in &snap.items {
        let item = unsafe {
            let raw = msg_0_id(item_cls, sel_alloc);
            let inited = msg_0_id(raw, sel_init);
            msg_0_id(inited, sel_autorelease)
        };
        if item.is_null() {
            continue;
        }
        for (uti, bytes) in reps {
            let uti_ns = ns_string(uti)?;
            let ns_data = unsafe {
                msg_2_ptr_usize_id(data_cls, sel_data_with, bytes.as_ptr(), bytes.len())
            };
            if !ns_data.is_null() {
                let _ = unsafe { msg_2_id_bool(item, sel_set_data, ns_data, uti_ns) };
            }
        }
        unsafe { msg_1_id_void(out_arr, sel_add, item) };
    }
    let ok = unsafe { msg_1_id_bool(pb, objc_sel("writeObjects:")?, out_arr) };
    ensure!(ok, "NSPasteboard writeObjects: failed");
    Ok(())
}

fn pasteboard_get_string() -> Result<String> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard")? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard")?) };
    ensure!(!pb.is_null(), "NSPasteboard.generalPasteboard returned nil");
    let ptype = ns_string("public.utf8-plain-text")?;
    let val = unsafe { msg_1_id(pb, objc_sel("stringForType:")?, ptype) };
    if val.is_null() {
        return Ok(String::new());
    }
    Ok(unsafe { ns_string_to_rust(val) }.unwrap_or_default())
}

fn pasteboard_set_string(text: &str) -> Result<()> {
    let _pool = AutoreleasePool::new();
    let pb_cls = objc_class("NSPasteboard")? as ObjcId;
    let pb = unsafe { msg_0_id(pb_cls, objc_sel("generalPasteboard")?) };
    ensure!(!pb.is_null(), "NSPasteboard.generalPasteboard returned nil");
    let _ = unsafe { msg_0_isize(pb, objc_sel("clearContents")?) };
    let ptype = ns_string("public.utf8-plain-text")?;
    let val = ns_string(text)?;
    let ok = unsafe { msg_2_id_bool(pb, objc_sel("setString:forType:")?, val, ptype) };
    ensure!(ok, "NSPasteboard setString:forType: failed");
    Ok(())
}

// ---------------------------------------------------------------------------
// Screen capture (CoreGraphics)
// ---------------------------------------------------------------------------

fn display_dimensions() -> Result<(u16, u16)> {
    let b = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    ensure!(
        b.size.width.is_finite() && b.size.height.is_finite() && b.size.width >= 1.0 && b.size.height >= 1.0,
        "invalid primary display bounds"
    );
    Ok((b.size.width.round() as u16, b.size.height.round() as u16))
}

fn capture_cgimage(display: CGDirectDisplayID, crop: Option<Rect>) -> Result<CgImage> {
    let raw = unsafe {
        match crop {
            Some(r) => CGDisplayCreateImageForRect(
                display,
                CGRect {
                    origin: CGPoint { x: f64::from(r.x), y: f64::from(r.y) },
                    size: CGSize { width: f64::from(r.w), height: f64::from(r.h) },
                },
            ),
            None => CGDisplayCreateImage(display),
        }
    };
    ensure!(!raw.is_null(), "CoreGraphics screen capture failed (check Screen Recording permission)");
    let img = CgImage(raw);
    let (pw, ph) = unsafe { (CGImageGetWidth(img.0), CGImageGetHeight(img.0)) };
    ensure!(pw > 0 && ph > 0, "CoreGraphics capture returned empty image");
    Ok(img)
}

fn capture_image(max_width: u32, quality: u8, format: ImageFormatKind, region: Option<Rect>, draw_cursor: bool) -> Result<CapturedImage> {
    let display = unsafe { CGMainDisplayID() };
    capture_display_image(display, max_width, quality, format, region, draw_cursor)
}

pub(crate) fn capture_display_image(display: CGDirectDisplayID, max_width: u32, quality: u8, format: ImageFormatKind, region: Option<Rect>, draw_cursor: bool) -> Result<CapturedImage> {
    ensure!(unsafe { CGPreflightScreenCaptureAccess() }, "Screen Recording permission required on macOS");
    let b = unsafe { CGDisplayBounds(display) };
    ensure!(
        b.size.width.is_finite() && b.size.height.is_finite() && b.size.width >= 1.0 && b.size.height >= 1.0,
        "invalid display bounds for display {display}"
    );
    let (sw, sh) = (b.size.width.round() as u16, b.size.height.round() as u16);
    let actual_crop = region.map(|r| {
        let x = r.x.clamp(0, i32::from(sw).saturating_sub(1));
        let y = r.y.clamp(0, i32::from(sh).saturating_sub(1));
        Rect {
            x,
            y,
            w: r.w.clamp(1, i32::from(sw) - x),
            h: r.h.clamp(1, i32::from(sh) - y),
        }
    });
    let (src_w, src_h) = match actual_crop {
        Some(r) => (r.w as u32, r.h as u32),
        None => (u32::from(sw), u32::from(sh)),
    };
    let (out_w, out_h) = if max_width > 0 && src_w > max_width {
        let h = ((u64::from(src_h) * u64::from(max_width)) / u64::from(src_w)).max(1) as u32;
        (max_width, h)
    } else {
        (src_w, src_h)
    };

    let cg = capture_cgimage(display, actual_crop)?;
    let bytes_per_row = (out_w as usize) * 4;
    let mut rgbx = vec![0u8; bytes_per_row * (out_h as usize)];
    let space = CgColorSpace(unsafe { CGColorSpaceCreateDeviceRGB() });
    ensure!(!space.0.is_null(), "CGColorSpaceCreateDeviceRGB returned null");
    let raw_ctx = unsafe {
        CGBitmapContextCreate(
            rgbx.as_mut_ptr().cast(),
            out_w as usize,
            out_h as usize,
            8,
            bytes_per_row,
            space.0,
            K_CG_IMAGE_ALPHA_NONE_SKIP_LAST | K_CG_BITMAP_BYTE_ORDER_32_BIG,
        )
    };
    ensure!(!raw_ctx.is_null(), "CGBitmapContextCreate failed");
    let ctx = CgContext(raw_ctx);
    unsafe {
        CGContextSetInterpolationQuality(ctx.0, K_CG_INTERPOLATION_MEDIUM);
        CGContextDrawImage(
            ctx.0,
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize { width: f64::from(out_w), height: f64::from(out_h) },
            },
            cg.0,
        );
    }
    drop(ctx);

    let mut rgb = Vec::with_capacity((out_w as usize) * (out_h as usize) * 3);
    for px in rgbx.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut img = RgbImage::from_raw(out_w, out_h, rgb).context("failed to build RGB image")?;
    let scale_x = (src_w as f32) / (out_w.max(1) as f32);
    let scale_y = (src_h as f32) / (out_h.max(1) as f32);
    if draw_cursor {
        if let Some(p) = read_pointer_info() {
            let local_x = p.x - (b.origin.x.round() as i32);
            let local_y = p.y - (b.origin.y.round() as i32);
            super::draw_cursor_overlay(&mut img, (local_x, local_y), actual_crop, scale_x, scale_y);
        }
    }
    let mut buf = Vec::with_capacity(64 * 1024);
    match format {
        ImageFormatKind::Jpeg => {
            let q = quality.clamp(30, 95);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q).encode_image(&img)?;
        }
        ImageFormatKind::Png => {
            use image::ImageEncoder;
            image::codecs::png::PngEncoder::new(&mut buf)
                .write_image(img.as_raw(), out_w, out_h, image::ExtendedColorType::Rgb8)?;
        }
    }
    Ok(CapturedImage {
        bytes: buf,
        width: out_w,
        height: out_h,
        scale_x,
        scale_y,
        format,
        region: actual_crop,
    })
}

/// Fast-path raw RGBA capture for live desktop streaming (skips JPEG encode/decode completely).
pub(crate) fn capture_display_rgba(display: CGDirectDisplayID, max_width: u32) -> Result<(u32, u32, Vec<u8>)> {
    ensure!(unsafe { CGPreflightScreenCaptureAccess() }, "Screen Recording permission required on macOS");
    let b = unsafe { CGDisplayBounds(display) };
    ensure!(
        b.size.width.is_finite() && b.size.height.is_finite() && b.size.width >= 1.0 && b.size.height >= 1.0,
        "invalid display bounds for display {display}"
    );
    let (src_w, src_h) = (b.size.width.round() as u32, b.size.height.round() as u32);
    let (out_w, out_h) = if max_width > 0 && src_w > max_width {
        let h = ((u64::from(src_h) * u64::from(max_width)) / u64::from(src_w)).max(1) as u32;
        (max_width, h)
    } else {
        (src_w, src_h)
    };
    let cg = capture_cgimage(display, None)?;
    let bytes_per_row = (out_w as usize) * 4;
    let mut rgba = vec![0u8; bytes_per_row * (out_h as usize)];
    let space = CgColorSpace(unsafe { CGColorSpaceCreateDeviceRGB() });
    ensure!(!space.0.is_null(), "CGColorSpaceCreateDeviceRGB returned null");
    let raw_ctx = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            out_w as usize,
            out_h as usize,
            8,
            bytes_per_row,
            space.0,
            K_CG_IMAGE_ALPHA_NONE_SKIP_LAST | K_CG_BITMAP_BYTE_ORDER_32_BIG,
        )
    };
    ensure!(!raw_ctx.is_null(), "CGBitmapContextCreate failed");
    let ctx = CgContext(raw_ctx);
    unsafe {
        CGContextSetInterpolationQuality(ctx.0, K_CG_INTERPOLATION_LOW);
        CGContextDrawImage(
            ctx.0,
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize { width: f64::from(out_w), height: f64::from(out_h) },
            },
            cg.0,
        );
    }
    drop(ctx);
    // Ensure alpha channel is 0xFF (NONE_SKIP_LAST leaves alpha undefined)
    for px in rgba.chunks_exact_mut(4) {
        px[3] = 255;
    }
    Ok((out_w, out_h, rgba))
}

fn capture_luma() -> Result<Option<LumaSample>> {
    let display = unsafe { CGMainDisplayID() };
    capture_display_luma(display)
}

pub(crate) fn capture_display_luma(display: CGDirectDisplayID) -> Result<Option<LumaSample>> {
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        return Ok(None);
    }
    let b = unsafe { CGDisplayBounds(display) };
    if !b.size.width.is_finite() || !b.size.height.is_finite() || b.size.width < 1.0 || b.size.height < 1.0 {
        return Ok(None);
    }
    let (sw, sh) = (b.size.width.round() as u16, b.size.height.round() as u16);
    let w = (u32::from(sw)).div_ceil(LUMA_STEP).max(1);
    let h = (u32::from(sh)).div_ceil(LUMA_STEP).max(1);
    let cg = capture_cgimage(display, None)?;
    let mut luma = vec![0u8; (w as usize) * (h as usize)];
    let space = CgColorSpace(unsafe { CGColorSpaceCreateDeviceGray() });
    ensure!(!space.0.is_null(), "CGColorSpaceCreateDeviceGray returned null");
    let raw_ctx = unsafe {
        CGBitmapContextCreate(
            luma.as_mut_ptr().cast(),
            w as usize,
            h as usize,
            8,
            w as usize,
            space.0,
            K_CG_IMAGE_ALPHA_NONE,
        )
    };
    ensure!(!raw_ctx.is_null(), "CGBitmapContextCreate(gray) failed");
    let ctx = CgContext(raw_ctx);
    unsafe {
        CGContextSetInterpolationQuality(ctx.0, K_CG_INTERPOLATION_LOW);
        CGContextDrawImage(
            ctx.0,
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize { width: f64::from(w), height: f64::from(h) },
            },
            cg.0,
        );
    }
    drop(ctx);
    Ok(Some(LumaSample { width: w, height: h, luma }))
}

// ---------------------------------------------------------------------------
// Windows, active window, focus & Accessibility (non-deadlocking!)
// ---------------------------------------------------------------------------

fn ax_copy_attr(elem: AXUIElementRef, attr_name: &str) -> Option<CfOwned> {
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

fn ax_bounds(elem: AXUIElementRef) -> Option<Rect> {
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

fn ax_string(elem: AXUIElementRef, attr: &str) -> Option<String> {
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

fn frontmost_app_pid() -> Option<u32> {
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

fn activate_pid(pid: u32) -> Result<()> {
    ensure!(pid > 0 && pid <= i32::MAX as u32, "invalid PID {pid}");
    let _pool = AutoreleasePool::new();
    let cls = objc_class("NSRunningApplication")? as ObjcId;
    let app = unsafe { msg_1_i32_id(cls, objc_sel("runningApplicationWithProcessIdentifier:")?, pid as i32) };
    ensure!(!app.is_null(), "no running macOS app for PID {pid}");
    let _ = unsafe { msg_1_usize_bool(app, objc_sel("activateWithOptions:")?, NS_APP_ACTIVATE_IGNORING_OTHER_APPS) };
    Ok(())
}

/// Fallback for macOS 14/15 cooperative activation when NSRunningApplication.activateWithOptions:
/// is silently ignored for background daemons: use AXFrontmost + AppleScript System Events + `open -a`.
fn activate_pid_fallback(pid: u32, app_name: &str) {
    // 1. AXFrontmost on the target AXUIElement application (fast, no subprocess)
    if unsafe { AXIsProcessTrusted() } != 0 {
        if let Some(app_el) = CfOwned::new(unsafe { AXUIElementCreateApplication(pid as i32) }) {
            if let Ok(front_a) = cf_string("AXFrontmost") {
                unsafe {
                    let _ = AXUIElementSetAttributeValue(app_el.as_ptr(), front_a.as_ptr(), kCFBooleanTrue);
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
    // 3. Final fallback: `open -a <app_name>` (always granted activation token by LaunchServices)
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
    let arr = CfOwned::new(arr_raw as CFTypeRef).context("CGWindowListCopyWindowInfo returned null")?;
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
            if unsafe { CFNumberGetValue(alpha_ref, K_CF_NUMBER_FLOAT64_TYPE, (&mut alpha as *mut f64).cast()) } != 0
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
        let app = unsafe { cf_string_to_rust(get(&k_owner)) }.unwrap_or_default().trim().to_string();
        let raw_title = unsafe { cf_string_to_rust(get(&k_name)) }.unwrap_or_default().trim().to_string();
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

fn live_ax_focus() -> Option<(u32, CfOwned)> {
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

fn bounds_dist(a: Rect, b: Rect) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.w - b.w).abs() + (a.h - b.h).abs()
}

fn snapshot_windows() -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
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

fn focus_window(id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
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
                                let _ = AXUIElementSetAttributeValue(win_el, main_a.as_ptr(), kCFBooleanTrue);
                                let _ = AXUIElementSetAttributeValue(win_el, foc_a.as_ptr(), kCFBooleanTrue);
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

// ---------------------------------------------------------------------------
// Input synthesis (smooth eased glide + full key combos + real clipboard paste)
// ---------------------------------------------------------------------------

#[derive(Copy, Clone)]
struct MouseSpec {
    cg_button: CGMouseButton,
    down: CGEventType,
    up: CGEventType,
    dragged: CGEventType,
}

#[derive(Copy, Clone)]
struct ModSpec {
    keycode: CGKeyCode,
    flag: CGEventFlags,
}

struct ModGuard<'a> {
    src: &'a EventSource,
    pressed: Vec<(CGKeyCode, CGEventFlags)>,
    flags: CGEventFlags,
}

impl<'a> ModGuard<'a> {
    fn acquire(src: &'a EventSource, mods: &[ModSpec]) -> Result<Self> {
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
    fn release_all(mut self) {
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

fn ensure_ax() -> Result<()> {
    ensure!(unsafe { AXIsProcessTrusted() } != 0, "macOS Accessibility permission required (System Settings -> Privacy & Security -> Accessibility)");
    Ok(())
}

fn clamp_point(x: i32, y: i32) -> Result<CGPoint> {
    let (w, h) = display_dimensions()?;
    Ok(CGPoint {
        x: f64::from(x.clamp(0, i32::from(w).saturating_sub(1))),
        y: f64::from(y.clamp(0, i32::from(h).saturating_sub(1))),
    })
}

fn current_pointer_point() -> Option<CGPoint> {
    let ev = unsafe { CGEventCreate(ptr::null_mut()) };
    if ev.is_null() {
        return None;
    }
    let pt = unsafe { CGEventGetLocation(ev) };
    unsafe { CFRelease(ev.cast()) };
    Some(pt)
}

fn read_pointer_info() -> Option<PointerInfo> {
    let pt = current_pointer_point()?;
    let buttons_down = unsafe {
        CGEventSourceButtonState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE, K_CG_MOUSE_BUTTON_LEFT)
            || CGEventSourceButtonState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE, K_CG_MOUSE_BUTTON_RIGHT)
            || CGEventSourceButtonState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE, K_CG_MOUSE_BUTTON_CENTER)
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

fn post_mouse(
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

fn post_key(src: &EventSource, kc: CGKeyCode, down: bool, flags: CGEventFlags) -> Result<()> {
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

fn glide_to(src: &EventSource, target: CGPoint, flags: CGEventFlags, instant: bool) -> Result<()> {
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

fn mouse_spec(button: u8) -> Result<MouseSpec> {
    match button {
        1 => Ok(MouseSpec { cg_button: K_CG_MOUSE_BUTTON_LEFT, down: K_CG_EVENT_LEFT_MOUSE_DOWN, up: K_CG_EVENT_LEFT_MOUSE_UP, dragged: K_CG_EVENT_LEFT_MOUSE_DRAGGED }),
        2 => Ok(MouseSpec { cg_button: K_CG_MOUSE_BUTTON_CENTER, down: K_CG_EVENT_OTHER_MOUSE_DOWN, up: K_CG_EVENT_OTHER_MOUSE_UP, dragged: K_CG_EVENT_OTHER_MOUSE_DRAGGED }),
        3 => Ok(MouseSpec { cg_button: K_CG_MOUSE_BUTTON_RIGHT, down: K_CG_EVENT_RIGHT_MOUSE_DOWN, up: K_CG_EVENT_RIGHT_MOUSE_UP, dragged: K_CG_EVENT_RIGHT_MOUSE_DRAGGED }),
        _ => bail!("unsupported mouse button {button} (use 1=left, 2=middle, 3=right)"),
    }
}

fn resolve_mod(s: &str) -> Option<ModSpec> {
    match s.to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "control_l" => Some(ModSpec { keycode: K_VK_CONTROL, flag: K_CG_EVENT_FLAG_MASK_CONTROL }),
        "rctrl" | "control_r" => Some(ModSpec { keycode: K_VK_RIGHT_CONTROL, flag: K_CG_EVENT_FLAG_MASK_CONTROL }),
        "shift" | "shift_l" => Some(ModSpec { keycode: K_VK_SHIFT, flag: K_CG_EVENT_FLAG_MASK_SHIFT }),
        "rshift" | "shift_r" => Some(ModSpec { keycode: K_VK_RIGHT_SHIFT, flag: K_CG_EVENT_FLAG_MASK_SHIFT }),
        "alt" | "alt_l" | "option" | "opt" | "option_l" => Some(ModSpec { keycode: K_VK_OPTION, flag: K_CG_EVENT_FLAG_MASK_ALTERNATE }),
        "ralt" | "alt_r" | "ropt" | "option_r" => Some(ModSpec { keycode: K_VK_RIGHT_OPTION, flag: K_CG_EVENT_FLAG_MASK_ALTERNATE }),
        "cmd" | "command" | "command_l" | "super" | "super_l" | "meta" | "win" => Some(ModSpec { keycode: K_VK_COMMAND, flag: K_CG_EVENT_FLAG_MASK_COMMAND }),
        "rcmd" | "command_r" | "super_r" | "meta_r" => Some(ModSpec { keycode: K_VK_RIGHT_COMMAND, flag: K_CG_EVENT_FLAG_MASK_COMMAND }),
        _ => None,
    }
}

fn resolve_mods(raw: &[String]) -> Result<Vec<ModSpec>> {
    let mut out = Vec::new();
    for r in raw {
        let t = r.trim();
        if t.is_empty() { continue; }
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
        '.' => (0x2F, false), '>' => (0x2F, true),  '`' => (0x32, false), '~' => (0x32, true),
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

fn parse_combo(combo: &str) -> Result<(Vec<ModSpec>, Vec<CGKeyCode>)> {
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

// ---------------------------------------------------------------------------
// Accessibility inspection & press (best-effort, non-blocking)
// ---------------------------------------------------------------------------

const MAX_AX_NODES: usize = 2048;
const MAX_AX_DEPTH: usize = 28;
const MAX_AX_CONTROLS: usize = 192;

/// Tell Chromium/Electron apps to materialize their full web-content Accessibility tree
/// (inputs, buttons, links) without requiring VoiceOver. Best-effort, idempotent.
fn ensure_ax_enhanced_ui(pid: u32) {
    if unsafe { AXIsProcessTrusted() } == 0 {
        return;
    }
    let Some(app_el) = CfOwned::new(unsafe { AXUIElementCreateApplication(pid as i32) }) else {
        return;
    };
    if let Ok(attr) = cf_string("AXEnhancedUserInterface") {
        let _ = unsafe { AXUIElementSetAttributeValue(app_el.as_ptr(), attr.as_ptr(), kCFBooleanTrue) };
    }
}

fn is_interactive_role(role: &str) -> bool {
    matches!(
        role,
        "AXButton" | "AXCheckBox" | "AXRadioButton" | "AXPopUpButton" | "AXMenuButton"
        | "AXMenuItem" | "AXTab" | "AXLink" | "AXSlider" | "AXSwitch" | "AXTextField"
        | "AXTextArea" | "AXComboBox" | "AXSearchField" | "AXIncrementor" | "AXDisclosureTriangle"
        | "AXRow" | "AXCell"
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
        if sensitive || depth >= MAX_AX_DEPTH || self.remaining == 0 || self.controls.len() >= MAX_AX_CONTROLS {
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

// ---------------------------------------------------------------------------
// Platform impl
// ---------------------------------------------------------------------------

pub struct Platform;

impl Platform {
    pub fn connect(_display: Option<&str>) -> Result<Self> {
        Ok(Self)
    }
}

impl DesktopDriver for Platform {
    fn status(&self) -> Result<PlatformStatus> {
        Ok(PlatformStatus {
            platform: "macos",
            screen: display_dimensions()?,
            screen_recording: unsafe { CGPreflightScreenCaptureAccess() },
            accessibility: unsafe { AXIsProcessTrusted() } != 0,
        })
    }

    fn capture(&self, max_width: u32, quality: u8, format: ImageFormatKind, region: Option<Rect>, draw_cursor: bool) -> Result<CapturedImage> {
        capture_image(max_width, quality, format, region, draw_cursor)
    }

    fn sample_luma(&self) -> Result<Option<LumaSample>> {
        capture_luma()
    }

    fn windows(&self) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
        snapshot_windows()
    }

    fn pointer(&self) -> Option<PointerInfo> {
        read_pointer_info()
    }

    fn focus(&self, id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
        focus_window(id, query)
    }

    fn open(&self, target: &str) -> Result<String> {
        let t = target.trim();
        ensure!(!t.is_empty(), "open target cannot be empty");
        let is_url = t.contains("://");
        let is_path = t.starts_with('/') || t.starts_with('~') || t.starts_with("./");
        let expanded = if let Some(rest) = t.strip_prefix("~/") {
            let home = std::env::var("HOME").unwrap_or_default();
            format!("{home}/{rest}")
        } else {
            t.to_string()
        };
        let status = if is_url || is_path {
            Command::new("/usr/bin/open").arg(&expanded).status()?
        } else {
            Command::new("/usr/bin/open").args(["-a", &expanded]).status()?
        };
        ensure!(status.success(), "macOS open failed for {t:?}");
        Ok(format!("opened {t}"))
    }

    fn click(&self, x: i32, y: i32, button: u8, clicks: u8, modifiers: &[String]) -> Result<()> {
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

    fn move_cursor(&self, x: i32, y: i32, instant: bool) -> Result<()> {
        ensure_ax()?;
        let pt = clamp_point(x, y)?;
        let src = EventSource::create()?;
        glide_to(&src, pt, 0, instant)
    }

    fn drag(&self, x1: i32, y1: i32, x2: i32, y2: i32, button: u8, ms: u32, modifiers: &[String]) -> Result<()> {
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

    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, modifiers: &[String]) -> Result<()> {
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
                    unsafe { CGEventCreateScrollWheelEvent2(src.0, K_CG_SCROLL_EVENT_UNIT_LINE, 1, dir, 0, 0) },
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
                    unsafe { CGEventCreateScrollWheelEvent2(src.0, K_CG_SCROLL_EVENT_UNIT_LINE, 2, 0, dir, 0) },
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

    fn key(&self, combo: &str, count: u8) -> Result<()> {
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

    fn key_hold(&self, key: &str, ms: u64) -> Result<()> {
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

    fn type_text(&self, text: &str, enter: bool) -> Result<()> {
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

    fn clipboard_get(&self) -> Result<String> {
        pasteboard_get_string()
    }

    fn clipboard_set(&self, text: &str) -> Result<()> {
        pasteboard_set_string(text)
    }

    fn paste_text(&self, text: &str, enter: bool) -> Result<()> {
        ensure_ax()?;
        let previous = pasteboard_snapshot();
        pasteboard_set_string(text)?;
        thread::sleep(Duration::from_millis(18));
        self.key("cmd+v", 1)?;
        thread::sleep(Duration::from_millis(45));
        if enter {
            self.key("enter", 1)?;
            thread::sleep(Duration::from_millis(20));
        }
        if let Some(ref prev) = previous {
            let _ = pasteboard_restore(prev);
        }
        Ok(())
    }

    fn ax_controls(
        &self,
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
            if !super::cdp::is_chromium_app(&tw.app) {
                return None;
            }
            let port = super::cdp::detect_port_for_windows(Some(tw.pid), &wins)?;
            let (ctrls, note) = super::cdp::list_controls(port, Some(tw), query).ok()?;
            (!ctrls.is_empty()).then_some((ctrls, note))
        };
        if unsafe { AXIsProcessTrusted() } == 0 {
            if let Some(ref tw) = inspected_info {
                if let Some((cdp_controls, cdp_note)) = try_cdp(tw) {
                    return Ok((inspected_info, cdp_controls, Some(cdp_note)));
                }
            }
            return Ok((inspected_info, Vec::new(), Some("Accessibility permission not granted".into())));
        }
        if let Some(ref tw) = inspected_info {
            if super::cdp::is_chromium_app(&tw.app) {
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

    fn ax_press(&self, id: &str, window_id: Option<u32>) -> Result<bool> {
        if id.starts_with("cdp:") {
            let (active, wins) = snapshot_windows()?;
            let target = window_id
                .and_then(|wid| wins.iter().find(|w| w.id == wid).cloned())
                .or(active);
            if let Some(port) = super::cdp::detect_port_for_windows(target.as_ref().map(|w| w.pid), &wins) {
                return super::cdp::press_control(port, target.as_ref(), id);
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
            let cx = b.x + b.w / 2;
            let cy = b.y + b.h / 2;
            self.click(cx, cy, 1, 1, &[])?;
            return Ok(true);
        }
        bail!("AXPress failed with AXError {err} and control has no bounds")
    }

    fn ax_fill(&self, id: &str, text: &str, enter: bool, window_id: Option<u32>) -> Result<String> {
        if id.starts_with("cdp:") {
            let (active, wins) = snapshot_windows()?;
            let target = window_id
                .and_then(|wid| wins.iter().find(|w| w.id == wid).cloned())
                .or(active);
            if let Some(port) = super::cdp::detect_port_for_windows(target.as_ref().map(|w| w.pid), &wins) {
                let (ctrls, _) = super::cdp::list_controls(port, target.as_ref(), None)?;
                let ctrl = ctrls
                    .into_iter()
                    .find(|c| c.id == id)
                    .ok_or_else(|| anyhow!("CDP control {id} not found"))?;
                if let Some(sel) = ctrl.selector {
                    if let Some(ref tw) = target {
                        let mut sess = super::cdp::CdpWebSession::connect(tw)?;
                        sess.run_step(&crate::types::Step::WebFill {
                            selector: sel.clone(),
                            text: text.to_string(),
                            enter,
                        })?;
                        return Ok(format!("filled {id} ({sel}) via CDP"));
                    }
                }
                if let Some(b) = ctrl.bounds {
                    self.click(b.x + b.w / 2, b.y + b.h / 2, 1, 1, &[])?;
                    self.key("cmd+a", 1)?;
                    self.paste_text(text, enter)?;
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
                self.key("enter", 1)?;
            }
            return Ok(format!("filled {id} via macOS AXValue"));
        }
        if let Some(b) = ax_bounds(elem.as_ptr()) {
            self.click(b.x + b.w / 2, b.y + b.h / 2, 1, 1, &[])?;
            self.key("cmd+a", 1)?;
            self.paste_text(text, enter)?;
            return Ok(format!("filled {id} via click+paste"));
        }
        bail!("macOS AXValue set failed (AXError {err}) and control {id} has no bounds")
    }

    fn ax_text(&self, window_id: Option<u32>, max_chars: usize) -> Result<Option<String>> {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Ok(None);
        }
        let (_, ctrls, _) = self.ax_controls(None, window_id)?;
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
}

/// Trigger native macOS TCC permission dialogs for whichever permissions are still missing.
///
/// - `CGRequestScreenCaptureAccess()` registers this executable in Privacy & Security ->
///   Screen & System Audio Recording and shows the system prompt if not yet granted.
/// - `AXIsProcessTrustedWithOptions({ kAXTrustedCheckOptionPrompt: true })` registers this
///   executable in Privacy & Security -> Accessibility and shows the system prompt.
///
/// Calling these from the running server process ensures macOS attributes the TCC entries
/// directly to the right executable (e.g. `/opt/homebrew/bin/world` under LaunchAgent).
pub fn prompt_missing_permissions() -> PermissionPromptReport {
    let mut sr = unsafe { CGPreflightScreenCaptureAccess() };
    let mut ax = unsafe { AXIsProcessTrusted() != 0 };
    let mut prompted_sr = false;
    let mut prompted_ax = false;

    if !sr {
        prompted_sr = true;
        sr = unsafe { CGRequestScreenCaptureAccess() };
    }

    if !ax {
        prompted_ax = true;
        let _pool = AutoreleasePool::new();
        unsafe {
            let key = kAXTrustedCheckOptionPrompt;
            let val = kCFBooleanTrue;
            let opts = CFDictionaryCreate(
                kCFAllocatorDefault,
                &key as *const CFStringRef as *const CFTypeRef,
                &val as *const CFTypeRef,
                1,
                (&kCFTypeDictionaryKeyCallBacks as *const u8).cast::<c_void>(),
                (&kCFTypeDictionaryValueCallBacks as *const u8).cast::<c_void>(),
            );
            if let Some(dict) = CfOwned::new(opts) {
                ax = AXIsProcessTrustedWithOptions(dict.as_ptr()) != 0;
            } else {
                ax = AXIsProcessTrusted() != 0;
            }
        }
    }

    PermissionPromptReport {
        screen_recording_granted: sr,
        accessibility_granted: ax,
        prompted_screen_recording: prompted_sr,
        prompted_accessibility: prompted_ax,
    }
}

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
pub(crate) fn click_global(x: i32, y: i32, button: u8, clicks: u8, modifiers: &[String]) -> Result<()> {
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
/// Move and resize the currently focused macOS window onto the given global rect (e.g. a virtual display).
#[allow(dead_code)] pub(crate) fn move_focused_window_to_rect(x: i32, y: i32, w: u32, h: u32) -> bool {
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
    let pt = CGPoint { x: f64::from(x), y: f64::from(y) };
    let sz = CGSize { width: f64::from(w), height: f64::from(h) };
    let Some(pos_val) = CfOwned::new(unsafe { AXValueCreate(1, ptr::addr_of!(pt).cast()) }) else {
        return false;
    };
    let Some(size_val) = CfOwned::new(unsafe { AXValueCreate(2, ptr::addr_of!(sz).cast()) }) else {
        return false;
    };
    let Ok(pos_attr) = cf_string("AXPosition") else { return false };
    let Ok(size_attr) = cf_string("AXSize") else { return false };
    unsafe {
        let e1 = AXUIElementSetAttributeValue(win.as_ptr(), pos_attr.as_ptr(), pos_val.as_ptr());
        let e2 = AXUIElementSetAttributeValue(win.as_ptr(), size_attr.as_ptr(), size_val.as_ptr());
        e1 == K_AX_ERROR_SUCCESS || e2 == K_AX_ERROR_SUCCESS
    }
}

pub(crate) fn scroll_global(x: i32, y: i32, dx: i32, dy: i32, modifiers: &[String]) -> Result<()> {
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
                unsafe { CGEventCreateScrollWheelEvent2(src.0, K_CG_SCROLL_EVENT_UNIT_LINE, 1, dir, 0, 0) },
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
                unsafe { CGEventCreateScrollWheelEvent2(src.0, K_CG_SCROLL_EVENT_UNIT_LINE, 2, 0, dir, 0) },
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
    let pt = CGPoint { x: f64::from(x), y: f64::from(y) };
    let sz = CGSize { width: f64::from(w), height: f64::from(h) };
    let Some(pos_val) = CfOwned::new(unsafe { AXValueCreate(1, ptr::addr_of!(pt).cast()) }) else {
        return false;
    };
    let Some(size_val) = CfOwned::new(unsafe { AXValueCreate(2, ptr::addr_of!(sz).cast()) }) else {
        return false;
    };
    let Ok(pos_attr) = cf_string("AXPosition") else { return false };
    let Ok(size_attr) = cf_string("AXSize") else { return false };
    unsafe {
        let e1 = AXUIElementSetAttributeValue(win.as_ptr(), pos_attr.as_ptr(), pos_val.as_ptr());
        let e2 = AXUIElementSetAttributeValue(win.as_ptr(), size_attr.as_ptr(), size_val.as_ptr());
        e1 == K_AX_ERROR_SUCCESS || e2 == K_AX_ERROR_SUCCESS
    }
}

/// Resolve private `CGEventSetWindowLocation(CGEventRef, CGPoint)` via `dlsym(RTLD_DEFAULT, ...)`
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

/// Resolve `SLEventPostToPid(pid, event)` from SkyLight if already loaded in the process.
/// Falls back cleanly to public `CGEventPostToPid` when unavailable.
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
/// to `pid` via `CGEventPostToPid` / `SLEventPostToPid`.
///
/// This NEVER moves the hardware cursor and NEVER changes the frontmost app or active window.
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
    // Note: Do NOT force K_CG_EVENT_FLAG_MASK_COMMAND here — in browsers Cmd+Click
    // opens links in a new tab instead of navigating in place, and in lists it toggles
    // multi-select. Setting windowNumber + fields 91/92 + CGEventSetWindowLocation is
    // sufficient for background window delivery.

    let screen_pt = CGPoint {
        x: f64::from(screen_x),
        y: f64::from(screen_y),
    };
    let local_x = f64::from(screen_x - win_bounds.x);
    let local_y_top = f64::from(screen_y - win_bounds.y);
    let local_pt = CGPoint {
        x: local_x,
        y: local_y_top,
    };

    // Compensated AppKit NSEvent location for cross-process windowNumber:
    // y = primary_screen_height - local_y_top_left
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
            CGEventSetIntegerValueField(ev.0, K_CG_MOUSE_EVENT_WINDOW_UNDER_MOUSE, i64::from(window_id));
            CGEventSetIntegerValueField(ev.0, K_CG_MOUSE_EVENT_WINDOW_CAN_HANDLE, i64::from(window_id));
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

/// Open a new window in the user's real signed-in Google Chrome (with all their cookies,
/// sessions, and extensions) directly positioned on the virtual display rect — without
/// activating Chrome or stealing focus from the user's current app on the main display.
/// Returns (message, chrome_pid, chrome_window_id).
pub(crate) fn open_real_chrome_window_on_rect(
    url: &str,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Result<(String, Option<u32>, Option<i64>)> {
    let prev_front = frontmost_app_pid();
    let mut esc_url = String::with_capacity(url.len());
    for ch in url.chars() {
        match ch {
            '\\' => esc_url.push_str("\\\\"),
            '"' => esc_url.push_str("\\\""),
            _ => esc_url.push(ch),
        }
    }
    let x2 = x + w as i32;
    let y2 = y + h as i32;
    // Snapshot the user's current front Chrome window (if any) so creating a virtual-display
    // window does not steal key focus from the user's main browser window, and spawn the new
    // window directly at the virtual display bounds.
    let script = format!(
        r#"tell application "Google Chrome"
    set prevWinId to 0
    if (count of windows) > 0 then
        set prevWinId to id of front window
    end if
    set w to make new window with properties {{bounds:{{{x}, {y}, {x2}, {y2}}}}}
    set bounds of w to {{{x}, {y}, {x2}, {y2}}}
    set URL of active tab of w to "{esc_url}"
    set newId to id of w
    if prevWinId is not 0 then
        repeat with existingW in windows
            if (id of existingW) is prevWinId then
                set index of existingW to 1
                exit repeat
            end if
        end repeat
    end if
    return newId
end tell"#
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .context("failed to invoke osascript for real Chrome window")?;
    ensure!(
        out.status.success(),
        "real Chrome window creation failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let chrome_win_id = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<i64>()
        .ok();

    let chrome_pid = snapshot_windows()
        .ok()
        .and_then(|(_, wins)| {
            wins.into_iter()
                .find(|win| win.app.eq_ignore_ascii_case("Google Chrome"))
                .map(|win| win.pid)
        });

    // Enable web-content AX tree for Chrome so `world ax -D` sees DOM inputs/buttons.
    if let Some(cpid) = chrome_pid {
        ensure_ax_enhanced_ui(cpid);
    }

    if let Some(pid) = prev_front {
        if frontmost_app_pid() != Some(pid) {
            let _ = activate_pid(pid);
            if frontmost_app_pid() != Some(pid) {
                activate_pid_fallback(pid, "");
            }
        }
    }

    Ok((
        format!("opened {url} in your real Chrome window on virtual display"),
        chrome_pid,
        chrome_win_id,
    ))
}

/// Close a specific Google Chrome window by its AppleScript window ID without touching
/// any of the user's other Chrome windows.
pub(crate) fn close_real_chrome_window(window_id: i64) {
    let script = format!(
        r#"tell application "Google Chrome"
    repeat with w in windows
        if (id of w) is {window_id} then
            close w
            exit repeat
        end if
    end repeat
end tell"#
    );
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Launch a macOS app or target in the background (open -g) without stealing main-display
/// focus, then locate its PID and move its window onto the target virtual display rect.
pub(crate) fn open_background_on_rect(target: &str, x: i32, y: i32, w: u32, h: u32) -> Result<(String, Option<u32>, bool)> {
    let prev_front = frontmost_app_pid();
    let before_pids: std::collections::HashSet<u32> = snapshot_windows()
        .map(|(_, wins)| wins)
        .unwrap_or_default()
        .into_iter()
        .map(|w| w.pid)
        .collect();

    let is_url_or_path = target.contains("://") || target.starts_with('/') || target.starts_with('~');
    let mut cmd = std::process::Command::new("/usr/bin/open");
    cmd.arg("-g");
    if is_url_or_path {
        cmd.arg(target);
    } else {
        cmd.args(["-a", target]);
    }
    let out = cmd.output().context("failed to invoke /usr/bin/open -g")?;
    ensure!(
        out.status.success(),
        "open -g failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );

    let target_lc = target.to_ascii_lowercase();
    let mut found_pid: Option<u32> = None;
    let mut moved = false;
    let mut nudged_new_window = false;

    for attempt in 0..16 {
        std::thread::sleep(Duration::from_millis(110));
        if let Ok((_, wins)) = snapshot_windows() {
            let candidate = wins
                .iter()
                .find(|win| !before_pids.contains(&win.pid))
                .or_else(|| {
                    wins.iter().find(|win| {
                        let app_lc = win.app.to_ascii_lowercase();
                        !app_lc.is_empty() && (app_lc == target_lc || app_lc.contains(&target_lc))
                    })
                });
            if let Some(win) = candidate {
                found_pid = Some(win.pid);
                if move_pid_window_to_rect(win.pid, x, y, w, h) {
                    moved = true;
                    break;
                }
            }
        }

        // Document-based macOS apps (TextEdit, Preview, Pages, Notes) launched with `open -g`
        // often start running with 0 windows (or an Open panel). After ~550ms with no window,
        // locate the running process by name and send Cmd+N directly to its PID via CGEventPostToPid.
        if !nudged_new_window && attempt == 5 && !is_url_or_path {
            nudged_new_window = true;
            if let Ok(pg) = std::process::Command::new("/usr/bin/pgrep")
                .args(["-ix", target])
                .output()
            {
                if let Some(pid) = String::from_utf8_lossy(&pg.stdout)
                    .lines()
                    .next()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                {
                    found_pid = Some(pid);
                    let _ = key_to_pid(pid, "cmd+n", 1);
                }
            }
        }
    }

    if let Some(pid) = prev_front {
        if frontmost_app_pid() != Some(pid) {
            let _ = activate_pid(pid);
            if frontmost_app_pid() != Some(pid) {
                activate_pid_fallback(pid, "");
            }
        }
    }

    Ok((format!("opened {target} in background"), found_pid, moved))
}
