//! Minimal, optional Chrome DevTools Protocol (CDP) fallback bridge.
//!
//! Only activates when a running Chromium-family browser explicitly exposes
//! `--remote-debugging-port=<port>` (auto-detected from process command lines).
//! Zero external crates: uses plain loopback TCP for HTTP/1.1 and RFC 6455 WebSocket.
//!
//! Chrome integration:
//! 1. Opening URLs via `/json/new?<url>` (or `Target.createTarget`) when Chrome's SingletonLock blocks `--new-tab`.
//! 2. DOM/ARIA control fallback for `world ax` when OS accessibility (e.g. AT-SPI2) is unavailable or empty.
//! 3. Pressing a `cdp:<idx>` control via `world ax --press`.
//! 4. Explicit selector-based fill, click and wait steps on the focused page.

use crate::types::{ControlInfo, Rect, WindowInfo};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
const IO_TIMEOUT: Duration = Duration::from_millis(1200);

/// Extract `--remote-debugging-port=<N>` from a process's argv slice.
pub fn parse_debugging_port_from_args(args: &[String]) -> Option<u16> {
    let mut i = 0;
    while i < args.len() {
        if let Some(val) = args[i].strip_prefix("--remote-debugging-port=") {
            if let Ok(p) = val.trim().parse::<u16>() {
                if p > 0 {
                    return Some(p);
                }
            }
        } else if args[i] == "--remote-debugging-port" && i + 1 < args.len() {
            if let Ok(p) = args[i + 1].trim().parse::<u16>() {
                if p > 0 {
                    return Some(p);
                }
            }
        }
        i += 1;
    }
    None
}

