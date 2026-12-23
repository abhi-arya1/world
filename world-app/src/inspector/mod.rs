use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[allow(dead_code)]
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub enum InspectEvent {
    /// User is holding ⌥⇧ and hovering over an element — highlight its bounding box.
    Hover {
        frame: Option<(f32, f32, f32, f32)>,
        #[allow(dead_code)]
        label: String,
    },
    /// User released ⌥⇧ without clicking — hide the hover highlight.
    Clear,
    /// User clicked while holding ⌥⇧ — lock onto the element and open the Ask pill.
    Select(InspectTarget),
}

#[derive(Clone, Debug, Default)]
pub struct InspectTarget {
    pub app_name: String,
    pub bundle_id: String,
    pub pid: i32,
    pub window_title: String,
    pub role: String,
    pub subrole: String,
    pub identifier: String,
    pub title: String,
    pub description: String,
    pub value: String,
    pub url: Option<String>,
    pub click_x: f32,
    pub click_y: f32,
    /// Bounding rect in global top-left screen points: (x, y, w, h)
    pub frame: Option<(f32, f32, f32, f32)>,
    pub crop_path: Option<String>,
}

impl InspectTarget {
    #[allow(dead_code)]
    pub fn display_title(&self) -> String {
        for cand in [&self.title, &self.description, &self.value] {
            let trimmed = cand.trim();
            if !trimmed.is_empty() {
                return truncate_chars(trimmed, 72);
            }
        }
        if !self.role.is_empty() {
            return self.role.trim_start_matches("AX").to_string();
        }
        "Element".to_string()
    }

    #[allow(dead_code)]
    pub fn subtitle(&self) -> String {
        let role = self.role.trim_start_matches("AX");
        if self.app_name.is_empty() {
            role.to_string()
        } else if role.is_empty() {
            self.app_name.clone()
        } else {
            format!("{} · {}", self.app_name, role)
        }
    }

    #[allow(dead_code)]
    pub fn to_context_json(&self) -> serde_json::Value {
        self.to_ask_context_json("")
    }

    /// Build a rich, bounded, agent-actionable context payload for `POST /ask`.
    /// Preserves all legacy top-level keys (`kind`, `app`, `role`, `frame`, etc.)
    /// while adding structured `target`, `intent`, and `suggested_primitive` metadata.
    pub fn to_ask_context_json(&self, prompt: &str) -> serde_json::Value {
        let label = self.display_title();
        let bounds = self.frame.map(|(x, y, w, h)| {
            serde_json::json!({ "x": x, "y": y, "w": w, "h": h })
        });
        let value_bounded = truncate_chars(self.value.trim(), 240);
        let url_bounded = self.url.as_deref().map(|u| truncate_chars(u.trim(), 512));
        let (intent, suggested_primitive) = infer_customizable_intent(prompt, url_bounded.is_some());

        serde_json::json!({
            "kind": "os_inspect_element",
            "intent": intent,
            "suggested_primitive": suggested_primitive,
            "app": self.app_name,
            "bundle_id": self.bundle_id,
            "pid": self.pid,
            "window_title": self.window_title,
            "role": self.role,
            "subrole": self.subrole,
            "identifier": self.identifier,
            "label": label,
            "title": self.title,
            "description": self.description,
            "value": value_bounded,
            "url": url_bounded,
            "click": { "x": self.click_x, "y": self.click_y },
            "frame": bounds,
            "crop_path": self.crop_path,
            "target": {
                "app": self.app_name,
                "bundle_id": self.bundle_id,
                "pid": self.pid,
                "window_title": self.window_title,
                "role": self.role,
                "subrole": self.subrole,
                "identifier": self.identifier,
                "label": label,
                "value": value_bounded,
                "url": url_bounded,
                "bounds": bounds,
                "click": { "x": self.click_x, "y": self.click_y },
                "crop_path": self.crop_path,
            }
        })
    }
}

