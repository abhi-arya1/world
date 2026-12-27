//! AT-SPI2 role/state classification, window matching, and bounded BFS tree walk.

use super::dbus::{
    get_children, get_conn_pid, get_extents, get_role_name, get_state, get_string_prop,
    get_text_snippet,
};
use crate::types::{ControlInfo, Rect, WindowInfo};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use zbus::blocking::Connection as DbusConnection;

pub(super) const MAX_NODES: usize = 1200;
pub(super) const MAX_CONTROLS: usize = 160;
pub(super) const MAX_TEXT_ONLY_CONTROLS: usize = 24;
pub(super) const MAX_DEPTH: usize = 24;
pub(super) const WALK_BUDGET: Duration = Duration::from_millis(900);

pub(super) const STATE_ENABLED: usize = 8;    // ATSPI_STATE_ENABLED
pub(super) const STATE_FOCUSED: usize = 12;   // ATSPI_STATE_FOCUSED
pub(super) const STATE_SENSITIVE: usize = 24; // ATSPI_STATE_SENSITIVE
pub(super) const STATE_SHOWING: usize = 25;   // ATSPI_STATE_SHOWING
pub(super) const STATE_VISIBLE: usize = 30;   // ATSPI_STATE_VISIBLE

pub(super) fn has_state(words: &[u32], bit: usize) -> bool {
    let idx = bit / 32;
    let mask = 1u32 << (bit % 32);
    words.get(idx).is_some_and(|w| (w & mask) != 0)
}

pub(super) fn control_id_hash(role: &str, name: &str, bounds: Option<Rect>, idx: usize) -> String {
    // Stable FNV-1a 64-bit hash (matches macOS ax-xxxx format).
    // For named controls, omit screen coordinates so IDs remain valid across
    // scrolls, window moves, and banner shifts; for unnamed controls, include
    // bounds to distinguish otherwise identical empty nodes.
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    };
    feed(role.as_bytes());
    feed(name.as_bytes());
    if name.trim().is_empty()
        && let Some(b) = bounds {
            feed(&b.x.to_le_bytes());
            feed(&b.y.to_le_bytes());
            feed(&b.w.to_le_bytes());
            feed(&b.h.to_le_bytes());
        }
    feed(&(idx as u64).to_le_bytes());
    format!("ax-{:08x}", (h & 0xffff_ffff) as u32)
}

pub(super) fn is_interactive_role(role: &str) -> bool {
    is_clickable_priority_role(role)
        || matches!(
            role,
            "heading"
                | "tool bar"
                | "document web"
                | "paragraph"
                | "static"
                | "label"
        )
}

pub(super) fn is_clickable_priority_role(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "push button"
            | "toggle button"
            | "radio button"
            | "radiobutton"
            | "check box"
            | "checkbox"
            | "checkbutton"
            | "menu button"
            | "split button"
            | "menu item"
            | "check menu item"
            | "radio menu item"
            | "menu"
            | "page tab"
            | "tab"
            | "link"
            | "entry"
            | "password text"
            | "text"
            | "textbox"
            | "combo box"
            | "combobox"
            | "spin button"
            | "spinbutton"
            | "date editor"
            | "slider"
            | "switch"
            | "list item"
            | "tree item"
            | "table cell"
            | "column header"
            | "row header"
            | "icon"
    )
}

pub(super) fn is_text_only_role(role: &str) -> bool {
    matches!(role, "label" | "static" | "paragraph" | "document web" | "heading" | "tool bar")
}

pub(super) fn is_sensitive_role(role: &str) -> bool {
    role == "password text"
}

pub(super) fn is_container_skip(role: &str) -> bool {
    matches!(role, "application" | "frame" | "window")
}


pub(super) fn bounds_dist(a: Rect, b: Rect) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.w - b.w).abs() + (a.h - b.h).abs()
}

/// Find the AT-SPI2 root window node matching `target` window (by PID first, then app/title).
pub(super) fn find_target_root(conn: &DbusConnection, target: &WindowInfo) -> Option<(String, String)> {
    let apps = get_children(conn, "org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root");
    if apps.is_empty() {
        return None;
    }

    let target_app_lc = target.app.to_ascii_lowercase();
    let target_title_lc = target.title.to_ascii_lowercase();

    // Score each app: exact PID match = 1000, app-name match = 500
    let mut app_candidates: Vec<(i32, String, String)> = Vec::new();
    for (dest, path) in apps {
        let pstr = path.as_str().to_string();
        let pid_match = target.pid != 0 && get_conn_pid(conn, &dest) == Some(target.pid);
        let app_name = get_string_prop(conn, &dest, &pstr, "Name");
        let app_lc = app_name.to_ascii_lowercase();
        let name_match = !app_lc.is_empty()
            && !target_app_lc.is_empty()
            && (app_lc.contains(&target_app_lc) || target_app_lc.contains(&app_lc));
        let score = if pid_match {
            1000
        } else if name_match {
            500
        } else {
            0
        };
        if score > 0 {
            app_candidates.push((score, dest, pstr));
        }
    }
    app_candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    // Inside the best matching app(s), pick the top-level window/frame matching title or bounds
    for (_, app_dest, app_path) in app_candidates {
        let wins = get_children(conn, &app_dest, &app_path);
        if wins.is_empty() {
            return Some((app_dest, app_path));
        }
        let mut best: Option<(i32, String, String)> = None;
        for (wdest, wpath) in wins {
            let wp = wpath.as_str().to_string();
            let wname = get_string_prop(conn, &wdest, &wp, "Name");
            let wname_lc = wname.to_ascii_lowercase();
            let mut score = 0i32;
            if !target_title_lc.is_empty() && !wname_lc.is_empty() {
                if wname_lc == target_title_lc {
                    score += 500;
                } else if wname_lc.contains(&target_title_lc) || target_title_lc.contains(&wname_lc) {
                    score += 300;
                }
            }
            if let Some(ext) = get_extents(conn, &wdest, &wp) {
                let d = bounds_dist(ext, target.bounds);
                score += (400 - d.min(400)).max(0);
            }
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, wdest, wp));
            }
        }
        if let Some((_, d, p)) = best {
            return Some((d, p));
        }
    }
    None
}

