//! Lightweight stdlib-only local TCP HTTP/CONNECT allowlist proxy for Scoped Displays.
//!
//! Bound to `127.0.0.1:0` (ephemeral port) for any virtual display created with non-empty
//! `policy.allow_domains`. Both Chrome (`--proxy-server=http://127.0.0.1:<port>`) and
//! display-scoped shell commands (`HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`) route through
//! this proxy so domain allowlists are enforced at the network egress layer.

use crate::display_policy::DisplayPolicy;
use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const FORBIDDEN_RESPONSE: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nBlocked by World display egress policy\n";

/// Callback invoked whenever the proxy blocks a request: `(display_id, target_host, reason)`.
pub type BlockCallback = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

/// Running local egress proxy handle; shuts down the listener cleanly when dropped.
pub struct EgressProxyHandle {
    port: u16,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl EgressProxyHandle {
    /// Start an allowlist proxy bound to `127.0.0.1:0` for `display_id`.
    pub fn start(
        display_id: String,
        policy: DisplayPolicy,
        on_block: Option<BlockCallback>,
    ) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .context("failed to bind display egress proxy on 127.0.0.1:0")?;
        let port = listener
            .local_addr()
            .context("failed to read egress proxy local_addr")?
            .port();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = shutdown.clone();
        let policy = Arc::new(policy);

        let accept_thread = thread::Builder::new()
            .name(format!("egress-proxy-{port}"))
            .spawn(move || {
                for incoming in listener.incoming() {
                    if shutdown_bg.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        if shutdown_bg.load(Ordering::SeqCst) {
                            break;
                        }
                        continue;
                    };
                    if shutdown_bg.load(Ordering::SeqCst) {
                        break;
                    }
                    let p = policy.clone();
                    let did = display_id.clone();
                    let cb = on_block.clone();
                    let _ = thread::Builder::new()
                        .name(format!("egress-conn-{port}"))
                        .spawn(move || {
                            let _ = handle_client(stream, &did, &p, cb.as_deref());
                        });
                }
            })
            .context("failed to spawn egress proxy accept thread")?;

        Ok(Self {
            port,
            shutdown,
            accept_thread: Some(accept_thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for EgressProxyHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        // Wake blocking `listener.incoming()` with a brief loopback connect.
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64) // CGNAT 100.64/10
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || ((v6.segments()[0] & 0xfe00) == 0xfc00) // unique local fc00::/7
                || ((v6.segments()[0] & 0xffc0) == 0xfe80) // link-local fe80::/10
        }
    }
}

fn host_is_local_or_private(host: &str) -> bool {
    let clean = host.trim().trim_matches('[').trim_matches(']').to_ascii_lowercase();
    if clean == "localhost" || clean.ends_with(".localhost") || clean.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = clean.parse::<IpAddr>() {
        return is_private_or_loopback_ip(ip);
    }
    false
}

/// Check whether `target_url` / `host` is allowed by `policy`.
/// Blocks non-allowlisted domains AND blocks loopback/private IPs unless explicitly allowlisted.
pub(crate) fn check_egress_target(
    policy: &DisplayPolicy,
    target_url: &str,
    host: &str,
) -> std::result::Result<(), String> {
    if !policy.allows_url(target_url) {
        return Err(policy
            .check_url(target_url)
            .err()
            .unwrap_or_else(|| format!("policy blocked domain '{host}'")));
    }
    // Even if `allow_domains` were empty (shouldn't happen when proxy is started),
    // never allow loopback/private targets unless explicitly listed in `allow_domains`.
    if host_is_local_or_private(host) && policy.allow_domains.is_empty() {
        return Err(format!("policy blocked local/private host '{host}'"));
    }
    Ok(())
}

fn resolve_and_check_addrs(
    policy: &DisplayPolicy,
    host: &str,
    port: u16,
) -> std::result::Result<Vec<SocketAddr>, String> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS resolution failed for {host}:{port}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("no addresses resolved for {host}:{port}"));
    }
    let explicitly_local = host_is_local_or_private(host);
    if !explicitly_local {
        for addr in &addrs {
            if is_private_or_loopback_ip(addr.ip()) {
                return Err(format!(
                    "policy blocked DNS rebind to private/loopback IP {} for host '{host}'",
                    addr.ip()
                ));
            }
        }
    }
    let _ = policy;
    Ok(addrs)
}

