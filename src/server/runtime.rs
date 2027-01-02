//! Foreground server startup, listener orchestration, and graceful shutdown.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::Semaphore;

#[cfg(target_os = "macos")]
use super::env_truthy;
use super::{
    ServeOptions, ServerState, TransportKind, TsRuntime, get_hostname, handle_request,
};
use crate::config;
use crate::platform::{DesktopDriver, Platform};
use crate::tailscale::{self, AuthPolicy, ManagedNode, SelfIdentity, TailscaleMode};

/// Never spam macOS TCC prompts on routine server starts/restarts.
/// Only trigger native OS permission dialogs when explicitly opted in via WORLD_PROMPT_PERMISSIONS=1
/// (and not suppressed by --no-prompt / WORLD_NO_PROMPT=1).
#[cfg(not(target_os = "macos"))]
fn maybe_prompt_permissions_on_startup(_no_prompt: bool) {}

#[cfg(target_os = "macos")]
fn maybe_prompt_permissions_on_startup(no_prompt: bool) {
    if no_prompt || env_truthy("WORLD_NO_PROMPT") || !env_truthy("WORLD_PROMPT_PERMISSIONS") {
        return;
    }
    let stamp = config::default_tcc_prompt_stamp_path();
    if stamp.is_file() {
        return;
    }
    let report = crate::platform::prompt_missing_permissions();
    if report.prompted_screen_recording || report.prompted_accessibility {
        if let Some(p) = stamp.parent() {
            let _ = config::ensure_private_dir(p);
        }
        let _ = std::fs::write(
            &stamp,
            format!(
                "screen_recording={} accessibility={}\n",
                report.screen_recording_granted, report.accessibility_granted
            ),
        );
        let mut missing = Vec::new();
        if !report.screen_recording_granted {
            missing.push("Screen Recording");
        }
        if !report.accessibility_granted {
            missing.push("Accessibility");
        }
        if !missing.is_empty() {
            eprintln!(
                "  permissions: requested macOS {} access (enable world in System Settings -> Privacy & Security, or run 'world setup')",
                missing.join(" & ")
            );
        }
    } else {
        let _ = std::fs::remove_file(&stamp);
    }
}

