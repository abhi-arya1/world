//! Wire protocol types shared between CLI client and daemon server.
use serde::{Deserialize, Serialize};

pub const DEFAULT_PORT: u16 = 47831;
pub const NATIVE_HEADER: &str = "x-world-native";
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024; // 2 MiB safety cap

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
    pub pid: u32,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeeRequest {
    #[serde(default = "default_max_width")]
    pub max_width: u32,
    #[serde(default = "default_quality")]
    pub quality: u8,
    #[serde(default)]
    pub region: Option<Rect>,
    #[serde(default)]
    pub windows: bool,
}

fn default_max_width() -> u32 { 1280 }
fn default_quality() -> u8 { 78 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeeResponse {
    pub ok: bool,
    pub screen: (u16, u16),
    pub width: u32,
    pub height: u32,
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
    #[serde(default = "default_wait_ms")]
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxRequest {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub press: Option<String>,
    /// Optional window ID to inspect/press in the background (macOS AXUIElementCreateApplication).
    #[serde(default)]
    pub window: Option<u32>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Step {
    Click {
        x: i32,
        y: i32,
        #[serde(default = "default_left_button")]
        button: u8,
        #[serde(default = "default_one")]
        clicks: u8,
        /// Repeat the click action `count` times with `gap_ms` between repeats.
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
        #[serde(default = "default_left_button")]
        button: u8,
        #[serde(default = "default_drag_ms")]
        ms: u32,
        /// Repeat the drag `count` times (e.g. multi-swipe 3D orbit or pan in one step).
        #[serde(default = "default_one")]
        count: u8,
        #[serde(default = "default_drag_gap_ms")]
        gap_ms: u64,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    Scroll {
        x: i32,
        y: i32,
        #[serde(default)]
        dx: i32,
        #[serde(default)]
        dy: i32,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    Key {
        combo: String,
        #[serde(default = "default_one")]
        count: u8,
    },
    KeyHold {
        key: String,
        ms: u64,
    },
    Type {
        text: String,
        #[serde(default)]
        enter: bool,
    },
    Paste {
        text: String,
        #[serde(default)]
        enter: bool,
    },
    /// Paste a list of lines/items in sequence (e.g. equations, spreadsheet rows, form lines).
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
        #[serde(default = "default_wait_ms")]
        timeout_ms: u64,
    },
    Focus {
        #[serde(default)]
        id: Option<u32>,
        #[serde(default)]
        query: Option<String>,
    },
    /// Press an Accessibility control by exact ID OR by name/role substring query.
    Press {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        window: Option<u32>,
    },
    /// Guard mid-batch: assert active window still matches `window` / `app` substring.
    Expect {
        #[serde(default)]
        window: Option<String>,
        #[serde(default)]
        app: Option<String>,
    },
    Sleep {
        ms: u64,
    },
    /// Wait for pixels to stabilize mid-batch (returns early as soon as screen settles).
    Settle {
        #[serde(default = "default_settle_ms")]
        max_ms: u64,
    },
    /// Wait for a window matching `window` substring (or an AX control matching `ax` substring).
    Wait {
        #[serde(default)]
        window: Option<String>,
        #[serde(default)]
        ax: Option<String>,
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
fn default_wait_ms() -> u64 { 5000 }
fn default_settle_ms() -> u64 { 600 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRequest {
    pub steps: Vec<Step>,
    /// Optional visual settle after the last step (0 = no wait).
    #[serde(default)]
    pub settle_ms: u64,
    /// Optional inline screenshot after steps complete.
    #[serde(default)]
    pub see: bool,
    #[serde(default = "default_max_width")]
    pub max_width: u32,
    #[serde(default = "default_quality")]
    pub quality: u8,
    /// Optional crop region for the trailing `see` screenshot.
    #[serde(default)]
    pub region: Option<Rect>,
    /// Optional focus guard: abort before input if active window title/app does not match.
    #[serde(default)]
    pub expect_window: Option<String>,
    /// Optional focus guard: abort before input if active app does not match.
    #[serde(default)]
    pub expect_app: Option<String>,
    /// Optional human-yield: abort before input if HID idle < threshold ms or mouse button held.
    #[serde(default)]
    pub yield_human_ms: Option<u64>,
    /// Continue executing remaining steps even if a step errors (default: stop on first error).
    #[serde(default)]
    pub continue_on_error: bool,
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
    pub image_size: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub ok: bool,
    pub error: String,
}
