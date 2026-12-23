use crate::config;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    CreateNotificationRequest, UpsertWidgetRequest, WidgetAction, WidgetSpec, push_notification,
    validate_widget_id, widgets_dir,
};
use super::spec::default_sizes;

/// Request body for `POST /widgets/:id/action`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerWidgetActionRequest {
    pub action_id: String,
    #[serde(default)]
    pub payload: Option<serde_json::Value>,
    #[serde(default)]
    pub device: Option<String>,
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn widget_path(id: &str) -> PathBuf {
    widgets_dir().join(format!("{id}.json"))
}

pub fn list_widgets() -> Result<Vec<WidgetSpec>> {
    let dir = widgets_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(spec) = serde_json::from_str::<WidgetSpec>(&raw) {
                out.push(spec);
            }
        }
    }
    out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

pub fn get_widget(id: &str) -> Result<Option<WidgetSpec>> {
    validate_widget_id(id)?;
    let path = widget_path(id);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("read widget {}", path.display()))?;
    let spec: WidgetSpec = serde_json::from_str(&raw)
        .with_context(|| format!("parse widget {}", path.display()))?;
    Ok(Some(spec))
}

pub fn upsert_widget(id: &str, req: UpsertWidgetRequest) -> Result<WidgetSpec> {
    validate_widget_id(id)?;
    let hide_header = req.hide_header.unwrap_or(false);
    ensure!(
        hide_header || !req.title.trim().is_empty(),
        "widget title must not be empty (or set hide_header: true)"
    );
    let dir = widgets_dir();
    config::ensure_private_dir(&dir)?;

    let webhook_url = match req.webhook_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => Some(crate::apps::validate_webhook_url(u)?),
        None => None,
    };
    let spec = WidgetSpec {
        id: id.to_string(),
        title: req.title.trim().to_string(),
        subtitle: req.subtitle.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        icon: req.icon.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        hide_header: req.hide_header,
        surface: req.surface.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        accent: req.accent.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        bg: req.bg.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        bg_end: req.bg_end.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        sizes: req.sizes.filter(|v| !v.is_empty()).unwrap_or_else(default_sizes),
        items: req.items,
        actions: req.actions,
        open_target: req.open_target.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        refresh_secs: req.refresh_secs,
        notify: req.notify.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        webhook_url,
        updated_at_ms: now_ms(),
    };

    let path = widget_path(id);
    let tmp = dir.join(format!(".{id}.json.tmp"));
    let body = serde_json::to_string_pretty(&spec)?;
    super::validate::enforce_widget_sanity(&spec, body.len())?;
    std::fs::write(&tmp, format!("{body}\n"))
        .with_context(|| format!("write temp widget {}", tmp.display()))?;
    std::fs::rename(&tmp, &path)
        .with_context(|| format!("commit widget {}", path.display()))?;
    if let Some(msg) = spec.notify.clone() {
        let _ = push_notification(CreateNotificationRequest {
            title: spec.title.clone(),
            body: msg,
            source: Some("widget".to_string()),
            widget_id: Some(spec.id.clone()),
            target: spec.open_target.clone(),
            silent: false,
            webhook_url: None,
        });
    }
    Ok(spec)
}

pub fn delete_widget(id: &str) -> Result<bool> {
    validate_widget_id(id)?;
    let path = widget_path(id);
    if !path.is_file() {
        return Ok(false);
    }
    std::fs::remove_file(&path).with_context(|| format!("delete widget {}", path.display()))?;
    Ok(true)
}

pub fn resolve_widget_action(
    id: &str,
    req: &TriggerWidgetActionRequest,
) -> Result<(WidgetSpec, Option<WidgetAction>)> {
    let Some(spec) = get_widget(id)? else {
        bail!("widget '{id}' not found");
    };
    ensure!(!req.action_id.trim().is_empty(), "action_id must not be empty");
    let matched = spec.actions.iter().find(|a| a.id == req.action_id).cloned();
    Ok((spec, matched))
}

/// Percent-encode a query parameter value for `world://pair?url=...&name=...`.
pub fn encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Build a direct iOS pairing deep link: `world://pair?url=<encoded>&name=<encoded>`.
pub fn build_pair_url(server_url: &str, name: &str) -> String {
    let url = server_url.trim().trim_end_matches('/');
    let name = name.trim();
    format!(
        "world://pair?url={}&name={}",
        encode_query_component(url),
        encode_query_component(name)
    )
}

/// Render a QR code as compact UTF-8 half-block art for terminal display.
pub fn render_terminal_qr(payload: &str) -> Result<String> {
    let code = qrcode::QrCode::new(payload.as_bytes()).context("encode pairing QR code")?;
    let width = code.width();
    let quiet = 2usize;
    let total = width + quiet * 2;
    let is_dark = |x: usize, y: usize| -> bool {
        if x < quiet || y < quiet || x >= width + quiet || y >= width + quiet {
            return false;
        }
        code[(x - quiet, y - quiet)] == qrcode::Color::Dark
    };

    let mut out = String::new();
    let mut y = 0usize;
    while y < total {
        for x in 0..total {
            let top = is_dark(x, y);
            let bottom = if y + 1 < total { is_dark(x, y + 1) } else { false };
            let ch = match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            };
            out.push(ch);
        }
        out.push('\n');
        y += 2;
    }
    Ok(out)
}

