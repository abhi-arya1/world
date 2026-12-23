//! World Apps, State, Asks, and Webhooks — the core primitives for agent-built local software.
//!
//! Directory layout under `~/.world/` (override with `WORLD_HOME`):
//!   apps/<id>/
//!     manifest.json   — { id, title, icon?, order?, description?, style? }
//!     index.html      — plain HTML/CSS/JS (auto-injected with world.css + window.world)
//!     ...assets       — optional static files served at /apps/<id>/<path>
//!   state/<id>.json   — durable JSON state for app <id> (live-synced via SSE)
//!   asks.jsonl        — human -> agent requests from ⌘K or world.ask()
//!   webhooks.json     — registered agent webhook URLs (replaces external relay sidecars)

use crate::config;
use crate::events::{EventBus, now_ms};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

pub fn world_home_dir() -> PathBuf {
    if let Ok(d) = std::env::var("WORLD_HOME") {
        let t = d.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    config::state_dir()
}

pub fn apps_dir() -> PathBuf {
    world_home_dir().join("apps")
}

pub fn state_dir() -> PathBuf {
    world_home_dir().join("state")
}

pub fn asks_path() -> PathBuf {
    world_home_dir().join("asks.jsonl")
}

pub fn webhooks_path() -> PathBuf {
    world_home_dir().join("webhooks.json")
}

/// Optional global user theme stylesheet appended to `/sdk/world.css`
/// (and served directly at `/sdk/theme.css`). One file skins every app.
pub fn theme_css_path() -> PathBuf {
    world_home_dir().join("theme.css")
}

/// Optional custom shell HTML (`~/.world/shell.html`).
/// If present, `/` serves this file instead of the built-in shell for total re-skinning.
pub fn custom_shell_path() -> PathBuf {
    world_home_dir().join("shell.html")
}

pub fn read_theme_css() -> Option<String> {
    std::fs::read_to_string(theme_css_path()).ok()
}

pub fn read_custom_shell_html() -> Option<String> {
    std::fs::read_to_string(custom_shell_path()).ok()
}

pub fn validate_id(id: &str) -> Result<String> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        bail!("id must be 1..80 characters");
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("id may only contain ASCII letters, digits, '-' and '_'");
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WindowSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// "window" | "panel" | "frameless"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppManifest {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default = "default_order")]
    pub order: i64,
    #[serde(default = "default_style")]
    pub style: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowSpec>,
    /// Optional global shortcut hint, e.g. "alt+t" or "cmd+shift+t"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    /// If true, skip injecting `world.css` so the app owns 100% of its design system.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unstyled: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn default_order() -> i64 {
    100
}

fn default_style() -> String {
    "window".to_string()
}

pub fn app_dir(id: &str) -> Result<PathBuf> {
    Ok(apps_dir().join(validate_id(id)?))
}

pub fn state_path(id: &str) -> Result<PathBuf> {
    Ok(state_dir().join(format!("{}.json", validate_id(id)?)))
}

fn load_manifest_for_dir(dir: &Path, fallback_id: &str) -> Option<AppManifest> {
    let has_index = dir.join("index.html").is_file();
    let has_init = dir.join("init.js").is_file();
    if !has_index && !has_init {
        return None;
    }
    let mpath = dir.join("manifest.json");
    if mpath.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&mpath) {
            if let Ok(mut m) = serde_json::from_str::<AppManifest>(&raw) {
                if m.id.trim().is_empty() {
                    m.id = fallback_id.to_string();
                }
                if m.title.trim().is_empty() {
                    m.title = fallback_id.to_string();
                }
                return Some(m);
            }
        }
    }
    Some(AppManifest {
        id: fallback_id.to_string(),
        title: title_case_id(fallback_id),
        description: None,
        icon: None,
        order: default_order(),
        style: default_style(),
        window: None,
        shortcut: None,
        unstyled: false,
    })
}

