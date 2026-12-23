//! Batched GUI action steps, normalization, and RunRequest / RunResponse types.
use serde::{Deserialize, Deserializer, Serialize};

use super::desktop::{
    AxMode, ControlInfo, CoordSpace, ImageFormatKind, PointerInfo, Rect, WindowInfo,
    default_max_width, default_quality,
};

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
pub(super) fn default_true() -> bool { true }
fn default_gap_ms() -> u64 { 60 }
fn default_drag_gap_ms() -> u64 { 120 }
fn default_line_gap_ms() -> u64 { 70 }
fn default_drag_ms() -> u32 { 240 }
pub(super) fn default_wait_ms() -> u64 { 12000 }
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

