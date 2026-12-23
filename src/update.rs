//! Self-updater (`world update`) and ultra-fast, zero-overhead background update check.
//!
//! Design goals:
//! - **Zero added dependencies**: uses `curl` (or `wget`) + `tar` which are standard on macOS & Linux,
//!   keeping the static musl binary tiny and TLS-free.
//! - **Zero GitHub API rate limits**: resolves the latest release tag via an unthrottled HEAD redirect
//!   on `https://github.com/abhi-arya1/world/releases/latest` (`Location: .../releases/tag/vX.Y.Z`).
//! - **Sub-millisecond hot path on normal commands**:
//!   - Reads a tiny local cache file (`~/.world/update-check.json`, < 120 bytes) synchronously
//!     in < 0.2 ms. If a newer version is already known, prints a one-line notice to stderr (TTY only,
//!     never in `--json`, `mcp`, or `server run`).
//!   - If the cache is missing or older than the TTL (default 6 hours), spawns a detached, quiet
//!     background refresh (`world update --check-background`) and returns immediately — **0 ms** added
//!     to command latency and zero blocking on offline machines.
//! - **Easy opt-out**: set `WORLD_NO_AUTO_UPDATE=1` or `WORLD_AUTO_UPDATE=0` (or `false`/`off`/`no`)
//!   to disable both the notice and background lookup completely.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_REPO: &str = "abhi-arya1/world";
const CACHE_TTL_SECS: u64 = 6 * 3600; // 6 hours

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCache {
    pub latest: String,
    pub checked_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateReport {
    pub ok: bool,
    pub current: String,
    pub latest: Option<String>,
    pub update_available: bool,
    pub updated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop_updated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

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

fn is_truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn is_falsy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

pub fn cache_path() -> PathBuf {
    config::state_dir().join("update-check.json")
}

fn now_unix_secs() -> u64 {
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

fn spawn_background_check() {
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

fn command_exists(name: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {name} >/dev/null 2>&1")])
        .status()
        .is_ok_and(|s| s.success())
}

fn platform_slugs() -> Result<(&'static str, &'static str)> {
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

fn download_file(url: &str, dest: &Path, timeout_secs: u64) -> Result<()> {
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

/// Run `world update [--check] [--version TAG] [--force]`.
pub fn run_update(
    check_only: bool,
    target_version: Option<String>,
    force: bool,
    include_app: bool,
    app_only: bool,
    json_mode: bool,
) -> Result<()> {
    let resolved_latest = match target_version {
        Some(ref v) => normalize_version(v),
        None => {
            let v = lookup_latest_version(Duration::from_secs(5))?;
            let _ = write_cache(&v);
            v
        }
    };

    let newer = is_newer(&resolved_latest, CURRENT_VERSION);
    let same = normalize_version(&resolved_latest) == normalize_version(CURRENT_VERSION);

    if check_only {
        let report = UpdateReport {
            ok: true,
            current: CURRENT_VERSION.to_string(),
            latest: Some(resolved_latest.clone()),
            update_available: newer,
            updated: false,
            installed_path: None,
            desktop_updated: None,
            desktop_path: detect_installed_desktop().map(|p| p.display().to_string()),
            message: Some(if newer {
                format!("update available: v{CURRENT_VERSION} -> v{resolved_latest}")
            } else {
                format!("already up to date (v{CURRENT_VERSION})")
            }),
        };
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else if newer {
            println!("world v{resolved_latest} is available (current: v{CURRENT_VERSION}). Run `world update` to install.");
        } else {
            println!("world v{CURRENT_VERSION} is up to date.");
        }
        return Ok(());
    }

    if !force && same {
        let report = UpdateReport {
            ok: true,
            current: CURRENT_VERSION.to_string(),
            latest: Some(resolved_latest.clone()),
            update_available: false,
            updated: false,
            installed_path: std::env::current_exe().ok().map(|p| p.display().to_string()),
            desktop_updated: Some(false),
            desktop_path: detect_installed_desktop().map(|p| p.display().to_string()),
            message: Some(format!("already on v{CURRENT_VERSION}")),
        };
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!("world v{CURRENT_VERSION} is already the latest version.");
        }
        return Ok(());
    }

    if !force && !newer && target_version.is_none() {
        let report = UpdateReport {
            ok: true,
            current: CURRENT_VERSION.to_string(),
            latest: Some(resolved_latest.clone()),
            update_available: false,
            updated: false,
            installed_path: std::env::current_exe().ok().map(|p| p.display().to_string()),
            desktop_updated: Some(false),
            desktop_path: detect_installed_desktop().map(|p| p.display().to_string()),
            message: Some(format!(
                "current v{CURRENT_VERSION} is ahead of latest release v{resolved_latest} (pass --force to reinstall)"
            )),
        };
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!(
                "world v{CURRENT_VERSION} is ahead of latest release v{resolved_latest} (pass --force to downgrade)."
            );
        }
        return Ok(());
    }

    let (os_slug, arch_slug) = platform_slugs()?;
    let tag = format!("v{resolved_latest}");

    let tmp_root = config::state_dir().join(format!("update-{}", std::process::id()));
    std::fs::create_dir_all(&tmp_root)?;
    let cleanup = TempDirGuard(tmp_root.clone());

    let mut installed_cli_path: Option<PathBuf> = None;
    if !app_only {
        let asset = format!("world-{tag}-{os_slug}-{arch_slug}.tar.gz");
        let url = format!("https://github.com/{}/releases/download/{tag}/{asset}", repo());

        let current_exe = std::env::current_exe().context("could not locate current world executable")?;
        let install_path = std::fs::canonicalize(&current_exe).unwrap_or(current_exe);
        let parent_dir = install_path
            .parent()
            .context("executable has no parent directory")?;

        let archive = tmp_root.join(&asset);
        if !json_mode {
            eprintln!("Downloading world {tag} ({os_slug}/{arch_slug})...");
        }
        download_file(&url, &archive, 60)?;
        verify_release_checksum(&tag, &asset, &archive, &tmp_root, json_mode)?;

        let extract_dir = tmp_root.join("extract");
        std::fs::create_dir_all(&extract_dir)?;
        let tar_status = Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&extract_dir)
            .status()
            .context("failed to run tar")?;
        if !tar_status.success() {
            bail!("failed to extract {asset} (tar exited with {tar_status})");
        }

        let extracted_bin = find_world_binary(&extract_dir)
            .context("downloaded archive did not contain a 'world' binary")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&extracted_bin, std::fs::Permissions::from_mode(0o755))?;
        }

        // Smoke-test the downloaded binary before replacing the current executable
        let ver_out = Command::new(&extracted_bin)
            .arg("--version")
            .output()
            .context("failed to execute downloaded world binary")?;
        if !ver_out.status.success() {
            bail!("downloaded binary failed --version check");
        }

        // Atomic same-directory rename so running daemons/clients keep their old inode cleanly
        let staged = parent_dir.join(format!(".world.new.{}", std::process::id()));
        std::fs::copy(&extracted_bin, &staged).with_context(|| {
            format!(
                "cannot write to {} (try running with permissions or via install.sh)",
                parent_dir.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        }
        if let Err(e) = std::fs::rename(&staged, &install_path) {
            let _ = std::fs::remove_file(&staged);
            return Err(e).with_context(|| {
                format!("failed to replace {} atomically", install_path.display())
            });
        }
        if let Some(extracted_tsnet) = find_binary_in_dir(&extract_dir, "world-tsnet") {
            let tsnet_dest = parent_dir.join("world-tsnet");
            let tsnet_staged = parent_dir.join(format!(".world-tsnet.new.{}", std::process::id()));
            if std::fs::copy(&extracted_tsnet, &tsnet_staged).is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&tsnet_staged, std::fs::Permissions::from_mode(0o755));
                }
                if std::fs::rename(&tsnet_staged, &tsnet_dest).is_err() {
                    let _ = std::fs::remove_file(&tsnet_staged);
                }
            }
        }
        installed_cli_path = Some(install_path);
    }

    // Update desktop app if installed (or if --app-only was explicitly requested)
    let mut desktop_updated: Option<bool> = None;
    let mut desktop_path: Option<PathBuf> = None;
    if include_app || app_only {
        let existing = detect_installed_desktop();
        if existing.is_some() || app_only {
            match update_desktop_app(&tag, os_slug, arch_slug, existing.as_deref(), &tmp_root, json_mode) {
                Ok(dest) => {
                    desktop_updated = Some(true);
                    desktop_path = Some(dest);
                }
                Err(e) => {
                    if app_only {
                        return Err(e);
                    }
                    desktop_updated = Some(false);
                    desktop_path = existing;
                    if !json_mode {
                        eprintln!("Note: skipped desktop app update ({e}).");
                    }
                }
            }
        }
    }

    let _ = write_cache(&resolved_latest);
    drop(cleanup);

    let report = UpdateReport {
        ok: true,
        current: CURRENT_VERSION.to_string(),
        latest: Some(resolved_latest.clone()),
        update_available: true,
        updated: true,
        installed_path: installed_cli_path.as_ref().map(|p| p.display().to_string()),
        desktop_updated,
        desktop_path: desktop_path.as_ref().map(|p| p.display().to_string()),
        message: Some(format!(
            "updated world v{CURRENT_VERSION} -> v{resolved_latest}"
        )),
    };

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        if let Some(ref p) = installed_cli_path {
            println!(
                "Updated world v{CURRENT_VERSION} -> v{resolved_latest} ({})",
                p.display()
            );
        }
        if desktop_updated == Some(true) {
            if let Some(ref dp) = desktop_path {
                println!("Updated World desktop app -> v{resolved_latest} ({})", dp.display());
            }
        }
        if installed_cli_path.is_some() {
            println!("Note: if a background server is running, restart it with `world server stop && world server start`.");
        }
    }

    Ok(())
}

