//! Explicit Tailscale state machine (`TailscaleState`), mode/policy types, and DNS helpers.
//!
//! `TailscaleState` is the single canonical representation of the daemon's Tailscale lifecycle,
//! replacing ad-hoc inference across optional `ip` / `url` / `auth_url` / `mode` fields.

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelfIdentity {
    pub hostname: String,
    pub dns_name: String,
    pub ip: Ipv4Addr,
    pub user_id: i64,
    pub login_name: String,
    pub stable_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerSummary {
    pub hostname: String,
    pub dns_name: String,
    pub short_name: String,
    pub ip: Ipv4Addr,
    pub os: String,
    pub online: bool,
    pub user_id: i64,
    pub stable_id: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct CallerIdentity {
    pub ip: Ipv4Addr,
    pub node_name: String,
    pub login_name: String,
    pub user_id: i64,
    pub stable_id: String,
    pub expired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthPolicy {
    /// Default (matches Rex): only devices belonging to the same Tailscale user (node owner).
    OwnerOnly,
    /// Allow any identified peer on the tailnet permitted by ACLs.
    TailnetMembers,
}

impl AuthPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            AuthPolicy::OwnerOnly => "tailnet-owner",
            AuthPolicy::TailnetMembers => "tailnet-members",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TailscaleMode {
    /// Auto: if dedicated `world-tsnet` / `tailscaled` runtime is available, join as `world-<devicename>.*.ts.net`;
    /// otherwise use the host's existing Tailscale daemon with zero extra login.
    Auto,
    /// Always bind on the host's existing Tailscale IP + LocalAPI/CLI WhoIs (zero extra login, works with Mac App Store Tailscale).
    Host,
    /// Expose via the host's existing `tailscale serve` CLI onto a dedicated serve Unix socket.
    Serve,
    /// Spawn a dedicated userspace node (`world-tsnet` primary, legacy `tailscaled` fallback) named `world-<devicename>`.
    Node,
}

impl TailscaleMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "host" | "tailnet" => Ok(Self::Host),
            "serve" | "tailnet-serve" => Ok(Self::Serve),
            "node" | "tsnet" => Ok(Self::Node),
            other => bail!("unknown tailscale mode {other:?} (use auto, host, serve, or node)"),
        }
    }

    /// Parse a runtime mode label (such as `"node (world-devbox)"`, `"tailnet-serve"`, `"host-tailnet"`).
    pub fn from_runtime_label(label: &str) -> Option<Self> {
        let low = label.trim().to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        if low.starts_with("node") || low == "tsnet" {
            Some(Self::Node)
        } else if low == "serve" || low == "tailnet-serve" {
            Some(Self::Serve)
        } else if low == "host" || low == "host-tailnet" || low == "tailnet" {
            Some(Self::Host)
        } else if low == "auto" {
            Some(Self::Auto)
        } else {
            None
        }
    }
}

/// Canonical tagged state machine for World's Tailscale lifecycle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TailscaleState {
    Off,
    Starting {
        mode: TailscaleMode,
    },
    NeedsAuth {
        mode: TailscaleMode,
        auth_url: String,
    },
    Running {
        mode: TailscaleMode,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ip: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hostname: Option<String>,
    },
    Stopping,
    Error {
        message: String,
    },
}

