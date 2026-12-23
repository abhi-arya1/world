//! World Design System
//!
//! Built on the same macOS Rune craft principles as Anomaly's Deadbolt & Darkline:
//! - One overhead light source: top-lit 0.5pt gradient rims (`border_gradient`) so surfaces sit in one lit scene.
//! - Clear 3-tier dark/light elevation: deep window rail (`bg_deep`), elevated content panel (`bg_base`), lifted cards/capsules (`surface`).
//! - Concentric radii: `ROW_RADIUS = FRAME_RADIUS - PAD` (14pt frame, 6pt pad, 8pt rows).
//! - Quiet native Liquid Glass on floating panels (`SystemMaterial::Glass`), zero rectangular outlines, zero focus-ring noise.

use std::sync::OnceLock;

use rune::{Color, El, Icon, Pixels, Shadow, SystemMaterial, Transition, col, el, icon, oklch, row, text};

use crate::icons;
use crate::settings::{AppSettings, ThemePreset};

/// Calibrated palette for dark and light system appearances.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Deep window ground (sidebar / frame behind the raised content panel).
    pub bg_deep: Color,
    /// Primary content surface (raised slightly off bg_deep).
    pub canvas: Color,
    /// Elevated card / capsule fill.
    pub surface: Color,
    /// Translucent frost over native SystemMaterial::Glass.
    pub glass_frost: Color,
    /// Hover surface fill.
    pub hover: Color,
    /// Pressed / active row fill.
    pub press: Color,
    /// Top edge of overhead-lit 0.5pt rim.
    pub rim_top: Color,
    /// Bottom edge of overhead-lit 0.5pt rim.
    pub rim_bottom: Color,
    /// Subtle hairline divider.
    pub hairline: Color,
    /// Stronger active hairline.
    pub hairline_strong: Color,
    /// Primary ink.
    pub ink: Color,
    /// Secondary ink.
    pub ink_secondary: Color,
    /// Tertiary ink (placeholders, quiet hints).
    pub ink_tertiary: Color,
    /// Signal accent.
    pub accent: Color,
    /// Subtle accent wash.
    pub accent_wash: Color,
    /// Primary button fill & ink.
    pub primary_bg: Color,
    pub primary_hover: Color,
    pub primary_ink: Color,
    /// Status tones.
    pub live: Color,
    pub pending: Color,
    pub danger: Color,
}

impl Palette {
    pub fn for_settings(settings: &AppSettings, system_dark: bool) -> Self {
        let dark = settings.appearance.resolve_dark(system_dark);
        Self::themed(dark, settings.theme)
    }

