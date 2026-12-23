//! Zero-dependency loopback HTTP/1.1 and RFC 6455 WebSocket transport for CDP.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
pub(super) const IO_TIMEOUT: Duration = Duration::from_millis(1200);

/// Minimal loopback HTTP/1.1 request (GET or PUT) against 127.0.0.1:<port>.
/// Parses Content-Length and Transfer-Encoding: chunked so we return immediately
/// instead of waiting for Chrome's keep-alive socket timeout.
pub(super) fn http_request(port: u16, method: &str, path: &str) -> Result<(u16, String)> {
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
pub(super) fn percent_encode_url_query(s: &str) -> String {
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

pub(super) fn normalize_url_cmp(u: &str) -> String {
    u.trim().trim_end_matches('/').to_ascii_lowercase()
}

pub(super) fn is_blank_tab_url(u: &str) -> bool {
    let s = u.trim().to_ascii_lowercase();
    s.is_empty()
        || s == "about:blank"
        || s == "chrome://newtab/"
        || s == "chrome://newtab"
        || s == "chrome://new-tab-page/"
        || s == "chrome://new-tab-page"
}

pub(super) fn ws_path_from_target(t: &Value) -> Option<String> {
    let ws_url = t.get("webSocketDebuggerUrl").and_then(Value::as_str)?;
    let after_scheme = ws_url.strip_prefix("ws://").unwrap_or(ws_url);
    let idx = after_scheme.find('/')?;
    Some(after_scheme[idx..].to_string())
}

pub(super) fn list_page_targets(port: u16) -> Result<Vec<Value>> {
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
pub(super) fn navigate_target_ws(port: u16, target: &Value, url: &str) -> Result<()> {
    if let Some(id) = target.get("id").and_then(Value::as_str) {
        let _ = http_request(port, "GET", &format!("/json/activate/{id}"));
    }
    let ws_path = ws_path_from_target(target)
        .ok_or_else(|| anyhow!("target missing webSocketDebuggerUrl"))?;
    let mut ws = CdpWs::connect(port, &ws_path)?;
    ws.call("Page.navigate", serde_json::json!({ "url": url }))?;
    Ok(())
}


/// Pick the best page target from `/json/list`, matching active window title when possible.
pub(super) fn pick_page_ws_path(port: u16, active_title: Option<&str>) -> Result<String> {
    pick_page_ws_path_inner(port, active_title, false)
}

pub(super) fn pick_page_ws_path_inner(port: u16, active_title: Option<&str>, strict_multi_tab: bool) -> Result<String> {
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
pub(super) struct ContextLost(pub(super) String);

impl std::fmt::Display for ContextLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CDP Runtime.evaluate error: {}", self.0)
    }
}

impl std::error::Error for ContextLost {}

/// Minimal RFC 6455 loopback WebSocket session for multi-command CDP calls.
pub(super) struct CdpWs {
    pub(super) stream: TcpStream,
    pub(super) reader: BufReader<TcpStream>,
    pub(super) next_id: u64,
}

impl CdpWs {
    pub(super) fn connect(port: u16, ws_path: &str) -> Result<Self> {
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

    pub(super) fn call(&mut self, method: &str, params: Value) -> Result<Value> {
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

    pub(super) fn eval_json(&mut self, expression: &str, user_gesture: bool) -> Result<Value> {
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
pub(super) fn ws_eval_json(port: u16, ws_path: &str, expression: &str, user_gesture: bool) -> Result<Value> {
    let mut ws = CdpWs::connect(port, ws_path)?;
    ws.eval_json(expression, user_gesture)
}

pub(super) fn ws_write_text_frame(w: &mut impl Write, data: &[u8]) -> Result<()> {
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

pub(super) fn ws_read_text_frame(r: &mut impl Read) -> Result<String> {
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