impl TailscaleState {
    /// Short snake_case tag name for logging and diagnostics.
    #[allow(dead_code)]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Starting { .. } => "starting",
            Self::NeedsAuth { .. } => "needs_auth",
            Self::Running { .. } => "running",
            Self::Stopping => "stopping",
            Self::Error { .. } => "error",
        }
    }

    /// Derive the canonical `TailscaleState` from the runtime fields stored on `ServerState`.
    ///
    /// Precedence:
    /// 1. Explicit `error` -> `Error`
    /// 2. `stopping == true` -> `Stopping`
    /// 3. Active `self_id` or non-empty `url` -> `Running`
    /// 4. Non-empty `auth_url` -> `NeedsAuth`
    /// 5. Mode configured (enabled) but no identity/url/auth_url yet -> `Starting`
    /// 6. Otherwise -> `Off`
    pub fn derive(
        mode_label: Option<&str>,
        self_id: Option<&SelfIdentity>,
        url: Option<&str>,
        auth_url: Option<&str>,
        stopping: bool,
        error: Option<&str>,
    ) -> Self {
        if let Some(msg) = error.map(str::trim).filter(|s| !s.is_empty()) {
            return Self::Error {
                message: msg.to_string(),
            };
        }
        if stopping {
            return Self::Stopping;
        }
        let parsed_mode = mode_label.and_then(TailscaleMode::from_runtime_label);
        let clean_url = url.map(str::trim).filter(|s| !s.is_empty());
        let clean_auth = auth_url.map(str::trim).filter(|s| !s.is_empty());

        if self_id.is_some() || clean_url.is_some() {
            let mode = parsed_mode.unwrap_or(TailscaleMode::Host);
            let resolved_url = clean_url
                .map(str::to_string)
                .or_else(|| {
                    self_id
                        .map(|s| s.dns_name.trim())
                        .filter(|d| !d.is_empty())
                        .map(|d| format!("https://{d}"))
                })
                .or_else(|| self_id.map(|s| format!("http://{}", s.ip)))
                .unwrap_or_default();
            let ip = self_id.map(|s| s.ip.to_string());
            let hostname = self_id
                .and_then(|s| {
                    let h = s.hostname.trim();
                    if !h.is_empty() {
                        Some(h.to_string())
                    } else if !s.dns_name.trim().is_empty() {
                        Some(s.dns_name.trim().to_string())
                    } else {
                        None
                    }
                })
                .or_else(|| extract_node_hostname_from_label(mode_label));
            return Self::Running {
                mode,
                url: resolved_url,
                ip,
                hostname,
            };
        }

        if let Some(auth) = clean_auth {
            return Self::NeedsAuth {
                mode: parsed_mode.unwrap_or(TailscaleMode::Node),
                auth_url: auth.to_string(),
            };
        }

        if let Some(mode) = parsed_mode {
            return Self::Starting { mode };
        }

        Self::Off
    }

    /// Whether transitioning from `self` to `next` is legal in the Tailscale lifecycle.
    #[allow(dead_code)]
    pub fn can_transition_to(&self, next: &Self) -> bool {
        if self.tag() == next.tag() {
            return true;
        }
        match (self, next) {
            // From Off: can start, jump straight to NeedsAuth/Running on fast boot, or report Error.
            (Self::Off, Self::Starting { .. } | Self::NeedsAuth { .. } | Self::Running { .. } | Self::Error { .. }) => true,
            (Self::Off, Self::Stopping) => false,

            // From Starting: can prompt auth, become Running, stop, or fail.
            (Self::Starting { .. }, Self::NeedsAuth { .. } | Self::Running { .. } | Self::Stopping | Self::Error { .. } | Self::Off) => true,

            // From NeedsAuth: can become Running once signed in, stop, fail, or turn Off.
            (Self::NeedsAuth { .. }, Self::Running { .. } | Self::Stopping | Self::Error { .. } | Self::Off) => true,
            (Self::NeedsAuth { .. }, Self::Starting { .. }) => false,

            // From Running: can stop, re-auth if session expires, fail, or turn Off.
            (Self::Running { .. }, Self::Stopping | Self::NeedsAuth { .. } | Self::Error { .. } | Self::Off) => true,
            (Self::Running { .. }, Self::Starting { .. }) => false,

            // From Stopping: can only reach Off or Error.
            (Self::Stopping, Self::Off | Self::Error { .. }) => true,
            (Self::Stopping, Self::Starting { .. } | Self::NeedsAuth { .. } | Self::Running { .. }) => false,

            // From Error: can recover via Starting/Off, or report Stopping.
            (Self::Error { .. }, Self::Off | Self::Starting { .. } | Self::Stopping) => true,
            (Self::Error { .. }, Self::NeedsAuth { .. } | Self::Running { .. }) => false,

            // Same-variant already handled above.
            _ => false,
        }
    }

    /// Validate and apply a state transition, returning an actionable error on illegal jumps.
    #[allow(dead_code)]
    pub fn transition_to(&self, next: Self) -> Result<Self> {
        ensure!(
            self.can_transition_to(&next),
            "illegal Tailscale state transition: {} -> {}",
            self.tag(),
            next.tag()
        );
        Ok(next)
    }
}

