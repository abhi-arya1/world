//! High-level AT-SPI2 inspection and action entrypoints.

use super::dbus::{
    connect_a11y, do_action, get_children, get_extents, get_role_name, get_state, get_string_prop,
    get_text_full, grab_focus, scroll_to_anywhere, set_editable_text,
};
use super::tree::{
    MAX_DEPTH, MAX_NODES, STATE_SHOWING, STATE_VISIBLE, WALK_BUDGET, find_target_root, has_state,
    is_container_skip, is_sensitive_role, walk_window,
};
use crate::types::{ControlInfo, WindowInfo};
use anyhow::Result;
use std::time::{Duration, Instant};

pub fn list_controls(
    x11_root_prop: Option<String>,
    target: Option<WindowInfo>,
    query: Option<&str>,
) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)> {
    let q_owned = query.map(str::to_string);
    run_off_tokio(move || {
        let Some(win) = target else {
            return Ok((None, Vec::new(), Some("no active/matching window found".into())));
        };
        let conn = match connect_a11y(x11_root_prop) {
            Ok(c) => c,
            Err(e) => {
                return Ok((
                    Some(win),
                    Vec::new(),
                    Some(format!("AT-SPI2 bus unavailable: {e}")),
                ));
            }
        };
        let Some((root_dest, root_path)) = find_target_root(&conn, &win) else {
            return Ok((
                Some(win),
                Vec::new(),
                Some("window not registered on AT-SPI2 bus (set toolkit-accessibility=true or launch app with accessibility enabled)".into()),
            ));
        };
        let q_lc = q_owned
            .as_deref()
            .map(|q| q.trim().to_ascii_lowercase())
            .filter(|q| !q.is_empty());
        let walked = walk_window(&conn, &root_dest, &root_path, q_lc.as_deref(), None);
        let note = if walked.is_empty() && q_lc.is_none() {
            Some("AT-SPI2 window found but exposed 0 visible interactive controls".into())
        } else {
            None
        };
        Ok((Some(win), walked.into_iter().map(|w| w.info).collect(), note))
    })
}

