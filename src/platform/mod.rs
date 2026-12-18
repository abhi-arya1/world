//! Platform abstraction: native macOS (CoreGraphics/AX/AppKit) and Linux (X11/XTest/x11rb).
use crate::types::{ControlInfo, PointerInfo, Rect, WindowInfo};
use anyhow::Result;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub mod macos_hud;
#[cfg(target_os = "linux")]
mod linux;

/// Notify the platform's visual presence indicator (macOS menu bar + cursor halo) when an agent starts/stops acting.
pub fn set_agent_active(active: bool) {
    #[cfg(target_os = "macos")]
    macos_hud::set_active(active);
    #[cfg(not(target_os = "macos"))]
    let _ = active;
}

/// Run the server foreground loop on the platform's native main thread (AppKit loop on macOS, direct on Linux).
pub fn run_with_ui<F>(server_fn: F) -> Result<()>
where
    F: FnOnce() -> Result<()> + Send + 'static,
{
    #[cfg(target_os = "macos")]
    {
        macos_hud::run_server_with_appkit(server_fn)
    }
    #[cfg(not(target_os = "macos"))]
    {
        server_fn()
    }
}

#[derive(Debug, Clone)]
pub struct CapturedJpeg {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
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
pub use macos::Platform;

#[cfg(target_os = "linux")]
pub use linux::Platform;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("world currently supports macOS and Linux");

pub trait DesktopDriver: Send + Sync {
    fn status(&self) -> Result<PlatformStatus>;
    fn capture(&self, max_width: u32, quality: u8, region: Option<Rect>) -> Result<CapturedJpeg>;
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
    fn ax_controls(&self, query: Option<&str>, window_id: Option<u32>) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)>;
    fn ax_press(&self, id: &str, window_id: Option<u32>) -> Result<bool>;
}