fn title_case_id(id: &str) -> String {
    id.split(['-', '_'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, PartialEq, Eq)]
struct AppsCacheKey { dir: PathBuf, dir_mtime_ms: u64, entries: Vec<(String, u64)> }
struct AppsCache { key: AppsCacheKey, apps: Vec<AppManifest> }
static APPS_CACHE: OnceLock<Mutex<Option<AppsCache>>> = OnceLock::new();

fn invalidate_apps_cache() {
    if let Ok(mut g) = APPS_CACHE.get_or_init(|| Mutex::new(None)).lock() { *g = None; }
}

fn file_mtime_ms(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// List all valid apps in `apps/`, sorted by `order` then `title` (mtime-cached per `apps_dir()`).
pub fn list_apps() -> Result<Vec<AppManifest>> {
    let dir = apps_dir();
    if !dir.is_dir() { return Ok(Vec::new()); }
    let mut entries = Vec::new();
    let mut subdirs = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if !path.is_dir() { continue; }
        let Some(name) = path.file_name().and_then(|s| s.to_str()).map(str::to_string) else { continue };
        if validate_id(&name).is_err() { continue; }
        let mt = file_mtime_ms(&path).max(file_mtime_ms(&path.join("manifest.json")));
        entries.push((name.clone(), mt));
        subdirs.push((path, name));
    }
    entries.sort();
    let key = AppsCacheKey { dir: dir.clone(), dir_mtime_ms: file_mtime_ms(&dir), entries };
    let cache = APPS_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(g) = cache.lock() {
        if let Some(c) = g.as_ref().filter(|c| c.key == key) { return Ok(c.apps.clone()); }
    }
    let mut apps: Vec<AppManifest> = subdirs
        .iter()
        .filter_map(|(p, n)| load_manifest_for_dir(p, n))
        .collect();
    apps.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
    if let Ok(mut g) = cache.lock() { *g = Some(AppsCache { key, apps: apps.clone() }); }
    Ok(apps)
}

pub fn get_app(id: &str) -> Result<Option<AppManifest>> {
    let clean = validate_id(id)?;
    let dir = apps_dir().join(&clean);
    if !dir.is_dir() {
        return Ok(None);
    }
    Ok(load_manifest_for_dir(&dir, &clean))
}

/// Scaffold a clean new app using world.css + window.world.
pub fn init_app(id: &str, title: Option<&str>, description: Option<&str>) -> Result<(AppManifest, PathBuf)> {
    let clean = validate_id(id)?;
    let dir = apps_dir().join(&clean);
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;

    let display_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| title_case_id(&clean));

    let manifest = AppManifest {
        id: clean.clone(),
        title: display_title.clone(),
        description: description.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        icon: None,
        order: default_order(),
        style: default_style(),
        window: None,
        shortcut: None,
        unstyled: false,
    };

    let mpath = dir.join("manifest.json");
    std::fs::write(&mpath, serde_json::to_string_pretty(&manifest)?)?;

    let index_path = dir.join("index.html");
    if !index_path.exists() {
        let html = format!(
r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <title>{title}</title>
</head>
<body>
  <main class="w-page">
    <header class="w-header">
      <div>
        <h1 class="w-title">{title}</h1>
        <p class="w-subtitle">Live app · edit <code>index.html</code> or patch state via <code>world state patch {id}</code></p>
      </div>
      <div class="w-row">
        <button class="w-btn" id="askBtn">Ask Agent</button>
      </div>
    </header>

    <section class="w-card">
      <div class="w-label">Shared State</div>
      <pre class="w-code" id="stateView">{{}}</pre>
    </section>
  </main>
  <script>
    const stateView = document.getElementById('stateView');
    function render(state) {{
      stateView.textContent = JSON.stringify(state || {{}}, null, 2);
    }}
    world.state.get().then(render);
    world.state.onChange(render);
    document.getElementById('askBtn').onclick = () => {{
      world.ask('Help me build out the {title} app', {{ app: '{id}' }});
    }};
  </script>
</body>
</html>
"#,
            title = display_title,
            id = clean
        );
        std::fs::write(&index_path, html)?;
    }

    ensure_app_git(&dir);
    invalidate_apps_cache();
    Ok((manifest, dir))
}

pub fn remove_app(id: &str) -> Result<bool> {
    let dir = app_dir(id)?;
    if !dir.exists() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&dir).with_context(|| format!("remove {}", dir.display()))?;
    invalidate_apps_cache();
    Ok(true)
}

