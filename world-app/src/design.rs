//! World Design System
//!
//! Inspired by Braun industrial clarity, early Apple materiality, and Rex's quiet craft:
//! - Every surface obeys one sRGB/OKLCH calibrated palette.
//! - Native Liquid Glass / Popover system materials with calibrated frost & hairline borders.
//! - Continuous squircle corners, two-layer Core Animation contact + ambient shadows.
//! - Tight typography scale with optical tracking, one spacing grid, zero visual clutter.

use std::sync::OnceLock;

use rune::{
    Color, El, Pixels, Shadow, SystemMaterial, Transition, col, el, oklch, row, text,
};

/// Calibrated palette for light and dark system appearances.
/// Authored in OKLCH so luminance steps and contrast ratios stay perceptually uniform.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Primary canvas background (deep obsidian in dark, warm alabaster in light).
    pub canvas: Color,
    /// Subtle elevated card / row fill.
    pub surface: Color,
    /// Translucent frost over native SystemMaterial::Glass.
    pub glass_frost: Color,
    /// Hover surface fill.
    pub hover: Color,
    /// Pressed surface fill.
    pub press: Color,
    /// Hairline border (1px optical luminance edge).
    pub hairline: Color,
    /// Subtle focus / active border.
    pub hairline_strong: Color,
    /// Primary ink.
    pub ink: Color,
    /// Secondary ink (supporting labels, muted descriptions).
    pub ink_secondary: Color,
    /// Tertiary ink (placeholders, quiet hints).
    pub ink_tertiary: Color,
    /// Braun/Apple signature accent (calibrated cobalt in dark, deep signal blue in light).
    pub accent: Color,
    /// Subtle accent wash for selection states.
    pub accent_wash: Color,
    /// Tactile primary button fill & ink.
    pub primary_bg: Color,
    pub primary_hover: Color,
    pub primary_ink: Color,
    /// Quiet status dot (live green / warm amber).
    pub live: Color,
    pub pending: Color,
    pub danger: Color,
}

impl Palette {
    pub fn of(dark: bool) -> Self {
        if dark {
            Self {
                dark: true,
                canvas: oklch(0.145, 0.004, 260.0),
                surface: Color::WHITE.alpha(0.045),
                glass_frost: oklch(0.165, 0.004, 260.0).alpha(0.68),
                hover: Color::WHITE.alpha(0.075),
                press: Color::WHITE.alpha(0.11),
                hairline: Color::WHITE.alpha(0.095),
                hairline_strong: Color::WHITE.alpha(0.18),
                ink: Color::WHITE.alpha(0.92),
                ink_secondary: Color::WHITE.alpha(0.54),
                ink_tertiary: Color::WHITE.alpha(0.32),
                accent: oklch(0.66, 0.16, 252.0),
                accent_wash: oklch(0.66, 0.16, 252.0).alpha(0.16),
                primary_bg: Color::WHITE.alpha(0.93),
                primary_hover: Color::WHITE,
                primary_ink: oklch(0.14, 0.004, 260.0),
                live: oklch(0.72, 0.15, 152.0),
                pending: oklch(0.78, 0.14, 78.0),
                danger: oklch(0.65, 0.19, 25.0),
            }
        } else {
            Self {
                dark: false,
                canvas: oklch(0.978, 0.002, 260.0),
                surface: Color::BLACK.alpha(0.035),
                glass_frost: Color::WHITE.alpha(0.72),
                hover: Color::BLACK.alpha(0.06),
                press: Color::BLACK.alpha(0.095),
                hairline: Color::BLACK.alpha(0.08),
                hairline_strong: Color::BLACK.alpha(0.16),
                ink: Color::BLACK.alpha(0.88),
                ink_secondary: Color::BLACK.alpha(0.52),
                ink_tertiary: Color::BLACK.alpha(0.32),
                accent: oklch(0.55, 0.18, 254.0),
                accent_wash: oklch(0.55, 0.18, 254.0).alpha(0.12),
                primary_bg: oklch(0.17, 0.004, 260.0),
                primary_hover: oklch(0.24, 0.004, 260.0),
                primary_ink: Color::WHITE.alpha(0.96),
                live: oklch(0.60, 0.16, 152.0),
                pending: oklch(0.66, 0.15, 74.0),
                danger: oklch(0.56, 0.20, 25.0),
            }
        }
    }
}

