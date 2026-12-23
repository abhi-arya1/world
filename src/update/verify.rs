//! SHA-256 release manifest parsing and file checksum verification.
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

use super::check::{command_exists, download_file, is_truthy, repo};

pub(super) fn allow_unverified_update() -> bool {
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

pub(super) fn is_valid_sha256_hex(s: &str) -> bool {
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
pub(super) fn verify_release_checksum(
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