fn connect_first(addrs: &[SocketAddr]) -> std::io::Result<TcpStream> {
    let mut last_err = std::io::Error::new(std::io::ErrorKind::NotFound, "no addresses");
    for addr in addrs {
        match TcpStream::connect_timeout(addr, CONNECT_TIMEOUT) {
            Ok(s) => return Ok(s),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn send_blocked(
    stream: &mut TcpStream,
    display_id: &str,
    host: &str,
    reason: &str,
    on_block: Option<&(dyn Fn(&str, &str, &str) + Send + Sync)>,
) {
    if let Some(cb) = on_block {
        cb(display_id, host, reason);
    }
    let _ = stream.write_all(FORBIDDEN_RESPONSE);
    let _ = stream.flush();
}

fn read_http_head(stream: &mut TcpStream) -> std::io::Result<(Vec<u8>, usize)> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    loop {
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "HTTP header exceeds limit",
            ));
        }
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "client closed before headers completed",
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Ok((buf, pos + 4));
        }
    }
}

fn parse_authority(authority: &str, default_port: u16) -> Option<(String, u16)> {
    let a = authority.trim();
    if a.is_empty() {
        return None;
    }
    if let Some(rest) = a.strip_prefix('[') {
        let (ip, after) = rest.split_once(']')?;
        let port = if let Some(p) = after.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else {
            default_port
        };
        return Some((ip.to_string(), port));
    }
    if let Some((h, p)) = a.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return Some((h.to_string(), port));
        }
    }
    Some((a.to_string(), default_port))
}

fn parse_http_url(target: &str) -> Option<(String, u16, String)> {
    let rest = if target.len() >= 7 && target[..7].eq_ignore_ascii_case("http://") {
        &target[7..]
    } else if target.len() >= 8 && target[..8].eq_ignore_ascii_case("https://") {
        &target[8..]
    } else {
        return None;
    };
    let default_port = if target[..5].eq_ignore_ascii_case("https") { 443 } else { 80 };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, after)| after);
    let (host, port) = parse_authority(host_port, default_port)?;
    Some((host, port, path.to_string()))
}

