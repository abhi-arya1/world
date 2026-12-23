use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Maximum response body size accepted from the local bridge (64 MiB — plenty for 4K RGBA frames).
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
/// Maximum HTTP header block size (64 KiB).
const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Pool capacity per endpoint/channel (keeps frame streamer + snapshot poller + UI actions contention-free).
const DEFAULT_POOL_CAPACITY: usize = 4;

/// Target endpoint for a keep-alive HTTP/1.1 connection pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    #[cfg(unix)]
    Unix(PathBuf),
    Tcp(SocketAddr),
}

/// Parsed HTTP/1.1 response from the local bridge.
#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Underlying stream abstraction supporting both Unix domain sockets and TCP sockets.
enum BridgeStream {
    #[cfg(unix)]
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl BridgeStream {
    fn connect(endpoint: &Endpoint, connect_timeout: Duration) -> io::Result<Self> {
        match endpoint {
            #[cfg(unix)]
            Endpoint::Unix(path) => Ok(Self::Unix(UnixStream::connect(path)?)),
            Endpoint::Tcp(addr) => {
                let s = TcpStream::connect_timeout(addr, connect_timeout)?;
                let _ = s.set_nodelay(true);
                Ok(Self::Tcp(s))
            }
        }
    }

    fn set_timeouts(&self, read_timeout: Duration, write_timeout: Duration) {
        match self {
            #[cfg(unix)]
            Self::Unix(s) => {
                let _ = s.set_read_timeout(Some(read_timeout));
                let _ = s.set_write_timeout(Some(write_timeout));
            }
            Self::Tcp(s) => {
                let _ = s.set_read_timeout(Some(read_timeout));
                let _ = s.set_write_timeout(Some(write_timeout));
            }
        }
    }
}

impl Read for BridgeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Self::Unix(s) => s.read(buf),
            Self::Tcp(s) => s.read(buf),
        }
    }
}

impl Write for BridgeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Self::Unix(s) => s.write(buf),
            Self::Tcp(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Self::Unix(s) => s.flush(),
            Self::Tcp(s) => s.flush(),
        }
    }
}

/// A single persistent HTTP/1.1 connection with a buffered reader for pipelined/keep-alive framing.
struct KeepAliveConn {
    endpoint: Endpoint,
    reader: BufReader<BridgeStream>,
}

impl KeepAliveConn {
    fn connect(
        endpoint: Endpoint,
        connect_timeout: Duration,
        read_timeout: Duration,
        write_timeout: Duration,
    ) -> io::Result<Self> {
        let stream = BridgeStream::connect(&endpoint, connect_timeout)?;
        stream.set_timeouts(read_timeout, write_timeout);
        Ok(Self {
            endpoint,
            reader: BufReader::with_capacity(16 * 1024, stream),
        })
    }

    fn set_timeouts(&mut self, read_timeout: Duration, write_timeout: Duration) {
        self.reader.get_ref().set_timeouts(read_timeout, write_timeout);
    }

    /// Execute one HTTP/1.1 request/response exchange on this connection.
    /// Returns `(response, reusable)`, where `reusable` is false if the server sent
    /// `Connection: close` or HTTP/1.0 without keep-alive or EOF-delimited framing.
    fn exchange(&mut self, req_bytes: &[u8]) -> io::Result<(HttpResponse, bool)> {
        {
            let stream = self.reader.get_mut();
            stream.write_all(req_bytes)?;
            stream.flush()?;
        }
        read_http_response(&mut self.reader)
    }
}

