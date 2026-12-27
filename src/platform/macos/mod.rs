//! Native macOS desktop driver using raw FFI to CoreGraphics, CoreFoundation,
//! ApplicationServices (AXUIElement), and AppKit (NSWorkspace / NSRunningApplication / NSPasteboard).
//!
//! Cross-compiles cleanly from Linux to aarch64-apple-darwin / x86_64-apple-darwin.

mod ax;
mod capture;
mod ffi;
mod input;
mod launch;
mod pasteboard;
mod virtual_display;
mod windows;

pub(crate) use capture::{capture_display_image, capture_display_luma};
pub(crate) use launch::{
    close_real_chrome_window, open_background_on_rect, open_real_chrome_window_on_rect,
};
pub(crate) use virtual_display::{
    click_global, click_in_window_background, drag_global, key_hold_to_pid, key_to_pid,
    move_cursor_global, scroll_global, scroll_in_window_background, type_text_to_pid,
};

use super::{CapturedImage, DesktopDriver, LumaSample, PermissionPromptReport, PlatformStatus};
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::{Result, ensure};
use ffi::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AutoreleasePool, CFDictionaryCreate,
    CFStringRef, CFTypeRef, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, CfOwned,
    kAXTrustedCheckOptionPrompt, kCFAllocatorDefault, kCFBooleanTrue,
    kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
};
use std::ffi::c_void;
use std::process::Command;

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
            screen: capture::display_dimensions()?,
            screen_recording: unsafe { CGPreflightScreenCaptureAccess() },
            accessibility: unsafe { AXIsProcessTrusted() } != 0,
        })
    }

    fn capture(
        &self,
        max_width: u32,
        quality: u8,
        format: ImageFormatKind,
        region: Option<Rect>,
        draw_cursor: bool,
    ) -> Result<CapturedImage> {
        capture::capture_image(max_width, quality, format, region, draw_cursor)
    }

    fn sample_luma(&self) -> Result<Option<LumaSample>> {
        capture::capture_luma()
    }

    fn windows(&self) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)> {
        windows::snapshot_windows()
    }

    fn pointer(&self) -> Option<PointerInfo> {
        input::read_pointer_info()
    }

    fn focus(&self, id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>> {
        windows::focus_window(id, query)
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
        input::click_primary(x, y, button, clicks, modifiers)
    }

    fn move_cursor(&self, x: i32, y: i32, instant: bool) -> Result<()> {
        input::move_cursor_primary(x, y, instant)
    }

    fn drag(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        button: u8,
        ms: u32,
        modifiers: &[String],
    ) -> Result<()> {
        input::drag_primary(x1, y1, x2, y2, button, ms, modifiers)
    }

    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, modifiers: &[String]) -> Result<()> {
        input::scroll_primary(x, y, dx, dy, modifiers)
    }

    fn key(&self, combo: &str, count: u8) -> Result<()> {
        input::send_key(combo, count)
    }

    fn key_hold(&self, key: &str, ms: u64) -> Result<()> {
        input::send_key_hold(key, ms)
    }

    fn type_text(&self, text: &str, enter: bool) -> Result<()> {
        input::send_type_text(text, enter)
    }

    fn clipboard_get(&self) -> Result<String> {
        pasteboard::pasteboard_get_string()
    }

    fn clipboard_set(&self, text: &str) -> Result<()> {
        pasteboard::pasteboard_set_string(text)
    }

    fn paste_text(&self, text: &str, enter: bool) -> Result<()> {
        input::send_paste_text(text, enter)
    }

    fn ax_controls(
        &self,
        query: Option<&str>,
        window_id: Option<u32>,
    ) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)> {
        ax::list_controls(query, window_id)
    }

    fn ax_press(&self, id: &str, window_id: Option<u32>) -> Result<bool> {
        ax::press_control(id, window_id, |cx, cy| self.click(cx, cy, 1, 1, &[]))
    }

    fn ax_fill(&self, id: &str, text: &str, enter: bool, window_id: Option<u32>) -> Result<String> {
        ax::fill_control(
            id,
            text,
            enter,
            window_id,
            |cx, cy| {
                self.click(cx, cy, 1, 1, &[])?;
                self.key("cmd+a", 1)?;
                self.paste_text(text, enter)
            },
            || self.key("enter", 1),
        )
    }

    fn ax_text(&self, window_id: Option<u32>, max_chars: usize) -> Result<Option<String>> {
        ax::read_ax_text(window_id, max_chars)
    }
}

/// Read current macOS TCC permission state without triggering any system prompts.
pub fn check_permissions() -> (bool, bool) {
    let sr = unsafe { CGPreflightScreenCaptureAccess() };
    let ax = unsafe { AXIsProcessTrusted() != 0 };
    (sr, ax)
}

/// Trigger native macOS TCC permission dialogs for whichever permissions are still missing.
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

/// Open the exact macOS System Settings -> Privacy & Security pane for missing permissions.
pub fn open_permission_settings(screen_recording_missing: bool, accessibility_missing: bool) {
    if accessibility_missing {
        let _ = Command::new("/usr/bin/open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    if screen_recording_missing {
        let _ = Command::new("/usr/bin/open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}
