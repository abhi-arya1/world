//! Reactive OS event bus for World: zero-overhead when idle (watcher only runs while
//! subscribers or active event-driven mods exist), delivering structured events via
//! tokio::sync::broadcast + ring buffer replay.
//!
//! Supported event kinds:
//!   - window_focused    (active window id / app / title changed)
//!   - title_changed     (same window id, title changed — e.g. browser tab switch)
//!   - app_launched      (new app appeared in visible window list)
//!   - app_closed        (app disappeared from visible window list)
//!   - clipboard_changed (UTF-8 clipboard text hash changed, preview included)
//!   - idle_changed      (user crossed idle threshold, e.g. 60s)
//!   - mod_triggered     (a local mod executed in response to an event or manual trigger)
//!   - hud_action        (user clicked a button or submitted input in a World HUD)
//!   - browser_action    (action/event emitted from the World Browser Mods extension)
use crate::platform::{DesktopDriver, Platform};
use crate::types::{WindowInfo, WorldEvent};
use std::collections::{BTreeSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

const RING_CAP: usize = 256;
const BROADCAST_CAP: usize = 512;
const POLL_INTERVAL_MS: u64 = 120;
const IDLE_THRESHOLD_MS: u64 = 60_000;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn hash_str(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn clip_preview(s: &str, max_chars: usize) -> String {
    let clean: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        format!("{clean}…")
    } else {
        clean
    }
}

pub struct EventBus {
    tx: broadcast::Sender<WorldEvent>,
    ring: Mutex<VecDeque<WorldEvent>>,
    seq: AtomicU64,
    always_watch: AtomicU64,
    /// Permanent daemon-internal subscribers (e.g. `spawn_event_mod_runner`) that live
    /// for the server's lifetime and must not keep the OS watcher polling when idle.
    internal_subscribers: AtomicU64,
}

impl EventBus {
    pub fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(BROADCAST_CAP);
        Arc::new(Self {
            tx,
            ring: Mutex::new(VecDeque::with_capacity(RING_CAP)),
            seq: AtomicU64::new(1),
            always_watch: AtomicU64::new(0),
            internal_subscribers: AtomicU64::new(0),
        })
    }

    pub fn set_always_watch(&self, count: u64) {
        self.always_watch.store(count, Ordering::Relaxed);
    }

    pub fn has_listeners(&self) -> bool {
        self.tx.receiver_count() > self.internal_subscribers.load(Ordering::Relaxed) as usize
            || self.always_watch.load(Ordering::Relaxed) > 0
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WorldEvent> {
        self.tx.subscribe()
    }

    /// Subscribe a permanent daemon-internal consumer (lives for server lifetime) without
    /// counting it as an external listener that wakes the idle OS watcher.
    pub fn subscribe_internal(&self) -> broadcast::Receiver<WorldEvent> {
        self.internal_subscribers.fetch_add(1, Ordering::Relaxed);
        self.tx.subscribe()
    }

    /// Highest sequence number emitted so far (0 if no events have been emitted).
    pub fn latest_seq(&self) -> u64 {
        self.seq.load(Ordering::Relaxed).saturating_sub(1)
    }

    #[cfg(test)]
    pub fn recent(&self, since_seq: Option<u64>, limit: usize) -> Vec<WorldEvent> {
        self.recent_filtered(since_seq, &[], limit)
    }

    /// Return up to `limit` recent events strictly newer than `since_seq` that match `kinds`.
    /// Filtering happens BEFORE applying `limit` so rare kinds (e.g. `ask_created`) are never
    /// crowded out by high-frequency OS events in the ring buffer.
    pub fn recent_filtered(
        &self,
        since_seq: Option<u64>,
        kinds: &[String],
        limit: usize,
    ) -> Vec<WorldEvent> {
        let Ok(ring) = self.ring.lock() else {
            return Vec::new();
        };
        let filtered: Vec<WorldEvent> = ring
            .iter()
            .filter(|ev| since_seq.map(|s| ev.seq > s).unwrap_or(true))
            .filter(|ev| event_matches_filter(ev, kinds))
            .cloned()
            .collect();
        let cap = limit.min(RING_CAP);
        if filtered.len() > cap {
            filtered[filtered.len() - cap..].to_vec()
        } else {
            filtered
        }
    }

    pub fn emit(&self, kind: &str, source: &str, data: serde_json::Value) -> WorldEvent {
        let ev = WorldEvent {
            seq: self.seq.fetch_add(1, Ordering::Relaxed),
            ts_ms: now_ms(),
            kind: kind.to_string(),
            source: source.to_string(),
            data,
        };
        if let Ok(mut ring) = self.ring.lock() {
            if ring.len() >= RING_CAP {
                ring.pop_front();
            }
            ring.push_back(ev.clone());
        }
        let _ = self.tx.send(ev.clone());
        ev
    }

    /// Spawn the lazy OS state watcher. Sleeps cleanly with zero desktop calls when nobody
    /// is subscribed and no event mods are enabled.
    pub fn spawn_watcher(self: &Arc<Self>, driver: Arc<Platform>) -> tokio::task::JoinHandle<()> {
        let bus = self.clone();
        tokio::spawn(async move {
            let mut last_active: Option<WindowInfo> = None;
            let mut last_apps: BTreeSet<String> = BTreeSet::new();
            let mut last_clip_hash: Option<u64> = None;
            let mut last_idle: Option<bool> = None;
            let mut initialized = false;
            let mut clip_tick: u32 = 0;

            loop {
                if !bus.has_listeners() {
                    initialized = false;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }

                let d = driver.clone();
                let check_clip = clip_tick % 3 == 0;
                clip_tick = clip_tick.wrapping_add(1);

                let snap = tokio::task::spawn_blocking(move || {
                    let wins = d.windows().ok();
                    let pointer = d.pointer();
                    let clip = if check_clip { d.clipboard_get().ok() } else { None };
                    (wins, pointer, clip)
                })
                .await;

                let Ok((wins, pointer, clip)) = snap else {
                    tokio::time::sleep(Duration::from_millis(POLL_INTERVAL_MS)).await;
                    continue;
                };

                if let Some((active, all_wins)) = wins {
                    let cur_apps: BTreeSet<String> = all_wins
                        .iter()
                        .filter(|w| !w.app.is_empty())
                        .map(|w| w.app.clone())
                        .collect();

                    if initialized {
                        for app in cur_apps.difference(&last_apps) {
                            bus.emit("app_launched", "os", serde_json::json!({ "app": app }));
                        }
                        for app in last_apps.difference(&cur_apps) {
                            bus.emit("app_closed", "os", serde_json::json!({ "app": app }));
                        }

                        match (&last_active, &active) {
                            (Some(prev), Some(cur)) => {
                                if prev.id != cur.id || prev.app != cur.app {
                                    bus.emit(
                                        "window_focused",
                                        "os",
                                        serde_json::json!({
                                            "window": cur,
                                            "previous": {
                                                "id": prev.id,
                                                "app": prev.app,
                                                "title": prev.title,
                                            }
                                        }),
                                    );
                                } else if prev.title != cur.title {
                                    bus.emit(
                                        "title_changed",
                                        "os",
                                        serde_json::json!({
                                            "window": cur,
                                            "previous_title": prev.title,
                                        }),
                                    );
                                }
                            }
                            (None, Some(cur)) => {
                                bus.emit(
                                    "window_focused",
                                    "os",
                                    serde_json::json!({ "window": cur }),
                                );
                            }
                            _ => {}
                        }
                    }

                    last_active = active;
                    last_apps = cur_apps;
                }

                if let Some(text) = clip {
                    let h = hash_str(&text);
                    if initialized && last_clip_hash.is_some() && last_clip_hash != Some(h) {
                        bus.emit(
                            "clipboard_changed",
                            "os",
                            serde_json::json!({
                                "len": text.len(),
                                "hash": format!("{h:016x}"),
                                "preview": clip_preview(&text, 240),
                                "text": if text.len() <= 4096 { Some(text.clone()) } else { None },
                            }),
                        );
                    }
                    last_clip_hash = Some(h);
                }

                if let Some(p) = pointer {
                    if let Some(idle_ms) = p.hid_idle_ms {
                        let is_idle = idle_ms >= IDLE_THRESHOLD_MS;
                        if initialized && last_idle.is_some() && last_idle != Some(is_idle) {
                            bus.emit(
                                "idle_changed",
                                "os",
                                serde_json::json!({
                                    "idle": is_idle,
                                    "idle_ms": idle_ms,
                                }),
                            );
                        }
                        last_idle = Some(is_idle);
                    }
                }

                initialized = true;
                tokio::time::sleep(Duration::from_millis(POLL_INTERVAL_MS)).await;
            }
        })
    }
}

/// Self-documenting metadata for a single event kind emitted by World.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct EventKindSpec {
    pub kind: &'static str,
    pub description: &'static str,
    pub payload_example: &'static str,
}

