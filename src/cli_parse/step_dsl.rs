//! Shell-style step DSL tokenizer and parser (world do / world run steps).
use anyhow::{Context, Result, bail, ensure};

use crate::types::Step;
use super::args::parse_duration;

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
            if toks.len() == 1 {
                if let Ok(ms) = parse_step_ms(&toks[0]) {
                    return Ok(Step::Sleep { ms });
                }
            }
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