fn extract_node_hostname_from_label(mode_label: Option<&str>) -> Option<String> {
    let label = mode_label?.trim();
    let rest = label.strip_prefix("node (")?.strip_suffix(')')?;
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn is_tailscale_ip(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

/// Convert a machine hostname into a valid Tailscale DNS label prefixed with `world-`.
/// Example: "Alex's MacBook Pro (Work).local" -> "world-alexs-macbook-pro-work".
pub fn default_world_hostname(raw_hostname: &str) -> String {
    let base = raw_hostname
        .trim()
        .strip_suffix(".local")
        .unwrap_or(raw_hostname.trim());
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '\'' || ch == '\u{2019}' {
            // Drop apostrophes ("Alex's" -> "alexs", matching Tailscale's own MagicDNS naming)
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        return "world".to_string();
    }
    if slug.starts_with("world-") {
        slug.chars()
            .take(63)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string()
    } else {
        let full = format!("world-{slug}");
        full.chars()
            .take(63)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string()
    }
}

/// Sanitize an explicit `--tailscale-hostname` into a valid single DNS label (1..=63 chars).
pub fn sanitize_dns_label(raw: &str) -> Result<String> {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '-' || ch == '_' || ch == ' ' {
            if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        }
    }
    let out = out.trim_matches('-').chars().take(63).collect::<String>();
    let out = out.trim_end_matches('-').to_string();
    ensure!(
        !out.is_empty(),
        "tailscale hostname {raw:?} produced an empty DNS label"
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_id() -> SelfIdentity {
        SelfIdentity {
            hostname: "world-devbox".into(),
            dns_name: "world-devbox.tail000000.ts.net".into(),
            ip: Ipv4Addr::new(100, 64, 0, 11),
            user_id: 42,
            login_name: "abhi@example.com".into(),
            stable_id: "node-1".into(),
        }
    }

    #[test]
    fn derive_covers_all_states_and_edge_cases() {
        assert_eq!(
            TailscaleState::derive(None, None, None, None, false, None),
            TailscaleState::Off
        );
        assert_eq!(
            TailscaleState::derive(Some("node (world-devbox)"), None, None, None, false, None),
            TailscaleState::Starting {
                mode: TailscaleMode::Node
            }
        );
        assert_eq!(
            TailscaleState::derive(
                Some("node (world-devbox)"),
                None,
                None,
                Some(" https://login.tailscale.com/a/123 "),
                false,
                None
            ),
            TailscaleState::NeedsAuth {
                mode: TailscaleMode::Node,
                auth_url: "https://login.tailscale.com/a/123".into(),
            }
        );

        let id = sample_id();
        assert_eq!(
            TailscaleState::derive(
                Some("node (world-devbox)"),
                Some(&id),
                Some("https://world-devbox.tail000000.ts.net"),
                Some("https://login.tailscale.com/stale"),
                false,
                None
            ),
            TailscaleState::Running {
                mode: TailscaleMode::Node,
                url: "https://world-devbox.tail000000.ts.net".into(),
                ip: Some("100.64.0.11".into()),
                hostname: Some("world-devbox".into()),
            }
        );

        // Running without explicit url falls back to https://<dns_name>
        assert_eq!(
            TailscaleState::derive(Some("tailnet-serve"), Some(&id), None, None, false, None),
            TailscaleState::Running {
                mode: TailscaleMode::Serve,
                url: "https://world-devbox.tail000000.ts.net".into(),
                ip: Some("100.64.0.11".into()),
                hostname: Some("world-devbox".into()),
            }
        );

        // Stopping takes precedence over active fields; Error takes precedence over Stopping.
        assert_eq!(
            TailscaleState::derive(Some("host-tailnet"), Some(&id), Some("tailnet://x:47831"), None, true, None),
            TailscaleState::Stopping
        );
        assert_eq!(
            TailscaleState::derive(Some("host-tailnet"), Some(&id), None, None, true, Some("socket lost")),
            TailscaleState::Error {
                message: "socket lost".into()
            }
        );
    }

    #[test]
    fn tailscale_state_tagged_json_serialization() {
        let off = serde_json::to_value(TailscaleState::Off).unwrap();
        assert_eq!(off, serde_json::json!({ "state": "off" }));

        let needs = serde_json::to_value(TailscaleState::NeedsAuth {
            mode: TailscaleMode::Node,
            auth_url: "https://login.tailscale.com/a/xyz".into(),
        })
        .unwrap();
        assert_eq!(needs["state"], "needs_auth");
        assert_eq!(needs["mode"], "node");
        assert_eq!(needs["auth_url"], "https://login.tailscale.com/a/xyz");

        let running = TailscaleState::Running {
            mode: TailscaleMode::Serve,
            url: "https://box.ts.net".into(),
            ip: Some("100.64.0.1".into()),
            hostname: Some("box".into()),
        };
        let raw = serde_json::to_string(&running).unwrap();
        let back: TailscaleState = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, running);

        let err = serde_json::to_value(TailscaleState::Error {
            message: "boom".into(),
        })
        .unwrap();
        assert_eq!(err, serde_json::json!({ "state": "error", "message": "boom" }));
    }

    #[test]
    fn tailscale_state_transition_guards() {
        let off = TailscaleState::Off;
        let starting = TailscaleState::Starting {
            mode: TailscaleMode::Node,
        };
        let needs_auth = TailscaleState::NeedsAuth {
            mode: TailscaleMode::Node,
            auth_url: "https://login.tailscale.com/a/1".into(),
        };
        let running = TailscaleState::Running {
            mode: TailscaleMode::Node,
            url: "https://world-devbox.ts.net".into(),
            ip: Some("100.64.0.11".into()),
            hostname: Some("world-devbox".into()),
        };
        let stopping = TailscaleState::Stopping;
        let err = TailscaleState::Error {
            message: "failed".into(),
        };

        // Valid happy path: Off -> Starting -> NeedsAuth -> Running -> Stopping -> Off
        let s = off.transition_to(starting.clone()).unwrap();
        let s = s.transition_to(needs_auth.clone()).unwrap();
        let s = s.transition_to(running.clone()).unwrap();
        let s = s.transition_to(stopping.clone()).unwrap();
        let s = s.transition_to(off.clone()).unwrap();
        assert_eq!(s, TailscaleState::Off);

        // Illegal transitions rejected cleanly
        assert!(off.transition_to(stopping.clone()).is_err());
        assert!(stopping.transition_to(running.clone()).is_err());
        assert!(stopping.transition_to(starting.clone()).is_err());
        assert!(running.transition_to(starting.clone()).is_err());
        assert!(err.transition_to(running.clone()).is_err());
        // Recovery from Error -> Starting or Off is allowed
        assert!(err.transition_to(starting).is_ok());
        assert!(err.transition_to(off).is_ok());
    }

    #[test]
    fn default_world_hostname_slugifies_nicely() {
        assert_eq!(default_world_hostname("devbox"), "world-devbox");
        assert_eq!(
            default_world_hostname("Alex's MacBook Pro (Work).local"),
            "world-alexs-macbook-pro-work"
        );
        assert_eq!(default_world_hostname("world-studio"), "world-studio");
        assert_eq!(default_world_hostname("   "), "world");
    }

    #[test]
    fn sanitize_dns_label_validates() {
        assert_eq!(sanitize_dns_label("world-macbook").unwrap(), "world-macbook");
        assert_eq!(sanitize_dns_label("  My_Mac 2 ").unwrap(), "my-mac-2");
        assert!(sanitize_dns_label("---").is_err());
    }

    #[test]
    fn is_tailscale_ip_cgnat_range() {
        assert!(is_tailscale_ip(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale_ip(Ipv4Addr::new(100, 127, 255, 254)));
        assert!(!is_tailscale_ip(Ipv4Addr::new(100, 63, 255, 255)));
        assert!(!is_tailscale_ip(Ipv4Addr::new(192, 168, 1, 1)));
    }
}
