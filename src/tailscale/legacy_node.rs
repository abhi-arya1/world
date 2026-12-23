//! Legacy userspace `tailscaled` fallback runtime for dedicated `world-<device>` nodes.
//!
//! Used only when the primary `world-tsnet` helper binary is not installed on the machine.

use anyhow::{Context, Result, anyhow, ensure};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::process::Command;

use super::ManagedNode;
use super::host::{find_tailscale_bin, localapi_get_on, parse_status_value};
use super::state::SelfIdentity;

pub fn find_tailscaled_bin() -> Option<PathBuf> {
    for path in [
        "/usr/sbin/tailscaled",
        "/usr/bin/tailscaled",
        "/opt/homebrew/bin/tailscaled",
        "/usr/local/bin/tailscaled",
    ] {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("tailscaled");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Wire a legacy managed `tailscaled` node to serve HTTPS (:443) and HTTP (:port).
async fn wire_managed_node_serve(
    tailscale_cli: &str,
    ts_sock: &Path,
    serve_sock: &Path,
    me: &SelfIdentity,
    port: u16,
) -> Option<String> {
    let target = format!("unix:{}", serve_sock.display());
    let sock_arg = format!("--socket={}", ts_sock.display());
    let http_flag = format!("--http={port}");

    let https_ok = Command::new(tailscale_cli)
        .arg(&sock_arg)
        .args(["serve", "--bg", "--yes", "--https=443", &target])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    let http_ok = Command::new(tailscale_cli)
        .arg(&sock_arg)
        .args(["serve", "--bg", "--yes", &http_flag, &target])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    if https_ok {
        Some(format!("https://{}", me.dns_name))
    } else if http_ok {
        Some(format!("http://{}:{port}", me.dns_name))
    } else {
        None
    }
}

pub(super) async fn start_legacy_tailscaled(
    hostname: &str,
    state_dir: &Path,
    serve_sock: &Path,
    port: u16,
    auth_key: Option<&str>,
) -> Result<ManagedNode> {
    let tailscaled = find_tailscaled_bin().ok_or_else(|| {
        anyhow!("neither world-tsnet nor tailscaled found (install world-tsnet or use --tailscale-mode host)")
    })?;
    let tailscale_cli = find_tailscale_bin();
    let node_dir = state_dir.join("tsnet");
    crate::config::ensure_private_dir(&node_dir)?;
    let ts_sock = node_dir.join("tailscaled.sock");
    if ts_sock.exists() {
        let _ = std::fs::remove_file(&ts_sock);
    }
    let ts_log = node_dir.join("tailscaled.log");
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ts_log)?;
    let err_file = log_file.try_clone()?;

    let child = Command::new(&tailscaled)
        .arg("--tun=userspace-networking")
        .arg(format!("--statedir={}", node_dir.display()))
        .arg(format!("--socket={}", ts_sock.display()))
        .arg("--no-logs-no-support")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file))
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("failed to launch userspace {}", tailscaled.display()))?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ts_sock.exists() && localapi_get_on(&ts_sock, "/localapi/v0/status").await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    ensure!(
        ts_sock.exists(),
        "userspace tailscaled failed to start (check {})",
        ts_log.display()
    );

    let mut up = Command::new(tailscale_cli);
    up.arg(format!("--socket={}", ts_sock.display()))
        .arg("up")
        .arg(format!("--hostname={hostname}"))
        .arg("--accept-dns=false")
        .arg("--timeout=5s")
        .stdin(std::process::Stdio::null());
    if let Some(k) = auth_key.filter(|k| !k.trim().is_empty()) {
        up.arg(format!("--auth-key={}", k.trim()));
    }
    let up_out = tokio::time::timeout(Duration::from_secs(7), up.output()).await;
    let mut auth_url = None;
    if let Ok(Ok(o)) = &up_out {
        let combined = format!(
            "{}
{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        for token in combined.split_whitespace() {
            if token.starts_with("https://login.tailscale.com/") {
                auth_url = Some(token.trim().to_string());
                break;
            }
        }
    }

    let st_json = localapi_get_on(&ts_sock, "/localapi/v0/status").await?;
    if auth_url.is_none() {
        if let Some(u) = st_json["AuthURL"].as_str().filter(|s| !s.is_empty()) {
            auth_url = Some(u.to_string());
        }
    }
    let identity = parse_status_value(&st_json).ok().map(|(me, _)| me);
    let serve_url = if let Some(ref me) = identity {
        wire_managed_node_serve(tailscale_cli, &ts_sock, serve_sock, me, port).await
    } else {
        None
    };

    Ok(ManagedNode {
        child,
        sock_path: ts_sock,
        status_file: None,
        hostname: hostname.to_string(),
        identity,
        auth_url,
        serve_url,
    })
}

pub(super) async fn poll_legacy_login(
    ts_sock: &Path,
    serve_sock: &Path,
    port: u16,
    on_auth_url: impl Fn(String),
) -> Option<(SelfIdentity, String)> {
    let mut last_auth: Option<String> = None;
    let tailscale_cli = find_tailscale_bin();
    for _ in 0..900 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let Ok(st_json) = localapi_get_on(ts_sock, "/localapi/v0/status").await else {
            continue;
        };
        if let Some(u) = st_json["AuthURL"].as_str().filter(|s| !s.is_empty()) {
            if last_auth.as_deref() != Some(u) {
                last_auth = Some(u.to_string());
                on_auth_url(u.to_string());
            }
        }
        if let Ok((me, _)) = parse_status_value(&st_json) {
            let url = wire_managed_node_serve(tailscale_cli, ts_sock, serve_sock, &me, port)
                .await
                .unwrap_or_else(|| format!("https://{}", me.dns_name));
            return Some((me, url));
        }
    }
    None
}