pub(super) struct WalkedControl {
    pub(super) info: ControlInfo,
    pub(super) dest: String,
    pub(super) path: String,
}

pub(super) fn walk_window(
    conn: &DbusConnection,
    root_dest: &str,
    root_path: &str,
    query_lc: Option<&str>,
    find_id: Option<&str>,
) -> Vec<WalkedControl> {
    let start = Instant::now();
    let mut queue: VecDeque<(String, String, usize)> = VecDeque::new();
    queue.push_back((root_dest.to_string(), root_path.to_string(), 0));

    let mut visited = 0usize;
    type ControlKey = (String, String, Option<(i32, i32, i32, i32)>);
    let mut seen_counts: HashMap<ControlKey, usize> =
        HashMap::new();
    let mut interactive_out: Vec<WalkedControl> = Vec::new();
    let mut text_out: Vec<WalkedControl> = Vec::new();

    while let Some((dest, path, depth)) = queue.pop_front() {
        if visited >= MAX_NODES
            || interactive_out.len() >= MAX_CONTROLS
            || start.elapsed() > WALK_BUDGET
        {
            break;
        }
        visited += 1;

        let role = get_role_name(conn, &dest, &path);
        if depth > 0 && is_container_skip(&role) {
            continue;
        }

        let states = get_state(conn, &dest, &path);
        // Skip hidden/offscreen subtrees (keep depth 0..2 even if toolkit omits SHOWING on frames)
        let showing = states.is_empty()
            || has_state(&states, STATE_SHOWING)
            || has_state(&states, STATE_VISIBLE);
        if depth > 2 && !showing {
            continue;
        }

        let sensitive = is_sensitive_role(&role);
        let enabled = states.is_empty()
            || has_state(&states, STATE_ENABLED)
            || has_state(&states, STATE_SENSITIVE);
        let focused = has_state(&states, STATE_FOCUSED);

        if depth > 0 && is_interactive_role(&role) {
            let raw_name = if sensitive {
                "[redacted]".to_string()
            } else {
                let n = get_string_prop(conn, &dest, &path, "Name");
                if !n.trim().is_empty() {
                    n.trim().to_string()
                } else {
                    let desc = get_string_prop(conn, &dest, &path, "Description");
                    if !desc.trim().is_empty() {
                        desc.trim().to_string()
                    } else if matches!(role.as_str(), "entry" | "text" | "table cell" | "heading" | "link" | "label" | "paragraph" | "static") {
                        get_text_snippet(conn, &dest, &path).unwrap_or_default()
                    } else {
                        String::new()
                    }
                }
            };
            let bounds = get_extents(conn, &dest, &path);
            let is_meaningful = !raw_name.is_empty() || (is_clickable_priority_role(&role) && bounds.is_some());
            // Keep static/label/paragraph/heading/toolbar only if it has text and valid bounds,
            // and never let passive text nodes crowd out real interactive controls (buttons/inputs).
            let is_text_only = is_text_only_role(&role);
            if is_meaningful && (!is_text_only || (!raw_name.is_empty() && bounds.is_some())) {
                let key = (
                    role.clone(),
                    raw_name.clone(),
                    if raw_name.trim().is_empty() {
                        bounds.map(|b| (b.x, b.y, b.w, b.h))
                    } else {
                        None
                    },
                );
                let idx = *seen_counts
                    .entry(key)
                    .and_modify(|c| *c += 1)
                    .or_insert(0);
                let id = control_id_hash(&role, &raw_name, bounds, idx);

                if let Some(target_id) = find_id {
                    if id == target_id {
                        return vec![WalkedControl {
                            info: ControlInfo {
                                id,
                                role,
                                name: raw_name,
                                enabled,
                                focused,
                                bounds,
                                selector: None,
                            },
                            dest,
                            path,
                        }];
                    }
                } else {
                    let matches_q = match query_lc {
                        Some(q) => {
                            raw_name.to_ascii_lowercase().contains(q)
                                || role.to_ascii_lowercase().contains(q)
                        }
                        None => true,
                    };
                    if matches_q {
                        let wc = WalkedControl {
                            info: ControlInfo {
                                id,
                                role: role.clone(),
                                name: raw_name,
                                enabled,
                                focused,
                                bounds,
                                selector: None,
                            },
                            dest: dest.clone(),
                            path: path.clone(),
                        };
                        if is_text_only {
                            if query_lc.is_some() || text_out.len() < MAX_TEXT_ONLY_CONTROLS {
                                text_out.push(wc);
                            }
                        } else {
                            interactive_out.push(wc);
                        }
                    }
                }
            }
        }

        if sensitive || depth >= MAX_DEPTH {
            continue;
        }
        for (cdest, cpath) in get_children(conn, &dest, &path) {
            queue.push_back((cdest, cpath.as_str().to_string(), depth + 1));
        }
    }

    let remaining = MAX_CONTROLS.saturating_sub(interactive_out.len());
    interactive_out.extend(text_out.into_iter().take(remaining));
    interactive_out
}

