//! World server: serves over local Unix socket (0600) AND optionally over Tailscale
//! with Rex-style automatic owner-only authentication via tailscaled LocalAPI.
use crate::config;
use crate::platform::{DesktopDriver, Platform};
use crate::tailscale::{self, AuthPolicy, SelfIdentity};
use crate::types::*;
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::Semaphore;

type RespBody = Full<Bytes>;

pub struct ServeOptions {
    pub socket: Option<PathBuf>,
    pub tailscale: bool,
    pub port: u16,
    pub allow_members: bool,
    pub display: Option<String>,
}

struct ServerState {
    driver: Arc<Platform>,
    exec_lock: Arc<Semaphore>,
    hostname: String,
    ts_self: Option<SelfIdentity>,
    auth_policy: AuthPolicy,
}

fn json_resp<T: Serialize>(code: StatusCode, body: &T) -> Response<RespBody> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| br#"{"ok":false,"error":"encode"}"#.to_vec());
    Response::builder()
        .status(code)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap()
}

fn err_resp(code: StatusCode, msg: impl Into<String>) -> Response<RespBody> {
    json_resp(code, &ErrorResponse { ok: false, error: msg.into() })
}

fn get_hostname() -> String {
    if let Ok(h) = std::fs::read_to_string("/etc/hostname") {
        let t = h.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "localhost".to_string())
}

async fn handle_request(
    state: Arc<ServerState>,
    req: Request<hyper::body::Incoming>,
    caller: String,
) -> Result<Response<RespBody>, std::convert::Infallible> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let headers = req.headers().clone();

    // Block cross-origin browser requests on TCP (matches Rex / native-header safety)
    if headers.contains_key("origin") || headers.contains_key("upgrade") {
        return Ok(err_resp(StatusCode::FORBIDDEN, "browser/upgrade requests rejected"));
    }

    let body_bytes = match req.into_body().collect().await {
        Ok(b) => b.to_bytes(),
        Err(e) => return Ok(err_resp(StatusCode::BAD_REQUEST, format!("body read failed: {e}"))),
    };

    // Serialize desktop actions cleanly without ever dropping connections
    let _permit = match state.exec_lock.clone().acquire_owned().await {
        Ok(p) => p,
        Err(_) => return Ok(err_resp(StatusCode::SERVICE_UNAVAILABLE, "server shutting down")),
    };

    let res = dispatch(state, method, &path, body_bytes, caller).await;
    Ok(match res {
        Ok(r) => r,
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    })
}

