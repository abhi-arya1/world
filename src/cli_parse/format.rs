//! Path helpers, image saving, and run output formatting.
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use crate::types::{
    AxMode, CoordSpace, ImageFormatKind, PointerInfo, RunRequest, RunResponse, Step, WindowInfo,
};
use crate::{config, ui};
use super::args::parse_image_format;

pub(crate) fn expand_tilde_local(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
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
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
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
            other => bail!("invalid --ax mode {other:?}; expected full/true or none/false"),
        },
    }
}

