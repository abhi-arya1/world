//! Multi-host registry for World.app (Local + Saved + Tailscale peer discovery).
//! Persisted at `~/.world/app-hosts.json` (override root with `WORLD_HOME`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub const LOCAL_HOST_ID: &str = "local";
pub const DEFAULT_WORLD_PORT: u16 = 47831;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostSource {
    Local,
    Saved,
    Tailscale,
}

impl HostSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Saved => "Saved",
            Self::Tailscale => "Tailscale",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEntry {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub is_local: bool,
    pub source: HostSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostsConfig {
    pub selected_host_id: String,
    pub saved_hosts: Vec<HostEntry>,
}

impl Default for HostsConfig {
    fn default() -> Self {
        Self {
            selected_host_id: LOCAL_HOST_ID.to_string(),
            saved_hosts: Vec::new(),
        }
    }
}

pub fn local_host_entry() -> HostEntry {
    let name = if cfg!(target_os = "macos") {
        "This Mac"
    } else {
        "This Machine"
    };
    HostEntry {
        id: LOCAL_HOST_ID.to_string(),
        name: name.to_string(),
        base_url: format!("http://127.0.0.1:{DEFAULT_WORLD_PORT}"),
        is_local: true,
        source: HostSource::Local,
    }
}

pub fn hosts_config_path() -> PathBuf {
    crate::settings::world_home_dir().join("app-hosts.json")
}

impl HostsConfig {
    pub fn load() -> Self {
        Self::load_from(&hosts_config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(mut parsed) = serde_json::from_str::<Self>(&raw) {
                parsed.saved_hosts.retain(|h| !h.is_local && !h.base_url.trim().is_empty());
                for h in &mut parsed.saved_hosts {
                    if let Ok(norm) = normalize_host_url(&h.base_url) {
                        h.base_url = norm;
                    }
                    h.is_local = false;
                    h.source = HostSource::Saved;
                    if h.id.trim().is_empty() {
                        h.id = derive_host_id(&h.base_url);
                    }
                    if h.name.trim().is_empty() {
                        h.name = derive_host_name(&h.base_url);
                    }
                }
                if parsed.selected_host_id.trim().is_empty() {
                    parsed.selected_host_id = LOCAL_HOST_ID.to_string();
                }
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        self.save_to(&hosts_config_path());
    }

    pub fn save_to(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let clean = Self {
            selected_host_id: if self.selected_host_id.trim().is_empty() {
                LOCAL_HOST_ID.to_string()
            } else {
                self.selected_host_id.clone()
            },
            saved_hosts: self
                .saved_hosts
                .iter()
                .filter(|h| !h.is_local && h.source == HostSource::Saved)
                .cloned()
                .collect(),
        };
        if let Ok(raw) = serde_json::to_string_pretty(&clean) {
            let _ = std::fs::write(path, raw);
        }
    }
}

/// Normalize a user-entered host address into a canonical HTTP/HTTPS base URL without trailing slash.
///
/// Examples:
/// - `100.74.126.72` -> `http://100.74.126.72:47831`
/// - `100.74.126.72:47831` -> `http://100.74.126.72:47831`
/// - `world-abhia.taildd57cd.ts.net` -> `https://world-abhia.taildd57cd.ts.net`
/// - `https://world-abhia.taildd57cd.ts.net/` -> `https://world-abhia.taildd57cd.ts.net`
pub fn normalize_host_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Enter a host address or Tailscale URL".to_string());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Host address cannot contain spaces".to_string());
    }

    if let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    {
        let authority = rest.split('/').next().unwrap_or("");
        if authority.is_empty() || authority.starts_with(':') {
            return Err("Invalid URL: missing hostname".to_string());
        }
        return Ok(trimmed.to_string());
    }

    if trimmed.contains("://") {
        return Err("Only http:// and https:// URLs are supported".to_string());
    }

    let authority = trimmed.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.starts_with(':') {
        return Err("Invalid host address".to_string());
    }

    // Explicit port (e.g. 100.74.126.72:47831 or box.local:47831 or [::1]:47831)
    let has_port = if let Some(after_bracket) = authority.strip_prefix('[') {
        after_bracket.contains("]:")
    } else {
        authority.rsplit_once(':').is_some_and(|(_, p)| {
            !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())
        })
    };
    if has_port {
        return Ok(format!("http://{trimmed}"));
    }

    // Bare IPv4 address or localhost -> default HTTP port 47831
    if authority.eq_ignore_ascii_case("localhost") || authority.parse::<std::net::Ipv4Addr>().is_ok() {
        return Ok(format!("http://{authority}:{DEFAULT_WORLD_PORT}"));
    }

    // Bare dotted domain (e.g. world-abhia.taildd57cd.ts.net) -> HTTPS
    if authority.contains('.') {
        return Ok(format!("https://{trimmed}"));
    }

    // Single-label hostname (e.g. world-abhia) -> HTTP with default port
    Ok(format!("http://{authority}:{DEFAULT_WORLD_PORT}"))
}

