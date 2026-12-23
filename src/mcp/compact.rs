use crate::types::*;
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};

pub(super) fn parse_region_arg(args: &Value) -> Result<Option<Rect>> {
    let Some(r) = args.get("region") else {
        return Ok(None);
    };
    if r.is_null() {
        return Ok(None);
    }
    let rect: Rect = serde_json::from_value(r.clone()).context("invalid region object {x,y,w,h}")?;
    Ok(Some(rect))
}

pub(super) fn parse_format_arg(args: &Value) -> ImageFormatKind {
    match args.get("format").and_then(|v| v.as_str()).map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("png") => ImageFormatKind::Png,
        _ => ImageFormatKind::Jpeg,
    }
}

pub(super) fn parse_coord_space_arg(args: &Value, default_space: CoordSpace) -> Result<CoordSpace> {
    match args.get("coord_space").and_then(|v| v.as_str()) {
        None => Ok(default_space),
        Some(s) => match s.trim().to_ascii_lowercase().as_str() {
            "image" | "img" => Ok(CoordSpace::Image),
            "screen" | "logical" => Ok(CoordSpace::Screen),
            other => Err(anyhow!("invalid coord_space {other:?}; expected 'image' or 'screen'")),
        },
    }
}

pub(super) fn parse_window_id_arg(args: &Value) -> Option<u32> {
    match args.get("window") {
        Some(Value::Number(n)) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        Some(Value::String(s)) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

pub(super) fn parse_ax_mode_arg(args: &Value, default_mode: AxMode) -> Result<AxMode> {
    match args.get("ax") {
        None | Some(Value::Null) => Ok(default_mode),
        Some(v) => serde_json::from_value::<AxMode>(v.clone()).context("invalid 'ax' argument"),
    }
}

pub(super) fn mime_for(fmt: ImageFormatKind) -> &'static str {
    match fmt {
        ImageFormatKind::Jpeg => "image/jpeg",
        ImageFormatKind::Png => "image/png",
    }
}

pub(super) struct ToolOutput {
    pub(super) content: Vec<Value>,
    pub(super) is_error: bool,
}

impl ToolOutput {
    pub(super) fn ok(content: Vec<Value>) -> Self {
        Self { content, is_error: false }
    }
    pub(super) fn text(text: String) -> Self {
        Self::ok(vec![json!({ "type": "text", "text": text })])
    }
}

/// Compact JSON encoding for ControlInfo: flattens bounds to [x,y,w,h] and omits default booleans
/// (enabled:true, focused:false), cutting AX payload tokens ~45% while remaining valid single-line JSON.
pub(super) fn compact_control(c: &ControlInfo) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), json!(c.id));
    m.insert("role".into(), json!(c.role));
    if !c.name.is_empty() { m.insert("name".into(), json!(c.name)); }
    if !c.enabled { m.insert("enabled".into(), json!(false)); }
    if c.focused { m.insert("focused".into(), json!(true)); }
    if let Some(b) = c.bounds { m.insert("b".into(), json!([b.x, b.y, b.w, b.h])); }
    if let Some(ref s) = c.selector { m.insert("sel".into(), json!(s)); }
    Value::Object(m)
}

/// Compact JSON encoding for WindowInfo: flattens bounds to [x,y,w,h] and omits false active/minimized.
pub(super) fn compact_window(w: &WindowInfo) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), json!(w.id));
    m.insert("pid".into(), json!(w.pid));
    m.insert("app".into(), json!(w.app));
    m.insert("title".into(), json!(w.title));
    m.insert("b".into(), json!([w.bounds.x, w.bounds.y, w.bounds.w, w.bounds.h]));
    if w.active { m.insert("active".into(), json!(true)); }
    if w.minimized { m.insert("minimized".into(), json!(true)); }
    if let Some(layer) = w.layer { m.insert("layer".into(), json!(layer)); }
    Value::Object(m)
}

pub(super) fn compact_pointer(p: &PointerInfo) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("x".into(), json!(p.x));
    m.insert("y".into(), json!(p.y));
    if let Some(ref c) = p.cursor { m.insert("cursor".into(), json!(c)); }
    if p.buttons_down { m.insert("buttons_down".into(), json!(true)); }
    if p.modifiers_down { m.insert("modifiers_down".into(), json!(true)); }
    if let Some(idle) = p.hid_idle_ms { m.insert("hid_idle_ms".into(), json!(idle)); }
    Value::Object(m)
}

