use std::io::Read;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use crate::types::{
    AxMode, CoordSpace, ImageFormatKind, PointerInfo, Rect, RunRequest, RunResponse, Step,
    WindowInfo,
};
use crate::{config, ui};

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

/// Parse compact `-s/--step` shorthand into a wire `Step` for ultra-low-token CLI batching.
///
/// Supported forms:
/// - `click X Y [right|middle|double|triple|xN]`
/// - `move X Y [instant]`
/// - `drag X1 Y1 X2 Y2 [MS] [xN]`
/// - `scroll X Y DY [DX]`
/// - `key COMBO [xN]`
/// - `key_hold KEY MS`
/// - `type TEXT` / `type_enter TEXT`
/// - `paste TEXT` / `paste_enter TEXT`
/// - `open TARGET`
/// - `focus ID_OR_QUERY`
/// - `press ID_OR_QUERY`
/// - `expect WINDOW`
/// - `sleep MS`
/// - `settle [MAX_MS]`
/// - `wait WINDOW [TIMEOUT_MS]` / `wait_ax QUERY [TIMEOUT_MS]`
pub(crate) fn parse_step_dsl(raw: &str) -> Result<Step> {
    let s = raw.trim();
    ensure!(!s.is_empty(), "empty --step");
    if s.starts_with('{') {
        return serde_json::from_str(s).with_context(|| format!("invalid JSON --step: {s}"));
    }
    let (op, rest) = match s.split_once(char::is_whitespace) {
        Some((a, b)) => (a.to_ascii_lowercase(), b.trim()),
        None => (s.to_ascii_lowercase(), ""),
    };
    let toks: Vec<&str> = rest.split_whitespace().collect();
    match op.as_str() {
        "click" => {
            ensure!(toks.len() >= 2, "click expects: click X Y [right|middle|double|triple|xN]");
            let x: i32 = toks[0].parse()?;
            let y: i32 = toks[1].parse()?;
            let mut button = 1u8;
            let mut clicks = 1u8;
            let mut count = 1u8;
            let mut modifiers = Vec::new();
            for &t in &toks[2..] {
                let lc = t.to_ascii_lowercase();
                if lc == "right" { button = 3; }
                else if lc == "middle" { button = 2; }
                else if lc == "double" { clicks = 2; }
                else if lc == "triple" { clicks = 3; }
                else if let Some(n) = lc.strip_prefix('x').and_then(|v| v.parse::<u8>().ok()) { count = n; }
                else { modifiers.push(t.to_string()); }
            }
            Ok(Step::Click { x: Some(x), y: Some(y), text: None, id: None, window: None, button, clicks, count, gap_ms: 60, modifiers })
        }
        "move" => {
            ensure!(toks.len() >= 2, "move expects: move X Y [instant]");
            let x: i32 = toks[0].parse()?;
            let y: i32 = toks[1].parse()?;
            let instant = toks.get(2).is_some_and(|t| t.eq_ignore_ascii_case("instant"));
            Ok(Step::Move { x, y, instant })
        }
        "drag" => {
            ensure!(toks.len() >= 4, "drag expects: drag X1 Y1 X2 Y2 [MS] [xN]");
            let x1: i32 = toks[0].parse()?;
            let y1: i32 = toks[1].parse()?;
            let x2: i32 = toks[2].parse()?;
            let y2: i32 = toks[3].parse()?;
            let mut button = 1u8;
            let mut ms = 240u32;
            let mut count = 1u8;
            let mut modifiers = Vec::new();
            for &t in &toks[4..] {
                let lc = t.to_ascii_lowercase();
                if lc == "right" { button = 3; }
                else if let Some(n) = lc.strip_prefix('x').and_then(|v| v.parse::<u8>().ok()) { count = n; }
                else if let Ok(v) = lc.trim_end_matches("ms").parse::<u32>() { ms = v; }
                else { modifiers.push(t.to_string()); }
            }
            Ok(Step::Drag { x1, y1, x2, y2, button, ms, count, gap_ms: 120, modifiers })
        }
        "scroll" => {
            ensure!(toks.len() >= 3, "scroll expects: scroll X Y DY [DX]");
            let x: i32 = toks[0].parse()?;
            let y: i32 = toks[1].parse()?;
            let dy: i32 = toks[2].parse()?;
            let dx: i32 = toks.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
            Ok(Step::Scroll { x: Some(x), y: Some(y), dx, dy, modifiers: Vec::new() })
        }
        "key" => {
            ensure!(!toks.is_empty(), "key expects: key COMBO [xN]");
            let combo = toks[0].to_string();
            let count = toks.get(1)
                .and_then(|t| t.trim_start_matches('x').parse::<u8>().ok())
                .unwrap_or(1);
            Ok(Step::Key { combo, count })
        }
        "key_hold" => {
            ensure!(toks.len() >= 2, "key_hold expects: key_hold KEY MS");
            Ok(Step::KeyHold { key: toks[0].to_string(), ms: toks[1].parse()? })
        }
        "type" => Ok(Step::Type { text: rest.to_string(), enter: false }),
        "type_enter" => Ok(Step::Type { text: rest.to_string(), enter: true }),
        "paste" => Ok(Step::Paste { text: rest.to_string(), enter: false }),
        "paste_enter" => Ok(Step::Paste { text: rest.to_string(), enter: true }),
        "open" => {
            ensure!(!rest.is_empty(), "open expects: open TARGET");
            Ok(Step::Open { target: rest.to_string(), wait: None, app: None, timeout_ms: 12_000 })
        }
        "focus" => {
            ensure!(!rest.is_empty(), "focus expects: focus ID_OR_QUERY");
            match rest.parse::<u32>() {
                Ok(id) => Ok(Step::Focus { id: Some(id), query: None }),
                Err(_) => Ok(Step::Focus { id: None, query: Some(rest.to_string()) }),
            }
        }
        "press" => {
            ensure!(!rest.is_empty(), "press expects: press ID_OR_QUERY");
            if rest.starts_with("ax-") || rest.starts_with("cdp:") {
                Ok(Step::Press { id: Some(rest.to_string()), query: None, window: None })
            } else {
                Ok(Step::Press { id: None, query: Some(rest.to_string()), window: None })
            }
        }
        "expect" => {
            ensure!(!rest.is_empty(), "expect expects: expect WINDOW_SUBSTR");
            Ok(Step::Expect { window: Some(rest.to_string()), app: None })
        }
        "sleep" => {
            let ms: u64 = toks.first().context("sleep expects MS")?.trim_end_matches("ms").parse()?;
            Ok(Step::Sleep { ms })
        }
        "settle" => {
            let max_ms = toks.first().and_then(|t| t.trim_end_matches("ms").parse::<u64>().ok()).unwrap_or(600);
            Ok(Step::Settle { max_ms })
        }
        "wait" => {
            ensure!(!rest.is_empty(), "wait expects: wait WINDOW [TIMEOUT_MS]");
            let (needle, timeout_ms) = split_trailing_timeout(rest, 12_000);
            Ok(Step::Wait { window: Some(needle), app: None, ax: None, ms: None, timeout_ms })
        }
        "wait_ax" => {
            ensure!(!rest.is_empty(), "wait_ax expects: wait_ax QUERY [TIMEOUT_MS]");
            let (needle, timeout_ms) = split_trailing_timeout(rest, 12_000);
            Ok(Step::Wait { window: None, app: None, ax: Some(needle), ms: None, timeout_ms })
        }
        other => bail!("unknown --step op {other:?} (supported: click, move, drag, scroll, key, key_hold, type, type_enter, paste, paste_enter, open, focus, press, expect, sleep, settle, wait, wait_ax)"),
    }
}