/// Detect a localhost CDP port from a specific PID (Linux `/proc/<pid>/cmdline`,
/// macOS `ps -o command= -p <pid>`) or from any Chromium window in `wins`.
pub fn detect_port_for_windows(target_pid: Option<u32>, wins: &[WindowInfo]) -> Option<u16> {
    if let Some(pid) = target_pid {
        if pid > 0 {
            if let Some(p) = port_for_pid(pid) {
                return Some(p);
            }
        }
    }
    for w in wins {
        if w.pid > 0 && is_chromium_app(&w.app) {
            if let Some(p) = port_for_pid(w.pid) {
                return Some(p);
            }
        }
    }
    // Scan /proc on Linux in case the browser window PID is a helper or parent mismatch
    #[cfg(target_os = "linux")]
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            if let Some(args) = read_pid_cmdline(pid) {
                let is_browser = args.first().is_some_and(|b| {
                    let lc = b.to_ascii_lowercase();
                    lc.contains("chrome") || lc.contains("chromium") || lc.contains("brave") || lc.contains("msedge")
                });
                if is_browser {
                    if let Some(p) = parse_debugging_port_from_args(&args) {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

pub fn is_chromium_app(app: &str) -> bool {
    let lc = app.trim().to_ascii_lowercase();
    lc.contains("chrome")
        || lc.contains("chromium")
        || lc.contains("brave")
        || lc.contains("msedge")
        || lc.contains("microsoft edge")
        || lc.contains("vivaldi")
        || lc == "edge"
        || lc == "edge.exe"
        || lc == "arc"
        || lc == "arc.exe"
        || lc.starts_with("arc ")
}

fn port_for_pid(pid: u32) -> Option<u16> {
    if let Some(args) = read_pid_cmdline(pid) {
        if let Some(p) = parse_debugging_port_from_args(&args) {
            return Some(p);
        }
    }
    // Walk up to 4 ancestor PIDs within the same process tree (handles Linux Snap/Flatpak/helper PIDs)
    #[cfg(target_os = "linux")]
    {
        let mut cur = pid;
        for _ in 0..4 {
            let Some(ppid) = read_linux_ppid(cur) else { break };
            if ppid <= 1 || ppid == cur { break; }
            if let Some(args) = read_pid_cmdline(ppid) {
                if let Some(p) = parse_debugging_port_from_args(&args) {
                    return Some(p);
                }
            }
            cur = ppid;
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_linux_ppid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(") ")?.1;
    // Fields after ") ": state(0) ppid(1) ...
    after_comm.split_whitespace().nth(1)?.parse::<u32>().ok()
}

#[cfg(target_os = "linux")]
fn read_pid_cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    // Chromium/Electron on Linux often rewrite argv in-place with ASCII spaces instead of NUL
    // separators, leaving the entire command line inside a single NUL-delimited token.
    // Split on NUL first, and if a token contains "--remote-debugging-port" alongside spaces,
    // also split whitespace tokens so flag parsing works reliably on real Chrome processes.
    let mut args: Vec<String> = Vec::new();
    for part in raw.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let s = String::from_utf8_lossy(part);
        if s.contains(' ') && s.contains("--") {
            for tok in s.split_whitespace() {
                args.push(tok.to_string());
            }
        } else {
            args.push(s.into_owned());
        }
    }
    (!args.is_empty()).then_some(args)
}

#[cfg(target_os = "macos")]
fn read_pid_cmdline(pid: u32) -> Option<Vec<String>> {
    let out = std::process::Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let args: Vec<String> = s.split_whitespace().map(str::to_string).collect();
    (!args.is_empty()).then_some(args)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read_pid_cmdline(_pid: u32) -> Option<Vec<String>> {
    None
}

/// Minimal loopback HTTP/1.1 request (GET or PUT) against 127.0.0.1:<port>.
/// Parses Content-Length and Transfer-Encoding: chunked so we return immediately
/// instead of waiting for Chrome's keep-alive socket timeout.
fn http_request(port: u16, method: &str, path: &str) -> Result<(u16, String)> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
        .with_context(|| format!("CDP connect 127.0.0.1:{port} failed"))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    if reader.read_line(&mut status_line)? == 0 {
        bail!("empty HTTP response from CDP");
    }
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(|| anyhow!("invalid HTTP status line from CDP: {}", status_line.trim()))?;

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_length = val.parse::<usize>().ok();
            } else if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
        }
    }

    let body_bytes = if chunked {
        let mut out = Vec::new();
        loop {
            let mut size_line = String::new();
            if reader.read_line(&mut size_line)? == 0 {
                break;
            }
            let hex = size_line.split(';').next().unwrap_or("").trim();
            let chunk_len = usize::from_str_radix(hex, 16)
                .with_context(|| format!("invalid CDP chunk size {hex:?}"))?;
            if chunk_len == 0 {
                break;
            }
            let mut chunk = vec![0u8; chunk_len];
            reader.read_exact(&mut chunk)?;
            out.extend_from_slice(&chunk);
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
        }
        out
    } else if let Some(len) = content_length {
        if len > 16 * 1024 * 1024 {
            bail!("CDP HTTP response too large ({len} bytes)");
        }
        let mut out = vec![0u8; len];
        reader.read_exact(&mut out)?;
        out
    } else {
        let mut out = Vec::new();
        let _ = reader.read_to_end(&mut out);
        out
    };

    Ok((status, String::from_utf8_lossy(&body_bytes).into_owned()))
}

#[allow(dead_code)]
fn percent_encode_url_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' | b'/' | b'?' | b'&' | b'=' | b'#' | b'%' | b'+' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn normalize_url_cmp(u: &str) -> String {
    u.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn is_blank_tab_url(u: &str) -> bool {
    let s = u.trim().to_ascii_lowercase();
    s.is_empty()
        || s == "about:blank"
        || s == "chrome://newtab/"
        || s == "chrome://newtab"
        || s == "chrome://new-tab-page/"
        || s == "chrome://new-tab-page"
}

fn ws_path_from_target(t: &Value) -> Option<String> {
    let ws_url = t.get("webSocketDebuggerUrl").and_then(Value::as_str)?;
    let after_scheme = ws_url.strip_prefix("ws://").unwrap_or(ws_url);
    let idx = after_scheme.find('/')?;
    Some(after_scheme[idx..].to_string())
}

fn list_page_targets(port: u16) -> Result<Vec<Value>> {
    let (status, body) = http_request(port, "GET", "/json/list")?;
    if !(200..300).contains(&status) {
        bail!("CDP /json/list returned HTTP {status}");
    }
    let targets: Vec<Value> = serde_json::from_str(&body).context("invalid CDP /json/list JSON")?;
    Ok(targets
        .into_iter()
        .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
        .filter(|t| t.get("webSocketDebuggerUrl").and_then(Value::as_str).is_some())
        .filter(|t| {
            let u = t.get("url").and_then(Value::as_str).unwrap_or("");
            !u.starts_with("devtools://") && !u.starts_with("chrome-extension://")
        })
        .collect())
}

/// Navigate an existing page target via `Page.navigate` and activate it.
fn navigate_target_ws(port: u16, target: &Value, url: &str) -> Result<()> {
    if let Some(id) = target.get("id").and_then(Value::as_str) {
        let _ = http_request(port, "GET", &format!("/json/activate/{id}"));
    }
    let ws_path = ws_path_from_target(target)
        .ok_or_else(|| anyhow!("target missing webSocketDebuggerUrl"))?;
    let mut ws = CdpWs::connect(port, &ws_path)?;
    ws.call("Page.navigate", serde_json::json!({ "url": url }))?;
    Ok(())
}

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

/// Pick the best page target from `/json/list`, matching active window title when possible.
fn pick_page_ws_path(port: u16, active_title: Option<&str>) -> Result<String> {
    pick_page_ws_path_inner(port, active_title, false)
}

fn pick_page_ws_path_inner(port: u16, active_title: Option<&str>, strict_multi_tab: bool) -> Result<String> {
    let (status, body) = http_request(port, "GET", "/json/list")?;
    if !(200..300).contains(&status) {
        bail!("CDP /json/list returned HTTP {status}");
    }
    let targets: Vec<Value> = serde_json::from_str(&body).context("invalid CDP /json/list JSON")?;
    let pages: Vec<&Value> = targets
        .iter()
        .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
        .filter(|t| t.get("webSocketDebuggerUrl").and_then(Value::as_str).is_some())
        .filter(|t| {
            let u = t.get("url").and_then(Value::as_str).unwrap_or("");
            !u.starts_with("devtools://") && !u.starts_with("chrome-extension://")
        })
        .collect();
    if pages.is_empty() {
        bail!("no inspectable CDP page targets on port {port}");
    }
    let title_lc = active_title.unwrap_or("").trim().to_ascii_lowercase();
    // Strip common browser window suffixes (" - Google Chrome", " - Chromium", etc.) before matching
    let stripped_title = title_lc
        .rsplit_once(" - ")
        .map(|(head, _)| head.trim())
        .unwrap_or(title_lc.as_str());
    let generic_title = stripped_title.is_empty()
        || stripped_title == "untitled"
        || stripped_title == "new tab"
        || stripped_title == "about:blank";
    let matched = if generic_title {
        None
    } else {
        pages.iter().find(|t| {
            let pt = t.get("title").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
            !pt.is_empty()
                && (title_lc.contains(&pt) || pt.contains(stripped_title) || stripped_title.contains(&pt))
        })
    };
    let chosen = match matched {
        Some(t) => t,
        None if strict_multi_tab && pages.len() > 1 && !generic_title => {
            bail!(
                "ambiguous CDP targets ({} open pages) and none matched active window title {:?}",
                pages.len(),
                active_title.unwrap_or("")
            );
        }
        None => pages
            .iter()
            .find(|t| {
                let u = t.get("url").and_then(Value::as_str).unwrap_or("");
                !is_blank_tab_url(u)
            })
            .unwrap_or(&pages[0]),
    };

    let ws_url = chosen
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing webSocketDebuggerUrl"))?;
    // Extract path from ws://127.0.0.1:<port>/devtools/page/<id>
    let after_scheme = ws_url.strip_prefix("ws://").unwrap_or(ws_url);
    let idx = after_scheme
        .find('/')
        .ok_or_else(|| anyhow!("malformed CDP websocket URL {ws_url:?}"))?;
    Ok(after_scheme[idx..].to_string())
}

// A protocol error during navigation is distinct from a JS exception in the page.
// Only a read-only web_wait may retry it, never a click, fill or key dispatch.
#[derive(Debug)]
struct ContextLost(String);

impl std::fmt::Display for ContextLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CDP Runtime.evaluate error: {}", self.0)
    }
}

