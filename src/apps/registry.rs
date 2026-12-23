use super::ensure_app_git;
use crate::config;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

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

pub(super) fn default_order() -> i64 {
    100
}

pub(super) fn default_style() -> String {
    "window".to_string()
}

pub fn app_dir(id: &str) -> Result<PathBuf> {
    Ok(apps_dir().join(validate_id(id)?))
}

pub fn state_path(id: &str) -> Result<PathBuf> {
    Ok(state_dir().join(format!("{}.json", validate_id(id)?)))
}

pub(super) fn load_manifest_for_dir(dir: &Path, fallback_id: &str) -> Option<AppManifest> {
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

pub(super) fn title_case_id(id: &str) -> String {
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

pub(super) fn invalidate_apps_cache() {
    if let Ok(mut g) = APPS_CACHE.get_or_init(|| Mutex::new(None)).lock() { *g = None; }
}

pub(super) fn file_mtime_ms(p: &Path) -> u64 {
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