pub async fn run_foreground(opts: ServeOptions) -> Result<()> {
    let driver = Arc::new(Platform::connect(opts.display.as_deref())?);
    let hostname = get_hostname();
    let auth_policy = if opts.allow_members {
        AuthPolicy::TailnetMembers
    } else {
        AuthPolicy::OwnerOnly
    };

    let effective_ts_mode = if opts.tailscale {
        match opts.tailscale_mode {
            TailscaleMode::Auto => {
                if tailscale::has_dedicated_node_runtime() {
                    TailscaleMode::Node
                } else {
                    TailscaleMode::Host
                }
            }
            explicit => explicit,
        }
    } else {
        TailscaleMode::Host
    };

    let mut ts_self: Option<SelfIdentity> = None;
    let mut ts_mode_label: Option<String> = None;
    let mut ts_url: Option<String> = None;
    let mut ts_auth_url: Option<String> = None;
    let mut managed_node: Option<ManagedNode> = None;
    let mut serve_listener: Option<(UnixListener, PathBuf)> = None;
    let mut tcp_listener: Option<TcpListener> = None;

    if opts.tailscale {
        match effective_ts_mode {
            TailscaleMode::Node => {
                let desired_name = match opts.tailscale_hostname.as_deref() {
                    Some(custom) => tailscale::sanitize_dns_label(custom)?,
                    None => tailscale::default_world_hostname(&hostname),
                };
                let serve_sock = config::runtime_dir().join("serve.sock");
                if let Some(parent) = serve_sock.parent() {
                    config::ensure_private_dir(parent)?;
                }
                if serve_sock.exists() {
                    let _ = std::fs::remove_file(&serve_sock);
                }
                let s_listener = UnixListener::bind(&serve_sock)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &serve_sock,
                        std::fs::Permissions::from_mode(0o600),
                    );
                }
                serve_listener = Some((s_listener, serve_sock.clone()));

                let node = tailscale::start_managed_node(
                    &desired_name,
                    &config::state_dir(),
                    &serve_sock,
                    opts.port,
                    opts.tailscale_auth_key.as_deref(),
                    opts.allow_members,
                )
                .await?;
                ts_self = node.identity.clone();
                ts_url = node.serve_url.clone();
                ts_auth_url = node.auth_url.clone();
                ts_mode_label = Some(format!("node ({})", node.hostname));
                managed_node = Some(node);
            }
            TailscaleMode::Serve => {
                let (me, _) = tailscale::status(true)
                    .await
                    .context("Tailscale is required for --tailscale-mode serve")?;
                let serve_sock = config::runtime_dir().join("serve.sock");
                if let Some(parent) = serve_sock.parent() {
                    config::ensure_private_dir(parent)?;
                }
                if serve_sock.exists() {
                    let _ = std::fs::remove_file(&serve_sock);
                }
                let s_listener = UnixListener::bind(&serve_sock)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &serve_sock,
                        std::fs::Permissions::from_mode(0o660),
                    );
                }
                let url = tailscale::configure_host_serve(&serve_sock, opts.port).await?;
                serve_listener = Some((s_listener, serve_sock));
                ts_self = Some(me);
                ts_url = Some(url);
                ts_mode_label = Some("tailnet-serve".to_string());
            }
            TailscaleMode::Host | TailscaleMode::Auto => {
                let (me, _) = tailscale::status(true)
                    .await
                    .context("Tailscale is required for --tailscale (start Tailscale and sign in)")?;
                let bind_addr = SocketAddr::new(IpAddr::V4(me.ip), opts.port);
                let l = TcpListener::bind(bind_addr)
                    .await
                    .with_context(|| format!("failed to bind Tailscale listener on {bind_addr}"))?;
                ts_url = Some(format!("tailnet://{}:{}", me.dns_name, opts.port));
                ts_self = Some(me);
                ts_mode_label = Some("host-tailnet".to_string());
                tcp_listener = Some(l);
            }
        }
    }

    let state = Arc::new(ServerState {
        driver: driver.clone(),
        exec_lock: Arc::new(Semaphore::new(1)),
        hostname: hostname.clone(),
        ts: std::sync::RwLock::new(TsRuntime {
            self_id: ts_self.clone(),
            mode: ts_mode_label.clone(),
            url: ts_url.clone(),
            auth_url: ts_auth_url.clone(),
        }),
        auth_policy,
        exec_enabled: !opts.no_exec,
        display: opts
            .display
            .clone()
            .or_else(|| std::env::var("DISPLAY").ok().filter(|d| !d.is_empty())),
        displays: Arc::new(crate::displays::DisplayManager::new()),
        recorder: Arc::new(crate::display_record::DisplayRecorder::new()),
    });

    let login_watcher = if let Some(ref node) = managed_node {
        if node.identity.is_none() {
            let watch_state = state.clone();
            let ts_sock = node.sock_path.clone();
            let status_file = node.status_file.clone();
            let serve_sock = config::runtime_dir().join("serve.sock");
            let port = opts.port;
            Some(tokio::spawn(async move {
                let auth_state = watch_state.clone();
                if let Some((me, url)) = tailscale::complete_managed_node_login(
                    &ts_sock,
                    status_file.as_deref(),
                    &serve_sock,
                    port,
                    move |new_auth| {
                        if let Ok(mut g) = auth_state.ts.write() {
                            g.auth_url = Some(new_auth);
                        }
                    },
                )
                .await
                    && let Ok(mut g) = watch_state.ts.write() {
                        g.self_id = Some(me);
                        g.url = Some(url);
                        g.auth_url = None;
                    }
            }))
        } else {
            None
        }
    } else {
        None
    };

    let my_pid = std::process::id();
    let pid_path = config::default_pid_path();
    if let Some(p) = pid_path.parent() {
        let _ = config::ensure_private_dir(p);
    }
    let _ = std::fs::write(&pid_path, format!("{my_pid}\n"));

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
    if let Some(ref mode) = ts_mode_label {
        if let Some(ref me) = ts_self {
            let url = ts_url.as_deref().unwrap_or(&me.dns_name);
            eprintln!("  tailscale: {url} [{mode}, auth={}]", auth_policy.label());
        } else if let Some(ref auth_url) = ts_auth_url {
            eprintln!("  tailscale: sign in required [{mode}] -> {auth_url}");
        }
    }

    maybe_prompt_permissions_on_startup(opts.no_prompt);

    if let Ok(st) = state.driver.status() {
        if let Some(fda) = st.full_disk_access {
            eprintln!(
                "  desktop:   {} {}x{} (screen_recording={}, accessibility={}, full_disk_access={})",
                st.platform, st.screen.0, st.screen.1, st.screen_recording, st.accessibility, fda
            );
        } else {
            eprintln!(
                "  desktop:   {} {}x{} (screen_recording={}, accessibility={})",
                st.platform, st.screen.0, st.screen.1, st.screen_recording, st.accessibility
            );
        }
    }

    // Release It! Bulkhead: bound concurrent connections so slowloris or burst storms cannot exhaust FDs/memory.
    const MAX_CONCURRENT_CONNECTIONS: usize = 256;
    const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);
    let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));

    let unix_state = state.clone();
    let unix_limit = conn_limit.clone();
    let unix_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = unix_listener.accept().await else {
                break;
            };
            let Ok(permit) = unix_limit.clone().acquire_owned().await else {
                break;
            };
            let st = unix_state.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let io = TokioIo::new(stream);
                let svc = service_fn(move |req| {
                    handle_request(
                        st.clone(),
                        req,
                        "local-unix".to_string(),
                        TransportKind::LocalUnix,
                    )
                });
                let mut builder = http1::Builder::new();
                builder
                    .timer(hyper_util::rt::TokioTimer::new())
                    .header_read_timeout(HEADER_READ_TIMEOUT);
                let _ = builder.serve_connection(io, svc).await;
            });
        }
    });

    let serve_sock_to_clean = serve_listener.as_ref().map(|(_, p)| p.clone());
    let serve_limit = conn_limit.clone();
    let serve_task = serve_listener.map(|(listener, _)| {
        let serve_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let Ok(permit) = serve_limit.clone().acquire_owned().await else {
                    break;
                };
                let st = serve_state.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| {
                        handle_request(
                            st.clone(),
                            req,
                            "tailscale-serve".to_string(),
                            TransportKind::TailscaleServeUnix,
                        )
                    });
                    let mut builder = http1::Builder::new();
                    builder
                        .timer(hyper_util::rt::TokioTimer::new())
                        .header_read_timeout(HEADER_READ_TIMEOUT);
                    let _ = builder.serve_connection(io, svc).await;
                });
            }
        })
    });

    let tcp_limit = conn_limit.clone();
    let tcp_task = tcp_listener.map(|listener| {
        let tcp_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer_addr)) = listener.accept().await else {
                    break;
                };
                let _ = stream.set_nodelay(true);
                let Ok(permit) = tcp_limit.clone().acquire_owned().await else {
                    break;
                };
                let st = tcp_state.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let Some(me) = st.ts.read().ok().and_then(|g| g.self_id.clone()) else {
                        return;
                    };
                    match tailscale::authorize_peer(peer_addr, &me, st.auth_policy, None).await {
                        Ok(caller) => {
                            let label = format!("{} ({})", caller.login_name, caller.node_name);
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req| {
                                handle_request(
                                    st.clone(),
                                    req,
                                    label.clone(),
                                    TransportKind::TailscaleTcp,
                                )
                            });
                            let mut builder = http1::Builder::new();
                            builder
                                .timer(hyper_util::rt::TokioTimer::new())
                                .header_read_timeout(HEADER_READ_TIMEOUT);
                            let _ = builder.serve_connection(io, svc).await;
                        }
                        Err(e) => {
                            tracing::warn!("rejected tailnet peer {peer_addr}: {e}");
                        }
                    }
                });
            }
        })
    });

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
    if let Some(t) = login_watcher {
        t.abort();
    }
    if let Some(t) = serve_task {
        t.abort();
    }
    if let Some(t) = tcp_task {
        t.abort();
    }
    drop(managed_node);

    let still_owner = std::fs::read_to_string(&pid_path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .map(|p| p == my_pid)
        .unwrap_or(false);
    if still_owner {
        if let Some(p) = serve_sock_to_clean {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_file(&sock_path);
        let _ = std::fs::remove_file(&pid_path);
    }
    Ok(())
}