impl std::error::Error for ContextLost {}

/// Minimal RFC 6455 loopback WebSocket session for multi-command CDP calls.
struct CdpWs {
    stream: TcpStream,
    reader: BufReader<TcpStream>,
    next_id: u64,
}

impl CdpWs {
    fn connect(port: u16, ws_path: &str) -> Result<Self> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .with_context(|| format!("CDP ws connect 127.0.0.1:{port} failed"))?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

        // Standard RFC 6455 upgrade (fixed 16-byte nonce base64 is fine on loopback)
        let upgrade = format!(
            "GET {ws_path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(upgrade.as_bytes())?;
        stream.flush()?;

        let mut reader = BufReader::new(stream.try_clone()?);
        let mut status_line = String::new();
        reader.read_line(&mut status_line)?;
        if !status_line.contains("101") {
            bail!("CDP WebSocket handshake failed: {}", status_line.trim());
        }
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            if line == "\r\n" || line == "\n" || line.is_empty() {
                break;
            }
        }

        Ok(Self {
            stream,
            reader,
            next_id: 1,
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::json!({
            "id": id,
            "method": method,
            "params": params
        })
        .to_string();
        ws_write_text_frame(&mut self.stream, payload.as_bytes())?;

        for _ in 0..64 {
            let text = ws_read_text_frame(&mut self.reader)?;
            if let Ok(msg) = serde_json::from_str::<Value>(&text) {
                if msg.get("id").and_then(Value::as_u64) == Some(id) {
                    if let Some(err) = msg.get("error") {
                        if method == "Runtime.evaluate" {
                            let msg = err["message"].as_str().unwrap_or_default();
                            if msg.contains("Execution context was destroyed")
                                || msg.contains("Cannot find context with specified id")
                                || msg.contains("Inspected target navigated or closed")
                            {
                                return Err(ContextLost(msg.to_owned()).into());
                            }
                        }
                        bail!("CDP {method} error: {err}");
                    }
                    return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        }
        bail!("CDP {method} returned no matching response")
    }

    fn eval_json(&mut self, expression: &str, user_gesture: bool) -> Result<Value> {
        let res = self.call(
            "Runtime.evaluate",
            serde_json::json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": false,
                "userGesture": user_gesture
            }),
        )?;
        if let Some(details) = res.get("exceptionDetails") {
            let message = details.pointer("/exception/description")
                .or_else(|| details.pointer("/exception/value"))
                .or_else(|| details.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("unknown exception");
            bail!("CDP Runtime.evaluate JavaScript exception: {message}");
        }
        Ok(res.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }
}

/// Minimal RFC 6455 client over loopback TCP for a single CDP Runtime.evaluate call.
fn ws_eval_json(port: u16, ws_path: &str, expression: &str, user_gesture: bool) -> Result<Value> {
    let mut ws = CdpWs::connect(port, ws_path)?;
    ws.eval_json(expression, user_gesture)
}

fn ws_write_text_frame(w: &mut impl Write, data: &[u8]) -> Result<()> {
    let mut frame = Vec::with_capacity(data.len() + 14);
    frame.push(0x81); // FIN + text opcode
    let mask = [0x37u8, 0xFA, 0x21, 0x3D];
    let len = data.len();
    if len < 126 {
        frame.push(0x80 | (len as u8));
    } else if len <= 0xFFFF {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &b) in data.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    w.write_all(&frame)?;
    w.flush()?;
    Ok(())
}

fn ws_read_text_frame(r: &mut impl Read) -> Result<String> {
    let mut assembled = Vec::new();
    loop {
        let mut hdr = [0u8; 2];
        r.read_exact(&mut hdr)?;
        let fin = (hdr[0] & 0x80) != 0;
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        let mut len = u64::from(hdr[1] & 0x7F);
        if len == 126 {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            len = u64::from(u16::from_be_bytes(b));
        } else if len == 127 {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            len = u64::from_be_bytes(b);
        }
        if len > 8 * 1024 * 1024 {
            bail!("CDP WebSocket frame too large ({len} bytes)");
        }
        let mut mask_key = [0u8; 4];
        if masked {
            r.read_exact(&mut mask_key)?;
        }
        let mut buf = vec![0u8; len as usize];
        r.read_exact(&mut buf)?;
        if masked {
            for (i, b) in buf.iter_mut().enumerate() {
                *b ^= mask_key[i & 3];
            }
        }
        match opcode {
            0x8 => bail!("CDP WebSocket closed"),
            0x9 | 0xA => continue, // ignore ping/pong
            0x0 | 0x1 | 0x2 => {
                assembled.extend_from_slice(&buf);
                if fin {
                    return Ok(String::from_utf8_lossy(&assembled).into_owned());
                }
            }
            _ => continue,
        }
    }
}

/// Poll `http://127.0.0.1:<port>/json/version` until CDP responds with HTTP 2xx or `timeout` elapses.
#[allow(dead_code)]
pub fn wait_for_port(port: u16, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let Ok((status, _)) = http_request(port, "GET", "/json/version") {
            if (200..300).contains(&status) {
                return true;
            }
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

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

fn dispatch_click(ws: &mut CdpWs, x: f64, y: f64) -> Result<()> {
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

fn run_web_action(ws: &mut CdpWs, step: &crate::types::Step) -> Result<()> {
    use crate::types::Step;
    use serde_json::json;
    let (selector, op) = match step {
        Step::WebClick { selector } => (selector, "click"),
        Step::WebFill { selector, .. } => (selector, "fill"),
        Step::WebWait { selector, .. } => (selector, "wait"),
        _ => bail!("expected a web step"),
    };
    // Never interpolate raw selectors or field contents into JavaScript.
    let probe = format!("{}({}, '{}')", include_str!("web_probe.js"), serde_json::to_string(selector)?, op);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remote_debugging_port_variants() {
        let a = vec![
            "/usr/bin/google-chrome".into(),
            "--remote-debugging-port=9222".into(),
        ];
        assert_eq!(parse_debugging_port_from_args(&a), Some(9222));

        let b = vec![
            "chromium".into(),
            "--remote-debugging-port".into(),
            "9333".into(),
        ];
        assert_eq!(parse_debugging_port_from_args(&b), Some(9333));

        let c = vec!["chromium".into(), "--remote-debugging-port=0".into()];
        assert_eq!(parse_debugging_port_from_args(&c), None);

        let d = vec!["chromium".into(), "--new-tab".into()];
        assert_eq!(parse_debugging_port_from_args(&d), None);

        // Space-joined single token (how Linux Chromium rewrites /proc/<pid>/cmdline)
        let raw_cmdline = "/opt/google/chrome/chrome --no-sandbox --remote-debugging-port=19222 --user-data-dir=/tmp/p";
        let split_args: Vec<String> = raw_cmdline.split_whitespace().map(str::to_string).collect();
        assert_eq!(parse_debugging_port_from_args(&split_args), Some(19222));
    }

    #[test]
    fn percent_encodes_spaces_and_keeps_url_delimiters() {
        assert_eq!(
            percent_encode_url_query("https://example.com/a b?q=1&x=2#top"),
            "https://example.com/a%20b?q=1&x=2#top"
        );
    }

    #[test]
    fn cdp_http_open_and_ws_list_controls_roundtrip() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        listener.set_nonblocking(true).unwrap();
        let handle = std::thread::spawn(move || {
            let mut has_tab = false;
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < deadline && stop_rx.try_recv().is_err() {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let _ = s.set_nonblocking(false);
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                        break;
                    }
                }
                if req_line.starts_with("PUT /json/new?") {
                    has_tab = true;
                    let body = r#"{"id":"tab1","url":"https://example.com"}"#;
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
                } else if req_line.starts_with("GET /json/activate/tab1") {
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK");
                } else if req_line.starts_with("GET /json/list") {
                    let body = if has_tab {
                        format!(
                            r#"[{{"id":"tab1","type":"page","title":"Demo","url":"https://example.com","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/tab1"}}]"#
                        )
                    } else {
                        "[]".to_string()
                    };
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
                } else if req_line.starts_with("GET /devtools/page/tab1") {
                    let _ = write!(
                        s,
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
                    );
                    let _ = s.flush();
                    let req_msg = ws_read_text_frame(&mut reader).unwrap_or_default();
                    let reply = if req_msg.contains("readyState") {
                        r#"{"id":1,"result":{"result":{"type":"object","value":{"state":"complete","href":"https://example.com","len":12,"kids":2}}}}"#
                    } else {
                        r#"{"id":1,"result":{"result":{"type":"object","value":[{"id":"cdp:0","role":"button","name":"Submit","enabled":true,"focused":false,"x":120,"y":240,"w":80,"h":32}]}}}"#
                    };
                    let bytes = reply.as_bytes();
                    let mut frame = vec![0x81u8];
                    if bytes.len() < 126 {
                        frame.push(bytes.len() as u8);
                    } else {
                        frame.push(126);
                        frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
                    }
                    frame.extend_from_slice(bytes);
                    let _ = s.write_all(&frame);
                    let _ = s.flush();
                }
            }
        });

        let opened = open_url(port, "https://example.com").unwrap();
        assert!(opened.contains("via CDP"));
        let (controls, note) = list_controls(port, None, Some("sub")).unwrap();
        assert_eq!(controls.len(), 1);
        assert_eq!(controls[0].id, "cdp:0");
        assert_eq!(controls[0].name, "Submit");
        assert_eq!(controls[0].bounds, Some(Rect { x: 120, y: 240, w: 80, h: 32 }));
        assert!(note.contains("Chrome CDP"));
        let (url, title) = read_page_meta(port, None).unwrap();
        assert_eq!(url, "https://example.com");
        assert_eq!(title, "Demo");
        let _ = stop_tx.send(());
        let _ = handle.join();
    }

    #[test]
    fn cdp_open_url_reuses_about_blank_via_page_navigate() {
        use std::net::TcpListener;
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let saw_navigate = Arc::new(AtomicBool::new(false));
        let saw_new = Arc::new(AtomicBool::new(false));
        let saw_nav_srv = saw_navigate.clone();
        let saw_new_srv = saw_new.clone();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

        let handle = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < deadline && stop_rx.try_recv().is_err() {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let _ = s.set_nonblocking(false);
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                        break;
                    }
                }
                if req_line.starts_with("PUT /json/new") || req_line.starts_with("GET /json/new") {
                    saw_new_srv.store(true, Ordering::SeqCst);
                    let _ = write!(s, "HTTP/1.1 500 Err\r\nContent-Length: 3\r\n\r\nERR");
                } else if req_line.starts_with("GET /json/activate/blank1") {
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK");
                } else if req_line.starts_with("GET /json/list") {
                    let navigated = saw_nav_srv.load(Ordering::SeqCst);
                    let (url, title) = if navigated {
                        ("http://127.0.0.1:4191/", "Fern Signup")
                    } else {
                        ("about:blank", "")
                    };
                    let body = format!(
                        r#"[{{"id":"blank1","type":"page","title":"{title}","url":"{url}","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/blank1"}}]"#
                    );
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
                } else if req_line.starts_with("GET /devtools/page/blank1") {
                    let _ = write!(
                        s,
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
                    );
                    let _ = s.flush();
                    let req_msg = ws_read_text_frame(&mut reader).unwrap_or_default();
                    let reply = if req_msg.contains("Page.navigate") {
                        saw_nav_srv.store(true, Ordering::SeqCst);
                        r#"{"id":1,"result":{"frameId":"f1"}}"#
                    } else {
                        r#"{"id":1,"result":{"result":{"type":"object","value":{"state":"complete","href":"http://127.0.0.1:4191/","len":25,"kids":3}}}}"#
                    };
                    let bytes = reply.as_bytes();
                    let mut frame = vec![0x81u8];
                    if bytes.len() < 126 {
                        frame.push(bytes.len() as u8);
                    } else {
                        frame.push(126);
                        frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
                    }
                    frame.extend_from_slice(bytes);
                    let _ = s.write_all(&frame);
                    let _ = s.flush();
                }
            }
        });

