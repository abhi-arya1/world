//! Pure-Rust Linux AT-SPI2 accessibility inspector & action driver via zbus over D-Bus.
//!
//! Discovers the per-display accessibility bus via X11 root property `AT_SPI_BUS` (with fallback to
//! `org.a11y.Bus.GetAddress` on the session bus), matches the target X11 window by PID/title/bounds,
//! walks the accessibility tree (BFS, bounded for latency), returns interactive `ControlInfo` items
//! with deterministic IDs and logical desktop bounds, and performs native `Action.DoAction` presses.

use crate::types::{ControlInfo, Rect, WindowInfo};
use anyhow::{Context, Result, anyhow};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use zbus::blocking::Connection as DbusConnection;
use zbus::zvariant::OwnedObjectPath;

const MAX_NODES: usize = 1200;
const MAX_CONTROLS: usize = 160;
const MAX_TEXT_ONLY_CONTROLS: usize = 24;
const MAX_DEPTH: usize = 24;
const WALK_BUDGET: Duration = Duration::from_millis(900);

// AT-SPI2 state bit positions (from atspi-constants.h):
// word 0 = bits 0..31, word 1 = bits 32..63
const STATE_ENABLED: usize = 7;
const STATE_FOCUSED: usize = 11;
const STATE_SENSITIVE: usize = 24;
const STATE_SHOWING: usize = 25;
const STATE_VISIBLE: usize = 29;

fn has_state(words: &[u32], bit: usize) -> bool {
    let idx = bit / 32;
    let mask = 1u32 << (bit % 32);
    words.get(idx).is_some_and(|w| (w & mask) != 0)
}

fn control_id_hash(role: &str, name: &str, bounds: Option<Rect>, idx: usize) -> String {
    // Stable FNV-1a 64-bit hash (matches macOS ax-xxxx format)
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
    if let Some(b) = bounds {
        feed(&b.x.to_le_bytes());
        feed(&b.y.to_le_bytes());
        feed(&b.w.to_le_bytes());
        feed(&b.h.to_le_bytes());
    }
    feed(&(idx as u64).to_le_bytes());
    format!("ax-{:08x}", (h & 0xffff_ffff) as u32)
}