pub(crate) fn split_trailing_timeout(rest: &str, default_ms: u64) -> (String, u64) {
    let trimmed = rest.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(char::is_whitespace) {
        if let Ok(ms) = tail.trim_end_matches("ms").parse::<u64>() {
            if !head.trim().is_empty() {
                return (head.trim().to_string(), ms.clamp(100, 60_000));
            }
        }
    }
    (trimmed.to_string(), default_ms)
}

pub(crate) fn expand_tilde_local(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    p
}

pub(crate) fn save_image(b64: &str, format: ImageFormatKind, out: Option<PathBuf>) -> Result<PathBuf> {
    let bytes = B64.decode(b64).context("invalid base64 image from server")?;
    let path = match out {
        Some(p) => expand_tilde_local(p),
        None => {
            let dir = config::default_screenshots_dir();
            std::fs::create_dir_all(&dir)?;
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            dir.join(format!("shot-{ts}.{}", format.ext()))
        }
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&path, bytes)?;
    Ok(path)
}

pub(crate) fn fmt_active(w: &Option<WindowInfo>) -> String {
    match w {
        Some(w) => format!("{} ({}) id={} {}x{}@{},{}", w.title, w.app, w.id, w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y),
        None => "none".to_string(),
    }
}

pub(crate) fn fmt_pointer(p: &Option<PointerInfo>) -> String {
    match p {
        Some(p) => {
            let cur = p.cursor.as_deref().map(|c| format!(" cursor={c}")).unwrap_or_default();
            format!("({},{}){cur}", p.x, p.y)
        }
        None => "unknown".to_string(),
    }
}

