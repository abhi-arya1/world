//! Raw FFI declarations and RAII wrappers for CoreFoundation, CoreGraphics,
//! ApplicationServices (AXUIElement), and AppKit/Objective-C runtime.

use crate::types::Rect;
use anyhow::{Result, anyhow, ensure};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::NonNull;

// ---------------------------------------------------------------------------
// CoreFoundation / CoreGraphics / AX / Objective-C types & constants
// ---------------------------------------------------------------------------

pub(super) type CFTypeRef = *const c_void;
pub(super) type CFAllocatorRef = *const c_void;
pub(super) type CFArrayRef = *const c_void;
pub(super) type CFDictionaryRef = *const c_void;
pub(super) type CFStringRef = *const c_void;
pub(super) type CFIndex = isize;
pub(super) type CFTypeID = usize;
pub(super) type CFStringEncoding = u32;
pub(super) type CFNumberType = c_int;

pub(super) type CGDirectDisplayID = u32;
pub(super) type CGFloat = f64;
pub(super) type CGImageRef = *mut c_void;
pub(super) type CGColorSpaceRef = *mut c_void;
pub(super) type CGContextRef = *mut c_void;
pub(super) type CGWindowID = u32;
pub(super) type CGWindowListOption = u32;
pub(super) type AXUIElementRef = *const c_void;
pub(super) type AXError = i32;

pub(super) type CGEventRef = *mut c_void;
pub(super) type CGEventSourceRef = *mut c_void;
pub(super) type CGEventType = u32;
pub(super) type CGMouseButton = u32;
pub(super) type CGEventTapLocation = u32;
pub(super) type CGEventSourceStateID = i32;
pub(super) type CGEventField = u32;
pub(super) type CGScrollEventUnit = u32;
pub(super) type CGEventFlags = u64;
pub(super) type CGKeyCode = u16;
pub(super) type UniChar = u16;