/// Safely resolve a relative asset path inside `apps/<id>/`.
pub fn resolve_app_asset(id: &str, rel_path: &str) -> Result<Option<(PathBuf, &'static str)>> {
    let base = app_dir(id)?;
    if !base.is_dir() {
        return Ok(None);
    }
    let clean_rel = rel_path.trim_start_matches('/');
    let target_rel = if clean_rel.is_empty() { "index.html" } else { clean_rel };
    let rel = Path::new(target_rel);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => bail!("invalid asset path"),
        }
    }
    let full = base.join(rel);
    if !full.is_file() {
        return Ok(None);
    }
    Ok(Some((full.clone(), mime_for_path(&full))))
}

fn mime_for_path(p: &Path) -> &'static str {
    match p.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "txt" | "md" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------
// App State: state/<id>.json (atomic read/write/merge-patch)
// ---------------------------------------------------------------------------

pub fn get_state(id: &str) -> Result<Value> {
    let path = state_path(id)?;
    if !path.is_file() {
        return Ok(json!({}));
    }
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let val: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    Ok(val)
}

pub fn set_state(id: &str, value: Value) -> Result<Value> {
    let clean = validate_id(id)?;
    let dir = state_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let path = dir.join(format!("{clean}.json"));
    let tmp = dir.join(format!(".{clean}.json.tmp.{}", std::process::id()));
    let pretty = serde_json::to_string_pretty(&value)?;
    std::fs::write(&tmp, pretty).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("rename {}", path.display()))?;
    Ok(value)
}

pub fn patch_state(id: &str, patch: Value) -> Result<Value> {
    let mut current = get_state(id)?;
    merge_json(&mut current, patch);
    set_state(id, current)
}

pub fn merge_json(target: &mut Value, patch: Value) {
    match (target, patch) {
        (Value::Object(tmap), Value::Object(pmap)) => {
            for (k, v) in pmap {
                if v.is_null() {
                    tmap.remove(&k);
                } else {
                    merge_json(tmap.entry(k).or_insert(Value::Null), v);
                }
            }
        }
        (t, p) => {
            *t = p;
        }
    }
}

// ---------------------------------------------------------------------------
// Asks: human -> agent requests (⌘K or world.ask())
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskRecord {
    pub id: String,
    pub ts_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub context: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(default = "default_ask_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at_ms: Option<u64>,
}

fn default_ask_status() -> String {
    "pending".to_string()
}

fn random_short_id(prefix: &str) -> String {
    let t = now_ms();
    let mut b = [0u8; 4];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut b);
    } else {
        b = (t as u32).to_le_bytes();
    }
    format!("{prefix}-{:02x}{:02x}{:02x}{:02x}", b[0], b[1], b[2], b[3])
}

pub fn create_ask(
    app: Option<String>,
    prompt: String,
    context: Value,
    caller: Option<String>,
) -> Result<AskRecord> {
    let p = prompt.trim().to_string();
    if p.is_empty() {
        bail!("prompt cannot be empty");
    }
    let rec = AskRecord {
        id: random_short_id("ask"),
        ts_ms: now_ms(),
        app: app.filter(|s| !s.trim().is_empty()),
        prompt: p,
        context,
        caller,
        status: "pending".to_string(),
        reply: None,
        answered_at_ms: None,
    };
    append_ask(&rec)?;
    Ok(rec)
}

fn append_ask(rec: &AskRecord) -> Result<()> {
    let path = asks_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    writeln!(file, "{}", serde_json::to_string(rec)?)?;
    Ok(())
}

pub fn list_asks(pending_only: bool, limit: usize) -> Result<Vec<AskRecord>> {
    let path = asks_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)?;
    let mut by_id: BTreeMap<String, (usize, AskRecord)> = BTreeMap::new();
    for (idx, line) in raw.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Ok(rec) = serde_json::from_str::<AskRecord>(t) {
            let order = by_id.get(&rec.id).map(|(i, _)| *i).unwrap_or(idx);
            by_id.insert(rec.id.clone(), (order, rec));
        }
    }
    let mut items: Vec<(usize, AskRecord)> = by_id.into_values().collect();
    items.sort_by_key(|(idx, _)| *idx);
    let mut out: Vec<AskRecord> = items
        .into_iter()
        .map(|(_, r)| r)
        .filter(|r| !pending_only || r.status == "pending")
        .collect();
    if out.len() > limit {
        out = out.split_off(out.len() - limit);
    }
    Ok(out)
}

