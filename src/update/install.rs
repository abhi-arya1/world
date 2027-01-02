//! CLI / macOS World.app download, SHA-256 verification, and atomic replacement (world update).
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::check::{
    download_file, is_newer, lookup_latest_version, normalize_version, platform_slugs, repo,
    write_cache,
};
use super::verify::verify_release_checksum;
use super::{CURRENT_VERSION, UpdateReport};
use crate::config;

/// Run `world update [--check] [--version TAG] [--force]`.
pub fn run_update(
    check_only: bool,
    target_version: Option<String>,
    force: bool,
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
            message: Some(if newer {
                format!("update available: v{CURRENT_VERSION} -> v{resolved_latest}")
            } else {
                format!("already up to date (v{CURRENT_VERSION})")
            }),
        };
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else if newer {
            println!("world v{resolved_latest} is available (current: v{CURRENT_VERSION}). Run 'world update' to install.");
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

    let asset = format!("world-{tag}-{os_slug}-{arch_slug}.tar.gz");
    let url = format!("https://github.com/{}/releases/download/{tag}/{asset}", repo());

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

    #[cfg(target_os = "macos")]
    let install_path = if let Some(extracted_app) = find_app_bundle_in_dir(&extract_dir, "World.app") {
        install_macos_app_bundle(&extracted_app)?
    } else {
        install_bare_binaries(&extract_dir)?
    };

    #[cfg(not(target_os = "macos"))]
    let install_path = install_bare_binaries(&extract_dir)?;

    let _ = write_cache(&resolved_latest);
    drop(cleanup);

    let report = UpdateReport {
        ok: true,
        current: CURRENT_VERSION.to_string(),
        latest: Some(resolved_latest.clone()),
        update_available: true,
        updated: true,
        installed_path: Some(install_path.display().to_string()),
        message: Some(format!("updated world v{CURRENT_VERSION} -> v{resolved_latest}")),
    };

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Updated world v{CURRENT_VERSION} -> v{resolved_latest} ({})",
            install_path.display()
        );
        println!("Run 'world server restart' to restart any running daemon on the new version.");
    }

    Ok(())
}

fn install_bare_binaries(extract_dir: &Path) -> Result<PathBuf> {
    let current_exe = std::env::current_exe().context("could not locate current world executable")?;
    let install_path = std::fs::canonicalize(&current_exe).unwrap_or(current_exe);
    let parent_dir = install_path
        .parent()
        .context("executable has no parent directory")?;

    let extracted_bin = find_binary_in_dir(extract_dir, "world")
        .context("downloaded archive did not contain a 'world' binary")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&extracted_bin, std::fs::Permissions::from_mode(0o755))?;
    }

    verify_world_binary(&extracted_bin)?;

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
    if let Some(extracted_tsnet) = find_binary_in_dir(extract_dir, "world-tsnet") {
        let tsnet_dest = parent_dir.join("world-tsnet");
        let tsnet_staged = parent_dir.join(format!(".world-tsnet.new.{}", std::process::id()));
        if std::fs::copy(&extracted_tsnet, &tsnet_staged).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &tsnet_staged,
                    std::fs::Permissions::from_mode(0o755),
                );
            }
            if std::fs::rename(&tsnet_staged, &tsnet_dest).is_err() {
                let _ = std::fs::remove_file(&tsnet_staged);
            }
        }
    }
    Ok(install_path)
}

