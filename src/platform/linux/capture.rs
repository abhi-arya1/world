//! X11 screenshot capture (XGetImage + XFixes cursor) and luma sampling.

use super::X11State;
use crate::platform::{CapturedImage, LumaSample, draw_cursor_overlay};
use crate::types::{ImageFormatKind, Rect};
use anyhow::{Context, Result};
use image::{RgbImage, imageops::FilterType};
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};

const LUMA_STEP: u32 = 4;

impl X11State {
    pub(super) fn capture(&self, max_width: u32, quality: u8, format: ImageFormatKind, region: Option<Rect>, draw_cursor: bool) -> Result<CapturedImage> {
        let crop = region.map(|r| {
            let x = r.x.clamp(0, i32::from(self.width).saturating_sub(1));
            let y = r.y.clamp(0, i32::from(self.height).saturating_sub(1));
            Rect {
                x,
                y,
                w: r.w.clamp(1, i32::from(self.width) - x),
                h: r.h.clamp(1, i32::from(self.height) - y),
            }
        });
        let (rx, ry, rw, rh) = match crop {
            Some(r) => (r.x as i16, r.y as i16, r.w as u16, r.h as u16),
            None => (0, 0, self.width, self.height),
        };
        let reply = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, rx, ry, rw, rh, u32::MAX)?.reply()?;
        let data = reply.data;
        let logical_w = u32::from(rw);
        let logical_h = u32::from(rh);
        let pixels = (logical_w as usize) * (logical_h as usize);
        let bpp = (data.len() / pixels.max(1)).max(3);
        let mut rgb = Vec::with_capacity(pixels * 3);
        for px in data.chunks_exact(bpp).take(pixels) {
            rgb.push(px[2]);
            rgb.push(px[1]);
            rgb.push(px[0]);
        }
        rgb.resize(pixels * 3, 0);
        let mut img = RgbImage::from_raw(logical_w, logical_h, rgb).context("failed to assemble X11 RGB image")?;
        if max_width > 0 && img.width() > max_width {
            let new_h = ((u64::from(img.height()) * u64::from(max_width)) / u64::from(img.width())).max(1) as u32;
            img = image::imageops::resize(&img, max_width, new_h, FilterType::Triangle);
        }
        let scale_x = (logical_w as f32) / (img.width().max(1) as f32);
        let scale_y = (logical_h as f32) / (img.height().max(1) as f32);
        if draw_cursor {
            if let Some((px, py, _, _)) = self.pointer_pos() {
                draw_cursor_overlay(&mut img, (px, py), crop, scale_x, scale_y);
            }
        }
        let mut buf = Vec::with_capacity(64 * 1024);
        match format {
            ImageFormatKind::Jpeg => {
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality.clamp(30, 95))
                    .encode_image(&img)?;
            }
            ImageFormatKind::Png => {
                use image::ImageEncoder;
                image::codecs::png::PngEncoder::new(&mut buf)
                    .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgb8)?;
            }
        }
        Ok(CapturedImage {
            bytes: buf,
            width: img.width(),
            height: img.height(),
            scale_x,
            scale_y,
            format,
            region: crop,
        })
    }

    pub(super) fn sample_luma(&self) -> Result<Option<LumaSample>> {
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, self.width, self.height, u32::MAX)?
            .reply()?;
        let data = reply.data;
        let w = u32::from(self.width);
        let h = u32::from(self.height);
        let bpp = (data.len() / ((w as usize) * (h as usize)).max(1)).max(3);
        let sw = w.div_ceil(LUMA_STEP);
        let sh = h.div_ceil(LUMA_STEP);
        let mut luma = Vec::with_capacity((sw * sh) as usize);
        let mut y = 0u32;
        while y < h {
            let row = (y as usize) * (w as usize);
            let mut x = 0u32;
            while x < w {
                let idx = (row + x as usize) * bpp;
                if idx + 2 < data.len() {
                    let b = u32::from(data[idx]);
                    let g = u32::from(data[idx + 1]);
                    let r = u32::from(data[idx + 2]);
                    luma.push(((r * 77 + g * 150 + b * 29) >> 8) as u8);
                } else {
                    luma.push(0);
                }
                x += LUMA_STEP;
            }
            y += LUMA_STEP;
        }
        Ok(Some(LumaSample { width: sw, height: sh, luma }))
    }

}
