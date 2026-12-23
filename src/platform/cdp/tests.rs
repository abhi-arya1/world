use super::actions::run_web_action;
use super::transport::{
    http_request, percent_encode_url_query, ws_read_text_frame, ws_write_text_frame, CdpWs,
    ContextLost, IO_TIMEOUT,
};
use super::*;
use crate::types::Rect;
use anyhow::Result;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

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