        let msg = open_url(port, "http://127.0.0.1:4191").unwrap();
        assert!(msg.contains("navigated"), "got: {msg}");
        assert!(saw_navigate.load(Ordering::SeqCst));
        assert!(!saw_new.load(Ordering::SeqCst), "should reuse about:blank instead of calling /json/new");
        let _ = stop_tx.send(());
        let _ = handle.join();
    }

    #[test]
    fn cdp_http_content_length_does_not_block_on_keepalive() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut reader = BufReader::new(s.try_clone().unwrap());
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                        break;
                    }
                }
                let body = r#"[{"id":"t1"}]"#;
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.flush();
                // Hold the socket open like Chrome does until the client finishes!
                let _ = done_rx.recv_timeout(Duration::from_secs(2));
            }
        });
        let t0 = std::time::Instant::now();
        let (status, body) = http_request(port, "GET", "/json/list").unwrap();
        let elapsed = t0.elapsed();
        let _ = done_tx.send(());
        let _ = handle.join();
        assert_eq!(status, 200);
        assert_eq!(body, r#"[{"id":"t1"}]"#);
        assert!(elapsed < Duration::from_millis(250), "http_request stalled {elapsed:?} on keep-alive");
    }

    // Drive the same WebSocket command loop as Chrome without a browser or display.
    fn probe_result(value: Value) -> Value {
        serde_json::json!({"result":{"result":{"value":value}}})
    }

    fn web_action_trace(step: crate::types::Step, probes: Vec<Value>) -> (Result<()>, Vec<Value>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
        let mut ws = CdpWs {
            reader: BufReader::new(stream.try_clone().unwrap()),
            stream,
            next_id: 1,
        };
        let handle = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut probes = probes.into_iter();
            let mut trace = vec![];
            while let Ok(frame) = ws_read_text_frame(&mut peer) {
                let request: Value = serde_json::from_str(&frame).unwrap();
                let mut response = if request["method"] == "Runtime.evaluate" {
                    probes.next().unwrap_or_else(|| probe_result(Value::Null))
                } else {
                    serde_json::json!({"result":{}})
                };
                response["id"] = request["id"].clone();
                ws_write_text_frame(&mut peer, response.to_string().as_bytes()).unwrap();
                trace.push(request);
            }
            trace
        });
        let result = run_web_action(&mut ws, &step);
        drop(ws);
        (result, handle.join().unwrap())
    }

    #[test]
    fn web_fill_retries_only_the_probe_and_submits_once() {
        let selector = r#"input[name="query"]"#;
        let step = crate::types::Step::WebFill {
            selector: selector.into(),
            text: "café 日本".into(),
            enter: true,
        };
        let (result, trace) = web_action_trace(step, vec![probe_result(Value::Null), probe_result(Value::Bool(true))]);
        result.unwrap();
        assert_eq!(trace.len(), 5);
        assert_eq!(trace[0]["method"], "Runtime.evaluate");
        assert_eq!(trace[1]["method"], "Runtime.evaluate");
        let js = trace[0]["params"]["expression"].as_str().unwrap();
        assert!(js.contains(&serde_json::to_string(selector).unwrap()));
        assert!(!js.contains("café"));
        assert_eq!(trace[2]["method"], "Input.insertText");
        assert_eq!(trace[2]["params"]["text"], "café 日本");
        assert_eq!(trace[3]["params"]["type"], "keyDown");
        assert_eq!(trace[3]["params"]["key"], "Enter");
        assert_eq!(trace[4]["params"]["type"], "keyUp");
    }

    #[test]
    fn web_click_does_not_send_input_on_ambiguous_match() {
        let step = crate::types::Step::WebClick { selector: "button".into() };
        let (result, trace) = web_action_trace(step, vec![probe_result(Value::from("ambiguous selector"))]);
        assert!(result.unwrap_err().to_string().contains("ambiguous selector"));
        assert_eq!(trace.len(), 1);
    }

    #[test]
    fn web_wait_recovers_during_navigation_but_click_does_not_replay() {
        let lost = serde_json::json!({"error":{"code":-32000,"message":"Execution context was destroyed."}});
        let step = crate::types::Step::WebWait { selector: "#ready".into(), timeout_ms: 1_000 };
        let (result, trace) = web_action_trace(step, vec![lost.clone(), probe_result(Value::Bool(true))]);
        result.unwrap();
        assert_eq!(trace.len(), 2);

        let click = crate::types::Step::WebClick { selector: "#go".into() };
        let (result, trace) = web_action_trace(click, vec![lost]);
        assert!(result.unwrap_err().is::<ContextLost>());
        assert_eq!(trace.len(), 1);
    }

    #[test]
    fn web_wait_surfaces_js_exceptions_without_retrying() {
        let step = crate::types::Step::WebWait { selector: "input".into(), timeout_ms: 500 };
        let thrown = serde_json::json!({"result":{"exceptionDetails":{
            "text":"Uncaught","exception":{"description":"TypeError: checkVisibility is not a function"}
        }}});
        let (result, trace) = web_action_trace(step, vec![thrown]);
        assert!(result.unwrap_err().to_string().contains("TypeError: checkVisibility"));
        assert_eq!(trace.len(), 1);
    }

    #[test]
    fn web_wait_bounds_retries_with_the_requested_timeout() {
        let step = crate::types::Step::WebWait { selector: "#absent".into(), timeout_ms: 1 };
        let (result, _) = web_action_trace(step, vec![]);
        assert!(result.unwrap_err().to_string().contains("after 50ms"));
    }

    #[test]
    fn cdp_press_control_dispatches_trusted_mouse_events() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
        let handle = std::thread::spawn(move || {
            let mut methods = Vec::new();
            for _ in 0..2 {
                let Ok((mut s, _)) = listener.accept() else { break };
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                        break;
                    }
                }
                if req_line.starts_with("GET /json/list") {
                    let body = format!(
                        r#"[{{"id":"tab1","type":"page","title":"Demo","url":"https://example.com","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/tab1"}}]"#
                    );
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
                } else if req_line.starts_with("GET /devtools/page/tab1") {
                    let _ = write!(
                        s,
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
                    );
                    let _ = s.flush();
                    for _ in 0..4 {
                        let Ok(frame_txt) = ws_read_text_frame(&mut reader) else { break };
                        let req: Value = serde_json::from_str(&frame_txt).unwrap();
                        let id = req.get("id").and_then(Value::as_u64).unwrap();
                        let method = req.get("method").and_then(Value::as_str).unwrap().to_string();
                        let etype = req.pointer("/params/type").and_then(Value::as_str).unwrap_or("");
                        methods.push(if etype.is_empty() { method.clone() } else { format!("{method}:{etype}") });
                        let reply = if method == "Runtime.evaluate" {
                            serde_json::json!({
                                "id": id,
                                "result": { "result": { "type": "object", "value": { "found": true, "hasRect": true, "x": 150.5, "y": 220.0 } } }
                            }).to_string()
                        } else {
                            serde_json::json!({ "id": id, "result": {} }).to_string()
                        };
                        let bytes = reply.as_bytes();
                        let mut frame = vec![0x81u8];
                        if bytes.len() < 126 {
                            frame.push(bytes.len() as u8);
                        } else {
                            frame.push(126);
                            frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
                        }
                        frame.extend_from_slice(bytes);
                        let _ = s.write_all(&frame);
                        let _ = s.flush();
                    }
                }
            }
            let _ = tx.send(methods);
        });

        let ok = press_control(port, None, "cdp:2").unwrap();
        assert!(ok);
        let _ = handle.join();
        let seq = rx.recv().unwrap();
        assert_eq!(
            seq,
            vec![
                "Runtime.evaluate",
                "Input.dispatchMouseEvent:mouseMoved",
                "Input.dispatchMouseEvent:mousePressed",
                "Input.dispatchMouseEvent:mouseReleased",
            ]
        );
    }

    #[test]
    fn is_chromium_app_avoids_arc_and_edge_substring_false_positives() {
        assert!(is_chromium_app("Google Chrome"));
        assert!(is_chromium_app("chromium-browser"));
        assert!(is_chromium_app("Brave Browser"));
        assert!(is_chromium_app("Microsoft Edge"));
        assert!(is_chromium_app("msedge"));
        assert!(is_chromium_app("Arc"));
        assert!(is_chromium_app("Vivaldi"));
        // Non-browser apps containing "arc" or "edge" substrings must NOT match
        assert!(!is_chromium_app("Search"));
        assert!(!is_chromium_app("Archive Utility"));
        assert!(!is_chromium_app("Archive Manager"));
        assert!(!is_chromium_app("Knowledge"));
        assert!(!is_chromium_app("Ledger Live"));
        assert!(!is_chromium_app("LibreOffice Calc"));
    }

    #[test]
    fn eval_on_port_and_wait_for_port_work_against_mock_cdp() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                let Ok((mut s, _)) = listener.accept() else { break };
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                        break;
                    }
                }
                if req_line.starts_with("GET /json/version") {
                    let body = r#"{"Browser":"Chrome/120"}"#;
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
                } else if req_line.starts_with("GET /json/list") {
                    let body = format!(
                        r#"[{{"id":"tab1","type":"page","title":"Demo","url":"https://example.com","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/tab1"}}]"#
                    );
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
                } else if req_line.starts_with("GET /devtools/page/tab1") {
                    let _ = write!(
                        s,
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
                    );
                    let _ = s.flush();
                    if let Ok(frame_txt) = ws_read_text_frame(&mut reader) {
                        let req: Value = serde_json::from_str(&frame_txt).unwrap();
                        let id = req.get("id").and_then(Value::as_u64).unwrap();
                        let reply = serde_json::json!({
                            "id": id,
                            "result": { "result": { "type": "number", "value": 42 } }
                        }).to_string();
                        let bytes = reply.as_bytes();
                        let mut frame = vec![0x81u8];
                        frame.push(bytes.len() as u8);
                        frame.extend_from_slice(bytes);
                        let _ = s.write_all(&frame);
                        let _ = s.flush();
                    }
                }
            }
        });

        assert!(wait_for_port(port, Duration::from_secs(1)));
        let val = eval_on_port(port, "21 * 2").unwrap();
        assert_eq!(val, serde_json::json!(42));
        let _ = handle.join();
    }
}