static EVENT_KIND_SPECS: &[EventKindSpec] = &[
    EventKindSpec {
        kind: "window_focused",
        description: "Active desktop window id or app changed",
        payload_example: r#"{"window":{"id":42,"app":"Chrome","title":"World"},"previous":{"id":41,"app":"Terminal","title":"zsh"}}"#,
    },
    EventKindSpec {
        kind: "title_changed",
        description: "Active window title changed without changing window id (e.g. tab switch)",
        payload_example: r#"{"window":{"id":42,"app":"Chrome","title":"Docs"},"previous_title":"World"}"#,
    },
    EventKindSpec {
        kind: "app_launched",
        description: "A new application appeared in the visible window list",
        payload_example: r#"{"app":"Slack"}"#,
    },
    EventKindSpec {
        kind: "app_closed",
        description: "An application disappeared from the visible window list",
        payload_example: r#"{"app":"Slack"}"#,
    },
    EventKindSpec {
        kind: "clipboard_changed",
        description: "UTF-8 clipboard text hash changed",
        payload_example: r#"{"len":11,"hash":"0123456789abcdef","preview":"hello world","text":"hello world"}"#,
    },
    EventKindSpec {
        kind: "idle_changed",
        description: "User crossed the HID idle threshold (60s)",
        payload_example: r#"{"idle":true,"idle_ms":60120}"#,
    },
    EventKindSpec {
        kind: "display_created",
        description: "An isolated virtual display was created",
        payload_example: r#"{"id":"disp-1a2b3c","name":"QA","display_ref":":125","backend":"xvfb"}"#,
    },
    EventKindSpec {
        kind: "display_destroyed",
        description: "An isolated virtual display was destroyed",
        payload_example: r#"{"id":"disp-1a2b3c"}"#,
    },
    EventKindSpec {
        kind: "display_takeover",
        description: "Human took interactive control of a virtual display (agent inputs paused)",
        payload_example: r#"{"id":"disp-1a2b3c","control":"human"}"#,
    },
    EventKindSpec {
        kind: "display_handback",
        description: "Human handed control of a virtual display back to the agent",
        payload_example: r#"{"id":"disp-1a2b3c","control":"agent"}"#,
    },
    EventKindSpec {
        kind: "widget_action",
        description: "User triggered an action button on a World widget (alias: widget.action)",
        payload_example: r#"{"widget_id":"pi-control-deck","action_id":"restart","label":"Restart"}"#,
    },
    EventKindSpec {
        kind: "widget_updated",
        description: "A widget spec was created or updated",
        payload_example: r#"{"id":"pi-control-deck","title":"Pi Control"}"#,
    },
    EventKindSpec {
        kind: "widget_removed",
        description: "A widget spec was deleted",
        payload_example: r#"{"id":"pi-control-deck"}"#,
    },
    EventKindSpec {
        kind: "notification",
        description: "A notification was sent via /notifications or world notify",
        payload_example: r#"{"id":"ntf-1","title":"Build passed","body":"All 52 tests green","widget_id":null}"#,
    },
    EventKindSpec {
        kind: "approval_requested",
        description: "An agent requested human approval for a sensitive action",
        payload_example: r#"{"id":"apr-1","title":"Deploy to prod","status":"pending"}"#,
    },
    EventKindSpec {
        kind: "approval_decided",
        description: "A human approved or denied a pending approval request",
        payload_example: r#"{"id":"apr-1","status":"approved","note":"ship it"}"#,
    },
    EventKindSpec {
        kind: "mod_triggered",
        description: "A local event-driven mod executed",
        payload_example: r#"{"mod":"clip-clean","event_kind":"clipboard_changed","ok":true,"exit_code":0,"stdout":""}"#,
    },
    EventKindSpec {
        kind: "browser_action",
        description: "An action or custom event emitted from the World browser extension",
        payload_example: r#"{"mod":"gh-focus","url":"https://github.com/abhi-arya1/world","title":"world"}"#,
    },
    EventKindSpec {
        kind: "api_captured",
        description: "Browser extension captured HTTP endpoints for a host",
        payload_example: r#"{"id":"cap-1","host":"api.example.com","count":4}"#,
    },
    EventKindSpec {
        kind: "ask_created",
        description: "An agent or widget created an interactive ask prompt",
        payload_example: r#"{"id":"ask-1","prompt":"Pick environment","status":"open"}"#,
    },
    EventKindSpec {
        kind: "ask_replied",
        description: "A human replied to an interactive ask prompt",
        payload_example: r#"{"id":"ask-1","reply":"staging","status":"replied"}"#,
    },
    EventKindSpec {
        kind: "app_reloaded",
        description: "A World app was created, forked, reloaded, undone, or removed",
        payload_example: r#"{"app":"triage-deck"}"#,
    },
    EventKindSpec {
        kind: "app_removed",
        description: "A World app directory was removed from disk",
        payload_example: r#"{"app":"triage-deck"}"#,
    },
    EventKindSpec {
        kind: "apps_changed",
        description: "The set of installed World apps changed on disk",
        payload_example: r#"{}"#,
    },
    EventKindSpec {
        kind: "state_changed",
        description: "A World app persisted JSON state was replaced or patched",
        payload_example: r#"{"app":"triage-deck","state":{"unread":3}}"#,
    },
    EventKindSpec {
        kind: "activity_updated",
        description: "A live activity record was created, updated, or removed",
        payload_example: r#"{"id":"act-1","title":"Building release","status":"running"}"#,
    },
    EventKindSpec {
        kind: "theme_changed",
        description: "World desktop theme configuration changed on disk",
        payload_example: r#"{}"#,
    },
    EventKindSpec {
        kind: "shell_changed",
        description: "World desktop shell configuration changed on disk",
        payload_example: r#"{}"#,
    },
];