/// Infer a customizable-software intent and suggested World CLI primitive from a plain-English prompt.
/// Zero UI friction: users just type "hide this sidebar" or "turn this into a widget" and connected
/// agents receive an explicit, validated `(intent, suggested_primitive)` hint alongside the raw prompt.
pub fn infer_customizable_intent(prompt: &str, has_browser_url: bool) -> (&'static str, &'static str) {
    let q = prompt.trim().to_lowercase();
    if q.is_empty() {
        return if has_browser_url {
            ("mod", "world mod")
        } else {
            ("inspect", "world see")
        };
    }

    if contains_any(
        &q,
        &[
            "widget",
            "iphone",
            "home screen",
            "homescreen",
            "lock screen",
            "glance",
            "status card",
            "dashboard tile",
        ],
    ) {
        return ("widget", "world widget");
    }

    if contains_any(
        &q,
        &[
            "hide ",
            "remove ",
            "restyle",
            "style ",
            "css",
            "dark mode",
            "theme ",
            "font ",
            "mod ",
            "customize",
            "customise",
            "shortcut",
            "hotkey",
            "keybind",
            "overlay",
            "hud",
            "replace ",
            "declutter",
            "clean up",
        ],
    ) {
        return ("mod", "world mod");
    }

    if contains_any(
        &q,
        &[
            "automate",
            "whenever",
            "every time",
            "watch ",
            "monitor ",
            "notify ",
            "alert me",
            "trigger",
            "workflow",
            "when this changes",
            "auto-",
            "schedule",
        ],
    ) {
        return ("automate", "world event");
    }

    if contains_any(
        &q,
        &[
            "display",
            "virtual desktop",
            "vdesktop",
            "isolate",
            "sandbox",
            "background desktop",
        ],
    ) {
        return ("display", "world display");
    }

    if contains_any(
        &q,
        &[
            "space",
            "mini-app",
            "mini app",
            "custom app",
            "triage",
            "deck",
            "viewer",
            "workspace",
            "build an app",
            "build a tool",
        ],
    ) {
        return ("space", "world app");
    }

    if has_browser_url {
        ("mod", "world mod")
    } else {
        ("ask", "world do")
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

#[allow(dead_code)]
pub fn capture_screen_crop(x: f32, y: f32, frame: Option<(f32, f32, f32, f32)>) -> Option<String> {
    let (rx, ry, rw, rh) = if let Some((fx, fy, fw, fh)) = frame {
        if fw >= 8.0 && fh >= 8.0 && fw <= 2400.0 && fh <= 1600.0 {
            let pad = 28.0_f32;
            (
                (fx - pad).max(0.0),
                (fy - pad).max(0.0),
                (fw + pad * 2.0).min(1600.0),
                (fh + pad * 2.0).min(1200.0),
            )
        } else {
            ((x - 180.0).max(0.0), (y - 120.0).max(0.0), 360.0, 240.0)
        }
    } else {
        ((x - 180.0).max(0.0), (y - 120.0).max(0.0), 360.0, 240.0)
    };

    let dir = crate::settings::world_home_dir().join("captures/screens");
    let _ = std::fs::create_dir_all(&dir);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("inspect-{ts}.png"));
    let path_str = path.to_string_lossy().to_string();

    #[cfg(target_os = "macos")]
    {
        let rect_arg = format!(
            "{},{},{},{}",
            rx.round() as i32,
            ry.round() as i32,
            rw.round().max(16.0) as i32,
            rh.round().max(16.0) as i32
        );
        let status = std::process::Command::new("/usr/sbin/screencapture")
            .args(["-x", "-R", &rect_arg, &path_str])
            .status()
            .ok()?;
        if status.success() && path.is_file() {
            return Some(path_str);
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (rx, ry, rw, rh, path_str);
    }

    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PermissionsStatus {
    pub accessibility: bool,
    pub screen_recording: bool,
}

impl PermissionsStatus {
    pub fn all_granted(self) -> bool {
        self.accessibility && self.screen_recording
    }
}

pub fn check_permissions() -> PermissionsStatus {
    #[cfg(target_os = "macos")]
    {
        macos::check_permissions()
    }
    #[cfg(not(target_os = "macos"))]
    {
        PermissionsStatus {
            accessibility: true,
            screen_recording: true,
        }
    }
}

pub fn open_accessibility_settings() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .spawn();
    }
}

pub fn open_screen_recording_settings() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
            .spawn();
    }
}

pub fn request_screen_recording_prompt() {
    #[cfg(target_os = "macos")]
    {
        macos::request_screen_recording();
    }
}

pub struct GlobalInspector {
    enabled: Arc<AtomicBool>,
}

impl GlobalInspector {
    pub fn start<F>(on_event: F) -> Self
    where
        F: Fn(InspectEvent) + Send + Sync + 'static,
    {
        let enabled = Arc::new(AtomicBool::new(true));
        #[cfg(target_os = "macos")]
        {
            macos::spawn_event_tap(enabled.clone(), Arc::new(on_event));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = on_event;
        }
        Self { enabled }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn toggle(&self) -> bool {
        let prev = self.enabled.fetch_xor(true, Ordering::Relaxed);
        !prev
    }
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infer_intent_maps_customizable_software_prompts() {
        assert_eq!(infer_customizable_intent("hide this sidebar", true), ("mod", "world mod"));
        assert_eq!(
            infer_customizable_intent("turn this into an iPhone widget", false),
            ("widget", "world widget")
        );
        assert_eq!(
            infer_customizable_intent("notify me whenever this count changes", false),
            ("automate", "world event")
        );
        assert_eq!(
            infer_customizable_intent("isolate this site in a virtual desktop", true),
            ("display", "world display")
        );
        assert_eq!(
            infer_customizable_intent("build a mini-app triage deck for this", false),
            ("space", "world app")
        );
        assert_eq!(infer_customizable_intent("what is this", true), ("mod", "world mod"));
        assert_eq!(infer_customizable_intent("what is this", false), ("ask", "world do"));
    }

    #[test]
    fn to_ask_context_json_includes_structured_target_and_bounds_value() {
        let target = InspectTarget {
            app_name: "Google Chrome".into(),
            bundle_id: "com.google.Chrome".into(),
            pid: 4242,
            window_title: "Inbox — Linear".into(),
            role: "AXButton".into(),
            subrole: String::new(),
            identifier: "submit-btn".into(),
            title: "Submit".into(),
            description: String::new(),
            value: "x".repeat(400),
            url: Some("https://linear.app/world/inbox".into()),
            click_x: 120.0,
            click_y: 240.0,
            frame: Some((100.0, 220.0, 80.0, 32.0)),
            crop_path: Some("/tmp/crop.png".into()),
        };

        let ctx = target.to_ask_context_json("turn this into a widget");
        assert_eq!(ctx["kind"], "os_inspect_element");
        assert_eq!(ctx["intent"], "widget");
        assert_eq!(ctx["suggested_primitive"], "world widget");
        assert_eq!(ctx["window_title"], "Inbox — Linear");
        assert_eq!(ctx["identifier"], "submit-btn");
        assert_eq!(ctx["url"], "https://linear.app/world/inbox");
        assert_eq!(ctx["target"]["label"], "Submit");
        assert_eq!(ctx["target"]["bounds"]["w"], 80.0);
        // Value must be bounded (240 chars + ellipsis)
        assert!(ctx["value"].as_str().unwrap().chars().count() <= 241);
    }
}
