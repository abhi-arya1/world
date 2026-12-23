//! Release version lookup, semver comparison, local cache, and download helpers.
use anyhow::{Context, Result, bail};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config;
use super::{CACHE_TTL_SECS, CURRENT_VERSION, DEFAULT_REPO, UpdateCache};

pub fn repo() -> String {
    std::env::var("WORLD_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_REPO.to_string())
}

/// Returns `true` if automatic update checks are disabled via environment variables.
///
/// Recognized opt-out variables (case-insensitive):
/// - `WORLD_AUTO_UPDATE=0|false|off|no`
/// - `WORLD_NO_AUTO_UPDATE=1|true|on|yes`
/// - `AUTO_UPDATE=0|false|off|no`
/// - `CI=1|true`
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

pub(super) fn is_truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

pub(super) fn is_falsy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

pub fn cache_path() -> PathBuf {
    config::state_dir().join("update-check.json")
}

pub(super) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn read_cache() -> Option<UpdateCache> {
    let raw = std::fs::read_to_string(cache_path()).ok()?;
    serde_json::from_str::<UpdateCache>(&raw).ok()
}

pub fn write_cache(latest: &str) -> Result<()> {
    let path = cache_path();
    if let Some(parent) = path.parent() {
        config::ensure_private_dir(parent)?;
    }
    let payload = UpdateCache {
        latest: normalize_version(latest),
        checked_at: now_unix_secs(),
    };
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string(&payload)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Normalize a version string by stripping any leading `v` / `V` and whitespace.
pub fn normalize_version(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['v', 'V'])
        .trim()
        .to_string()
}

/// Parse `MAJOR.MINOR.PATCH` (ignoring optional `-pre` / `+build` suffix for ordering).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let norm = normalize_version(raw);
    let (core, is_pre) = match norm.split_once(['-', '+']) {
        Some((c, rest)) => (c, norm.contains('-') && !rest.is_empty()),
        None => (norm.as_str(), false),
    };
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_pre))
}

/// Returns `true` if `candidate` is strictly newer than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some((c_maj, c_min, c_pat, c_pre)), Some((u_maj, u_min, u_pat, u_pre))) => {
            match (c_maj, c_min, c_pat).cmp(&(u_maj, u_min, u_pat)) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Less => false,
                std::cmp::Ordering::Equal => u_pre && !c_pre,
            }
        }
        _ => false,
    }
}

/// Ultra-fast (< 0.2 ms) cached version check for interactive CLI invocations.
///
/// - Never blocks on network I/O.
/// - Never prints in `--json` mode or when stderr is not a terminal.
/// - Spawns a detached `world update --check-background` process if the cache is stale.
pub fn maybe_notify_update(json_mode: bool) {
    if json_mode || auto_update_disabled() || !std::io::stderr().is_terminal() {
        return;
    }

    let now = now_unix_secs();
    let mut needs_refresh = true;

    if let Some(cache) = read_cache() {
        if now.saturating_sub(cache.checked_at) < CACHE_TTL_SECS {
            needs_refresh = false;
        }
        if is_newer(&cache.latest, CURRENT_VERSION) {
            eprintln!(
                "world v{} available (you have v{}) — run `world update` (set WORLD_AUTO_UPDATE=0 to disable)",
                cache.latest, CURRENT_VERSION
            );
        }
    }

    if needs_refresh {
        spawn_background_check();
    }
}

pub(super) fn spawn_background_check() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = Command::new(exe)
        .args(["update", "--check-background"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Fast latest-version lookup (~80-200 ms) via GitHub's unthrottled `/releases/latest` 302 redirect.
/// Does NOT follow the redirect body and does NOT touch `api.github.com`.
pub fn lookup_latest_version(timeout: Duration) -> Result<String> {
    let url = format!("https://github.com/{}/releases/latest", repo());
    let secs = timeout.as_secs().max(1).to_string();
    let connect_secs = timeout.as_secs().clamp(1, 3).to_string();

    if command_exists("curl") {
        // Single HEAD request, zero redirects followed, reads only Location header -> minimal RTT!
        let out = Command::new("curl")
            .args([
                "-fsSI",
                "--max-redirs",
                "0",
                "--connect-timeout",
                &connect_secs,
                "--max-time",
                &secs,
                "-w",
                "%{redirect_url}",
                "-o",
                "/dev/null",
                &url,
            ])
            .output()
            .context("failed to run curl")?;

        let redir = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if let Some(tag) = extract_tag_from_url(&redir) {
            return Ok(tag);
        }
        // Fallback: follow redirects with HEAD (in case a proxy strips 302 redirect_url)
        let out2 = Command::new("curl")
            .args([
                "-fsSLI",
                "--connect-timeout",
                &connect_secs,
                "--max-time",
                &secs,
                "-w",
                "%{url_effective}",
                "-o",
                "/dev/null",
                &url,
            ])
            .output()
            .context("failed to run curl")?;
        let eff = String::from_utf8_lossy(&out2.stdout).trim().to_string();
        if let Some(tag) = extract_tag_from_url(&eff) {
            return Ok(tag);
        }
        bail!("could not resolve latest release tag from {url}");
    }

    if command_exists("wget") {
        let out = Command::new("wget")
            .args([
                "--spider",
                "--max-redirect=0",
                "--timeout",
                &secs,
                &url,
            ])
            .output()
            .context("failed to run wget")?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        for line in stderr.lines() {
            if let Some(rest) = line.strip_prefix("Location:").or_else(|| line.strip_prefix("location:")) {
                let loc = rest.split_whitespace().next().unwrap_or("");
                if let Some(tag) = extract_tag_from_url(loc) {
                    return Ok(tag);
                }
            }
        }
        bail!("could not resolve latest release tag from {url}");
    }

    bail!("neither curl nor wget found on PATH")
}

pub fn extract_tag_from_url(url: &str) -> Option<String> {
    let (_, after) = url.rsplit_once("/releases/tag/")?;
    let tag = after.split(['?', '#', '/']).next()?.trim();
    if tag.is_empty() {
        return None;
    }
    Some(normalize_version(tag))
}

pub(super) fn command_exists(name: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {name} >/dev/null 2>&1")])
        .status()
        .is_ok_and(|s| s.success())
}

pub(super) fn platform_slugs() -> Result<(&'static str, &'static str)> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        other => bail!("unsupported OS for prebuilt update: {other}"),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => bail!("unsupported architecture for prebuilt update: {other}"),
    };
    Ok((os, arch))
}

pub(super) fn download_file(url: &str, dest: &Path, timeout_secs: u64) -> Result<()> {
    let secs = timeout_secs.max(5).to_string();
    if command_exists("curl") {
        let status = Command::new("curl")
            .args(["-fsSL", "--connect-timeout", "5", "--max-time", &secs, url, "-o"])
            .arg(dest)
            .status()
            .context("failed to execute curl")?;
        if !status.success() {
            bail!("curl download failed for {url} (exit {status})");
        }
        return Ok(());
    }
    if command_exists("wget") {
        let status = Command::new("wget")
            .args(["-q", "--timeout", &secs, "-O"])
            .arg(dest)
            .arg(url)
            .status()
            .context("failed to execute wget")?;
        if !status.success() {
            bail!("wget download failed for {url} (exit {status})");
        }
        return Ok(());
    }
    bail!("curl or wget is required to download updates")
}

/// Silent background cache refresh invoked by `world update --check-background`.
pub fn run_background_check() {
    if auto_update_disabled() {
        return;
    }
    if let Ok(latest) = lookup_latest_version(Duration::from_secs(3)) {
        let _ = write_cache(&latest);
    }
}

