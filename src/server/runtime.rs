//! Foreground server startup, listener orchestration, and graceful shutdown.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::Semaphore;

use super::fs_routes::BrowserFetchHub;
use super::{
    ServeOptions, ServerState, TransportKind, TsRuntime, env_truthy, get_hostname, handle_request,
};
use crate::apps;
use crate::config;
use crate::events::EventBus;
use crate::mods;
use crate::platform::{DesktopDriver, Platform};
use crate::tailscale::{self, AuthPolicy, ManagedNode, SelfIdentity, TailscaleMode};
use crate::types::DEFAULT_BRIDGE_PORT;

/// Never spam macOS TCC prompts on routine server starts/restarts.
/// Only trigger native OS permission dialogs when explicitly opted in via WORLD_PROMPT_PERMISSIONS=1
/// (and not suppressed by --no-prompt / WORLD_NO_PROMPT=1).
fn maybe_prompt_permissions_on_startup(no_prompt: bool) {
    if no_prompt || env_truthy("WORLD_NO_PROMPT") || !env_truthy("WORLD_PROMPT_PERMISSIONS") {
        return;
    }
    #[cfg(target_os = "macos")]
    {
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
                    "  permissions: requested macOS {} access (enable world in System Settings -> Privacy & Security)",
                    missing.join(" & ")
                );
            }
        } else {
            let _ = std::fs::remove_file(&stamp);
        }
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

    // Determine effective Tailscale mode when --tailscale is requested:
    // - Auto: if tailscaled binary is available on this machine, launch dedicated world-<devicename> userspace node;
    //         otherwise use the machine's existing Tailscale daemon (zero extra login, works with Mac App Store Tailscale!).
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

    let events_bus = EventBus::new();
    let bridge_port: u16 = std::env::var("WORLD_BRIDGE_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_BRIDGE_PORT);
    let bridge_token = config::load_or_create_bridge_token()
        .unwrap_or_else(|_| "world-local-bridge".to_string());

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
        last_view: Arc::new(std::sync::RwLock::new(None)),
        last_ax_hash: Arc::new(std::sync::RwLock::new(None)),
        auth_policy,
        exec_enabled: !opts.no_exec,
        display: opts
            .display
            .clone()
            .or_else(|| std::env::var("DISPLAY").ok().filter(|d| !d.is_empty())),
        events: events_bus.clone(),
        browser_fetch: Arc::new(BrowserFetchHub::new()),
        displays: Arc::new(crate::displays::DisplayManager::new()),
        recorder: Arc::new(crate::display_record::DisplayRecorder::new()),
        bridge_port,
        bridge_token,
    });

    // Lazy OS event watcher + deterministic event-mod runner + live apps/state fs watcher
    // + display trajectory event tracer (internal subscriber: zero idle overhead).
    // Wire egress allowlist proxy block callback -> EventBus `policy_blocked`
    {
        let ev_egress = events_bus.clone();
        state.displays.set_egress_block_callback(Arc::new(move |disp_id, host, reason| {
            ev_egress.emit(
                "policy_blocked",
                "egress_proxy",
                serde_json::json!({
                    "id": disp_id,
                    "domain": host,
                    "error": reason,
                    "source": "egress_proxy",
                }),
            );
        }));
    }

    // Lightweight background reaper for expired displays (zero work when 0 displays are active)
    let display_reaper_task = {
        let displays = state.displays.clone();
        let recorder = state.recorder.clone();
        let ev_reaper = events_bus.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                if !displays.has_displays() {
                    continue;
                }
                let now_ms = crate::events::now_ms();
                let d_clone = displays.clone();
                let r_clone = recorder.clone();
                let reaped = tokio::task::spawn_blocking(move || {
                    let expired = d_clone.reap_expired(now_ms);
                    for (info, _) in &expired {
                        let _ = r_clone.stop(&info.id);
                    }
                    expired
                })
                .await
                .unwrap_or_default();
                for (info, reason) in reaped {
                    ev_reaper.emit(
                        "display_expired",
                        "reaper",
                        serde_json::json!({
                            "id": info.id,
                            "name": info.name,
                            "reason": reason,
                            "ttl_secs": info.ttl_secs,
                            "idle_ttl_secs": info.idle_ttl_secs,
                            "expires_at": info.expires_at,
                        }),
                    );
                }
            }
        })
    };

    let event_watcher_task = events_bus.spawn_watcher(driver);
    let _apps_watcher_task = apps::spawn_fs_watcher(events_bus.clone());
    let _webhook_dispatcher_task = apps::spawn_event_webhook_dispatcher(events_bus.clone());
    let record_tracer_task = state.recorder.spawn_event_tracer(events_bus.clone());
    let mod_runner_task = mods::spawn_event_mod_runner(events_bus, state.exec_enabled);

    // Localhost-only browser/HUD bridge (127.0.0.1:47832, gated by 0600 bridge.token)
    let bridge_listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], bridge_port)))
        .await
        .ok();

    // Local Unix domain socket bridge (~/.world/bridge.sock, 0600) for World.app <-> server IPC.
    // Immune to TCP port-forwarding collisions on 127.0.0.1:47832 (e.g. Rex / SSH / VS Code).
    let bridge_sock_path = config::bridge_socket_path();
    if let Some(parent) = bridge_sock_path.parent() {
        let _ = config::ensure_private_dir(parent);
    }
    if bridge_sock_path.exists() {
        let _ = std::fs::remove_file(&bridge_sock_path);
    }
    let bridge_unix_listener = match UnixListener::bind(&bridge_sock_path) {
        Ok(l) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &bridge_sock_path,
                    std::fs::Permissions::from_mode(0o600),
                );
            }
            Some(l)
        }
        Err(e) => {
            tracing::warn!(
                "failed to bind bridge Unix socket {}: {e}",
                bridge_sock_path.display()
            );
            None
        }
    };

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
                {
                    eprintln!("  tailscale: signed in & ready -> {url} ({})", me.ip);
                    if let Ok(mut g) = watch_state.ts.write() {
                        g.self_id = Some(me);
                        g.url = Some(url);
                        g.auth_url = None;
                    }
                }
            }))
        } else {
            None
        }
    } else {
        None
    };

    // Write PID file (recording ownership so a retiring server never unlinks a newer server's sockets)
    let my_pid = std::process::id();
    let pid_path = config::default_pid_path();
    if let Some(p) = pid_path.parent() {
        let _ = config::ensure_private_dir(p);
    }
    let _ = std::fs::write(&pid_path, format!("{my_pid}\n"));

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
    if bridge_unix_listener.is_some() {
        eprintln!("  app-ipc:   unix://{}", bridge_sock_path.display());
    }
    if bridge_listener.is_some() {
        eprintln!(
            "  bridge:    http://127.0.0.1:{bridge_port} (mods + HUD, token in ~/.world/bridge.token)"
        );
    }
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
        eprintln!(
            "  desktop:   {} {}x{} (screen_recording={}, accessibility={})",
            st.platform, st.screen.0, st.screen.1, st.screen_recording, st.accessibility
        );
    }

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
                    handle_request(
                        st.clone(),
                        req,
                        "local-unix".to_string(),
                        TransportKind::LocalUnix,
                    )
                });
                let _ = http1::Builder::new().serve_connection(io, svc).await;
            });
        }
    });

    let bridge_task = bridge_listener.map(|listener| {
        let bridge_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let st = bridge_state.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| {
                        handle_request(
                            st.clone(),
                            req,
                            "local-bridge".to_string(),
                            TransportKind::LocalBridge,
                        )
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        })
    });

    let bridge_unix_task = bridge_unix_listener.map(|listener| {
        let bridge_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let st = bridge_state.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| {
                        handle_request(
                            st.clone(),
                            req,
                            "local-bridge-unix".to_string(),
                            TransportKind::LocalBridgeUnix,
                        )
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        })
    });

    let serve_sock_to_clean = serve_listener.as_ref().map(|(_, p)| p.clone());
    let serve_task = serve_listener.map(|(listener, _)| {
        let serve_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let st = serve_state.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| {
                        handle_request(
                            st.clone(),
                            req,
                            "tailscale-serve".to_string(),
                            TransportKind::TailscaleServeUnix,
                        )
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        })
    });

    let tcp_task = tcp_listener.map(|listener| {
        let tcp_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer_addr)) = listener.accept().await else {
                    break;
                };
                let st = tcp_state.clone();
                tokio::spawn(async move {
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
    display_reaper_task.abort();
    event_watcher_task.abort();
    record_tracer_task.abort();
    mod_runner_task.abort();
    if let Some(t) = bridge_task {
        t.abort();
    }
    if let Some(t) = bridge_unix_task {
        t.abort();
    }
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
    // Only unlink shared sockets & PID file if we are still the active server PID.
    // Prevents an exiting/restarting old server from deleting a newer server's serve.sock (which caused 502s).
    let still_owner = std::fs::read_to_string(&pid_path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .map(|p| p == my_pid)
        .unwrap_or(false);
    if still_owner {
        if let Some(p) = serve_sock_to_clean {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_file(&bridge_sock_path);
        let _ = std::fs::remove_file(&sock_path);
        let _ = std::fs::remove_file(&pid_path);
    }
    Ok(())
}
