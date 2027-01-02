//! macOS TCC permission inspection, Full Disk Access detection, responsible-process
//! attribution, and World.app bundle discovery.
//!
//! Why responsible-process attribution matters:
//! macOS TCC evaluates permissions against the *responsible process* of the daemon
//! (via `responsibility_get_pid_responsible_for_pid`), NOT necessarily the child binary.
//! When `world server start` is launched via setsid() inside Terminal/Ghostty/Rex,
//! TCC charges that parent app instead of World.app. Running via LaunchAgent pointing at
//! `/Applications/World.app/Contents/MacOS/world` (with `AssociatedBundleIdentifiers`)
//! ensures TCC always attributes World to `dev.abhia.world` permanently.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::platform::{PermissionPromptReport, TccIdentity};

use super::ffi::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AutoreleasePool, CFDictionaryCreate,
    CFStringRef, CFTypeRef, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, CfOwned,
    kAXTrustedCheckOptionPrompt, kCFAllocatorDefault, kCFBooleanTrue,
    kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
};

pub const WORLD_BUNDLE_ID: &str = "dev.abhia.world";

unsafe extern "C" {
    fn responsibility_get_pid_responsible_for_pid(pid: c_int) -> c_int;
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
}

/// Snapshot of macOS TCC permission states without triggering any UI dialogs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PermissionState {
    pub screen_recording: bool,
    pub accessibility: bool,
    pub full_disk_access: bool,
}

/// Read current macOS TCC permissions (Screen Recording, Accessibility, Full Disk Access)
/// without triggering any system prompts.
pub fn check_permissions() -> PermissionState {
    let screen_recording = unsafe { CGPreflightScreenCaptureAccess() };
    let accessibility = unsafe { AXIsProcessTrusted() != 0 };
    let full_disk_access = check_full_disk_access();
    PermissionState { screen_recording, accessibility, full_disk_access }
}

/// Non-destructively check whether this process has macOS Full Disk Access (FDA).
///
/// Opens a known TCC-protected file or directory (never prompts; returns EPERM/EACCES
/// when FDA is absent, succeeds when FDA is granted). Checks multiple standard macOS
/// paths so it works reliably across fresh and aged user accounts.
pub fn check_full_disk_access() -> bool {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    let mut file_probes: Vec<PathBuf> = Vec::with_capacity(4);
    if let Some(ref h) = home {
        file_probes.push(h.join("Library/Application Support/com.apple.TCC/TCC.db"));
        file_probes.push(h.join("Library/Safari/Bookmarks.plist"));
        file_probes.push(h.join("Library/Messages/chat.db"));
    }
    file_probes.push(PathBuf::from("/Library/Application Support/com.apple.TCC/TCC.db"));

    for p in &file_probes {
        match std::fs::File::open(p) {
            Ok(_) => return true,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return false,
            Err(_) => continue, // NotFound -> try next standard TCC-protected target
        }
    }

    if let Some(ref h) = home {
        for dir in [h.join("Library/Mail"), h.join("Library/Safari"), h.join("Library/Messages")] {
            match std::fs::read_dir(&dir) {
                Ok(_) => return true,
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return false,
                Err(_) => continue,
            }
        }
    }

    false
}

/// Inspect which process macOS TCC attributes this process (or `target_pid`) to.
pub fn current_tcc_identity() -> Option<TccIdentity> {
    tcc_identity_for_pid(std::process::id())
}

pub fn tcc_identity_for_pid(pid: u32) -> Option<TccIdentity> {
    let resp_raw = unsafe { responsibility_get_pid_responsible_for_pid(pid as c_int) };
    let resp_pid = if resp_raw > 0 { resp_raw as u32 } else { pid };
    let path = pid_executable_path(resp_pid)?;
    let (bundle_path, bundle_id, display_name) = describe_app_path(&path);
    let is_world_bundle = bundle_id.as_deref() == Some(WORLD_BUNDLE_ID);
    Some(TccIdentity {
        responsible_pid: resp_pid,
        path: bundle_path.unwrap_or(path),
        bundle_id,
        display_name,
        is_world_bundle,
    })
}

