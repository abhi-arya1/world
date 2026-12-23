use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rune::{
    Color, ColorScheme, Cx, El, Key, KeyEvent, Pixels, SharedWindowSpec, TextEdit, Titlebar, Tx,
    col, el, row, text,
};
use rune_psychoscript::{Data, Script, Sources};

use crate::bridge::{make_script_palette, open_url_detached, world_script_options};
use crate::design::{Palette, ty};
use crate::overlays::{AskWorkspaceContext, dispatch_palette_ask};
use crate::settings::{AppSettings, AppearanceMode};
use crate::settings_view::{self, SettingsSection};
use crate::{
    DaemonTransition, HostState, PopoutSlot, StreamTarget, TITLEBAR_H, TRAFFIC_LIGHTS, daemon,
    hosts, inspector, updater, user_config, wake_poll,
};

impl HostState {
    pub(crate) fn set_status_note(&mut self, note: String) {
        self.status_note = Some(note);
    }

    pub(crate) fn resolved_display_id(&self) -> Option<String> {
        if let Some(sel) = &self.selected_display {
            if self.snap.displays.iter().any(|d| &d.id == sel) {
                return Some(sel.clone());
            }
        }
        self.snap.displays.first().map(|d| d.id.clone())
    }

    pub(crate) fn sync_stream_target(&self) {
        let Some(shared) = &self.stream_target else {
            return;
        };
        let send_to_host = self.show_displays && !self.show_settings;
        let send_to_pip = self.pip_visible;
        let display_id = if send_to_host || send_to_pip {
            self.resolved_display_id()
        } else {
            None
        };
        let next = StreamTarget {
            display_id,
            send_to_host,
            send_to_pip,
        };
        let (lock, cv) = &**shared;
        if let Ok(mut guard) = lock.lock() {
            if *guard != next {
                *guard = next;
                cv.notify_all();
            }
        }
    }

    pub(crate) fn wake_poller(&self) {
        wake_poll(&self.poll_waker);
    }

    pub(crate) fn ask_workspace_context(&self, source: &'static str) -> AskWorkspaceContext {
        AskWorkspaceContext {
            source,
            active_space: self.active_app.clone(),
            active_display: self.selected_display.clone(),
            hostname: self.snap.hostname.clone(),
            spaces_count: self.snap.apps.len(),
            displays_count: self.snap.displays.len(),
        }
    }

    pub(crate) fn submit_home_ask(&mut self) {
        let prompt = self.home_prompt.text.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let ws = self.ask_workspace_context("home_capsule");
        self.home_prompt.clear();
        self.status_note = Some("Sending…".to_string());
        let host = self.self_handle.clone();
        dispatch_palette_ask(
            prompt,
            ws,
            Some(Box::new(move |delivery| {
                let line = delivery.status_line();
                if let Some(h) = host {
                    h.update(move |st, _| st.set_status_note(line));
                }
            })),
        );
    }

    pub(crate) fn reload_user_config(&mut self) {
        let overlay = user_config::load_user_script();
        let mut s = AppSettings::load();
        user_config::apply_overlay(&mut s, &overlay);
        self.settings = s;
        self.user_overlay = overlay;
        self.sync_script_palettes();
    }

    pub(crate) fn active_host(&self) -> hosts::HostEntry {
        self.hosts
            .iter()
            .find(|h| h.id == self.selected_host_id)
            .cloned()
            .unwrap_or_else(hosts::local_host_entry)
    }

    pub(crate) fn apply_active_host_target(&self) {
        let active = self.active_host();
        if active.is_local {
            daemon::set_active_target(daemon::TargetEndpoint::Local);
        } else {
            daemon::set_active_target(daemon::TargetEndpoint::Remote {
                base_url: active.base_url,
            });
        }
    }

    pub(crate) fn persist_hosts(&self) {
        let cfg = hosts::HostsConfig {
            selected_host_id: self.selected_host_id.clone(),
            saved_hosts: self.saved_hosts.clone(),
        };
        cfg.save();
    }

