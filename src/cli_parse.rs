use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

/// Shell-style tokenizer for step DSL arguments, respecting single and double quotes
/// as well as backslash escapes inside double quotes or unquoted text.
pub(crate) fn split_step_tokens(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            Some('"') => {
                if c == '"' {
                    quote = None;
                } else if c == '\\' {
                    if let Some(&next) = chars.peek() {
                        if next == '"' || next == '\\' {
                            cur.push(chars.next().unwrap());
                        } else {
                            cur.push(c);
                        }
                    } else {
                        cur.push(c);
                    }
                } else {
                    cur.push(c);
                }
            }
            Some(_) => unreachable!(),
            None => {
                if c.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                } else if c == '\'' || c == '"' {
                    quote = Some(c);
                    in_token = true;
                } else if c == '\\' {
                    in_token = true;
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    } else {
                        cur.push(c);
                    }
                } else {
                    in_token = true;
                    cur.push(c);
                }
            }
        }
    }
    if in_token {
        tokens.push(cur);
    }
    tokens
}

/// Classify a semantic target token into an element ID (`Ok(id)`) or a label/text query (`Err(query)`).
///
/// Treats `@e12`, `@ax-123`, `@cdp:5`, `ax-123`, and `cdp:5` as element IDs (stripping a leading `@`).
fn parse_semantic_target(raw: &str) -> std::result::Result<String, String> {
    if let Some(stripped) = raw.strip_prefix('@') {
        if !stripped.is_empty() {
            return Ok(stripped.to_string());
        }
    }
    if raw.starts_with("ax-") || raw.starts_with("cdp:") {
        Ok(raw.to_string())
    } else {
        Err(raw.to_string())
    }
}

/// Parse a duration token where bare integers are treated as milliseconds (for `sleep`, `settle`,
/// `wait` timeouts) while explicit units (`500ms`, `2s`, `1m`, `1h`) use `parse_duration`.
fn parse_step_ms(raw: &str) -> Result<u64> {
    let s = raw.trim().to_ascii_lowercase();
    ensure!(!s.is_empty(), "empty duration");
    if s.ends_with("ms") || s.ends_with('s') || s.ends_with('m') || s.ends_with('h') {
        return Ok(parse_duration(&s)?.as_millis() as u64);
    }
    s.parse::<u64>()
        .with_context(|| format!("invalid millisecond duration {raw:?}"))
}

/// Parse text payload for `type` / `paste`, supporting both legacy unquoted rest-of-line
/// (`paste_enter z = sin(x) + cos(y)`) and quoted `world do` forms (`type 'hello world' --enter`).
fn parse_text_and_enter(rest: &str, default_enter: bool) -> Result<(String, bool)> {
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return Ok((String::new(), default_enter));
    }
    let toks = split_step_tokens(trimmed);
    let has_enter_flag = toks.last().is_some_and(|t| t == "--enter");
    let starts_quoted = trimmed.starts_with('\'') || trimmed.starts_with('"');

    if starts_quoted || has_enter_flag {
        let mut enter = default_enter;
        let mut parts: Vec<String> = Vec::new();
        for tok in toks {
            if tok == "--enter" {
                enter = true;
            } else {
                parts.push(tok);
            }
        }
        return Ok((parts.join(" "), enter));
    }
    Ok((trimmed.to_string(), default_enter))
}