fn is_interactive_role(role: &str) -> bool {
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

fn is_clickable_priority_role(role: &str) -> bool {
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

fn is_text_only_role(role: &str) -> bool {
    matches!(role, "label" | "static" | "paragraph" | "document web" | "heading" | "tool bar")
}

fn is_sensitive_role(role: &str) -> bool {
    role == "password text"
}

fn is_container_skip(role: &str) -> bool {
    matches!(role, "application" | "frame" | "window")
}

/// Resolve the AT-SPI2 D-Bus address for an X11 display:
/// 1) X11 root window `AT_SPI_BUS` property (exact match for VNC/Xvfb/multi-display setups like :5)
/// 2) `AT_SPI_BUS_ADDRESS` env var
/// 3) Session bus `org.a11y.Bus.GetAddress`
pub fn resolve_atspi_bus_address(x11_root_prop: Option<String>) -> Result<String> {
    if let Some(addr) = x11_root_prop {
        let trimmed = addr.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Ok(env_addr) = std::env::var("AT_SPI_BUS_ADDRESS") {
        let trimmed = env_addr.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let session = DbusConnection::session().context("failed to connect to D-Bus session bus")?;
    let reply = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .context("org.a11y.Bus.GetAddress failed")?;
    let addr: String = reply.body().deserialize()?;
    if addr.trim().is_empty() {
        return Err(anyhow!("AT-SPI bus address is empty"));
    }
    Ok(addr)
}

fn connect_a11y(x11_root_prop: Option<String>) -> Result<DbusConnection> {
    let addr = resolve_atspi_bus_address(x11_root_prop)?;
    zbus::blocking::connection::Builder::address(addr.as_str())
        .with_context(|| format!("invalid AT-SPI bus address {addr:?}"))?
        .build()
        .with_context(|| format!("failed to connect to AT-SPI bus {addr:?}"))
}

fn get_children(conn: &DbusConnection, dest: &str, path: &str) -> Vec<(String, OwnedObjectPath)> {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Accessible"),
        "GetChildren",
        &(),
    ) else {
        return Vec::new();
    };
    reply.body().deserialize().unwrap_or_default()
}

fn get_string_prop(conn: &DbusConnection, dest: &str, path: &str, prop: &str) -> String {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &("org.a11y.atspi.Accessible", prop),
    ) else {
        return String::new();
    };
    let val: Result<zbus::zvariant::OwnedValue, _> = reply.body().deserialize();
    match val {
        Ok(v) => String::try_from(v).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn get_role_name(conn: &DbusConnection, dest: &str, path: &str) -> String {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Accessible"),
        "GetRoleName",
        &(),
    ) else {
        return String::new();
    };
    reply.body().deserialize::<String>().unwrap_or_default()
}

fn get_state(conn: &DbusConnection, dest: &str, path: &str) -> Vec<u32> {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Accessible"),
        "GetState",
        &(),
    ) else {
        return Vec::new();
    };
    reply.body().deserialize::<Vec<u32>>().unwrap_or_default()
}

fn get_extents(conn: &DbusConnection, dest: &str, path: &str) -> Option<Rect> {
    // CoordType::SCREEN = 0
    let reply = conn
        .call_method(
            Some(dest),
            path,
            Some("org.a11y.atspi.Component"),
            "GetExtents",
            &(0u32,),
        )
        .ok()?;
    let (x, y, w, h): (i32, i32, i32, i32) = reply.body().deserialize().ok()?;
    let r = Rect { x, y, w, h };
    r.is_valid().then_some(r)
}

fn get_text_snippet(conn: &DbusConnection, dest: &str, path: &str) -> Option<String> {
    let reply = conn
        .call_method(
            Some(dest),
            path,
            Some("org.a11y.atspi.Text"),
            "GetText",
            &(0i32, 120i32),
        )
        .ok()?;
    let s: String = reply.body().deserialize().ok()?;
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn get_conn_pid(conn: &DbusConnection, bus_name: &str) -> Option<u32> {
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(bus_name,),
        )
        .ok()?;
    reply.body().deserialize::<u32>().ok()
}

fn do_action(conn: &DbusConnection, dest: &str, path: &str) -> bool {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Action"),
        "DoAction",
        &(0i32,),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

fn bounds_dist(a: Rect, b: Rect) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.w - b.w).abs() + (a.h - b.h).abs()
}

/// Find the AT-SPI2 root window node matching `target` window (by PID first, then app/title).
fn find_target_root(conn: &DbusConnection, target: &WindowInfo) -> Option<(String, String)> {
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
    app_candidates.sort_by(|a, b| b.0.cmp(&a.0));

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

struct WalkedControl {
    info: ControlInfo,
    dest: String,
    path: String,
}

fn walk_window(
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
    let mut seen_counts: HashMap<(String, String, Option<(i32, i32, i32, i32)>), usize> =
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
                    bounds.map(|b| (b.x, b.y, b.w, b.h)),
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
        let acted = do_action(&conn, &item.dest, &item.path);
        Ok(Some((item.info, acted)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_gtk_and_electron_atspi_interactive_roles() {
        for role in [
            "button",
            "push button",
            "entry",
            "textbox",
            "check box",
            "checkbox",
            "combo box",
            "spin button",
            "date editor",
            "switch",
        ] {
            assert!(is_interactive_role(role), "expected interactive: {role}");
            assert!(is_clickable_priority_role(role), "expected clickable priority: {role}");
            assert!(!is_text_only_role(role), "expected non-text-only: {role}");
        }
        for role in ["static", "label", "paragraph", "document web", "heading", "tool bar"] {
            assert!(is_interactive_role(role), "expected interactive: {role}");
            assert!(is_text_only_role(role), "expected text-only: {role}");
        }
    }
}