fn handle_client(
    mut client: TcpStream,
    display_id: &str,
    policy: &DisplayPolicy,
    on_block: Option<&(dyn Fn(&str, &str, &str) + Send + Sync)>,
) -> std::io::Result<()> {
    let _ = client.set_read_timeout(Some(IO_TIMEOUT));
    let _ = client.set_write_timeout(Some(IO_TIMEOUT));

    let (raw, head_end) = read_http_head(&mut client)?;
    let head_str = String::from_utf8_lossy(&raw[..head_end]);
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let version = parts.next().unwrap_or("HTTP/1.1");

    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, port)) = parse_authority(target, 443) else {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return Ok(());
        };
        let check_url = format!("https://{host}:{port}/");
        if let Err(reason) = check_egress_target(policy, &check_url, &host) {
            send_blocked(&mut client, display_id, &host, &reason, on_block);
            return Ok(());
        }
        let addrs = match resolve_and_check_addrs(policy, &host, port) {
            Ok(a) => a,
            Err(reason) => {
                if reason.starts_with("policy blocked") {
                    send_blocked(&mut client, display_id, &host, &reason, on_block);
                } else {
                    let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n");
                }
                return Ok(());
            }
        };
        let upstream = match connect_first(&addrs) {
            Ok(s) => s,
            Err(_) => {
                let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n");
                return Ok(());
            }
        };
        let _ = upstream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = upstream.set_write_timeout(Some(IO_TIMEOUT));

        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
        client.flush()?;
        tunnel_bidirectional(client, upstream);
        return Ok(());
    }

    // Standard HTTP proxy request (GET http://host/path HTTP/1.1, etc.)
    let mut host_header: Option<String> = None;
    let mut kept_headers: Vec<&str> = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("host") {
                host_header = Some(v.trim().to_string());
            }
            if k.eq_ignore_ascii_case("proxy-connection") || k.eq_ignore_ascii_case("connection") {
                continue;
            }
        }
        kept_headers.push(line);
    }

    let (host, port, origin_path, check_url) = if let Some((h, p, path)) = parse_http_url(target) {
        (h, p, path, target.to_string())
    } else if let Some(ref hh) = host_header {
        let Some((h, p)) = parse_authority(hh, 80) else {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return Ok(());
        };
        let path = if target.starts_with('/') { target.to_string() } else { "/".to_string() };
        let url = format!("http://{h}:{p}{path}");
        (h, p, path, url)
    } else {
        let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
        return Ok(());
    };

    if let Err(reason) = check_egress_target(policy, &check_url, &host) {
        send_blocked(&mut client, display_id, &host, &reason, on_block);
        return Ok(());
    }

    let addrs = match resolve_and_check_addrs(policy, &host, port) {
        Ok(a) => a,
        Err(reason) => {
            if reason.starts_with("policy blocked") {
                send_blocked(&mut client, display_id, &host, &reason, on_block);
            } else {
                let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n");
            }
            return Ok(());
        }
    };

    let mut upstream = match connect_first(&addrs) {
        Ok(s) => s,
        Err(_) => {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n");
            return Ok(());
        }
    };
    let _ = upstream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = upstream.set_write_timeout(Some(IO_TIMEOUT));

    let mut forwarded = format!("{method} {origin_path} {version}\r\n");
    if host_header.is_none() {
        forwarded.push_str(&format!("Host: {host}:{port}\r\n"));
    }
    for h in kept_headers {
        forwarded.push_str(h);
        forwarded.push_str("\r\n");
    }
    forwarded.push_str("Connection: close\r\n\r\n");

    upstream.write_all(forwarded.as_bytes())?;
    if head_end < raw.len() {
        upstream.write_all(&raw[head_end..])?;
    }
    upstream.flush()?;

    // Copy any remaining request body if Content-Length was specified, then stream response back.
    if let Some(cl) = parse_content_length(&head_str) {
        let already = raw.len().saturating_sub(head_end);
        let remaining = cl.saturating_sub(already) as u64;
        if remaining > 0 {
            let mut limited = (&mut client).take(remaining);
            let _ = std::io::copy(&mut limited, &mut upstream);
            let _ = upstream.flush();
        }
    }

    let _ = std::io::copy(&mut upstream, &mut client);
    let _ = client.flush();
    Ok(())
}

fn parse_content_length(head: &str) -> Option<usize> {
    for line in head.split("\r\n").skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                return v.trim().parse::<usize>().ok();
            }
        }
    }
    None
}

