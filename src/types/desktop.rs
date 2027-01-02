//! Core desktop geometry, window, screenshot, clipboard, AX, exec, and file-transfer types.
use serde::{Deserialize, Deserializer, Serialize};

use super::steps::{default_true, default_wait_ms};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_disk_access: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcc_identity: Option<crate::platform::TccIdentity>,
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
    /// Pixel coordinates mapped via explicit `coord_width`/`coord_height` to logical desktop coordinates.
    Image,
}

/// Controls optional inline accessibility-control return on `see` and `run`:
/// - `false` / `"none"` (default): do not query AX controls
/// - `true` / `"full"`: include interactive native AX controls
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AxMode {
    #[default]
    None,
    Full,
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
        }
    }
}

impl<'de> Deserialize<'de> for AxMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AxModeVisitor;
        impl<'de> serde::de::Visitor<'de> for AxModeVisitor {
            type Value = AxMode;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, r#"boolean or "none" | "full""#)
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<AxMode, E> {
                Ok(if v { AxMode::Full } else { AxMode::None })
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<AxMode, E> {
                match s.trim().to_ascii_lowercase().as_str() {
                    "" | "false" | "none" | "off" | "0" => Ok(AxMode::None),
                    "true" | "full" | "on" | "1" => Ok(AxMode::Full),
                    other => Err(E::custom(format!(r#"invalid ax mode "{other}"; expected true or false"#))),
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

pub(super) fn default_max_width() -> u32 { 1024 }
pub(super) fn default_quality() -> u8 { 78 }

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
    #[serde(default, skip_serializing_if = "is_false")]
    pub stdout_truncated: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stderr_truncated: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// NDJSON event emitted by `POST /exec/stream`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExecStreamEvent {
    Stdout { data: String },
    Stderr { data: String },
    Exit {
        ok: bool,
        exit_code: i32,
        timed_out: bool,
        elapsed_ms: u64,
    },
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

