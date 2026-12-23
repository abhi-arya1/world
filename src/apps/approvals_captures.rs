use super::world_home_dir;
use std::time::UNIX_EPOCH;
use crate::events::now_ms;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveActivity {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    #[serde(default = "default_activity_tone")]
    pub tone: String,
    pub updated_at_ms: u64,
}

fn default_activity_tone() -> String {
    "neutral".to_string()
}

pub fn activities_path() -> PathBuf {
    world_home_dir().join("activities.json")
}

pub fn list_activities() -> Result<Vec<LiveActivity>> {
    let path = activities_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

fn save_activities(items: &[LiveActivity]) -> Result<()> {
    let path = activities_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(items)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn remove_activity(id: &str) -> Result<bool> {
    let mut items = list_activities()?;
    let before = items.len();
    items.retain(|a| a.id != id);
    if items.len() == before {
        return Ok(false);
    }
    save_activities(&items)?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// Scoped Action Approval Gates (agents pause on sensitive actions; 1-click UI)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub action: String,
    #[serde(default)]
    pub detail: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    pub status: String, // "pending" | "approved" | "denied"
    pub created_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub fn approvals_path() -> PathBuf {
    world_home_dir().join("approvals.json")
}

#[derive(Clone, PartialEq, Eq)]
struct ApprovalsCacheKey { path: PathBuf, mtime_ms: u64, len: u64 }
struct ApprovalsCache { key: ApprovalsCacheKey, items: Vec<ApprovalRecord> }
static APPROVALS_CACHE: OnceLock<Mutex<Option<ApprovalsCache>>> = OnceLock::new();

pub fn list_approvals(only_pending: bool) -> Result<Vec<ApprovalRecord>> {
    let path = approvals_path();
    let Ok(meta) = std::fs::metadata(&path) else { return Ok(Vec::new()); };
    if !meta.is_file() { return Ok(Vec::new()); }
    let mtime_ms = meta.modified().ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64).unwrap_or(0);
    let key = ApprovalsCacheKey { path: path.clone(), mtime_ms, len: meta.len() };
    let cache = APPROVALS_CACHE.get_or_init(|| Mutex::new(None));
    let mut items = if let Ok(g) = cache.lock() {
        g.as_ref().filter(|c| c.key == key).map(|c| c.items.clone())
    } else { None }.unwrap_or_else(|| {
        let parsed: Vec<ApprovalRecord> = std::fs::read_to_string(&path)
            .ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
        if let Ok(mut g) = cache.lock() { *g = Some(ApprovalsCache { key, items: parsed.clone() }); }
        parsed
    });
    if only_pending { items.retain(|a| a.status == "pending"); }
    Ok(items)
}

fn save_approvals(items: &[ApprovalRecord]) -> Result<()> {
    let path = approvals_path();
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let slice = if items.len() > 100 { &items[items.len() - 100..] } else { items };
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(slice)?)?;
    std::fs::rename(&tmp, &path)?;
    if let Ok(mut g) = APPROVALS_CACHE.get_or_init(|| Mutex::new(None)).lock() { *g = None; }
    Ok(())
}

pub fn create_approval(
    app: Option<String>,
    action: String,
    detail: Value,
    caller: Option<String>,
) -> Result<ApprovalRecord> {
    let mut items = list_approvals(false)?;
    let rec = ApprovalRecord {
        id: format!("apr-{:x}", now_ms()),
        app: app.filter(|s| !s.trim().is_empty()),
        action,
        detail,
        caller,
        status: "pending".to_string(),
        created_at_ms: now_ms(),
        decided_at_ms: None,
        note: None,
    };
    items.push(rec.clone());
    save_approvals(&items)?;
    Ok(rec)
}

pub fn decide_approval(id: &str, approved: bool, note: Option<String>) -> Result<Option<ApprovalRecord>> {
    let mut items = list_approvals(false)?;
    let mut updated = None;
    for item in items.iter_mut() {
        if item.id == id {
            item.status = if approved { "approved".to_string() } else { "denied".to_string() };
            item.decided_at_ms = Some(now_ms());
            item.note = note.filter(|s| !s.trim().is_empty());
            updated = Some(item.clone());
            break;
        }
    }
    if updated.is_some() {
        save_approvals(&items)?;
    }
    Ok(updated)
}

// ---------------------------------------------------------------------------
// Browser API Capture (recorded XHR/fetch endpoints from Chrome extension)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedEndpoint {
    pub method: String,
    pub host: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    pub url: String,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub req_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub req_sample: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub res_sample: Option<String>,
    pub count: u32,
    pub last_seen_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCapture {
    pub id: String,
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_url: Option<String>,
    pub captured_at_ms: u64,
    pub endpoints: Vec<CapturedEndpoint>,
}

pub fn captures_dir() -> PathBuf {
    world_home_dir().join("captures").join("api")
}

pub fn upsert_api_capture(
    host: String,
    title: Option<String>,
    page_url: Option<String>,
    endpoints: Vec<CapturedEndpoint>,
    merge: bool,
) -> Result<ApiCapture> {
    let dir = captures_dir();
    std::fs::create_dir_all(&dir)?;
    let safe_host: String = host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .collect();
    let safe_trimmed = safe_host.trim_matches('_');
    let id = if merge {
        safe_trimmed.to_string()
    } else {
        format!("{}-{}", safe_trimmed, now_ms())
    };
    let path = dir.join(format!("{id}.json"));

    let mut merged_endpoints = endpoints;
    let mut final_title = title;
    let mut final_page_url = page_url;

    if merge && path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(existing) = serde_json::from_str::<ApiCapture>(&raw) {
                if final_title.is_none() {
                    final_title = existing.title;
                }
                if final_page_url.is_none() {
                    final_page_url = existing.page_url;
                }
                let mut by_key: std::collections::BTreeMap<(String, String, String, String), CapturedEndpoint> =
                    std::collections::BTreeMap::new();
                for ep in existing.endpoints {
                    let op_k = ep.op.clone().unwrap_or_default();
                    by_key.insert((ep.method.clone(), ep.host.clone(), ep.path.clone(), op_k), ep);
                }
                for ep in merged_endpoints {
                    let op_k = ep.op.clone().unwrap_or_default();
                    let key = (ep.method.clone(), ep.host.clone(), ep.path.clone(), op_k);
                    if let Some(prev) = by_key.get_mut(&key) {
                        prev.count = prev.count.saturating_add(ep.count.max(1));
                        if ep.status > 0 {
                            prev.status = ep.status;
                        }
                        if ep.content_type.is_some() {
                            prev.content_type = ep.content_type;
                        }
                        if !ep.req_keys.is_empty() {
                            for k in ep.req_keys {
                                if !prev.req_keys.contains(&k) && prev.req_keys.len() < 32 {
                                    prev.req_keys.push(k);
                                }
                            }
                        }
                        if ep.req_sample.is_some() {
                            prev.req_sample = ep.req_sample;
                        }
                        if ep.res_sample.is_some() {
                            prev.res_sample = ep.res_sample;
                        }
                        if ep.last_seen_ms > prev.last_seen_ms {
                            prev.last_seen_ms = ep.last_seen_ms;
                            prev.url = ep.url;
                        }
                    } else {
                        by_key.insert(key, ep);
                    }
                }
                let mut vals: Vec<CapturedEndpoint> = by_key.into_values().collect();
                vals.sort_by(|a, b| b.last_seen_ms.cmp(&a.last_seen_ms));
                vals.truncate(200);
                merged_endpoints = vals;
            }
        }
    }

    let cap = ApiCapture {
        id: id.clone(),
        host,
        title: final_title,
        page_url: final_page_url,
        captured_at_ms: now_ms(),
        endpoints: merged_endpoints,
    };
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&cap)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(cap)
}

pub fn list_api_captures(limit: usize) -> Result<Vec<ApiCapture>> {
    let dir = captures_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("json") {
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(cap) = serde_json::from_str::<ApiCapture>(&raw) {
                    out.push(cap);
                }
            }
        }
    }
    out.sort_by(|a, b| b.captured_at_ms.cmp(&a.captured_at_ms));
    out.truncate(limit);
    Ok(out)
}

