//! Linux URL and application launching (CDP-aware browser reuse + desktop launchers).

use super::Platform;
use crate::platform::{cdp, DesktopDriver};
use anyhow::{Context, Result, bail, ensure};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

impl Platform {
    /// Inspect windows already running on this X11 display; if one is a Chromium-family
    /// browser, construct a Command that opens `url` in that exact browser profile.
    fn build_existing_browser_open_cmd(&self, url: &str) -> Option<Command> {
        let (_, wins) = self.windows().ok()?;
        for w in wins {
            let app_lc = w.app.to_ascii_lowercase();
            let is_chromium = app_lc.contains("chrome")
                || app_lc.contains("chromium")
                || app_lc.contains("brave")
                || app_lc.contains("msedge")
                || app_lc.contains("vivaldi");
            if !is_chromium || w.pid == 0 {
                continue;
            }
            let raw = std::fs::read(format!("/proc/{}/cmdline", w.pid)).ok()?;
            let args: Vec<String> = raw
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect();
            let bin = args.first()?.clone();
            if bin.is_empty() || !std::path::Path::new(&bin).exists() {
                continue;
            }
            let mut user_data_dir: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                if let Some(val) = args[i].strip_prefix("--user-data-dir=") {
                    user_data_dir = Some(val.to_string());
                    break;
                } else if args[i] == "--user-data-dir" && i + 1 < args.len() {
                    user_data_dir = Some(args[i + 1].clone());
                    break;
                }
                i += 1;
            }
            let mut c = Command::new(&bin);
            if let Some(dir) = user_data_dir {
                c.arg(format!("--user-data-dir={dir}"));
            }
            c.arg("--new-tab").arg(url);
            return Some(c);
        }
        None
    }

    /// Fallback when xdg-open fails (e.g. headless Linux VM with no default HTTPS handler):
    /// find an installed browser binary on PATH or common Chrome-for-Testing locations.
    fn build_fallback_browser_open_cmd(&self, url: &str) -> Option<(String, Command)> {
        let candidates = [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "brave-browser",
            "firefox",
        ];
        let path_env = std::env::var("PATH").unwrap_or_default();
        for name in candidates {
            for dir in path_env.split(':').filter(|d| !d.is_empty()) {
                let p = std::path::Path::new(dir).join(name);
                if p.is_file() {
                    let mut c = Command::new(&p);
                    c.arg(url);
                    return Some((name.to_string(), c));
                }
            }
        }
        None
    }
}


impl Platform {
    pub(super) fn open_target(&self, target: &str) -> Result<String> {
        let t = target.trim();
        ensure!(!t.is_empty(), "open target cannot be empty");
        let is_http = t.starts_with("http://") || t.starts_with("https://");
        let is_url = t.contains("://");
        let is_path = t.starts_with('/') || t.starts_with('~') || t.starts_with("./");
        let expanded = if let Some(rest) = t.strip_prefix("~/") {
            let home = std::env::var("HOME").unwrap_or_default();
            format!("{home}/{rest}")
        } else {
            t.to_string()
        };

        let configure_env = |c: &mut Command| {
            c.env("DISPLAY", &self.display)
                .env_remove("WAYLAND_DISPLAY")
                .env("GDK_BACKEND", "x11")
                .env("QT_QPA_PLATFORM", "xcb")
                .env("GTK_MODULES", "gail:atk-bridge")
                .env("SAL_USE_VCLPLUGIN", "gtk3")
                .env("QT_ACCESSIBILITY", "1")
                .env("ACCESSIBILITY_ENABLED", "1")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped());
        };

        let spawn_and_check_fast_fail = |mut c: Command, label: &str| -> Result<()> {
            configure_env(&mut c);
            let mut child = c.spawn().with_context(|| format!("failed to launch {label}"))?;
            // Poll briefly (up to 300ms) so fast-failing launchers like xdg-open without a default
            // handler fail immediately instead of burning a 12s --wait timeout.
            let check_deadline = Instant::now() + Duration::from_millis(300);
            while Instant::now() < check_deadline {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        if status.success() {
                            return Ok(());
                        }
                        let mut err_buf = String::new();
                        if let Some(mut se) = child.stderr.take() {
                            use std::io::Read;
                            let _ = se.read_to_string(&mut err_buf);
                        }
                        let detail = err_buf.trim();
                        if detail.is_empty() {
                            bail!("{label} exited with status {status}");
                        } else {
                            bail!("{label} exited with status {status}: {detail}");
                        }
                    }
                    Ok(None) => thread::sleep(Duration::from_millis(20)),
                    Err(_) => break,
                }
            }
            let stderr_pipe = child.stderr.take();
            let _ = thread::Builder::new()
                .name("world-open-reap".into())
                .spawn(move || {
                    if let Some(mut se) = stderr_pipe {
                        let _ = std::io::copy(&mut se, &mut std::io::sink());
                    }
                    let _ = child.wait();
                });
            Ok(())
        };

        if is_http {
            // Optional zero-config Chrome CDP fast path: if a Chromium browser on this display/machine
            // exposes --remote-debugging-port, open tabs via /json/new so SingletonLock never blocks.
            if let Some(port) = self.cdp_port {
                if let Ok(msg) = cdp::open_url(port, &expanded) {
                    return Ok(msg);
                }
            }
            if let Ok((active, wins)) = self.windows() {
                if let Some(port) = self.resolve_cdp_port(active.as_ref().map(|w| w.pid), &wins) {
                    if let Ok(msg) = cdp::open_url(port, &expanded) {
                        return Ok(msg);
                    }
                }
            }
            if let Some(c) = self.build_existing_browser_open_cmd(&expanded) {
                spawn_and_check_fast_fail(c, &format!("existing browser for {t:?}"))?;
                return Ok(format!("opened {t}"));
            }
            let mut xdg = Command::new("xdg-open");
            xdg.arg(&expanded);
            match spawn_and_check_fast_fail(xdg, &format!("xdg-open {t:?}")) {
                Ok(()) => return Ok(format!("opened {t}")),
                Err(xdg_err) => {
                    if let Some((bin_name, c)) = self.build_fallback_browser_open_cmd(&expanded) {
                        spawn_and_check_fast_fail(c, &format!("{bin_name} {t:?}"))?;
                        return Ok(format!("opened {t} via {bin_name}"));
                    }
                    return Err(xdg_err.context("no default HTTPS handler or installed browser found"));
                }
            }
        } else if is_url || is_path {
            let mut c = Command::new("xdg-open");
            c.arg(&expanded);
            spawn_and_check_fast_fail(c, &format!("xdg-open {t:?}"))?;
            Ok(format!("opened {t}"))
        } else {
            let mut parts = t.split_whitespace();
            let bin = parts.next().context("empty command")?;
            let mut c = Command::new(bin);
            c.args(parts);
            spawn_and_check_fast_fail(c, bin)?;
            Ok(format!("opened {t}"))
        }
    }

}
