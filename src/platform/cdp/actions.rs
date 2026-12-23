//! CDP navigation, click/press actions, and persistent `CdpWebSession` execution.

use super::discovery::{is_chromium_app, port_for_pid};
use super::transport::{
    http_request, is_blank_tab_url, list_page_targets, navigate_target_ws, normalize_url_cmp,
    percent_encode_url_query, pick_page_ws_path, pick_page_ws_path_inner, ws_eval_json, CdpWs,
    ContextLost,
};
use crate::types::WindowInfo;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::time::Duration;

/// Open a URL via CDP.
///
/// Reuses an existing tab if one is already on `about:blank` / new-tab or already showing
/// the same URL (avoiding duplicate `Untitled` tabs that stall Chrome 159+ under Xvfb),
/// navigating it via `Page.navigate`; otherwise falls back to `PUT /json/new?<url>`.
#[allow(dead_code)]
pub fn open_url(port: u16, url: &str) -> Result<String> {
    let want = normalize_url_cmp(url);
    if let Ok(pages) = list_page_targets(port) {
        // 1. Prefer an existing tab already on this exact URL (activate + navigate/reload if blank title)
        if let Some(existing) = pages.iter().find(|t| {
            let u = t.get("url").and_then(Value::as_str).unwrap_or("");
            normalize_url_cmp(u) == want
        }) {
            if let Some(id) = existing.get("id").and_then(Value::as_str) {
                let _ = http_request(port, "GET", &format!("/json/activate/{id}"));
            }
            let title = existing.get("title").and_then(Value::as_str).unwrap_or("").trim();
            if title.is_empty() {
                // Tab may have stalled before committing first paint — kick it with Page.navigate
                let _ = navigate_target_ws(port, existing, url);
            }
            let _ = wait_page_ready(port, None, 1_500);
            return Ok(format!("focused/navigated {url} via CDP (127.0.0.1:{port})"));
        }
        // 2. Reuse an empty about:blank / newtab tab instead of spawning a second tab
        if let Some(blank) = pages.iter().find(|t| {
            let u = t.get("url").and_then(Value::as_str).unwrap_or("");
            is_blank_tab_url(u)
        }) {
            if navigate_target_ws(port, blank, url).is_ok() {
                let _ = wait_page_ready(port, None, 1_500);
                return Ok(format!("navigated {url} via CDP (127.0.0.1:{port})"));
            }
        }
    }

    let encoded = percent_encode_url_query(url);
    let path = format!("/json/new?{encoded}");
    let (status, body) = match http_request(port, "PUT", &path) {
        Ok((s, b)) if (200..300).contains(&s) => (s, b),
        _ => http_request(port, "GET", &path)?,
    };
    if !(200..300).contains(&status) {
        bail!("CDP /json/new returned HTTP {status}");
    }
    // Activate the newly created tab if we got an id
    if let Ok(v) = serde_json::from_str::<Value>(&body) {
        if let Some(id) = v.get("id").and_then(Value::as_str) {
            let _ = http_request(port, "GET", &format!("/json/activate/{id}"));
        }
    }
    let _ = wait_page_ready(port, None, 1_500);
    Ok(format!("opened {url} via CDP (127.0.0.1:{port})"))
}

/// Wait until the active Chrome tab reports `document.readyState === 'complete'` (and non-blank URL)
/// via CDP, up to `timeout_ms`. Returns `Ok(true)` if confirmed ready, `Ok(false)` if timed out.
pub fn wait_page_ready(port: u16, active_title: Option<&str>, timeout_ms: u64) -> Result<bool> {
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.clamp(200, 15_000));
    while std::time::Instant::now() < deadline {
        if let Ok(ws_path) = pick_page_ws_path(port, active_title) {
            let expr = "(function(){ return { state: document.readyState || '', href: location.href || '', len: (document.body && document.body.innerText ? document.body.innerText.length : 0), kids: (document.body ? document.body.children.length : 0) }; })()";
            if let Ok(val) = ws_eval_json(port, &ws_path, expr, false) {
                let state = val.get("state").and_then(Value::as_str).unwrap_or("");
                let href = val.get("href").and_then(Value::as_str).unwrap_or("");
                let kids = val.get("kids").and_then(Value::as_u64).unwrap_or(0);
                if state == "complete" && href != "about:blank" && !href.is_empty() && kids > 0 {
                    return Ok(true);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    Ok(false)
}


/// Trigger a `cdp:<idx>` control with real trusted browser mouse events
/// (`Input.dispatchMouseEvent`: mouseMoved -> mousePressed -> mouseReleased),
/// matching Playwright/Puppeteer so clipboard writes, file pickers, popups,
/// and pointerdown-driven UI components receive `isTrusted: true` user activation.
/// Falls back to DOM `el.click()` only if the element has zero layout rect.
pub fn press_control(port: u16, window: Option<&WindowInfo>, id: &str) -> Result<bool> {
    let idx: usize = id
        .strip_prefix("cdp:")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| anyhow!("invalid CDP control id {id:?}"))?;
    let ws_path = pick_page_ws_path(port, window.map(|w| w.title.as_str()))?;
    let mut ws = CdpWs::connect(port, &ws_path)?;

    let js = format!(
        r#"(function(){{
          const sel = 'a[href],button,input,textarea,select,[role="button"],[role="link"],[role="textbox"],[role="tab"],[role="menuitem"],[role="checkbox"],[role="radio"],[role="combobox"],[role="slider"],[contenteditable="true"]';
          const el = document.querySelectorAll(sel)[{idx}];
          if (!el) return {{ found: false }};
          el.scrollIntoView({{block:'center',inline:'center',behavior:'instant'}});
          const r = el.getBoundingClientRect();
          if (r.width >= 1 && r.height >= 1) {{
            const cx = Math.min(Math.max(r.left + r.width / 2, 1), Math.max(1, window.innerWidth - 1));
            const cy = Math.min(Math.max(r.top + r.height / 2, 1), Math.max(1, window.innerHeight - 1));
            return {{ found: true, hasRect: true, x: cx, y: cy }};
          }}
          if (typeof el.focus === 'function') el.focus();
          if (typeof el.click === 'function') el.click();
          return {{ found: true, hasRect: false }};
        }})()"#
    );
    let info = ws.eval_json(&js, true)?;
    if !info.get("found").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(false);
    }
    if info.get("hasRect").and_then(Value::as_bool).unwrap_or(false) {
        let x = info.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = info.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        dispatch_click(&mut ws, x, y)?;
    }
    Ok(true)
}

