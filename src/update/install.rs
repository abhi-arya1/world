//! CLI binary and desktop app download/extraction/installation (world update).
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::check::{
    download_file, is_newer, lookup_latest_version, normalize_version, platform_slugs, repo,
    write_cache,
};
use super::verify::verify_release_checksum;
use crate::config;
use super::{CURRENT_VERSION, UpdateReport};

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