    pub fn themed(dark: bool, theme: ThemePreset) -> Self {
        let mut p = Self::of(dark);
        let hue = theme.accent_hue();
        let chroma = theme.accent_chroma();
        p.accent = if dark {
            oklch(0.68, chroma, hue)
        } else {
            oklch(0.54, chroma, hue)
        };
        p.accent_wash = p.accent.alpha(if dark { 0.16 } else { 0.12 });
        if dark {
            match theme {
                ThemePreset::Obsidian => {}
                ThemePreset::Abyssal => {
                    p.bg_deep = Color::srgb(0x0c_11_18);
                    p.canvas = Color::srgb(0x10_17_22);
                    p.surface = Color::srgb(0x16_20_2f);
                    p.glass_frost = Color::srgb(0x12_1a_27).alpha(0.80);
                }
                ThemePreset::Amber => {
                    p.bg_deep = Color::srgb(0x13_11_0e);
                    p.canvas = Color::srgb(0x19_16_12);
                    p.surface = Color::srgb(0x22_1e_18);
                    p.glass_frost = Color::srgb(0x1b_17_12).alpha(0.80);
                }
                ThemePreset::Emerald => {
                    p.bg_deep = Color::srgb(0x0d_13_10);
                    p.canvas = Color::srgb(0x12_1a_16);
                    p.surface = Color::srgb(0x18_23_1d);
                    p.glass_frost = Color::srgb(0x13_1c_17).alpha(0.80);
                }
                ThemePreset::Dusk => {
                    p.bg_deep = Color::srgb(0x12_0e_17);
                    p.canvas = Color::srgb(0x18_13_20);
                    p.surface = Color::srgb(0x21_1a_2c);
                    p.glass_frost = Color::srgb(0x19_13_22).alpha(0.80);
                }
                ThemePreset::Paper => {
                    p.bg_deep = Color::srgb(0x14_14_15);
                    p.canvas = Color::srgb(0x1a_1a_1c);
                    p.surface = Color::srgb(0x23_23_26);
                    p.glass_frost = Color::srgb(0x1c_1c_1f).alpha(0.80);
                }
            }
        } else {
            match theme {
                ThemePreset::Obsidian => {}
                ThemePreset::Abyssal => {
                    p.bg_deep = Color::srgb(0xec_f1_f6);
                    p.canvas = Color::srgb(0xf6_f9_fc);
                    p.surface = Color::WHITE;
                }
                ThemePreset::Amber => {
                    p.bg_deep = Color::srgb(0xf4_f0_e8);
                    p.canvas = Color::srgb(0xfb_f8_f2);
                    p.surface = Color::WHITE;
                }
                ThemePreset::Emerald => {
                    p.bg_deep = Color::srgb(0xed_f3_ef);
                    p.canvas = Color::srgb(0xf7_fb_f8);
                    p.surface = Color::WHITE;
                }
                ThemePreset::Dusk => {
                    p.bg_deep = Color::srgb(0xf2_ee_f7);
                    p.canvas = Color::srgb(0xf9_f6_fc);
                    p.surface = Color::WHITE;
                }
                ThemePreset::Paper => {
                    p.bg_deep = Color::srgb(0xee_ee_f0);
                    p.canvas = Color::srgb(0xf8_f8_f9);
                    p.surface = Color::WHITE;
                }
            }
        }
        p
    }