pub(super) fn compact_windows_resp(resp: &WindowsResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    m.insert("screen".into(), json!(resp.screen));
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(ref p) = resp.pointer {
        m.insert("pointer".into(), compact_pointer(p));
    }
    m.insert("windows".into(), Value::Array(resp.windows.iter().map(compact_window).collect()));
    if let Some(ref v) = resp.version {
        m.insert("version".into(), json!(v));
    }
    if let Some(ref p) = resp.platform {
        m.insert("platform".into(), json!(p));
    }
    if let Some(ref h) = resp.hostname {
        m.insert("hostname".into(), json!(h));
    }
    if let Some(e) = resp.exec_enabled {
        m.insert("exec_enabled".into(), json!(e));
    }
    if let Some(sr) = resp.screen_recording {
        m.insert("screen_recording".into(), json!(sr));
    }
    if let Some(ax) = resp.accessibility {
        m.insert("accessibility".into(), json!(ax));
    }
    Value::Object(m)
}

pub(super) fn compact_see_meta(resp: &SeeResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    m.insert("screen".into(), json!(resp.screen));
    m.insert("width".into(), json!(resp.width));
    m.insert("height".into(), json!(resp.height));
    m.insert("scale_x".into(), json!(resp.scale_x));
    m.insert("scale_y".into(), json!(resp.scale_y));
    m.insert("format".into(), json!(resp.format));
    if let Some(r) = resp.region {
        m.insert("region".into(), json!([r.x, r.y, r.w, r.h]));
    }
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(ref p) = resp.pointer {
        m.insert("pointer".into(), compact_pointer(p));
    }
    if !resp.windows.is_empty() {
        m.insert("windows".into(), Value::Array(resp.windows.iter().map(compact_window).collect()));
    }
    if let Some(ref ctrls) = resp.ax {
        m.insert("ax".into(), Value::Array(ctrls.iter().map(compact_control).collect()));
    }
    if let Some(u) = resp.ax_unchanged {
        m.insert("ax_unchanged".into(), json!(u));
    }
    if let Some(ref n) = resp.ax_note {
        m.insert("ax_note".into(), json!(n));
    }
    m.insert("elapsed_ms".into(), json!(resp.elapsed_ms));
    Value::Object(m)
}

pub(super) fn compact_ax_resp(resp: &AxResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(pressed) = resp.pressed {
        m.insert("pressed".into(), json!(pressed));
    }
    m.insert("controls".into(), Value::Array(resp.controls.iter().map(compact_control).collect()));
    if let Some(ref u) = resp.page_url {
        m.insert("page_url".into(), json!(u));
    }
    if let Some(ref t) = resp.page_title {
        m.insert("page_title".into(), json!(t));
    }
    if let Some(ref pt) = resp.page_text {
        m.insert("page_text".into(), json!(pt));
    }
    if let Some(ref n) = resp.note {
        m.insert("note".into(), json!(n));
    }
    Value::Object(m)
}

pub(super) fn compact_run_meta(resp: &RunResponse) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("ok".into(), json!(resp.ok));
    if let Some(ref err) = resp.error {
        m.insert("error".into(), json!(err));
    }
    if let Some(fs) = resp.failed_step {
        m.insert("failed_step".into(), json!(fs));
    }
    m.insert("steps_done".into(), json!(resp.steps_done));
    m.insert("results".into(), json!(resp.results));
    m.insert("elapsed_ms".into(), json!(resp.elapsed_ms));
    m.insert("settled_ms".into(), json!(resp.settled_ms));
    m.insert("screen".into(), json!(resp.screen));
    if let Some(ref a) = resp.active {
        m.insert("active".into(), compact_window(a));
    }
    if let Some(ref p) = resp.pointer {
        m.insert("pointer".into(), compact_pointer(p));
    }
    if let Some(fmt) = resp.format {
        m.insert("format".into(), json!(fmt));
    }
    if let Some(sz) = resp.image_size {
        m.insert("image_size".into(), json!(sz));
    }
    if let Some(sx) = resp.scale_x {
        m.insert("scale_x".into(), json!(sx));
    }
    if let Some(sy) = resp.scale_y {
        m.insert("scale_y".into(), json!(sy));
    }
    if let Some(ref ctrls) = resp.ax {
        m.insert("ax".into(), Value::Array(ctrls.iter().map(compact_control).collect()));
    }
    if let Some(u) = resp.ax_unchanged {
        m.insert("ax_unchanged".into(), json!(u));
    }
    if let Some(ref n) = resp.ax_note {
        m.insert("ax_note".into(), json!(n));
    }
    Value::Object(m)
}

