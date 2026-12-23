//! Primary dedicated Tailscale node runtime via the bundled `world-tsnet` helper.
//!
//! `world-tsnet` runs an embedded Go `tsnet.Server` in `~/.world/tsnet-node/` with zero root
//! privileges, automatic HTTPS on `:443`, HTTP on `:47831`, and atomic `status.json` snapshots.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::process::Command;

use super::ManagedNode;
use super::state::{SelfIdentity, TailscaleMode, TailscaleState};

/// Locate the bundled `world-tsnet` helper binary (sibling of `world`, ~/.world/bin, or on PATH / Homebrew / ~/.local/bin).
pub fn find_tsnet_helper_bin() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("world-tsnet");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        for rel in [".world/bin/world-tsnet", ".local/bin/world-tsnet"] {
            let p = PathBuf::from(&home).join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for path in [
        "/opt/homebrew/bin/world-tsnet",
        "/usr/local/bin/world-tsnet",
        "/usr/bin/world-tsnet",
    ] {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("world-tsnet");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct TsnetStatusFile {
    pub state: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub dns_name: String,
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub https_url: String,
    #[serde(default)]
    pub http_url: String,
    #[serde(default)]
    pub auth_url: String,
    #[serde(default)]
    pub owner_login: String,
    #[serde(default)]
    pub owner_id: i64,
    #[serde(default)]
    pub error: String,
}

impl TsnetStatusFile {
    pub(super) fn to_identity(&self) -> Option<SelfIdentity> {
        if self.state != "running" || self.dns_name.is_empty() {
            return None;
        }
        let ip = self.ip.parse::<Ipv4Addr>().ok()?;
        Some(SelfIdentity {
            hostname: self.hostname.clone(),
            dns_name: self.dns_name.clone(),
            ip,
            user_id: self.owner_id,
            login_name: self.owner_login.clone(),
            stable_id: String::new(),
        })
    }

    pub(super) fn best_url(&self) -> Option<String> {
        if !self.https_url.is_empty() {
            Some(self.https_url.clone())
        } else if !self.http_url.is_empty() {
            Some(self.http_url.clone())
        } else if !self.dns_name.is_empty() {
            Some(format!("https://{}", self.dns_name))
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub(super) fn to_tailscale_state(&self) -> TailscaleState {
        let id = self.to_identity();
        let url = self.best_url();
        let auth = if self.auth_url.trim().is_empty() {
            None
        } else {
            Some(self.auth_url.as_str())
        };
        let err = if self.state == "error" && !self.error.trim().is_empty() {
            Some(self.error.as_str())
        } else {
            None
        };
        if self.state == "stopping" {
            return TailscaleState::Stopping;
        }
        let derived = TailscaleState::derive(
            Some("node"),
            id.as_ref(),
            url.as_deref(),
            auth,
            false,
            err,
        );
        match derived {
            TailscaleState::Off => TailscaleState::Starting {
                mode: TailscaleMode::Node,
            },
            other => other,
        }
    }
}

pub(super) fn read_tsnet_status_file(path: &Path) -> Option<TsnetStatusFile> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Spawn the bundled `world-tsnet` sidecar with a scoped state dir and fast initial status probe.
pub(super) async fn start_tsnet_helper(
    helper: &Path,
    hostname: &str,
    state_dir: &Path,
    serve_sock: &Path,
    port: u16,
    auth_key: Option<&str>,
    allow_members: bool,
) -> Result<ManagedNode> {
    let node_dir = state_dir.join("tsnet-node");
    crate::config::ensure_private_dir(&node_dir)?;
    // Clean up any stale world-tsnet helper holding this state dir before spawning a fresh one.
    let _ = std::process::Command::new("pkill")
        .args(["-f", "world-tsnet"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    let status_file = node_dir.join("status.json");
    let _ = std::fs::remove_file(&status_file);
    let log_path = node_dir.join("world-tsnet.log");
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let err_file = log_file.try_clone()?;

    let mut cmd = Command::new(helper);
    cmd.arg(format!("--hostname={hostname}"))
        .arg(format!("--state-dir={}", node_dir.display()))
        .arg(format!("--upstream-sock={}", serve_sock.display()))
        .arg(format!("--status-file={}", status_file.display()))
        .arg(format!("--http-port={port}"))
        .arg("--https-port=443")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file))
        .kill_on_drop(true);
    if allow_members {
        cmd.arg("--allow-members");
    }
    if let Some(k) = auth_key.filter(|k| !k.trim().is_empty()) {
        cmd.arg(format!("--auth-key={}", k.trim()));
    }
    let child = cmd
        .spawn()
        .with_context(|| format!("failed to launch {}", helper.display()))?;

    // Fast non-blocking check (300ms): let the local bridge bind immediately while
    // poll_tsnet_login watches status.json in the background.
    let deadline = Instant::now() + Duration::from_millis(300);
    let mut identity = None;
    let mut auth_url = None;
    let mut serve_url = None;
    while Instant::now() < deadline {
        if let Some(snap) = read_tsnet_status_file(&status_file) {
            if let Some(me) = snap.to_identity() {
                serve_url = snap.best_url();
                identity = Some(me);
                auth_url = None;
                break;
            }
            if !snap.auth_url.is_empty() {
                auth_url = Some(snap.auth_url.clone());
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    Ok(ManagedNode {
        child,
        sock_path: node_dir.join("tsnet.unused"),
        status_file: Some(status_file),
        hostname: hostname.to_string(),
        identity,
        auth_url,
        serve_url,
    })
}

/// Watch `world-tsnet`'s `status.json` until login completes or the 15-minute window expires.
pub(super) async fn poll_tsnet_login(
    status_file: &Path,
    on_auth_url: impl Fn(String),
) -> Option<(SelfIdentity, String)> {
    let mut last_auth: Option<String> = None;
    for _ in 0..900 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if let Some(snap) = read_tsnet_status_file(status_file) {
            if !snap.auth_url.is_empty() && last_auth.as_deref() != Some(snap.auth_url.as_str()) {
                last_auth = Some(snap.auth_url.clone());
                on_auth_url(snap.auth_url.clone());
            }
            if let Some(me) = snap.to_identity() {
                let url = snap
                    .best_url()
                    .unwrap_or_else(|| format!("https://{}", me.dns_name));
                return Some((me, url));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsnet_status_file_maps_cleanly_to_tailscale_state() {
        let needs_auth: TsnetStatusFile = serde_json::from_str(
            r#"{"state":"needs_auth","hostname":"world-box","auth_url":"https://login.tailscale.com/a/abc"}"#,
        )
        .unwrap();
        assert_eq!(
            needs_auth.to_tailscale_state(),
            TailscaleState::NeedsAuth {
                mode: TailscaleMode::Node,
                auth_url: "https://login.tailscale.com/a/abc".into(),
            }
        );

        let running: TsnetStatusFile = serde_json::from_str(
            r#"{"state":"running","hostname":"world-box","dns_name":"world-box.tail.ts.net","ip":"100.64.0.9","https_url":"https://world-box.tail.ts.net","owner_login":"abhi@x","owner_id":7}"#,
        )
        .unwrap();
        assert_eq!(
            running.to_tailscale_state(),
            TailscaleState::Running {
                mode: TailscaleMode::Node,
                url: "https://world-box.tail.ts.net".into(),
                ip: Some("100.64.0.9".into()),
                hostname: Some("world-box".into()),
            }
        );

        let err: TsnetStatusFile = serde_json::from_str(
            r#"{"state":"error","error":"auth key expired"}"#,
        )
        .unwrap();
        assert_eq!(
            err.to_tailscale_state(),
            TailscaleState::Error {
                message: "auth key expired".into(),
            }
        );
    }
}