/// Read one HTTP/1.1 response from a buffered stream without over-reading into the next response.
fn read_http_response<R: BufRead>(reader: &mut R) -> io::Result<(HttpResponse, bool)> {
    let mut status_line = String::new();
    let n = reader.read_line(&mut status_line)?;
    if n == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "connection closed before HTTP status line",
        ));
    }
    let trimmed = status_line.trim_end_matches(&['\r', '\n'][..]);
    let mut parts = trimmed.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed HTTP status line"))?;

    let mut headers = Vec::new();
    let mut header_bytes = n;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection closed while reading HTTP headers",
            ));
        }
        header_bytes += read;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP headers exceed maximum allowed size",
            ));
        }
        let line_trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if line_trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = line_trimmed.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    let mut conn_close = false;
    let mut conn_keep_alive = false;

    for (k, v) in &headers {
        if k.eq_ignore_ascii_case("content-length") {
            if let Ok(len) = v.parse::<usize>() {
                content_length = Some(len);
            }
        } else if k.eq_ignore_ascii_case("transfer-encoding") {
            if v.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            }
        } else if k.eq_ignore_ascii_case("connection") {
            let lower = v.to_ascii_lowercase();
            if lower.contains("close") {
                conn_close = true;
            }
            if lower.contains("keep-alive") {
                conn_keep_alive = true;
            }
        }
    }

    let (body, framing_reusable) = if status == 204 || status == 304 || (100..200).contains(&status) {
        (Vec::new(), true)
    } else if is_chunked {
        (read_chunked_body(reader)?, true)
    } else if let Some(len) = content_length {
        if len > MAX_BODY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP body exceeds maximum allowed size",
            ));
        }
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        (buf, true)
    } else {
        // Fallback: server omitted both Content-Length and Transfer-Encoding; read until EOF.
        let mut buf = Vec::new();
        reader.take((MAX_BODY_BYTES + 1) as u64).read_to_end(&mut buf)?;
        if buf.len() > MAX_BODY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP body exceeds maximum allowed size",
            ));
        }
        (buf, false)
    };

    let http11 = version.eq_ignore_ascii_case("HTTP/1.1");
    let reusable = framing_reusable && !conn_close && (http11 || conn_keep_alive);

    Ok((
        HttpResponse {
            status,
            headers,
            body,
        },
        reusable,
    ))
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = reader.read_line(&mut size_line)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF in chunked body",
            ));
        }
        let hex = size_line
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(hex, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid chunk size"))?;
        if chunk_len == 0 {
            // Consume trailing headers until blank line.
            loop {
                let mut trailer = String::new();
                let r = reader.read_line(&mut trailer)?;
                if r == 0 || trailer == "\r\n" || trailer == "\n" {
                    break;
                }
            }
            break;
        }
        if out.len().saturating_add(chunk_len) > MAX_BODY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "chunked body exceeds maximum allowed size",
            ));
        }
        let start = out.len();
        out.resize(start + chunk_len, 0);
        reader.read_exact(&mut out[start..])?;
        // Consume CRLF after chunk payload.
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf)?;
        if &crlf != b"\r\n" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing CRLF after chunk payload",
            ));
        }
    }
    Ok(out)
}

/// Small, thread-safe HTTP/1.1 keep-alive connection pool.
/// Connections are checked out (popped from the Vec) for the duration of a single exchange so
/// concurrent callers (e.g., 8 FPS frame streamer + snapshot poller + UI action) never block
/// on each other's socket I/O.
pub struct HttpPool {
    capacity: usize,
    idle: Mutex<Vec<KeepAliveConn>>,
}

impl HttpPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            idle: Mutex::new(Vec::new()),
        }
    }

    fn checkout(&self, endpoint: &Endpoint) -> Option<KeepAliveConn> {
        let mut guard = self.idle.lock().ok()?;
        let pos = guard.iter().position(|c| &c.endpoint == endpoint)?;
        Some(guard.swap_remove(pos))
    }

    fn checkin(&self, conn: KeepAliveConn) {
        if let Ok(mut guard) = self.idle.lock() {
            if guard.len() < self.capacity {
                guard.push(conn);
            }
        }
    }

    /// Perform an HTTP/1.1 keep-alive exchange against `endpoint`.
    /// If a pooled connection fails (stale EOF, BrokenPipe, ConnectionReset), transparently
    /// reconnects once and retries the request.
    pub fn exchange(
        &self,
        endpoint: &Endpoint,
        req_bytes: &[u8],
        connect_timeout: Duration,
        read_timeout: Duration,
        write_timeout: Duration,
    ) -> io::Result<HttpResponse> {
        if let Some(mut conn) = self.checkout(endpoint) {
            conn.set_timeouts(read_timeout, write_timeout);
            match conn.exchange(req_bytes) {
                Ok((resp, reusable)) => {
                    if reusable {
                        self.checkin(conn);
                    }
                    return Ok(resp);
                }
                Err(_) => {
                    // Stale pooled socket (server restarted or idle-closed): drop and reconnect once.
                }
            }
        }

        let mut conn = KeepAliveConn::connect(
            endpoint.clone(),
            connect_timeout,
            read_timeout,
            write_timeout,
        )?;
        let (resp, reusable) = conn.exchange(req_bytes)?;
        if reusable {
            self.checkin(conn);
        }
        Ok(resp)
    }
}

/// Shared keep-alive pool for general bridge RPCs (snapshot poller, approvals, actions).
pub fn shared_bridge_pool() -> &'static HttpPool {
    static POOL: OnceLock<HttpPool> = OnceLock::new();
    POOL.get_or_init(|| HttpPool::new(DEFAULT_POOL_CAPACITY))
}

/// Dedicated keep-alive pool for the 8 FPS frame streamer so large RGBA frame reads never
/// contend with control-plane snapshot/action sockets.
pub fn shared_frame_pool() -> &'static HttpPool {
    static POOL: OnceLock<HttpPool> = OnceLock::new();
    POOL.get_or_init(|| HttpPool::new(2))
}

/// Format an HTTP/1.1 keep-alive request with optional extra headers and JSON body.
pub fn format_http11_request(
    method: &str,
    path: &str,
    host: &str,
    extra_headers: &str,
    body: Option<&str>,
) -> String {
    match body {
        Some(payload) => format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{extra_headers}Connection: keep-alive\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        ),
        None => format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{extra_headers}Connection: keep-alive\r\n\r\n"
        ),
    }
}