pub fn reply_ask(id: &str, reply_text: String) -> Result<AskRecord> {
    let asks = list_asks(false, 500)?;
    let Some(mut rec) = asks.into_iter().find(|a| a.id == id) else {
        bail!("ask '{id}' not found");
    };
    rec.status = "answered".to_string();
    rec.reply = Some(reply_text);
    rec.answered_at_ms = Some(now_ms());
    append_ask(&rec)?;
    Ok(rec)
}

// ---------------------------------------------------------------------------
// Webhooks: native agent dispatch (replaces world-relay.py)
// ---------------------------------------------------------------------------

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

fn mtime_ms(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn dir_fingerprint(dir: &Path) -> u64 {
    let mut max_t = mtime_ms(dir);
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            max_t = max_t.max(mtime_ms(&p));
        }
    }
    max_t
}

/// Spawns a lightweight 300ms mtime watcher for `apps/` and `state/`.
/// Sleeps with zero disk I/O when no SSE listeners are connected.
pub fn spawn_fs_watcher(bus: Arc<EventBus>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_apps: BTreeMap<String, u64> = BTreeMap::new();
        let mut last_state: BTreeMap<String, u64> = BTreeMap::new();
        let mut last_theme_mtime: u64 = 0;
        let mut last_shell_mtime: u64 = 0;
        let mut initialized = false;

        loop {
            if !bus.has_listeners() {
                initialized = false;
                tokio::time::sleep(Duration::from_millis(400)).await;
                continue;
            }

            let mut cur_apps: BTreeMap<String, u64> = BTreeMap::new();
            let adir = apps_dir();
            if let Ok(rd) = std::fs::read_dir(&adir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                            if p.join("index.html").is_file() {
                                cur_apps.insert(name.to_string(), dir_fingerprint(&p));
                            }
                        }
                    }
                }
            }

            let mut cur_state: BTreeMap<String, u64> = BTreeMap::new();
            let sdir = state_dir();
            if let Ok(rd) = std::fs::read_dir(&sdir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.extension().and_then(|s| s.to_str()) == Some("json") {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            if !stem.starts_with('.') {
                                cur_state.insert(stem.to_string(), mtime_ms(&p));
                            }
                        }
                    }
                }
            }

            if initialized {
                let mut apps_changed = false;
                for (id, fp) in &cur_apps {
                    if last_apps.get(id) != Some(fp) {
                        apps_changed = true;
                        bus.emit("app_reloaded", "fs", json!({ "app": id }));
                    }
                }
                for id in last_apps.keys() {
                    if !cur_apps.contains_key(id) {
                        apps_changed = true;
                        bus.emit("app_removed", "fs", json!({ "app": id }));
                    }
                }
                if apps_changed {
                    bus.emit("apps_changed", "fs", json!({}));
                }

                for (id, mt) in &cur_state {
                    if last_state.get(id) != Some(mt) {
                        if let Ok(st) = get_state(id) {
                            bus.emit("state_changed", "fs", json!({ "app": id, "state": st }));
                        }
                    }
                }
            }

            let cur_theme_mtime = mtime_ms(&theme_css_path());
            let cur_shell_mtime = mtime_ms(&custom_shell_path());
            if initialized {
                if cur_theme_mtime != last_theme_mtime {
                    bus.emit("theme_changed", "fs", json!({}));
                }
                if cur_shell_mtime != last_shell_mtime {
                    bus.emit("shell_changed", "fs", json!({}));
                }
            }
            last_theme_mtime = cur_theme_mtime;
            last_shell_mtime = cur_shell_mtime;
            last_apps = cur_apps;
            last_state = cur_state;
            initialized = true;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    })
}