/// Detect whether the World desktop app is installed on this machine.
fn detect_installed_desktop() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    if cfg!(target_os = "macos") {
        let candidates = [
            Some(PathBuf::from("/Applications/World.app")),
            home.map(|h| h.join("Applications/World.app")),
        ];
        for c in candidates.into_iter().flatten() {
            if c.is_dir() {
                return Some(c);
            }
        }
        None
    } else if cfg!(target_os = "linux") {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                candidates.push(parent.join("world-desktop"));
            }
        }
        if let Some(h) = home {
            candidates.push(h.join(".world/bin/world-desktop"));
            candidates.push(h.join(".local/bin/world-desktop"));
        }
        candidates.push(PathBuf::from("/usr/local/bin/world-desktop"));
        candidates.into_iter().find(|p| p.is_file())
    } else {
        None
    }
}

fn update_desktop_app(
    tag: &str,
    os_slug: &str,
    arch_slug: &str,
    existing: Option<&Path>,
    tmp_root: &Path,
    json_mode: bool,
) -> Result<PathBuf> {
    let home = std::env::var("HOME").context("HOME not set")?;
    if os_slug == "darwin" {
        let dest = existing
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/Applications/World.app"));
        let parent = dest.parent().context("World.app has no parent directory")?;
        std::fs::create_dir_all(parent)?;

        let primary_asset = format!("World-{tag}-darwin-{arch_slug}.zip");
        let fallback_asset = format!("World-darwin-{arch_slug}.zip");
        let archive = tmp_root.join(&primary_asset);
        if !json_mode {
            eprintln!("Downloading World.app {tag} (darwin/{arch_slug})...");
        }
        let primary_url = format!("https://github.com/{}/releases/download/{tag}/{primary_asset}", repo());
        let downloaded_asset = if download_file(&primary_url, &archive, 120).is_ok() {
            primary_asset.clone()
        } else {
            let fallback_url = format!("https://github.com/{}/releases/download/{tag}/{fallback_asset}", repo());
            download_file(&fallback_url, &archive, 120)?;
            fallback_asset.clone()
        };
        verify_release_checksum(tag, &downloaded_asset, &archive, tmp_root, json_mode)?;

        let extract_dir = tmp_root.join("app-extract");
        std::fs::create_dir_all(&extract_dir)?;
        let ditto = Command::new("ditto")
            .args(["-x", "-k"])
            .arg(&archive)
            .arg(&extract_dir)
            .status()
            .context("failed to run ditto")?;
        if !ditto.success() {
            bail!("failed to extract World.app zip (ditto exited with {ditto})");
        }
        let new_app = extract_dir.join("World.app");
        if !new_app.is_dir() {
            bail!("downloaded archive did not contain World.app");
        }

        let staged = parent.join(format!(".World.app.new.{}", std::process::id()));
        if staged.exists() {
            let _ = std::fs::remove_dir_all(&staged);
        }
        let cp_status = Command::new("ditto")
            .arg(&new_app)
            .arg(&staged)
            .status()
            .context("failed to stage World.app")?;
        if !cp_status.success() {
            bail!("cannot stage World.app into {}", parent.display());
        }
        let backup = parent.join(format!(".World.app.old.{}", std::process::id()));
        let had_existing = dest.exists();
        if had_existing {
            if let Err(e) = std::fs::rename(&dest, &backup) {
                let _ = std::fs::remove_dir_all(&staged);
                return Err(e).with_context(|| format!("failed to move existing {}", dest.display()));
            }
        }
        if let Err(e) = std::fs::rename(&staged, &dest) {
            if had_existing {
                let _ = std::fs::rename(&backup, &dest);
            }
            let _ = std::fs::remove_dir_all(&staged);
            return Err(e).with_context(|| format!("failed to install {}", dest.display()));
        }
        if had_existing {
            let _ = std::fs::remove_dir_all(&backup);
        }
        let _ = Command::new("xattr")
            .args(["-dr", "com.apple.quarantine"])
            .arg(&dest)
            .status();
        Ok(dest)
    } else if os_slug == "linux" {
        let dest = existing
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&home).join(".world/bin/world-desktop"));
        let parent = dest.parent().context("world-desktop has no parent directory")?;
        std::fs::create_dir_all(parent)?;

        let primary_asset = format!("world-desktop-{tag}-linux-{arch_slug}.tar.gz");
        let fallback_asset = format!("world-desktop-linux-{arch_slug}.tar.gz");
        let archive = tmp_root.join(&primary_asset);
        if !json_mode {
            eprintln!("Downloading world-desktop {tag} (linux/{arch_slug})...");
        }
        let primary_url = format!("https://github.com/{}/releases/download/{tag}/{primary_asset}", repo());
        let downloaded_asset = if download_file(&primary_url, &archive, 120).is_ok() {
            primary_asset.clone()
        } else {
            let fallback_url = format!("https://github.com/{}/releases/download/{tag}/{fallback_asset}", repo());
            download_file(&fallback_url, &archive, 120)?;
            fallback_asset.clone()
        };
        verify_release_checksum(tag, &downloaded_asset, &archive, tmp_root, json_mode)?;

        let extract_dir = tmp_root.join("app-extract");
        std::fs::create_dir_all(&extract_dir)?;
        let tar_status = Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&extract_dir)
            .status()
            .context("failed to run tar")?;
        if !tar_status.success() {
            bail!("failed to extract {primary_asset} (tar exited with {tar_status})");
        }
        let extracted = extract_dir.join("world-desktop");
        if !extracted.is_file() {
            bail!("downloaded archive did not contain world-desktop");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&extracted, std::fs::Permissions::from_mode(0o755))?;
        }
        let staged = parent.join(format!(".world-desktop.new.{}", std::process::id()));
        std::fs::copy(&extracted, &staged)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        }
        if let Err(e) = std::fs::rename(&staged, &dest) {
            let _ = std::fs::remove_file(&staged);
            return Err(e).with_context(|| format!("failed to replace {}", dest.display()));
        }
        Ok(dest)
    } else {
        bail!("unsupported OS for desktop update: {os_slug}");
    }
}