    pub(crate) fn select_host(&mut self, host_id: &str) {
        let resolved_id = if self.hosts.iter().any(|h| h.id == host_id) {
            host_id.to_string()
        } else {
            hosts::LOCAL_HOST_ID.to_string()
        };
        self.host_switcher_open = false;
        if self.selected_host_id == resolved_id {
            return;
        }
        self.selected_host_id = resolved_id;
        self.apply_active_host_target();
        self.persist_hosts();
        // Reset per-host view state without touching the local daemon.
        self.snap = daemon::DaemonSnapshot::default();
        self.selected_display = None;
        self.display_frame = None;
        self.active_app = None;
        self.script = None;
        self.script_dir = None;
        self.status_note = None;
        self.server_restart_target = None;
        self.sync_stream_target();
        self.wake_poller();
    }

    pub(crate) fn submit_add_host(&mut self) {
        let raw = self.add_host_input.text.trim().to_string();
        match hosts::make_saved_host(&raw) {
            Ok(entry) => {
                let new_id = entry.id.clone();
                if !self
                    .saved_hosts
                    .iter()
                    .any(|h| h.base_url.eq_ignore_ascii_case(&entry.base_url))
                {
                    self.saved_hosts.push(entry);
                }
                self.hosts = hosts::merge_hosts(&self.saved_hosts, &self.discovered_hosts);
                self.add_host_input.clear();
                self.add_host_error = None;
                self.select_host(&new_id);
            }
            Err(e) => {
                self.add_host_error = Some(e);
            }
        }
    }

    pub(crate) fn remove_saved_host(&mut self, host_id: &str) {
        self.saved_hosts.retain(|h| h.id != host_id);
        self.hosts = hosts::merge_hosts(&self.saved_hosts, &self.discovered_hosts);
        if self.selected_host_id == host_id {
            self.select_host(hosts::LOCAL_HOST_ID);
        } else {
            self.persist_hosts();
        }
    }

    pub(crate) fn merge_discovered_hosts(&mut self, peers: Vec<hosts::HostEntry>) {
        self.discovered_hosts = peers;
        self.hosts = hosts::merge_hosts(&self.saved_hosts, &self.discovered_hosts);
        if self.hosts.iter().any(|h| h.id == self.selected_host_id) {
            self.apply_active_host_target();
        }
    }

    pub(crate) fn new() -> Self {
        let hosts_cfg = hosts::HostsConfig::load();
        let merged_hosts = hosts::merge_hosts(&hosts_cfg.saved_hosts, &[]);
        let selected_host_id = if merged_hosts.iter().any(|h| h.id == hosts_cfg.selected_host_id) {
            hosts_cfg.selected_host_id.clone()
        } else {
            hosts::LOCAL_HOST_ID.to_string()
        };
        if let Some(active) = merged_hosts.iter().find(|h| h.id == selected_host_id) {
            if active.is_local {
                daemon::set_active_target(daemon::TargetEndpoint::Local);
            } else {
                daemon::set_active_target(daemon::TargetEndpoint::Remote {
                    base_url: active.base_url.clone(),
                });
            }
        }
        let snap = daemon::fetch_snapshot();
        let perms = inspector::check_permissions();
        let user_overlay = user_config::load_user_script();
        let mut settings = AppSettings::load();
        user_config::apply_overlay(&mut settings, &user_overlay);
        let initial_transition = if !snap.online && selected_host_id == hosts::LOCAL_HOST_ID {
            Some((DaemonTransition::Starting, std::time::Instant::now()))
        } else {
            None
        };
        let mut s = Self {
            snap,
            daemon_transition: initial_transition,
            tailscale_info_open: false,
            perms,
            perms_dismissed: false,
            settings,
            user_overlay,
            show_settings: false,
            show_displays: false,
            selected_display: None,
            display_frame: None,
            pip_visible: false,
            pip_overlay: None,
            stream_target: None,
            poll_waker: None,
            settings_section: SettingsSection::Themes,
            active_app: None,
            script: None,
            script_dir: None,
            popouts: [None, None, None, None],
            waker: None,
            self_handle: None,
            supervisor: None,
            launcher: None,
            window_rect: Arc::new(Mutex::new(None)),
            home_prompt: {
                let mut t = TextEdit::new("");
                t.focused = true;
                t
            },
            status_note: None,
            show_whats_new: updater::consume_first_open_after_update(),
            update_phase: updater::UpdatePhase::Idle,
            server_restart_target: None,
            hosts: merged_hosts,
            saved_hosts: hosts_cfg.saved_hosts,
            discovered_hosts: Vec::new(),
            selected_host_id,
            host_switcher_open: false,
            add_host_input: TextEdit::new(""),
            add_host_error: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            if a == "--app" {
                if let Some(id) = args.next() {
                    s.open_app(&id);
                }
            } else if a == "--preview-setup" {
                s.perms = inspector::PermissionsStatus {
                    accessibility: false,
                    screen_recording: true,
                };
            } else if a == "--preview-settings" {
                s.perms_dismissed = true;
                s.show_settings = true;
            } else if a == "--preview-server" {
                s.perms_dismissed = true;
                s.show_settings = true;
                s.settings_section = settings_view::SettingsSection::Server;
                s.snap.tailscale_ip = None;
                s.snap.tailscale_url = None;
                s.snap.tailscale_dns = None;
                s.snap.tailscale_auth_url = None;
            } else if a == "--preview-displays" {
                s.perms_dismissed = true;
                s.show_displays = true;
                if let Some(first) = s.snap.displays.first() {
                    s.selected_display = Some(first.id.clone());
                    if let Some((w, h, rgba)) = daemon::fetch_display_frame_rgba(&first.id) {
                        s.display_frame = Some(Pixels::from_rgba(w, h, rgba));
                    }
                }
            }
        }
        s
    }

