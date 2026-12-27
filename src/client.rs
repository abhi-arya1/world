//! HTTP/1.1 client supporting local Unix sockets AND remote Tailscale TCP endpoints.
//! Automatically resolves saved host labels, Tailscale MagicDNS names, or raw 100.x IPs.
use crate::config;
use crate::tailscale;
use crate::types::*;
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use serde::{Serialize, de::DeserializeOwned};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, UnixStream};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum Endpoint {
    Unix(PathBuf),
    Tcp { addr: SocketAddr, host_header: String, display: String },
}

pub struct Client {
    endpoint: Endpoint,
    timeout: Duration,
    display: Option<String>,
}

impl Client {
    pub fn local() -> Self {
        Self {
            endpoint: Endpoint::Unix(config::default_socket_path()),
            timeout: Duration::from_secs(15),
            display: None,
        }
    }

    pub fn display_endpoint(&self) -> String {
        match &self.endpoint {
            Endpoint::Unix(p) => format!("unix://{}", p.display()),
            Endpoint::Tcp { display, .. } => display.clone(),
        }
    }

    /// Resolve -S/--server (or WORLD_SERVER, or default host in hosts.json, else local Unix socket)
    /// and explicit -D/--display (or WORLD_DISPLAY).
    pub async fn resolve(
        server_arg: Option<&str>,
        display_arg: Option<&str>,
        timeout: Duration,
        autostart: bool,
    ) -> Result<Self> {
        let cfg = config::load_hosts().unwrap_or_default();
        let chosen = server_arg
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| std::env::var("WORLD_SERVER").ok().filter(|s| !s.is_empty()))
            .or_else(|| std::env::var("WORLD_HOST").ok().filter(|s| !s.is_empty()))
            .or(cfg.default.clone());