pub(crate) fn print_run_outcome(resp: &RunResponse, out: Option<PathBuf>, json_mode: bool) -> Result<()> {
    let fmt = resp.format.unwrap_or(ImageFormatKind::Jpeg);
    let saved_path = match &resp.jpeg_b64 {
        Some(b64) => Some(save_image(b64, fmt, out)?),
        None => None,
    };
    if json_mode {
        let mut val = serde_json::to_value(resp)?;
        if let Some(obj) = val.as_object_mut() {
            obj.remove("jpeg_b64");
            if let Some(p) = &saved_path {
                obj.insert("image_path".into(), serde_json::Value::String(p.display().to_string()));
            }
        }
        println!("{}", serde_json::to_string_pretty(&val)?);
    } else {
        let badge = if resp.ok { ui::dot_ok("ok") } else { ui::dot_err("error") };
        println!(
            "{badge} {} {} {}",
            ui::bold(&format!("steps={}/{}", resp.steps_done, resp.results.len())),
            ui::dim(&format!("{}ms (settle {}ms)", resp.elapsed_ms, resp.settled_ms)),
            ui::dim(&format!("screen={}x{}", resp.screen.0, resp.screen.1)),
        );
        ui::kv("active", &fmt_active(&resp.active));
        ui::kv("pointer", &fmt_pointer(&resp.pointer));
        for r in &resp.results {
            if let Some(err) = &r.error {
                println!("  {} {} {} {}", ui::bold_red("✗"), ui::dim(&format!("step {}", r.index)), ui::cyan(&format!("[{}]", r.op)), ui::red(err));
            } else if let Some(note) = &r.note {
                println!("  {} {} {} {note}", ui::green("✓"), ui::dim(&format!("step {}", r.index)), ui::cyan(&format!("[{}]", r.op)));
            }
        }
        if let Some(p) = &saved_path {
            let sz = resp.image_size.map(|(w, h)| format!(" ({w}x{h})")).unwrap_or_default();
            ui::kv("image", &format!("{}{}", ui::cyan(&p.display().to_string()), ui::dim(&sz)));
        }
    }
    if !resp.ok {
        std::process::exit(1);
    }
    Ok(())
}

pub(crate) fn default_run_req(steps: Vec<Step>, settle_ms: u64, see: bool, out: Option<&PathBuf>) -> RunRequest {
    let format = parse_image_format(None, out).unwrap_or(ImageFormatKind::Jpeg);
    RunRequest {
        steps,
        settle_ms,
        see,
        max_width: 1024,
        quality: 78,
        format,
        region: None,
        cursor: false,
        coord_space: CoordSpace::Screen,
        coord_width: None,
        coord_height: None,
        expect_window: None,
        expect_app: None,
        yield_human_ms: None,
        continue_on_error: false,
        ax: AxMode::None,
        ax_limit: None,
    }
}

pub(crate) fn parse_ax_mode_flag(raw: Option<&str>) -> Result<AxMode> {
    match raw {
        None => Ok(AxMode::None),
        Some(s) => match s.trim().to_ascii_lowercase().as_str() {
            "" | "true" | "full" | "on" | "1" => Ok(AxMode::Full),
            "false" | "none" | "off" | "0" => Ok(AxMode::None),
            "diff" | "delta" | "changes" => Ok(AxMode::Diff),
            other => bail!("invalid --ax mode {other:?}; expected full/true, none/false, or diff"),
        },
    }
}