/// Derive a clean human-readable display name from a normalized base URL.
pub fn derive_host_name(base_url: &str) -> String {
    let without_scheme = base_url
        .strip_prefix("https://")
        .or_else(|| base_url.strip_prefix("http://"))
        .unwrap_or(base_url);
    let authority = without_scheme.split('/').next().unwrap_or(without_scheme);
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .unwrap_or(authority)
            .trim_start_matches('[')
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    if host.parse::<std::net::Ipv4Addr>().is_ok() || host.contains(':') {
        return host.to_string();
    }
    let first_label = host.split('.').next().unwrap_or(host);
    let cleaned = first_label
        .strip_prefix("world-")
        .or_else(|| first_label.strip_prefix("WORLD-"))
        .unwrap_or(first_label);
    if cleaned.is_empty() {
        host.to_string()
    } else {
        cleaned.to_string()
    }
}

/// Derive a stable ID for a saved remote host from its normalized URL.
pub fn derive_host_id(base_url: &str) -> String {
    let slug: String = base_url
        .strip_prefix("https://")
        .or_else(|| base_url.strip_prefix("http://"))
        .unwrap_or(base_url)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("saved-{}", slug.trim_matches('-'))
}

/// Build a saved `HostEntry` from raw user input.
pub fn make_saved_host(raw_input: &str) -> Result<HostEntry, String> {
    let base_url = normalize_host_url(raw_input)?;
    let name = derive_host_name(&base_url);
    let id = derive_host_id(&base_url);
    Ok(HostEntry {
        id,
        name,
        base_url,
        is_local: false,
        source: HostSource::Saved,
    })
}

/// Merge Local + Saved + Tailscale-discovered hosts in deterministic order without duplicate URLs.
pub fn merge_hosts(saved: &[HostEntry], discovered: &[HostEntry]) -> Vec<HostEntry> {
    let mut out = Vec::with_capacity(1 + saved.len() + discovered.len());
    out.push(local_host_entry());
    for entry in saved {
        if entry.is_local {
            continue;
        }
        if !out.iter().any(|h| h.base_url.eq_ignore_ascii_case(&entry.base_url)) {
            out.push(entry.clone());
        }
    }
    for entry in discovered {
        if entry.is_local {
            continue;
        }
        if !out.iter().any(|h| h.base_url.eq_ignore_ascii_case(&entry.base_url)) {
            out.push(entry.clone());
        }
    }
    out
}