async fn dispatch(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: String,
) -> Result<Response<RespBody>> {
    let driver = state.driver.clone();
    match (method, path) {
        (Method::GET, "/status" | "/health") => {
            let st = tokio::task::spawn_blocking(move || driver.status()).await??;
            Ok(json_resp(
                StatusCode::OK,
                &StatusResponse {
                    ok: true,
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    platform: st.platform.to_string(),
                    hostname: state.hostname.clone(),
                    screen: st.screen,
                    screen_recording: st.screen_recording,
                    accessibility: st.accessibility,
                    pid: std::process::id(),
                    tailscale_dns: state.ts_self.as_ref().map(|s| s.dns_name.clone()),
                    tailscale_ip: state.ts_self.as_ref().map(|s| s.ip.to_string()),
                    auth_mode: state.ts_self.as_ref().map(|_| state.auth_policy.label().to_string()),
                    caller: Some(caller),
                },
            ))
        }
        (Method::GET, "/windows") => {
            let (screen, active, windows, pointer) = tokio::task::spawn_blocking(move || -> Result<_> {
                let st = driver.status()?;
                let (active, windows) = driver.windows()?;
                let pointer = driver.pointer();
                Ok((st.screen, active, windows, pointer))
            })
            .await??;
            Ok(json_resp(
                StatusCode::OK,
                &WindowsResponse { ok: true, screen, active, pointer, windows },
            ))
        }
        (Method::POST, "/see") => {
            let req: SeeRequest = if body.is_empty() {
                SeeRequest { max_width: 1280, quality: 78, region: None, windows: false }
            } else {
                serde_json::from_slice(&body).context("invalid SeeRequest JSON")?
            };
            let t0 = Instant::now();
            let resp = tokio::task::spawn_blocking(move || -> Result<SeeResponse> {
                let st = driver.status()?;
                let cap = driver.capture(req.max_width, req.quality, req.region)?;
                let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
                let pointer = driver.pointer();
                Ok(SeeResponse {
                    ok: true,
                    screen: st.screen,
                    width: cap.width,
                    height: cap.height,
                    region: cap.region,
                    active,
                    pointer,
                    windows: if req.windows { wins } else { Vec::new() },
                    jpeg_b64: B64.encode(&cap.bytes),
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                })
            })
            .await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/focus") => {
            let req: FocusRequest = serde_json::from_slice(&body).context("invalid FocusRequest")?;
            let (screen, active, pointer) = tokio::task::spawn_blocking(move || -> Result<_> {
                let active = driver.focus(req.id, req.query.as_deref())?;
                let st = driver.status()?;
                let pointer = driver.pointer();
                Ok((st.screen, active, pointer))
            })
            .await??;
            Ok(json_resp(
                StatusCode::OK,
                &WindowsResponse { ok: true, screen, active, pointer, windows: Vec::new() },
            ))
        }
        (Method::POST, "/open") => {
            let req: OpenRequest = serde_json::from_slice(&body).context("invalid OpenRequest")?;
            let note = tokio::task::spawn_blocking(move || driver.open(&req.target)).await??;
            Ok(json_resp(StatusCode::OK, &serde_json::json!({ "ok": true, "note": note })))
        }
        (Method::POST, "/ax") => {
            let req: AxRequest = if body.is_empty() {
                AxRequest { query: None, press: None }
            } else {
                serde_json::from_slice(&body).context("invalid AxRequest")?
            };
            let resp = tokio::task::spawn_blocking(move || -> Result<AxResponse> {
                if let Some(ref pid) = req.press {
                    let pressed = driver.ax_press(pid)?;
                    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                    return Ok(AxResponse {
                        ok: pressed,
                        active,
                        pressed: Some(pressed),
                        controls: Vec::new(),
                        note: if pressed { None } else { Some(format!("control {pid} not found in focused window")) },
                    });
                }
                let (active, controls, note) = driver.ax_controls(req.query.as_deref())?;
                Ok(AxResponse { ok: true, active, pressed: None, controls, note })
            })
            .await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        (Method::POST, "/run") => {
            let req: RunRequest = serde_json::from_slice(&body).context("invalid RunRequest")?;
            ensure!(!req.steps.is_empty() && req.steps.len() <= 128, "steps must be 1..=128");
            let resp = tokio::task::spawn_blocking(move || execute_run(&*driver, req)).await??;
            Ok(json_resp(StatusCode::OK, &resp))
        }
        _ => Ok(err_resp(StatusCode::NOT_FOUND, format!("unknown route {path}"))),
    }
}

fn step_name(s: &Step) -> &'static str {
    match s {
        Step::Click { .. } => "click",
        Step::Move { .. } => "move",
        Step::Drag { .. } => "drag",
        Step::Scroll { .. } => "scroll",
        Step::Key { .. } => "key",
        Step::KeyHold { .. } => "key_hold",
        Step::Type { .. } => "type",
        Step::Paste { .. } => "paste",
        Step::Open { .. } => "open",
        Step::Focus { .. } => "focus",
        Step::Press { .. } => "press",
        Step::Sleep { .. } => "sleep",
        Step::Wait { .. } => "wait",
    }
}

