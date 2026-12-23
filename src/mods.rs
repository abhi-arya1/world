//! Personal Mod Runtime: named, git-friendly, reversible customizations stored in
//! ~/.world/mods/<id>/ (or $WORLD_MODS_DIR).
//!
//! Each mod directory contains:
//!   - mod.json        Manifest (id, name, enabled, surface, match rules, command)
//!   - style.css       (optional, for surface="browser" or "hud")
//!   - content.js      (optional, for surface="browser")
//!   - hud.html        (optional, for surface="hud")
//!   - handler.sh      (optional, for surface="event")
//!
//! Hard reversibility: disabling a mod flips `enabled: false` in mod.json (and browser/event
//! runtimes drop it on the next poll/event). Zero LLM tokens at runtime.
use crate::config;
use crate::events::EventBus;
use crate::types::{BrowserModBundle, ModInfo, ModManifest, ModMatch, ModSurface, WorldEvent};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, PartialEq, Eq)]
struct ModsCacheKey {
    root: PathBuf,
    dir_mtime_ms: u64,
    entry_mtimes: Vec<(String, u64)>,
}

struct ModsCache {
    key: ModsCacheKey,
    mods: Vec<ModInfo>,
}

static MODS_CACHE: OnceLock<Mutex<Option<ModsCache>>> = OnceLock::new();

fn mods_cache() -> &'static Mutex<Option<ModsCache>> {
    MODS_CACHE.get_or_init(|| Mutex::new(None))
}

fn invalidate_mods_cache() {
    if let Ok(mut g) = mods_cache().lock() {
        *g = None;
    }
}

fn path_mtime_ms(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn compute_mods_cache_key(root: &Path) -> ModsCacheKey {
    let dir_mtime_ms = path_mtime_ms(root);
    let mut entry_mtimes = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                let mt = path_mtime_ms(&p).max(path_mtime_ms(&p.join("mod.json")));
                entry_mtimes.push((name.to_string(), mt));
            }
        }
    }
    entry_mtimes.sort();
    ModsCacheKey { root: root.to_path_buf(), dir_mtime_ms, entry_mtimes }
}

/// Cached variant of `list_mods()` keyed by `mods_dir()` path + dir/entry mtimes.
pub fn list_mods_cached() -> Result<Vec<ModInfo>> {
    let root = mods_dir();
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let key = compute_mods_cache_key(&root);
    if let Ok(g) = mods_cache().lock() {
        if let Some(cached) = g.as_ref() {
            if cached.key == key {
                return Ok(cached.mods.clone());
            }
        }
    }
    let fresh = list_mods()?;
    if let Ok(mut g) = mods_cache().lock() {
        *g = Some(ModsCache { key, mods: fresh.clone() });
    }
    Ok(fresh)
}

pub fn mods_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("WORLD_MODS_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    config::config_dir().join("mods")
}

pub fn valid_mod_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !id.starts_with('.')
}

pub fn mod_dir(id: &str) -> Result<PathBuf> {
    ensure!(valid_mod_id(id), "invalid mod id '{id}' (use alphanumeric, '-', '_')");
    Ok(mods_dir().join(id))
}

fn dir_mtime_ms(dir: &Path) -> u64 {
    let mut best: u64 = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            if let Ok(meta) = entry.metadata() {
                if let Ok(mt) = meta.modified() {
                    if let Ok(d) = mt.duration_since(UNIX_EPOCH) {
                        best = best.max(d.as_millis() as u64);
                    }
                }
            }
        }
    }
    best
}

pub fn list_mods() -> Result<Vec<ModInfo>> {
    let root = mods_dir();
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&root)?.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let manifest_path = p.join("mod.json");
        if !manifest_path.is_file() {
            continue;
        }
        match std::fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|s| serde_json::from_str::<ModManifest>(&s).ok())
        {
            Some(manifest) => {
                let mut files = Vec::new();
                if let Ok(rd) = std::fs::read_dir(&p) {
                    for f in rd.flatten() {
                        if f.path().is_file() {
                            if let Some(n) = f.file_name().to_str() {
                                files.push(n.to_string());
                            }
                        }
                    }
                }
                files.sort();
                out.push(ModInfo {
                    path: p.display().to_string(),
                    updated_ms: dir_mtime_ms(&p),
                    files,
                    manifest,
                });
            }
            None => continue,
        }
    }
    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    Ok(out)
}