/// Inject `world.css` (unless `unstyled: true`) and `window.world` SDK cleanly into any app HTML document.
/// Placed right after `<head>` so app-defined stylesheets and custom design systems always win the cascade.
pub fn inject_sdk_into_html(app_id: &str, html: &str) -> String {
    let unstyled = get_app(app_id)
        .ok()
        .flatten()
        .map(|m| m.unstyled)
        .unwrap_or(false);
    let css_link = if unstyled {
        r#"<link rel="stylesheet" href="/sdk/theme.css" />"#
    } else {
        r#"<link rel="stylesheet" href="/sdk/world.css" />"#
    };
    let head_inject = format!(
        r#"<meta name="viewport" content="width=device-width,initial-scale=1" />
{css_link}
<script>window.__WORLD_APP_ID__ = {};</script>
<script src="/sdk/world.js"></script>"#,
        serde_json::to_string(app_id).unwrap_or_else(|_| "\"\"".to_string())
    );
    let lower = html.to_ascii_lowercase();
    if let Some(hstart) = lower.find("<head") {
        if let Some(hend_rel) = lower[hstart..].find('>') {
            let insert_at = hstart + hend_rel + 1;
            let mut out = String::with_capacity(html.len() + head_inject.len() + 4);
            out.push_str(&html[..insert_at]);
            out.push('\n');
            out.push_str(&head_inject);
            out.push('\n');
            out.push_str(&html[insert_at..]);
            return out;
        }
    }
    if let Some(pos) = lower.find("</head>") {
        let mut out = String::with_capacity(html.len() + head_inject.len() + 4);
        out.push_str(&html[..pos]);
        out.push('\n');
        out.push_str(&head_inject);
        out.push('\n');
        out.push_str(&html[pos..]);
        out
    } else if let Some(pos) = lower.find("<body") {
        let mut out = String::with_capacity(html.len() + head_inject.len() + 16);
        out.push_str(&html[..pos]);
        out.push_str("<head>");
        out.push_str(&head_inject);
        out.push_str("</head>\n");
        out.push_str(&html[pos..]);
        out
    } else {
        format!("{head_inject}\n{html}")
    }
}


// ---------------------------------------------------------------------------
// Malleable Source: Git-backed Fork, Checkpoint, History & 100% Undo
// ---------------------------------------------------------------------------

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "World")
        .env("GIT_AUTHOR_EMAIL", "world@local")
        .env("GIT_COMMITTER_NAME", "World")
        .env("GIT_COMMITTER_EMAIL", "world@local")
        .output()
        .with_context(|| format!("run git {:?} in {}", args, dir.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("git {} failed: {}", args.join(" "), stderr.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn ensure_app_git(dir: &Path) {
    if !dir.join(".git").exists() {
        if run_git(dir, &["init", "-q"]).is_ok() {
            let _ = run_git(dir, &["add", "-A"]);
            let _ = run_git(dir, &["commit", "-q", "-m", "Initial app"]);
        }
    }
}

pub fn checkpoint_app(id: &str, message: &str) -> Result<Value> {
    let dir = app_dir(id)?;
    if !dir.is_dir() {
        bail!("app '{id}' not found");
    }
    ensure_app_git(&dir);
    let _ = run_git(&dir, &["add", "-A"]);
    let status = run_git(&dir, &["status", "--porcelain"]).unwrap_or_default();
    if status.trim().is_empty() {
        let rev = run_git(&dir, &["rev-parse", "--short", "HEAD"]).unwrap_or_default();
        return Ok(json!({ "ok": true, "changed": false, "commit": rev.trim() }));
    }
    let msg = if message.trim().is_empty() { "Edit app" } else { message.trim() };
    run_git(&dir, &["commit", "-q", "-m", msg])?;
    let rev = run_git(&dir, &["rev-parse", "--short", "HEAD"]).unwrap_or_default();
    Ok(json!({ "ok": true, "changed": true, "commit": rev.trim(), "message": msg }))
}

pub fn app_history(id: &str, limit: usize) -> Result<Vec<Value>> {
    let dir = app_dir(id)?;
    if !dir.is_dir() {
        bail!("app '{id}' not found");
    }
    ensure_app_git(&dir);
    let n = limit.clamp(1, 50).to_string();
    let out = run_git(&dir, &["log", "-n", &n, "--pretty=format:%h\t%ct\t%s"]).unwrap_or_default();
    let mut items = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.splitn(3, '\t').collect();
        if parts.len() == 3 {
            items.push(json!({
                "commit": parts[0],
                "ts": parts[1].parse::<u64>().unwrap_or(0),
                "message": parts[2],
            }));
        }
    }
    Ok(items)
}

/// Undo the last edit to an app (100% undoable: reverts working tree or rolls back HEAD~1).
pub fn undo_app(id: &str) -> Result<Value> {
    let dir = app_dir(id)?;
    if !dir.is_dir() {
        bail!("app '{id}' not found");
    }
    ensure_app_git(&dir);
    let dirty = run_git(&dir, &["status", "--porcelain"]).unwrap_or_default();
    if !dirty.trim().is_empty() {
        run_git(&dir, &["checkout", "--", "."])?;
        let _ = run_git(&dir, &["clean", "-fd"]);
        let rev = run_git(&dir, &["rev-parse", "--short", "HEAD"]).unwrap_or_default();
        return Ok(json!({ "ok": true, "action": "reverted_uncommitted", "commit": rev.trim() }));
    }
    let count: usize = run_git(&dir, &["rev-list", "--count", "HEAD"])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    if count <= 1 {
        bail!("already at the initial version of '{id}'");
    }
    run_git(&dir, &["reset", "--hard", "HEAD~1"])?;
    let rev = run_git(&dir, &["rev-parse", "--short", "HEAD"]).unwrap_or_default();
    let msg = run_git(&dir, &["log", "-1", "--pretty=%s"]).unwrap_or_default();
    Ok(json!({ "ok": true, "action": "rolled_back", "commit": rev.trim(), "message": msg.trim() }))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let sp = entry.path();
        let dp = dst.join(name);
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            std::fs::copy(&sp, &dp)?;
        }
    }
    Ok(())
}

