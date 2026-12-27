use super::DisplayInstance;
use anyhow::{Context, Result, anyhow};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub(super) fn which_bin(name: &str) -> Option<String> {
    let out = Command::new("which").arg(name).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

/// Spawn a lightweight EWMH window manager inside the given Xvfb display, trying candidates
/// in priority order. Returns `None` gracefully if no supported WM is installed.
pub(super) fn spawn_linux_wm(display_ref: &str) -> Option<Child> {
    const CANDIDATES: &[(&str, &[&str])] = &[
        ("openbox", &[]),
        ("fluxbox", &[]),
        ("xfwm4", &["--compositor=off"]),
        ("metacity", &[]),
        ("icewm", &[]),
    ];
    for (bin, args) in CANDIDATES {
        let Some(path) = which_bin(bin) else { continue };
        let Ok(mut child) = Command::new(path)
            .args(*args)
            .env("DISPLAY", display_ref)
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        std::thread::sleep(Duration::from_millis(80));
        if matches!(child.try_wait(), Ok(Some(_))) {
            continue;
        }
        return Some(child);
    }
    None
}

/// Launch a URL (via isolated browser profile) or shell command inside a Linux virtual display.
pub(super) fn launch_linux_in_display(
    g: &mut DisplayInstance,
    target: &str,
    w: u32,
    h: u32,
) -> Result<u32> {
    let display_ref = g.info.display_ref.clone();
    let is_url = target.starts_with("http://") || target.starts_with("https://");

    let mut cmd = if is_url {
        let browser = which_bin("google-chrome")
            .or_else(|| which_bin("chromium"))
            .or_else(|| which_bin("chromium-browser"))
            .or_else(|| which_bin("firefox"))
            .ok_or_else(|| anyhow!("no browser binary found in PATH"))?;
        let mut c = Command::new(&browser);
        if browser.contains("chrome") || browser.contains("chromium") {
            let _ = std::fs::create_dir_all(&g.chrome_profile_dir);
            let profile = g.chrome_profile_dir.to_string_lossy().into_owned();
            c.args([
                &format!("--user-data-dir={profile}"),
                "--password-store=basic",
                "--use-mock-keychain",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-gpu",
                "--disable-dev-shm-usage",
                "--use-gl=angle",
                "--use-angle=swiftshader-webgl",
                "--enable-unsafe-swiftshader",
                "--window-position=0,0",
                &format!("--window-size={w},{h}"),
                "--new-window",
                target,
            ]);
        } else {
            c.arg(target);
        }
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", target]);
        c
    };

    cmd.env("DISPLAY", &display_ref)
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let child = cmd
        .spawn()
        .with_context(|| format!("failed to open {target:?} in {display_ref}"))?;
    let pid = child.id();
    g.spawned_pids.push(pid);
    Ok(pid)
}
