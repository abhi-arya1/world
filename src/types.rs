//! Wire protocol types shared between CLI client and daemon server.
use serde::{Deserialize, Deserializer, Serialize};

pub const DEFAULT_PORT: u16 = 47831;
pub const DEFAULT_BRIDGE_PORT: u16 = 47832;
pub const NATIVE_HEADER: &str = "x-world-native";
pub const BRIDGE_TOKEN_HEADER: &str = "x-world-token";
pub const DISPLAY_HEADER: &str = "x-world-display";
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
    /// True when the rectangle has positive area and plausible screen coordinates
    /// (filters out AT-SPI2 / GTK unmapped sentinel coordinates like `i32::MIN`).
    pub fn is_valid(&self) -> bool {
        const COORD_LIMIT: i32 = 100_000;
        self.w > 0
            && self.h > 0
            && self.w < COORD_LIMIT
            && self.h < COORD_LIMIT
            && self.x > -COORD_LIMIT
            && self.x < COORD_LIMIT
            && self.y > -COORD_LIMIT
            && self.y < COORD_LIMIT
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
    /// Unique CSS selector when available (e.g. Chromium CDP controls) — directly usable in web_fill/web_click/web_wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_recording: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessibility: Option<bool>,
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

/// Controls optional inline accessibility-control return on `see` and `run`:
/// - `false` / `"none"` (default): do not query AX controls
/// - `true` / `"full"`: include interactive controls (+ unique CSS selectors on Chromium)
/// - `"diff"`: include controls only if changed since the previous inline AX snapshot, else set `ax_unchanged: true`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AxMode {
    #[default]
    None,
    Full,
    Diff,
}

impl AxMode {
    pub fn is_enabled(self) -> bool {
        self != AxMode::None
    }
}

impl Serialize for AxMode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            AxMode::None => serializer.serialize_bool(false),
            AxMode::Full => serializer.serialize_bool(true),
            AxMode::Diff => serializer.serialize_str("diff"),
        }
    }
}