/// Fork an existing local app or clone a git URL into `apps/<new_id>/`.
pub fn fork_app(source: &str, new_id: &str, title: Option<&str>) -> Result<(AppManifest, PathBuf)> {
    let dst_id = validate_id(new_id)?;
    let dst_dir = apps_dir().join(&dst_id);
    if dst_dir.exists() {
        bail!("app '{dst_id}' already exists");
    }
    std::fs::create_dir_all(apps_dir())?;

    if source.starts_with("http://") || source.starts_with("https://") || source.starts_with("git@") {
        let out = std::process::Command::new("git")
            .args(["clone", "--depth", "1", source, &dst_dir.to_string_lossy()])
            .output()
            .context("git clone app")?;
        if !out.status.success() {
            bail!("git clone failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
    } else {
        let src_dir = app_dir(source)?;
        if !src_dir.is_dir() {
            bail!("source app '{source}' not found");
        }
        copy_dir_recursive(&src_dir, &dst_dir)?;
    }

    let mut manifest = load_manifest_for_dir(&dst_dir, &dst_id).unwrap_or(AppManifest {
        id: dst_id.clone(),
        title: title_case_id(&dst_id),
        description: Some(format!("Forked from {source}")),
        icon: None,
        order: default_order(),
        style: default_style(),
        window: None,
        shortcut: None,
        unstyled: false,
    });
    manifest.id = dst_id.clone();
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        manifest.title = t.to_string();
    } else {
        manifest.title = title_case_id(&dst_id);
    }
    std::fs::write(dst_dir.join("manifest.json"), serde_json::to_string_pretty(&manifest)?)?;
    ensure_app_git(&dst_dir);
    invalidate_apps_cache();
    Ok((manifest, dst_dir))
}

// ---------------------------------------------------------------------------
// Reactive Live Activities (ambient status pills pushed by any agent)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveActivity {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    #[serde(default = "default_activity_tone")]
    pub tone: String,
    pub updated_at_ms: u64,
}

fn default_activity_tone() -> String {
    "neutral".to_string()
}

pub fn activities_path() -> PathBuf {
    world_home_dir().join("activities.json")
}

