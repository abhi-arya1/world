//! Background app and real-Chrome window launching on a virtual display rect
//! without stealing main-display focus.

use super::ax::ensure_ax_enhanced_ui;
use super::virtual_display::key_to_pid;
use super::windows::{
    activate_pid, activate_pid_fallback, frontmost_app_pid, move_pid_window_to_rect,
    snapshot_windows,
};
use anyhow::{Context, Result, ensure};
use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

/// Open a new window in the user's real signed-in Google Chrome (with all their cookies,
/// sessions, and extensions) directly positioned on the virtual display rect — without
/// activating Chrome or stealing focus from the user's current app on the main display.
/// Returns (message, chrome_pid, chrome_window_id).
pub(crate) fn open_real_chrome_window_on_rect(
    url: &str,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Result<(String, Option<u32>, Option<i64>)> {
    let prev_front = frontmost_app_pid();
    let mut esc_url = String::with_capacity(url.len());
    for ch in url.chars() {
        match ch {
            '\\' => esc_url.push_str("\\\\"),
            '"' => esc_url.push_str("\\\""),
            _ => esc_url.push(ch),
        }
    }
    let x2 = x + w as i32;
    let y2 = y + h as i32;
    let script = format!(
        r#"tell application "Google Chrome"
    set prevWinId to 0
    if (count of windows) > 0 then
        set prevWinId to id of front window
    end if
    set w to make new window with properties {{bounds:{{{x}, {y}, {x2}, {y2}}}}}
    set bounds of w to {{{x}, {y}, {x2}, {y2}}}
    set URL of active tab of w to "{esc_url}"
    set newId to id of w
    if prevWinId is not 0 then
        repeat with existingW in windows
            if (id of existingW) is prevWinId then
                set index of existingW to 1
                exit repeat
            end if
        end repeat
    end if
    return newId
end tell"#
    );
    let out = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .context("failed to invoke osascript for real Chrome window")?;
    ensure!(
        out.status.success(),
        "real Chrome window creation failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let chrome_win_id = String::from_utf8_lossy(&out.stdout).trim().parse::<i64>().ok();

    let chrome_pid = snapshot_windows().ok().and_then(|(_, wins)| {
        wins.into_iter()
            .find(|win| win.app.eq_ignore_ascii_case("Google Chrome"))
            .map(|win| win.pid)
    });

    if let Some(cpid) = chrome_pid {
        ensure_ax_enhanced_ui(cpid);
    }

    restore_frontmost(prev_front);

    Ok((
        format!("opened {url} in your real Chrome window on virtual display"),
        chrome_pid,
        chrome_win_id,
    ))
}

/// Close a specific Google Chrome window by its AppleScript window ID without touching
/// any of the user's other Chrome windows.
pub(crate) fn close_real_chrome_window(window_id: i64) {
    let script = format!(
        r#"tell application "Google Chrome"
    repeat with w in windows
        if (id of w) is {window_id} then
            close w
            exit repeat
        end if
    end repeat
end tell"#
    );
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Launch a macOS app or target in the background (open -g) without stealing main-display
/// focus, then locate its PID and move its window onto the target virtual display rect.
pub(crate) fn open_background_on_rect(
    target: &str,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Result<(String, Option<u32>, bool)> {
    let prev_front = frontmost_app_pid();
    let before_pids: HashSet<u32> = snapshot_windows()
        .map(|(_, wins)| wins)
        .unwrap_or_default()
        .into_iter()
        .map(|w| w.pid)
        .collect();

    let is_url_or_path =
        target.contains("://") || target.starts_with('/') || target.starts_with('~');
    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg("-g");
    if is_url_or_path {
        cmd.arg(target);
    } else {
        cmd.args(["-a", target]);
    }
    let out = cmd.output().context("failed to invoke /usr/bin/open -g")?;
    ensure!(
        out.status.success(),
        "open -g failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );

    let target_lc = target.to_ascii_lowercase();
    let mut found_pid: Option<u32> = None;
    let mut moved = false;
    let mut nudged_new_window = false;

    for attempt in 0..16 {
        thread::sleep(Duration::from_millis(110));
        if let Ok((_, wins)) = snapshot_windows() {
            let candidate = wins.iter().find(|win| !before_pids.contains(&win.pid)).or_else(|| {
                wins.iter().find(|win| {
                    let app_lc = win.app.to_ascii_lowercase();
                    !app_lc.is_empty() && (app_lc == target_lc || app_lc.contains(&target_lc))
                })
            });
            if let Some(win) = candidate {
                found_pid = Some(win.pid);
                if move_pid_window_to_rect(win.pid, x, y, w, h) {
                    moved = true;
                    break;
                }
            }
        }

        if !nudged_new_window && attempt == 5 && !is_url_or_path {
            nudged_new_window = true;
            if let Ok(pg) = Command::new("/usr/bin/pgrep").args(["-ix", target]).output() {
                if let Some(pid) = String::from_utf8_lossy(&pg.stdout)
                    .lines()
                    .next()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                {
                    found_pid = Some(pid);
                    let _ = key_to_pid(pid, "cmd+n", 1);
                }
            }
        }
    }

    restore_frontmost(prev_front);

    Ok((format!("opened {target} in background"), found_pid, moved))
}

fn restore_frontmost(prev_front: Option<u32>) {
    if let Some(pid) = prev_front {
        if frontmost_app_pid() != Some(pid) {
            let _ = activate_pid(pid);
            if frontmost_app_pid() != Some(pid) {
                activate_pid_fallback(pid, "");
            }
        }
    }
}