    pub(crate) fn sync_script_palettes(&self) {
        let pal = make_script_palette(self.settings.clone());
        if let Some(script) = &self.script {
            script.set_palette(pal.clone());
        }
        for slot in self.popouts.iter().flatten() {
            slot.script.set_palette(pal.clone());
        }
    }

    pub(crate) fn open_app(&mut self, app_id: &str) {
        let Some(entry) = self.snap.apps.iter().find(|a| a.id == app_id).cloned() else {
            self.status_note = Some(format!("App '{}' not found", app_id));
            return;
        };
        let dir = PathBuf::from(&entry.dir);
        let init_js = dir.join("init.js");
        if daemon::is_local_target() && init_js.is_file() {
            if let Ok(sources) = Sources::from_dir(&dir) {
                let opts = world_script_options(entry.id.clone(), self.settings.clone());
                let script = Script::with_options(&entry.id, sources, opts);
                if let Some(w) = &self.waker {
                    script.set_waker(w.clone());
                }
                if let Err(e) = script.watch(&dir) {
                    eprintln!("world-app: watch failed for {}: {e}", dir.display());
                }
                self.script = Some(script);
                self.script_dir = Some(dir);
                self.active_app = Some(entry.id);
                self.show_settings = false;
                self.show_displays = false;
                self.status_note = None;
                self.sync_stream_target();
                return;
            }
        }
        self.script = None;
        self.script_dir = Some(dir);
        self.active_app = Some(entry.id);
        self.show_settings = false;
        self.show_displays = false;
        self.status_note = Some("This space runs in the browser.".to_string());
        self.sync_stream_target();
    }

