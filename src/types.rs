//! Wire protocol types shared between CLI client and daemon server.
use serde::{Deserialize, Serialize};

pub const DEFAULT_PORT: u16 = 47831;
pub const NATIVE_HEADER: &str = "x-world-native";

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

fn default_max_width() -> u32 {
    1280
}

fn default_quality() -> u8 {
    78
}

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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxRequest {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub press: Option<String>,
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
    Open {
        target: String,
    },
    Focus {
        #[serde(default)]
        id: Option<u32>,
        #[serde(default)]
        query: Option<String>,
    },
    Press {
        id: String,
    },
    Sleep {
        ms: u64,
    },
    Wait {
        #[serde(default)]
        window: Option<String>,
        #[serde(default = "default_wait_ms")]
        timeout_ms: u64,
    },
}

fn default_left_button() -> u8 {
    1
}
fn default_one() -> u8 {
    1
}
fn default_drag_ms() -> u32 {
    240
}
fn default_wait_ms() -> u64 {
    5000
}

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
