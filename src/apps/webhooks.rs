use super::{random_short_id, webhooks_path};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookEntry {
    pub id: String,
    pub url: String,
    #[serde(default = "default_webhook_events")]
    pub events: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_webhook_events() -> Vec<String> {
    vec!["ask".to_string()]
}

fn default_true() -> bool {
    true
}

pub fn list_webhooks() -> Result<Vec<WebhookEntry>> {
    let path = webhooks_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)?;
    let entries: Vec<WebhookEntry> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(entries)
}

fn save_webhooks(entries: &[WebhookEntry]) -> Result<()> {
    let path = webhooks_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(entries)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn allow_private_webhooks() -> bool {
    std::env::var("WORLD_ALLOW_PRIVATE_WEBHOOKS")
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

fn extract_url_host(url: &str) -> Result<String> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .ok_or_else(|| anyhow::anyhow!("webhook url must start with http:// or https://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority)
        .trim();
    if hostport.is_empty() {
        bail!("webhook url is missing a host");
    }
    if let Some(bracketed) = hostport.strip_prefix('[') {
        let Some((ipv6, _)) = bracketed.split_once(']') else {
            bail!("webhook url has malformed IPv6 host");
        };
        return Ok(ipv6.trim().to_ascii_lowercase());
    }
    let host = hostport
        .split_once(':')
        .map(|(h, _)| h)
        .unwrap_or(hostport)
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        bail!("webhook url is missing a host");
    }
    Ok(host)
}

fn is_blocked_webhook_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            // Link-local (169.254.0.0/16, includes AWS/GCP/Azure metadata 169.254.169.254)
            // and unspecified (0.0.0.0)
            v4.is_link_local() || v4.is_unspecified()
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return mapped.is_link_local() || mapped.is_unspecified();
            }
            let segs = v6.segments();
            // Link-local fe80::/10, unspecified ::, or AWS EC2 IMDSv2 fd00:ec2::254
            let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
            let is_aws_imds = segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254];
            is_link_local || v6.is_unspecified() || is_aws_imds
        }
    }
}

pub fn validate_webhook_url(url: &str) -> Result<String> {
    let u = url.trim().to_string();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        bail!("webhook url must start with http:// or https://");
    }
    if u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("webhook url must not contain control characters or whitespace");
    }
    let host = extract_url_host(&u)?;
    if allow_private_webhooks() {
        return Ok(u);
    }
    if host == "metadata.google.internal"
        || host == "metadata.goog"
        || host == "169.254.169.254"
        || host == "fd00:ec2::254"
        || host.ends_with(".metadata.google.internal")
    {
        bail!(
            "webhook url targets a blocked cloud metadata endpoint ({host}); set WORLD_ALLOW_PRIVATE_WEBHOOKS=1 to override"
        );
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if is_blocked_webhook_ip(ip) {
            bail!(
                "webhook url targets a blocked link-local/unspecified IP ({ip}); set WORLD_ALLOW_PRIVATE_WEBHOOKS=1 to override"
            );
        }
    }
    Ok(u)
}

pub fn add_webhook(url: &str, events: Vec<String>) -> Result<WebhookEntry> {
    let u = validate_webhook_url(url)?;
    let mut entries = list_webhooks()?;
    if let Some(existing) = entries.iter_mut().find(|w| w.url == u) {
        existing.events = if events.is_empty() { default_webhook_events() } else { events };
        existing.enabled = true;
        let out = existing.clone();
        save_webhooks(&entries)?;
        return Ok(out);
    }
    let entry = WebhookEntry {
        id: random_short_id("wh"),
        url: u,
        events: if events.is_empty() { default_webhook_events() } else { events },
        enabled: true,
    };
    entries.push(entry.clone());
    save_webhooks(&entries)?;
    Ok(entry)
}

pub fn remove_webhook(id_or_url: &str) -> Result<bool> {
    let mut entries = list_webhooks()?;
    let before = entries.len();
    entries.retain(|w| w.id != id_or_url && w.url != id_or_url);
    if entries.len() == before {
        return Ok(false);
    }
    save_webhooks(&entries)?;
    Ok(true)
}

/// Fire matching webhooks asynchronously without blocking the HTTP response.
pub fn dispatch_webhooks(event_kind: &str, payload: Value) {
    let Ok(entries) = list_webhooks() else { return };
    let matching: Vec<WebhookEntry> = entries
        .into_iter()
        .filter(|w| {
            w.enabled
                && (w.events.is_empty()
                    || w.events
                        .iter()
                        .any(|e| e == "*" || e.eq_ignore_ascii_case(event_kind)))
        })
        .collect();
    if matching.is_empty() {
        return;
    }
    let body = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    for wh in matching {
        let Ok(url) = validate_webhook_url(&wh.url) else {
            tracing::warn!("skipping webhook {} with blocked URL", wh.id);
            continue;
        };
        let body = body.clone();
        tokio::spawn(async move {
            // Re-validate DNS resolution right before dispatch to defend against DNS rebinding
            // onto cloud metadata / link-local IPs.
            if !allow_private_webhooks() {
                if let Ok(host) = extract_url_host(&url) {
                    if let Ok(addrs) = tokio::net::lookup_host((host.as_str(), 80)).await {
                        for addr in addrs {
                            if is_blocked_webhook_ip(addr.ip()) {
                                tracing::warn!(
                                    "blocked webhook dispatch to {url}: resolved to link-local/metadata IP {}",
                                    addr.ip()
                                );
                                return;
                            }
                        }
                    }
                }
            }
            let _ = tokio::process::Command::new("curl")
                .args([
                    "-sS",
                    "--proto",
                    "=http,https",
                    "--max-redirs",
                    "0",
                    "--max-time",
                    "8",
                    "-X",
                    "POST",
                    "-H",
                    "Content-Type: application/json",
                    "--data-binary",
                    &body,
                    "--",
                    &url,
                ])
                .output()
                .await;
        });
    }
}

// ---------------------------------------------------------------------------
// Live File Watcher: hot-reload apps/ & state/ when any agent edits on disk
// ---------------------------------------------------------------------------