pub fn list_activities() -> Result<Vec<LiveActivity>> {
    let path = activities_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

fn save_activities(items: &[LiveActivity]) -> Result<()> {
    let path = activities_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(items)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn remove_activity(id: &str) -> Result<bool> {
    let mut items = list_activities()?;
    let before = items.len();
    items.retain(|a| a.id != id);
    if items.len() == before {
        return Ok(false);
    }
    save_activities(&items)?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// Scoped Action Approval Gates (agents pause on sensitive actions; 1-click UI)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub action: String,
    #[serde(default)]
    pub detail: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    pub status: String, // "pending" | "approved" | "denied"
    pub created_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub fn approvals_path() -> PathBuf {
    world_home_dir().join("approvals.json")
}

#[derive(Clone, PartialEq, Eq)]
struct ApprovalsCacheKey { path: PathBuf, mtime_ms: u64, len: u64 }
struct ApprovalsCache { key: ApprovalsCacheKey, items: Vec<ApprovalRecord> }
static APPROVALS_CACHE: OnceLock<Mutex<Option<ApprovalsCache>>> = OnceLock::new();

pub fn list_approvals(only_pending: bool) -> Result<Vec<ApprovalRecord>> {
    let path = approvals_path();
    let Ok(meta) = std::fs::metadata(&path) else { return Ok(Vec::new()); };
    if !meta.is_file() { return Ok(Vec::new()); }
    let mtime_ms = meta.modified().ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64).unwrap_or(0);
    let key = ApprovalsCacheKey { path: path.clone(), mtime_ms, len: meta.len() };
    let cache = APPROVALS_CACHE.get_or_init(|| Mutex::new(None));
    let mut items = if let Ok(g) = cache.lock() {
        g.as_ref().filter(|c| c.key == key).map(|c| c.items.clone())
    } else { None }.unwrap_or_else(|| {
        let parsed: Vec<ApprovalRecord> = std::fs::read_to_string(&path)
            .ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
        if let Ok(mut g) = cache.lock() { *g = Some(ApprovalsCache { key, items: parsed.clone() }); }
        parsed
    });
    if only_pending { items.retain(|a| a.status == "pending"); }
    Ok(items)
}

fn save_approvals(items: &[ApprovalRecord]) -> Result<()> {
    let path = approvals_path();
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let slice = if items.len() > 100 { &items[items.len() - 100..] } else { items };
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(slice)?)?;
    std::fs::rename(&tmp, &path)?;
    if let Ok(mut g) = APPROVALS_CACHE.get_or_init(|| Mutex::new(None)).lock() { *g = None; }
    Ok(())
}

pub fn create_approval(
    app: Option<String>,
    action: String,
    detail: Value,
    caller: Option<String>,
) -> Result<ApprovalRecord> {
    let mut items = list_approvals(false)?;
    let rec = ApprovalRecord {
        id: format!("apr-{:x}", now_ms()),
        app: app.filter(|s| !s.trim().is_empty()),
        action,
        detail,
        caller,
        status: "pending".to_string(),
        created_at_ms: now_ms(),
        decided_at_ms: None,
        note: None,
    };
    items.push(rec.clone());
    save_approvals(&items)?;
    Ok(rec)
}

pub fn decide_approval(id: &str, approved: bool, note: Option<String>) -> Result<Option<ApprovalRecord>> {
    let mut items = list_approvals(false)?;
    let mut updated = None;
    for item in items.iter_mut() {
        if item.id == id {
            item.status = if approved { "approved".to_string() } else { "denied".to_string() };
            item.decided_at_ms = Some(now_ms());
            item.note = note.filter(|s| !s.trim().is_empty());
            updated = Some(item.clone());
            break;
        }
    }
    if updated.is_some() {
        save_approvals(&items)?;
    }
    Ok(updated)
}

// ---------------------------------------------------------------------------
// Browser API Capture (recorded XHR/fetch endpoints from Chrome extension)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedEndpoint {
    pub method: String,
    pub host: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    pub url: String,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub req_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub req_sample: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub res_sample: Option<String>,
    pub count: u32,
    pub last_seen_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCapture {
    pub id: String,
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_url: Option<String>,
    pub captured_at_ms: u64,
    pub endpoints: Vec<CapturedEndpoint>,
}

pub fn captures_dir() -> PathBuf {
    world_home_dir().join("captures").join("api")
}

pub fn upsert_api_capture(
    host: String,
    title: Option<String>,
    page_url: Option<String>,
    endpoints: Vec<CapturedEndpoint>,
    merge: bool,
) -> Result<ApiCapture> {
    let dir = captures_dir();
    std::fs::create_dir_all(&dir)?;
    let safe_host: String = host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .collect();
    let safe_trimmed = safe_host.trim_matches('_');
    let id = if merge {
        safe_trimmed.to_string()
    } else {
        format!("{}-{}", safe_trimmed, now_ms())
    };
    let path = dir.join(format!("{id}.json"));

    let mut merged_endpoints = endpoints;
    let mut final_title = title;
    let mut final_page_url = page_url;

    if merge && path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(existing) = serde_json::from_str::<ApiCapture>(&raw) {
                if final_title.is_none() {
                    final_title = existing.title;
                }
                if final_page_url.is_none() {
                    final_page_url = existing.page_url;
                }
                let mut by_key: std::collections::BTreeMap<(String, String, String, String), CapturedEndpoint> =
                    std::collections::BTreeMap::new();
                for ep in existing.endpoints {
                    let op_k = ep.op.clone().unwrap_or_default();
                    by_key.insert((ep.method.clone(), ep.host.clone(), ep.path.clone(), op_k), ep);
                }
                for ep in merged_endpoints {
                    let op_k = ep.op.clone().unwrap_or_default();
                    let key = (ep.method.clone(), ep.host.clone(), ep.path.clone(), op_k);
                    if let Some(prev) = by_key.get_mut(&key) {
                        prev.count = prev.count.saturating_add(ep.count.max(1));
                        if ep.status > 0 {
                            prev.status = ep.status;
                        }
                        if ep.content_type.is_some() {
                            prev.content_type = ep.content_type;
                        }
                        if !ep.req_keys.is_empty() {
                            for k in ep.req_keys {
                                if !prev.req_keys.contains(&k) && prev.req_keys.len() < 32 {
                                    prev.req_keys.push(k);
                                }
                            }
                        }
                        if ep.req_sample.is_some() {
                            prev.req_sample = ep.req_sample;
                        }
                        if ep.res_sample.is_some() {
                            prev.res_sample = ep.res_sample;
                        }
                        if ep.last_seen_ms > prev.last_seen_ms {
                            prev.last_seen_ms = ep.last_seen_ms;
                            prev.url = ep.url;
                        }
                    } else {
                        by_key.insert(key, ep);
                    }
                }
                let mut vals: Vec<CapturedEndpoint> = by_key.into_values().collect();
                vals.sort_by(|a, b| b.last_seen_ms.cmp(&a.last_seen_ms));
                vals.truncate(200);
                merged_endpoints = vals;
            }
        }
    }

    let cap = ApiCapture {
        id: id.clone(),
        host,
        title: final_title,
        page_url: final_page_url,
        captured_at_ms: now_ms(),
        endpoints: merged_endpoints,
    };
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&cap)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(cap)
}