    pub fn of(dark: bool) -> Self {
        if dark {
            Self {
                dark: true,
                bg_deep: Color::srgb(0x11_11_13),
                canvas: Color::srgb(0x16_16_18),
                surface: Color::srgb(0x1d_1d_20),
                glass_frost: Color::srgb(0x1b_1b_1e).alpha(0.76),
                hover: Color::WHITE.alpha(0.065),
                press: Color::WHITE.alpha(0.105),
                rim_top: Color::WHITE.alpha(0.14),
                rim_bottom: Color::WHITE.alpha(0.07),
                hairline: Color::WHITE.alpha(0.075),
                hairline_strong: Color::WHITE.alpha(0.16),
                ink: Color::WHITE.alpha(0.92),
                ink_secondary: Color::WHITE.alpha(0.56),
                ink_tertiary: Color::WHITE.alpha(0.34),
                accent: oklch(0.66, 0.16, 252.0),
                accent_wash: oklch(0.66, 0.16, 252.0).alpha(0.16),
                primary_bg: Color::WHITE.alpha(0.93),
                primary_hover: Color::WHITE,
                primary_ink: Color::srgb(0x12_12_14),
                live: oklch(0.72, 0.15, 152.0),
                pending: oklch(0.78, 0.14, 78.0),
                danger: oklch(0.65, 0.19, 25.0),
            }
        } else {
            Self {
                dark: false,
                bg_deep: Color::srgb(0xf2_f2_f4),
                canvas: Color::srgb(0xfa_fa_fb),
                surface: Color::WHITE,
                glass_frost: Color::WHITE.alpha(0.78),
                hover: Color::BLACK.alpha(0.05),
                press: Color::BLACK.alpha(0.085),
                rim_top: Color::BLACK.alpha(0.07),
                rim_bottom: Color::BLACK.alpha(0.12),
                hairline: Color::BLACK.alpha(0.075),
                hairline_strong: Color::BLACK.alpha(0.15),
                ink: Color::BLACK.alpha(0.88),
                ink_secondary: Color::BLACK.alpha(0.54),
                ink_tertiary: Color::BLACK.alpha(0.34),
                accent: oklch(0.55, 0.18, 254.0),
                accent_wash: oklch(0.55, 0.18, 254.0).alpha(0.12),
                primary_bg: Color::srgb(0x18_18_1b),
                primary_hover: Color::srgb(0x27_27_2a),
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
    pub const CONTROL: TextStyle = TextStyle::new(13.0, 520.0).tracking(-0.05).lh(18.0);
    pub const LABEL: TextStyle = TextStyle::new(12.0, 480.0).lh(16.0);
    pub const SECTION: TextStyle = TextStyle::new(10.5, 600.0).tracking(0.05).lh(14.0);
    pub const MONO: TextStyle = TextStyle::new(11.0, 480.0).mono().lh(15.0);
}

/// Concentric corner radii (Anomaly Vault profile: FRAME 14, PAD 6 -> ROW 8).
#[allow(dead_code)]
pub mod rad {
    pub const FRAME: f32 = 14.0;
    pub const CARD: f32 = 12.0;
    pub const PANEL: f32 = 10.0;
    pub const CONTROL: f32 = 8.0;
    pub const ROW: f32 = 8.0;
    pub const KEYCAP: f32 = 5.0;
    pub const PILL: f32 = 999.0;
}

/// Clean opacity-only transition (no scale wobble or morphing artifacts).
#[allow(dead_code)]
pub fn calm_transition() -> Transition {
    Transition::opacity()
}

/// Native floating Liquid Glass panel with overhead top-lit 0.5pt rim.
/// AppKit owns the continuous squircle clip and system shadow.
pub fn floating_panel(p: Palette, key: &'static str, radius: f32, content: El) -> El {
    let inner = el()
        .key("frost")
        .w_full()
        .h_full()
        .radius(radius)
        .continuous_corners()
        .clip_rounded(radius)
        .fill(p.glass_frost)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(content);

    el().key(key)
        .w_full()
        .h_full()
        .radius(radius)
        .continuous_corners()
        .system_material(SystemMaterial::Glass)
        .child(inner)
}

/// Content-height Liquid Glass floating panel (for `fit_content_height` windows like ⌘K).
pub fn floating_panel_auto(p: Palette, key: &'static str, radius: f32, content: El) -> El {
    let inner = el()
        .key("frost")
        .w_full()
        .radius(radius)
        .continuous_corners()
        .clip_rounded(radius)
        .fill(p.glass_frost)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(content);

    el().key(key)
        .w_full()
        .radius(radius)
        .continuous_corners()
        .system_material(SystemMaterial::Glass)
        .child(inner)
}

/// Elevated content panel sitting inside the deep window shell (Deadbolt / Darkline style).
pub fn raised_panel(p: Palette, key: &'static str, content: El) -> El {
    el().key(key)
        .w_full()
        .h_full()
        .radius(rad::PANEL)
        .continuous_corners()
        .clip_rounded(rad::PANEL)
        .fill(p.canvas)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .box_shadow(Shadow {
            y: 1.0,
            blur: 3.0,
            color: Color::BLACK.alpha(if p.dark { 0.35 } else { 0.06 }),
            ..Shadow::default()
        })
        .child(content)
}

/// Unified keyboard shortcut badge — combines modifier icons and key label
/// inside a single continuous capsule instead of fragmented separate boxes.
pub fn shortcut_badge(p: Palette, icons_list: &[&'static Icon], label: Option<&str>) -> El {
    let mut r = row()
        .h(20.0)
        .min_w(20.0)
        .px(6.0)
        .gap(3.0)
        .center()
        .radius(rad::KEYCAP)
        .continuous_corners()
        .fill(if p.dark {
            Color::WHITE.alpha(0.06)
        } else {
            Color::BLACK.alpha(0.045)
        })
        .border(0.5, p.hairline_strong);

    for ic in icons_list {
        r = r.child(icon(*ic, 10.5).color(p.ink_secondary));
    }
    if let Some(txt) = label {
        r = r.child(text(txt.to_string()).font(ty::MONO).color(p.ink_secondary));
    }
    r
}

/// Standardized 15px UI icon helper.
pub fn ui_icon(ic: &'static Icon, color: Color) -> El {
    icon(ic, 15.0).color(color)
}

/// Tactile circular send button with crisp vector arrow — shared across Home, ⌘K, and OS Inspector.
pub fn send_orb<S: 'static>(
    p: Palette,
    key: &'static str,
    active: bool,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let bg = if active { p.accent } else { p.surface };
    let fg = if active { Color::WHITE } else { p.ink_tertiary };
    el().key(key)
        .role("button")
        .label("Send")
        .size(30.0, 30.0)
        .radius(rad::PILL)
        .fill(bg)
        .hover(if active { p.accent.alpha(0.88) } else { p.hover })
        .press(if active { p.accent.alpha(0.76) } else { p.press })
        .center()
        .on_press(on_press)
        .child(icon(&icons::ARROW_UP, 15.0).color(fg))
}

/// Primary tactile button (high contrast, continuous corners).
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
        .h(28.0)
        .px(11.0)
        .center()
        .radius(rad::CONTROL)
        .continuous_corners()
        .fill(p.primary_bg)
        .hover(p.primary_hover)
        .press(p.primary_bg.alpha(0.84))
        .on_press(on_press)
        .child(text(label).font(ty::CONTROL).color(p.primary_ink))
}

/// Quiet secondary button.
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
        .h(28.0)
        .px(10.0)
        .center()
        .radius(rad::CONTROL)
        .continuous_corners()
        .fill(p.surface)
        .hover(p.hover)
        .press(p.press)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .on_press(on_press)
        .child(text(label).font(ty::CONTROL).color(p.ink))
}

/// Crisp, anti-aliased orbital mark rendered once into RGBA pixels and cached.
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