fn execute_run(driver: &dyn DesktopDriver, req: RunRequest) -> Result<RunResponse> {
    let t0 = Instant::now();
    let mut results = Vec::with_capacity(req.steps.len());
    let mut all_ok = true;

    for (index, step) in req.steps.iter().enumerate() {
        let op = step_name(step).to_string();
        let outcome: Result<Option<String>> = match step {
            Step::Click { x, y, button, clicks, modifiers } => {
                driver.click(*x, *y, *button, *clicks, modifiers).map(|()| None)
            }
            Step::Move { x, y, instant } => driver.move_cursor(*x, *y, *instant).map(|()| None),
            Step::Drag { x1, y1, x2, y2, button, ms, modifiers } => {
                driver.drag(*x1, *y1, *x2, *y2, *button, *ms, modifiers).map(|()| None)
            }
            Step::Scroll { x, y, dx, dy, modifiers } => {
                driver.scroll(*x, *y, *dx, *dy, modifiers).map(|()| None)
            }
            Step::Key { combo, count } => driver.key(combo, *count).map(|()| None),
            Step::KeyHold { key, ms } => driver.key_hold(key, *ms).map(|()| None),
            Step::Type { text, enter } => driver.type_text(text, *enter).map(|()| None),
            Step::Paste { text, enter } => driver.paste_text(text, *enter).map(|()| None),
            Step::Open { target } => driver.open(target).map(Some),
            Step::Focus { id, query } => driver.focus(*id, query.as_deref()).map(|w| {
                w.map(|info| format!("focused {} ({})", info.title, info.id))
            }),
            Step::Press { id } => {
                let ok = driver.ax_press(id)?;
                ensure!(ok, "AX control {id} not found");
                Ok(Some(format!("pressed {id}")))
            }
            Step::Sleep { ms } => {
                std::thread::sleep(Duration::from_millis((*ms).min(15_000)));
                Ok(None)
            }
            Step::Wait { window, timeout_ms } => {
                let deadline = Instant::now() + Duration::from_millis((*timeout_ms).clamp(50, 30_000));
                if let Some(needle) = window {
                    let lc = needle.to_ascii_lowercase();
                    let mut matched = None;
                    while Instant::now() < deadline {
                        if let Ok((active, wins)) = driver.windows() {
                            if let Some(a) = active {
                                if a.title.to_ascii_lowercase().contains(&lc)
                                    || a.app.to_ascii_lowercase().contains(&lc)
                                {
                                    matched = Some(a.title);
                                    break;
                                }
                            }
                            if let Some(w) = wins.into_iter().find(|w| {
                                w.title.to_ascii_lowercase().contains(&lc)
                                    || w.app.to_ascii_lowercase().contains(&lc)
                            }) {
                                matched = Some(w.title);
                                break;
                            }
                        }
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    match matched {
                        Some(title) => Ok(Some(format!("matched {title:?}"))),
                        None => Err(anyhow!("timed out waiting for window matching {needle:?}")),
                    }
                } else {
                    std::thread::sleep(Duration::from_millis((*timeout_ms).min(5_000)));
                    Ok(None)
                }
            }
        };

        match outcome {
            Ok(note) => results.push(StepResult { index, op, ok: true, note, error: None }),
            Err(e) => {
                all_ok = false;
                results.push(StepResult { index, op, ok: false, note: None, error: Some(format!("{e:#}")) });
                break;
            }
        }
    }

    // Event-driven visual settle (never wastes fixed 850ms if pixels already settled!)
    let settle_start = Instant::now();
    if req.settle_ms > 0 {
        let cap = Duration::from_millis(req.settle_ms.min(3000));
        if let Ok(Some(mut prev)) = driver.sample_luma() {
            let mut quiet = 0u8;
            while settle_start.elapsed() < cap {
                std::thread::sleep(Duration::from_millis(35));
                if let Ok(Some(curr)) = driver.sample_luma() {
                    let d = prev.diff(&curr);
                    prev = curr;
                    if d < 0.35 {
                        quiet += 1;
                        if quiet >= 2 {
                            break;
                        }
                    } else {
                        quiet = 0;
                    }
                } else {
                    break;
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(req.settle_ms.min(200)));
        }
    }
    let settled_ms = if req.settle_ms > 0 { settle_start.elapsed().as_millis() as u64 } else { 0 };

    let st = driver.status()?;
    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
    let pointer = driver.pointer();
    let (jpeg_b64, image_size) = if req.see {
        match driver.capture(req.max_width, req.quality, None) {
            Ok(c) => (Some(B64.encode(&c.bytes)), Some((c.width, c.height))),
            Err(_) => (None, None),
        }
    } else {
        (None, None)
    };

    Ok(RunResponse {
        ok: all_ok,
        steps_done: results.iter().filter(|r| r.ok).count(),
        results,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        settled_ms,
        screen: st.screen,
        active,
        pointer,
        jpeg_b64,
        image_size,
    })
}

pub async fn run_foreground(opts: ServeOptions) -> Result<()> {
    let driver = Arc::new(Platform::connect(opts.display.as_deref())?);
    let hostname = get_hostname();
    let auth_policy = if opts.allow_members {
        AuthPolicy::TailnetMembers
    } else {
        AuthPolicy::OwnerOnly
    };

    let ts_self = if opts.tailscale {
        let (me, _) = tailscale::status(true)
            .await
            .context("Tailscale is required for --tailscale (start Tailscale and sign in)")?;
        Some(me)
    } else {
        None
    };

    let state = Arc::new(ServerState {
        driver,
        exec_lock: Arc::new(Semaphore::new(1)),
        hostname: hostname.clone(),
        ts_self: ts_self.clone(),
        auth_policy,
    });

    // Write PID file
    let pid_path = config::default_pid_path();
    if let Some(p) = pid_path.parent() {
        let _ = config::ensure_private_dir(p);
    }
    let _ = std::fs::write(&pid_path, format!("{}\n", std::process::id()));

    // 1. Local Unix socket listener (0600, owner-only via filesystem permissions)
    let sock_path = opts.socket.unwrap_or_else(config::default_socket_path);
    if let Some(parent) = sock_path.parent() {
        config::ensure_private_dir(parent)?;
    }
    if sock_path.exists() {
        let _ = std::fs::remove_file(&sock_path);
    }
    let unix_listener = UnixListener::bind(&sock_path)
        .with_context(|| format!("failed to bind Unix socket {}", sock_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
    }

    eprintln!("world server v{} listening:", env!("CARGO_PKG_VERSION"));
    eprintln!("  local:     unix://{}", sock_path.display());

    // 2. Optional Tailscale listener (binds strictly to this device's 100.x Tailscale IP!)
    let tcp_listener = if let Some(ref me) = ts_self {
        let bind_addr = SocketAddr::new(IpAddr::V4(me.ip), opts.port);
        let l = TcpListener::bind(bind_addr)
            .await
            .with_context(|| format!("failed to bind Tailscale listener on {bind_addr}"))?;
        eprintln!(
            "  tailscale: tailnet://{}:{} ({})",
            me.dns_name,
            opts.port,
            auth_policy.label()
        );
        Some(l)
    } else {
        None
    };

    // Print permission summary upfront on macOS
    if let Ok(st) = state.driver.status() {
        eprintln!(
            "  desktop:   {} {}x{} (screen_recording={}, accessibility={})",
            st.platform, st.screen.0, st.screen.1, st.screen_recording, st.accessibility
        );
    }

    // Spawn Unix accept loop
    let unix_state = state.clone();
    let unix_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = unix_listener.accept().await else {
                break;
            };
            let st = unix_state.clone();
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let svc = service_fn(move |req| {
                    handle_request(st.clone(), req, "local-unix".to_string())
                });
                let _ = http1::Builder::new().serve_connection(io, svc).await;
            });
        }
    });

    // Optional Tailscale accept loop
    let tcp_task = tcp_listener.map(|listener| {
        let tcp_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer_addr)) = listener.accept().await else {
                    break;
                };
                let st = tcp_state.clone();
                tokio::spawn(async move {
                    let Some(ref me) = st.ts_self else { return };
                    match tailscale::authorize_peer(peer_addr, me, st.auth_policy).await {
                        Ok(caller) => {
                            let label = format!("{} ({})", caller.login_name, caller.node_name);
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req| {
                                handle_request(st.clone(), req, label.clone())
                            });
                            let _ = http1::Builder::new().serve_connection(io, svc).await;
                        }
                        Err(e) => {
                            tracing::warn!("rejected tailnet peer {peer_addr}: {e}");
                        }
                    }
                });
            }
        })
    });

    // Graceful shutdown on Ctrl+C / SIGTERM
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = sigterm.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }

    unix_task.abort();
    if let Some(t) = tcp_task {
        t.abort();
    }
    let _ = std::fs::remove_file(&sock_path);
    let _ = std::fs::remove_file(&pid_path);
    Ok(())
}