pub(super) type ObjcId = *mut c_void;
pub(super) type ObjcClass = *const c_void;
pub(super) type ObjcSel = *const c_void;

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub(super) struct CGPoint {
    pub(super) x: CGFloat,
    pub(super) y: CGFloat,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub(super) struct CGSize {
    pub(super) width: CGFloat,
    pub(super) height: CGFloat,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub(super) struct CGRect {
    pub(super) origin: CGPoint,
    pub(super) size: CGSize,
}

pub(super) const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;
pub(super) const K_CF_NUMBER_SINT32_TYPE: CFNumberType = 3;
pub(super) const K_CF_NUMBER_SINT64_TYPE: CFNumberType = 4;
pub(super) const K_CF_NUMBER_FLOAT64_TYPE: CFNumberType = 6;

pub(super) const K_CG_IMAGE_ALPHA_NONE: u32 = 0;
pub(super) const K_CG_IMAGE_ALPHA_NONE_SKIP_LAST: u32 = 5;
pub(super) const K_CG_BITMAP_BYTE_ORDER_32_BIG: u32 = 4 << 12;
pub(super) const K_CG_INTERPOLATION_LOW: i32 = 2;
pub(super) const K_CG_INTERPOLATION_MEDIUM: i32 = 4;
pub(super) const LUMA_STEP: u32 = 4;

pub(super) const K_CG_NULL_WINDOW_ID: CGWindowID = 0;
pub(super) const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: CGWindowListOption = 1 << 0;
pub(super) const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: CGWindowListOption = 1 << 4;

pub(super) const K_AX_ERROR_SUCCESS: AXError = 0;
pub(super) const NS_APP_ACTIVATE_IGNORING_OTHER_APPS: usize = 1 << 1;

pub(super) const K_CG_HID_EVENT_TAP: CGEventTapLocation = 0;
pub(super) const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE: CGEventSourceStateID = 1;
pub(super) const K_CG_ANY_INPUT_EVENT_TYPE: CGEventType = !0u32;

pub(super) const K_CG_EVENT_LEFT_MOUSE_DOWN: CGEventType = 1;
pub(super) const K_CG_EVENT_LEFT_MOUSE_UP: CGEventType = 2;
pub(super) const K_CG_EVENT_RIGHT_MOUSE_DOWN: CGEventType = 3;
pub(super) const K_CG_EVENT_RIGHT_MOUSE_UP: CGEventType = 4;
pub(super) const K_CG_EVENT_MOUSE_MOVED: CGEventType = 5;
pub(super) const K_CG_EVENT_LEFT_MOUSE_DRAGGED: CGEventType = 6;
pub(super) const K_CG_EVENT_RIGHT_MOUSE_DRAGGED: CGEventType = 7;
pub(super) const K_CG_EVENT_OTHER_MOUSE_DOWN: CGEventType = 25;
pub(super) const K_CG_EVENT_OTHER_MOUSE_UP: CGEventType = 26;
pub(super) const K_CG_EVENT_OTHER_MOUSE_DRAGGED: CGEventType = 27;

pub(super) const K_CG_MOUSE_BUTTON_LEFT: CGMouseButton = 0;
pub(super) const K_CG_MOUSE_BUTTON_RIGHT: CGMouseButton = 1;
pub(super) const K_CG_MOUSE_BUTTON_CENTER: CGMouseButton = 2;

pub(super) const K_CG_MOUSE_EVENT_CLICK_STATE: CGEventField = 1;
pub(super) const K_CG_MOUSE_EVENT_BUTTON_NUMBER: CGEventField = 3;
pub(super) const K_CG_SCROLL_EVENT_UNIT_LINE: CGScrollEventUnit = 1;

pub(super) const K_CG_EVENT_FLAG_MASK_SHIFT: CGEventFlags = 0x0002_0000;
pub(super) const K_CG_EVENT_FLAG_MASK_CONTROL: CGEventFlags = 0x0004_0000;
pub(super) const K_CG_EVENT_FLAG_MASK_ALTERNATE: CGEventFlags = 0x0008_0000;
pub(super) const K_CG_EVENT_FLAG_MASK_COMMAND: CGEventFlags = 0x0010_0000;

pub(super) const K_VK_RETURN: CGKeyCode = 0x24;
pub(super) const K_VK_TAB: CGKeyCode = 0x30;
pub(super) const K_VK_SPACE: CGKeyCode = 0x31;
pub(super) const K_VK_DELETE: CGKeyCode = 0x33;
pub(super) const K_VK_ESCAPE: CGKeyCode = 0x35;
pub(super) const K_VK_COMMAND: CGKeyCode = 0x37;
pub(super) const K_VK_SHIFT: CGKeyCode = 0x38;
pub(super) const K_VK_CAPS_LOCK: CGKeyCode = 0x39;
pub(super) const K_VK_OPTION: CGKeyCode = 0x3A;
pub(super) const K_VK_CONTROL: CGKeyCode = 0x3B;
pub(super) const K_VK_RIGHT_COMMAND: CGKeyCode = 0x36;
pub(super) const K_VK_RIGHT_SHIFT: CGKeyCode = 0x3C;
pub(super) const K_VK_RIGHT_OPTION: CGKeyCode = 0x3D;
pub(super) const K_VK_RIGHT_CONTROL: CGKeyCode = 0x3E;
pub(super) const K_VK_HELP: CGKeyCode = 0x72;
pub(super) const K_VK_HOME: CGKeyCode = 0x73;
pub(super) const K_VK_PAGE_UP: CGKeyCode = 0x74;
pub(super) const K_VK_FORWARD_DELETE: CGKeyCode = 0x75;
pub(super) const K_VK_END: CGKeyCode = 0x77;
pub(super) const K_VK_PAGE_DOWN: CGKeyCode = 0x79;
pub(super) const K_VK_LEFT_ARROW: CGKeyCode = 0x7B;
pub(super) const K_VK_RIGHT_ARROW: CGKeyCode = 0x7C;
pub(super) const K_VK_DOWN_ARROW: CGKeyCode = 0x7D;
pub(super) const K_VK_UP_ARROW: CGKeyCode = 0x7E;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub(super) static kCFAllocatorDefault: CFAllocatorRef;
    pub(super) static kCFBooleanTrue: CFTypeRef;

    pub(super) fn CFRelease(cf: CFTypeRef);
    pub(super) fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub(super) fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;

    pub(super) fn CFArrayGetTypeID() -> CFTypeID;
    pub(super) fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
    pub(super) fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> CFTypeRef;

    pub(super) fn CFDictionaryGetTypeID() -> CFTypeID;
    pub(super) fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    pub(super) fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    pub(super) static kCFTypeDictionaryKeyCallBacks: u8;
    pub(super) static kCFTypeDictionaryValueCallBacks: u8;

    pub(super) fn CFStringGetTypeID() -> CFTypeID;
    pub(super) fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: CFStringEncoding,
        is_external_representation: u8,
    ) -> CFStringRef;
    pub(super) fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    pub(super) fn CFStringGetMaximumSizeForEncoding(
        length: CFIndex,
        encoding: CFStringEncoding,
    ) -> CFIndex;
    pub(super) fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: CFStringEncoding,
    ) -> u8;

    pub(super) fn CFNumberGetTypeID() -> CFTypeID;
    pub(super) fn CFNumberGetValue(
        number: CFTypeRef,
        the_type: CFNumberType,
        value_ptr: *mut c_void,
    ) -> u8;

    pub(super) fn CFBooleanGetTypeID() -> CFTypeID;
    pub(super) fn CFBooleanGetValue(boolean: CFTypeRef) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub(super) fn CGMainDisplayID() -> CGDirectDisplayID;
    pub(super) fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    pub(super) fn CGDisplayCreateImage(display: CGDirectDisplayID) -> CGImageRef;
    pub(super) fn CGDisplayCreateImageForRect(
        display: CGDirectDisplayID,
        rect: CGRect,
    ) -> CGImageRef;
    pub(super) fn CGPreflightScreenCaptureAccess() -> bool;
    pub(super) fn CGRequestScreenCaptureAccess() -> bool;

    pub(super) fn CGImageGetWidth(image: CGImageRef) -> usize;
    pub(super) fn CGImageGetHeight(image: CGImageRef) -> usize;
    pub(super) fn CGImageRelease(image: CGImageRef);

    pub(super) fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    pub(super) fn CGColorSpaceCreateDeviceGray() -> CGColorSpaceRef;
    pub(super) fn CGColorSpaceRelease(space: CGColorSpaceRef);

    pub(super) fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    pub(super) fn CGContextSetInterpolationQuality(c: CGContextRef, quality: i32);
    pub(super) fn CGContextDrawImage(c: CGContextRef, rect: CGRect, image: CGImageRef);
    pub(super) fn CGContextRelease(c: CGContextRef);

    pub(super) fn CGWindowListCopyWindowInfo(
        option: CGWindowListOption,
        relative_to_window: CGWindowID,
    ) -> CFArrayRef;
    pub(super) fn CGRectMakeWithDictionaryRepresentation(
        dict: CFDictionaryRef,
        rect: *mut CGRect,
    ) -> u8;

    pub(super) fn CGEventSourceCreate(state_id: CGEventSourceStateID) -> CGEventSourceRef;
    pub(super) fn CGEventCreateMouseEvent(
        source: CGEventSourceRef,
        mouse_type: CGEventType,
        mouse_cursor_position: CGPoint,
        mouse_button: CGMouseButton,
    ) -> CGEventRef;
    pub(super) fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: CGKeyCode,
        key_down: bool,
    ) -> CGEventRef;
    pub(super) fn CGEventCreateScrollWheelEvent2(
        source: CGEventSourceRef,
        units: CGScrollEventUnit,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    pub(super) fn CGEventKeyboardSetUnicodeString(
        event: CGEventRef,
        string_length: usize,
        unicode_string: *const UniChar,
    );
    pub(super) fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    pub(super) fn CGEventSetIntegerValueField(
        event: CGEventRef,
        field: CGEventField,
        value: i64,
    );
    pub(super) fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    pub(super) fn CGEventPostToPid(pid: i32, event: CGEventRef);
    pub(super) fn CGEventCreate(source: CGEventSourceRef) -> CGEventRef;
    pub(super) fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    pub(super) fn CGEventSetLocation(event: CGEventRef, location: CGPoint);
    pub(super) fn CGWarpMouseCursorPosition(new_cursor_position: CGPoint) -> i32;
    pub(super) fn CGDisplayPixelsHigh(display: CGDirectDisplayID) -> usize;
    pub(super) fn CGEventSourceSecondsSinceLastEventType(
        state_id: CGEventSourceStateID,
        event_type: CGEventType,
    ) -> f64;
    pub(super) fn CGEventSourceButtonState(
        state_id: CGEventSourceStateID,
        button: CGMouseButton,
    ) -> bool;
    pub(super) fn CGEventSourceFlagsState(state_id: CGEventSourceStateID) -> CGEventFlags;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub(super) fn AXIsProcessTrusted() -> u8;
    pub(super) fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    pub(super) static kAXTrustedCheckOptionPrompt: CFStringRef;
    pub(super) fn AXUIElementGetTypeID() -> CFTypeID;
    pub(super) fn AXValueGetTypeID() -> CFTypeID;
    pub(super) fn AXValueCreate(the_type: i32, value_ptr: *const c_void) -> CFTypeRef;
    pub(super) fn AXValueGetValue(
        value: CFTypeRef,
        the_type: i32,
        value_ptr: *mut c_void,
    ) -> u8;
    pub(super) fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    pub(super) fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    pub(super) fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
    pub(super) fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    pub(super) fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    pub(super) fn AXUIElementPerformAction(
        element: AXUIElementRef,
        action: CFStringRef,
    ) -> AXError;
}