/// Resolve a plain `http://` remote base URL + path into `(SocketAddr, Host header, full path)`.
pub fn parse_remote_http_target(base_url: &str, path: &str) -> Option<(SocketAddr, String, String)> {
    let rest = base_url.strip_prefix("http://")?;
    let (authority, prefix) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{}", p.trim_end_matches('/'))),
        None => (rest, String::new()),
    };
    let host_port = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let addr = host_port.to_socket_addrs().ok()?.next()?;
    let full_path = format!("{prefix}{path}");
    Some((addr, authority.to_string(), full_path))
}

/// Execute an HTTPS request via `curl` (keeps `world-app` free of heavy TLS crates).
pub fn curl_exchange(
    base_url: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    read_timeout: Duration,
) -> Option<HttpResponse> {
    let url = format!("{}{path}", base_url.trim_end_matches('/'));
    let max_time = read_timeout.as_secs().max(2).to_string();
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "-i",
        "--http1.1",
        "--connect-timeout",
        "2",
        "--max-time",
        &max_time,
        "-X",
        method,
    ]);
    if let Some(payload) = body {
        cmd.args(["-H", "Content-Type: application/json", "--data-raw", payload]);
    }
    cmd.arg(&url).stdin(Stdio::null());
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_raw_http_response(&output.stdout)
}

pub fn parse_raw_http_response(raw: &[u8]) -> Option<HttpResponse> {
    let mut slice = raw;
    loop {
        let split = slice.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = std::str::from_utf8(&slice[..split]).ok()?;
        let body = &slice[split + 4..];
        let mut lines = head.split("\r\n");
        let status_line = lines.next()?;
        let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
        if status == 100 {
            slice = body;
            continue;
        }
        let mut headers = Vec::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        return Some(HttpResponse {
            status,
            headers,
            body: body.to_vec(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn keep_alive_reuses_single_tcp_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_bg = accepts.clone();

        let server = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                accepts_bg.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                for i in 0..3 {
                    // Drain request headers
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                            break;
                        }
                    }
                    let body = format!("{{\"seq\":{i}}}");
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
                        body.len()
                    );
                    writer.write_all(resp.as_bytes()).unwrap();
                    writer.flush().unwrap();
                }
            }
        });

        let pool = HttpPool::new(2);
        let ep = Endpoint::Tcp(addr);
        let req = format!(
            "GET /snapshot HTTP/1.1\r\nHost: {addr}\r\nConnection: keep-alive\r\n\r\n"
        );
        for i in 0..3 {
            let resp = pool
                .exchange(
                    &ep,
                    req.as_bytes(),
                    Duration::from_secs(1),
                    Duration::from_secs(2),
                    Duration::from_secs(2),
                )
                .expect("request should succeed");
            assert_eq!(resp.status, 200);
            assert_eq!(
                String::from_utf8(resp.body).unwrap(),
                format!("{{\"seq\":{i}}}")
            );
        }

        server.join().unwrap();
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "all 3 sequential requests must reuse 1 TCP connection"
        );
    }

    #[test]
    fn keep_alive_reconnects_transparently_after_server_close() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_bg = accepts.clone();

        let server = thread::spawn(move || {
            // Connection 1: serve 1 response claiming keep-alive, then immediately drop the socket.
            if let Ok((stream, _)) = listener.accept() {
                accepts_bg.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let body = r#"{"ok":1}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
                    body.len()
                );
                writer.write_all(resp.as_bytes()).unwrap();
                writer.flush().unwrap();
                drop(writer);
                drop(reader);
            }
            // Connection 2: serve a chunked response after client reconnects.
            if let Ok((stream, _)) = listener.accept() {
                accepts_bg.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let resp = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n8\r\n{\"ok\":2}\r\n0\r\n\r\n";
                writer.write_all(resp.as_bytes()).unwrap();
                writer.flush().unwrap();
            }
        });

        let pool = HttpPool::new(2);
        let ep = Endpoint::Tcp(addr);
        let req = format!(
            "GET /me HTTP/1.1\r\nHost: {addr}\r\nConnection: keep-alive\r\n\r\n"
        );

        let r1 = pool
            .exchange(
                &ep,
                req.as_bytes(),
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(2),
            )
            .expect("first request should succeed");
        assert_eq!(String::from_utf8(r1.body).unwrap(), r#"{"ok":1}"#);

        // Give server thread a moment to drop connection 1 so pooled socket sees EOF.
        thread::sleep(Duration::from_millis(20));

        let r2 = pool
            .exchange(
                &ep,
                req.as_bytes(),
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(2),
            )
            .expect("second request should transparently reconnect and succeed");
        assert_eq!(r2.status, 200);
        assert_eq!(String::from_utf8(r2.body).unwrap(), r#"{"ok":2}"#);

        server.join().unwrap();
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            2,
            "client should reconnect once after server drops idle socket"
        );
    }
}