impl<'de> Deserialize<'de> for AxMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AxModeVisitor;
        impl<'de> serde::de::Visitor<'de> for AxModeVisitor {
            type Value = AxMode;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, r#"boolean or "none" | "full" | "diff""#)
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<AxMode, E> {
                Ok(if v { AxMode::Full } else { AxMode::None })
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<AxMode, E> {
                match s.trim().to_ascii_lowercase().as_str() {
                    "" | "false" | "none" | "off" | "0" => Ok(AxMode::None),
                    "true" | "full" | "on" | "1" => Ok(AxMode::Full),
                    "diff" | "delta" | "changes" => Ok(AxMode::Diff),
                    other => Err(E::custom(format!(r#"invalid ax mode "{other}"; expected true, false, or "diff""#))),
                }
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<AxMode, E> {
                Ok(AxMode::None)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<AxMode, E> {
                Ok(AxMode::None)
            }
        }
        deserializer.deserialize_any(AxModeVisitor)
    }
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
    /// Optionally include interactive AX/CDP controls alongside the screenshot (true | false | "diff").
    #[serde(default)]
    pub ax: AxMode,
    /// Optional cap on inline AX controls when `ax` is enabled (default 80).
    #[serde(default)]
    pub ax_limit: Option<usize>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ax: Option<Vec<ControlInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ax_unchanged: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ax_note: Option<String>,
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

impl OpenRequest {
    /// Conservative HTTP client timeout covering open + optional wait + overhead.
    pub fn estimated_timeout(&self) -> std::time::Duration {
        let wait_ms = if self.wait.is_some() { self.timeout_ms.min(60_000) } else { 0 };
        std::time::Duration::from_millis((wait_ms + 15_000).clamp(15_000, 120_000))
    }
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
    /// Optional maximum number of controls to return (agents frequently pass limit).
    #[serde(default)]
    pub limit: Option<usize>,
    /// When true on a CDP-enabled Chromium window, also return visible page text (url, title, innerText).
    #[serde(default)]
    pub text: bool,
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
    pub page_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_title: Option<String>,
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

    // Case 4: normalize common LLM click aliases (double_click, triple_click, right_click, middle_click)
    match map.get("op").and_then(|v| v.as_str()) {
        Some("double_click" | "dblclick") => {
            map.insert("op".into(), serde_json::Value::String("click".into()));
            map.entry("clicks".to_string()).or_insert(serde_json::Value::Number(2.into()));
        }
        Some("triple_click") => {
            map.insert("op".into(), serde_json::Value::String("click".into()));
            map.entry("clicks".to_string()).or_insert(serde_json::Value::Number(3.into()));
        }
        Some("right_click" | "context_click") => {
            map.insert("op".into(), serde_json::Value::String("click".into()));
            map.entry("button".to_string()).or_insert(serde_json::Value::Number(3.into()));
        }
        Some("middle_click") => {
            map.insert("op".into(), serde_json::Value::String("click".into()));
            map.entry("button".to_string()).or_insert(serde_json::Value::Number(2.into()));
        }
        _ => {}
    }

    // Case 5: unified v0.2 ops — collapse overlapping click/press/web_click, fill/web_fill,
    // paste/paste_lines, key/key_hold, and wait/web_wait onto canonical Step variants while
    // keeping every legacy op name working seamlessly.
    match map.get("op").and_then(|v| v.as_str()) {
        Some("click") => {
            let has_xy = map.contains_key("x") || map.contains_key("y");
            let has_sel = map.get("selector").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
            let has_id = map.get("id").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
            let has_custom_btn = map.contains_key("button")
                || map.contains_key("clicks")
                || map.contains_key("count")
                || map.contains_key("modifiers");
            if !has_xy && has_sel {
                map.insert("op".into(), serde_json::Value::String("web_click".into()));
            } else if !has_xy && has_id && !has_custom_btn {
                // Plain {op: "click", id: "cdp:3" | "ax-..."} dispatches native AXPress / trusted CDP click
                map.insert("op".into(), serde_json::Value::String("press".into()));
            }
        }
        Some("fill") => {
            // Forgive common LLM alias `value` alongside canonical `text`
            if !map.contains_key("text") {
                if let Some(v) = map.remove("value") {
                    map.insert("text".into(), v);
                }
            }
            let has_sel = map.get("selector").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
            let has_id = map.get("id").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
            let has_query = map.get("query").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty())
                || map.get("label").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
            if has_sel {
                map.insert("op".into(), serde_json::Value::String("web_fill".into()));
            } else if has_id || has_query {
                map.insert("op".into(), serde_json::Value::String("ax_fill".into()));
            } else {
                // Fallback when fill has no selector/id/query: paste into focused field
                map.insert("op".into(), serde_json::Value::String("paste".into()));
            }
        }
        Some("paste") => {
            if let Some(serde_json::Value::Array(arr)) = map.get("text").cloned() {
                map.remove("text");
                map.insert("op".into(), serde_json::Value::String("paste_lines".into()));
                map.insert("lines".into(), serde_json::Value::Array(arr));
            } else if map.contains_key("lines") {
                map.insert("op".into(), serde_json::Value::String("paste_lines".into()));
            }
        }
        Some("key") => {
            if map.contains_key("ms") {
                map.insert("op".into(), serde_json::Value::String("key_hold".into()));
                if !map.contains_key("key") {
                    if let Some(c) = map.remove("combo") {
                        map.insert("key".into(), c);
                    }
                }
            }
        }
        Some("wait") => {
            if map.get("selector").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty()) {
                map.insert("op".into(), serde_json::Value::String("web_wait".into()));
            }
        }
        Some("open") => {
            // Forgive common LLM forms: {"op":"open","target":"...","wait":3000} or {"wait":true}
            match map.get("wait").cloned() {
                Some(serde_json::Value::Number(n)) => {
                    map.remove("wait");
                    if let Some(ms) = n.as_u64() {
                        if !map.contains_key("timeout_ms") {
                            map.insert("timeout_ms".into(), serde_json::Value::Number(ms.into()));
                        }
                    }
                    let is_http = map
                        .get("target")
                        .and_then(|v| v.as_str())
                        .is_some_and(|t| {
                            let tl = t.trim().to_ascii_lowercase();
                            tl.starts_with("http://") || tl.starts_with("https://")
                        });
                    if is_http {
                        map.insert("wait".into(), serde_json::Value::String("__url__".into()));
                    }
                }
                Some(serde_json::Value::Bool(true)) => {
                    let is_http = map
                        .get("target")
                        .and_then(|v| v.as_str())
                        .is_some_and(|t| {
                            let tl = t.trim().to_ascii_lowercase();
                            tl.starts_with("http://") || tl.starts_with("https://")
                        });
                    if is_http {
                        map.insert("wait".into(), serde_json::Value::String("__url__".into()));
                    } else {
                        map.remove("wait");
                    }
                }
                Some(serde_json::Value::Bool(false)) => {
                    map.remove("wait");
                }
                _ => {}
            }
        }
        _ => {}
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
        #[serde(alias = "value")]
        text: String,
        #[serde(default)]
        enter: bool,
    },
    #[serde(alias = "paste_text")]
    Paste {
        #[serde(alias = "value")]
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
        #[serde(alias = "value")]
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
    /// Fill a native accessibility control (by exact `id` or label `query`) via AT-SPI EditableText / macOS AXValue
    /// with automatic click + Ctrl/Cmd+A + paste fallback.
    AxFill {
        #[serde(default)]
        id: Option<String>,
        #[serde(default, alias = "label")]
        query: Option<String>,
        #[serde(alias = "value")]
        text: String,
        #[serde(default)]
        enter: bool,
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
    /// Optionally include interactive AX/CDP controls in the response (true | false | "diff").
    #[serde(default)]
    pub ax: AxMode,
    /// Optional cap on inline AX controls when `ax` is enabled (default 80).
    #[serde(default)]
    pub ax_limit: Option<usize>,
}

fn default_run_settle_ms() -> u64 { 550 }

impl RunRequest {
    /// Conservative HTTP client timeout derived from declared step budgets so valid
    /// multi-step batches (e.g. sleep + wait + web_wait + settle) never abort mid-flight.
    pub fn estimated_timeout(&self) -> std::time::Duration {
        let mut ms: u64 = 15_000;
        for step in &self.steps {
            ms = ms.saturating_add(match step {
                Step::Sleep { ms } => (*ms).min(15_000),
                Step::Settle { max_ms } => (*max_ms).min(5_000) + 500,
                Step::Wait { ms: Some(d), .. } => (*d).min(15_000),
                Step::Wait { window: None, ax: None, timeout_ms, .. } => (*timeout_ms).min(5_000),
                Step::Wait { timeout_ms, .. } => (*timeout_ms).min(30_000),
                Step::WebWait { timeout_ms, .. } => (*timeout_ms).clamp(50, 30_000) + 500,
                Step::WebClick { .. } | Step::WebFill { .. } => 3_000,
                Step::Open { wait: Some(_), timeout_ms, .. } => (*timeout_ms).min(30_000) + 2_000,
                Step::Open { .. } => 3_000,
                Step::Drag { ms, count, gap_ms, .. } => {
                    let n = u64::from((*count).clamp(1, 20));
                    n * (u64::from((*ms).clamp(40, 3000)) + (*gap_ms).min(2000) + 200)
                }
                Step::Click { count, gap_ms, .. } => {
                    let n = u64::from((*count).clamp(1, 50));
                    n * ((*gap_ms).min(2000) + 150)
                }
                Step::KeyHold { ms, .. } => (*ms).clamp(20, 5_000) + 200,
                Step::PasteLines { lines, gap_ms, .. } => {
                    (lines.len() as u64).min(200) * ((*gap_ms).min(2000) + 120)
                }
                _ => 400,
            });
        }
        ms = ms.saturating_add(self.settle_ms.min(5_000));
        if self.see {
            ms = ms.saturating_add(2_000);
        }
        std::time::Duration::from_millis(ms.clamp(15_000, 180_000))
    }
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ax: Option<Vec<ControlInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ax_unchanged: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ax_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub ok: bool,
    pub error: String,
}

// ---------------------------------------------------------------------------
// Reactive Event Bus, Personal Mod Runtime & Contextual HUD types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldEvent {
    pub seq: u64,
    pub ts_ms: u64,
    pub kind: String,
    pub source: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EventsPollRequest {
    #[serde(default)]
    pub since: Option<u64>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub wait_ms: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventsPollResponse {
    pub ok: bool,
    pub events: Vec<WorldEvent>,
    pub next_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEmitRequest {
    pub kind: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEmitResponse {
    pub ok: bool,
    pub event: WorldEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModSurface {
    Browser,
    Event,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModMatch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub surface: ModSurface,
    #[serde(default)]
    pub r#match: ModMatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModInfo {
    pub path: String,
    pub updated_ms: u64,
    pub files: Vec<String>,
    pub manifest: ModManifest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserModBundle {
    pub id: String,
    pub name: String,
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub js: Option<String>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModsListResponse {
    pub ok: bool,
    pub mods_dir: String,
    pub mods: Vec<ModInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModToggleRequest {
    pub id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModInitRequest {
    pub id: String,
    pub surface: ModSurface,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub app: Option<String>,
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

    #[test]
    fn normalizes_click_aliases_and_estimates_dynamic_run_timeout() {
        let steps = parse_steps_json(
            r##"[
                {"op": "double_click", "x": 100, "y": 200},
                {"op": "right_click", "x": 50, "y": 60},
                {"op": "middle_click", "x": 10, "y": 20},
                {"op": "sleep", "ms": 15000},
                {"op": "sleep", "ms": 15000},
                {"op": "web_wait", "selector": "#done", "timeout_ms": 12000}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 6);
        match &steps[0] {
            Step::Click { clicks, button, x, y, .. } => {
                assert_eq!(*clicks, 2);
                assert_eq!(*button, 1);
                assert_eq!(*x, Some(100));
                assert_eq!(*y, Some(200));
            }
            other => panic!("expected double click, got {other:?}"),
        }
        match &steps[1] {
            Step::Click { button, .. } => assert_eq!(*button, 3),
            other => panic!("expected right click, got {other:?}"),
        }
        match &steps[2] {
            Step::Click { button, .. } => assert_eq!(*button, 2),
            other => panic!("expected middle click, got {other:?}"),
        }
        let req = RunRequest {
            steps,
            settle_ms: 550,
            see: true,
            max_width: 1024,
            quality: 78,
            format: ImageFormatKind::Jpeg,
            region: None,
            cursor: false,
            coord_space: CoordSpace::Image,
            coord_width: None,
            coord_height: None,
            expect_window: None,
            expect_app: None,
            yield_human_ms: None,
            continue_on_error: false,
            ax: AxMode::None,
            ax_limit: None,
        };
        let timeout = req.estimated_timeout();
        assert!(timeout.as_secs() >= 55, "expected dynamic timeout >= 55s, got {timeout:?}");
        assert!(timeout.as_secs() <= 180);
    }

    #[test]
    fn unified_v02_ops_and_ax_mode_deserialize() {
        let steps = parse_steps_json(
            r##"[
                {"op": "click", "selector": "#submit"},
                {"op": "click", "id": "cdp:3"},
                {"op": "fill", "selector": "#email", "text": "a@b.com", "enter": true},
                {"op": "fill", "text": "fallback paste"},
                {"op": "paste", "text": ["line1", "line2"], "enter": true},
                {"op": "key", "combo": "space", "ms": 400},
                {"op": "wait", "selector": "#done", "timeout_ms": 2500}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 7);
        assert!(matches!(&steps[0], Step::WebClick { selector } if selector == "#submit"));
        assert!(matches!(&steps[1], Step::Press { id: Some(id), .. } if id == "cdp:3"));
        assert!(matches!(&steps[2], Step::WebFill { selector, text, enter: true } if selector == "#email" && text == "a@b.com"));
        assert!(matches!(&steps[3], Step::Paste { text, enter: false } if text == "fallback paste"));
        let ax_fill_steps = parse_steps_json(
            r##"[
                {"op": "fill", "id": "ax-12345678", "text": "32"},
                {"op": "fill", "query": "Quantity", "value": "64", "enter": true}
            ]"##,
        )
        .unwrap();
        assert!(matches!(&ax_fill_steps[0], Step::AxFill { id: Some(id), text, enter: false, .. } if id == "ax-12345678" && text == "32"));
        assert!(matches!(&ax_fill_steps[1], Step::AxFill { query: Some(q), text, enter: true, .. } if q == "Quantity" && text == "64"));
        assert!(matches!(&steps[4], Step::PasteLines { lines, enter: true, .. } if lines.len() == 2));
        assert!(matches!(&steps[5], Step::KeyHold { key, ms: 400 } if key == "space"));
        assert!(matches!(&steps[6], Step::WebWait { selector, timeout_ms: 2500 } if selector == "#done"));

        assert_eq!(serde_json::from_str::<AxMode>("false").unwrap(), AxMode::None);
        assert_eq!(serde_json::from_str::<AxMode>("true").unwrap(), AxMode::Full);
        assert_eq!(serde_json::from_str::<AxMode>(r#""diff""#).unwrap(), AxMode::Diff);
    }

    #[test]
    fn fill_and_web_fill_accept_value_alias() {
        let steps = parse_steps_json(
            r##"[
                {"op": "fill", "selector": "#email", "value": "devin@example.com", "enter": true},
                {"op": "web_fill", "selector": "#name", "value": "Alice"},
                {"op": "fill", "value": "focused-value"},
                {"op": "paste", "value": "pasted-value"},
                {"op": "type", "value": "typed-value"}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 5);
        assert!(matches!(&steps[0], Step::WebFill { selector, text, enter: true } if selector == "#email" && text == "devin@example.com"));
        assert!(matches!(&steps[1], Step::WebFill { selector, text, enter: false } if selector == "#name" && text == "Alice"));
        assert!(matches!(&steps[2], Step::Paste { text, enter: false } if text == "focused-value"));
        assert!(matches!(&steps[3], Step::Paste { text, enter: false } if text == "pasted-value"));
        assert!(matches!(&steps[4], Step::Type { text, enter: false } if text == "typed-value"));
    }

    #[test]
    fn open_step_tolerates_numeric_and_bool_wait_and_rect_rejects_sentinels() {
        let steps = parse_steps_json(
            r##"[
                {"op": "open", "target": "http://127.0.0.1:4192/?r=2", "wait": 3000},
                {"op": "open", "target": "https://example.com", "wait": true},
                {"op": "open", "target": "https://example.com", "wait": false},
                {"op": "open", "target": "/tmp/doc.txt", "wait": 1500}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 4);
        assert!(matches!(
            &steps[0],
            Step::Open { target, wait: Some(w), timeout_ms: 3000, .. }
                if target == "http://127.0.0.1:4192/?r=2" && w == "__url__"
        ));
        assert!(matches!(
            &steps[1],
            Step::Open { wait: Some(w), .. } if w == "__url__"
        ));
        assert!(matches!(&steps[2], Step::Open { wait: None, .. }));
        assert!(matches!(
            &steps[3],
            Step::Open { wait: None, timeout_ms: 1500, .. }
        ));

        assert!(Rect { x: 10, y: 20, w: 100, h: 40 }.is_valid());
        assert!(!Rect { x: i32::MIN, y: i32::MIN, w: 100, h: 40 }.is_valid());
        assert!(!Rect { x: 0, y: 0, w: 0, h: 40 }.is_valid());
    }
}
