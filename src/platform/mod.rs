//! Platform abstraction: native macOS (CoreGraphics/AX/AppKit) and Linux (X11/XTest/x11rb).
use crate::types::{ControlInfo, ImageFormatKind, PointerInfo, Rect, WindowInfo};
use anyhow::Result;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{
    capture_display_image, capture_display_luma, click_global, click_in_window_background,
    close_real_chrome_window, drag_global, key_hold_to_pid, key_to_pid, move_cursor_global,
    open_background_on_rect, open_real_chrome_window_on_rect, scroll_global, scroll_in_window_background,
    type_text_to_pid,
};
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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TccIdentity {
    pub responsible_pid: u32,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    pub display_name: String,
    pub is_world_bundle: bool,
}

#[derive(Debug, Clone)]
pub struct PlatformStatus {
    pub platform: &'static str,
    pub screen: (u16, u16),
    pub screen_recording: bool,
    pub accessibility: bool,
    pub full_disk_access: Option<bool>,
    pub tcc_identity: Option<TccIdentity>,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PermissionPromptReport {
    pub screen_recording_granted: bool,
    pub accessibility_granted: bool,
    pub full_disk_access_granted: bool,
    pub prompted_screen_recording: bool,
    pub prompted_accessibility: bool,
}

#[cfg(target_os = "macos")]
pub use macos::{
    Platform, WORLD_BUNDLE_ID, check_permissions, current_tcc_identity, find_legacy_world_apps,
    find_world_app_bundle, open_privacy_pane, preferred_daemon_executable,
    prompt_missing_permissions, reset_legacy_tcc_entries, reveal_in_finder,
};

#[cfg(target_os = "linux")]
pub use linux::Platform;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("world currently supports macOS and Linux");

/// Draw a sleek, anti-aliased agent pointer at the current pointer location on a captured RGB image.
///
/// Renders a soft ambient glow/fog halo, subtle drop shadow, crisp white rim, and an angled
/// rounded pointer arrow (tip pinned to the exact click hotspot) — inspired by modern software
/// agent cursors instead of a crude target crosshair.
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
    let tip_x = (pointer_xy.0 - ox) as f32 / scale_x.max(1e-4);
    let tip_y = (pointer_xy.1 - oy) as f32 / scale_y.max(1e-4);
    let w = img.width() as i32;
    let h = img.height() as i32;
    if tip_x < -36.0 || tip_y < -36.0 || tip_x >= (w as f32) + 36.0 || tip_y >= (h as f32) + 36.0 {
        return;
    }

    // Signed distance to a closed 2D polygon (negative inside, positive outside).
    // Arrow vertices in local coordinates with tip at (0, 0), classic angled macOS/Codex silhouette.
    const VERTS: [(f32, f32); 4] = [
        (0.0, 0.0),      // hotspot tip
        (3.6, 17.6),     // bottom-left tail
        (7.8, 12.1),     // inner notch
        (14.8, 11.4),    // right wing
    ];

    fn sd_poly(px: f32, py: f32, verts: &[(f32, f32)]) -> f32 {
        let mut min_d2 = f32::MAX;
        let mut inside = false;
        let n = verts.len();
        let mut j = n - 1;
        for i in 0..n {
            let (ax, ay) = verts[i];
            let (bx, by) = verts[j];
            let ex = bx - ax;
            let ey = by - ay;
            let wx = px - ax;
            let wy = py - ay;
            let denom = ex * ex + ey * ey;
            let t = if denom > 1e-6 { ((wx * ex + wy * ey) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let cx = wx - ex * t;
            let cy = wy - ey * t;
            let d2 = cx * cx + cy * cy;
            if d2 < min_d2 {
                min_d2 = d2;
            }
            let cond = (ay > py) != (by > py);
            if cond {
                let x_int = ax + (py - ay) * (bx - ax) / (by - ay);
                if px < x_int {
                    inside = !inside;
                }
            }
            j = i;
        }
        let d = min_d2.sqrt();
        if inside { -d } else { d }
    }

    #[inline]
    fn blend(dst: &mut [u8; 3], src: [f32; 3], alpha: f32) {
        if alpha <= 0.001 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        for c in 0..3 {
            dst[c] = (dst[c] as f32 * inv + src[c] * a).round().clamp(0.0, 255.0) as u8;
        }
    }

    #[inline]
    fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
        let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    // Visual center of the arrow for the soft ambient fog halo.
    let halo_cx = tip_x + 5.8;
    let halo_cy = tip_y + 8.4;
    let halo_r = 26.0_f32;

    let min_x = ((tip_x - 24.0).floor() as i32).max(0);
    let max_x = ((tip_x + 34.0).ceil() as i32).min(w - 1);
    let min_y = ((tip_y - 24.0).floor() as i32).max(0);
    let max_y = ((tip_y + 38.0).ceil() as i32).min(h - 1);

    // Subtle corner rounding keeps the pointer feeling friendly and modern.
    let corner_round = 1.15_f32;

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let lx = px - tip_x;
            let ly = py - tip_y;

            let p = img.get_pixel_mut(x as u32, y as u32);
            let mut rgb = p.0;

            // 1) Soft ambient World-blue fog halo (gives the "live agent presence" feel)
            let hdx = px - halo_cx;
            let hdy = py - halo_cy;
            let hr = (hdx * hdx + hdy * hdy).sqrt();
            if hr < halo_r {
                let falloff = 1.0 - smoothstep(0.0, halo_r, hr);
                let glow_a = falloff * falloff * 0.22;
                blend(&mut rgb, [82.0, 148.0, 255.0], glow_a);
            }

            // 2) Soft drop shadow offset slightly down-right
            let d_shadow = sd_poly(lx - 1.2, ly - 2.0, &VERTS) - corner_round;
            if d_shadow < 5.5 {
                let sh_a = (1.0 - smoothstep(-0.5, 5.5, d_shadow)) * 0.34;
                blend(&mut rgb, [8.0, 12.0, 20.0], sh_a);
            }

            // 3) Crisp outer white rim (1.5px stroke outside the body)
            let d = sd_poly(lx, ly, &VERTS) - corner_round;
            if d < 2.4 {
                let rim_a = 1.0 - smoothstep(1.1, 2.2, d);
                blend(&mut rgb, [255.0, 255.0, 255.0], rim_a * 0.96);
            }

            // 4) Pointer body: subtle top-to-bottom World-blue / iridescent gradient
            if d < 0.8 {
                let body_a = 1.0 - smoothstep(-0.65, 0.55, d);
                let grad = ((ly / 18.0) * 0.75 + (lx / 16.0) * 0.25).clamp(0.0, 1.0);
                // Top: bright sky-indigo -> bottom: deeper electric World blue
                let r = 98.0 * (1.0 - grad) + 46.0 * grad;
                let g = 164.0 * (1.0 - grad) + 108.0 * grad;
                let b = 255.0 * (1.0 - grad) + 242.0 * grad;
                blend(&mut rgb, [r, g, b], body_a);

                // Subtle specular sheen along the upper-left edge
                if d > -2.4 && lx < 7.0 && ly < 11.0 {
                    let sheen = (1.0 - smoothstep(-2.4, -0.4, d)) * 0.18;
                    blend(&mut rgb, [255.0, 255.0, 255.0], sheen * body_a);
                }
            }

            p.0 = rgb;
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
    #[allow(clippy::too_many_arguments)]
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
