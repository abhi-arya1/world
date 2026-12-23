//! Unified World home directory (~/.world/, override with WORLD_HOME) & host configuration.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HostsFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default)]
    pub hosts: BTreeMap<String, HostEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostEntry {
    pub endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_dns: Option<String>,
}

/// Unified World root directory: `~/.world/` (override with `WORLD_HOME`).
pub fn world_dir() -> PathBuf {
    if let Some(custom) = std::env::var_os("WORLD_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(custom);
    }
    home_dir().join(".world")
}

/// Legacy aliases kept so existing callers all resolve to `~/.world/`.
pub fn config_dir() -> PathBuf {
    world_dir()
}

pub fn state_dir() -> PathBuf {
    world_dir()
}

pub fn runtime_dir() -> PathBuf {
    world_dir().join("run")
}

pub fn user_config_path() -> PathBuf {
    world_dir().join("config.js")
}

pub fn settings_path() -> PathBuf {
    world_dir().join("settings.json")
}

pub fn browser_extension_dir() -> PathBuf {
    world_dir().join("browser-extension")
}

pub fn default_socket_path() -> PathBuf {
    runtime_dir().join("server.sock")
}

pub fn default_pid_path() -> PathBuf {
    state_dir().join("server.pid")
}

pub fn default_log_path() -> PathBuf {
    state_dir().join("server.log")
}

pub fn default_tcc_prompt_stamp_path() -> PathBuf {
    state_dir().join("tcc_prompted")
}

pub fn bridge_token_path() -> PathBuf {
    state_dir().join("bridge.token")
}

/// Local Unix domain socket for World.app <-> world server bridge IPC (~/.world/bridge.sock).
/// Immune to TCP port-forwarding collisions on 127.0.0.1:47832 (e.g. Rex / SSH / VS Code).
pub fn bridge_socket_path() -> PathBuf {
    state_dir().join("bridge.sock")
}

/// Load or create a random 0600 loopback bridge token for the local Chrome extension + HUD.
pub fn load_or_create_bridge_token() -> Result<String> {
    let path = bridge_token_path();
    if path.is_file() {
        let raw = std::fs::read_to_string(&path)?;
        let tok = raw.trim();
        if tok.len() >= 16 {
            return Ok(tok.to_string());
        }
    }
    if let Some(p) = path.parent() {
        ensure_private_dir(p)?;
    }
    let mut raw = [0u8; 24];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut raw);
    } else {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for (i, b) in raw.iter_mut().enumerate() {
            *b = ((t >> ((i % 16) * 4)) as u8) ^ (i as u8).wrapping_mul(37);
        }
    }
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&path, format!("{token}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(token)
}

pub fn default_screenshots_dir() -> PathBuf {
    let temp = home_dir().join("Temp");
    if temp.is_dir() {
        return temp.join("world-shots");
    }
    state_dir().join("shots")
}

pub fn hosts_path() -> PathBuf {
    config_dir().join("hosts.json")
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn load_hosts() -> Result<HostsFile> {
    let path = hosts_path();
    let mut cfg = if path.is_file() {
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_json::from_str::<HostsFile>(&raw)
            .with_context(|| format!("invalid JSON in {}", path.display()))?
    } else {
        HostsFile::default()
    };

    // Seamless migration: pick up any legacy ~/.config/world/targets/<name> pins if not already in hosts.json
    let legacy_dir = config_dir().join("targets");
    if legacy_dir.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&legacy_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if cfg.hosts.contains_key(name) {
                    continue;
                }
                if let Ok(raw) = std::fs::read_to_string(&p) {
                    let trimmed = raw.trim();
                    let ip = trimmed.split_once('@').map(|(a, _)| a).unwrap_or(trimmed);
                    if !ip.is_empty() {
                        cfg.hosts.insert(
                            name.to_string(),
                            HostEntry {
                                endpoint: format!("tailnet://{ip}"),
                                os: None,
                                tailscale_dns: None,
                            },
                        );
                    }
                }
            }
        }
    }
    Ok(cfg)
}

pub fn save_hosts(cfg: &HostsFile) -> Result<()> {
    let path = hosts_path();
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    let json = serde_json::to_string_pretty(cfg)?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 64
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn normalize_endpoint(raw: &str) -> Result<String> {
    let s = raw.trim();
    ensure!(!s.is_empty(), "endpoint cannot be empty");
    if s.starts_with("unix://")
        || s.starts_with("http://")
        || s.starts_with("tailnet://")
    {
        return Ok(s.to_string());
    }
    if s.starts_with('/') {
        return Ok(format!("unix://{s}"));
    }
    // Bare hostname, MagicDNS name, or Tailscale IP -> tailnet://
    Ok(format!("tailnet://{s}"))
}

#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_endpoint_schemes() {
        assert_eq!(normalize_endpoint("my-macbook-pro").unwrap(), "tailnet://my-macbook-pro");
        assert_eq!(normalize_endpoint("tailnet://macbook").unwrap(), "tailnet://macbook");
        assert_eq!(normalize_endpoint("/run/world.sock").unwrap(), "unix:///run/world.sock");
        assert_eq!(normalize_endpoint("unix:///tmp/a.sock").unwrap(), "unix:///tmp/a.sock");
        assert_eq!(normalize_endpoint("http://100.64.0.42:47831").unwrap(), "http://100.64.0.42:47831");
        assert!(normalize_endpoint("   ").is_err());
    }

    #[test]
    fn valid_label_rules() {
        assert!(valid_label("macbook"));
        assert!(valid_label("world-devbox_1.local"));
        assert!(!valid_label(""));
        assert!(!valid_label("bad label"));
        assert!(!valid_label("bad/slash"));
    }
}