pub fn set_mod_enabled(id: &str, enabled: bool) -> Result<ModInfo> {
    let dir = mod_dir(id)?;
    let manifest_path = dir.join("mod.json");
    ensure!(manifest_path.is_file(), "mod '{id}' not found at {}", dir.display());
    let raw = std::fs::read_to_string(&manifest_path)?;
    let mut manifest: ModManifest = serde_json::from_str(&raw)
        .with_context(|| format!("invalid mod.json for '{id}'"))?;
    manifest.enabled = enabled;
    std::fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)?;
    invalidate_mods_cache();
    list_mods()?
        .into_iter()
        .find(|m| m.manifest.id == id)
        .ok_or_else(|| anyhow::anyhow!("failed to reload mod '{id}'"))
}

pub fn remove_mod(id: &str) -> Result<bool> {
    let dir = mod_dir(id)?;
    if !dir.exists() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&dir)?;
    invalidate_mods_cache();
    Ok(true)
}

/// Wildcard matcher supporting '*' (zero or more chars) and '?', case-insensitive.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn url_matches(patterns: &[String], url: &str) -> bool {
    if patterns.is_empty() {
        return true;
    }
    patterns.iter().any(|p| glob_match(p, url))
}

/// Collect all enabled browser mods (optionally filtered to a specific URL) with inline CSS & JS.
pub fn browser_bundle(url_filter: Option<&str>) -> Result<(u64, Vec<BrowserModBundle>)> {
    let all = list_mods()?;
    let mut version: u64 = 0;
    let mut mods = Vec::new();
    for info in all {
        if info.manifest.surface != ModSurface::Browser || !info.manifest.enabled {
            continue;
        }
        if let Some(u) = url_filter {
            if !url_matches(&info.manifest.r#match.urls, u) {
                continue;
            }
        }
        let dir = PathBuf::from(&info.path);
        let css = std::fs::read_to_string(dir.join("style.css")).ok();
        let js = std::fs::read_to_string(dir.join("content.js")).ok();
        version = version.max(info.updated_ms);
        mods.push(BrowserModBundle {
            id: info.manifest.id,
            name: info.manifest.name,
            urls: info.manifest.r#match.urls,
            css,
            js,
            updated_ms: info.updated_ms,
        });
    }
    Ok((version, mods))
}

/// Create a starter mod on disk (browser, event, or hud) so users/agents can customize in 1 command.
pub fn init_mod(
    id: &str,
    surface: ModSurface,
    name: Option<&str>,
    url_patterns: Vec<String>,
    event_kinds: Vec<String>,
    app_filter: Option<String>,
) -> Result<ModInfo> {
    let dir = mod_dir(id)?;
    ensure!(!dir.exists(), "mod '{id}' already exists at {}", dir.display());
    std::fs::create_dir_all(&dir)?;

    let display_name = name.unwrap_or(id).to_string();
    let (r#match, command) = match surface {
        ModSurface::Browser => {
            let urls = if url_patterns.is_empty() {
                vec!["*://github.com/*".to_string()]
            } else {
                url_patterns
            };
            std::fs::write(
                dir.join("style.css"),
                format!(
                    "/* World Browser Mod: {display_name} */\n.world-mod-badge {{\n  position: fixed; right: 16px; bottom: 16px; z-index: 2147483640;\n  background: rgba(15, 23, 42, 0.92); color: #e2e8f0;\n  border: 1px solid rgba(56, 189, 248, 0.45); border-radius: 999px;\n  padding: 6px 12px; font: 500 12px/1.2 ui-sans-serif, system-ui, sans-serif;\n  box-shadow: 0 6px 20px rgba(0,0,0,0.35); cursor: pointer;\n}}\n.world-mod-badge:hover {{ border-color: #38bdf8; }}\n"
                ),
            )?;
            std::fs::write(
                dir.join("content.js"),
                format!(
                    "// World Browser Mod: {display_name}\n// Helpers: window.__worldMod.emit(kind, data), window.__worldMod.clipboard(text), window.__worldMod.hud(opts)\n(() => {{\n  const ID = 'world-mod-{id}-badge';\n  document.getElementById(ID)?.remove();\n  const btn = document.createElement('button');\n  btn.id = ID;\n  btn.className = 'world-mod-badge';\n  btn.textContent = 'World: {display_name}';\n  btn.onclick = async () => {{\n    await window.__worldMod?.emit('browser_action', {{ mod: '{id}', url: location.href, title: document.title }});\n    btn.textContent = 'Sent to World ✓';\n    setTimeout(() => (btn.textContent = 'World: {display_name}'), 1500);\n  }};\n  document.body.appendChild(btn);\n  return () => btn.remove();\n}})();\n"
                ),
            )?;
            (ModMatch { urls, events: Vec::new(), app: None, title: None }, None)
        }
        ModSurface::Event => {
            let events = if event_kinds.is_empty() {
                vec!["window_focused".to_string()]
            } else {
                event_kinds
            };
            let script = dir.join("handler.sh");
            std::fs::write(
                &script,
                format!(
                    "#!/usr/bin/env bash\n# World Event Mod: {display_name}\n# Event JSON arrives on stdin and in $WORLD_EVENT_JSON ($WORLD_EVENT_KIND)\nset -euo pipefail\nmkdir -p \"${{WORLD_HOME:-$HOME/.world}}\"\necho \"[$(date -Iseconds)] $WORLD_EVENT_KIND: $WORLD_EVENT_JSON\" >> \"${{WORLD_HOME:-$HOME/.world}}/mod-{id}.log\"\n"
                ),
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755));
            }
            (ModMatch { urls: Vec::new(), events, app: app_filter, title: None }, Some("./handler.sh".to_string()))
        }
    };

    let manifest = ModManifest {
        id: id.to_string(),
        name: display_name,
        description: format!("{surface:?} customization mod"),
        enabled: true,
        surface,
        r#match,
        command,
        cooldown_ms: Some(500),
    };
    std::fs::write(dir.join("mod.json"), serde_json::to_string_pretty(&manifest)?)?;
    invalidate_mods_cache();
    list_mods()?
        .into_iter()
        .find(|m| m.manifest.id == id)
        .ok_or_else(|| anyhow::anyhow!("created mod '{id}' but could not read it back"))
}