/// Start detached background server (like `rex server start`).
pub async fn start_background(tailscale: bool, port: u16, allow_members: bool, display: Option<String>) -> Result<PathBuf> {
    let sock = config::default_socket_path();
    // Already running?
    if sock.exists() && crate::client::Client::local().status().await.is_ok() {
        return Ok(sock);
    }
    let exe = std::env::current_exe().context("cannot determine current executable")?;
    let log_path = config::default_log_path();
    if let Some(p) = log_path.parent() {
        config::ensure_private_dir(p)?;
    }
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| format!("cannot open log {}", log_path.display()))?;
    let err_file = log_file.try_clone()?;

    let mut cmd = std::process::Command::new(exe);
    cmd.arg("server").arg("run");
    if tailscale {
        cmd.arg("--tailscale");
        cmd.arg("--port").arg(port.to_string());
    }
    if allow_members {
        cmd.arg("--tailscale-allow-members");
    }
    if let Some(ref d) = display {
        cmd.arg("--display").arg(d);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc_setsid();
                Ok(())
            });
        }
    }
    let _child = cmd.spawn().context("failed to spawn detached world server")?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if crate::client::Client::local().status().await.is_ok() {
            return Ok(sock);
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    bail!("world server did not come up in 5s (check {})", log_path.display())
}

