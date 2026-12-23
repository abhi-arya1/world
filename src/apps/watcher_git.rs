use super::{
    AppManifest, app_dir, apps_dir, custom_shell_path, get_app, get_state, invalidate_apps_cache,
    state_dir, theme_css_path, validate_id,
};
use super::registry::{default_order, default_style, load_manifest_for_dir, title_case_id};
use crate::events::EventBus;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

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