pub fn list_api_captures(limit: usize) -> Result<Vec<ApiCapture>> {
    let dir = captures_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("json") {
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(cap) = serde_json::from_str::<ApiCapture>(&raw) {
                    out.push(cap);
                }
            }
        }
    }
    out.sort_by(|a, b| b.captured_at_ms.cmp(&a.captured_at_ms));
    out.truncate(limit);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ids_and_merges_state() {
        assert!(validate_id("glyph").is_ok());
        assert!(validate_id("my_app-2").is_ok());
        assert!(validate_id("../bad").is_err());
        assert!(validate_id("").is_err());

        let mut base = json!({"a": 1, "nested": {"x": 10, "y": 20}});
        merge_json(&mut base, json!({"nested": {"y": 99, "z": 30}, "b": 2}));
        assert_eq!(base, json!({"a": 1, "b": 2, "nested": {"x": 10, "y": 99, "z": 30}}));
        merge_json(&mut base, json!({"a": null}));
        assert!(base.get("a").is_none());
    }

    #[test]
    fn injects_sdk_before_closing_head() {
        let html = "<!doctype html><html><head><title>Test</title></head><body>Hi</body></html>";
        let out = inject_sdk_into_html("glyph", html);
        assert!(out.contains("/sdk/world.css"));
        assert!(out.contains("/sdk/world.js"));
        assert!(out.contains(r#"window.__WORLD_APP_ID__ = "glyph""#));
        assert!(out.find("/sdk/world.js").unwrap() < out.find("</head>").unwrap());
    }

    #[test]
    fn webhook_ssrf_guard_blocks_metadata_and_non_http() {
        assert!(validate_webhook_url("https://hooks.example.com/world").is_ok());
        assert!(validate_webhook_url("http://127.0.0.1:9000/hook").is_ok());
        assert!(validate_webhook_url("file:///etc/passwd").is_err());
        assert!(validate_webhook_url("gopher://127.0.0.1:6379/_INFO").is_err());
        assert!(validate_webhook_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_webhook_url("http://169.254.170.2/v2/credentials").is_err());
        assert!(validate_webhook_url("http://[fd00:ec2::254]/latest/meta-data/").is_err());
        assert!(validate_webhook_url("http://[fe80::1]/").is_err());
        assert!(validate_webhook_url("http://metadata.google.internal/computeMetadata/v1/").is_err());
        assert!(validate_webhook_url("http://0.0.0.0/").is_err());
    }
}