/// Parse compact `-s/--step` / `world do` shorthand into a wire `Step` for ultra-low-token CLI batching.
///
/// Supported forms:
/// - `click X Y [right|middle|double|triple|xN]`
/// - `click @e12` / `click "Sign in"` (semantic click by ID or text)
/// - `press @e12` / `press ax-123` / `press "Save"`
/// - `fill @e4 'hello' [--enter]` / `fill "Search" "query" --enter`
/// - `type 'hello' [--enter]` / `type TEXT` / `type_enter TEXT`
/// - `paste 'hello' [--enter]` / `paste TEXT` / `paste_enter TEXT`
/// - `move X Y [instant]`
/// - `drag X1 Y1 X2 Y2 [MS] [xN]`
/// - `scroll X Y DY [DX]`
/// - `key COMBO [xN]`
/// - `key-hold KEY MS` / `key_hold KEY MS`
/// - `open TARGET`
/// - `focus ID_OR_QUERY`
/// - `expect WINDOW`
/// - `sleep DURATION` (e.g. `sleep 500ms`, `sleep 2s`, `sleep 250`)
/// - `settle [MAX_DURATION]`
/// - `wait text:'Sign in' [TIMEOUT]` / `wait window:'Chrome' [TIMEOUT]` / `wait ax:'Submit' [TIMEOUT]` / `wait settle [TIMEOUT]`
/// - `wait WINDOW [TIMEOUT]` / `wait_ax QUERY [TIMEOUT]`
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
    let toks = split_step_tokens(rest);
    match op.as_str() {
        "click" => {
            ensure!(
                !toks.is_empty(),
                "click expects: click X Y [right|middle|double|triple|xN] or click @id|'label'"
            );
            let is_xy = toks.len() >= 2 && toks[0].parse::<i32>().is_ok() && toks[1].parse::<i32>().is_ok();
            let (x, y, id, text, opt_start) = if is_xy {
                (Some(toks[0].parse::<i32>()?), Some(toks[1].parse::<i32>()?), None, None, 2usize)
            } else {
                match parse_semantic_target(&toks[0]) {
                    Ok(eid) => (None, None, Some(eid), None, 1usize),
                    Err(label) => (None, None, None, Some(label), 1usize),
                }
            };
            let mut button = 1u8;
            let mut clicks = 1u8;
            let mut count = 1u8;
            let mut modifiers = Vec::new();
            for t in &toks[opt_start..] {
                let lc = t.to_ascii_lowercase();
                if lc == "right" {
                    button = 3;
                } else if lc == "middle" {
                    button = 2;
                } else if lc == "double" {
                    clicks = 2;
                } else if lc == "triple" {
                    clicks = 3;
                } else if let Some(n) = lc.strip_prefix('x').and_then(|v| v.parse::<u8>().ok()) {
                    count = n;
                } else {
                    modifiers.push(t.clone());
                }
            }
            Ok(Step::Click {
                x,
                y,
                text,
                id,
                window: None,
                button,
                clicks,
                count,
                gap_ms: 60,
                modifiers,
            })
        }
        "fill" => {
            ensure!(toks.len() >= 2, "fill expects: fill TARGET TEXT [--enter]");
            let target = &toks[0];
            let mut enter = false;
            let mut value_parts = Vec::new();
            for t in &toks[1..] {
                if t == "--enter" {
                    enter = true;
                } else {
                    value_parts.push(t.as_str());
                }
            }
            ensure!(!value_parts.is_empty(), "fill expects: fill TARGET TEXT [--enter]");
            let text = value_parts.join(" ");
            match parse_semantic_target(target) {
                Ok(id) => Ok(Step::AxFill { id: Some(id), query: None, text, enter, window: None }),
                Err(query) => Ok(Step::AxFill { id: None, query: Some(query), text, enter, window: None }),
            }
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
            for t in &toks[4..] {
                let lc = t.to_ascii_lowercase();
                if lc == "right" {
                    button = 3;
                } else if let Some(n) = lc.strip_prefix('x').and_then(|v| v.parse::<u8>().ok()) {
                    count = n;
                } else if let Ok(v) = parse_step_ms(&lc) {
                    ms = v.min(u32::MAX as u64) as u32;
                } else {
                    modifiers.push(t.clone());
                }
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
            let combo = toks[0].clone();
            let count = toks
                .get(1)
                .and_then(|t| t.trim_start_matches('x').parse::<u8>().ok())
                .unwrap_or(1);
            Ok(Step::Key { combo, count })
        }
        "key_hold" | "key-hold" => {
            ensure!(toks.len() >= 2, "key-hold expects: key-hold KEY MS");
            Ok(Step::KeyHold { key: toks[0].clone(), ms: parse_step_ms(&toks[1])? })
        }
        "type" => {
            let (text, enter) = parse_text_and_enter(rest, false)?;
            Ok(Step::Type { text, enter })
        }
        "type_enter" => {
            let (text, enter) = parse_text_and_enter(rest, true)?;
            Ok(Step::Type { text, enter })
        }
        "paste" => {
            let (text, enter) = parse_text_and_enter(rest, false)?;
            Ok(Step::Paste { text, enter })
        }
        "paste_enter" => {
            let (text, enter) = parse_text_and_enter(rest, true)?;
            Ok(Step::Paste { text, enter })
        }
        "open" => {
            ensure!(!toks.is_empty(), "open expects: open TARGET");
            let target = if rest.starts_with('\'') || rest.starts_with('"') {
                toks.join(" ")
            } else {
                rest.to_string()
            };
            Ok(Step::Open { target, wait: None, app: None, timeout_ms: 12_000 })
        }
        "focus" => {
            ensure!(!toks.is_empty(), "focus expects: focus ID_OR_QUERY");
            let target = if rest.starts_with('\'') || rest.starts_with('"') {
                toks.join(" ")
            } else {
                rest.to_string()
            };
            match target.parse::<u32>() {
                Ok(id) => Ok(Step::Focus { id: Some(id), query: None }),
                Err(_) => Ok(Step::Focus { id: None, query: Some(target) }),
            }
        }
        "press" => {
            ensure!(!toks.is_empty(), "press expects: press ID_OR_QUERY");
            let target = if toks.len() == 1 {
                toks[0].clone()
            } else {
                toks.join(" ")
            };
            match parse_semantic_target(&target) {
                Ok(id) => Ok(Step::Press { id: Some(id), query: None, window: None }),
                Err(query) => Ok(Step::Press { id: None, query: Some(query), window: None }),
            }
        }
        "expect" => {
            ensure!(!rest.is_empty(), "expect expects: expect WINDOW_SUBSTR");
            let target = if rest.starts_with('\'') || rest.starts_with('"') {
                toks.join(" ")
            } else {
                rest.to_string()
            };
            Ok(Step::Expect { window: Some(target), app: None })
        }
        "sleep" => {
            let raw_dur = toks.first().context("sleep expects DURATION (e.g. 500ms, 2s)")?;
            let ms = parse_step_ms(raw_dur)?;
            Ok(Step::Sleep { ms })
        }
        "settle" => {
            let max_ms = toks
                .first()
                .and_then(|t| parse_step_ms(t).ok())
                .unwrap_or(600);
            Ok(Step::Settle { max_ms })
        }
        "wait" => {
            ensure!(!toks.is_empty(), "wait expects: wait TARGET [TIMEOUT]");
            if toks[0].eq_ignore_ascii_case("settle") {
                let max_ms = toks
                    .get(1)
                    .and_then(|t| parse_step_ms(t).ok())
                    .unwrap_or(600);
                return Ok(Step::Settle { max_ms });
            }
            if let Some((prefix, value)) = toks[0].split_once(':') {
                let pfx = prefix.to_ascii_lowercase();
                if matches!(pfx.as_str(), "text" | "ax" | "window" | "app") {
                    let mut rest_parts = Vec::new();
                    if !value.is_empty() {
                        rest_parts.push(value.to_string());
                    }
                    let mut timeout_ms = 12_000u64;
                    let tail = &toks[1..];
                    if let Some((last, before)) = tail.split_last() {
                        if let Ok(ms) = parse_step_ms(last) {
                            rest_parts.extend(before.iter().cloned());
                            timeout_ms = ms.clamp(100, 60_000);
                        } else {
                            rest_parts.extend(tail.iter().cloned());
                        }
                    }
                    let needle = rest_parts.join(" ");
                    ensure!(!needle.is_empty(), "wait {pfx}:<value> requires a non-empty value");
                    return match pfx.as_str() {
                        "text" | "ax" => Ok(Step::Wait {
                            window: None,
                            app: None,
                            ax: Some(needle),
                            ms: None,
                            timeout_ms,
                        }),
                        "window" => Ok(Step::Wait {
                            window: Some(needle),
                            app: None,
                            ax: None,
                            ms: None,
                            timeout_ms,
                        }),
                        "app" => Ok(Step::Wait {
                            window: None,
                            app: Some(needle),
                            ax: None,
                            ms: None,
                            timeout_ms,
                        }),
                        _ => unreachable!(),
                    };
                }
            }
            let (needle, timeout_ms) = split_trailing_timeout(rest, 12_000);
            Ok(Step::Wait { window: Some(needle), app: None, ax: None, ms: None, timeout_ms })
        }
        "wait_ax" => {
            ensure!(!rest.is_empty(), "wait_ax expects: wait_ax QUERY [TIMEOUT]");
            let (needle, timeout_ms) = split_trailing_timeout(rest, 12_000);
            Ok(Step::Wait { window: None, app: None, ax: Some(needle), ms: None, timeout_ms })
        }
        other => bail!(
            "unknown --step op {other:?} (supported: click, fill, press, move, drag, scroll, key, key-hold, type, type_enter, paste, paste_enter, open, focus, expect, sleep, settle, wait, wait_ax)"
        ),
    }
}