pub fn event_matches_mod(ev: &WorldEvent, m: &ModManifest) -> bool {
    if m.surface != ModSurface::Event || !m.enabled {
        return false;
    }
    if ev.kind == "mod_triggered" {
        return false;
    }
    if !m.r#match.events.is_empty()
        && !m.r#match.events.iter().any(|k| k == "*" || k.eq_ignore_ascii_case(&ev.kind))
    {
        return false;
    }
    if let Some(ref app_pat) = m.r#match.app {
        let app = ev
            .data
            .get("window")
            .and_then(|w| w.get("app"))
            .and_then(|v| v.as_str())
            .or_else(|| ev.data.get("app").and_then(|v| v.as_str()))
            .unwrap_or("");
        if !glob_match(app_pat, app) {
            return false;
        }
    }
    if let Some(ref title_pat) = m.r#match.title {
        let title = ev
            .data
            .get("window")
            .and_then(|w| w.get("title"))
            .and_then(|v| v.as_str())
            .or_else(|| ev.data.get("title").and_then(|v| v.as_str()))
            .unwrap_or("");
        if !glob_match(title_pat, title) {
            return false;
        }
    }
    true
}

/// Spawn the deterministic event-mod runner (zero LLM tokens).
pub fn spawn_event_mod_runner(bus: Arc<EventBus>, exec_enabled: bool) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if !exec_enabled {
            return;
        }
        let mut rx = bus.subscribe_internal();
        let mut last_fired: std::collections::HashMap<String, u64> = std::collections::HashMap::new();

        let bus_sync = bus.clone();
        tokio::spawn(async move {
            loop {
                let exists = mods_dir().is_dir();
                let count = if exists {
                    list_mods_cached()
                        .map(|ms| {
                            ms.into_iter()
                                .filter(|m| m.manifest.enabled && m.manifest.surface == ModSurface::Event)
                                .count() as u64
                        })
                        .unwrap_or(0)
                } else {
                    0
                };
                bus_sync.set_always_watch(count);
                tokio::time::sleep(Duration::from_secs(if exists { 2 } else { 5 })).await;
            }
        });

        loop {
            let ev = match rx.recv().await {
                Ok(e) => e,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            let Ok(mods) = list_mods_cached() else {
                continue;
            };
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);

            for info in mods {
                if !event_matches_mod(&ev, &info.manifest) {
                    continue;
                }
                let cooldown = info.manifest.cooldown_ms.unwrap_or(500);
                if let Some(&prev) = last_fired.get(&info.manifest.id) {
                    if now.saturating_sub(prev) < cooldown {
                        continue;
                    }
                }
                let Some(cmd_str) = info.manifest.command.clone() else {
                    continue;
                };
                last_fired.insert(info.manifest.id.clone(), now);

                let mod_id = info.manifest.id.clone();
                let mod_path = PathBuf::from(&info.path);
                let ev_json = serde_json::to_string(&ev).unwrap_or_default();
                let ev_kind = ev.kind.clone();
                let bus_clone = bus.clone();

                tokio::spawn(async move {
                    let mut child = tokio::process::Command::new("/bin/sh");
                    child
                        .arg("-lc")
                        .arg(&cmd_str)
                        .current_dir(&mod_path)
                        .env("WORLD_MOD_ID", &mod_id)
                        .env("WORLD_EVENT_KIND", &ev_kind)
                        .env("WORLD_EVENT_JSON", &ev_json)
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped());

                    let Ok(mut spawned) = child.spawn() else {
                        return;
                    };
                    if let Some(mut stdin) = spawned.stdin.take() {
                        use tokio::io::AsyncWriteExt;
                        let _ = stdin.write_all(ev_json.as_bytes()).await;
                    }
                    let res = tokio::time::timeout(Duration::from_secs(10), spawned.wait_with_output()).await;
                    let (ok, code, stdout) = match res {
                        Ok(Ok(out)) => (
                            out.status.success(),
                            out.status.code().unwrap_or(-1),
                            String::from_utf8_lossy(&out.stdout).trim().chars().take(240).collect::<String>(),
                        ),
                        _ => (false, -1, "timeout or spawn error".to_string()),
                    };
                    bus_clone.emit(
                        "mod_triggered",
                        &mod_id,
                        serde_json::json!({
                            "mod": mod_id,
                            "event_kind": ev_kind,
                            "ok": ok,
                            "exit_code": code,
                            "stdout": stdout,
                        }),
                    );
                });
            }
        }
    })
}

