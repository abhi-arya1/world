//! HTTP/1.1 client supporting local Unix sockets AND remote Tailscale TCP endpoints.
//! Automatically resolves saved host labels, Tailscale MagicDNS names, or raw 100.x IPs.
use crate::config;
use crate::tailscale;
use crate::types::*;
use anyhow::{Context, Result, bail};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::{Serialize, de::DeserializeOwned};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::{TcpStream, UnixStream};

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

    pub async fn fs_read(&self, req: &FileReadRequest) -> Result<FileReadResponse> {
        self.request(Method::POST, "/fs/read", Some(req)).await
    }

    pub async fn fs_write(&self, req: &FileWriteRequest) -> Result<FileWriteResponse> {
        self.request(Method::POST, "/fs/write", Some(req)).await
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