#[allow(clippy::duplicated_attributes)]
#[link(name = "AppKit", kind = "framework")]
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    pub(super) fn objc_getClass(name: *const c_char) -> ObjcClass;
    pub(super) fn sel_registerName(name: *const c_char) -> ObjcSel;
    pub(super) fn objc_msgSend();
    pub(super) fn objc_autoreleasePoolPush() -> *mut c_void;
    pub(super) fn objc_autoreleasePoolPop(pool: *mut c_void);
    pub(super) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

// ---------------------------------------------------------------------------
// RAII wrappers
// ---------------------------------------------------------------------------

pub(super) struct CfOwned(NonNull<c_void>);

impl CfOwned {
    pub(super) fn new(ptr: CFTypeRef) -> Option<Self> {
        NonNull::new(ptr as *mut c_void).map(Self)
    }
    pub(super) fn as_ptr(&self) -> CFTypeRef {
        self.0.as_ptr() as CFTypeRef
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0.as_ptr() as CFTypeRef) };
    }
}

pub(super) struct AutoreleasePool(*mut c_void);
impl AutoreleasePool {
    pub(super) fn new() -> Self {
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}
impl Drop for AutoreleasePool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) };
    }
}

pub(super) struct CgImage(pub(super) CGImageRef);
impl Drop for CgImage {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CGImageRelease(self.0) };
        }
    }
}

