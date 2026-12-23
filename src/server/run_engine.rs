use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use super::{CoordMapper, LastView, collect_inline_ax};
use crate::platform::DesktopDriver;
use crate::types::{
    ControlInfo, ExecRequest, ExecResponse, FileReadResponse, FileWriteRequest,
    FileWriteResponse, MAX_TRANSFER_BYTES, RunRequest, RunResponse, Step, StepResult, WindowInfo,
};

fn step_name(s: &Step) -> &'static str {
    match s {
        Step::Click { .. } => "click",
        Step::Move { .. } => "move",
        Step::Drag { .. } => "drag",
        Step::Scroll { .. } => "scroll",
        Step::Key { .. } => "key",
        Step::KeyHold { .. } => "key_hold",
        Step::Type { .. } => "type",
        Step::Paste { .. } => "paste",
        Step::PasteLines { .. } => "paste_lines",
        Step::Open { .. } => "open",
        Step::Focus { .. } => "focus",
        Step::WebFill { .. } => "web_fill",
        Step::WebClick { .. } => "web_click",
        Step::WebWait { .. } => "web_wait",
        Step::Press { .. } => "press",
        Step::AxFill { .. } => "fill",
        Step::Expect { .. } => "expect",
        Step::Sleep { .. } => "sleep",
        Step::Settle { .. } => "settle",
        Step::Wait { .. } => "wait",
    }
}

fn is_input_step(s: &Step) -> bool {
    matches!(
        s,
        Step::Click { .. }
            | Step::Move { .. }
            | Step::Drag { .. }
            | Step::Scroll { .. }
            | Step::Key { .. }
            | Step::KeyHold { .. }
            | Step::Type { .. }
            | Step::Paste { .. }
            | Step::PasteLines { .. }
            | Step::WebFill { .. }
            | Step::WebClick { .. }
            | Step::Press { .. }
            | Step::AxFill { .. }
    )
}

fn check_focus_guard(
    driver: &dyn DesktopDriver,
    expect_window: Option<&str>,
    expect_app: Option<&str>,
) -> Result<()> {
    if expect_window.is_none() && expect_app.is_none() {
        return Ok(());
    }
    let (active, _) = driver.windows()?;
    let Some(a) = active else {
        bail!("focus_changed: no active window");
    };
    if let Some(w) = expect_window {
        let lc = w.to_ascii_lowercase();
        if !a.title.to_ascii_lowercase().contains(&lc) && !a.app.to_ascii_lowercase().contains(&lc) {
            bail!(
                "focus_changed: expected window matching {:?}, got {:?} ({})",
                w,
                a.title,
                a.app
            );
        }
    }
    if let Some(app) = expect_app {
        let lc = app.to_ascii_lowercase();
        if !a.app.to_ascii_lowercase().contains(&lc) {
            bail!(
                "focus_changed: expected app matching {:?}, got {} ({:?})",
                app,
                a.app,
                a.title
            );
        }
    }
    Ok(())
}

fn check_human_yield(driver: &dyn DesktopDriver, threshold_ms: Option<u64>) -> Result<()> {
    let Some(thresh) = threshold_ms else {
        return Ok(());
    };
    if let Some(p) = driver.pointer() {
        if p.buttons_down {
            bail!("human_yielded: mouse button is currently held down");
        }
        if let Some(idle) = p.hid_idle_ms {
            if idle < thresh {
                bail!("human_yielded: human input active ({idle}ms < {thresh}ms threshold)");
            }
        }
    }
    Ok(())
}

fn matches_open_target(win: &WindowInfo, target: &str, app_filter: Option<&str>) -> bool {
    let app_lc = win.app.to_ascii_lowercase();
    if let Some(f) = app_filter {
        return app_lc.contains(&f.to_ascii_lowercase());
    }
    let t = target.trim().to_ascii_lowercase();
    if t.starts_with("http://") || t.starts_with("https://") {
        // Opening a URL targets a browser, never a terminal/editor window whose title happens to mention the site.
        return app_lc.contains("chrome")
            || app_lc.contains("safari")
            || app_lc.contains("firefox")
            || app_lc.contains("arc")
            || app_lc.contains("brave")
            || app_lc.contains("edge")
            || app_lc.contains("helium")
            || app_lc.contains("browser");
    }
    true
}

