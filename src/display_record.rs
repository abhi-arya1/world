//! Trajectory recording & PR proof videos for isolated virtual displays.
//! Captures JPEG frames + `trace.jsonl` under `~/.world/recordings/<rec_id>/` and auto-muxes MP4 via `ffmpeg`.

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config;
use crate::displays::DisplayManager;
use crate::types::ImageFormatKind;

pub const DEFAULT_FPS: u32 = 6;
pub const MIN_FPS: u32 = 1;
pub const MAX_FPS: u32 = 15;
const CAPTURE_MAX_WIDTH: u32 = 1280;
const CAPTURE_QUALITY: u8 = 80;
const FFMPEG_TIMEOUT_SECS: u64 = 120;
const FFMPEG_MISSING_NOTE: &str =
    "ffmpeg not found on PATH; frames and trace.jsonl saved — install ffmpeg to auto-mux MP4";

fn default_true() -> bool { true }

/// Explicit lifecycle state machine for display trajectory recordings.
/// Serializes as snake_case strings (`"recording"`, `"finalizing"`, `"stopped"`, `"failed"`)
/// so the wire JSON format of `RecordingInfo.status` stays 100% backwards-compatible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    Recording,
    Finalizing,
    Stopped,
    Failed,
}

impl RecordingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Finalizing => "finalizing",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }

    #[allow(dead_code)]
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Stopped | Self::Failed)
    }

    pub fn can_append_frames(self) -> bool {
        matches!(self, Self::Recording)
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        match (self, next) {
            (Self::Recording, Self::Finalizing | Self::Failed) => true,
            (Self::Finalizing, Self::Stopped | Self::Failed) => true,
            _ => false,
        }
    }

    pub fn transition_to(self, next: Self) -> Result<Self> {
        ensure!(
            self.can_transition_to(next),
            "illegal recording state transition: '{}' -> '{}'",
            self.as_str(),
            next.as_str()
        );
        Ok(next)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingInfo {
    pub id: String,
    pub display_id: String,
    pub status: String,
    pub started_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at_ms: Option<u64>,
    pub fps: u32,
    pub cursor_trails: bool,
    pub frames_captured: u64,
    pub out_dir: String,
    pub trace_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mp4_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct StartRecordRequest {
    #[serde(default)]
    pub out: Option<String>,
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default = "default_true")]
    pub cursor_trails: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEvent {
    pub ts_ms: u64,
    pub elapsed_ms: u64,
    pub kind: String,
    pub detail: serde_json::Value,
}

struct ActiveSession {
    info: RecordingInfo,
    state: RecordingState,
    requested_out: Option<String>,
    stop_flag: Arc<AtomicBool>,
    frames_captured: Arc<AtomicU64>,
    trace_file: Arc<Mutex<BufWriter<File>>>,
    sampler: Option<JoinHandle<()>>,
}

impl ActiveSession {
    fn snapshot(&self) -> RecordingInfo {
        let mut info = self.info.clone();
        info.status = self.state.as_str().to_string();
        info.frames_captured = self.frames_captured.load(Ordering::Relaxed);
        info
    }

    fn transition(&mut self, next: RecordingState) -> Result<()> {
        self.state = self.state.transition_to(next)?;
        self.info.status = self.state.as_str().to_string();
        Ok(())
    }

    #[cfg(test)]
    fn try_append_frame(&mut self) -> Result<u64> {
        ensure!(
            self.state.can_append_frames(),
            "cannot append frame while recording is in state '{}'",
            self.state.as_str()
        );
        let next = self.frames_captured.fetch_add(1, Ordering::Relaxed) + 1;
        Ok(next)
    }
}

#[derive(Default)]
struct RecorderState {
    active: HashMap<String, ActiveSession>,
    history: HashMap<String, RecordingInfo>,
}

#[derive(Clone, Default)]
pub struct DisplayRecorder {
    state: Arc<Mutex<RecorderState>>,
}

impl DisplayRecorder {
    pub fn new() -> Self { Self::default() }

    pub fn start(
        &self,
        displays: Arc<DisplayManager>,
        display_id: &str,
        req: StartRecordRequest,
    ) -> Result<RecordingInfo> {
        let display_id = display_id.trim();
        if display_id.is_empty() {
            bail!("display_id must not be empty");
        }
        let _ = displays.get(display_id)?;

        {
            let guard = self.state.lock().map_err(|_| anyhow!("recorder lock poisoned"))?;
            if let Some(existing) = guard.active.get(display_id) {
                bail!("display {:?} is already recording (id={})", display_id, existing.info.id);
            }
        }

        let fps = clamp_fps(req.fps);
        let started_at_ms = now_unix_ms();
        let rec_id = next_recording_id(started_at_ms, display_id);
        let out_dir = recordings_root().join(&rec_id);
        let frames_dir = out_dir.join("frames");
        fs::create_dir_all(&frames_dir)
            .with_context(|| format!("create recording frames dir {}", frames_dir.display()))?;

        let trace_path = out_dir.join("trace.jsonl");
        let file = OpenOptions::new().create(true).append(true).open(&trace_path)
            .with_context(|| format!("open trace file {}", trace_path.display()))?;
        let trace_file = Arc::new(Mutex::new(BufWriter::new(file)));
        record_trace_event(&trace_file, started_at_ms, "recording_started", serde_json::json!({
            "id": rec_id, "display_id": display_id, "fps": fps, "cursor_trails": req.cursor_trails,
        }));

        let stop_flag = Arc::new(AtomicBool::new(false));
        let frames_captured = Arc::new(AtomicU64::new(0));
        let info = RecordingInfo {
            id: rec_id,
            display_id: display_id.to_string(),
            status: RecordingState::Recording.as_str().to_string(),
            started_at_ms,
            stopped_at_ms: None,
            fps,
            cursor_trails: req.cursor_trails,
            frames_captured: 0,
            out_dir: out_dir.display().to_string(),
            trace_path: trace_path.display().to_string(),
            mp4_path: None,
            note: None,
        };

        let sampler = spawn_sampler_thread(
            displays, display_id.to_string(), frames_dir, fps, started_at_ms,
            Arc::clone(&stop_flag), Arc::clone(&frames_captured), Arc::clone(&trace_file),
        )?;

        let session = ActiveSession {
            info: info.clone(), state: RecordingState::Recording, requested_out: req.out,
            stop_flag, frames_captured, trace_file, sampler: Some(sampler),
        };

        let mut guard = self.state.lock().map_err(|_| anyhow!("recorder lock poisoned"))?;
        if guard.active.contains_key(display_id) {
            session.stop_flag.store(true, Ordering::SeqCst);
            if let Some(handle) = session.sampler { let _ = handle.join(); }
            bail!("display {:?} is already recording", display_id);
        }
        guard.active.insert(display_id.to_string(), session);
        Ok(info)
    }

    /// Append a non-frame action/event to an active display recording trace.jsonl.
    /// Returns true if an active recording for display_id accepted the event.
    pub fn record_action_event(&self, display_id: &str, kind: &str, detail: serde_json::Value) -> bool {
        let target = {
            let Ok(guard) = self.state.lock() else { return false };
            guard
                .active
                .get(display_id)
                .filter(|s| s.state.can_append_frames())
                .map(|s| (s.info.started_at_ms, Arc::clone(&s.trace_file)))
        };
        if let Some((started_at_ms, trace_file)) = target {
            record_trace_event(&trace_file, started_at_ms, kind, detail);
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub fn append_trace(&self, display_id: &str, kind: &str, detail: serde_json::Value) {
        let _ = self.record_action_event(display_id, kind, detail);
    }

    /// Record a WorldEvent into trace.jsonl if it targets a display with an active recording.
    pub fn record_world_event(&self, ev: &crate::types::WorldEvent) -> bool {
        let Some(display_id) = extract_event_display_id(&ev.data) else {
            return false;
        };
        self.record_action_event(
            display_id,
            &ev.kind,
            serde_json::json!({
                "seq": ev.seq,
                "source": ev.source,
                "data": ev.data,
            }),
        )
    }

    /// Spawn a permanent internal EventBus subscriber that mirrors display-scoped events
    /// into any active recording trace.jsonl without waking the idle OS event watcher.
    pub fn spawn_event_tracer(
        self: &Arc<Self>,
        bus: Arc<crate::events::EventBus>,
    ) -> tokio::task::JoinHandle<()> {
        let recorder = Arc::clone(self);
        let mut rx = bus.subscribe_internal();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let _ = recorder.record_world_event(&ev);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    }

    pub fn stop(&self, display_id: &str) -> Result<RecordingInfo> {
        let mut session = {
            let mut guard = self.state.lock().map_err(|_| anyhow!("recorder lock poisoned"))?;
            if let Some(mut s) = guard.active.remove(display_id) {
                s.transition(RecordingState::Finalizing)?;
                s
            } else if let Some(prev) = guard.history.get(display_id) {
                bail!(
                    "recording '{}' for display {:?} is already in terminal state '{}'",
                    prev.id,
                    display_id,
                    prev.status
                );
            } else {
                bail!("no active recording for display {:?}", display_id);
            }
        };

        session.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = session.sampler.take() { let _ = handle.join(); }

        let stopped_at_ms = now_unix_ms();
        let frames_captured = session.frames_captured.load(Ordering::Relaxed);
        let out_dir = PathBuf::from(&session.info.out_dir);
        record_trace_event(&session.trace_file, session.info.started_at_ms, "recording_stopped",
            serde_json::json!({ "frames_captured": frames_captured }));

        let (mp4_path, note) = if frames_captured == 0 {
            (None, Some("no frames were captured during recording".to_string()))
        } else {
            match resolve_mp4_output_path(&out_dir, session.requested_out.as_deref()) {
                Ok(target_mp4) => {
                    mux_frames_to_mp4(&out_dir.join("frames"), session.info.fps, &target_mp4)
                }
                Err(err) => {
                    let _ = session.transition(RecordingState::Failed);
                    let mut failed_info = session.info;
                    failed_info.stopped_at_ms = Some(stopped_at_ms);
                    failed_info.frames_captured = frames_captured;
                    failed_info.note = Some(err.to_string());
                    if let Ok(mut guard) = self.state.lock() {
                        guard.history.insert(display_id.to_string(), failed_info);
                    }
                    return Err(err);
                }
            }
        };

        session.transition(RecordingState::Stopped)?;
        let mut info = session.info;
        info.stopped_at_ms = Some(stopped_at_ms);
        info.frames_captured = frames_captured;
        info.mp4_path = mp4_path;
        info.note = note;

        if let Ok(mut guard) = self.state.lock() {
            guard.history.insert(display_id.to_string(), info.clone());
        }
        Ok(info)
    }

    pub fn status(&self, display_id: &str) -> Option<RecordingInfo> {
        let guard = self.state.lock().ok()?;
        guard.active.get(display_id).map(ActiveSession::snapshot)
            .or_else(|| guard.history.get(display_id).cloned())
    }

    #[allow(dead_code)]
    pub fn list(&self) -> Vec<RecordingInfo> {
        let Ok(guard) = self.state.lock() else { return Vec::new() };
        let mut items: Vec<RecordingInfo> = guard.active.values().map(ActiveSession::snapshot).collect();
        for (disp_id, rec) in &guard.history {
            if !guard.active.contains_key(disp_id) { items.push(rec.clone()); }
        }
        items.sort_by_key(|r| r.started_at_ms);
        items
    }
}

pub fn clamp_fps(fps: Option<u32>) -> u32 { fps.unwrap_or(DEFAULT_FPS).clamp(MIN_FPS, MAX_FPS) }

pub fn recordings_root() -> PathBuf { config::world_dir().join("recordings") }

fn user_home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn resolve_mp4_output_path(out_dir: &Path, requested_out: Option<&str>) -> Result<PathBuf> {
    let Some(raw) = requested_out.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(out_dir.join("recording.mp4"));
    };
    let expanded = if let Some(rest) = raw.strip_prefix("~/") {
        user_home_dir().join(rest)
    } else if raw == "~" {
        user_home_dir()
    } else {
        PathBuf::from(raw)
    };
    if let Some(parent) = expanded.parent() && !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory {}", parent.display()))?;
    }
    Ok(expanded)
}

pub fn write_trace_line<W: Write>(writer: &mut W, event: &TraceEvent) -> Result<()> {
    serde_json::to_writer(&mut *writer, event)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

fn record_trace_event(
    trace_file: &Arc<Mutex<BufWriter<File>>>,
    started_at_ms: u64,
    kind: &str,
    detail: serde_json::Value,
) {
    let ts_ms = now_unix_ms();
    let ev = TraceEvent {
        ts_ms, elapsed_ms: ts_ms.saturating_sub(started_at_ms), kind: kind.to_string(), detail,
    };
    if let Ok(mut w) = trace_file.lock() { let _ = write_trace_line(&mut *w, &ev); }
}

#[allow(clippy::too_many_arguments)]
fn spawn_sampler_thread(
    displays: Arc<DisplayManager>,
    display_id: String,
    frames_dir: PathBuf,
    fps: u32,
    started_at_ms: u64,
    stop_flag: Arc<AtomicBool>,
    frames_captured: Arc<AtomicU64>,
    trace_file: Arc<Mutex<BufWriter<File>>>,
) -> Result<JoinHandle<()>> {
    let interval = Duration::from_millis((1000 / u64::from(fps.max(1))).max(1));
    thread::Builder::new()
        .name(format!("world-rec-{display_id}"))
        .spawn(move || {
            let mut idx: u64 = 0;
            while !stop_flag.load(Ordering::Relaxed) {
                let tick = Instant::now();
                match displays.capture_frame(
                    &display_id, CAPTURE_MAX_WIDTH, CAPTURE_QUALITY, ImageFormatKind::Jpeg,
                ) {
                    Ok(img) => {
                        idx += 1;
                        let filename = format!("frame_{idx:06}.jpg");
                        if fs::write(frames_dir.join(&filename), &img.bytes).is_ok() {
                            frames_captured.store(idx, Ordering::Relaxed);
                            record_trace_event(&trace_file, started_at_ms, "frame", serde_json::json!({
                                "index": idx, "file": filename, "width": img.width,
                                "height": img.height, "bytes": img.bytes.len(),
                            }));
                        }
                    }
                    Err(err) => record_trace_event(&trace_file, started_at_ms, "capture_error",
                        serde_json::json!({ "error": err.to_string() })),
                }
                while !stop_flag.load(Ordering::Relaxed) && tick.elapsed() < interval {
                    thread::sleep(interval.saturating_sub(tick.elapsed()).min(Duration::from_millis(25)));
                }
            }
        })
        .context("spawn recording sampler thread")
}

fn find_ffmpeg_on_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var).map(|d| d.join("ffmpeg")).find(|p| p.is_file())
}