pub(super) struct CgColorSpace(pub(super) CGColorSpaceRef);
impl Drop for CgColorSpace {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CGColorSpaceRelease(self.0) };
        }
    }
}

pub(super) struct CgContext(pub(super) CGContextRef);
impl Drop for CgContext {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CGContextRelease(self.0) };
        }
    }
}

pub(super) struct EventSource(pub(super) CGEventSourceRef);
impl EventSource {
    pub(super) fn create() -> Result<Self> {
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

pub(super) struct CgEvent(pub(super) CGEventRef);
impl CgEvent {
    pub(super) fn wrap(ptr: CGEventRef, label: &str) -> Result<Self> {
        ensure!(!ptr.is_null(), "{label} returned null");
        Ok(Self(ptr))
    }
    pub(super) fn set_flags(&self, flags: CGEventFlags) {
        unsafe { CGEventSetFlags(self.0, flags) };
    }
    pub(super) fn set_int_field(&self, field: CGEventField, value: i64) {
        unsafe { CGEventSetIntegerValueField(self.0, field, value) };
    }
    pub(super) fn set_unicode(&self, utf16: &[UniChar]) {
        unsafe { CGEventKeyboardSetUnicodeString(self.0, utf16.len(), utf16.as_ptr()) };
    }
    pub(super) fn post(&self) {
        unsafe { CGEventPost(K_CG_HID_EVENT_TAP, self.0) };
    }
    pub(super) fn post_to_pid(&self, pid: i32) {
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

pub(super) fn cf_string(s: &str) -> Result<CfOwned> {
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

pub(super) unsafe fn cf_string_to_rust(value: CFTypeRef) -> Option<String> {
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

pub(super) unsafe fn cf_number_to_i64(value: CFTypeRef) -> Option<i64> {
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

pub(super) unsafe fn cf_bool_to_rust(value: CFTypeRef) -> Option<bool> {
    if value.is_null() {
        return None;
    }
    if unsafe { CFGetTypeID(value) == CFBooleanGetTypeID() } {
        return Some(unsafe { CFBooleanGetValue(value) != 0 });
    }
    unsafe { cf_number_to_i64(value) }.map(|n| n != 0)
}

pub(super) unsafe fn cf_rect_from_dict(value: CFTypeRef) -> Option<Rect> {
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

pub(super) fn objc_class(name: &str) -> Result<ObjcClass> {
    let c = CString::new(name)?;
    let cls = unsafe { objc_getClass(c.as_ptr()) };
    ensure!(!cls.is_null(), "ObjC class {name} unavailable");
    Ok(cls)
}

pub(super) fn objc_sel(name: &str) -> Result<ObjcSel> {
    let c = CString::new(name)?;
    let sel = unsafe { sel_registerName(c.as_ptr()) };
    ensure!(!sel.is_null(), "ObjC selector {name} unavailable");
    Ok(sel)
}

pub(super) unsafe fn msg_0_id(target: ObjcId, sel: ObjcSel) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

pub(super) unsafe fn msg_1_id(target: ObjcId, sel: ObjcSel, a1: ObjcId) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

pub(super) unsafe fn msg_2_id_bool(target: ObjcId, sel: ObjcSel, a1: ObjcId, a2: ObjcId) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId, ObjcId) -> u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1, a2) != 0 }
}

pub(super) unsafe fn msg_0_isize(target: ObjcId, sel: ObjcSel) -> isize {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> isize =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

pub(super) unsafe fn msg_0_i32(target: ObjcId, sel: ObjcSel) -> i32 {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> i32 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

pub(super) unsafe fn msg_0_cstr(target: ObjcId, sel: ObjcSel) -> *const c_char {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> *const c_char =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

pub(super) unsafe fn msg_1_cstr_id(target: ObjcId, sel: ObjcSel, a1: *const c_char) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const c_char) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

pub(super) unsafe fn msg_1_i32_id(target: ObjcId, sel: ObjcSel, a1: i32) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, i32) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

pub(super) unsafe fn msg_1_usize_bool(target: ObjcId, sel: ObjcSel, a1: usize) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize) -> u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) != 0 }
}

pub(super) unsafe fn msg_0_usize(target: ObjcId, sel: ObjcSel) -> usize {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> usize =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

pub(super) unsafe fn msg_1_usize_id(target: ObjcId, sel: ObjcSel, a1: usize) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, usize) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) }
}

