//! CDP DOM/ARIA control enumeration, page metadata, and text extraction.

use super::transport::{http_request, is_blank_tab_url, pick_page_ws_path, ws_eval_json};
use crate::types::{ControlInfo, Rect, WindowInfo};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;

/// List interactive DOM/ARIA controls on a specific CDP port, optionally filtered by `query`
/// and capped at `limit` (0 means no extra cap beyond CDP's default).
#[allow(dead_code)]
pub fn list_ax_on_port(port: u16, query: Option<&str>, limit: usize) -> Result<Vec<ControlInfo>> {
    let (mut controls, _) = list_controls(port, None, query)?;
    if limit > 0 && controls.len() > limit {
        controls.truncate(limit);
    }
    Ok(controls)
}

/// Evaluate a JavaScript expression on the active page target of a specific CDP port
/// and return the JSON value.
#[allow(dead_code)]
pub fn eval_on_port(port: u16, expr: &str) -> Result<Value> {
    let ws_path = pick_page_ws_path(port, None)?;
    ws_eval_json(port, &ws_path, expr, false)
}

/// Extract interactive DOM/ARIA controls from the active Chrome tab via CDP,
/// mapping viewport CSS coordinates to screen coordinates using the browser window bounds.
pub fn list_controls(
    port: u16,
    window: Option<&WindowInfo>,
    query: Option<&str>,
) -> Result<(Vec<ControlInfo>, String)> {
    let ws_path = pick_page_ws_path(port, window.map(|w| w.title.as_str()))?;
    let js = r#"(function(){
      const sel = 'a[href],button,input,textarea,select,[role="button"],[role="link"],[role="textbox"],[role="tab"],[role="menuitem"],[role="checkbox"],[role="radio"],[role="combobox"],[role="slider"],[contenteditable="true"]';
      const nodes = Array.from(document.querySelectorAll(sel));
      const wx = typeof window.screenX === 'number' ? window.screenX : 0;
      const wy = typeof window.screenY === 'number' ? window.screenY : 0;
      const chromeTop = Math.max(0, (window.outerHeight || window.innerHeight) - window.innerHeight);
      const chromeLeft = Math.max(0, Math.round(((window.outerWidth || window.innerWidth) - window.innerWidth) / 2));
      const out = [];
      for (let i = 0; i < nodes.length && out.length < 180; i++) {
        const el = nodes[i];
        const r = el.getBoundingClientRect();
        if (r.width < 2 || r.height < 2) continue;
        if (r.bottom < 0 || r.right < 0 || r.top > window.innerHeight || r.left > window.innerWidth) continue;
        const st = getComputedStyle(el);
        if (st.visibility === 'hidden' || st.display === 'none') continue;
        if (st.opacity === '0' && !(el.matches('input[type=checkbox],input[type=radio]') &&
            document.elementFromPoint(r.left + r.width/2, r.top + r.height/2) === el)) continue;
        const tag = el.tagName.toLowerCase();
        const inputType = tag === 'input' ? (el.getAttribute('type') || 'text').toLowerCase() : '';
        const implicitRole =
          tag === 'a' ? 'link' :
          tag === 'textarea' ? 'textbox' :
          tag === 'select' ? 'combobox' :
          tag === 'input' ? (
            inputType === 'password' ? 'password' :
            inputType === 'checkbox' ? 'checkbox' :
            inputType === 'radio' ? 'radio' :
            (inputType === 'submit' || inputType === 'button' || inputType === 'reset') ? 'button' :
            inputType === 'range' ? 'slider' :
            'textbox'
          ) : tag;
        const role = (el.getAttribute('role') || implicitRole).toLowerCase();
        const name = (
          el.getAttribute('aria-label') ||
          (el.getAttribute('aria-labelledby') || '').split(/\s+/)
            .map(id => document.getElementById(id)?.textContent?.trim()).filter(Boolean).join(' ') ||
          el.getAttribute('title') ||
          el.getAttribute('placeholder') ||
          el.innerText ||
          el.value ||
          ''
        ).replace(/\s+/g, ' ').trim().slice(0, 120);
        if (!name && tag !== 'input' && tag !== 'textarea' && tag !== 'select') continue;
        const esc = s => (typeof CSS !== 'undefined' && CSS.escape) ? CSS.escape(s) : s.replace(/([ #;?%&,.+*~':"!^$[\]()=>|/@])/g, '\\$1');
        const uniq = cand => { try { return !!cand && document.querySelectorAll(cand).length === 1; } catch (_) { return false; } };
        const attrVal = v => String(v).replace(/\\/g, '\\\\').replace(/"/g, '\\"');
        let uniqueSel = null;
        if (el.id && uniq('#' + esc(el.id))) {
          uniqueSel = '#' + esc(el.id);
        } else {
          for (const attr of ['data-testid', 'data-test', 'name', 'aria-label', 'placeholder']) {
            const av = el.getAttribute(attr);
            if (!av || av.length > 80) continue;
            const c = tag + '[' + attr + '="' + attrVal(av) + '"]';
            if (uniq(c)) { uniqueSel = c; break; }
          }
          if (!uniqueSel) {
            const parts = [];
            let cur = el;
            for (let depth = 0; cur && cur.nodeType === 1 && depth < 5; depth++) {
              const t = cur.tagName.toLowerCase();
              if (cur.id && uniq('#' + esc(cur.id))) { parts.unshift('#' + esc(cur.id)); break; }
              let idx = 1, sib = cur.previousElementSibling;
              while (sib) { if (sib.tagName === cur.tagName) idx++; sib = sib.previousElementSibling; }
              parts.unshift(t + ':nth-of-type(' + idx + ')');
              const cand = parts.join(' > ');
              if (uniq(cand)) { uniqueSel = cand; break; }
              cur = cur.parentElement;
            }
          }
        }
        out.push({
          id: 'cdp:' + i,
          role: role,
          name: name,
          enabled: !el.disabled && el.getAttribute('aria-disabled') !== 'true',
          focused: document.activeElement === el,
          selector: uniqueSel,
          x: Math.round(wx + chromeLeft + r.left),
          y: Math.round(wy + chromeTop + r.top),
          w: Math.round(r.width),
          h: Math.round(r.height)
        });
      }
      return out;
    })()"#;

    let val = ws_eval_json(port, &ws_path, js, false)?;
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow!("CDP DOM control query returned non-array"))?;
    let q_lc = query.map(|q| q.trim().to_ascii_lowercase()).filter(|q| !q.is_empty());

    let mut controls = Vec::new();
    for item in arr {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let role = item.get("role").and_then(Value::as_str).unwrap_or("element").to_string();
        let name = item.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(ref q) = q_lc {
            if !name.to_ascii_lowercase().contains(q) && !role.to_ascii_lowercase().contains(q) {
                continue;
            }
        }
        let x = item.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
        let y = item.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
        let w = item.get("w").and_then(Value::as_i64).unwrap_or(0) as i32;
        let h = item.get("h").and_then(Value::as_i64).unwrap_or(0) as i32;
        let selector = item.get("selector").and_then(Value::as_str).map(str::to_string);
        controls.push(ControlInfo {
            id,
            role,
            name,
            enabled: item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            focused: item.get("focused").and_then(Value::as_bool).unwrap_or(false),
            bounds: (w > 0 && h > 0).then_some(Rect { x, y, w, h }),
            selector,
        });
    }
    Ok((
        controls,
        format!("DOM/ARIA fallback via Chrome CDP (127.0.0.1:{port})"),
    ))
}


/// Fast URL + title lookup for the active Chromium tab via CDP `/json/list` (no WebSocket handshake).
pub fn read_page_meta(port: u16, window: Option<&WindowInfo>) -> Result<(String, String)> {
    let (status, body) = http_request(port, "GET", "/json/list")?;
    if !(200..300).contains(&status) {
        bail!("CDP /json/list returned HTTP {status}");
    }
    let targets: Vec<Value> = serde_json::from_str(&body).context("invalid CDP /json/list JSON")?;
    let pages: Vec<&Value> = targets
        .iter()
        .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
        .filter(|t| {
            let u = t.get("url").and_then(Value::as_str).unwrap_or("");
            !u.starts_with("devtools://") && !u.starts_with("chrome-extension://")
        })
        .collect();
    if pages.is_empty() {
        bail!("no inspectable CDP page targets on port {port}");
    }
    let title_lc = window.map(|w| w.title.trim().to_ascii_lowercase()).unwrap_or_default();
    let stripped_title = title_lc
        .rsplit_once(" - ")
        .map(|(head, _)| head.trim())
        .unwrap_or(title_lc.as_str());
    let generic_title = stripped_title.is_empty()
        || stripped_title == "untitled"
        || stripped_title == "new tab"
        || stripped_title == "about:blank";
    let chosen = if generic_title {
        None
    } else {
        pages.iter().find(|t| {
            let pt = t.get("title").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
            !pt.is_empty()
                && (title_lc.contains(&pt) || pt.contains(stripped_title) || stripped_title.contains(&pt))
        })
    }
    .or_else(|| {
        pages.iter().find(|t| {
            let u = t.get("url").and_then(Value::as_str).unwrap_or("");
            !is_blank_tab_url(u)
        })
    })
    .unwrap_or(&pages[0]);
    let url = chosen.get("url").and_then(Value::as_str).unwrap_or("").to_string();
    let title = chosen.get("title").and_then(Value::as_str).unwrap_or("").to_string();
    Ok((url, title))
}

/// Extract visible page text, URL, and title from the active Chromium tab via CDP.
pub fn read_page_text(port: u16, window: Option<&WindowInfo>, max_chars: usize) -> Result<(String, String, String)> {
    let ws_path = pick_page_ws_path(port, window.map(|w| w.title.as_str()))?;
    let cap = max_chars.clamp(256, 32_000);
    let js = format!(
        "(function(){{const raw=(document.body&&typeof document.body.innerText==='string')?document.body.innerText:'';return {{url:location.href||'',title:document.title||'',text:raw.trim().slice(0,{cap})}};}})()"
    );
    let val = ws_eval_json(port, &ws_path, &js, false)?;
    let url = val.get("url").and_then(Value::as_str).unwrap_or("").to_string();
    let title = val.get("title").and_then(Value::as_str).unwrap_or("").to_string();
    let raw_text = val.get("text").and_then(Value::as_str).unwrap_or("");
    let mut text = String::with_capacity(raw_text.len());
    let mut nl_run = 0u8;
    for ch in raw_text.chars() {
        if ch == '\r' { continue; }
        if ch == '\n' {
            nl_run = nl_run.saturating_add(1);
            if nl_run <= 2 { text.push('\n'); }
        } else {
            nl_run = 0;
            text.push(ch);
        }
    }
    Ok((url, title, text))
}