fn pid_executable_path(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; 4096];
    let len = unsafe { proc_pidpath(pid as c_int, buf.as_mut_ptr().cast::<c_void>(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    let cstr = unsafe { CStr::from_ptr(buf.as_ptr().cast::<c_char>()) };
    Some(cstr.to_string_lossy().into_owned())
}

/// Given an executable path like `/Applications/World.app/Contents/MacOS/world`,
/// extract the enclosing `.app` bundle path, `CFBundleIdentifier`, and human display name.
pub fn describe_app_path(exec_path: &str) -> (Option<String>, Option<String>, String) {
    if let Some(app_dir) = enclosing_app_bundle(Path::new(exec_path)) {
        let plist = app_dir.join("Contents/Info.plist");
        let bundle_id = read_plist_string(&plist, "CFBundleIdentifier");
        let name = read_plist_string(&plist, "CFBundleDisplayName")
            .or_else(|| read_plist_string(&plist, "CFBundleName"))
            .unwrap_or_else(|| {
                app_dir
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("App")
                    .to_string()
            });
        return (Some(app_dir.display().to_string()), bundle_id, name);
    }
    let name = Path::new(exec_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(exec_path)
        .to_string();
    (None, None, name)
}

/// Walk ancestors of `path` to find an enclosing `*.app` bundle directory.
pub fn enclosing_app_bundle(path: &Path) -> Option<PathBuf> {
    let mut cur = Some(path);
    while let Some(p) = cur {
        if p.extension().and_then(|e| e.to_str()) == Some("app") && p.is_dir() {
            return Some(p.to_path_buf());
        }
        cur = p.parent();
    }
    None
}

/// Locate the canonical installed `World.app` bundle (matching `CFBundleIdentifier = dev.abhia.world`).
pub fn find_world_app_bundle() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        let canon = exe.canonicalize().unwrap_or(exe);
        if let Some(app) = enclosing_app_bundle(&canon)
            && is_current_world_app(&app)
        {
            return Some(app);
        }
    }
    world_app_candidates()
        .into_iter()
        .find(|candidate| is_current_world_app(candidate))
}

/// Locate the preferred `world` executable to run as the daemon:
/// prefers `World.app/Contents/MacOS/world` when installed so LaunchAgent and TCC always
/// resolve to the signed app bundle rather than a bare binary.
pub fn preferred_daemon_executable() -> PathBuf {
    if let Some(app) = find_world_app_bundle() {
        let bin = app.join("Contents/MacOS/world");
        if bin.is_file() {
            return bin;
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok().or(Some(p)))
        .unwrap_or_else(|| PathBuf::from("world"))
}

/// Detect any legacy pre-v0.6.4 desktop `World.app` (`dev.abhia.world.desktop`) left behind
/// in `/Applications` or `~/Applications` that causes System Settings confusion.
pub fn find_legacy_world_apps() -> Vec<PathBuf> {
    let mut legacy = Vec::new();
    for candidate in world_app_candidates() {
        if !candidate.is_dir() {
            continue;
        }
        let plist = candidate.join("Contents/Info.plist");
        let id = read_plist_string(&plist, "CFBundleIdentifier");
        if matches!(id.as_deref(), Some("dev.abhia.world.desktop") | Some("dev.world.desktop"))
            || (id.is_some() && id.as_deref() != Some(WORLD_BUNDLE_ID))
        {
            legacy.push(candidate);
        }
    }
    legacy
}

fn world_app_candidates() -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("/Applications/World.app")];
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        out.push(PathBuf::from(home).join("Applications/World.app"));
    }
    out
}

fn is_current_world_app(app_dir: &Path) -> bool {
    if !app_dir.is_dir() || !app_dir.join("Contents/MacOS/world").is_file() {
        return false;
    }
    let plist = app_dir.join("Contents/Info.plist");
    read_plist_string(&plist, "CFBundleIdentifier").as_deref() == Some(WORLD_BUNDLE_ID)
}

fn read_plist_string(plist_path: &Path, key: &str) -> Option<String> {
    let raw = std::fs::read_to_string(plist_path).ok()?;
    let needle = format!("<key>{key}</key>");
    let idx = raw.find(&needle)?;
    let after = &raw[idx + needle.len()..];
    let s_start = after.find("<string>")? + "<string>".len();
    let rest = &after[s_start..];
    let s_end = rest.find("</string>")?;
    let val = rest[..s_end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// Trigger native macOS TCC permission dialogs for missing Accessibility & Screen Recording.
pub fn prompt_missing_permissions() -> PermissionPromptReport {
    let mut sr = unsafe { CGPreflightScreenCaptureAccess() };
    let mut ax = unsafe { AXIsProcessTrusted() != 0 };
    let fda = check_full_disk_access();
    let mut prompted_sr = false;
    let mut prompted_ax = false;

    if !sr {
        prompted_sr = true;
        sr = unsafe { CGRequestScreenCaptureAccess() };
    }

    if !ax {
        prompted_ax = true;
        let _pool = AutoreleasePool::new();
        unsafe {
            let key = kAXTrustedCheckOptionPrompt;
            let val = kCFBooleanTrue;
            let opts = CFDictionaryCreate(
                kCFAllocatorDefault,
                &key as *const CFStringRef as *const CFTypeRef,
                &val as *const CFTypeRef,
                1,
                (&kCFTypeDictionaryKeyCallBacks as *const u8).cast::<c_void>(),
                (&kCFTypeDictionaryValueCallBacks as *const u8).cast::<c_void>(),
            );
            if let Some(dict) = CfOwned::new(opts) {
                ax = AXIsProcessTrustedWithOptions(dict.as_ptr()) != 0;
            } else {
                ax = AXIsProcessTrusted() != 0;
            }
        }
    }

    PermissionPromptReport {
        screen_recording_granted: sr,
        accessibility_granted: ax,
        full_disk_access_granted: fda,
        prompted_screen_recording: prompted_sr,
        prompted_accessibility: prompted_ax,
    }
}

/// Open a specific macOS System Settings -> Privacy & Security pane.
pub fn open_privacy_pane(pane: &str) {
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
    let _ = Command::new("/usr/bin/open")
        .arg(&url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}



/// Reveal `World.app` (or the daemon binary) in Finder so the user can drag-and-drop it
/// straight into System Settings -> Full Disk Access with zero path hunting.
pub fn reveal_in_finder(path: &Path) {
    let _ = Command::new("/usr/bin/open")
        .args(["-R", &path.display().to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Remove stale TCC entries for retired pre-v0.6.4 bundle IDs so System Settings
/// only shows the single current `World` (`dev.abhia.world`) entry. Never touches
/// `dev.abhia.world` itself.
pub fn reset_legacy_tcc_entries() {
    for legacy_id in [
        "dev.abhia.world.desktop",
        "dev.abhi.world.app",
        "dev.world.desktop",
    ] {
        let _ = Command::new("/usr/bin/tccutil")
            .args(["reset", "All", legacy_id])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}