        let display = display_arg
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("WORLD_DISPLAY")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });

        if chosen.is_none() || matches!(chosen.as_deref(), Some("local" | "localhost")) {
            let sock = config::default_socket_path();
            let cli = Self {
                endpoint: Endpoint::Unix(sock.clone()),
                timeout,
                display,
            };
            let env_no_autostart = std::env::var("WORLD_NO_AUTOSTART")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if autostart && !env_no_autostart && (!sock.exists() || cli.status().await.is_err()) {
                let _ = crate::server::start_background(crate::server::ServeOptions {
                    socket: None,
                    tailscale: false,
                    tailscale_mode: crate::tailscale::TailscaleMode::Host,
                    tailscale_hostname: None,
                    tailscale_auth_key: None,
                    port: DEFAULT_PORT,
                    allow_members: false,
                    no_exec: false,
                    no_prompt: true,
                    display: None,
                })
                .await?;
            }
            return Ok(cli);
        }
        let raw = chosen.unwrap();

        let expanded = cfg
            .hosts
            .get(&raw)
            .map(|h| h.endpoint.clone())
            .unwrap_or(raw);

        if let Some(path) = expanded.strip_prefix("unix://") {
            return Ok(Self {
                endpoint: Endpoint::Unix(PathBuf::from(path)),
                timeout,
                display,
            });
        }
        if expanded.starts_with('/') {
            return Ok(Self {
                endpoint: Endpoint::Unix(PathBuf::from(expanded)),
                timeout,
                display,
            });
        }

        let clean = expanded
            .strip_prefix("tailnet://")
            .or_else(|| expanded.strip_prefix("http://"))
            .unwrap_or(&expanded);

        let (host, port) = match clean.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok() => (h, p.parse::<u16>().unwrap()),
            _ => (clean, DEFAULT_PORT),
        };

        if let Ok(ip) = host.parse::<IpAddr>() {
            let addr = SocketAddr::new(ip, port);
            let mut host_header = addr.to_string();
            if let IpAddr::V4(v4) = ip
                && let Ok((_, Some(peer))) = tailscale::resolve_peer(&v4.to_string()).await
                    && !peer.dns_name.is_empty() {
                        host_header = format!("{}:{port}", peer.dns_name);
                    }
            return Ok(Self {
                endpoint: Endpoint::Tcp {
                    addr,
                    host_header,
                    display: format!("tailnet://{addr}"),
                },
                timeout,
                display,
            });
        }

        let (ip, peer) = tailscale::resolve_peer(host).await?;
        let addr = SocketAddr::new(IpAddr::V4(ip), port);
        let (host_header, disp) = match peer {
            Some(p) => {
                let hh = if !p.dns_name.is_empty() {
                    format!("{}:{port}", p.dns_name)
                } else {
                    addr.to_string()
                };
                (hh, format!("tailnet://{}:{} ({})", p.short_name, port, ip))
            }
            None => (addr.to_string(), format!("tailnet://{addr}")),
        };
        Ok(Self {
            endpoint: Endpoint::Tcp {
                addr,
                host_header,
                display: disp,
            },
            timeout,
            display,
        })
    }

    async fn request<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Req>,
    ) -> Result<Resp> {
        let payload = match body {
            Some(b) => Bytes::from(serde_json::to_vec(b)?),
            None => Bytes::new(),
        };

        let disp_hdr = self.display.as_deref();
        let (status, resp_bytes) = match &self.endpoint {
            Endpoint::Unix(sock) => {
                let stream = tokio::time::timeout(self.timeout, UnixStream::connect(sock))
                    .await
                    .with_context(|| format!("timed out connecting to {}", sock.display()))?
                    .with_context(|| {
                        format!(
                            "cannot connect to local world server at {} (run 'world server start')",
                            sock.display()
                        )
                    })?;
                send_http1(
                    TokioIo::new(stream),
                    "localhost",
                    method,
                    path,
                    payload,
                    disp_hdr,
                    self.timeout,
                )
                .await?
            }
            Endpoint::Tcp { addr, host_header, display } => {
                let stream = tokio::time::timeout(self.timeout, TcpStream::connect(addr))
                    .await
                    .with_context(|| format!("timed out connecting to {display}"))?
                    .with_context(|| {
                        format!(
                            "cannot reach world server at {display} (is 'world server start --tailscale' running there?)"
                        )
                    })?;
                let _ = stream.set_nodelay(true);
                send_http1(
                    TokioIo::new(stream),
                    host_header,
                    method,
                    path,
                    payload,
                    disp_hdr,
                    self.timeout,
                )
                .await?
            }
        };

        if !status.is_success() {
            if let Ok(err) = serde_json::from_slice::<ErrorResponse>(&resp_bytes) {
                bail!("{}", err.error);
            }
            bail!(
                "world server returned {}: {}",
                status,
                String::from_utf8_lossy(&resp_bytes)
            );
        }
        serde_json::from_slice(&resp_bytes).context("invalid JSON response from world server")
    }

    pub async fn status(&self) -> Result<StatusResponse> {
        self.request::<(), _>(Method::GET, "/status", None).await
    }

    #[cfg(target_os = "macos")]
    pub async fn prompt_permissions(&self) -> Result<serde_json::Value> {
        self.request::<(), _>(Method::POST, "/permissions/prompt", None).await
    }

    pub async fn windows(&self) -> Result<WindowsResponse> {
        self.request::<(), _>(Method::GET, "/windows", None).await
    }

    pub async fn see(&self, req: &SeeRequest) -> Result<SeeResponse> {
        self.request(Method::POST, "/see", Some(req)).await
    }

    pub async fn focus(&self, req: &FocusRequest) -> Result<WindowsResponse> {
        self.request(Method::POST, "/focus", Some(req)).await
    }

    pub async fn open(&self, req: &OpenRequest) -> Result<serde_json::Value> {
        self.request(Method::POST, "/open", Some(req)).await
    }

    pub async fn clipboard(&self, req: &ClipboardRequest) -> Result<ClipboardResponse> {
        self.request(Method::POST, "/clipboard", Some(req)).await
    }

    pub async fn ax(&self, req: &AxRequest) -> Result<AxResponse> {
        self.request(Method::POST, "/ax", Some(req)).await
    }

    pub async fn run(&self, req: &RunRequest) -> Result<RunResponse> {
        self.request(Method::POST, "/run", Some(req)).await
    }

    pub async fn exec(&self, req: &ExecRequest) -> Result<ExecResponse> {
        self.request(Method::POST, "/exec", Some(req)).await
    }

    /// Stream live shell execution via `POST /exec/stream` (NDJSON).
    /// Invokes `on_stdout` / `on_stderr` as bytes arrive and returns the final exit summary.
    pub async fn exec_stream<FOut, FErr>(
        &self,
        req: &ExecRequest,
        mut on_stdout: FOut,
        mut on_stderr: FErr,
    ) -> Result<(bool, i32, bool, u64)>
    where
        FOut: FnMut(&str),
        FErr: FnMut(&str),
    {
        let payload = Bytes::from(serde_json::to_vec(req)?);
        let resp = self
            .send_raw(
                Method::POST,
                "/exec/stream",
                "application/json",
                Full::new(payload).boxed(),
                None,
            )
            .await?;
        let status = resp.status();
        if status == hyper::StatusCode::NOT_FOUND {
            // Backwards compatibility with older remote daemons lacking POST /exec/stream.
            let fallback = self.exec(req).await?;
            if !fallback.stdout.is_empty() {
                on_stdout(&fallback.stdout);
            }
            if !fallback.stderr.is_empty() {
                on_stderr(&fallback.stderr);
            }
            return Ok((fallback.ok, fallback.exit_code, fallback.timed_out, fallback.elapsed_ms));
        }
        if !status.is_success() {
            let bytes = resp.into_body().collect().await?.to_bytes();
            if let Ok(err) = serde_json::from_slice::<ErrorResponse>(&bytes) {
                bail!("{}", err.error);
            }
            bail!("world server returned {}: {}", status, String::from_utf8_lossy(&bytes));
        }

        let mut body = resp.into_body();
        let mut line_buf = Vec::<u8>::new();
        let mut exit_summary: Option<(bool, i32, bool, u64)> = None;
        while let Some(frame_res) = tokio::time::timeout(self.timeout, body.frame())
            .await
            .context("world server exec stream timed out")?
        {
            let frame = frame_res.context("error reading exec stream")?;
            if let Ok(chunk) = frame.into_data() {
                line_buf.extend_from_slice(&chunk);
                while let Some(nl) = line_buf.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = line_buf.drain(..=nl).collect();
                    let trimmed = std::str::from_utf8(&line).unwrap_or("").trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(ev) = serde_json::from_str::<ExecStreamEvent>(trimmed) {
                        match ev {
                            ExecStreamEvent::Stdout { data } => on_stdout(&data),
                            ExecStreamEvent::Stderr { data } => on_stderr(&data),
                            ExecStreamEvent::Exit { ok, exit_code, timed_out, elapsed_ms } => {
                                exit_summary = Some((ok, exit_code, timed_out, elapsed_ms));
                            }
                        }
                    }
                }
            }
        }
        Ok(exit_summary.unwrap_or((false, -1, false, 0)))
    }

    /// Stream a remote file directly into any async writer via `GET /fs/raw` (zero base64, O(64 KiB) RAM).
    pub async fn fs_pull_stream<W: AsyncWrite + Unpin>(
        &self,
        remote_path: &str,
        writer: &mut W,
    ) -> Result<(String, u64)> {
        let uri = format!("/fs/raw?path={}", percent_encode(remote_path));
        let resp = self
            .send_raw(
                Method::GET,
                &uri,
                "application/octet-stream",
                Full::new(Bytes::new()).boxed(),
                None,
            )
            .await?;
        let status = resp.status();
        if status == hyper::StatusCode::NOT_FOUND {
            // Backwards compatibility with older remote daemons lacking GET /fs/raw.
            let fallback: FileReadResponse = self
                .request(Method::POST, "/fs/read", Some(&FileReadRequest { path: remote_path.to_string() }))
                .await?;
            let raw = B64.decode(&fallback.data_b64).context("invalid base64 from server")?;
            writer.write_all(&raw).await?;
            writer.flush().await?;
            return Ok((fallback.path, raw.len() as u64));
        }
        if !status.is_success() {
            let bytes = resp.into_body().collect().await?.to_bytes();
            if let Ok(err) = serde_json::from_slice::<ErrorResponse>(&bytes) {
                bail!("{}", err.error);
            }
            bail!("world server returned {}: {}", status, String::from_utf8_lossy(&bytes));
        }
        let resolved_path = resp
            .headers()
            .get("x-world-path")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(remote_path)
            .to_string();
        let mut body = resp.into_body();
        let mut total = 0u64;
        while let Some(frame_res) = tokio::time::timeout(self.timeout, body.frame())
            .await
            .context("file download timed out")?
        {
            let frame = frame_res.context("error reading file stream")?;
            if let Ok(chunk) = frame.into_data() {
                writer.write_all(&chunk).await.context("failed writing downloaded chunk")?;
                total += chunk.len() as u64;
            }
        }
        writer.flush().await?;
        Ok((resolved_path, total))
    }

    /// Stream a local file directly to the remote host via `PUT /fs/raw` (zero base64, O(64 KiB) RAM).
    pub async fn fs_push_file(
        &self,
        local: &Path,
        remote_path: &str,
        mode: Option<u32>,
    ) -> Result<FileWriteResponse> {
        let meta = tokio::fs::metadata(local)
            .await
            .with_context(|| format!("failed to stat {}", local.display()))?;
        let len = meta.len();
        let mut file = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("failed to open {}", local.display()))?;
        let (tx, rx) = mpsc::channel::<Bytes>(8);
        tokio::spawn(async move {
            let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
            loop {
                match file.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(Bytes::copy_from_slice(&buf[..n])).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        let body = ChannelBody::boxed(rx, Some(len));
        match self.fs_put_body(remote_path, mode, body, Some(len)).await {
            Ok(r) => Ok(r),
            Err(PutBodyErr::NotFound) => {
                let raw = tokio::fs::read(local).await?;
                self.request(
                    Method::POST,
                    "/fs/write",
                    Some(&FileWriteRequest {
                        path: remote_path.to_string(),
                        data_b64: B64.encode(&raw),
                        mkdirs: true,
                        mode,
                    }),
                )
                .await
            }
            Err(PutBodyErr::Other(e)) => Err(e),
        }
    }

    /// Stream raw bytes to a remote file via `PUT /fs/raw` (zero base64 overhead).
    pub async fn fs_put_bytes(
        &self,
        remote_path: &str,
        bytes: Bytes,
        mode: Option<u32>,
    ) -> Result<FileWriteResponse> {
        let len = bytes.len() as u64;
        match self
            .fs_put_body(remote_path, mode, Full::new(bytes.clone()).boxed(), Some(len))
            .await
        {
            Ok(r) => Ok(r),
            Err(PutBodyErr::NotFound) => {
                self.request(
                    Method::POST,
                    "/fs/write",
                    Some(&FileWriteRequest {
                        path: remote_path.to_string(),
                        data_b64: B64.encode(&bytes),
                        mkdirs: true,
                        mode,
                    }),
                )
                .await
            }
            Err(PutBodyErr::Other(e)) => Err(e),
        }
    }

    async fn fs_put_body(
        &self,
        remote_path: &str,
        mode: Option<u32>,
        body: BoxBody<Bytes, std::convert::Infallible>,
        content_length: Option<u64>,
    ) -> std::result::Result<FileWriteResponse, PutBodyErr> {
        let mut uri = format!("/fs/raw?path={}&mkdirs=true", percent_encode(remote_path));
        if let Some(m) = mode {
            uri.push_str(&format!("&mode={m:o}"));
        }
        let resp = self
            .send_raw(Method::PUT, &uri, "application/octet-stream", body, content_length)
            .await
            .map_err(PutBodyErr::Other)?;
        let status = resp.status();
        let bytes = tokio::time::timeout(self.timeout, resp.into_body().collect())
            .await
            .context("file upload response timed out")
            .map_err(PutBodyErr::Other)?
            .map_err(|e| PutBodyErr::Other(e.into()))?
            .to_bytes();
        if status == hyper::StatusCode::NOT_FOUND {
            return Err(PutBodyErr::NotFound);
        }
        if !status.is_success() {
            if let Ok(err) = serde_json::from_slice::<ErrorResponse>(&bytes) {
                return Err(PutBodyErr::Other(anyhow::anyhow!("{}", err.error)));
            }
            return Err(PutBodyErr::Other(anyhow::anyhow!(
                "world server returned {}: {}",
                status,
                String::from_utf8_lossy(&bytes)
            )));
        }
        serde_json::from_slice(&bytes)
            .context("invalid FileWriteResponse JSON")
            .map_err(PutBodyErr::Other)
    }

    async fn send_raw(
        &self,
        method: Method,
        path: &str,
        content_type: &str,
        body: BoxBody<Bytes, std::convert::Infallible>,
        content_length: Option<u64>,
    ) -> Result<Response<Incoming>> {
        let disp_hdr = self.display.as_deref();
        match &self.endpoint {
            Endpoint::Unix(sock) => {
                let stream = tokio::time::timeout(self.timeout, UnixStream::connect(sock))
                    .await
                    .with_context(|| format!("timed out connecting to {}", sock.display()))?
                    .with_context(|| {
                        format!(
                            "cannot connect to local world server at {} (run 'world server start')",
                            sock.display()
                        )
                    })?;
                send_http1_stream(
                    TokioIo::new(stream),
                    "localhost",
                    method,
                    path,
                    content_type,
                    body,
                    content_length,
                    disp_hdr,
                    self.timeout,
                )
                .await
            }
            Endpoint::Tcp { addr, host_header, display } => {
                let stream = tokio::time::timeout(self.timeout, TcpStream::connect(addr))
                    .await
                    .with_context(|| format!("timed out connecting to {display}"))?
                    .with_context(|| {
                        format!(
                            "cannot reach world server at {display} (is 'world server start --tailscale' running there?)"
                        )
                    })?;
                let _ = stream.set_nodelay(true);
                send_http1_stream(
                    TokioIo::new(stream),
                    host_header,
                    method,
                    path,
                    content_type,
                    body,
                    content_length,
                    disp_hdr,
                    self.timeout,
                )
                .await
            }
        }
    }

    pub async fn raw_json(
        &self,
        method: Method,
        path: &str,
        payload: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value> {
        self.request(method, path, payload).await
    }
}

enum PutBodyErr {
    NotFound,
    Other(anyhow::Error),
}

fn percent_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
async fn send_http1_stream<T>(
    io: TokioIo<T>,
    host: &str,
    method: Method,
    path: &str,
    content_type: &str,
    body: BoxBody<Bytes, std::convert::Infallible>,
    content_length: Option<u64>,
    display: Option<&str>,
    timeout: Duration,
) -> Result<Response<Incoming>>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", host)
        .header("content-type", content_type)
        .header(NATIVE_HEADER, "1");
    if let Some(len) = content_length {
        builder = builder.header("content-length", len.to_string());
    }
    if let Some(d) = display {
        builder = builder.header(DISPLAY_HEADER, d);
    }
    let req = builder.body(body)?;
    let resp = tokio::time::timeout(timeout, sender.send_request(req))
        .await
        .context("world server request timed out")??;
    Ok(resp)
}

async fn send_http1<T>(
    io: TokioIo<T>,
    host: &str,
    method: Method,
    path: &str,
    payload: Bytes,
    display: Option<&str>,
    timeout: Duration,
) -> Result<(hyper::StatusCode, Bytes)>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", host)
        .header("content-type", "application/json")
        .header(NATIVE_HEADER, "1");
    if let Some(d) = display {
        builder = builder.header(DISPLAY_HEADER, d);
    }
    let req = builder.body(Full::new(payload))?;
    let resp = tokio::time::timeout(timeout, sender.send_request(req))
        .await
        .context("world server request timed out")??;
    let status = resp.status();
    let bytes = tokio::time::timeout(timeout, resp.into_body().collect())
        .await
        .context("world server response read timed out")??
        .to_bytes();
    Ok((status, bytes))
}