/// Return the registry of all event kinds emitted anywhere in World.
pub fn event_kind_specs() -> &'static [EventKindSpec] {
    EVENT_KIND_SPECS
}

/// Normalize dot/hyphen/underscore event kind aliases into canonical snake_case
/// (e.g. `display.handback` -> `display_handback`, `widget.action` -> `widget_action`).
pub fn canonical_event_kind(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c == '.' || c == '-' { '_' } else { c })
        .collect()
}

pub fn event_matches_filter(ev: &WorldEvent, kinds: &[String]) -> bool {
    if kinds.is_empty() {
        return true;
    }
    let ev_canon = canonical_event_kind(&ev.kind);
    kinds.iter().any(|k| {
        let trimmed = k.trim();
        trimmed == "*" || canonical_event_kind(trimmed) == ev_canon
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_bus_ring_and_filter() {
        let bus = EventBus::new();
        assert!(!bus.has_listeners());
        let mut rx = bus.subscribe();
        assert!(bus.has_listeners());

        let e1 = bus.emit("window_focused", "os", serde_json::json!({"app": "Chrome"}));
        let e2 = bus.emit("clipboard_changed", "os", serde_json::json!({"len": 5}));
        assert_eq!(e1.seq, 1);
        assert_eq!(e2.seq, 2);

        let r1 = rx.try_recv().unwrap();
        assert_eq!(r1.kind, "window_focused");
        let recent = bus.recent(Some(1), 10);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].kind, "clipboard_changed");
        assert_eq!(bus.latest_seq(), 2);

        // recent_filtered filters BEFORE applying limit so rare events are never crowded out
        bus.emit("ask_created", "os-inspector", serde_json::json!({"id": "ask-1", "prompt": "fix"}));
        for i in 0..10 {
            bus.emit("window_focused", "os", serde_json::json!({"i": i}));
        }
        let asks = bus.recent_filtered(Some(0), &["ask_created".to_string()], 2);
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].kind, "ask_created");

        assert!(event_matches_filter(&e1, &[]));
        assert!(event_matches_filter(&e1, &["window_focused".to_string()]));
        assert!(!event_matches_filter(&e1, &["clipboard_changed".to_string()]));
        assert!(event_matches_filter(&e1, &["*".to_string()]));
    }

    #[test]
    fn internal_subscriber_does_not_wake_idle_watcher() {
        let bus = EventBus::new();
        assert!(!bus.has_listeners());

        // Internal daemon subscriber (like event-mod runner) must not flip has_listeners().
        let _internal_rx = bus.subscribe_internal();
        assert!(!bus.has_listeners());

        // An external subscriber flips has_listeners() to true, and dropping it returns to idle.
        {
            let _ext_rx = bus.subscribe();
            assert!(bus.has_listeners());
        }
        assert!(!bus.has_listeners());

        // Enabling at least one event mod flips has_listeners() to true via always_watch.
        bus.set_always_watch(1);
        assert!(bus.has_listeners());
        bus.set_always_watch(0);
        assert!(!bus.has_listeners());
    }

    #[test]
    fn canonical_event_kind_normalizes_dots_and_hyphens() {
        assert_eq!(canonical_event_kind("display.handback"), "display_handback");
        assert_eq!(canonical_event_kind("display_handback"), "display_handback");
        assert_eq!(canonical_event_kind("widget.action"), "widget_action");
        assert_eq!(canonical_event_kind("WIDGET-ACTION"), "widget_action");
        assert_eq!(canonical_event_kind("  Approval.Decided  "), "approval_decided");
    }

    #[test]
    fn event_filter_matches_dot_and_underscore_aliases() {
        let bus = EventBus::new();
        let e_dot = bus.emit("widget.action", "ios", serde_json::json!({"widget_id": "w1"}));
        let e_under = bus.emit("display_handback", "ui", serde_json::json!({"id": "disp-1"}));

        assert!(event_matches_filter(&e_dot, &["widget_action".to_string()]));
        assert!(event_matches_filter(&e_dot, &["widget.action".to_string()]));
        assert!(event_matches_filter(&e_under, &["display.handback".to_string()]));
        assert!(event_matches_filter(&e_under, &["display_handback".to_string()]));
        assert!(!event_matches_filter(&e_under, &["display.takeover".to_string()]));
    }

    #[test]
    fn event_kind_specs_are_complete_unique_and_valid_json() {
        let specs = event_kind_specs();
        let mut seen = BTreeSet::new();
        for spec in specs {
            assert!(!spec.kind.is_empty());
            assert!(!spec.description.is_empty());
            assert!(
                seen.insert(spec.kind),
                "duplicate event kind spec: {}",
                spec.kind
            );
            let parsed: serde_json::Value = serde_json::from_str(spec.payload_example)
                .unwrap_or_else(|e| panic!("invalid JSON example for {}: {e}", spec.kind));
            assert!(parsed.is_object(), "example for {} should be a JSON object", spec.kind);
        }

        for required in [
            "window_focused",
            "title_changed",
            "app_launched",
            "app_closed",
            "clipboard_changed",
            "idle_changed",
            "display_created",
            "display_destroyed",
            "display_takeover",
            "display_handback",
            "widget_action",
            "notification",
            "approval_requested",
            "approval_decided",
            "mod_triggered",
            "browser_action",
            "api_captured",
            "ask_created",
            "ask_replied",
        ] {
            assert!(seen.contains(required), "missing required event kind spec: {required}");
        }
    }
}
