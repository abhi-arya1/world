//! Live browser viewer & MJPEG stream for virtual displays (`/displays/<id>`).
//!
//! Served on the server's existing Tailscale Serve HTTPS URL (owner-authenticated
//! by Tailscale WhoIs) — zero external assets, single self-contained HTML page.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use hyper::{Response, StatusCode};
use tokio::sync::mpsc;

use super::{RespBody, ServerState, err_resp, full_body};
use crate::displays::DisplayInfo;
use crate::types::{ChannelBody, ImageFormatKind};

const STREAM_BOUNDARY: &str = "worldframe";
const STREAM_MAX_WIDTH: u32 = 1440;
const STREAM_JPEG_QUALITY: u8 = 72;
const STREAM_DEFAULT_FPS: u32 = 6;

/// True when the request is a browser navigation expecting HTML (`Accept: text/html`)
/// rather than a CLI/JSON client.
pub(super) fn wants_html(accept: Option<&str>) -> bool {
    let Some(a) = accept else {
        return false;
    };
    let lower = a.to_ascii_lowercase();
    let Some(html_pos) = lower.find("text/html") else {
        return false;
    };
    match lower.find("application/json") {
        Some(json_pos) => html_pos < json_pos,
        None => true,
    }
}

/// Build the viewer URL for a display when the server has an HTTPS/HTTP Tailscale URL.
pub(super) fn display_viewer_url(state: &ServerState, disp_id: &str) -> Option<String> {
    let base = state.ts.read().ok()?.url.clone()?;
    if base.starts_with("https://") || base.starts_with("http://") {
        Some(format!("{}/displays/{disp_id}", base.trim_end_matches('/')))
    } else {
        None
    }
}

