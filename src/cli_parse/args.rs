//! Scalar CLI argument parsers (auth keys, points, regions, coord spaces, formats, durations).
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use crate::types::{CoordSpace, ImageFormatKind, Rect};

pub(crate) fn read_auth_key(file: Option<PathBuf>) -> Result<Option<String>> {
    if let Some(p) = file {
        let raw = if p.as_os_str() == "-" {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s
        } else {
            std::fs::read_to_string(&p)
                .with_context(|| format!("failed to read auth key file {}", p.display()))?
        };
        let k = raw.trim().to_string();
        ensure!(!k.is_empty(), "auth key file was empty");
        return Ok(Some(k));
    }
    Ok(std::env::var("WORLD_TS_AUTHKEY").ok().filter(|s| !s.trim().is_empty()))
}

pub(crate) fn parse_point(raw: &str) -> Result<(i32, i32)> {
    let nums: Vec<i32> = raw
        .split(',')
        .map(|s| s.trim().parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("expected point as x,y (got {raw:?})"))?;
    ensure!(nums.len() == 2, "expected 2 integers x,y");
    Ok((nums[0], nums[1]))
}

/// Parse --coord-space flag: "screen" | "image" | "WxH" (e.g. "1024x768").
pub(crate) fn parse_coord_space_flag(raw: &str) -> Result<(CoordSpace, Option<u32>, Option<u32>)> {
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "screen" | "logical" => Ok((CoordSpace::Screen, None, None)),
        "image" | "img" => Ok((CoordSpace::Image, None, None)),
        other => {
            if let Some((w, h)) = other.split_once('x') {
                let cw: u32 = w.trim().parse().with_context(|| format!("invalid coord-space width in {raw:?}"))?;
                let ch: u32 = h.trim().parse().with_context(|| format!("invalid coord-space height in {raw:?}"))?;
                ensure!(cw > 0 && ch > 0, "coord-space dimensions must be > 0");
                return Ok((CoordSpace::Image, Some(cw), Some(ch)));
            }
            bail!("invalid --coord-space {raw:?}; expected 'screen', 'image', or 'WxH' (e.g. '1024x768')")
        }
    }
}

pub(crate) fn parse_image_format(fmt: Option<&str>, out: Option<&PathBuf>) -> Result<ImageFormatKind> {
    if let Some(f) = fmt {
        return match f.trim().to_ascii_lowercase().as_str() {
            "jpeg" | "jpg" => Ok(ImageFormatKind::Jpeg),
            "png" => Ok(ImageFormatKind::Png),
            other => bail!("unsupported image format {other:?}; expected 'jpeg' or 'png'"),
        };
    }
    if let Some(p) = out {
        if p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            return Ok(ImageFormatKind::Png);
        }
    }
    Ok(ImageFormatKind::Jpeg)
}

pub(crate) fn parse_region(raw: &str) -> Result<Rect> {
    let nums: Vec<i32> = raw
        .split(',')
        .map(|s| s.trim().parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("expected region as x,y,w,h (got {raw:?})"))?;
    ensure!(nums.len() == 4, "expected 4 integers x,y,w,h");
    let r = Rect { x: nums[0], y: nums[1], w: nums[2], h: nums[3] };
    ensure!(r.is_valid(), "region width and height must be positive");
    Ok(r)
}

/// Parse a human-friendly duration string into `std::time::Duration`.
///
/// Supported forms:
/// - `500ms` (milliseconds)
/// - `30s` (seconds)
/// - `5m` (minutes)
/// - `1h` (hours)
/// - `0` (zero / infinite wait depending on caller)
/// - plain integer `30` (treated as seconds for backwards compatibility)
#[allow(dead_code)]
pub(crate) fn parse_duration(raw: &str) -> Result<Duration> {
    let s = raw.trim().to_ascii_lowercase();
    ensure!(!s.is_empty(), "empty duration");
    if s == "0" {
        return Ok(Duration::ZERO);
    }
    if let Some(v) = s.strip_suffix("ms") {
        let ms: u64 = v
            .trim()
            .parse()
            .with_context(|| format!("invalid millisecond duration {raw:?}"))?;
        return Ok(Duration::from_millis(ms));
    }
    if let Some(v) = s.strip_suffix('s') {
        let secs: u64 = v
            .trim()
            .parse()
            .with_context(|| format!("invalid second duration {raw:?}"))?;
        return Ok(Duration::from_secs(secs));
    }
    if let Some(v) = s.strip_suffix('m') {
        let mins: u64 = v
            .trim()
            .parse()
            .with_context(|| format!("invalid minute duration {raw:?}"))?;
        return Ok(Duration::from_secs(mins.saturating_mul(60)));
    }
    if let Some(v) = s.strip_suffix('h') {
        let hrs: u64 = v
            .trim()
            .parse()
            .with_context(|| format!("invalid hour duration {raw:?}"))?;
        return Ok(Duration::from_secs(hrs.saturating_mul(3_600)));
    }
    let secs: u64 = s
        .parse()
        .with_context(|| format!("invalid duration {raw:?}; expected e.g. 500ms, 30s, 5m, 1h, or 0"))?;
    Ok(Duration::from_secs(secs))
}

