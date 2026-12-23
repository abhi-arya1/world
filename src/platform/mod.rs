//! Platform abstraction: native macOS (CoreGraphics/AX/AppKit) and Linux (X11/XTest/x11rb).
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::Result;

pub mod cdp;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{capture_display_image, click_global, move_cursor_global, move_focused_window_to_rect, scroll_global};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_atspi;

#[derive(Debug, Clone)]
pub struct CapturedImage {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub format: ImageFormatKind,
    pub region: Option<Rect>,
}

#[derive(Debug, Clone)]
pub struct LumaSample {
    pub width: u32,
    pub height: u32,
    pub luma: Vec<u8>,
}

impl LumaSample {
    /// Mean absolute pixel difference in [0.0, 255.0].
    pub fn diff(&self, other: &LumaSample) -> f32 {
        if self.width != other.width || self.height != other.height || self.luma.is_empty() {
            return 255.0;
        }
        let sum: u64 = self
            .luma
            .iter()
            .zip(other.luma.iter())
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        (sum as f32) / (self.luma.len() as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luma_diff_exact_and_mismatch() {
        let a = LumaSample { width: 2, height: 2, luma: vec![10, 20, 30, 40] };
        let b = LumaSample { width: 2, height: 2, luma: vec![10, 20, 30, 40] };
        let c = LumaSample { width: 2, height: 2, luma: vec![20, 30, 40, 50] };
        let d = LumaSample { width: 1, height: 1, luma: vec![10] };
        assert_eq!(a.diff(&b), 0.0);
        assert!((a.diff(&c) - 10.0).abs() < 1e-4);
        assert_eq!(a.diff(&d), 255.0);
    }
}

#[derive(Debug, Clone)]
pub struct PlatformStatus {
    pub platform: &'static str,
    pub screen: (u16, u16),
    pub screen_recording: bool,
    pub accessibility: bool,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PermissionPromptReport {
    pub screen_recording_granted: bool,
    pub accessibility_granted: bool,
    pub prompted_screen_recording: bool,
    pub prompted_accessibility: bool,
}

#[cfg(target_os = "macos")]
pub use macos::{Platform, prompt_missing_permissions};

#[cfg(target_os = "linux")]
pub use linux::Platform;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("world currently supports macOS and Linux");

/// Draw a crisp, high-contrast crosshair + ring at the current pointer location on a captured RGB image.
pub fn draw_cursor_overlay(
    img: &mut image::RgbImage,
    pointer_xy: (i32, i32),
    region: Option<Rect>,
    scale_x: f32,
    scale_y: f32,
) {
    let (ox, oy) = match region {
        Some(r) => (r.x, r.y),
        None => (0, 0),
    };
    let fx = (pointer_xy.0 - ox) as f32 / scale_x.max(1e-4);
    let fy = (pointer_xy.1 - oy) as f32 / scale_y.max(1e-4);
    let cx = fx.round() as i32;
    let cy = fy.round() as i32;
    let w = img.width() as i32;
    let h = img.height() as i32;
    if cx < -12 || cy < -12 || cx >= w + 12 || cy >= h + 12 {
        return;
    }
    let put = |im: &mut image::RgbImage, x: i32, y: i32, rgb: [u8; 3]| {
        if x >= 0 && y >= 0 && x < w && y < h {
            im.put_pixel(x as u32, y as u32, image::Rgb(rgb));
        }
    };
    let red = [239u8, 68, 68];
    let white = [255u8, 255, 255];
    let dark = [20u8, 20, 20];

    // Outer contrast halo + red ring (radius ~7px)
    for dy in -9..=9i32 {
        for dx in -9..=9i32 {
            let d2 = dx * dx + dy * dy;
            if (58..=81).contains(&d2) {
                put(img, cx + dx, cy + dy, white);
            } else if (36..=57).contains(&d2) {
                put(img, cx + dx, cy + dy, red);
            } else if (25..=35).contains(&d2) {
                put(img, cx + dx, cy + dy, dark);
            }
        }
    }
    // Crosshair arms outside the ring
    for d in 9..=13i32 {
        for (px, py) in [(cx + d, cy), (cx - d, cy), (cx, cy + d), (cx, cy - d)] {
            put(img, px, py, red);
            put(img, px, py - 1, white);
            put(img, px, py + 1, white);
        }
    }
    // Center dot (3x3 white outline, 1x1 red core)
    for dy in -1..=1i32 {
        for dx in -1..=1i32 {
            put(img, cx + dx, cy + dy, if dx == 0 && dy == 0 { red } else { white });
        }
    }
}

pub trait DesktopDriver: Send + Sync {
    fn status(&self) -> Result<PlatformStatus>;
    fn capture(
        &self,
        max_width: u32,
        quality: u8,
        format: ImageFormatKind,
        region: Option<Rect>,
        draw_cursor: bool,
    ) -> Result<CapturedImage>;
    fn sample_luma(&self) -> Result<Option<LumaSample>>;
    fn windows(&self) -> Result<(Option<WindowInfo>, Vec<WindowInfo>)>;
    fn pointer(&self) -> Option<PointerInfo>;
    fn focus(&self, id: Option<u32>, query: Option<&str>) -> Result<Option<WindowInfo>>;
    fn open(&self, target: &str) -> Result<String>;
    fn click(&self, x: i32, y: i32, button: u8, clicks: u8, modifiers: &[String]) -> Result<()>;
    fn move_cursor(&self, x: i32, y: i32, instant: bool) -> Result<()>;
    fn drag(&self, x1: i32, y1: i32, x2: i32, y2: i32, button: u8, ms: u32, modifiers: &[String]) -> Result<()>;
    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, modifiers: &[String]) -> Result<()>;
    fn key(&self, combo: &str, count: u8) -> Result<()>;
    fn key_hold(&self, key: &str, ms: u64) -> Result<()>;
    fn type_text(&self, text: &str, enter: bool) -> Result<()>;
    fn paste_text(&self, text: &str, enter: bool) -> Result<()>;
    fn clipboard_get(&self) -> Result<String>;
    fn clipboard_set(&self, text: &str) -> Result<()>;
    fn ax_controls(&self, query: Option<&str>, window_id: Option<u32>) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)>;
    fn ax_press(&self, id: &str, window_id: Option<u32>) -> Result<bool>;
    fn ax_fill(&self, id: &str, text: &str, enter: bool, window_id: Option<u32>) -> Result<String>;
    fn ax_text(&self, window_id: Option<u32>, max_chars: usize) -> Result<Option<String>>;
}