#[cfg(unix)]
fn libc_setsid() {
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        let _ = setsid();
    }
}

pub fn stop_background() -> Result<bool> {
    let pid_path = config::default_pid_path();
    let Ok(raw) = std::fs::read_to_string(&pid_path) else {
        return Ok(false);
    };
    let pid: i32 = raw.trim().parse().context("invalid server.pid")?;
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let rc = unsafe { kill(pid, 15) }; // SIGTERM
        if rc != 0 {
            let _ = std::fs::remove_file(&pid_path);
            return Ok(false);
        }
    }
    for _ in 0..30 {
        if !pid_path.exists() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&pid_path);
    Ok(true)
}

/// Install a native login daemon (launchd LaunchAgent on macOS, systemd --user on Linux).
pub fn install_service(tailscale: bool, port: u16, allow_members: bool) -> Result<String> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let exe_str = exe.display().to_string();

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let agents_dir = PathBuf::from(&home).join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents_dir)?;
        let plist_path = agents_dir.join("dev.world.server.plist");
        let log_path = config::default_log_path();
        if let Some(p) = log_path.parent() {
            config::ensure_private_dir(p)?;
        }
        let mut args = vec![
            format!("        <string>{exe_str}</string>"),
            "        <string>server</string>".to_string(),
            "        <string>run</string>".to_string(),
        ];
        if tailscale {
            args.push("        <string>--tailscale</string>".to_string());
            args.push("        <string>--port</string>".to_string());
            args.push(format!("        <string>{port}</string>"));
        }
        if allow_members {
            args.push("        <string>--tailscale-allow-members</string>".to_string());
        }
        let plist = format!(
r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>dev.world.server</string>
    <key>ProgramArguments</key>
    <array>
{}
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>{}</string>
    <key>StandardErrorPath</key>
    <string>{}</string>
</dict>
</plist>
"#,
            args.join("\n"),
            log_path.display(),
            log_path.display()
        );
        std::fs::write(&plist_path, plist)?;
        let _ = std::process::Command::new("launchctl").args(["unload", "-w"]).arg(&plist_path).status();
        let st = std::process::Command::new("launchctl").args(["load", "-w"]).arg(&plist_path).status()?;
        ensure!(st.success(), "launchctl load failed");
        Ok(format!("installed macOS LaunchAgent {}", plist_path.display()))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let unit_dir = PathBuf::from(&home).join(".config/systemd/user");
        std::fs::create_dir_all(&unit_dir)?;
        let unit_path = unit_dir.join("world.service");
        let mut flags = String::from("server run");
        if tailscale {
            flags.push_str(&format!(" --tailscale --port {port}"));
        }
        if allow_members {
            flags.push_str(" --tailscale-allow-members");
        }
        let unit = format!(
r#"[Unit]
Description=World native desktop control server
After=network-online.target

[Service]
ExecStart={exe_str} {flags}
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
"#
        );
        std::fs::write(&unit_path, unit)?;
        let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        let st = std::process::Command::new("systemctl").args(["--user", "enable", "--now", "world.service"]).status()?;
        ensure!(st.success(), "systemctl --user enable --now world.service failed");
        Ok(format!("installed systemd user service {}", unit_path.display()))
    }
}

pub fn uninstall_service() -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let plist_path = PathBuf::from(&home).join("Library/LaunchAgents/dev.world.server.plist");
        let _ = std::process::Command::new("launchctl").args(["unload", "-w"]).arg(&plist_path).status();
        let _ = std::fs::remove_file(&plist_path);
        Ok(format!("removed {}", plist_path.display()))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let unit_path = PathBuf::from(&home).join(".config/systemd/user/world.service");
        let _ = std::process::Command::new("systemctl").args(["--user", "disable", "--now", "world.service"]).status();
        let _ = std::fs::remove_file(&unit_path);
        let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        Ok(format!("removed {}", unit_path.display()))
    }
}
