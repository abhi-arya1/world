//! Self-updater (world update) and ultra-fast, zero-overhead background update check.

mod check;
mod install;
mod verify;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

#[allow(unused_imports)]
pub use check::{
    auto_update_disabled, cache_path, extract_tag_from_url, is_newer, lookup_latest_version,
    maybe_notify_update, normalize_version, parse_semver, read_cache, repo, run_background_check,
    write_cache,
};
pub use install::run_update;
#[allow(unused_imports)]
pub use verify::{compute_file_sha256, parse_sha256_manifest};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(super) const DEFAULT_REPO: &str = "abhi-arya1/world";
pub(super) const CACHE_TTL_SECS: u64 = 6 * 3600; // 6 hours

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