/// Stream `multipart/x-mixed-replace` MJPEG frames for a virtual display.
pub(super) fn stream_mjpeg(
    state: Arc<ServerState>,
    disp_id: String,
    fps: Option<u32>,
    max_width: Option<u32>,
    quality: Option<u8>,
) -> Response<RespBody> {
    if state.displays.get(&disp_id).is_err() {
        return err_resp(StatusCode::NOT_FOUND, format!("display {disp_id:?} not found"));
    }
    let fps = fps.unwrap_or(STREAM_DEFAULT_FPS).clamp(1, 15);
    let interval = Duration::from_millis((1000 / u64::from(fps)).max(66));
    let max_w = max_width.unwrap_or(STREAM_MAX_WIDTH).clamp(320, 2560);
    let quality = quality.unwrap_or(STREAM_JPEG_QUALITY).clamp(20, 92);

    // Bounded channel (2 frames) so slow browsers drop stale frames instead of buffering RAM.
    let (tx, rx) = mpsc::channel::<Bytes>(2);
    let mgr = state.displays.clone();

    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if tx.is_closed() {
                break;
            }
            let m = mgr.clone();
            let id = disp_id.clone();
            let cap = tokio::task::spawn_blocking(move || {
                m.capture_frame(&id, max_w, quality, ImageFormatKind::Jpeg)
            })
            .await;
            let img = match cap {
                Ok(Ok(img)) => img,
                _ => break,
            };
            let mut part = Vec::with_capacity(img.bytes.len() + 96);
            part.extend_from_slice(
                format!(
                    "--{STREAM_BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                    img.bytes.len()
                )
                .as_bytes(),
            );
            part.extend_from_slice(&img.bytes);
            part.extend_from_slice(b"\r\n");
            if tx.send(Bytes::from(part)).await.is_err() {
                break;
            }
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(
            "content-type",
            format!("multipart/x-mixed-replace; boundary={STREAM_BOUNDARY}"),
        )
        .header("cache-control", "no-store, no-cache, must-revalidate")
        .header("x-accel-buffering", "no")
        .body(ChannelBody::boxed(rx, None))
        .unwrap()
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Render the live viewer HTML page for `/displays/<id>`.
pub(super) fn render_viewer_page(info: &DisplayInfo, hostname: &str) -> Response<RespBody> {
    let id = escape_html(&info.id);
    let name = escape_html(&info.name);
    let host = escape_html(hostname);
    let initial_json = serde_json::to_string(info)
        .unwrap_or_else(|_| "{}".to_string())
        .replace('<', "\\u003c");

    let html = VIEWER_HTML
        .replace("__DISP_ID__", &id)
        .replace("__DISP_NAME__", &name)
        .replace("__HOSTNAME__", &host)
        .replace("__INITIAL_JSON__", &initial_json);

    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/html; charset=utf-8")
        .header("cache-control", "no-store")
        .header(
            "content-security-policy",
            "default-src 'self'; img-src 'self' data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'",
        )
        .body(full_body(html))
        .unwrap()
}

/// Render a clean index page for `/displays` when opened in a browser.
pub(super) fn render_index_page(displays: &[DisplayInfo], hostname: &str) -> Response<RespBody> {
    let host = escape_html(hostname);
    let mut rows = String::new();
    if displays.is_empty() {
        rows.push_str(
            r#"<p class="empty">No active displays. Start one with <code>world display new</code>.</p>"#,
        );
    } else {
        rows.push_str(r#"<div class="list">"#);
        for d in displays {
            let id = escape_html(&d.id);
            let name = escape_html(&d.name);
            let ctrl = match d.control {
                crate::displays::DisplayControl::Human => r#"<span class="dot human"></span>You"#,
                crate::displays::DisplayControl::Agent => r#"<span class="dot agent"></span>Agent"#,
            };
            rows.push_str(&format!(
                r#"<a class="row" href="/displays/{id}"><div><strong>{name}</strong><span class="sub">{id} · {}×{}</span></div><div class="ctrl">{ctrl}</div></a>"#,
                d.width, d.height
            ));
        }
        rows.push_str("</div>");
    }

    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Displays · {host}</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; }}
  body {{ margin: 0; background: #0c0c0d; color: #ececef; font: 14px/1.5 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; padding: 40px 20px; }}
  main {{ max-width: 560px; margin: 0 auto; }}
  h1 {{ font-size: 16px; font-weight: 600; margin: 0 0 4px; }}
  .host {{ color: #8b8b93; font-size: 13px; margin: 0 0 20px; }}
  .list {{ display: flex; flex-direction: column; gap: 8px; }}
  .row {{ display: flex; justify-content: space-between; align-items: center; padding: 12px 14px; background: #151518; border: 1px solid #26262b; border-radius: 10px; color: inherit; text-decoration: none; }}
  .row:hover {{ border-color: #3f3f48; background: #1a1a1f; }}
  .sub {{ display: block; color: #8b8b93; font-size: 12px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }}
  .ctrl {{ display: inline-flex; align-items: center; gap: 6px; font-size: 12px; color: #c8c8d0; }}
  .dot {{ width: 7px; height: 7px; border-radius: 99px; display: inline-block; }}
  .dot.agent {{ background: #34d399; }}
  .dot.human {{ background: #fbbf24; }}
  .empty {{ color: #8b8b93; padding: 20px; background: #151518; border: 1px solid #26262b; border-radius: 10px; }}
  code {{ font-family: ui-monospace, SFMono-Regular, Menlo, monospace; color: #ececef; }}
</style>
</head>
<body>
<main>
  <h1>Displays</h1>
  <p class="host">{host}</p>
  {rows}
</main>
</body>
</html>"#
    );

    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/html; charset=utf-8")
        .header("cache-control", "no-store")
        .body(full_body(html))
        .unwrap()
}

const VIEWER_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>__DISP_NAME__ · __HOSTNAME__</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; }
  html, body { height: 100%; margin: 0; background: #0b0b0c; color: #ececef; font: 13px/1.4 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; overflow: hidden; }
  body { display: flex; flex-direction: column; }
  header {
    height: 46px; flex: 0 0 auto; display: flex; align-items: center; justify-content: space-between;
    padding: 0 14px; gap: 12px; background: #131316; border-bottom: 1px solid #242429;
  }
  .left, .right { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .meta { color: #8b8b93; font-size: 12px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pill {
    display: inline-flex; align-items: center; gap: 6px; padding: 3px 9px; border-radius: 99px;
    font-size: 12px; background: #1d1d22; border: 1px solid #2c2c33; white-space: nowrap;
  }
  .dot { width: 7px; height: 7px; border-radius: 99px; background: #34d399; }
  .pill.human .dot { background: #fbbf24; }
  .pill.offline .dot { background: #ef4444; }
  button {
    appearance: none; border: 1px solid #2f2f37; background: #1c1c21; color: #ececef;
    border-radius: 7px; padding: 6px 12px; font: inherit; font-weight: 500; cursor: pointer;
    white-space: nowrap;
  }
  button:hover { background: #26262d; border-color: #42424d; }
  button.primary { background: #ececef; color: #111113; border-color: #ececef; }
  button.primary:hover { background: #d8d8de; }
  button:disabled { opacity: 0.45; cursor: default; }
  main {
    flex: 1 1 auto; min-height: 0; display: flex; align-items: center; justify-content: center;
    padding: 12px; position: relative; outline: none;
  }
  .frame-wrap {
    position: relative; max-width: 100%; max-height: 100%; display: flex;
    border-radius: 8px; overflow: hidden; border: 1px solid #26262c; background: #000;
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.45);
  }
  .frame-wrap.active { border-color: #fbbf24; }
  #screen {
    display: block; max-width: 100%; max-height: calc(100vh - 74px); width: auto; height: auto;
    user-select: none; -webkit-user-drag: none; cursor: default;
  }
  .frame-wrap.active #screen { cursor: crosshair; }
  .toast {
    position: fixed; bottom: 16px; left: 50%; transform: translateX(-50%);
    background: #1b1b20; border: 1px solid #303039; color: #ececef;
    padding: 7px 12px; border-radius: 8px; font-size: 12px; opacity: 0;
    pointer-events: none; transition: opacity 150ms ease;
  }
  .toast.show { opacity: 1; }
  .closed {
    display: none; position: absolute; inset: 0; background: rgba(11, 11, 12, 0.86);
    align-items: center; justify-content: center; flex-direction: column; gap: 6px;
    font-size: 14px; color: #c8c8d0;
  }
  .closed.show { display: flex; }
  @media (max-width: 640px) { .meta { display: none; } }
</style>
</head>
<body>
<header>
  <div class="left">
    <span class="title" id="dispName">__DISP_NAME__</span>
    <span class="meta" id="dispMeta">__HOSTNAME__ · __DISP_ID__</span>
    <span class="pill" id="ctrlPill"><span class="dot"></span><span id="ctrlText">Agent</span></span>
  </div>
  <div class="right">
    <button id="toggleBtn" class="primary">Take control</button>
  </div>
</header>
<main id="stage" tabindex="0">
  <div class="frame-wrap" id="wrap">
    <img id="screen" alt="Virtual display" draggable="false" />
    <div class="closed" id="closed">
      <strong>Display closed</strong>
      <span style="color:#8b8b93;font-size:12px;">This virtual display is no longer running.</span>
    </div>
  </div>
</main>
<div class="toast" id="toast"></div>
<script>
(() => {
  const initial = __INITIAL_JSON__;
  const dispId = initial.id || "__DISP_ID__";
  const apiBase = "/displays/" + encodeURIComponent(dispId);

  const screen = document.getElementById("screen");
  const wrap = document.getElementById("wrap");
  const stage = document.getElementById("stage");
  const ctrlPill = document.getElementById("ctrlPill");
  const ctrlText = document.getElementById("ctrlText");
  const toggleBtn = document.getElementById("toggleBtn");
  const dispMeta = document.getElementById("dispMeta");
  const closedEl = document.getElementById("closed");
  const toastEl = document.getElementById("toast");

  let info = initial;
  let toastTimer = null;
  let wheelTimer = null;
  let wheelAcc = { x: 0, y: 0, dx: 0, dy: 0 };
  let closed = false;

  function toast(msg) {
    toastEl.textContent = msg;
    toastEl.classList.add("show");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => toastEl.classList.remove("show"), 1800);
  }

  function renderState() {
    const human = info.control === "human";
    ctrlPill.classList.toggle("human", human);
    ctrlPill.classList.toggle("offline", closed);
    wrap.classList.toggle("active", human && !closed);
    ctrlText.textContent = closed ? "Closed" : (human ? "You have control" : "Agent in control");
    toggleBtn.textContent = human ? "Hand back to agent" : "Take control";
    toggleBtn.classList.toggle("primary", !human);
    toggleBtn.disabled = closed;
    if (info.width && info.height) {
      dispMeta.textContent = "__HOSTNAME__ · " + dispId + " · " + info.width + "×" + info.height;
    }
    closedEl.classList.toggle("show", closed);
  }

  async function postJson(path, body) {
    const res = await fetch(path, {
      method: "POST",
      headers: { "content-type": "application/json", "accept": "application/json" },
      body: body ? JSON.stringify(body) : "{}",
    });
    if (!res.ok) {
      const err = await res.json().catch(() => ({}));
      throw new Error(err.error || ("HTTP " + res.status));
    }
    return res.json();
  }

  async function setControl(wantHuman) {
    toggleBtn.disabled = true;
    try {
      const data = await postJson(apiBase + "/" + (wantHuman ? "takeover" : "handback"));
      if (data.display) info = data.display;
      renderState();
      if (wantHuman) {
        stage.focus();
        toast("You have control — click or type on the screen");
      } else {
        toast("Handed back to agent");
      }
    } catch (e) {
      toast(e.message);
    } finally {
      toggleBtn.disabled = closed;
    }
  }

  toggleBtn.addEventListener("click", () => setControl(info.control !== "human"));

  function mapCoords(ev) {
    const rect = screen.getBoundingClientRect();
    if (!rect.width || !rect.height) return null;
    const rx = (ev.clientX - rect.left) / rect.width;
    const ry = (ev.clientY - rect.top) / rect.height;
    if (rx < 0 || rx > 1 || ry < 0 || ry > 1) return null;
    return {
      x: Math.round(rx * (info.width || screen.naturalWidth || 1280)),
      y: Math.round(ry * (info.height || screen.naturalHeight || 800)),
    };
  }

  function eventMods(ev) {
    const m = [];
    if (ev.shiftKey) m.push("shift");
    if (ev.ctrlKey) m.push("ctrl");
    if (ev.altKey) m.push("alt");
    if (ev.metaKey) m.push("cmd");
    return m;
  }

  async function ensureHuman() {
    if (closed) return false;
    if (info.control !== "human") {
      await setControl(true);
    }
    return info.control === "human";
  }

  async function sendInput(payload) {
    try {
      await postJson(apiBase + "/input", Object.assign({ human: true }, payload));
    } catch (e) {
      toast(e.message);
    }
  }

  screen.addEventListener("mousedown", async (ev) => {
    ev.preventDefault();
    stage.focus();
    const pt = mapCoords(ev);
    if (!pt) return;
    if (!(await ensureHuman())) return;
    const button = ev.button === 2 ? "right" : (ev.button === 1 ? "middle" : "left");
    const op = ev.detail >= 2 && button === "left" ? "double_click" : (button === "right" ? "right_click" : "click");
    sendInput({ op, x: pt.x, y: pt.y, button, modifiers: eventMods(ev) });
  });

  screen.addEventListener("contextmenu", (ev) => ev.preventDefault());

  screen.addEventListener("wheel", (ev) => {
    ev.preventDefault();
    const pt = mapCoords(ev);
    if (!pt || info.control !== "human") return;
    wheelAcc.x = pt.x;
    wheelAcc.y = pt.y;
    wheelAcc.dx += Math.round(ev.deltaX / 24);
    wheelAcc.dy += Math.round(ev.deltaY / 24);
    if (!wheelTimer) {
      wheelTimer = setTimeout(() => {
        const { x, y, dx, dy } = wheelAcc;
        wheelAcc = { x: 0, y: 0, dx: 0, dy: 0 };
        wheelTimer = null;
        if (dx || dy) sendInput({ op: "scroll", x, y, dx, dy });
      }, 60);
    }
  }, { passive: false });

  const SPECIAL_KEYS = {
    Enter: "enter",
    Backspace: "backspace",
    Tab: "tab",
    Escape: "escape",
    Delete: "delete",
    Home: "home",
    End: "end",
    PageUp: "pageup",
    PageDown: "pagedown",
    ArrowLeft: "left",
    ArrowRight: "right",
    ArrowUp: "up",
    ArrowDown: "down",
    " ": "space",
  };

  window.addEventListener("keydown", (ev) => {
    if (closed || info.control !== "human") return;
    if (ev.key === "Shift" || ev.key === "Control" || ev.key === "Alt" || ev.key === "Meta") return;

    const hasCmdMod = ev.metaKey || ev.ctrlKey || ev.altKey;
    const special = SPECIAL_KEYS[ev.key] || (/^F([1-9]|1[0-2])$/.test(ev.key) ? ev.key.toLowerCase() : null);

    if (special || hasCmdMod) {
      ev.preventDefault();
      const parts = [];
      if (ev.ctrlKey) parts.push("ctrl");
      if (ev.altKey) parts.push("alt");
      if (ev.metaKey) parts.push("cmd");
      if (ev.shiftKey && (special || hasCmdMod)) parts.push("shift");
      const token = special || (ev.key.length === 1 ? ev.key.toLowerCase() : null);
      if (!token) return;
      parts.push(token);
      sendInput({ op: "key", key: parts.join("+") });
      return;
    }

    if (ev.key.length === 1) {
      ev.preventDefault();
      sendInput({ op: "type", text: ev.key });
    }
  });

  window.addEventListener("paste", (ev) => {
    if (closed || info.control !== "human") return;
    const text = ev.clipboardData && ev.clipboardData.getData("text/plain");
    if (text) {
      ev.preventDefault();
      sendInput({ op: "type", text });
    }
  });

  function startStream() {
    screen.src = apiBase + "/stream?fps=6&t=" + Date.now();
  }

  screen.addEventListener("error", () => {
    if (!closed) setTimeout(startStream, 1200);
  });

  async function pollState() {
    try {
      const res = await fetch(apiBase, { headers: { accept: "application/json" } });
      if (res.status === 404) {
        closed = true;
        renderState();
        return;
      }
      if (res.ok) {
        const data = await res.json();
        if (data.display) {
          info = data.display;
          closed = false;
          renderState();
        }
      }
    } catch (_) {}
  }

  renderState();
  startStream();
  setInterval(pollState, 2000);
})();
</script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wants_html_prefers_browsers_over_json_clients() {
        assert!(wants_html(Some("text/html,application/xhtml+xml,*/*;q=0.8")));
        assert!(!wants_html(Some("application/json")));
        assert!(!wants_html(Some("*/*")));
        assert!(!wants_html(None));
        assert!(!wants_html(Some("application/json, text/html;q=0.5")));
    }

    #[test]
    fn escape_html_neutralizes_tags_and_quotes() {
        assert_eq!(escape_html("<a \"x\"&'y'>"), "&lt;a &quot;x&quot;&amp;&#39;y&#39;&gt;");
    }
}