fn win_matches(w: &WindowInfo, needle_lc: &str, app_lc: Option<&str>) -> bool {
    if let Some(al) = app_lc {
        if !w.app.to_ascii_lowercase().contains(al) {
            return false;
        }
    }
    w.title.to_ascii_lowercase().contains(needle_lc) || w.app.to_ascii_lowercase().contains(needle_lc)
}

fn is_browser_app(app: &str) -> bool {
    let app_lc = app.to_ascii_lowercase();
    app_lc.contains("chrome")
        || app_lc.contains("chromium")
        || app_lc.contains("safari")
        || app_lc.contains("firefox")
        || app_lc.contains("arc")
        || app_lc.contains("brave")
        || app_lc.contains("edge")
        || app_lc.contains("helium")
        || app_lc.contains("vivaldi")
        || app_lc.contains("browser")
}

fn wait_for_window(
    driver: &dyn DesktopDriver,
    needle: &str,
    app_filter: Option<&str>,
    exclude_id: Option<u32>,
    timeout_ms: u64,
) -> Result<String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(50, 30_000));
    let lc = needle.to_ascii_lowercase();
    let app_lc = app_filter.map(|s| s.to_ascii_lowercase());
    while Instant::now() < deadline {
        if let Ok((active, wins)) = driver.windows() {
            if let Some(a) = active {
                if exclude_id != Some(a.id) && win_matches(&a, &lc, app_lc.as_deref()) {
                    return Ok(format!("{} ({})", a.title, a.app));
                }
            }
            if let Some(w) = wins
                .into_iter()
                .find(|w| exclude_id != Some(w.id) && win_matches(w, &lc, app_lc.as_deref()))
            {
                return Ok(format!("{} ({})", w.title, w.app));
            }
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Err(anyhow!("timed out waiting for window matching {needle:?}"))
}

/// Smart post-open window wait:
/// - If wait_q is "__url__" (auto-inferred from wait:true on an http(s) URL), wait until a browser
///   window is active/changed title (or appears) without matching the raw URL string against page title.
/// - If target is an http(s) URL and wait_q looks like a raw URL/host:port, also accept a browser
///   title change so `world open http://127.0.0.1:8765 --wait 127.0.0.1:8765` never spuriously times out.
pub(super) fn wait_after_open(
    driver: &dyn DesktopDriver,
    target: &str,
    wait_q: &str,
    app_filter: Option<&str>,
    prev_active: Option<&WindowInfo>,
    timeout_ms: u64,
) -> Result<String> {
    let t_lc = target.trim().to_ascii_lowercase();
    let is_http = t_lc.starts_with("http://") || t_lc.starts_with("https://");
    let wait_trimmed = wait_q.trim();
    let is_auto_url = wait_trimmed == "__url__" || (is_http && (wait_trimmed.contains("://") || wait_trimmed.contains("127.0.0.1") || wait_trimmed.contains("localhost")));

    if is_auto_url {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(50, 30_000));
        let prev_title = prev_active.map(|w| w.title.clone());
        let prev_was_browser = prev_active.is_some_and(|w| is_browser_app(&w.app));
        let app_lc = app_filter.map(|s| s.to_ascii_lowercase());
        let mut seen_browser_at: Option<Instant> = None;
        while Instant::now() < deadline {
            if let Ok((active, wins)) = driver.windows() {
                if let Some(a) = active {
                    let app_ok = match &app_lc {
                        Some(al) => a.app.to_ascii_lowercase().contains(al),
                        None => is_browser_app(&a.app),
                    };
                    if app_ok {
                        let title_changed = prev_title.as_deref() != Some(a.title.as_str());
                        if !prev_was_browser || title_changed {
                            // If Chromium exposes CDP, wait for document.readyState === 'complete'
                            // (within remaining timeout, capped at 4s) so heavy SPAs finish mounting.
                            let rem_ms = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                            if crate::platform::cdp::is_chromium_app(&a.app) && rem_ms > 250 {
                                if let Some(port) = crate::platform::cdp::detect_port_for_windows(Some(a.pid), &wins) {
                                    let _ = crate::platform::cdp::wait_page_ready(port, Some(&a.title), rem_ms.min(4_000));
                                }
                            }
                            // Give the page a brief moment to finish first paint
                            std::thread::sleep(Duration::from_millis(200));
                            let title = driver
                                .windows()
                                .ok()
                                .and_then(|(act, _)| act)
                                .map(|w| format!("{} ({})", w.title, w.app))
                                .unwrap_or_else(|| format!("{} ({})", a.title, a.app));
                            return Ok(title);
                        }
                        if seen_browser_at.is_none() {
                            seen_browser_at = Some(Instant::now());
                        } else if seen_browser_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(900)) {
                            // Same-title reload or already on that page
                            return Ok(format!("{} ({})", a.title, a.app));
                        }
                    }
                }
                if seen_browser_at.is_none() {
                    if let Some(w) = wins.into_iter().find(|w| match &app_lc {
                        Some(al) => w.app.to_ascii_lowercase().contains(al),
                        None => is_browser_app(&w.app),
                    }) {
                        if !prev_was_browser || prev_title.as_deref() != Some(w.title.as_str()) {
                            return Ok(format!("{} ({})", w.title, w.app));
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        return Err(anyhow!("timed out waiting for browser window after opening {target:?}"));
    }

    let exclude_id = prev_active
        .filter(|a| !matches_open_target(a, target, app_filter))
        .map(|a| a.id);
    wait_for_window(driver, wait_q, app_filter, exclude_id, timeout_ms)
}

pub(super) fn expand_tilde(path: &str) -> PathBuf {
    let trimmed = path.trim();
    if trimmed == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

pub(super) async fn execute_shell(req: ExecRequest, display: Option<&str>) -> Result<ExecResponse> {
    use tokio::io::AsyncWriteExt;
    use tokio::process::Command;

    let t0 = Instant::now();
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| std::path::Path::new(s).is_file())
        .unwrap_or_else(|| "/bin/sh".to_string());

    let mut cmd = Command::new(&shell);
    // Use -c (and login-friendly PATH augmentation) so brew/local tools work out of the box on macOS & Linux
    let existing_path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let extra = format!("{home}/.world/bin:{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin");
    let merged_path = if existing_path.is_empty() {
        extra
    } else {
        format!("{existing_path}:{extra}")
    };
    cmd.arg("-c")
        .arg(&req.command)
        .env("PATH", merged_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(not(target_os = "linux"))]
    let _ = display;
    #[cfg(target_os = "linux")]
    {
        let resolved_display = display
            .map(str::to_string)
            .or_else(|| std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()));
        if let Some(d) = resolved_display {
            cmd.env("DISPLAY", d)
                .env_remove("WAYLAND_DISPLAY")
                .env("GDK_BACKEND", "x11")
                .env("QT_QPA_PLATFORM", "xcb")
                .env("GTK_MODULES", "gail:atk-bridge")
                .env("SAL_USE_VCLPLUGIN", "gtk3")
                .env("QT_ACCESSIBILITY", "1")
                .env("ACCESSIBILITY_ENABLED", "1");
        }
    }
    if req.stdin.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    } else {
        cmd.stdin(std::process::Stdio::null());
    }
    if let Some(ref cwd) = req.cwd {
        cmd.current_dir(expand_tilde(cwd));
    } else if !home.is_empty() {
        cmd.current_dir(&home);
    }

    let mut child = cmd.spawn().with_context(|| format!("failed to spawn shell {shell}"))?;
    if let Some(input) = req.stdin {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }
    }

    let timeout = Duration::from_millis(req.timeout_ms.clamp(250, 300_000));
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => {
            let code = out.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            #[cfg(unix)]
            if out.status.code().is_none() {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = out.status.signal() {
                    if !stderr.is_empty() && !stderr.ends_with('\n') {
                        stderr.push('\n');
                    }
                    stderr.push_str(&format!("terminated by signal {sig}"));
                }
            }
            Ok(ExecResponse {
                ok: out.status.success(),
                exit_code: code,
                stdout,
                stderr,
                timed_out: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
            })
        }
        Ok(Err(e)) => Err(e).context("shell process wait failed"),
        Err(_) => Ok(ExecResponse {
            ok: false,
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("command timed out after {}ms", timeout.as_millis()),
            timed_out: true,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        }),
    }
}

