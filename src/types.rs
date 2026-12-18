//! Wire protocol types shared between CLI client and daemon server.
use serde::{Deserialize, Deserializer, Serialize};

pub const DEFAULT_PORT: u16 = 47831;
pub const NATIVE_HEADER: &str = "x-world-native";
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024; // 32 MiB cap (supports push/pull file transfer)
pub const MAX_TRANSFER_BYTES: usize = 20 * 1024 * 1024; // 20 MiB raw file cap

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn is_valid(&self) -> bool {
        self.w > 0 && self.h > 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u32,
    pub pid: u32,
    pub app: String,
    pub title: String,
    pub bounds: Rect,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub minimized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointerInfo {
    pub x: i32,
    pub y: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default)]
    pub buttons_down: bool,
    #[serde(default)]
    pub modifiers_down: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hid_idle_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlInfo {
    pub id: String,
    pub role: String,
    pub name: String,
    pub enabled: bool,
    pub focused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Rect>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResponse {
    pub ok: bool,
    pub version: String,
    pub platform: String,
    pub hostname: String,
    pub screen: (u16, u16),
    pub screen_recording: bool,
    pub accessibility: bool,
    #[serde(default = "default_true")]
    pub exec_enabled: bool,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<WindowInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<PointerInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_apps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_dns: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_auth_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowsResponse {
    pub ok: bool,
    pub screen: (u16, u16),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<WindowInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<PointerInfo>,
    pub windows: Vec<WindowInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormatKind {
    #[default]
    #[serde(alias = "jpg")]
    Jpeg,
    Png,
}

impl ImageFormatKind {
    pub fn ext(self) -> &'static str {
        match self {
            ImageFormatKind::Jpeg => "jpg",
            ImageFormatKind::Png => "png",
        }
    }
}

/// Coordinate space for pointer steps (`click`, `move`, `drag`, `scroll`) and `ax --at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CoordSpace {
    /// Logical desktop coordinates `0..screen_w x 0..screen_h` (default for backward compatibility).
    #[default]
    Screen,
    /// Pixel coordinates directly matching the last `see` screenshot (or explicit `coord_width`/`coord_height`),
    /// automatically mapped back to logical desktop coordinates (including cropped `region` offsets).
    Image,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeeRequest {
    #[serde(default = "default_max_width")]
    pub max_width: u32,
    #[serde(default = "default_quality")]
    pub quality: u8,
    #[serde(default)]
    pub format: ImageFormatKind,
    #[serde(default)]
    pub region: Option<Rect>,
    #[serde(default)]
    pub windows: bool,
    /// Draw a subtle crosshair/dot at the current cursor position on the returned image.
    #[serde(default)]
    pub cursor: bool,
}

fn default_max_width() -> u32 { 1024 }
fn default_quality() -> u8 { 78 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeeResponse {
    pub ok: bool,
    pub screen: (u16, u16),
    pub width: u32,
    pub height: u32,
    /// Multiply image pixel X by scale_x (and add region.x if cropped) to get logical desktop X.
    #[serde(default = "default_scale_one")]
    pub scale_x: f32,
    /// Multiply image pixel Y by scale_y (and add region.y if cropped) to get logical desktop Y.
    #[serde(default = "default_scale_one")]
    pub scale_y: f32,
    #[serde(default)]
    pub format: ImageFormatKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<WindowInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<PointerInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<WindowInfo>,
    pub jpeg_b64: String,
    pub elapsed_ms: u64,
}

fn default_scale_one() -> f32 { 1.0 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardRequest {
    /// If Some, sets the clipboard text; if None, reads the current clipboard text.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardResponse {
    pub ok: bool,
    pub text: String,
    pub size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FocusRequest {
    #[serde(default)]
    pub id: Option<u32>,
    #[serde(default)]
    pub query: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRequest {
    pub target: String,
    #[serde(default)]
    pub wait: Option<String>,
    /// Optional app substring filter for `--wait` (e.g. "Chrome"), preventing accidental match on terminal titles.
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default = "default_wait_ms")]
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxRequest {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub press: Option<String>,
    #[serde(default)]
    pub window: Option<u32>,
    /// Optional point [x, y] to hit-test which accessibility control sits underneath.
    #[serde(default)]
    pub at: Option<(i32, i32)>,
    #[serde(default)]
    pub coord_space: CoordSpace,
    #[serde(default)]
    pub coord_width: Option<u32>,
    #[serde(default)]
    pub coord_height: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<WindowInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressed: Option<bool>,
    #[serde(default)]
    pub controls: Vec<ControlInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Remote shell execution request (`POST /exec`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecRequest {
    pub command: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "default_exec_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub stdin: Option<String>,
}

fn default_exec_timeout_ms() -> u64 { 30_000 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecResponse {
    pub ok: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub elapsed_ms: u64,
}

/// Remote file push (`POST /fs/write`) and pull (`POST /fs/read`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileReadRequest {
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileReadResponse {
    pub ok: bool,
    pub path: String,
    pub size: usize,
    pub data_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileWriteRequest {
    pub path: String,
    pub data_b64: String,
    #[serde(default = "default_true")]
    pub mkdirs: bool,
    #[serde(default)]
    pub mode: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileWriteResponse {
    pub ok: bool,
    pub path: String,
    pub size: usize,
}

/// Forgiving deserializer for mouse button: accepts 1/2/3 OR "left"/"middle"/"right" (case-insensitive).
fn deserialize_button<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: Deserializer<'de>,
{
    struct ButtonVisitor;
    impl<'de> serde::de::Visitor<'de> for ButtonVisitor {
        type Value = u8;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(f, r#"mouse button: 1|2|3 or "left"|"middle"|"right""#)
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<u8, E> {
            match v {
                1..=3 => Ok(v as u8),
                _ => Err(E::custom(format!("invalid button {v}; expected 1 (left), 2 (middle), or 3 (right)"))),
            }
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<u8, E> {
            if (1..=3).contains(&v) {
                Ok(v as u8)
            } else {
                Err(E::custom(format!("invalid button {v}; expected 1 (left), 2 (middle), or 3 (right)")))
            }
        }
        fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<u8, E> {
            match s.trim().to_ascii_lowercase().as_str() {
                "1" | "left" | "l" | "primary" => Ok(1),
                "2" | "middle" | "m" | "center" => Ok(2),
                "3" | "right" | "r" | "secondary" => Ok(3),
                other => Err(E::custom(format!(r#"invalid button "{other}"; expected "left", "middle", "right", or 1|2|3"#))),
            }
        }
    }
    deserializer.deserialize_any(ButtonVisitor)
}

/// Normalize forgiving step JSON shapes before deserializing into `Step`:
/// - Accepts canonical `{"op": "click", "x": 10, "y": 20}`
/// - Also accepts externally-tagged `{"click": {"x": 10, "y": 20}}` or `{"sleep": 250}`
/// - Also normalizes `{"op": "focus", "target": "Chrome"}` or `{"op": "focus", "target": 81742}` into `query`/`id`
pub fn normalize_step_value(val: serde_json::Value) -> serde_json::Value {
    let serde_json::Value::Object(mut map) = val else {
        return val;
    };
    // Case 1: externally-tagged single-key object without "op" (e.g. {"click": {"x": 10, "y": 20}})
    if !map.contains_key("op") && map.len() == 1 {
        let key = map.keys().next().cloned().unwrap_or_default();
        if let Some(inner) = map.remove(&key) {
            match inner {
                serde_json::Value::Object(mut inner_map) => {
                    inner_map.insert("op".into(), serde_json::Value::String(key));
                    map = inner_map;
                }
                serde_json::Value::Number(n) if key == "sleep" || key == "pause" => {
                    map.insert("op".into(), serde_json::Value::String("sleep".into()));
                    map.insert("ms".into(), serde_json::Value::Number(n));
                }
                serde_json::Value::Number(n) if key == "settle" || key == "wait_settle" => {
                    map.insert("op".into(), serde_json::Value::String("settle".into()));
                    map.insert("max_ms".into(), serde_json::Value::Number(n));
                }
                serde_json::Value::String(s) if key == "key" || key == "hotkey" || key == "press_key" => {
                    map.insert("op".into(), serde_json::Value::String("key".into()));
                    map.insert("combo".into(), serde_json::Value::String(s));
                }
                serde_json::Value::String(s) if key == "paste" || key == "paste_text" => {
                    map.insert("op".into(), serde_json::Value::String("paste".into()));
                    map.insert("text".into(), serde_json::Value::String(s));
                }
                serde_json::Value::String(s) if key == "type" || key == "type_text" => {
                    map.insert("op".into(), serde_json::Value::String("type".into()));
                    map.insert("text".into(), serde_json::Value::String(s));
                }
                serde_json::Value::String(s) if key == "focus" => {
                    map.insert("op".into(), serde_json::Value::String("focus".into()));
                    map.insert("query".into(), serde_json::Value::String(s));
                }
                serde_json::Value::String(s) if key == "open" => {
                    map.insert("op".into(), serde_json::Value::String("open".into()));
                    map.insert("target".into(), serde_json::Value::String(s));
                }
                other => {
                    map.insert(key, other);
                }
            }
        }
    }

    // Case 2: normalize `focus` with `target` or `window` -> `id` (if integer) or `query` (if string)
    if map.get("op").and_then(|v| v.as_str()) == Some("focus") {
        let alias = map.remove("target").or_else(|| map.remove("window"));
        if let Some(target) = alias {
            match target {
                serde_json::Value::Number(n) => {
                    map.entry("id".to_string()).or_insert(serde_json::Value::Number(n));
                }
                serde_json::Value::String(s) => {
                    if let Ok(id_num) = s.trim().parse::<u64>() {
                        map.entry("id".to_string()).or_insert(serde_json::Value::Number(id_num.into()));
                    } else {
                        map.entry("query".to_string()).or_insert(serde_json::Value::String(s));
                    }
                }
                _ => {}
            }
        }
    }

    // Case 3: normalize legacy/natural `expect_window` -> `expect`
    if map.get("op").and_then(|v| v.as_str()) == Some("expect_window") {
        map.insert("op".into(), serde_json::Value::String("expect".into()));
        if let Some(q) = map.remove("query") {
            map.entry("window".to_string()).or_insert(q);
        }
    }

    serde_json::Value::Object(map)
}

pub fn parse_steps_json(raw: &str) -> anyhow::Result<Vec<Step>> {
    let vals: Vec<serde_json::Value> = serde_json::from_str(raw)?;
    vals.into_iter()
        .enumerate()
        .map(|(idx, v)| {
            let norm = normalize_step_value(v);
            serde_json::from_value::<Step>(norm)
                .map_err(|e| anyhow::anyhow!("step[{idx}]: {e}"))
        })
        .collect()
}

fn deserialize_steps<'de, D>(deserializer: D) -> Result<Vec<Step>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw: Vec<serde_json::Value> = Vec::deserialize(deserializer)?;
    raw.into_iter()
        .enumerate()
        .map(|(idx, v)| {
            let norm = normalize_step_value(v);
            serde_json::from_value::<Step>(norm)
                .map_err(|e| serde::de::Error::custom(format!("step[{idx}]: {e}")))
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Step {
    Click {
        #[serde(default)]
        x: Option<i32>,
        #[serde(default)]
        y: Option<i32>,
        /// Optional accessibility label/role substring to locate and click (works on both macOS & Linux AT-SPI).
        #[serde(default, alias = "query", alias = "label")]
        text: Option<String>,
        /// Optional exact AX control ID from world.ax().
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        window: Option<u32>,
        #[serde(default = "default_left_button", deserialize_with = "deserialize_button")]
        button: u8,
        #[serde(default = "default_one")]
        clicks: u8,
        #[serde(default = "default_one")]
        count: u8,
        #[serde(default = "default_gap_ms")]
        gap_ms: u64,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    Move {
        x: i32,
        y: i32,
        #[serde(default)]
        instant: bool,
    },
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        #[serde(default = "default_left_button", deserialize_with = "deserialize_button")]
        button: u8,
        #[serde(default = "default_drag_ms")]
        ms: u32,
        #[serde(default = "default_one")]
        count: u8,
        #[serde(default = "default_drag_gap_ms")]
        gap_ms: u64,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    Scroll {
        /// Optional X coordinate (defaults to current pointer X or active window center).
        #[serde(default)]
        x: Option<i32>,
        /// Optional Y coordinate (defaults to current pointer Y or active window center).
        #[serde(default)]
        y: Option<i32>,
        #[serde(default)]
        dx: i32,
        #[serde(default)]
        dy: i32,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    #[serde(alias = "press_key", alias = "hotkey")]
    Key {
        #[serde(alias = "key")]
        combo: String,
        #[serde(default = "default_one")]
        count: u8,
    },
    KeyHold {
        key: String,
        ms: u64,
    },
    #[serde(alias = "type_text")]
    Type {
        text: String,
        #[serde(default)]
        enter: bool,
    },
    #[serde(alias = "paste_text")]
    Paste {
        text: String,
        #[serde(default)]
        enter: bool,
    },
    PasteLines {
        lines: Vec<String>,
        #[serde(default = "default_true")]
        enter: bool,
        #[serde(default = "default_line_gap_ms")]
        gap_ms: u64,
    },
    Open {
        target: String,
        #[serde(default)]
        wait: Option<String>,
        #[serde(default)]
        app: Option<String>,
        #[serde(default = "default_wait_ms")]
        timeout_ms: u64,
    },
    Focus {
        #[serde(default)]
        id: Option<u32>,
        #[serde(default)]
        query: Option<String>,
    },
    /// Chromium only: require exactly one matching, actionable element.
    WebFill {
        selector: String,
        text: String,
        #[serde(default)]
        enter: bool,
    },
    WebClick { selector: String },
    WebWait {
        selector: String,
        #[serde(default = "default_wait_ms")]
        timeout_ms: u64,
    },
    Press {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        window: Option<u32>,
    },
    Expect {
        #[serde(default)]
        window: Option<String>,
        #[serde(default)]
        app: Option<String>,
    },
    #[serde(alias = "pause")]
    Sleep {
        ms: u64,
    },
    #[serde(alias = "wait_settle")]
    Settle {
        #[serde(default = "default_settle_ms", alias = "ms")]
        max_ms: u64,
    },
    Wait {
        #[serde(default)]
        window: Option<String>,
        #[serde(default)]
        app: Option<String>,
        #[serde(default)]
        ax: Option<String>,
        #[serde(default)]
        ms: Option<u64>,
        #[serde(default = "default_wait_ms")]
        timeout_ms: u64,
    },
}

fn default_left_button() -> u8 { 1 }
fn default_one() -> u8 { 1 }
fn default_true() -> bool { true }
fn default_gap_ms() -> u64 { 60 }
fn default_drag_gap_ms() -> u64 { 120 }
fn default_line_gap_ms() -> u64 { 70 }
fn default_drag_ms() -> u32 { 240 }
fn default_wait_ms() -> u64 { 12000 }
fn default_settle_ms() -> u64 { 600 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRequest {
    #[serde(deserialize_with = "deserialize_steps")]
    pub steps: Vec<Step>,
    #[serde(default = "default_run_settle_ms")]
    pub settle_ms: u64,
    #[serde(default)]
    pub see: bool,
    #[serde(default = "default_max_width")]
    pub max_width: u32,
    #[serde(default = "default_quality")]
    pub quality: u8,
    #[serde(default)]
    pub format: ImageFormatKind,
    #[serde(default)]
    pub region: Option<Rect>,
    /// Draw a subtle crosshair/dot at the current cursor position on the trailing `see` image.
    #[serde(default)]
    pub cursor: bool,
    /// Coordinate space for pointer steps (`screen` logical desktop pixels or `image` screenshot pixels).
    #[serde(default)]
    pub coord_space: CoordSpace,
    /// Optional explicit source image width when mapping image-space coordinates (implies `coord_space: image`).
    #[serde(default)]
    pub coord_width: Option<u32>,
    /// Optional explicit source image height when mapping image-space coordinates (implies `coord_space: image`).
    #[serde(default)]
    pub coord_height: Option<u32>,
    #[serde(default)]
    pub expect_window: Option<String>,
    #[serde(default)]
    pub expect_app: Option<String>,
    #[serde(default)]
    pub yield_human_ms: Option<u64>,
    #[serde(default)]
    pub continue_on_error: bool,
}

fn default_run_settle_ms() -> u64 { 550 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub index: usize,
    pub op: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_step: Option<usize>,
    pub steps_done: usize,
    pub results: Vec<StepResult>,
    pub elapsed_ms: u64,
    pub settled_ms: u64,
    pub screen: (u16, u16),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<WindowInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<PointerInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jpeg_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ImageFormatKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_size: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_y: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub ok: bool,
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_wait_accepts_ms_and_normalizes_focus_and_expect_window() {
        let steps = parse_steps_json(
            r#"[
                {"op": "wait", "ms": 350},
                {"op": "focus", "window": 12345},
                {"op": "focus", "window": "Chrome"},
                {"op": "expect_window", "query": "Open Files"}
            ]"#,
        )
        .unwrap();
        assert_eq!(steps.len(), 4);
        match &steps[0] {
            Step::Wait { ms, window, ax, .. } => {
                assert_eq!(*ms, Some(350));
                assert!(window.is_none() && ax.is_none());
            }
            other => panic!("expected Step::Wait, got {other:?}"),
        }
        match &steps[1] {
            Step::Focus { id, query } => {
                assert_eq!(*id, Some(12345));
                assert!(query.is_none());
            }
            other => panic!("expected Step::Focus, got {other:?}"),
        }
        match &steps[2] {
            Step::Focus { id, query } => {
                assert!(id.is_none());
                assert_eq!(query.as_deref(), Some("Chrome"));
            }
            other => panic!("expected Step::Focus, got {other:?}"),
        }
        match &steps[3] {
            Step::Expect { window, app } => {
                assert_eq!(window.as_deref(), Some("Open Files"));
                assert!(app.is_none());
            }
            other => panic!("expected Step::Expect, got {other:?}"),
        }
    }
}