#[cfg(target_os = "macos")]
fn install_macos_app_bundle(extracted_app: &Path) -> Result<PathBuf> {
    let inner_bin = extracted_app.join("Contents/MacOS/world");
    if !inner_bin.is_file() {
        bail!("downloaded World.app is missing Contents/MacOS/world");
    }
    verify_world_binary(&inner_bin)?;

    // Strip any quarantine xattrs so Gatekeeper/taskgated never blocks the updated bundle.
    let _ = Command::new("xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(extracted_app)
        .status();

    let target_app = choose_macos_app_destination()?;
    let target_parent = target_app
        .parent()
        .context("World.app destination has no parent directory")?;
    std::fs::create_dir_all(target_parent)?;

    let staged = target_parent.join(format!(".World.app.new.{}", std::process::id()));
    let backup = target_parent.join(format!(".World.app.old.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&backup);

    // Use ditto so symlinks, permissions, and _CodeSignature sealed resources are preserved intact.
    let ditto_st = Command::new("/usr/bin/ditto")
        .arg(extracted_app)
        .arg(&staged)
        .status()
        .context("failed to run ditto to stage World.app")?;
    if !ditto_st.success() {
        let _ = std::fs::remove_dir_all(&staged);
        bail!(
            "cannot write World.app to {} (ditto exited with {ditto_st})",
            target_parent.display()
        );
    }

    let had_existing = target_app.exists();
    if had_existing {
        std::fs::rename(&target_app, &backup).with_context(|| {
            let _ = std::fs::remove_dir_all(&staged);
            format!("failed to back up existing {}", target_app.display())
        })?;
    }
    if let Err(e) = std::fs::rename(&staged, &target_app) {
        if had_existing {
            let _ = std::fs::rename(&backup, &target_app);
        }
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e).with_context(|| {
            format!("failed to move updated World.app into {}", target_app.display())
        });
    }
    if had_existing {
        let _ = std::fs::remove_dir_all(&backup);
    }

    // Keep ~/.world/bin/{world,world-tsnet} and ~/.local/bin/world pointing at the bundle.
    refresh_macos_symlinks(&target_app);
    Ok(target_app)
}

#[cfg(target_os = "macos")]
fn choose_macos_app_destination() -> Result<PathBuf> {
    if let Some(existing) = crate::platform::find_world_app_bundle() {
        return Ok(existing);
    }
    let sys_apps = PathBuf::from("/Applications");
    let probe = sys_apps.join(format!(".world-write-test.{}", std::process::id()));
    if std::fs::write(&probe, b"").is_ok() {
        let _ = std::fs::remove_file(&probe);
        return Ok(sys_apps.join("World.app"));
    }
    let home = std::env::var("HOME").context("HOME not set")?;
    Ok(PathBuf::from(home).join("Applications/World.app"))
}

#[cfg(target_os = "macos")]
fn refresh_macos_symlinks(app_bundle: &Path) {
    let Ok(home) = std::env::var("HOME") else {
        return;
    };
    let home = PathBuf::from(home);
    let bin_dir = home.join(".world/bin");
    let _ = std::fs::create_dir_all(&bin_dir);
    let target_world = app_bundle.join("Contents/MacOS/world");
    let link_world = bin_dir.join("world");
    let _ = replace_symlink(&target_world, &link_world);

    let target_tsnet = app_bundle.join("Contents/MacOS/world-tsnet");
    if target_tsnet.is_file() {
        let _ = replace_symlink(&target_tsnet, &bin_dir.join("world-tsnet"));
    }

    let local_bin = home.join(".local/bin");
    if local_bin.is_dir() {
        let local_world = local_bin.join("world");
        if std::fs::symlink_metadata(&local_world)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            let _ = replace_symlink(&link_world, &local_world);
        }
    }
}

#[cfg(target_os = "macos")]
fn replace_symlink(target: &Path, link: &Path) -> Result<()> {
    if std::fs::symlink_metadata(link).is_ok() {
        let _ = std::fs::remove_file(link);
    }
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

fn verify_world_binary(bin: &Path) -> Result<()> {
    let ver_out = Command::new(bin)
        .arg("--version")
        .output()
        .context("failed to execute downloaded world binary")?;
    if !ver_out.status.success() {
        bail!("downloaded binary failed --version check");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn find_app_bundle_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_dir() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if p.file_name().and_then(|s| s.to_str()) == Some(name) {
                return Some(p);
            }
            if let Some(found) = find_app_bundle_in_dir(&p, name) {
                return Some(found);
            }
        }
    }
    None
}

fn find_binary_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_binary_in_dir(&p, name) {
                return Some(found);
            }
        } else if p.is_file() && p.file_name().and_then(|s| s.to_str()) == Some(name) {
            return Some(p);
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
