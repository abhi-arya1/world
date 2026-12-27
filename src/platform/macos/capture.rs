//! CoreGraphics screen capture: encoded JPEG/PNG, raw RGBA fast path, and luma diff sampling.

use super::ffi::{
    CGBitmapContextCreate, CGColorSpaceCreateDeviceGray, CGColorSpaceCreateDeviceRGB,
    CGContextDrawImage, CGContextSetInterpolationQuality, CGDirectDisplayID, CGDisplayBounds,
    CGDisplayCreateImage, CGDisplayCreateImageForRect, CGImageGetHeight, CGImageGetWidth,
    CGMainDisplayID, CGPoint, CGPreflightScreenCaptureAccess, CGRect, CGSize, CgColorSpace,
    CgContext, CgImage, K_CG_BITMAP_BYTE_ORDER_32_BIG, K_CG_IMAGE_ALPHA_NONE,
    K_CG_IMAGE_ALPHA_NONE_SKIP_LAST, K_CG_INTERPOLATION_LOW, K_CG_INTERPOLATION_MEDIUM, LUMA_STEP,
};
use super::input::read_pointer_info;
use crate::platform::{CapturedImage, LumaSample, draw_cursor_overlay};
use crate::types::{ImageFormatKind, Rect};
use anyhow::{Context, Result, ensure};
use image::RgbImage;

pub(super) fn display_dimensions() -> Result<(u16, u16)> {
    let b = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    ensure!(
        b.size.width.is_finite()
            && b.size.height.is_finite()
            && b.size.width >= 1.0
            && b.size.height >= 1.0,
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
    ensure!(
        !raw.is_null(),
        "CoreGraphics screen capture failed (check Screen Recording permission — run 'world setup')"
    );
    let img = CgImage(raw);
    let (pw, ph) = unsafe { (CGImageGetWidth(img.0), CGImageGetHeight(img.0)) };
    ensure!(pw > 0 && ph > 0, "CoreGraphics capture returned empty image");
    Ok(img)
}

pub(super) fn capture_image(
    max_width: u32,
    quality: u8,
    format: ImageFormatKind,
    region: Option<Rect>,
    draw_cursor: bool,
) -> Result<CapturedImage> {
    let display = unsafe { CGMainDisplayID() };
    capture_display_image(display, max_width, quality, format, region, draw_cursor)
}

pub(crate) fn capture_display_image(
    display: CGDirectDisplayID,
    max_width: u32,
    quality: u8,
    format: ImageFormatKind,
    region: Option<Rect>,
    draw_cursor: bool,
) -> Result<CapturedImage> {
    ensure!(
        unsafe { CGPreflightScreenCaptureAccess() },
        "Screen Recording permission required on macOS — run 'world setup' to grant it"
    );
    let b = unsafe { CGDisplayBounds(display) };
    ensure!(
        b.size.width.is_finite()
            && b.size.height.is_finite()
            && b.size.width >= 1.0
            && b.size.height >= 1.0,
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
    for px in rgbx.as_chunks::<4>().0 {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut img = RgbImage::from_raw(out_w, out_h, rgb).context("failed to build RGB image")?;
    let scale_x = (src_w as f32) / (out_w.max(1) as f32);
    let scale_y = (src_h as f32) / (out_h.max(1) as f32);
    if draw_cursor
        && let Some(p) = read_pointer_info() {
            let local_x = p.x - (b.origin.x.round() as i32);
            let local_y = p.y - (b.origin.y.round() as i32);
            draw_cursor_overlay(&mut img, (local_x, local_y), actual_crop, scale_x, scale_y);
        }
    let mut buf = Vec::with_capacity(64 * 1024);
    match format {
        ImageFormatKind::Jpeg => {
            let q = quality.clamp(30, 95);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q).encode_image(&img)?;
        }
        ImageFormatKind::Png => {
            use image::ImageEncoder;
            image::codecs::png::PngEncoder::new(&mut buf).write_image(
                img.as_raw(),
                out_w,
                out_h,
                image::ExtendedColorType::Rgb8,
            )?;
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
#[allow(dead_code)]
pub(crate) fn capture_display_rgba(
    display: CGDirectDisplayID,
    max_width: u32,
) -> Result<(u32, u32, Vec<u8>)> {
    ensure!(
        unsafe { CGPreflightScreenCaptureAccess() },
        "Screen Recording permission required on macOS — run 'world setup' to grant it"
    );
    let b = unsafe { CGDisplayBounds(display) };
    ensure!(
        b.size.width.is_finite()
            && b.size.height.is_finite()
            && b.size.width >= 1.0
            && b.size.height >= 1.0,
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
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    Ok((out_w, out_h, rgba))
}

pub(super) fn capture_luma() -> Result<Option<LumaSample>> {
    let display = unsafe { CGMainDisplayID() };
    capture_display_luma(display)
}

pub(crate) fn capture_display_luma(display: CGDirectDisplayID) -> Result<Option<LumaSample>> {
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        return Ok(None);
    }
    let b = unsafe { CGDisplayBounds(display) };
    if !b.size.width.is_finite()
        || !b.size.height.is_finite()
        || b.size.width < 1.0
        || b.size.height < 1.0
    {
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