pub(super) unsafe fn msg_0_ptr(target: ObjcId, sel: ObjcSel) -> *const u8 {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel) -> *const u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel) }
}

pub(super) unsafe fn msg_2_ptr_usize_id(
    target: ObjcId,
    sel: ObjcSel,
    ptr: *const u8,
    len: usize,
) -> ObjcId {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, *const u8, usize) -> ObjcId =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, ptr, len) }
}

pub(super) unsafe fn msg_1_id_bool(target: ObjcId, sel: ObjcSel, a1: ObjcId) -> bool {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> u8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) != 0 }
}

pub(super) unsafe fn msg_1_id_void(target: ObjcId, sel: ObjcSel, a1: ObjcId) {
    let f: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(target, sel, a1) };
}

pub(super) fn ns_string(s: &str) -> Result<ObjcId> {
    let cls = objc_class("NSString")? as ObjcId;
    let sel = objc_sel("stringWithUTF8String:")?;
    let c = CString::new(s)?;
    let obj = unsafe { msg_1_cstr_id(cls, sel, c.as_ptr()) };
    ensure!(!obj.is_null(), "NSString stringWithUTF8String: returned nil");
    Ok(obj)
}

pub(super) unsafe fn ns_string_to_rust(ns: ObjcId) -> Option<String> {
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