/// Unified typography scale with intentional optical tracking.
#[allow(dead_code)]
pub mod ty {
    use rune::TextStyle;

    pub const DISPLAY: TextStyle = TextStyle::new(22.0, 560.0).tracking(-0.35).lh(28.0);
    pub const TITLE: TextStyle = TextStyle::new(15.5, 560.0).tracking(-0.15).lh(21.0);
    pub const BODY: TextStyle = TextStyle::new(13.5, 430.0).tracking(-0.05).lh(19.5);
    pub const INPUT: TextStyle = TextStyle::new(14.5, 440.0).tracking(-0.05).lh(20.0);
    pub const CONTROL: TextStyle = TextStyle::new(13.0, 540.0).tracking(-0.05).lh(18.0);
    pub const LABEL: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
    pub const MONO: TextStyle = TextStyle::new(11.5, 460.0).mono().lh(15.0);
}

/// Continuous corner radii.
pub mod rad {
    pub const CARD: f32 = 16.0;
    pub const CONTROL: f32 = 10.0;
    pub const ROW: f32 = 9.0;
    pub const PILL: f32 = 999.0;
}

/// Calm, crisp presence transition (opacity + subtle scale).
pub fn calm_transition() -> Transition {
    Transition::opacity().combined(Transition::scale(0.975))
}

/// Two-layer Core Animation shadow (tight contact + soft ambient) for floating panels.
pub fn floating_panel(p: Palette, key: &'static str, radius: f32, content: El) -> El {
    let black = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    let contact_a = if p.dark { 0.42 } else { 0.14 };
    let ambient_a = if p.dark { 0.48 } else { 0.18 };

    let inner = el()
        .key("frost")
        .w_full()
        .h_full()
        .radius(radius)
        .continuous_corners()
        .clip_rounded(radius)
        .fill(p.glass_frost)
        .border(1.0, p.hairline)
        .child(content);

    el().key(key)
        .w_full()
        .h_full()
        .radius(radius)
        .continuous_corners()
        .box_shadow(Shadow::core_animation(0.0, 1.0, 3.0, black.alpha(contact_a)))
        .box_shadow(Shadow::core_animation(0.0, 14.0, 36.0, black.alpha(ambient_a)))
        .system_material(SystemMaterial::Glass)
        .child(inner)
}

/// Primary tactile button (high contrast, continuous corners, smooth hover/press).
pub fn primary_button<S: 'static>(
    p: Palette,
    key: &'static str,
    label: &'static str,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(38.0)
        .px(20.0)
        .center()
        .radius(rad::CONTROL)
        .continuous_corners()
        .fill(p.primary_bg)
        .hover(p.primary_hover)
        .press(p.primary_bg.alpha(0.84))
        .on_press(on_press)
        .child(text(label).font(ty::CONTROL).color(p.primary_ink))
}

/// Quiet secondary button (hairline surface, understated).
pub fn quiet_button<S: 'static>(
    p: Palette,
    key: &'static str,
    label: &'static str,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(34.0)
        .px(14.0)
        .center()
        .radius(rad::CONTROL)
        .continuous_corners()
        .fill(p.surface)
        .hover(p.hover)
        .press(p.press)
        .border(1.0, p.hairline)
        .on_press(on_press)
        .child(text(label).font(ty::CONTROL).color(p.ink))
}

/// Crisp, anti-aliased orbital mark rendered once into RGBA pixels and cached.
/// Used as the calm centerpiece on Setup and Home.
pub fn orbital_mark(size: f32, dark: bool) -> El {
    static DARK_MARK: OnceLock<Pixels> = OnceLock::new();
    static LIGHT_MARK: OnceLock<Pixels> = OnceLock::new();

    let pixels = if dark {
        DARK_MARK.get_or_init(|| render_orbital_pixels(128, true))
    } else {
        LIGHT_MARK.get_or_init(|| render_orbital_pixels(128, false))
    };

    el().size(size, size).pixels(pixels)
}

