//! Event --where filters, spec/path helpers, image saving, and run output formatting.
use std::io::Read;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use crate::types::{
    AxMode, CoordSpace, ImageFormatKind, PointerInfo, RunRequest, RunResponse, Step, WindowInfo,
};
use crate::{config, ui};
use super::args::parse_image_format;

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