fn tunnel_bidirectional(client: TcpStream, upstream: TcpStream) {
    let Ok(mut c_read) = client.try_clone() else { return };
    let Ok(mut u_write) = upstream.try_clone() else { return };
    let mut u_read = upstream;
    let mut c_write = client;

    let t = thread::spawn(move || {
        let _ = std::io::copy(&mut c_read, &mut u_write);
        let _ = u_write.shutdown(std::net::Shutdown::Write);
    });
    let _ = std::io::copy(&mut u_read, &mut c_write);
    let _ = c_write.shutdown(std::net::Shutdown::Write);
    let _ = t.join();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn send_raw_proxy_request(port: u16, req: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect proxy");
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn egress_proxy_blocks_disallowed_domains_for_http_and_connect() {
        let blocked_events: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_clone = blocked_events.clone();
        let policy = DisplayPolicy {
            allow_domains: vec!["example.com".into(), "news.ycombinator.com".into()],
            ..Default::default()
        };
        let proxy = EgressProxyHandle::start(
            "disp-test".into(),
            policy,
            Some(Arc::new(move |did, host, _reason| {
                ev_clone.lock().unwrap().push((did.to_string(), host.to_string()));
            })),
        )
        .expect("start proxy");

        // HTTP blocked: httpbin.org
        let r1 = send_raw_proxy_request(
            proxy.port(),
            "GET http://httpbin.org/get HTTP/1.1\r\nHost: httpbin.org\r\n\r\n",
        );
        assert!(r1.starts_with("HTTP/1.1 403 Forbidden"), "got: {r1}");
        assert!(r1.contains("Blocked by World display egress policy"), "got: {r1}");

        // HTTP blocked: spoofed suffix evilexample.com
        let r2 = send_raw_proxy_request(
            proxy.port(),
            "GET http://evilexample.com/ HTTP/1.1\r\nHost: evilexample.com\r\n\r\n",
        );
        assert!(r2.starts_with("HTTP/1.1 403 Forbidden"), "got: {r2}");

        // CONNECT blocked: httpbin.org:443
        let r3 = send_raw_proxy_request(
            proxy.port(),
            "CONNECT httpbin.org:443 HTTP/1.1\r\nHost: httpbin.org:443\r\n\r\n",
        );
        assert!(r3.starts_with("HTTP/1.1 403 Forbidden"), "got: {r3}");

        // CONNECT blocked: evilexample.com:443
        let r4 = send_raw_proxy_request(
            proxy.port(),
            "CONNECT evilexample.com:443 HTTP/1.1\r\nHost: evilexample.com:443\r\n\r\n",
        );
        assert!(r4.starts_with("HTTP/1.1 403 Forbidden"), "got: {r4}");

        // Loopback blocked when not allowlisted
        let r5 = send_raw_proxy_request(
            proxy.port(),
            "GET http://127.0.0.1:47831/status HTTP/1.1\r\nHost: 127.0.0.1:47831\r\n\r\n",
        );
        assert!(r5.starts_with("HTTP/1.1 403 Forbidden"), "got: {r5}");

        let events = blocked_events.lock().unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events[0], ("disp-test".into(), "httpbin.org".into()));
        assert_eq!(events[1], ("disp-test".into(), "evilexample.com".into()));
        assert_eq!(events[4], ("disp-test".into(), "127.0.0.1".into()));
    }

    #[test]
    fn egress_proxy_allows_allowlisted_http_and_connect_targets() {
        // Verify policy check accepts example.com & news.ycombinator.com and rejects httpbin.org / evilexample.com
        let policy = DisplayPolicy {
            allow_domains: vec!["example.com".into(), "news.ycombinator.com".into()],
            ..Default::default()
        };
        assert!(check_egress_target(&policy, "https://example.com:443/", "example.com").is_ok());
        assert!(check_egress_target(&policy, "http://news.ycombinator.com/news", "news.ycombinator.com").is_ok());
        assert!(check_egress_target(&policy, "https://httpbin.org:443/", "httpbin.org").is_err());
        assert!(check_egress_target(&policy, "https://evilexample.com:443/", "evilexample.com").is_err());

        // End-to-end local upstream test for both HTTP forwarding and CONNECT tunneling
        let upstream = TcpListener::bind("127.0.0.1:0").expect("bind upstream");
        let up_port = upstream.local_addr().unwrap().port();
        let up_thread = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut s, _)) = upstream.accept() {
                    let mut buf = [0u8; 512];
                    let _ = s.read(&mut buf);
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nALLOWED");
                    let _ = s.flush();
                }
            }
        });

        let local_policy = DisplayPolicy {
            allow_domains: vec!["127.0.0.1".into()],
            ..Default::default()
        };
        let proxy = EgressProxyHandle::start("disp-ok".into(), local_policy, None).unwrap();

        // 1) Plain HTTP forward
        let http_resp = send_raw_proxy_request(
            proxy.port(),
            &format!("GET http://127.0.0.1:{up_port}/hello HTTP/1.1\r\nHost: 127.0.0.1:{up_port}\r\n\r\n"),
        );
        assert!(http_resp.contains("200 OK") && http_resp.contains("ALLOWED"), "got: {http_resp}");

        // 2) CONNECT tunnel
        let mut s = TcpStream::connect(("127.0.0.1", proxy.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let connect_req = format!("CONNECT 127.0.0.1:{up_port} HTTP/1.1\r\nHost: 127.0.0.1:{up_port}\r\n\r\n");
        s.write_all(connect_req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut head = [0u8; 64];
        let n = s.read(&mut head).unwrap();
        let head_str = String::from_utf8_lossy(&head[..n]);
        assert!(head_str.starts_with("HTTP/1.1 200 Connection Established"), "got: {head_str}");
        s.write_all(b"GET /tunnel HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        s.flush().unwrap();
        let mut body = String::new();
        let _ = s.read_to_string(&mut body);
        assert!(body.contains("ALLOWED"), "got: {body}");

        let _ = up_thread.join();
    }
}