    pub(crate) fn open_app_window(&mut self, app_id: &str, tx: &mut Tx) {
        let Some(entry) = self.snap.apps.iter().find(|a| a.id == app_id).cloned() else {
            return;
        };
        let dir = PathBuf::from(&entry.dir);
        if !daemon::is_local_target() || !dir.join("init.js").is_file() {
            let url = daemon::app_web_url(&entry.id);
            open_url_detached(&url);
            return;
        }
        // Pick an existing slot for this app_id, or the first empty slot, or recycle slot 3
        let slot_idx = self
            .popouts
            .iter()
            .position(|p| p.as_ref().is_some_and(|s| s.app_id == entry.id))
            .or_else(|| self.popouts.iter().position(|p| p.is_none()))
            .unwrap_or(3);

        if let Ok(sources) = Sources::from_dir(&dir) {
            let opts = world_script_options(entry.id.clone(), self.settings.clone());
            let script = Script::with_options(&format!("{}-win-{slot_idx}", entry.id), sources, opts);
            if let Some(w) = &self.waker {
                script.set_waker(w.clone());
            }
            let _ = script.watch(&dir);
            self.popouts[slot_idx] = Some(PopoutSlot {
                app_id: entry.id.clone(),
                title: entry.title.clone(),
                script,
            });
            let win_key = format!("world-space-{slot_idx}");
            let cs = match self.settings.appearance {
                AppearanceMode::System => ColorScheme::System,
                AppearanceMode::Dark => ColorScheme::Dark,
                AppearanceMode::Light => ColorScheme::Light,
            };
            let spec = match slot_idx {
                0 => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_0)
                    .on_key(popout_key_0)
                    .on_close(|s, _| s.popouts[0] = None),
                1 => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_1)
                    .on_key(popout_key_1)
                    .on_close(|s, _| s.popouts[1] = None),
                2 => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_2)
                    .on_key(popout_key_2)
                    .on_close(|s, _| s.popouts[2] = None),
                _ => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_3)
                    .on_key(popout_key_3)
                    .on_close(|s, _| s.popouts[3] = None),
            }
            .min_size((480.0, 360.0))
            .titlebar(Titlebar::new(TITLEBAR_H).traffic_lights(TRAFFIC_LIGHTS.0, TRAFFIC_LIGHTS.1))
            .color_scheme(cs);
            tx.open_shared_window(spec);
        }
    }
}

pub(crate) fn dispatch_script_key(script: &Script, ev: &KeyEvent) -> bool {
    let key_name = match ev.key {
        Key::Up => Some("ArrowUp".to_string()),
        Key::Down => Some("ArrowDown".to_string()),
        Key::Left => Some("ArrowLeft".to_string()),
        Key::Right => Some("ArrowRight".to_string()),
        Key::Enter => Some("Enter".to_string()),
        Key::Escape => Some("Escape".to_string()),
        Key::Backspace => Some("Backspace".to_string()),
        Key::Tab => Some("Tab".to_string()),
        Key::Text(ref t) => Some(t.clone()),
        _ => None,
    };
    if let Some(k) = key_name {
        if script.call("onKey", [Data::String(k.clone())]).is_ok() {
            return true;
        }
        if script.fire("onKey", [Data::String(k)]) {
            return true;
        }
    }
    false
}

fn popout_view_slot(slot_idx: usize, s: &HostState, cx: &mut Cx<HostState>) -> El {
    cx.focus_ring(0.0, 0.0, Color::TRANSPARENT);
    let p = Palette::for_settings(&s.settings, cx.system_dark());
    let Some(slot) = &s.popouts[slot_idx] else {
        return el().w_full().h_full().fill(p.canvas);
    };
    col()
        .key(format!("popout-root-{slot_idx}"))
        .w_full()
        .h_full()
        .fill(p.canvas)
        .child(
            row()
                .key(format!("popout-titlebar-{slot_idx}"))
                .w_full()
                .h(TITLEBAR_H)
                .pl(84.0)
                .pr(16.0)
                .center_y()
                .window_drag()
                .child(text(slot.title.clone()).font(ty::CONTROL).color(p.ink))
                .child(el().grow(1.0)),
        )
        .child(el().w_full().h(0.5).fill(p.hairline))
        .child(el().w_full().grow(1.0).child(slot.script.view(cx)))
}

fn popout_view_0(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(0, s, cx) }
fn popout_view_1(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(1, s, cx) }
fn popout_view_2(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(2, s, cx) }
fn popout_view_3(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(3, s, cx) }

fn popout_key_slot(slot_idx: usize, s: &mut HostState, ev: &KeyEvent) -> bool {
    if let Some(slot) = &s.popouts[slot_idx] {
        return dispatch_script_key(&slot.script, ev);
    }
    false
}
fn popout_key_0(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(0, s, ev) }
fn popout_key_1(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(1, s, ev) }
fn popout_key_2(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(2, s, ev) }
fn popout_key_3(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(3, s, ev) }

