//! Native Tailscale integration (explicit `TailscaleState` machine + `world-tsnet` primary path).
//!
//! Layout:
//! - `state`: canonical tagged `TailscaleState` enum, `TailscaleMode`, `AuthPolicy`, and DNS helpers.
//! - `tsnet`: primary dedicated `world-<device>` node via bundled `world-tsnet` helper.
//! - `host`: existing host Tailscale CLI/LocalAPI status, peer resolution, WhoIs auth, and `tailscale serve`.
//! - `legacy_node`: fallback userspace `tailscaled` runtime when `world-tsnet` is absent.

mod host;
mod legacy_node;
mod state;
mod tsnet;

use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[allow(unused_imports)]
pub use host::{
    authorize_peer, configure_host_serve, find_tailscale_bin, match_peer, resolve_peer, status,
};
pub use legacy_node::find_tailscaled_bin;
#[allow(unused_imports)]
pub use state::{
    AuthPolicy, CallerIdentity, PeerSummary, SelfIdentity, TailscaleMode, TailscaleState,
    default_world_hostname, is_tailscale_ip, sanitize_dns_label,
};
pub use tsnet::find_tsnet_helper_bin;

pub fn has_dedicated_node_runtime() -> bool {
    find_tsnet_helper_bin().is_some() || find_tailscaled_bin().is_some()
}

/// Managed dedicated userspace Tailscale node (`world-<devicename>.<tailnet>.ts.net`).
/// Prefers the bundled `world-tsnet` helper (zero root, automatic HTTPS :443 + HTTP :47831 on macOS & Linux)
/// and falls back to legacy system `tailscaled` when `world-tsnet` isn't installed.
pub struct ManagedNode {
    pub child: tokio::process::Child,
    pub sock_path: PathBuf,
    pub status_file: Option<PathBuf>,
    pub hostname: String,
    pub identity: Option<SelfIdentity>,
    pub auth_url: Option<String>,
    pub serve_url: Option<String>,
}

impl Drop for ManagedNode {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

pub async fn start_managed_node(
    hostname: &str,
    state_dir: &Path,
    serve_sock: &Path,
    port: u16,
    auth_key: Option<&str>,
    allow_members: bool,
) -> Result<ManagedNode> {
    if let Some(helper) = find_tsnet_helper_bin() {
        return tsnet::start_tsnet_helper(
            &helper,
            hostname,
            state_dir,
            serve_sock,
            port,
            auth_key,
            allow_members,
        )
        .await;
    }
    legacy_node::start_legacy_tailscaled(hostname, state_dir, serve_sock, port, auth_key).await
}

/// Poll a managed node (either `world-tsnet` status.json or legacy `tailscaled` LocalAPI) until login completes.
pub async fn complete_managed_node_login(
    ts_sock: &Path,
    status_file: Option<&Path>,
    serve_sock: &Path,
    port: u16,
    on_auth_url: impl Fn(String),
) -> Option<(SelfIdentity, String)> {
    if let Some(sf) = status_file {
        return tsnet::poll_tsnet_login(sf, on_auth_url).await;
    }
    legacy_node::poll_legacy_login(ts_sock, serve_sock, port, on_auth_url).await
}

/// Path to the legacy managed userspace `tailscaled` socket inside `state_dir/tsnet`.
pub fn managed_node_socket(state_dir: &Path) -> PathBuf {
    state_dir.join("tsnet").join("tailscaled.sock")
}

/// Sign out the managed `world-<device>` node (if running) and clear its tsnet state.
pub async fn logout_managed_node(state_dir: &Path) -> Result<()> {
    let ts_sock = managed_node_socket(state_dir);
    let tailscale_cli = find_tailscale_bin();
    if ts_sock.exists() {
        let _ = Command::new(tailscale_cli)
            .arg(format!("--socket={}", ts_sock.display()))
            .arg("logout")
            .stdin(std::process::Stdio::null())
            .output()
            .await;
    }
    for sub in ["tsnet", "tsnet-node"] {
        let node_dir = state_dir.join(sub);
        if node_dir.exists() {
            let _ = std::fs::remove_dir_all(&node_dir);
        }
    }
    Ok(())
}

/// Rename the running managed `world-<device>` node on the tailnet.
pub async fn rename_managed_node(state_dir: &Path, new_name: &str) -> Result<String> {
    let clean = sanitize_dns_label(new_name)?;
    let ts_sock = managed_node_socket(state_dir);
    ensure!(
        ts_sock.exists(),
        "no managed world-<device> node running (start with 'world server tailscale on')"
    );
    let tailscale_cli = find_tailscale_bin();
    let out = Command::new(tailscale_cli)
        .arg(format!("--socket={}", ts_sock.display()))
        .args(["set", &format!("--hostname={clean}")])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .context("failed to run tailscale set --hostname")?;
    ensure!(
        out.status.success(),
        "tailscale rename failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(clean)
}
