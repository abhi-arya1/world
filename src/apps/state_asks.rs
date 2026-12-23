use super::{asks_path, state_dir, state_path, validate_id};
use std::collections::BTreeMap;
use crate::events::now_ms;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Write;

pub fn get_state(id: &str) -> Result<Value> {
    let path = state_path(id)?;
    if !path.is_file() {
        return Ok(json!({}));
    }
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let val: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    Ok(val)
}

pub fn set_state(id: &str, value: Value) -> Result<Value> {
    let clean = validate_id(id)?;
    let dir = state_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let path = dir.join(format!("{clean}.json"));
    let tmp = dir.join(format!(".{clean}.json.tmp.{}", std::process::id()));
    let pretty = serde_json::to_string_pretty(&value)?;
    std::fs::write(&tmp, pretty).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("rename {}", path.display()))?;
    Ok(value)
}

pub fn patch_state(id: &str, patch: Value) -> Result<Value> {
    let mut current = get_state(id)?;
    merge_json(&mut current, patch);
    set_state(id, current)
}

pub fn merge_json(target: &mut Value, patch: Value) {
    match (target, patch) {
        (Value::Object(tmap), Value::Object(pmap)) => {
            for (k, v) in pmap {
                if v.is_null() {
                    tmap.remove(&k);
                } else {
                    merge_json(tmap.entry(k).or_insert(Value::Null), v);
                }
            }
        }
        (t, p) => {
            *t = p;
        }
    }
}

// ---------------------------------------------------------------------------
// Asks: human -> agent requests (⌘K or world.ask())
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskRecord {
    pub id: String,
    pub ts_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub context: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(default = "default_ask_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at_ms: Option<u64>,
}

fn default_ask_status() -> String {
    "pending".to_string()
}

pub(super) fn random_short_id(prefix: &str) -> String {
    let t = now_ms();
    let mut b = [0u8; 4];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut b);
    } else {
        b = (t as u32).to_le_bytes();
    }
    format!("{prefix}-{:02x}{:02x}{:02x}{:02x}", b[0], b[1], b[2], b[3])
}

pub fn create_ask(
    app: Option<String>,
    prompt: String,
    context: Value,
    caller: Option<String>,
) -> Result<AskRecord> {
    let p = prompt.trim().to_string();
    if p.is_empty() {
        bail!("prompt cannot be empty");
    }
    let rec = AskRecord {
        id: random_short_id("ask"),
        ts_ms: now_ms(),
        app: app.filter(|s| !s.trim().is_empty()),
        prompt: p,
        context,
        caller,
        status: "pending".to_string(),
        reply: None,
        answered_at_ms: None,
    };
    append_ask(&rec)?;
    Ok(rec)
}

fn append_ask(rec: &AskRecord) -> Result<()> {
    let path = asks_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    writeln!(file, "{}", serde_json::to_string(rec)?)?;
    Ok(())
}

pub fn list_asks(pending_only: bool, limit: usize) -> Result<Vec<AskRecord>> {
    let path = asks_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)?;
    let mut by_id: BTreeMap<String, (usize, AskRecord)> = BTreeMap::new();
    for (idx, line) in raw.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Ok(rec) = serde_json::from_str::<AskRecord>(t) {
            let order = by_id.get(&rec.id).map(|(i, _)| *i).unwrap_or(idx);
            by_id.insert(rec.id.clone(), (order, rec));
        }
    }
    let mut items: Vec<(usize, AskRecord)> = by_id.into_values().collect();
    items.sort_by_key(|(idx, _)| *idx);
    let mut out: Vec<AskRecord> = items
        .into_iter()
        .map(|(_, r)| r)
        .filter(|r| !pending_only || r.status == "pending")
        .collect();
    if out.len() > limit {
        out = out.split_off(out.len() - limit);
    }
    Ok(out)
}

pub fn reply_ask(id: &str, reply_text: String) -> Result<AskRecord> {
    let asks = list_asks(false, 500)?;
    let Some(mut rec) = asks.into_iter().find(|a| a.id == id) else {
        bail!("ask '{id}' not found");
    };
    rec.status = "answered".to_string();
    rec.reply = Some(reply_text);
    rec.answered_at_ms = Some(now_ms());
    append_ask(&rec)?;
    Ok(rec)
}

// ---------------------------------------------------------------------------
// Webhooks: native agent dispatch (replaces world-relay.py)
// ---------------------------------------------------------------------------