fn render_orbital_pixels(dim: u32, dark: bool) -> Pixels {
    let c = (dim as f32 - 1.0) * 0.5;
    let ang = -25.0_f32.to_radians();
    let (ca, sa) = (ang.cos(), ang.sin());
    let ra = dim as f32 * 0.41;
    let rb = dim as f32 * 0.145;
    let orb_r = dim as f32 * 0.21;

    let sat_a = 28.0_f32.to_radians();
    let (sxl, syl) = (ra * sat_a.cos(), rb * sat_a.sin());
    let sx = c + sxl * ca + syl * sa;
    let sy = c - sxl * sa + syl * ca;

    let mut rgba = vec![0u8; (dim * dim * 4) as usize];
    for y in 0..dim {
        for x in 0..dim {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let dist = (dx * dx + dy * dy).sqrt();

            // Soft outer halo behind the orb
            let halo = (-(dist / (orb_r * 1.85)).powi(2)).exp() * if dark { 0.28 } else { 0.14 };

            // Orb sphere with gentle top-left specular shading
            let orb_mask = (orb_r - dist + 0.75).clamp(0.0, 1.0);
            let light_dx = (dx + orb_r * 0.34) / orb_r;
            let light_dy = (dy + orb_r * 0.36) / orb_r;
            let spec = (1.0 - (light_dx * light_dx + light_dy * light_dy).sqrt()).clamp(0.0, 1.0);
            let orb_r_c = 52.0 + spec * 96.0;
            let orb_g_c = 128.0 + spec * 88.0;
            let orb_b_c = 248.0 + spec * 7.0;

            // Tilted orbital ring
            let rx = dx * ca - dy * sa;
            let ry = dx * sa + dy * ca;
            let ex = rx / ra;
            let ey = ry / rb;
            let ed = (ex * ex + ey * ey).sqrt();
            let grad = ((ex / ra).powi(2) + (ey / rb).powi(2)).sqrt() + 1e-6;
            let d_ring = (ed - 1.0).abs() / grad;
            let ring_w = (dim as f32 * 0.022).max(1.8);
            let mut ring_a = (ring_w - d_ring).clamp(0.0, 1.0);

            // Back half of ring passes behind the orb
            let ring_in_front = ry >= 0.0;
            if !ring_in_front && dist < orb_r - 0.5 {
                ring_a = 0.0;
            }

            // Satellite node
            let sd = ((x as f32 - sx).powi(2) + (y as f32 - sy).powi(2)).sqrt();
            let sat_r = (dim as f32 * 0.048).max(3.5);
            let sat_a_mask = (sat_r - sd).clamp(0.0, 1.0);

            // Composite: halo -> back ring -> orb -> front ring -> satellite
            let mut r = 74.0 * halo;
            let mut g = 148.0 * halo;
            let mut b = 255.0 * halo;
            let mut a = halo;

            let blend = |r: &mut f32, g: &mut f32, b: &mut f32, a: &mut f32, sr: f32, sg: f32, sb: f32, sa: f32| {
                if sa <= 0.0 {
                    return;
                }
                let out_a = sa + *a * (1.0 - sa);
                if out_a > 1e-5 {
                    *r = (sr * sa + *r * *a * (1.0 - sa)) / out_a;
                    *g = (sg * sa + *g * *a * (1.0 - sa)) / out_a;
                    *b = (sb * sa + *b * *a * (1.0 - sa)) / out_a;
                }
                *a = out_a;
            };

            let (rr, rg, rb_c) = if dark { (225.0, 236.0, 255.0) } else { (40.0, 92.0, 196.0) };
            if !ring_in_front {
                blend(&mut r, &mut g, &mut b, &mut a, rr, rg, rb_c, ring_a * 0.65);
            }
            blend(&mut r, &mut g, &mut b, &mut a, orb_r_c, orb_g_c, orb_b_c, orb_mask);
            if ring_in_front {
                blend(&mut r, &mut g, &mut b, &mut a, rr, rg, rb_c, ring_a * 0.92);
            }
            let (sr, sg, sb) = if dark { (255.0, 255.0, 255.0) } else { (32.0, 108.0, 245.0) };
            blend(&mut r, &mut g, &mut b, &mut a, sr, sg, sb, sat_a_mask);

            let idx = ((y * dim + x) * 4) as usize;
            rgba[idx] = r.clamp(0.0, 255.0).round() as u8;
            rgba[idx + 1] = g.clamp(0.0, 255.0).round() as u8;
            rgba[idx + 2] = b.clamp(0.0, 255.0).round() as u8;
            rgba[idx + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    Pixels::from_rgba(dim, dim, rgba)
}

/// Quiet empty-state container helper (centered column with generous breathing room).
pub fn centered_stage(p: Palette, key: &'static str) -> El {
    col()
        .key(key)
        .w_full()
        .h_full()
        .fill(p.canvas)
        .center()
}
