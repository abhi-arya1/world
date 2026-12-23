//! Live Activities daemon state, token binding, and ActivityKit APNs fanout.
//! Persists under `~/.world/activities.json` and `~/.world/live-activity-tokens.json`
//! with `0o600` permissions and atomic tmp+rename writes.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::config;
use crate::push_delivery;

const MAX_ACTIVITIES: usize = 100;
const MAX_TOKENS_PER_ACTIVITY: usize = 10;
/// Reserved token-map key for iOS 17.2+ ActivityKit push-to-start tokens.
pub const PUSH_TO_START_KEY: &str = "__push_to_start__";

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Sanitize and validate an activity ID to [A-Za-z0-9._-]{1,64}.
pub fn sanitize_activity_id(raw: &str) -> Result<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(64)
        .collect();
    ensure!(
        !cleaned.is_empty(),
        "activity id must contain at least one ASCII alphanumeric, '.', '_', or '-' character"
    );
    Ok(cleaned)
}

fn clamp_progress(p: Option<f32>) -> Option<f32> {
    p.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0))
}

fn clean_opt(s: Option<String>, max_len: usize) -> Option<String> {
    s.map(|v| v.trim().chars().take(max_len).collect::<String>())
        .filter(|v| !v.is_empty())
}

/// Explicit lifecycle state machine for Live Activities.
/// Terminal states (`Done`, `Failed`, `Cancelled`) cannot transition back to `Running`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityStatus {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl ActivityStatus {
    /// Parse a persisted/wire `state` string (backwards-compatible with `"active"` and `"ended"`).
    pub fn from_state_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "active" | "running" => Self::Running,
            "failed" | "error" => Self::Failed,
            "cancelled" | "canceled" => Self::Cancelled,
            "ended" | "done" | "completed" => Self::Done,
            _ => Self::Done,
        }
    }

    /// Infer the terminal `ActivityStatus` for an end request from its optional tone/status.
    pub fn terminal_from_end_request(req: &EndActivityRequest) -> Self {
        if let Some(tone) = req.tone.as_deref().map(str::trim) {
            if tone.eq_ignore_ascii_case("error")
                || tone.eq_ignore_ascii_case("failed")
                || tone.eq_ignore_ascii_case("danger")
            {
                return Self::Failed;
            }
            if tone.eq_ignore_ascii_case("cancelled") || tone.eq_ignore_ascii_case("canceled") {
                return Self::Cancelled;
            }
        }
        if let Some(status) = req.status.as_deref().map(str::trim) {
            let low = status.to_ascii_lowercase();
            if low == "cancelled" || low == "canceled" {
                return Self::Cancelled;
            }
            if low == "failed" || low.starts_with("failed:") {
                return Self::Failed;
            }
        }
        Self::Done
    }

    #[allow(dead_code)]
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Legal transitions: `Running` may stay `Running` or enter any terminal state.
    /// Terminal states (`Done`, `Failed`, `Cancelled`) are final and cannot mutate back to `Running`
    /// or switch to another terminal state.
    pub fn can_transition_to(self, _next: Self) -> bool {
        match self {
            Self::Running => true,
            Self::Done | Self::Failed | Self::Cancelled => false,
        }
    }

    /// Validate a lifecycle transition, returning a clear error if illegal.
    pub fn transition_to(self, next: Self) -> Result<Self> {
        ensure!(
            self.can_transition_to(next),
            "illegal activity transition: cannot move from terminal state '{}' to '{}'",
            self.as_str(),
            next.as_str()
        );
        Ok(next)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActivityRecord {
    pub id: String,
    pub title: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub needs_human: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    pub state: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

impl ActivityRecord {
    /// Canonical lifecycle status derived from `self.state` (and `self.tone` for legacy `"ended"` records).
    pub fn lifecycle_status(&self) -> ActivityStatus {
        let parsed = ActivityStatus::from_state_str(&self.state);
        if parsed == ActivityStatus::Done && self.state.eq_ignore_ascii_case("ended") {
            if let Some(tone) = self.tone.as_deref() {
                if tone.eq_ignore_ascii_case("error") || tone.eq_ignore_ascii_case("failed") {
                    return ActivityStatus::Failed;
                }
                if tone.eq_ignore_ascii_case("cancelled") || tone.eq_ignore_ascii_case("canceled") {
                    return ActivityStatus::Cancelled;
                }
            }
        }
        parsed
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartActivityRequest {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub progress: Option<f32>,
    #[serde(default)]
    pub display_id: Option<String>,
    #[serde(default)]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub needs_human: bool,
    #[serde(default)]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateActivityRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub progress: Option<f32>,
    #[serde(default)]
    pub display_id: Option<String>,
    #[serde(default)]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub needs_human: Option<bool>,
    #[serde(default)]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EndActivityRequest {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub tone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterActivityTokenRequest {
    pub token: String,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub push_secret: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveActivityToken {
    pub token: String,
    #[serde(default)]
    pub sandbox: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_secret: Option<String>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveActivityDeliveryOutcome {
    pub attempted: usize,
    pub delivered: usize,
    pub failed: usize,
    pub pruned: usize,
}

pub fn activities_path() -> PathBuf { config::world_dir().join("activities.json") }
pub fn live_activity_tokens_path() -> PathBuf { config::world_dir().join("live-activity-tokens.json") }

fn write_private_json<T: Serialize + ?Sized>(path: &PathBuf, tmp_name: &str, value: &T) -> Result<()> {
    config::ensure_private_dir(&config::world_dir())?;
    let tmp = config::world_dir().join(tmp_name);
    let body = serde_json::to_string_pretty(value)?;
    std::fs::write(&tmp, format!("{body}\n")).with_context(|| format!("write {}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).with_context(|| format!("rename {} -> {}", tmp.display(), path.display()))?;
    Ok(())
}

pub fn list_activities() -> Result<Vec<ActivityRecord>> {
    let path = activities_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let mut list: Vec<ActivityRecord> = serde_json::from_str(&raw).unwrap_or_default();
    list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    Ok(list)
}

fn save_activities(activities: &[ActivityRecord]) -> Result<()> {
    write_private_json(&activities_path(), ".activities.json.tmp", activities)
}

fn load_token_map() -> Result<HashMap<String, Vec<LiveActivityToken>>> {
    let path = live_activity_tokens_path();
    if !path.is_file() { return Ok(HashMap::new()); }
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

fn save_token_map(map: &HashMap<String, Vec<LiveActivityToken>>) -> Result<()> {
    write_private_json(&live_activity_tokens_path(), ".live-activity-tokens.json.tmp", map)
}

pub fn get_activity(id: &str) -> Result<Option<ActivityRecord>> {
    let id = sanitize_activity_id(id)?;
    Ok(list_activities()?.into_iter().find(|a| a.id == id))
}

pub fn start_activity(req: StartActivityRequest) -> Result<(ActivityRecord, LiveActivityDeliveryOutcome)> {
    let id = sanitize_activity_id(&req.id)?;
    let title: String = req.title.trim().chars().take(160).collect();
    ensure!(!title.is_empty(), "activity title cannot be empty");
    let now = now_ms();
    let mut list = list_activities().unwrap_or_default();
    list.retain(|a| a.id != id);

    let webhook_url = match req.webhook_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => Some(crate::apps::validate_webhook_url(u)?),
        None => None,
    };
    let rec = ActivityRecord {
        id,
        title,
        status: req.status.trim().chars().take(240).collect(),
        progress: clamp_progress(req.progress),
        display_id: clean_opt(req.display_id, 64),
        approval_id: clean_opt(req.approval_id, 64),
        needs_human: req.needs_human,
        tone: clean_opt(req.tone, 32),
        webhook_url,
        state: "active".to_string(),
        created_at_ms: now,
        updated_at_ms: now,
    };
    list.push(rec.clone());
    if list.len() > MAX_ACTIVITIES {
        list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        list.truncate(MAX_ACTIVITIES);
    }
    save_activities(&list)?;
    let delivery = fanout_live_activity_push_for_key(&rec, PUSH_TO_START_KEY, "start");
    Ok((rec, delivery))
}

pub fn update_activity(id: &str, req: UpdateActivityRequest) -> Result<(ActivityRecord, LiveActivityDeliveryOutcome)> {
    let id = sanitize_activity_id(id)?;
    let mut list = list_activities()?;
    let Some(pos) = list.iter().position(|a| a.id == id) else {
        bail!("activity '{id}' not found");
    };
    let rec = &mut list[pos];
    rec.lifecycle_status().transition_to(ActivityStatus::Running)?;
    if let Some(title) = req.title {
        let trimmed: String = title.trim().chars().take(160).collect();
        ensure!(!trimmed.is_empty(), "activity title cannot be empty");
        rec.title = trimmed;
    }
    if let Some(status) = req.status { rec.status = status.trim().chars().take(240).collect(); }
    if req.progress.is_some() { rec.progress = clamp_progress(req.progress); }
    if req.display_id.is_some() { rec.display_id = clean_opt(req.display_id, 64); }
    if req.approval_id.is_some() { rec.approval_id = clean_opt(req.approval_id, 64); }
    if let Some(needs_human) = req.needs_human { rec.needs_human = needs_human; }
    if req.tone.is_some() { rec.tone = clean_opt(req.tone, 32); }
    if let Some(raw_url) = req.webhook_url {
        let trimmed = raw_url.trim();
        rec.webhook_url = if trimmed.is_empty() {
            None
        } else {
            Some(crate::apps::validate_webhook_url(trimmed)?)
        };
    }
    rec.state = "active".to_string();
    rec.updated_at_ms = now_ms();
    let updated = rec.clone();
    save_activities(&list)?;
    let delivery = fanout_live_activity_push(&updated, "update");
    Ok((updated, delivery))
}

pub fn end_activity(id: &str, req: EndActivityRequest) -> Result<(ActivityRecord, LiveActivityDeliveryOutcome)> {
    let id = sanitize_activity_id(id)?;
    let mut list = list_activities()?;
    let Some(pos) = list.iter().position(|a| a.id == id) else {
        bail!("activity '{id}' not found");
    };
    let rec = &mut list[pos];
    let target = ActivityStatus::terminal_from_end_request(&req);
    rec.lifecycle_status().transition_to(target)?;
    if let Some(status) = req.status {
        rec.status = status.trim().chars().take(240).collect();
    }
    if req.tone.is_some() {
        rec.tone = clean_opt(req.tone, 32);
    }
    rec.needs_human = false;
    rec.approval_id = None;
    rec.state = "ended".to_string();
    rec.updated_at_ms = now_ms();
    let ended = rec.clone();
    save_activities(&list)?;
    let delivery = fanout_live_activity_push(&ended, "end");
    Ok((ended, delivery))
}

/// Automatically update any active Live Activity linked to a decided approval gate so
/// Lock Screen / Dynamic Island banners clear their Approve/Deny buttons even when
/// decided from CLI, desktop app, or another device.
pub fn resolve_activities_for_approval(approval_id: &str, approved: bool) -> Result<Vec<ActivityRecord>> {
    let mut list = list_activities()?;
    let mut updated_records = Vec::new();
    let now = now_ms();
    for rec in &mut list {
        if rec.state == "active" && rec.approval_id.as_deref() == Some(approval_id) {
            rec.approval_id = None;
            rec.needs_human = false;
            rec.status = if approved {
                "Approved ✓".to_string()
            } else {
                "Denied".to_string()
            };
            rec.tone = Some(if approved { "success" } else { "warning" }.to_string());
            rec.updated_at_ms = now;
            updated_records.push(rec.clone());
        }
    }
    if updated_records.is_empty() {
        return Ok(Vec::new());
    }
    save_activities(&list)?;
    for rec in &updated_records {
        let _ = fanout_live_activity_push(rec, "update");
    }
    Ok(updated_records)
}

/// Register an iOS 17.2+ push-to-start token (starts Live Activities remotely even when app is killed).
pub fn register_push_to_start_token(req: RegisterActivityTokenRequest) -> Result<LiveActivityToken> {
    register_token_for_key(PUSH_TO_START_KEY, req)
}

pub fn register_activity_token(id: &str, req: RegisterActivityTokenRequest) -> Result<LiveActivityToken> {
    let id = sanitize_activity_id(id)?;
    register_token_for_key(&id, req)
}

fn register_token_for_key(key: &str, req: RegisterActivityTokenRequest) -> Result<LiveActivityToken> {
    let id = key.to_string();
    let token = req.token.trim().to_ascii_lowercase();
    ensure!(
        token.len() >= 32 && token.len() <= 256 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid ActivityKit push token"
    );
    let sandbox = req
        .environment
        .as_deref()
        .map(|e| e.trim().eq_ignore_ascii_case("sandbox") || e.trim().eq_ignore_ascii_case("development"))
        .unwrap_or(false);
    let mut map = load_token_map().unwrap_or_default();
    let list = map.entry(id).or_default();
    let existing_secret = list
        .iter()
        .find(|t| t.token == token)
        .and_then(|t| t.push_secret.clone());
    let entry = LiveActivityToken {
        token: token.clone(),
        sandbox,
        device_name: clean_opt(req.device_name, 80),
        push_secret: push_delivery::sanitize_push_secret(req.push_secret).or(existing_secret),
        updated_at_ms: now_ms(),
    };
    list.retain(|t| t.token != token);
    list.push(entry.clone());
    if list.len() > MAX_TOKENS_PER_ACTIVITY {
        list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        list.truncate(MAX_TOKENS_PER_ACTIVITY);
    }
    save_token_map(&map)?;
    Ok(entry)
}

fn build_live_activity_payload(rec: &ActivityRecord, tok: &LiveActivityToken, event: &str) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "push_type": "liveactivity",
        "token": tok.token,
        "sandbox": tok.sandbox,
        "event": event,
        "content_state": {
            "title": rec.title,
            "status": rec.status,
            "progress": rec.progress,
            "needs_human": rec.needs_human,
            "display_id": rec.display_id,
            "approval_id": rec.approval_id,
            "tone": rec.tone,
        },
    });
    if event == "start" {
        payload["attributes_type"] = serde_json::json!("WorldActivityAttributes");
        payload["attributes"] = serde_json::json!({ "activity_id": rec.id, "title": rec.title });
        payload["title"] = serde_json::json!(rec.title);
        payload["body"] = serde_json::json!(rec.status);
    }
    payload
}

/// Fan out Live Activity APNs updates via the stateless relay using curl with stdin payload (never argv).
fn fanout_live_activity_push(rec: &ActivityRecord, event: &str) -> LiveActivityDeliveryOutcome {
    fanout_live_activity_push_for_key(rec, &rec.id, event)
}

fn fanout_live_activity_push_for_key(rec: &ActivityRecord, token_key: &str, event: &str) -> LiveActivityDeliveryOutcome {
    let mut outcome = LiveActivityDeliveryOutcome::default();
    let mut map = match load_token_map() {
        Ok(m) => m,
        Err(_) => return outcome,
    };
    let Some(tokens) = map.get(token_key).cloned() else { return outcome; };
    if tokens.is_empty() { return outcome; }

    let relay = push_delivery::push_relay_url();
    let mut to_prune: Vec<String> = Vec::new();
    for tok in &tokens {
        outcome.attempted += 1;
        let Ok(body_str) = serde_json::to_string(&build_live_activity_payload(rec, tok, event)) else {
            outcome.failed += 1;
            continue;
        };
        let mut extra_headers: Vec<(&str, &str)> = Vec::new();
        if let Some(ref secret) = tok.push_secret {
            extra_headers.push(("X-World-Push-Secret", secret.as_str()));
        }
        let stdin_cfg = push_delivery::build_curl_stdin_config(&extra_headers, &body_str);
        let mut cmd = std::process::Command::new("curl");
        cmd.args([
            "-sS",
            "--max-time",
            "5",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "-X",
            "POST",
            "-K",
            "-",
            &relay,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        let output_res = cmd.spawn().and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(stdin_cfg.as_bytes());
            }
            child.wait_with_output()
        });
        match output_res {
            Ok(o) if o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "200" => outcome.delivered += 1,
            Ok(o) => {
                outcome.failed += 1;
                if String::from_utf8_lossy(&o.stdout).trim() == "410" {
                    to_prune.push(tok.token.clone());
                }
            }
            Err(_) => outcome.failed += 1,
        }
    }
    if !to_prune.is_empty() {
        if let Some(list) = map.get_mut(token_key) {
            let before = list.len();
            list.retain(|t| !to_prune.contains(&t.token));
            outcome.pruned = before.saturating_sub(list.len());
            if list.is_empty() { map.remove(token_key); }
        }
        let _ = save_token_map(&map);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_id_and_clamp_progress_work() {
        assert_eq!(sanitize_activity_id(" deploy/prod:42 ").unwrap(), "deployprod42");
        assert_eq!(sanitize_activity_id("run_1.2-ok").unwrap(), "run_1.2-ok");
        assert!(sanitize_activity_id("///").is_err());
        assert_eq!(clamp_progress(Some(-0.5)), Some(0.0));
        assert_eq!(clamp_progress(Some(1.8)), Some(1.0));
        assert_eq!(clamp_progress(Some(0.42)), Some(0.42));
        assert_eq!(clamp_progress(Some(f32::NAN)), None);
        assert_eq!(clamp_progress(None), None);
    }

    #[test]
    fn activity_crud_lifecycle_and_serialization() {
        let _guard = crate::config::TEST_ENV_LOCK.lock().unwrap();
        let tmp_home = std::env::temp_dir().join(format!("world-act-test-{}", now_ms()));
        let _ = std::fs::remove_dir_all(&tmp_home);
        unsafe { std::env::set_var("WORLD_HOME", &tmp_home) };

        let (started, start_delivery) = start_activity(StartActivityRequest {
            id: "build-99".into(), title: "Shipping v0.5.0".into(), status: "compiling".into(),
            progress: Some(0.25), display_id: Some("disp-1".into()), approval_id: None,
            needs_human: false, tone: Some("info".into()), webhook_url: None,
        }).unwrap();
        assert_eq!(started.state, "active");
        assert_eq!(start_delivery.attempted, 0);
        assert_eq!(start_delivery.delivered, 0);
        assert_eq!(get_activity("build-99").unwrap().unwrap().title, "Shipping v0.5.0");

        let (updated, _) = update_activity("build-99", UpdateActivityRequest {
            status: Some("awaiting 2FA".into()), progress: Some(1.5),
            needs_human: Some(true), approval_id: Some("appr-7".into()), ..Default::default()
        }).unwrap();
        assert_eq!(updated.progress, Some(1.0));
        assert!(updated.needs_human);

        let tok = register_activity_token("build-99", RegisterActivityTokenRequest {
            token: "a".repeat(64), environment: Some("sandbox".into()),
            device_name: Some("Abhi iPhone".into()), push_secret: Some("sec_test_123".into()),
        }).unwrap();
        let payload = build_live_activity_payload(&updated, &tok, "update");
        assert_eq!(payload["push_type"], "liveactivity");
        assert_eq!(payload["content_state"]["needs_human"], true);

        // Deciding the linked approval clears needs_human + approval_id on the active activity
        let resolved = resolve_activities_for_approval("appr-7", true).unwrap();
        assert_eq!(resolved.len(), 1);
        let after_approve = get_activity("build-99").unwrap().unwrap();
        assert!(!after_approve.needs_human);
        assert_eq!(after_approve.approval_id, None);
        assert_eq!(after_approve.status, "Approved ✓");
        assert_eq!(after_approve.tone.as_deref(), Some("success"));

        let (ended, _) = end_activity("build-99", EndActivityRequest {
            status: Some("released".into()), tone: Some("success".into()),
        }).unwrap();
        assert_eq!(ended.state, "ended");
        assert!(!ended.needs_human);
        assert_eq!(list_activities().unwrap().len(), 1);
        let roundtrip: ActivityRecord = serde_json::from_str(&serde_json::to_string(&ended).unwrap()).unwrap();
        assert_eq!(roundtrip, ended);

        // Terminal activity cannot be updated back to active or ended a second time
        let illegal_update = update_activity(
            "build-99",
            UpdateActivityRequest {
                status: Some("zombie".into()),
                ..Default::default()
            },
        );
        assert!(illegal_update.is_err());
        assert!(
            illegal_update
                .unwrap_err()
                .to_string()
                .contains("illegal activity transition")
        );

        let illegal_end = end_activity("build-99", EndActivityRequest::default());
        assert!(illegal_end.is_err());

        unsafe { std::env::remove_var("WORLD_HOME") };
        let _ = std::fs::remove_dir_all(&tmp_home);
    }

    #[test]
    fn activity_status_transition_matrix() {
        assert!(ActivityStatus::Running.can_transition_to(ActivityStatus::Running));
        assert!(ActivityStatus::Running.can_transition_to(ActivityStatus::Done));
        assert!(ActivityStatus::Running.can_transition_to(ActivityStatus::Failed));
        assert!(ActivityStatus::Running.can_transition_to(ActivityStatus::Cancelled));

        for terminal in [
            ActivityStatus::Done,
            ActivityStatus::Failed,
            ActivityStatus::Cancelled,
        ] {
            assert!(terminal.is_terminal());
            assert!(!terminal.can_transition_to(ActivityStatus::Running));
            assert!(!terminal.can_transition_to(ActivityStatus::Done));
            assert!(!terminal.can_transition_to(ActivityStatus::Failed));
            assert!(!terminal.can_transition_to(ActivityStatus::Cancelled));
            assert!(terminal.transition_to(ActivityStatus::Running).is_err());
        }
    }
}