fn mux_frames_to_mp4(frames_dir: &Path, fps: u32, out_mp4: &Path) -> (Option<String>, Option<String>) {
    let Some(ffmpeg_bin) = find_ffmpeg_on_path() else {
        return (None, Some(FFMPEG_MISSING_NOTE.to_string()));
    };
    let pattern = frames_dir.join("frame_%06d.jpg");
    let mut child = match Command::new(&ffmpeg_bin)
        .args([
            "-y", "-framerate", &fps.to_string(), "-i", &pattern.to_string_lossy(),
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
        ])
        .arg(out_mp4)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => return (None, Some(format!("failed to spawn ffmpeg ({err}); frames and trace.jsonl saved"))),
    };

    let deadline = Instant::now() + Duration::from_secs(FFMPEG_TIMEOUT_SECS);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() && out_mp4.is_file() {
                    return (Some(out_mp4.display().to_string()), None);
                }
                let mut err_buf = String::new();
                if let Some(stderr) = child.stderr.take() {
                    let _ = stderr.take(512).read_to_string(&mut err_buf);
                }
                let summary = err_buf.lines().last().unwrap_or("ffmpeg exited non-zero").trim();
                return (None, Some(format!("ffmpeg mux failed (status={status}): {summary}; frames and trace.jsonl saved")));
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return (None, Some(format!("ffmpeg timed out after {FFMPEG_TIMEOUT_SECS}s; frames and trace.jsonl saved")));
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(err) => {
                let _ = child.kill();
                return (None, Some(format!("ffmpeg wait error ({err}); frames and trace.jsonl saved")));
            }
        }
    }
}