            let lx = dx * ca - dy * sa;
            let ly = dx * sa + dy * ca;
            let ell = ((lx / ra).powi(2) + (ly / rb).powi(2)).sqrt();
            let ring_dist = (ell - 1.0).abs() * ((ra + rb) * 0.5);
            let ring_w = dim as f32 * 0.024;
            let ring_a = ((ring_w - ring_dist) / 1.4).clamp(0.0, 1.0);
            let ring_front = ly > 0.0;

            let orb_a = ((orb_r - dist) / 1.2 + 0.5).clamp(0.0, 1.0);
            let sat_d = ((x as f32 - sx).powi(2) + (y as f32 - sy).powi(2)).sqrt();
            let sat_a_cov = ((dim as f32 * 0.044 - sat_d) / 1.1 + 0.5).clamp(0.0, 1.0);

            let (mut r, mut g, mut b, mut a) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            let mut blend = |sr: f32, sg: f32, sb: f32, sa: f32| {
                if sa <= 0.0 {
                    return;
                }
                let out_a = sa + a * (1.0 - sa);
                if out_a > 0.0 {
                    r = (sr * sa + r * a * (1.0 - sa)) / out_a;
                    g = (sg * sa + g * a * (1.0 - sa)) / out_a;
                    b = (sb * sa + b * a * (1.0 - sa)) / out_a;
                    a = out_a;
                }
            };

            let ring_col = if dark {
                (235.0, 240.0, 250.0)
            } else {
                (30.0, 34.0, 44.0)
            };

            if ring_a > 0.0 && !ring_front {
                blend(ring_col.0, ring_col.1, ring_col.2, ring_a * 0.38);
            }
            if orb_a > 0.0 {
                let gx = (dx / orb_r + 0.35).clamp(-1.0, 1.0);
                let gy = (dy / orb_r + 0.35).clamp(-1.0, 1.0);
                let spec = (1.0 - (gx * gx + gy * gy).sqrt()).clamp(0.0, 1.0);
                let or = 64.0 + spec * 76.0;
                let og = 136.0 + spec * 78.0;
                let ob = 248.0 + spec * 7.0;
                blend(or, og, ob, orb_a);
            }
            if ring_a > 0.0 && ring_front {
                blend(ring_col.0, ring_col.1, ring_col.2, ring_a * 0.90);
            }
            if sat_a_cov > 0.0 {
                let sc = if dark {
                    (255.0, 255.0, 255.0)
                } else {
                    (24.0, 26.0, 32.0)
                };
                blend(sc.0, sc.1, sc.2, sat_a_cov);
            }

            let idx = ((y * dim + x) * 4) as usize;
            rgba[idx] = r.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    Pixels::from_rgba(dim, dim, rgba)
}

/// Centered stage wrapper with generous breathing room.
pub fn centered_stage(p: Palette, key: &'static str) -> El {
    col()
        .key(key)
        .w_full()
        .h_full()
        .fill(p.canvas)
        .center()
}
