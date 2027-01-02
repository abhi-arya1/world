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
mod permissions;
mod virtual_display;
mod windows;

pub(crate) use capture::{capture_display_image, capture_display_luma};
pub(crate) use launch::{
    close_real_chrome_window, open_background_on_rect, open_real_chrome_window_on_rect,
};
pub use permissions::{
    WORLD_BUNDLE_ID, check_permissions, current_tcc_identity, find_legacy_world_apps,
    find_world_app_bundle, open_privacy_pane, preferred_daemon_executable,
    prompt_missing_permissions, reset_legacy_tcc_entries, reveal_in_finder,
};
pub(crate) use virtual_display::{
    click_global, click_in_window_background, drag_global, key_hold_to_pid, key_to_pid,
    move_cursor_global, scroll_global, scroll_in_window_background, type_text_to_pid,
};

use super::{CapturedImage, DesktopDriver, LumaSample, PlatformStatus};
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::{Result, ensure};
use std::process::Command;

pub struct Platform;

impl Platform {
    pub fn connect(_display: Option<&str>) -> Result<Self> {
        Ok(Self)
    }
}

impl DesktopDriver for Platform {
    fn status(&self) -> Result<PlatformStatus> {
        let perms = permissions::check_permissions();
        Ok(PlatformStatus {
            platform: "macos",
            screen: capture::display_dimensions()?,
            screen_recording: perms.screen_recording,
            accessibility: perms.accessibility,
            full_disk_access: Some(perms.full_disk_access),
            tcc_identity: permissions::current_tcc_identity(),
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


