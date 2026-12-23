//! Desktop update checker, first-open "What's new" state, and one-click "Restart to update".

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::settings::world_home_dir;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CHANGELOG_URL: &str = "https://world.abhia.dev/docs/changelog/";
const DEFAULT_REPO: &str = "abhi-arya1/world";
const CACHE_TTL_SECS: u64 = 6 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available(String),
    Installing(String),
    Failed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UpdateCache {
    checked_at_unix: u64,
    latest_version: String,
}

fn repo() -> String {
    std::env::var("WORLD_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_REPO.to_string())
}

fn is_truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

fn is_falsy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off")
}

pub fn auto_update_disabled() -> bool {
    if let Ok(v) = std::env::var("WORLD_NO_AUTO_UPDATE") {
        if is_truthy(&v) {
            return true;
        }
    }
    if let Ok(v) = std::env::var("WORLD_AUTO_UPDATE") {
        if is_falsy(&v) {
            return true;
        }
    }
    if let Ok(v) = std::env::var("AUTO_UPDATE") {
        if is_falsy(&v) {
            return true;
        }
    }
    if let Ok(v) = std::env::var("CI") {
        if is_truthy(&v) {
            return true;
        }
    }
    false
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_path() -> PathBuf {
    world_home_dir().join("update-check.json")
}

fn last_seen_version_path() -> PathBuf {
    world_home_dir().join("last-seen-version")
}

pub fn normalize_version(v: &str) -> String {
    v.trim().trim_start_matches(['v', 'V']).to_string()
}

fn parse_semver(v: &str) -> Option<(u64, u64, u64, bool)> {
    let norm = normalize_version(v);
    let (core, has_pre) = match norm.split_once('-') {
        Some((c, _)) => (c, true),
        None => (norm.as_str(), false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, has_pre))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some((la, lb, lc, l_pre)), Some((ca, cb, cc, c_pre))) => {
            if (la, lb, lc) != (ca, cb, cc) {
                (la, lb, lc) > (ca, cb, cc)
            } else {
                !l_pre && c_pre
            }
        }
        _ => false,
    }
}

/// Returns `true` ONLY on the first app launch after an update to a different version.
/// Always records `CURRENT_VERSION` so subsequent opens will not show "What's new" again.
pub fn consume_first_open_after_update() -> bool {
    let path = last_seen_version_path();
    let prev = std::fs::read_to_string(&path)
        .ok()
        .map(|s| normalize_version(&s))
        .filter(|s| !s.is_empty());

    let current = normalize_version(CURRENT_VERSION);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, format!("{current}\n"));

    match prev {
        Some(old) => old != current,
        None => false,
    }
}

fn read_fresh_cache() -> Option<String> {
    let raw = std::fs::read_to_string(cache_path()).ok()?;
    let cache: UpdateCache = serde_json::from_str(&raw).ok()?;
    if now_unix().saturating_sub(cache.checked_at_unix) < CACHE_TTL_SECS {
        Some(cache.latest_version)
    } else {
        None
    }
}

fn write_cache(latest: &str) {
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let cache = UpdateCache {
        checked_at_unix: now_unix(),
        latest_version: normalize_version(latest),
    };
    if let Ok(json) = serde_json::to_string_pretty(&cache) {
        let _ = std::fs::write(path, json);
    }
}

fn extract_tag_from_url(url: &str) -> Option<String> {
    let marker = "/releases/tag/";
    let idx = url.find(marker)?;
    let rest = &url[idx + marker.len()..];
    let tag = rest.split(['?', '#', '/']).next()?.trim();
    if tag.is_empty() {
        None
    } else {
        Some(normalize_version(tag))
    }
}

fn lookup_latest_version(timeout: Duration) -> Result<String, String> {
    let url = format!("https://github.com/{}/releases/latest", repo());
    let secs = timeout.as_secs().max(2).to_string();
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            "--max-time",
            &secs,
            "-A",
            &format!("world-app/{CURRENT_VERSION}"),
            &url,
        ])
        .output()
        .map_err(|e| format!("curl failed: {e}"))?;

    if !out.status.success() {
        return Err("could not reach GitHub releases".to_string());
    }
    let effective = String::from_utf8_lossy(&out.stdout).trim().to_string();
    extract_tag_from_url(&effective)
        .ok_or_else(|| "no published release found".to_string())
}