pub(super) fn read_file_b64(path: &str) -> Result<FileReadResponse> {
    let p = expand_tilde(path);
    let meta = std::fs::metadata(&p).with_context(|| format!("cannot stat {}", p.display()))?;
    ensure!(meta.is_file(), "{} is not a regular file", p.display());
    ensure!(
        meta.len() as usize <= MAX_TRANSFER_BYTES,
        "file {} exceeds {} MiB transfer limit",
        p.display(),
        MAX_TRANSFER_BYTES / (1024 * 1024)
    );
    let bytes = std::fs::read(&p).with_context(|| format!("failed to read {}", p.display()))?;
    Ok(FileReadResponse {
        ok: true,
        path: p.display().to_string(),
        size: bytes.len(),
        data_b64: B64.encode(&bytes),
    })
}

pub(super) fn write_file_b64(req: &FileWriteRequest) -> Result<FileWriteResponse> {
    let p = expand_tilde(&req.path);
    let bytes = B64.decode(&req.data_b64).context("invalid base64 data")?;
    ensure!(
        bytes.len() <= MAX_TRANSFER_BYTES,
        "payload exceeds {} MiB transfer limit",
        MAX_TRANSFER_BYTES / (1024 * 1024)
    );
    if req.mkdirs {
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create dir {}", parent.display()))?;
            }
        }
    }
    std::fs::write(&p, &bytes).with_context(|| format!("failed to write {}", p.display()))?;
    #[cfg(unix)]
    if let Some(m) = req.mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(m));
    }
    Ok(FileWriteResponse {
        ok: true,
        path: p.display().to_string(),
        size: bytes.len(),
    })
}