fn allow_unverified_update() -> bool {
    std::env::var("WORLD_ALLOW_UNVERIFIED_UPDATE")
        .ok()
        .is_some_and(|v| is_truthy(&v))
}

/// Parse a standard shasum -a 256 / sha256sum manifest and return the 64-char hex digest
/// for asset_name (handling optional leading * or ./ path prefixes).
pub fn parse_sha256_manifest(manifest: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim().trim_start_matches("./");
    for raw_line in manifest.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?.trim();
        let file = parts.next()?.trim().trim_start_matches('*').trim_start_matches("./");
        let base = Path::new(file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(file);
        if (file == target || base == target) && is_valid_sha256_hex(hash) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Compute the SHA-256 hex digest of path using system sha256sum or shasum (zero crate deps).
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let output = if command_exists("sha256sum") {
        Command::new("sha256sum")
            .arg(path)
            .output()
            .context("failed to execute sha256sum")?
    } else if command_exists("shasum") {
        Command::new("shasum")
            .args(["-a", "256"])
            .arg(path)
            .output()
            .context("failed to execute shasum")?
    } else {
        bail!("neither sha256sum nor shasum found on PATH to verify update checksum");
    };
    if !output.status.success() {
        bail!(
            "checksum tool failed for {} (exit {})",
            path.display(),
            output.status
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let digest = stdout
        .split_whitespace()
        .next()
        .map(str::trim)
        .unwrap_or("");
    if !is_valid_sha256_hex(digest) {
        bail!("unexpected SHA-256 output for {}: {:?}", path.display(), stdout.trim());
    }
    Ok(digest.to_ascii_lowercase())
}

/// Verify a downloaded release archive against SHA256SUMS.txt (or <asset>.sha256).
/// Fails closed unless WORLD_ALLOW_UNVERIFIED_UPDATE=1 is explicitly set.
fn verify_release_checksum(
    tag: &str,
    asset: &str,
    archive_path: &Path,
    tmp_root: &Path,
    json_mode: bool,
) -> Result<()> {
    let sums_path = tmp_root.join("SHA256SUMS.txt");
    let sums_url = format!(
        "https://github.com/{}/releases/download/{tag}/SHA256SUMS.txt",
        repo()
    );
    let mut manifest_text: Option<String> = None;

    if sums_path.is_file() || download_file(&sums_url, &sums_path, 30).is_ok() {
        if let Ok(raw) = std::fs::read_to_string(&sums_path) {
            manifest_text = Some(raw);
        }
    }

    let mut expected = manifest_text
        .as_deref()
        .and_then(|m| parse_sha256_manifest(m, asset));

    if expected.is_none() {
        let per_asset_path = tmp_root.join(format!("{asset}.sha256"));
        let per_asset_url = format!(
            "https://github.com/{}/releases/download/{tag}/{asset}.sha256",
            repo()
        );
        if download_file(&per_asset_url, &per_asset_path, 30).is_ok() {
            if let Ok(raw) = std::fs::read_to_string(&per_asset_path) {
                expected = parse_sha256_manifest(&raw, asset);
            }
        }
    }

    let Some(expected_hash) = expected else {
        if allow_unverified_update() {
            if !json_mode {
                eprintln!(
                    "Warning: SHA-256 checksum unavailable for {asset}; proceeding because WORLD_ALLOW_UNVERIFIED_UPDATE=1"
                );
            }
            return Ok(());
        }
        bail!(
            "could not verify SHA-256 checksum for {asset} (missing from SHA256SUMS.txt and {asset}.sha256; set WORLD_ALLOW_UNVERIFIED_UPDATE=1 to override)"
        );
    };

    let actual_hash = compute_file_sha256(archive_path)?;
    if actual_hash != expected_hash {
        bail!(
            "SHA-256 checksum mismatch for {asset}: expected {expected_hash}, got {actual_hash} (refusing to install)"
        );
    }
    Ok(())
}

fn find_world_binary(dir: &Path) -> Option<PathBuf> {
    find_binary_in_dir(dir, "world")
}

fn find_binary_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let candidate = p.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering() {
        assert!(is_newer("0.2.5", "0.2.4"));
        assert!(is_newer("v0.3.0", "0.2.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.2.5", "0.2.5-rc1"));
        assert!(!is_newer("0.2.4", "0.2.4"));
        assert!(!is_newer("0.2.3", "0.2.4"));
        assert!(!is_newer("0.2.5-rc1", "0.2.5"));
        assert!(!is_newer("invalid", "0.2.4"));
    }

    #[test]
    fn extract_tag_parses_github_redirects() {
        assert_eq!(
            extract_tag_from_url("https://github.com/abhi-arya1/world/releases/tag/v0.2.5"),
            Some("0.2.5".to_string())
        );
        assert_eq!(
            extract_tag_from_url("https://github.com/abhi-arya1/world/releases/tag/v1.2.3?foo=1"),
            Some("1.2.3".to_string())
        );
        assert_eq!(
            extract_tag_from_url("https://github.com/abhi-arya1/world/releases"),
            None
        );
    }

    #[test]
    fn env_toggles_behave() {
        assert!(is_falsy("0"));
        assert!(is_falsy("false"));
        assert!(is_falsy("OFF"));
        assert!(is_falsy("no"));
        assert!(!is_falsy("1"));
        assert!(is_truthy("1"));
        assert!(is_truthy("true"));
        assert!(is_truthy("YES"));
        assert!(!is_truthy("0"));
    }

    #[test]
    fn parse_and_compute_sha256_checksum() {
        let manifest = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  world-v0.4.2-linux-x86_64.tar.gz\n\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *./World-v0.4.2-darwin-arm64.zip\n\
not-a-hash  broken.tar.gz\n";
        assert_eq!(
            parse_sha256_manifest(manifest, "world-v0.4.2-linux-x86_64.tar.gz").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            parse_sha256_manifest(manifest, "World-v0.4.2-darwin-arm64.zip").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(parse_sha256_manifest(manifest, "broken.tar.gz"), None);
        assert_eq!(parse_sha256_manifest(manifest, "missing.tar.gz"), None);

        // Verify real SHA-256 computation against known empty-file digest
        let tmp = std::env::temp_dir().join(format!("world-sha-test-{}", std::process::id()));
        std::fs::write(&tmp, b"").unwrap();
        let digest = compute_file_sha256(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            digest,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