/// Check for a newer release (uses 6h cache unless `force_network` is true).
pub fn check_for_update(force_network: bool) -> UpdatePhase {
    if !force_network && auto_update_disabled() {
        return UpdatePhase::Idle;
    }

    if !force_network {
        if let Some(cached) = read_fresh_cache() {
            return if is_newer(&cached, CURRENT_VERSION) {
                UpdatePhase::Available(cached)
            } else {
                UpdatePhase::UpToDate
            };
        }
    }

    match lookup_latest_version(Duration::from_secs(6)) {
        Ok(latest) => {
            write_cache(&latest);
            if is_newer(&latest, CURRENT_VERSION) {
                UpdatePhase::Available(latest)
            } else {
                UpdatePhase::UpToDate
            }
        }
        Err(e) => {
            if force_network {
                UpdatePhase::Failed(e)
            } else {
                UpdatePhase::Idle
            }
        }
    }
}

fn find_world_cli() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("HOME") {
        for rel in [".world/bin/world", ".local/bin/world"] {
            let p = PathBuf::from(&home).join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for candidate in ["/opt/homebrew/bin/world", "/usr/local/bin/world"] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(out) = Command::new("which").arg("world").output() {
        if out.status.success() {
            let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Return the installed `world` CLI version (e.g. "0.5.0") if a `world` binary is on PATH.
pub fn installed_cli_version() -> Option<String> {
    let cli = find_world_cli()?;
    let out = Command::new(&cli).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let raw = text.split_whitespace().last()?;
    let v = normalize_version(raw);
    if v.is_empty() { None } else { Some(v) }
}

/// Compare the running daemon version against the app and installed CLI versions.
/// Returns `Some(target_version)` when the running server is older and should be restarted.
pub fn server_needs_restart(running_version: &str, cli_version: Option<&str>) -> Option<String> {
    let running = normalize_version(running_version);
    if running.is_empty() {
        return None;
    }
    let mut target = normalize_version(CURRENT_VERSION);
    if let Some(cli) = cli_version {
        let cli_norm = normalize_version(cli);
        if is_newer(&cli_norm, &target) {
            target = cli_norm;
        }
    }
    if is_newer(&target, &running) {
        Some(target)
    } else {
        None
    }
}

/// Send a native desktop notification on macOS (osascript) or Linux (notify-send).
/// Safe to call from a background thread; respects `WORLD_NO_DESKTOP_NOTIFY=1`.
pub fn send_desktop_notification(title: &str, body: &str) -> bool {
    if std::env::var("WORLD_NO_DESKTOP_NOTIFY")
        .map(|v| is_truthy(&v))
        .unwrap_or(false)
    {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ");
        let script = format!(
            r#"display notification "{}" with title "{}" sound name "default""#,
            esc(body),
            esc(title)
        );
        return Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    #[cfg(target_os = "linux")]
    {
        return Command::new("notify-send")
            .args(["-a", "World", title, body])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (title, body);
        false
    }
}

/// Install the target version (CLI + desktop app) and relaunch World.
pub fn install_update_and_restart(target_version: &str) -> Result<(), String> {
    let tag = format!("v{}", normalize_version(target_version));
    let cli = find_world_cli().ok_or_else(|| {
        "world CLI not found on PATH — run world update in a terminal".to_string()
    })?;

    let out = Command::new(&cli)
        .args(["update", "--version", &tag, "--force"])
        .output()
        .map_err(|e| format!("failed to run world update: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        return Err(if msg.is_empty() {
            format!("world update exited with {}", out.status)
        } else {
            msg
        });
    }

    relaunch_desktop_app();
    std::process::exit(0);
}

fn relaunch_desktop_app() {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_default();
        let app_path = if PathBuf::from("/Applications/World.app").is_dir() {
            PathBuf::from("/Applications/World.app")
        } else {
            PathBuf::from(home).join("Applications/World.app")
        };
        let _ = Command::new("open").args(["-n"]).arg(&app_path).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(exe) = std::env::current_exe() {
            let _ = Command::new(exe).spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{server_needs_restart, CURRENT_VERSION};

    #[test]
    fn server_needs_restart_detects_older_running_daemon() {
        assert_eq!(server_needs_restart("0.4.2", Some(CURRENT_VERSION)).as_deref(), Some(CURRENT_VERSION));
        assert_eq!(server_needs_restart(CURRENT_VERSION, Some("99.0.0")).as_deref(), Some("99.0.0"));
        assert_eq!(server_needs_restart(CURRENT_VERSION, Some(CURRENT_VERSION)), None);
        assert_eq!(server_needs_restart("99.0.0", Some(CURRENT_VERSION)), None);
        assert_eq!(server_needs_restart("", Some(CURRENT_VERSION)), None);
    }
}
