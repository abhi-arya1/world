//! CLI binary download, SHA-256 verification, and atomic replacement (world update).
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

    let extracted_bin = find_binary_in_dir(&extract_dir, "world")
        .context("downloaded archive did not contain a 'world' binary")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&extracted_bin, std::fs::Permissions::from_mode(0o755))?;
    }

    let ver_out = Command::new(&extracted_bin)
        .arg("--version")
        .output()
        .context("failed to execute downloaded world binary")?;
    if !ver_out.status.success() {
        bail!("downloaded binary failed --version check");
    }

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
        println!("Note: if a background server is running, restart it with 'world server stop && world server start'.");
    }

    Ok(())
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