pub fn press_control(
    x11_root_prop: Option<String>,
    target: Option<WindowInfo>,
    id: &str,
) -> Result<Option<(ControlInfo, bool)>> {
    let id_owned = id.to_string();
    run_off_tokio(move || {
        let Some(win) = target else {
            return Ok(None);
        };
        let conn = connect_a11y(x11_root_prop)?;
        let Some((root_dest, root_path)) = find_target_root(&conn, &win) else {
            return Ok(None);
        };
        let found = walk_window(&conn, &root_dest, &root_path, None, Some(&id_owned));
        let Some(item) = found.into_iter().next() else {
            return Ok(None);
        };
        // If control is scrolled outside its window viewport, bring it into view first
        if let Some(b) = item.info.bounds {
            let outside = b.y < win.bounds.y
                || b.y + b.h > win.bounds.y + win.bounds.h
                || b.x < win.bounds.x
                || b.x + b.w > win.bounds.x + win.bounds.w;
            if outside && scroll_to_anywhere(&conn, &item.dest, &item.path) {
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        let mut info = item.info;
        if let Some(fresh_bounds) = get_extents(&conn, &item.dest, &item.path) {
            info.bounds = Some(fresh_bounds);
        }
        let acted = do_action(&conn, &item.dest, &item.path);
        Ok(Some((info, acted)))
    })
}

/// Set text on an AT-SPI2 control via EditableText.SetTextContents with readback verification.
/// Returns `Ok(Some((control_info, set_natively)))` when the control exists, or `Ok(None)` if not found.
pub fn fill_control(
    x11_root_prop: Option<String>,
    target: Option<WindowInfo>,
    id: &str,
    text: &str,
) -> Result<Option<(ControlInfo, bool)>> {
    let id_owned = id.to_string();
    let text_owned = text.to_string();
    run_off_tokio(move || {
        let Some(win) = target else {
            return Ok(None);
        };
        let conn = connect_a11y(x11_root_prop)?;
        let Some((root_dest, root_path)) = find_target_root(&conn, &win) else {
            return Ok(None);
        };
        let found = walk_window(&conn, &root_dest, &root_path, None, Some(&id_owned));
        let Some(item) = found.into_iter().next() else {
            return Ok(None);
        };
        if set_editable_text(&conn, &item.dest, &item.path, &text_owned) {
            return Ok(Some((item.info, true)));
        }
        // Fallback prep: scroll into view and grab focus natively via AT-SPI2 Component
        // so the caller's click+paste or direct paste lands inside the exact control even
        // when it started offscreen (e.g. below the fold in Electron/webviews/scroll panes).
        if scroll_to_anywhere(&conn, &item.dest, &item.path) {
            std::thread::sleep(Duration::from_millis(45));
        }
        let focused_ok = grab_focus(&conn, &item.dest, &item.path);
        let mut info = item.info;
        info.focused = focused_ok;
        if let Some(fresh_bounds) = get_extents(&conn, &item.dest, &item.path) {
            info.bounds = Some(fresh_bounds);
        }
        Ok(Some((info, false)))
    })
}

/// Extract readable visible text from an AT-SPI2 window in reading order (DFS),
/// so `world ax --text` works on Electron, GTK, Qt, and LibreOffice apps as well as Chromium CDP.
pub fn extract_window_text(
    x11_root_prop: Option<String>,
    target: Option<WindowInfo>,
    max_chars: usize,
) -> Result<Option<String>> {
    run_off_tokio(move || {
        let Some(win) = target else {
            return Ok(None);
        };
        let Ok(conn) = connect_a11y(x11_root_prop) else {
            return Ok(None);
        };
        let Some((root_dest, root_path)) = find_target_root(&conn, &win) else {
            return Ok(None);
        };
        let start = Instant::now();
        let cap = max_chars.clamp(256, 32_000);
        let mut stack: Vec<(String, String, usize)> = vec![(root_dest, root_path, 0)];
        let mut visited = 0usize;
        let mut lines: Vec<String> = Vec::new();
        let mut total_chars = 0usize;

        while let Some((dest, path, depth)) = stack.pop() {
            if visited >= MAX_NODES || total_chars >= cap || start.elapsed() > WALK_BUDGET {
                break;
            }
            visited += 1;

            let role = get_role_name(&conn, &dest, &path);
            if depth > 0 && is_container_skip(&role) {
                continue;
            }
            let states = get_state(&conn, &dest, &path);
            let showing = states.is_empty()
                || has_state(&states, STATE_SHOWING)
                || has_state(&states, STATE_VISIBLE);
            if depth > 2 && !showing {
                continue;
            }
            if is_sensitive_role(&role) {
                continue;
            }

            // Collect readable leaf/content text without duplicating container names over children
            let children = if depth < MAX_DEPTH {
                get_children(&conn, &dest, &path)
            } else {
                Vec::new()
            };
            let is_leaf_text = matches!(
                role.as_str(),
                "static" | "label" | "heading" | "paragraph" | "entry" | "text" | "textbox"
                    | "table cell" | "list item" | "link" | "button" | "push button"
                    | "toggle button" | "check box" | "checkbox" | "radio button"
                    | "status bar" | "info bar"
            );
            if depth > 0 && is_leaf_text {
                let txt = if matches!(role.as_str(), "entry" | "text" | "textbox" | "paragraph" | "static" | "label" | "table cell") {
                    get_text_full(&conn, &dest, &path, 2000)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| get_string_prop(&conn, &dest, &path, "Name").trim().to_string())
                } else if children.is_empty() {
                    get_string_prop(&conn, &dest, &path, "Name").trim().to_string()
                } else {
                    String::new()
                };
                if !txt.is_empty() {
                    // Deduplicate consecutive identical lines (Electron often emits paragraph + static with same string)
                    let is_dup = lines.last().is_some_and(|prev| prev == &txt || prev.contains(&txt));
                    if !is_dup {
                        let remaining = cap.saturating_sub(total_chars);
                        let clipped: String = txt.chars().take(remaining).collect();
                        total_chars += clipped.len() + 1;
                        lines.push(clipped);
                    }
                }
            }

            // Push children in reverse so DFS pops them in visual/document order
            for (cdest, cpath) in children.into_iter().rev() {
                stack.push((cdest, cpath.as_str().to_string(), depth + 1));
            }
        }

        if lines.is_empty() {
            Ok(None)
        } else {
            Ok(Some(lines.join("\n")))
        }
    })
}

/// Run an AT-SPI2 closure safely even if the caller is currently on a Tokio worker thread
/// (zbus's blocking API internally calls `block_on`, which panics if invoked on an active Tokio runtime thread).
fn run_off_tokio<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(f)
            .join()
            .expect("linux_atspi helper thread panicked")
    } else {
        f()
    }
}

pub fn check_available(x11_root_prop: Option<String>) -> bool {
    run_off_tokio(move || connect_a11y(x11_root_prop).is_ok())
}

