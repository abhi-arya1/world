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
}

impl EventBus {
    pub fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(BROADCAST_CAP);
        Arc::new(Self {
            tx,
            ring: Mutex::new(VecDeque::with_capacity(RING_CAP)),
            seq: AtomicU64::new(1),
            always_watch: AtomicU64::new(0),
        })
    }

    pub fn set_always_watch(&self, count: u64) {
        self.always_watch.store(count, Ordering::Relaxed);
    }

    pub fn has_listeners(&self) -> bool {
        self.tx.receiver_count() > 0 || self.always_watch.load(Ordering::Relaxed) > 0
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WorldEvent> {
        self.tx.subscribe()
    }

    pub fn recent(&self, since_seq: Option<u64>, limit: usize) -> Vec<WorldEvent> {
        let Ok(ring) = self.ring.lock() else {
            return Vec::new();
        };
        let filtered: Vec<WorldEvent> = ring
            .iter()
            .filter(|ev| since_seq.map(|s| ev.seq > s).unwrap_or(true))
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

pub fn event_matches_filter(ev: &WorldEvent, kinds: &[String]) -> bool {
    if kinds.is_empty() {
        return true;
    }
    kinds.iter().any(|k| k == "*" || k.eq_ignore_ascii_case(&ev.kind))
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

        assert!(event_matches_filter(&e1, &[]));
        assert!(event_matches_filter(&e1, &["window_focused".to_string()]));
        assert!(!event_matches_filter(&e1, &["clipboard_changed".to_string()]));
        assert!(event_matches_filter(&e1, &["*".to_string()]));
    }
}