pub(crate) fn split_trailing_timeout(rest: &str, default_ms: u64) -> (String, u64) {
    let trimmed = rest.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(char::is_whitespace) {
        if let Ok(ms) = parse_step_ms(tail) {
            if !head.trim().is_empty() {
                return (head.trim().to_string(), ms.clamp(100, 60_000));
            }
        }
    }
    (trimmed.to_string(), default_ms)
}

/// Parse `--where key=value` event filter clauses into `(path, expected)` pairs.
#[allow(dead_code)]
pub(crate) fn parse_where_filters(filters: &[String]) -> Result<Vec<(String, String)>> {
    let mut out = Vec::with_capacity(filters.len());
    for raw in filters {
        let Some((k, v)) = raw.split_once('=') else {
            bail!("invalid --where filter {raw:?}; expected key=value (e.g. display_id=disp-1)");
        };
        let key = k.trim();
        ensure!(!key.is_empty(), "invalid --where filter {raw:?}: empty key");
        out.push((key.to_string(), v.trim().to_string()));
    }
    Ok(out)
}

/// Evaluate structured `--where` filters against an event's JSON `data` payload.
/// Supports dotted paths like `display_id=disp-1` or `window.app=Chrome`.
#[allow(dead_code)]
pub(crate) fn event_matches_where(data: &serde_json::Value, filters: &[(String, String)]) -> bool {
    for (path, expected) in filters {
        let mut cur = data;
        let mut found = true;
        for seg in path.split('.') {
            match cur {
                serde_json::Value::Object(map) => match map.get(seg) {
                    Some(v) => cur = v,
                    None => {
                        found = false;
                        break;
                    }
                },
                serde_json::Value::Array(arr) => match seg.parse::<usize>().ok().and_then(|i| arr.get(i)) {
                    Some(v) => cur = v,
                    None => {
                        found = false;
                        break;
                    }
                },
                _ => {
                    found = false;
                    break;
                }
            }
        }
        if !found {
            return false;
        }
        let actual = match cur {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Null => "null".to_string(),
            other => other.to_string(),
        };
        if actual != *expected {
            return false;
        }
    }
    true
}