/// Export the unpacked Chrome/Arc/Brave Manifest V3 extension into a target directory.
/// Automatically writes local `config.json` paired with the daemon's bridge token so users
/// never have to paste connection keys manually.
pub fn export_browser_extension(dest: &Path, bridge_port: u16) -> Result<PathBuf> {
    std::fs::create_dir_all(dest)?;
    let manifest = include_str!("../browser-extension/manifest.json");
    let background = include_str!("../browser-extension/background.js")
        .replace("47832", &bridge_port.to_string());
    let content = include_str!("../browser-extension/content.js");
    let popup_html = include_str!("../browser-extension/popup.html");
    let popup_js = include_str!("../browser-extension/popup.js")
        .replace("47832", &bridge_port.to_string());

    std::fs::write(dest.join("manifest.json"), manifest)?;
    std::fs::write(dest.join("background.js"), background)?;
    std::fs::write(dest.join("content.js"), content)?;
    std::fs::write(dest.join("popup.html"), popup_html)?;
    std::fs::write(dest.join("popup.js"), popup_js)?;

    std::fs::write(dest.join("icon-16.png"), include_bytes!("../browser-extension/icon-16.png"))?;
    std::fs::write(dest.join("icon-32.png"), include_bytes!("../browser-extension/icon-32.png"))?;
    std::fs::write(dest.join("icon-48.png"), include_bytes!("../browser-extension/icon-48.png"))?;
    std::fs::write(dest.join("icon-128.png"), include_bytes!("../browser-extension/icon-128.png"))?;

    let token = crate::config::load_or_create_bridge_token().unwrap_or_default();
    let cfg = serde_json::json!({
        "bridgeUrl": format!("http://127.0.0.1:{bridge_port}"),
        "dashboardUrl": format!("http://127.0.0.1:{bridge_port}/"),
        "bridgeToken": token
    });
    std::fs::write(dest.join("config.json"), serde_json::to_string_pretty(&cfg)?)?;
    Ok(dest.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_and_url_matching() {
        assert!(glob_match("*://github.com/*", "https://github.com/abhi-arya1/world"));
        assert!(!glob_match("*://github.com/*", "https://linear.app/issues"));
        assert!(glob_match("*chrome*", "Google-chrome"));
        assert!(url_matches(&[], "https://anything.test"));
    }

    #[test]
    fn mod_id_validation() {
        assert!(valid_mod_id("github-pi-btn"));
        assert!(valid_mod_id("clip_logger_1"));
        assert!(!valid_mod_id("../escape"));
        assert!(!valid_mod_id("bad space"));
        assert!(!valid_mod_id(""));
    }
}