fn next_recording_id(now_ms: u64, display_id: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in display_id.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("rec-{}-{:06x}", now_ms / 1000, (now_ms ^ hash) & 0x00ff_ffff)
}

fn now_unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_clamping_respects_bounds_and_default() {
        assert_eq!(clamp_fps(None), DEFAULT_FPS);
        assert_eq!(clamp_fps(Some(0)), MIN_FPS);
        assert_eq!(clamp_fps(Some(1)), 1);
        assert_eq!(clamp_fps(Some(8)), 8);
        assert_eq!(clamp_fps(Some(15)), MAX_FPS);
        assert_eq!(clamp_fps(Some(60)), MAX_FPS);
    }

    #[test]
    fn trace_jsonl_writes_valid_single_line_records() {
        let mut buf: Vec<u8> = Vec::new();
        let ev1 = TraceEvent {
            ts_ms: 1_700_000_000_000, elapsed_ms: 0, kind: "recording_started".to_string(),
            detail: serde_json::json!({ "fps": 6, "cursor_trails": true }),
        };
        let ev2 = TraceEvent {
            ts_ms: 1_700_000_000_250, elapsed_ms: 250, kind: "frame".to_string(),
            detail: serde_json::json!({ "index": 1, "file": "frame_000001.jpg" }),
        };
        write_trace_line(&mut buf, &ev1).expect("write ev1");
        write_trace_line(&mut buf, &ev2).expect("write ev2");

        let text = String::from_utf8(buf).expect("utf8");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let parsed1: TraceEvent = serde_json::from_str(lines[0]).expect("parse ev1");
        let parsed2: TraceEvent = serde_json::from_str(lines[1]).expect("parse ev2");
        assert_eq!(parsed1.kind, "recording_started");
        assert_eq!(parsed2.elapsed_ms, 250);
        assert_eq!(parsed2.detail["index"], 1);
    }

    #[test]
    fn resolve_mp4_output_path_defaults_and_overrides() {
        let base = std::env::temp_dir().join(format!("world-rec-test-{}", now_unix_ms()));
        fs::create_dir_all(&base).expect("mkdir base");

        assert_eq!(resolve_mp4_output_path(&base, None).expect("default"), base.join("recording.mp4"));
        assert_eq!(resolve_mp4_output_path(&base, Some("   ")).expect("blank"), base.join("recording.mp4"));

        let custom = base.join("nested").join("proof.mp4");
        let custom_str = custom.to_string_lossy().into_owned();
        let resolved = resolve_mp4_output_path(&base, Some(&custom_str)).expect("custom");
        assert_eq!(resolved, custom);
        assert!(base.join("nested").is_dir());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn recording_state_transition_guards_and_serialization() {
        assert_eq!(
            serde_json::to_value(RecordingState::Recording).unwrap(),
            serde_json::json!("recording")
        );
        assert_eq!(
            serde_json::to_value(RecordingState::Finalizing).unwrap(),
            serde_json::json!("finalizing")
        );
        assert_eq!(
            serde_json::to_value(RecordingState::Stopped).unwrap(),
            serde_json::json!("stopped")
        );
        assert_eq!(
            serde_json::to_value(RecordingState::Failed).unwrap(),
            serde_json::json!("failed")
        );

        assert!(RecordingState::Recording.can_append_frames());
        assert!(!RecordingState::Finalizing.can_append_frames());
        assert!(!RecordingState::Stopped.can_append_frames());
        assert!(!RecordingState::Failed.can_append_frames());

        // Valid happy path: Recording -> Finalizing -> Stopped
        let s = RecordingState::Recording
            .transition_to(RecordingState::Finalizing)
            .unwrap();
        let s = s.transition_to(RecordingState::Stopped).unwrap();
        assert!(s.is_terminal());

        // Valid failure paths
        assert!(
            RecordingState::Recording
                .transition_to(RecordingState::Failed)
                .is_ok()
        );
        assert!(
            RecordingState::Finalizing
                .transition_to(RecordingState::Failed)
                .is_ok()
        );

        // Illegal transitions
        assert!(
            RecordingState::Recording
                .transition_to(RecordingState::Stopped)
                .is_err()
        );
        assert!(
            RecordingState::Stopped
                .transition_to(RecordingState::Finalizing)
                .is_err()
        );
        assert!(
            RecordingState::Stopped
                .transition_to(RecordingState::Stopped)
                .is_err()
        );
        assert!(
            RecordingState::Stopped
                .transition_to(RecordingState::Recording)
                .is_err()
        );
        assert!(
            RecordingState::Failed
                .transition_to(RecordingState::Recording)
                .is_err()
        );
    }

    #[test]
    fn cannot_append_frames_after_stop_or_stop_already_stopped_recording() {
        let base = std::env::temp_dir().join(format!("world-rec-sm-{}", now_unix_ms()));
        fs::create_dir_all(&base).unwrap();
        let trace_path = base.join("trace.jsonl");
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&trace_path)
            .unwrap();

        let mut session = ActiveSession {
            info: RecordingInfo {
                id: "rec-test-1".into(),
                display_id: "disp-1".into(),
                status: RecordingState::Recording.as_str().into(),
                started_at_ms: 1000,
                stopped_at_ms: None,
                fps: 6,
                cursor_trails: true,
                frames_captured: 0,
                out_dir: base.display().to_string(),
                trace_path: trace_path.display().to_string(),
                mp4_path: None,
                note: None,
            },
            state: RecordingState::Recording,
            requested_out: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            frames_captured: Arc::new(AtomicU64::new(0)),
            trace_file: Arc::new(Mutex::new(BufWriter::new(file))),
            sampler: None,
        };

        assert_eq!(session.try_append_frame().unwrap(), 1);
        session.transition(RecordingState::Finalizing).unwrap();
        assert!(session.try_append_frame().is_err());
        session.transition(RecordingState::Stopped).unwrap();
        assert!(session.try_append_frame().is_err());

        // Stopping an already-stopped recording via DisplayRecorder returns an explicit error
        let recorder = DisplayRecorder::new();
        {
            let mut guard = recorder.state.lock().unwrap();
            guard
                .history
                .insert("disp-1".into(), session.snapshot());
        }
        let err = recorder.stop("disp-1").unwrap_err();
        assert!(
            err.to_string().contains("already in terminal state 'stopped'"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn non_frame_events_are_logged_to_active_trace_jsonl() {
        let base = std::env::temp_dir().join(format!("world-rec-ev-{}", now_unix_ms()));
        fs::create_dir_all(&base).unwrap();
        let trace_path = base.join("trace.jsonl");
        let file = OpenOptions::new().create(true).append(true).open(&trace_path).unwrap();
        let recorder = Arc::new(DisplayRecorder::new());
        {
            let mut guard = recorder.state.lock().unwrap();
            guard.active.insert("disp-ev-1".into(), ActiveSession {
                info: RecordingInfo {
                    id: "rec-ev-1".into(), display_id: "disp-ev-1".into(),
                    status: RecordingState::Recording.as_str().into(),
                    started_at_ms: now_unix_ms().saturating_sub(50), stopped_at_ms: None,
                    fps: 6, cursor_trails: true, frames_captured: 0,
                    out_dir: base.display().to_string(), trace_path: trace_path.display().to_string(),
                    mp4_path: None, note: None,
                },
                state: RecordingState::Recording, requested_out: None,
                stop_flag: Arc::new(AtomicBool::new(false)),
                frames_captured: Arc::new(AtomicU64::new(0)),
                trace_file: Arc::new(Mutex::new(BufWriter::new(file))),
                sampler: None,
            });
        }
        assert!(recorder.record_action_event("disp-ev-1", "web_click", serde_json::json!({ "selector": "#submit" })));
        let bus = crate::events::EventBus::new();
        let ev1 = bus.emit("display_takeover", "ui", serde_json::json!({ "id": "disp-ev-1", "control": "human" }));
        let ev2 = bus.emit("policy_blocked", "policy", serde_json::json!({ "display_id": "disp-ev-1", "url": "https://evil.invalid" }));
        let ev_other = bus.emit("display_takeover", "ui", serde_json::json!({ "id": "disp-other", "control": "human" }));
        assert!(recorder.record_world_event(&ev1));
        assert!(recorder.record_world_event(&ev2));
        assert!(!recorder.record_world_event(&ev_other));
        let raw = fs::read_to_string(&trace_path).unwrap();
        let events: Vec<TraceEvent> = raw.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].kind, "web_click");
        assert_eq!(events[0].detail["selector"], "#submit");
        assert_eq!(events[1].kind, "display_takeover");
        assert_eq!(events[1].detail["data"]["control"], "human");
        assert_eq!(events[2].kind, "policy_blocked");
        assert_eq!(events[2].detail["data"]["url"], "https://evil.invalid");
        let _ = fs::remove_dir_all(&base);
    }
}

fn extract_event_display_id(data: &serde_json::Value) -> Option<&str> {
    data.get("display_id")
        .or_else(|| data.get("display"))
        .or_else(|| data.get("id"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}