/// Read a `--spec` argument from inline JSON, `@path/to/file.json`, or `-` (stdin).
/// Avoids colliding with the global `--json` output flag.
#[allow(dead_code)]
pub(crate) fn read_spec_arg(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "empty --spec argument");
    if trimmed == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .context("failed to read --spec from stdin")?;
        ensure!(!buf.trim().is_empty(), "--spec stdin was empty");
        return Ok(buf);
    }
    if let Some(path_str) = trimmed.strip_prefix('@') {
        ensure!(!path_str.is_empty(), "--spec '@' requires a file path");
        let path = expand_tilde_local(PathBuf::from(path_str));
        let contents = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read --spec file {}", path.display()))?;
        ensure!(!contents.trim().is_empty(), "--spec file {} was empty", path.display());
        return Ok(contents);
    }
    Ok(trimmed.to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_duration_handles_units_and_compat() {
        assert_eq!(parse_duration("500ms").unwrap(), Duration::from_millis(500));
        assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse_duration("5m").unwrap(), Duration::from_secs(300));
        assert_eq!(parse_duration("1h").unwrap(), Duration::from_secs(3600));
        assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
        assert_eq!(parse_duration("45").unwrap(), Duration::from_secs(45));
        assert_eq!(parse_duration("  150MS ").unwrap(), Duration::from_millis(150));
        assert!(parse_duration("").is_err());
        assert!(parse_duration("abc").is_err());
        assert!(parse_duration("-5s").is_err());
    }

    #[test]
    fn split_step_tokens_respects_quotes_and_escapes() {
        assert_eq!(
            split_step_tokens("@e4 'hello world' --enter"),
            vec!["@e4", "hello world", "--enter"]
        );
        assert_eq!(
            split_step_tokens(r#""Search box" "foo \"bar\"" --enter"#),
            vec!["Search box", r#"foo "bar""#, "--enter"]
        );
        assert_eq!(
            split_step_tokens("text:'Sign in' 10s"),
            vec!["text:Sign in", "10s"]
        );
        assert_eq!(split_step_tokens("  ''  "), vec![""]);
    }

    #[test]
    fn parse_step_dsl_semantic_forms() {
        // press @e12 / ax-123 / "Save"
        match parse_step_dsl("press @e12").unwrap() {
            Step::Press { id, query, .. } => {
                assert_eq!(id.as_deref(), Some("e12"));
                assert_eq!(query, None);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("press ax-123").unwrap() {
            Step::Press { id, query, .. } => {
                assert_eq!(id.as_deref(), Some("ax-123"));
                assert_eq!(query, None);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl(r#"press "Save Changes""#).unwrap() {
            Step::Press { id, query, .. } => {
                assert_eq!(id, None);
                assert_eq!(query.as_deref(), Some("Save Changes"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        // click @e12 / click "Sign in" / click X Y
        match parse_step_dsl("click @e12 double").unwrap() {
            Step::Click { x, y, id, text, clicks, .. } => {
                assert_eq!((x, y), (None, None));
                assert_eq!(id.as_deref(), Some("e12"));
                assert_eq!(text, None);
                assert_eq!(clicks, 2);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl(r#"click "Sign in""#).unwrap() {
            Step::Click { x, y, id, text, .. } => {
                assert_eq!((x, y), (None, None));
                assert_eq!(id, None);
                assert_eq!(text.as_deref(), Some("Sign in"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        // fill @e4 'hello world' --enter / fill "Search" "query" --enter
        match parse_step_dsl("fill @e4 'hello world' --enter").unwrap() {
            Step::AxFill { id, query, text, enter, .. } => {
                assert_eq!(id.as_deref(), Some("e4"));
                assert_eq!(query, None);
                assert_eq!(text, "hello world");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl(r#"fill "Search" "rust world" --enter"#).unwrap() {
            Step::AxFill { id, query, text, enter, .. } => {
                assert_eq!(id, None);
                assert_eq!(query.as_deref(), Some("Search"));
                assert_eq!(text, "rust world");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }

        // type / paste with --enter
        match parse_step_dsl("type 'hello world' --enter").unwrap() {
            Step::Type { text, enter } => {
                assert_eq!(text, "hello world");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("paste 'copied text' --enter").unwrap() {
            Step::Paste { text, enter } => {
                assert_eq!(text, "copied text");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }
        // legacy unquoted paste_enter still works
        match parse_step_dsl("paste_enter z = sin(x) + cos(y)").unwrap() {
            Step::Paste { text, enter } => {
                assert_eq!(text, "z = sin(x) + cos(y)");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }

        // wait text / window / ax / settle
        match parse_step_dsl("wait text:'Sign in' 10s").unwrap() {
            Step::Wait { ax, window, timeout_ms, .. } => {
                assert_eq!(ax.as_deref(), Some("Sign in"));
                assert_eq!(window, None);
                assert_eq!(timeout_ms, 10_000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait window:'Chrome' 5s").unwrap() {
            Step::Wait { window, ax, timeout_ms, .. } => {
                assert_eq!(window.as_deref(), Some("Chrome"));
                assert_eq!(ax, None);
                assert_eq!(timeout_ms, 5_000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait ax:'Submit'").unwrap() {
            Step::Wait { ax, timeout_ms, .. } => {
                assert_eq!(ax.as_deref(), Some("Submit"));
                assert_eq!(timeout_ms, 12_000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait settle 2s").unwrap() {
            Step::Settle { max_ms } => assert_eq!(max_ms, 2_000),
            other => panic!("unexpected: {other:?}"),
        }

        // key-hold and sleep with duration units
        match parse_step_dsl("key-hold space 300ms").unwrap() {
            Step::KeyHold { key, ms } => {
                assert_eq!(key, "space");
                assert_eq!(ms, 300);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("sleep 2s").unwrap() {
            Step::Sleep { ms } => assert_eq!(ms, 2_000),
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("sleep 250").unwrap() {
            Step::Sleep { ms } => assert_eq!(ms, 250),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn where_filters_parse_and_match_dotted_paths() {
        let filters = parse_where_filters(&[
            "display_id=disp-1".to_string(),
            "window.app=Chrome".to_string(),
            "count=3".to_string(),
            "ok=true".to_string(),
        ])
        .unwrap();
        let data = serde_json::json!({
            "display_id": "disp-1",
            "window": { "app": "Chrome", "title": "Docs" },
            "count": 3,
            "ok": true,
        });
        assert!(event_matches_where(&data, &filters));
        assert!(event_matches_where(&data, &[]));

        let mismatch = parse_where_filters(&["window.app=Safari".to_string()]).unwrap();
        assert!(!event_matches_where(&data, &mismatch));

        let missing = parse_where_filters(&["window.missing=x".to_string()]).unwrap();
        assert!(!event_matches_where(&data, &missing));

        assert!(parse_where_filters(&["no_equals".to_string()]).is_err());
        assert!(parse_where_filters(&["=val".to_string()]).is_err());
    }

    #[test]
    fn read_spec_arg_inline_and_file() {
        let inline = read_spec_arg(r#"{"id":"w1","title":"Demo"}"#).unwrap();
        assert_eq!(inline, r#"{"id":"w1","title":"Demo"}"#);

        let tmp = std::env::temp_dir().join(format!(
            "world-spec-test-{}.json",
            std::process::id()
        ));
        std::fs::write(&tmp, r#"{"id":"w2","title":"FromFile"}"#).unwrap();
        let from_file = read_spec_arg(&format!("@{}", tmp.display())).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(from_file, r#"{"id":"w2","title":"FromFile"}"#);

        assert!(read_spec_arg("").is_err());
        assert!(read_spec_arg("@").is_err());
    }
}


