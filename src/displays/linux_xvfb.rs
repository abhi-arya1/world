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

pub(super) fn alloc_free_tcp_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .ok()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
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
        // Give the WM a short beat to claim the screen or fail fast
        std::thread::sleep(Duration::from_millis(80));
        if matches!(child.try_wait(), Ok(Some(_))) {
            continue;
        }
        return Some(child);
    }
    None
}

/// Launch a URL (via managed Chrome with CDP + persistent display profile) or shell command
/// inside a Linux virtual display. Returns `(spawned_pid, cdp_ready)`.
pub(super) fn launch_linux_in_display(
    g: &mut DisplayInstance,
    target: &str,
    w: u32,
    h: u32,
) -> Result<(Option<u32>, bool)> {
    let display_ref = g.info.display_ref.clone();
    let is_url = target.starts_with("http://") || target.starts_with("https://");

    if is_url {
        // Fast path: if managed Chrome is already running on this display's CDP port, navigate directly
        if let Some(port) = g.info.cdp_port {
            if crate::platform::cdp::open_url(port, target).is_ok() {
                return Ok((None, true));
            }
        }
    }

    let mut is_chromium = false;
    let mut cmd = if is_url {
        let browser = which_bin("google-chrome")
            .or_else(|| which_bin("chromium"))
            .or_else(|| which_bin("chromium-browser"))
            .or_else(|| which_bin("firefox"))
            .ok_or_else(|| anyhow!("no browser binary found in PATH"))?;
        let mut c = Command::new(&browser);
        if browser.contains("chrome") || browser.contains("chromium") {
            is_chromium = true;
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
            ]);
            if let Some(port) = g.info.cdp_port {
                c.arg(format!("--remote-debugging-port={port}"));
            }
            if let Some(proxy_port) = g.info.egress_proxy_port {
                c.arg(format!("--proxy-server=http://127.0.0.1:{proxy_port}"));
            }
            c.arg(target);
        } else {
            c.arg(target);
        }
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", target]);
        c
    };

    if let Some(proxy_port) = g.info.egress_proxy_port {
        let proxy_url = format!("http://127.0.0.1:{proxy_port}");
        cmd.env("HTTP_PROXY", &proxy_url)
            .env("HTTPS_PROXY", &proxy_url)
            .env("http_proxy", &proxy_url)
            .env("https_proxy", &proxy_url)
            .env("ALL_PROXY", &proxy_url)
            .env("NO_PROXY", "");
    }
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

    let cdp_ready = if is_chromium {
        if let Some(port) = g.info.cdp_port {
            crate::platform::cdp::wait_for_port(port, Duration::from_secs(3))
        } else {
            false
        }
    } else {
        false
    };

    Ok((Some(pid), cdp_ready))
}