/// Parse `tailscale status --json` output and return online peers whose DNSName starts with `world-`,
/// skipping the local machine's own node.
pub fn parse_tailscale_peers(json_str: &str) -> Vec<HostEntry> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return Vec::new();
    };
    let self_id = v
        .get("Self")
        .and_then(|s| s.get("ID"))
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let self_dns = v
        .get("Self")
        .and_then(|s| s.get("DNSName"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim_end_matches('.').to_ascii_lowercase())
        .unwrap_or_default();

    let Some(peers) = v.get("Peer").and_then(|p| p.as_object()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for peer in peers.values() {
        let online = peer.get("Online").and_then(|x| x.as_bool()).unwrap_or(false);
        if !online {
            continue;
        }
        let peer_id = peer.get("ID").and_then(|x| x.as_str()).unwrap_or("");
        if !self_id.is_empty() && peer_id == self_id {
            continue;
        }
        let Some(raw_dns) = peer.get("DNSName").and_then(|x| x.as_str()) else {
            continue;
        };
        let dns = raw_dns.trim().trim_end_matches('.');
        if dns.is_empty() {
            continue;
        }
        if !self_dns.is_empty() && dns.eq_ignore_ascii_case(&self_dns) {
            continue;
        }
        let first_label = dns.split('.').next().unwrap_or("");
        if !first_label.to_ascii_lowercase().starts_with("world-") {
            continue;
        }
        let base_url = format!("https://{dns}");
        let name = derive_host_name(&base_url);
        let id = format!("ts-{}", first_label.to_ascii_lowercase());
        out.push(HostEntry {
            id,
            name,
            base_url,
            is_local: false,
            source: HostSource::Tailscale,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.base_url.cmp(&b.base_url)));
    out
}

/// Best-effort Tailscale peer discovery with a short timeout (never blocks UI startup).
pub fn discover_tailscale_peers() -> Vec<HostEntry> {
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &[
            "tailscale",
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
        ]
    } else {
        &["tailscale", "/usr/bin/tailscale", "/usr/local/bin/tailscale"]
    };

    for bin in candidates {
        let Ok(mut child) = Command::new(bin)
            .args(["status", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };

        let deadline = Instant::now() + Duration::from_millis(2500);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        return Vec::new();
                    }
                    let mut stdout = String::new();
                    if let Some(out) = child.stdout.take() {
                        use std::io::Read;
                        let _ = out.take(2 * 1024 * 1024).read_to_string(&mut stdout);
                    }
                    return parse_tailscale_peers(&stdout);
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Vec::new();
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(_) => return Vec::new(),
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_host_url_handles_ips_domains_and_schemes() {
        assert_eq!(
            normalize_host_url("100.74.126.72").unwrap(),
            "http://100.74.126.72:47831"
        );
        assert_eq!(
            normalize_host_url("100.74.126.72:47831/").unwrap(),
            "http://100.74.126.72:47831"
        );
        assert_eq!(
            normalize_host_url("world-abhia.taildd57cd.ts.net").unwrap(),
            "https://world-abhia.taildd57cd.ts.net"
        );
        assert_eq!(
            normalize_host_url("https://world-abhia.taildd57cd.ts.net///").unwrap(),
            "https://world-abhia.taildd57cd.ts.net"
        );
        assert_eq!(
            normalize_host_url("http://10.0.0.5:9000/").unwrap(),
            "http://10.0.0.5:9000"
        );
        assert!(normalize_host_url("   ").is_err());
        assert!(normalize_host_url("bad host").is_err());
        assert!(normalize_host_url("ftp://example.com").is_err());
    }

    #[test]
    fn hosts_config_round_trip_persists_saved_and_selection() {
        let dir = std::env::temp_dir().join(format!(
            "world-hosts-test-{}",
            std::process::id()
        ));
        let path = dir.join("app-hosts.json");
        let _ = std::fs::remove_dir_all(&dir);

        let saved = make_saved_host("world-linux.taildd57cd.ts.net").unwrap();
        let cfg = HostsConfig {
            selected_host_id: saved.id.clone(),
            saved_hosts: vec![
                saved.clone(),
                local_host_entry(), // should be filtered out on save
            ],
        };
        cfg.save_to(&path);

        let loaded = HostsConfig::load_from(&path);
        assert_eq!(loaded.selected_host_id, saved.id);
        assert_eq!(loaded.saved_hosts.len(), 1);
        assert_eq!(loaded.saved_hosts[0].base_url, "https://world-linux.taildd57cd.ts.net");
        assert_eq!(loaded.saved_hosts[0].name, "linux");
        assert_eq!(loaded.saved_hosts[0].source, HostSource::Saved);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_tailscale_peers_filters_online_world_nodes_and_skips_self() {
        let sample = r#"{
            "Self": {
                "ID": "self-node-1",
                "DNSName": "world-mbp.taildd57cd.ts.net."
            },
            "Peer": {
                "k1": {
                    "ID": "self-node-1",
                    "DNSName": "world-mbp.taildd57cd.ts.net.",
                    "Online": true
                },
                "k2": {
                    "ID": "peer-linux",
                    "DNSName": "world-abhia.taildd57cd.ts.net.",
                    "Online": true
                },
                "k3": {
                    "ID": "peer-offline",
                    "DNSName": "world-old.taildd57cd.ts.net.",
                    "Online": false
                },
                "k4": {
                    "ID": "peer-phone",
                    "DNSName": "abhi-iphone.taildd57cd.ts.net.",
                    "Online": true
                }
            }
        }"#;

        let peers = parse_tailscale_peers(sample);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].id, "ts-world-abhia");
        assert_eq!(peers[0].name, "abhia");
        assert_eq!(peers[0].base_url, "https://world-abhia.taildd57cd.ts.net");
        assert_eq!(peers[0].source, HostSource::Tailscale);
        assert!(!peers[0].is_local);

        // Saved host with same URL takes precedence in merge_hosts
        let saved = vec![make_saved_host("world-abhia.taildd57cd.ts.net").unwrap()];
        let merged = merge_hosts(&saved, &peers);
        assert_eq!(merged.len(), 2);
        assert!(merged[0].is_local);
        assert_eq!(merged[1].source, HostSource::Saved);
    }
}