pub(super) fn dispatch_click(ws: &mut CdpWs, x: f64, y: f64) -> Result<()> {
    // Dispatch full trusted mouse sequence on the page without touching OS cursor
    let _ = ws.call(
        "Input.dispatchMouseEvent",
        serde_json::json!({
            "type": "mouseMoved",
            "x": x,
            "y": y,
            "button": "none",
            "buttons": 0
        }),
    );
    ws.call(
        "Input.dispatchMouseEvent",
        serde_json::json!({
            "type": "mousePressed",
            "x": x,
            "y": y,
            "button": "left",
            "buttons": 1,
            "clickCount": 1
        }),
    )?;
    ws.call(
        "Input.dispatchMouseEvent",
        serde_json::json!({
            "type": "mouseReleased",
            "x": x,
            "y": y,
            "button": "left",
            "buttons": 0,
            "clickCount": 1
        }),
    )?;
    Ok(())
}


/// Reusable CDP WebSocket session across consecutive `web_*` steps in a `world run` batch,
/// avoiding redundant `/proc`/`ps`, `/json/list`, and TCP+WS handshakes per step.
pub struct CdpWebSession {
    window_id: u32,
    ws: CdpWs,
}

impl CdpWebSession {
    pub fn connect(win: &WindowInfo) -> Result<Self> {
        if !is_chromium_app(&win.app) {
            bail!("active window is not Chromium");
        }
        let port = port_for_pid(win.pid).context("active browser needs a CDP port")?;
        Self::connect_on_port(port, Some(&win.title), win.id)
    }

    pub fn connect_on_port(port: u16, title: Option<&str>, window_id: u32) -> Result<Self> {
        let path = pick_page_ws_path_inner(port, title, true)?;
        let ws = CdpWs::connect(port, &path)?;
        Ok(Self { window_id, ws })
    }

    pub fn matches_window(&self, win: &WindowInfo) -> bool {
        self.window_id == win.id
    }

    pub fn run_step(&mut self, step: &crate::types::Step) -> Result<()> {
        run_web_action(&mut self.ws, step)
    }
}

pub(super) fn run_web_action(ws: &mut CdpWs, step: &crate::types::Step) -> Result<()> {
    use crate::types::Step;
    use serde_json::json;
    let (selector, op) = match step {
        Step::WebClick { selector } => (selector, "click"),
        Step::WebFill { selector, .. } => (selector, "fill"),
        Step::WebWait { selector, .. } => (selector, "wait"),
        _ => bail!("expected a web step"),
    };
    // Never interpolate raw selectors or field contents into JavaScript.
    let probe = format!("{}({}, '{}')", include_str!("../web_probe.js"), serde_json::to_string(selector)?, op);
    let timeout_ms = match step {
        Step::WebWait { timeout_ms, .. } => (*timeout_ms).clamp(50, 30_000),
        _ => 2_000,
    };
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms);
    let value = loop {
        match ws.eval_json(&probe, false) {
            Ok(Value::Null) => {}
            Ok(Value::String(error)) => bail!("{error}"),
            Ok(value) => break value,
            Err(e) if op == "wait" && e.is::<ContextLost>() => {}
            Err(e) => return Err(e),
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() { bail!("selector not ready after {timeout_ms}ms: {selector}"); }
        std::thread::sleep(remaining.min(Duration::from_millis(16)));
    };
    match step {
        Step::WebClick { .. } => {
            let x = value["x"].as_f64().context("missing x")?;
            let y = value["y"].as_f64().context("missing y")?;
            dispatch_click(ws, x, y)?;
        }
        Step::WebFill { text, enter, .. } => {
            if value != true { bail!("field is not ready for input"); }
            if text.is_empty() {
                for kind in ["keyDown", "keyUp"] {
                    ws.call("Input.dispatchKeyEvent", json!({
                        "type": kind, "key": "Backspace", "code": "Backspace",
                        "windowsVirtualKeyCode": 8, "nativeVirtualKeyCode": 8
                    }))?;
                }
            } else {
                ws.call("Input.insertText", json!({"text": text}))?;
            }
            if *enter {
                for kind in ["keyDown", "keyUp"] {
                    ws.call("Input.dispatchKeyEvent", json!({
                        "type": kind, "key": "Enter", "code": "Enter",
                        "text": if kind == "keyDown" { "\r" } else { "" },
                        "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13
                    }))?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