fn wait_for_ax(driver: &dyn DesktopDriver, needle: &str, timeout_ms: u64) -> Result<ControlInfo> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(50, 30_000));
    while Instant::now() < deadline {
        if let Ok((_, ctrls, _)) = driver.ax_controls(Some(needle), None) {
            if let Some(c) = ctrls.into_iter().find(|c| c.enabled) {
                return Ok(c);
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    Err(anyhow!("timed out waiting for AX control matching {needle:?}"))
}

/// Two-phase visual settle:
/// 1) If `before` is provided (sampled right before the batch ran), wait briefly for pixels to
///    actually change vs `before` (up to `change_wait_ms`) so apps/compositors that take 60-200ms
///    to repaint (LibreOffice Calc, Chrome, Electron) don't trigger a false "quiet" on stale pre-action pixels.
/// 2) Once the display has changed (or the change window expires for no-op inputs), wait until two
///    consecutive 45ms luma samples stabilize (< 0.25 mean diff) or `max_ms` elapses.
fn settle_visual(
    driver: &dyn DesktopDriver,
    max_ms: u64,
    min_initial_ms: u64,
    before: Option<&crate::platform::LumaSample>,
) -> u64 {
    if max_ms == 0 {
        return 0;
    }
    let settle_start = Instant::now();
    let cap = Duration::from_millis(max_ms.min(3000));

    // Phase 1: wait for first visible paint change if we have a pre-action frame.
    let mut saw_change = false;
    let mut prev: Option<crate::platform::LumaSample> = None;
    if let Some(base) = before {
        let change_cap = Duration::from_millis(min_initial_ms.max(240).min(max_ms).min(450));
        // Brief initial floor so XTest/CGEvent reaches the app before the first poll
        std::thread::sleep(Duration::from_millis(35.min(max_ms)));
        while settle_start.elapsed() < change_cap {
            if let Ok(Some(curr)) = driver.sample_luma() {
                if base.diff(&curr) >= 0.30 {
                    saw_change = true;
                    prev = Some(curr);
                    break;
                }
                prev = Some(curr);
            } else {
                break;
            }
            std::thread::sleep(Duration::from_millis(35));
        }
    } else {
        let init_wait = min_initial_ms.min(max_ms);
        if init_wait > 0 {
            std::thread::sleep(Duration::from_millis(init_wait));
        }
    }

    if settle_start.elapsed() >= cap {
        return settle_start.elapsed().as_millis() as u64;
    }

    // Phase 2: once paint started (or if no baseline was supplied), wait for animation/paint to quiet down.
    // If we had a baseline and saw zero change across the whole change window (e.g. clicking an already-focused field),
    // one quick quiet check is enough so we don't burn the entire max_ms budget.
    let required_quiet: u8 = if before.is_some() && !saw_change { 1 } else { 2 };
    let first = match prev {
        Some(p) => Some(p),
        None => driver.sample_luma().ok().flatten(),
    };
    if let Some(mut last) = first {
        let mut quiet = 0u8;
        while settle_start.elapsed() < cap {
            std::thread::sleep(Duration::from_millis(45));
            if let Ok(Some(curr)) = driver.sample_luma() {
                let d = last.diff(&curr);
                last = curr;
                if d < 0.25 {
                    quiet += 1;
                    if quiet >= required_quiet {
                        break;
                    }
                } else {
                    quiet = 0;
                }
            } else {
                break;
            }
        }
    } else {
        std::thread::sleep(Duration::from_millis(max_ms.saturating_sub(min_initial_ms).min(150)));
    }
    settle_start.elapsed().as_millis() as u64
}

pub(super) fn execute_run(
    driver: &dyn DesktopDriver,
    req: RunRequest,
    last_view: &std::sync::RwLock<Option<LastView>>,
    last_ax_hash: &std::sync::RwLock<Option<u64>>,
) -> Result<RunResponse> {
    let t0 = Instant::now();
    let mut results = Vec::with_capacity(req.steps.len());
    let mut all_ok = true;
    let has_input = req.steps.iter().any(is_input_step);
    let initial_screen = driver.status()?.screen;
    let lv_snapshot = last_view.read().ok().and_then(|g| *g);
    let mapper = CoordMapper::resolve(
        req.coord_space,
        req.coord_width,
        req.coord_height,
        initial_screen,
        lv_snapshot,
    )?;
    let pre_luma = if req.see && has_input && req.settle_ms > 0 {
        driver.sample_luma().ok().flatten()
    } else {
        None
    };
    let mut cdp_session: Option<crate::platform::cdp::CdpWebSession> = None;

    for (index, step) in req.steps.iter().enumerate() {
        let op = step_name(step).to_string();

        let precheck: Result<()> = if is_input_step(step) {
            check_human_yield(driver, req.yield_human_ms)
                .and_then(|()| check_focus_guard(driver, req.expect_window.as_deref(), req.expect_app.as_deref()))
        } else {
            Ok(())
        };

        let outcome: Result<Option<String>> = match precheck {
            Err(e) => Err(e),
            Ok(()) => (|| -> Result<Option<String>> {
                match step {
                Step::Click { x, y, text, id, window, button, clicks, count, gap_ms, modifiers } => {
                    let plain_primary = *button == 1 && *clicks == 1 && *count == 1 && modifiers.is_empty();
                    let resolved: Result<Result<Option<String>, (i32, i32, Option<String>)>> = match (x, y) {
                        (Some(px), Some(py)) => {
                            let (mx, my) = mapper.map_xy(*px, *py);
                            Ok(Err((mx, my, None)))
                        }
                        _ => (|| {
                            let lookup_q = if id.is_some() { None } else { text.as_deref() };
                            let (_, ctrls, _) = driver.ax_controls(lookup_q, *window)?;
                            let matched = if let Some(exact_id) = id.as_deref() {
                                ctrls.into_iter().find(|c| c.id == exact_id)
                            } else if let Some(q) = text.as_deref() {
                                let q_lc = q.to_ascii_lowercase();
                                // Prefer actionable controls (buttons, tabs, links, inputs) over passive static text,
                                // then enabled, exact name match, and on-screen bounds.
                                ctrls
                                    .into_iter()
                                    .filter(|c| c.bounds.is_some() || plain_primary)
                                    .max_by_key(|c| {
                                        let exact = c.name.to_ascii_lowercase() == q_lc;
                                        let is_actionable = !matches!(c.role.as_str(), "static" | "label" | "paragraph" | "heading" | "document web");
                                        let on_screen = c.bounds.is_some_and(|b| {
                                            let cx = b.x + b.w / 2;
                                            let cy = b.y + b.h / 2;
                                            cx >= 0 && cy >= 0 && cx < i32::from(initial_screen.0) && cy < i32::from(initial_screen.1)
                                        });
                                        (is_actionable, c.enabled, exact, on_screen, c.bounds.is_some())
                                    })
                            } else {
                                bail!("click requires either (x, y) or 'text'/'id'");
                            };
                            let ctrl = matched.ok_or_else(|| match (text.as_deref(), id.as_deref()) {
                                (Some(t), Some(i)) => anyhow!("no accessibility control matching text {t:?} or id {i:?}"),
                                (Some(t), None) => anyhow!("no accessibility control matching text {t:?}"),
                                (None, Some(i)) => anyhow!("no accessibility control with id {i:?}"),
                                (None, None) => anyhow!("click requires either (x, y) or 'text'/'id'"),
                            })?;
                            // For plain primary clicks on buttons/checkboxes/menu items/tabs/links/CDP controls,
                            // try native AX press first (which also scrolls off-screen controls into view).
                            let prefer_native_press = plain_primary
                                && (ctrl.id.starts_with("cdp:")
                                    || matches!(
                                        ctrl.role.as_str(),
                                        "button" | "push button" | "toggle button" | "check box" | "checkbox"
                                            | "checkbutton" | "radio button" | "radiobutton" | "menu item"
                                            | "check menu item" | "radio menu item" | "switch"
                                            | "link" | "page tab" | "list item" | "menu"
                                            | "AXButton" | "AXCheckBox" | "AXRadioButton" | "AXMenuItem" | "AXLink" | "AXTab"
                                    ));
                            if prefer_native_press && driver.ax_press(&ctrl.id, *window).unwrap_or(false) {
                                return Ok(Ok(Some(format!("pressed {:?} [{}] ({})", ctrl.name, ctrl.role, ctrl.id))));
                            }
                            let b = ctrl.bounds.ok_or_else(|| {
                                anyhow!("control {:?} ({}) has no screen bounds", ctrl.name, ctrl.id)
                            })?;
                            let cx = b.x + b.w / 2;
                            let cy = b.y + b.h / 2;
                            if cx < 0 || cy < 0 || cx >= i32::from(initial_screen.0) || cy >= i32::from(initial_screen.1) {
                                bail!(
                                    "control {:?} [{}] ({}) is off-screen at ({cx},{cy}); scroll it into view or target an interactive button/input",
                                    ctrl.name, ctrl.role, ctrl.id
                                );
                            }
                            Ok(Err((cx, cy, Some(format!("clicked {:?} [{}] at ({cx},{cy})", ctrl.name, ctrl.role)))))
                        })(),
                    };
                    match resolved? {
                        Ok(note) => Ok(note),
                        Err((tx, ty, target_note)) => {
                            let n = (*count).clamp(1, 50);
                            let mut out = Ok(target_note);
                            for i in 0..n {
                                if let Err(e) = driver.click(tx, ty, *button, *clicks, modifiers) {
                                    out = Err(e);
                                    break;
                                }
                                if i + 1 < n && *gap_ms > 0 {
                                    std::thread::sleep(Duration::from_millis((*gap_ms).min(2000)));
                                }
                            }
                            out
                        }
                    }
                }
                Step::Move { x, y, instant } => {
                    let (mx, my) = mapper.map_xy(*x, *y);
                    driver.move_cursor(mx, my, *instant).map(|()| None)
                }
                Step::Drag { x1, y1, x2, y2, button, ms, count, gap_ms, modifiers } => {
                    let (mx1, my1) = mapper.map_xy(*x1, *y1);
                    let (mx2, my2) = mapper.map_xy(*x2, *y2);
                    let n = (*count).clamp(1, 20);
                    let mut out = Ok(None);
                    for i in 0..n {
                        if let Err(e) = driver.drag(mx1, my1, mx2, my2, *button, *ms, modifiers) {
                            out = Err(e);
                            break;
                        }
                        if i + 1 < n && *gap_ms > 0 {
                            std::thread::sleep(Duration::from_millis((*gap_ms).min(2000)));
                        }
                    }
                    out
                }
                Step::Scroll { x, y, dx, dy, modifiers } => {
                    let (sx, sy) = match (x, y) {
                        (Some(px), Some(py)) => mapper.map_xy(*px, *py),
                        _ => {
                            let (fx, fy) = if let Some(p) = driver.pointer() {
                                (p.x, p.y)
                            } else if let Ok((Some(a), _)) = driver.windows() {
                                (a.bounds.x + a.bounds.w / 2, a.bounds.y + a.bounds.h / 2)
                            } else {
                                let st = driver.status()?;
                                (i32::from(st.screen.0) / 2, i32::from(st.screen.1) / 2)
                            };
                            let mx = x.map(|px| mapper.map_xy(px, 0).0).unwrap_or(fx);
                            let my = y.map(|py| mapper.map_xy(0, py).1).unwrap_or(fy);
                            (mx, my)
                        }
                    };
                    driver.scroll(sx, sy, *dx, *dy, modifiers).map(|()| None)
                }
                Step::Key { combo, count } => driver.key(combo, *count).map(|()| None),
                Step::KeyHold { key, ms } => driver.key_hold(key, *ms).map(|()| None),
                Step::Type { text, enter } => driver.type_text(text, *enter).map(|()| None),
                Step::Paste { text, enter } => driver.paste_text(text, *enter).map(|()| None),
                Step::PasteLines { lines, enter, gap_ms } => {
                    ensure!(!lines.is_empty() && lines.len() <= 64, "paste_lines needs 1..=64 items");
                    let mut out = Ok(Some(format!("pasted {} lines", lines.len())));
                    for (i, line) in lines.iter().enumerate() {
                        if let Err(e) = driver.paste_text(line, *enter) {
                            out = Err(e);
                            break;
                        }
                        if i + 1 < lines.len() && *gap_ms > 0 {
                            std::thread::sleep(Duration::from_millis((*gap_ms).min(2000)));
                        }
                    }
                    out
                }
                Step::Open { target, wait, app, timeout_ms } => {
                    cdp_session = None;
                    let prev_active = driver.windows().ok().and_then(|(a, _)| a);
                    let note = driver.open(target)?;
                    if let Some(w) = wait {
                        let matched = wait_after_open(driver, target, w, app.as_deref(), prev_active.as_ref(), *timeout_ms)?;
                        Ok(Some(format!("{note} (matched {matched:?})")))
                    } else {
                        Ok(Some(note))
                    }
                }
                Step::Focus { id, query } => {
                    cdp_session = None;
                    driver.focus(*id, query.as_deref()).map(|w| {
                        w.map(|info| format!("focused {} [{}] ({})", info.title, info.app, info.id))
                    })
                }
                Step::WebFill { .. } | Step::WebClick { .. } | Step::WebWait { .. } => {
                    driver.windows().and_then(|(active, _)| {
                        let win = active.context("no active browser window")?;
                        let need_new = cdp_session.as_ref().is_none_or(|s| !s.matches_window(&win));
                        if need_new {
                            cdp_session = Some(crate::platform::cdp::CdpWebSession::connect(&win)?);
                        }
                        let res = cdp_session.as_mut().unwrap().run_step(step);
                        if res.is_err() {
                            // Drop cached socket on error so subsequent steps reconnect cleanly
                            cdp_session = None;
                        }
                        res?;
                        Ok(None)
                    })
                }
                Step::Press { id, query, window } => {
                    if let Some(exact_id) = id {
                        let ok = driver.ax_press(exact_id, *window)?;
                        ensure!(ok, "AX control {exact_id} not found");
                        Ok(Some(format!("pressed {exact_id}")))
                    } else if let Some(q) = query {
                        let (_, ctrls, _) = driver.ax_controls(Some(q), *window)?;
                        let q_lc = q.to_ascii_lowercase();
                        let target = ctrls
                            .into_iter()
                            .filter(|c| c.enabled)
                            .max_by_key(|c| (c.name.to_ascii_lowercase() == q_lc, c.bounds.is_some()))
                            .ok_or_else(|| anyhow!("no enabled AX control matching {q:?}"))?;
                        let ok = driver.ax_press(&target.id, *window)?;
                        ensure!(ok, "AXPress failed for {} ({})", target.name, target.id);
                        Ok(Some(format!("pressed {:?} ({})", target.name, target.id)))
                    } else {
                        bail!("press step requires either 'id' or 'query'")
                    }
                }
                Step::AxFill { id, query, text, enter, window } => {
                    let target_id = if let Some(exact_id) = id {
                        exact_id.clone()
                    } else if let Some(q) = query {
                        let (_, ctrls, _) = driver.ax_controls(Some(q), *window)?;
                        let q_lc = q.to_ascii_lowercase();
                        let target = ctrls
                            .into_iter()
                            .filter(|c| c.enabled)
                            .max_by_key(|c| {
                                let is_text = matches!(
                                    c.role.as_str(),
                                    "entry" | "textbox" | "text" | "spin button" | "spinbutton" | "combo box" | "combobox" | "AXTextField" | "AXTextArea"
                                );
                                (is_text, c.name.to_ascii_lowercase() == q_lc, c.bounds.is_some())
                            })
                            .ok_or_else(|| anyhow!("no enabled AX control matching {q:?}"))?;
                        target.id
                    } else {
                        bail!("fill step requires 'selector', 'id', or 'query'")
                    };
                    let note = driver.ax_fill(&target_id, text, *enter, *window)?;
                    Ok(Some(note))
                }
                Step::Expect { window, app } => {
                    check_focus_guard(driver, window.as_deref(), app.as_deref())?;
                    Ok(Some("focus verified".into()))
                }
                Step::Sleep { ms } => {
                    std::thread::sleep(Duration::from_millis((*ms).min(15_000)));
                    Ok(None)
                }
                Step::Settle { max_ms } => {
                    let ms = settle_visual(driver, *max_ms, 120, None);
                    Ok(Some(format!("settled in {ms}ms")))
                }
                Step::Wait { window, app, ax, ms, timeout_ms } => {
                    if let Some(needle) = window {
                        let title = wait_for_window(driver, needle, app.as_deref(), None, *timeout_ms)?;
                        Ok(Some(format!("matched window {title:?}")))
                    } else if let Some(needle) = ax {
                        let ctrl = wait_for_ax(driver, needle, *timeout_ms)?;
                        Ok(Some(format!("matched ax {:?} ({})", ctrl.name, ctrl.id)))
                    } else if let Some(delay) = ms {
                        let d = (*delay).min(15_000);
                        if d > 0 {
                            std::thread::sleep(Duration::from_millis(d));
                        }
                        Ok(Some(format!("waited {d}ms")))
                    } else {
                        let d = (*timeout_ms).min(5_000);
                        std::thread::sleep(Duration::from_millis(d));
                        Ok(Some(format!("waited {d}ms")))
                    }
                }
                }
            })(),
        };

        match outcome {
            Ok(note) => results.push(StepResult { index, op, ok: true, note, error: None }),
            Err(e) => {
                all_ok = false;
                results.push(StepResult { index, op, ok: false, note: None, error: Some(format!("{e:#}")) });
                if !req.continue_on_error {
                    break;
                }
            }
        }
    }

    // Skip post-run visual settle captures when no screenshot is requested or no input was dispatched.
    let effective_settle = if !req.see || !has_input { 0 } else { req.settle_ms };
    let last_was_web_wait = matches!(req.steps.last(), Some(Step::WebWait { .. }));
    let min_initial = if effective_settle == 0 || last_was_web_wait {
        0
    } else {
        240
    };
    let settled_ms = settle_visual(driver, effective_settle, min_initial, pre_luma.as_ref());
    let st = driver.status()?;
    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
    let pointer = driver.pointer();
    let mut capture_err: Option<String> = None;
    let (jpeg_b64, image_format, image_size, scale_x, scale_y) = if req.see {
        match driver.capture(req.max_width, req.quality, req.format, req.region, req.cursor) {
            Ok(c) => {
                if c.region.is_none() {
                    if let Ok(mut lv) = last_view.write() {
                        *lv = Some(LastView {
                            screen: st.screen,
                            width: c.width,
                            height: c.height,
                            scale_x: c.scale_x,
                            scale_y: c.scale_y,
                            region: None,
                        });
                    }
                }
                (
                    Some(B64.encode(&c.bytes)),
                    Some(c.format),
                    Some((c.width, c.height)),
                    Some(c.scale_x),
                    Some(c.scale_y),
                )
            }
            Err(e) => {
                capture_err = Some(format!("post-run capture failed: {e:#}"));
                (None, None, None, None, None)
            }
        }
    } else {
        (None, None, None, None, None)
    };

    let (ax, ax_unchanged, ax_note) = collect_inline_ax(driver, req.ax, req.ax_limit, last_ax_hash);

    let first_err = results.iter().find(|r| !r.ok);
    let failed_step = first_err.map(|r| r.index);
    let error = first_err
        .map(|r| {
            format!(
                "step {} [{}]: {}",
                r.index,
                r.op,
                r.error.as_deref().unwrap_or("unknown error")
            )
        })
        .or(capture_err);
    let final_ok = all_ok && error.is_none();

    Ok(RunResponse {
        ok: final_ok,
        error,
        failed_step,
        steps_done: results.iter().filter(|r| r.ok).count(),
        results,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        settled_ms,
        screen: st.screen,
        active,
        pointer,
        jpeg_b64,
        format: image_format,
        image_size,
        scale_x,
        scale_y,
        ax,
        ax_unchanged,
        ax_note,
    })
}

