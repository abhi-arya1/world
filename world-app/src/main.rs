mod bridge;
mod daemon;
mod home_view;
mod host_actions;
mod host_view;
mod hosts;
mod hosts_view;
mod http_pool;
mod design;
mod displays_ui;
mod icons;
mod inspector;
mod loops;
mod settings;
mod settings_view;
mod user_config;
mod overlays;
mod tray;
mod updater;

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;


use daemon::{DaemonSnapshot, DaemonSupervisor};
use overlays::{
    ApprovalOverlayState, InspectHudState, InspectRingState, PaletteState,
    approval_overlay_view, clamp_hud_rect, inspect_hud_view,
    inspect_ring_view, palette_view, place_palette_centered,
};
#[cfg(not(target_os = "macos"))]
use tray::{build_tray_menu, tray_icon};
use design::rad;
pub(crate) use bridge::open_url_detached;
use rune::{
    Align, App, AppHandle, AppSpec, ColorScheme, DisplayTarget, OverlayHandle, OverlayPlacement,
    OverlaySpec, Pixels, ScreenEdge, TextEdit, Titlebar, Tray, Tx, Waker,
    WindowOptions, WindowSpec,
};
use settings::{AppSettings, AppearanceMode};
use settings_view::SettingsSection;
use rune_psychoscript::Script;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DaemonTransition {
    Starting,
    Stopping,
    Restarting { old_pid: u32 },
    SwitchingTailscale { old_pid: u32, target_enabled: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StreamTarget {
    pub display_id: Option<String>,
    pub send_to_host: bool,
    pub send_to_pip: bool,
}

pub(crate) type SharedStreamTarget = Arc<(Mutex<StreamTarget>, Condvar)>;
pub(crate) type PollWaker = Arc<(Mutex<u64>, Condvar)>;

pub(crate) fn wake_poll(waker: &Option<PollWaker>) {
    if let Some(pw) = waker {
        let (lock, cv) = &**pw;
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cv.notify_all();
        }
    }
}

pub(crate) struct PopoutSlot {
    pub(crate) app_id: String,
    pub(crate) title: String,
    pub(crate) script: Script,
}

pub(crate) const TITLEBAR_H: f32 = 48.0;
pub(crate) const TRAFFIC_LIGHTS: (f32, f32) = (16.0, 17.0);
pub(crate) const SIDEBAR_W: f32 = 208.0;

pub(crate) struct HostState {
    pub(crate) snap: DaemonSnapshot,
    pub(crate) daemon_transition: Option<(DaemonTransition, std::time::Instant)>,
    pub(crate) tailscale_info_open: bool,
    pub(crate) perms: inspector::PermissionsStatus,
    pub(crate) perms_dismissed: bool,
    pub(crate) settings: AppSettings,
    pub(crate) user_overlay: user_config::UserScriptOverlay,
    pub(crate) show_settings: bool,
    pub(crate) show_displays: bool,
    pub(crate) selected_display: Option<String>,
    pub(crate) display_frame: Option<Pixels>,
    pub(crate) pip_visible: bool,
    pub(crate) pip_overlay: Option<OverlayHandle<displays_ui::DisplayPipState>>,
    pub(crate) stream_target: Option<SharedStreamTarget>,
    pub(crate) poll_waker: Option<PollWaker>,
    pub(crate) settings_section: SettingsSection,
    pub(crate) active_app: Option<String>,
    pub(crate) script: Option<Script>,
    pub(crate) script_dir: Option<PathBuf>,
    pub(crate) popouts: [Option<PopoutSlot>; 4],
    pub(crate) waker: Option<Waker>,
    pub(crate) self_handle: Option<AppHandle<HostState>>,
    pub(crate) supervisor: Option<Arc<DaemonSupervisor>>,
    pub(crate) launcher: Option<AppHandle<PaletteState>>,
    pub(crate) window_rect: Arc<Mutex<Option<[f32; 4]>>>,
    pub(crate) status_note: Option<String>,
    pub(crate) skill_copied_at: Option<std::time::Instant>,
    pub(crate) show_whats_new: bool,
    pub(crate) update_phase: updater::UpdatePhase,
    pub(crate) server_restart_target: Option<String>,
    pub(crate) hosts: Vec<hosts::HostEntry>,
    pub(crate) saved_hosts: Vec<hosts::HostEntry>,
    pub(crate) discovered_hosts: Vec<hosts::HostEntry>,
    pub(crate) selected_host_id: String,
    pub(crate) add_host_input: TextEdit,
    pub(crate) add_host_error: Option<String>,
}

fn main() {
    let headless = std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--snap"
                | "--tree"
                | "--script"
                | "--list-scenes"
                | "--list-windows"
                | "--trace"
                | "--strip"
                | "--video"
                | "--html"
                | "--desktop"
        )
    });

    let initial_overlay = user_config::load_user_script();
    let mut initial_settings = AppSettings::load();
    user_config::apply_overlay(&mut initial_settings, &initial_overlay);
    let supervisor = if !headless {
        Some(Arc::new(DaemonSupervisor::start_if_needed(
            initial_settings.tailscale_enabled,
        )))
    } else {
        None
    };

    let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));

    rune::run_windows(move |displays| {
        let displays_snapshot = displays.to_vec();
        let host_spec = AppSpec::<HostState> {
            setup: Some(|s, w| {
                s.waker = Some(w.clone());
                if let Some(script) = &s.script {
                    script.set_waker(w);
                }
            }),
            poll: Some(|s, now, tx| {
                let mut dirty = false;
                if let Some(at) = s.skill_copied_at {
                    if at.elapsed() >= std::time::Duration::from_secs(2) {
                        s.skill_copied_at = None;
                        dirty = true;
                    }
                }
                if let Some(script) = &s.script {
                    dirty |= script.poll(now, tx);
                }
                for slot in s.popouts.iter().flatten() {
                    dirty |= slot.script.poll(now, tx);
                }
                dirty
            }),
            on_key: Some(|s, ev, tx| {
                if user_config::matches_key_event(ev, &s.settings.shortcut_palette_local) {
                    if let Some(pal) = &s.launcher {
                        let apps = s.snap.apps.clone();
                        let commands = s.user_overlay.commands.clone();
                        let settings = s.settings.clone();
                        pal.update(move |p, _| {
                            p.apps = apps;
                            p.commands = commands;
                            p.settings = settings;
                            p.query.clear();
                            p.picked = 0;
                        });
                        place_palette_centered(pal, s.self_handle.as_ref(), &s.window_rect);
                        pal.open();
                        return true;
                    }
                }
                if user_config::matches_key_event(ev, &s.settings.shortcut_toggle_sidebar) {
                    s.settings.sidebar_collapsed = !s.settings.sidebar_collapsed;
                    s.settings.save();
                    return true;
                }
                if user_config::matches_key_event(ev, &s.settings.shortcut_settings) {
                    s.show_settings = !s.show_settings;
                    s.sync_stream_target();
                    return true;
                }
                if user_config::matches_key_event(ev, &s.settings.shortcut_new_window) {
                    if let Some(id) = s.active_app.clone() {
                        s.open_app_window(&id, tx);
                        return true;
                    }
                }
                if !s.show_settings {
                    if let Some(script) = &s.script {
                        if host_actions::dispatch_script_key(script, ev) {
                            return true;
                        }
                    }
                }
                false
            }),
            min_size: Some((840.0, 560.0)),
            ..AppSpec::new("World", (980.0, 680.0), HostState::new, host_view::host_view)
        };

        let initial_cs = match initial_settings.appearance {
            AppearanceMode::System => ColorScheme::System,
            AppearanceMode::Dark => ColorScheme::Dark,
            AppearanceMode::Light => ColorScheme::Light,
        };
        let mut host_app = App::new(host_spec)
            .titlebar(Titlebar::new(TITLEBAR_H).traffic_lights(TRAFFIC_LIGHTS.0, TRAFFIC_LIGHTS.1))
            .color_scheme(initial_cs)
            .keep_running();
        let host_handle = host_app.handle();

        let approval_overlay: OverlayHandle<ApprovalOverlayState> = host_app.overlay(
            OverlaySpec::new("world-approval-gate", (356.0, 134.0), approval_overlay_view)
                .edge(ScreenEdge::Top)
                .margin(14.0)
                .align(Align::End)
                .inset(14.0)
                .interactive(true),
            ApprovalOverlayState {
                items: Vec::new(),
                host: host_handle.clone(),
            },
        );

        let inspect_ring: OverlayHandle<InspectRingState> = host_app.overlay(
            OverlaySpec::new("world-inspect-ring", (120.0, 40.0), inspect_ring_view)
                .interactive(false),
            InspectRingState { visible: false },
        );

        let pip_overlay: OverlayHandle<displays_ui::DisplayPipState> = host_app.overlay(
            OverlaySpec::new("world-display-pip", (400.0, 278.0), displays_ui::display_pip_view)
                .edge(ScreenEdge::Bottom)
                .margin(16.0)
                .align(Align::End)
                .inset(16.0)
                .interactive(true),
            displays_ui::DisplayPipState {
                settings: initial_settings.clone(),
                ..Default::default()
            },
        );

        let inspect_spec = AppSpec::new(
            "World Inspector",
            (340.0, 48.0),
            || unreachable!(),
            inspect_hud_view,
        );
        let inspect_app = App::new(inspect_spec).windowless();
        let inspect_handle = inspect_app.handle();
        let me_for_insp = inspect_handle.clone();
        let host_for_insp = host_handle.clone();
        let ring_for_insp = inspect_ring.clone();

        let inspect_app = inspect_app
            .init(move || {
                let mut prompt = TextEdit::new("");
                prompt.focused = true;
                InspectHudState {
                    target: inspector::InspectTarget::default(),
                    prompt,
                    sending: false,
                    last_error: None,
                    me: me_for_insp.clone(),
                    host: host_for_insp.clone(),
                    ring: ring_for_insp.clone(),
                }
            })
            .on_focus(|s, focused, tx| {
                if !focused {
                    s.ring.hide();
                    tx.close_window();
                }
            });

        let palette_spec = AppSpec::new(
            "World Palette",
            (460.0, 140.0),
            || unreachable!(),
            palette_view,
        );
        let shared_host_rect: Arc<Mutex<Option<[f32; 4]>>> = Arc::new(Mutex::new(None));
        let palette_app = App::new(palette_spec)
            .windowless()
            .fit_content_height()
            .color_scheme(initial_cs);
        let palette_handle = palette_app.handle();
        let host_for_pal = host_handle.clone();
        let me_for_pal = palette_handle.clone();
        let rect_for_pal = shared_host_rect.clone();
        let settings_for_pal = initial_settings.clone();
        let commands_for_pal = initial_overlay.commands.clone();
        let accel_palette = user_config::to_rune_accelerator(&initial_settings.shortcut_palette);
        let accel_summon = user_config::to_rune_accelerator(&initial_settings.shortcut_summon);

        fn summon_palette_global(s: &mut PaletteState, tx: &mut Tx) {
            s.query.clear();
            s.query.focused = true;
            s.picked = 0;
            let ov = user_config::load_user_script();
            let mut st = AppSettings::load();
            user_config::apply_overlay(&mut st, &ov);
            s.settings = st;
            s.commands = ov.commands;
            place_palette_centered(&s.me, Some(&s.host), &s.host_rect);
            if let Some(token) = tx.activation_token() {
                s.me.activate(token);
            } else {
                s.me.open();
            }
        }

        let palette_app = palette_app
            .init(move || {
                let mut query = TextEdit::new("");
                query.focused = true;
                PaletteState {
                    query,
                    picked: 0,
                    apps: daemon::fetch_snapshot().apps,
                    commands: commands_for_pal.clone(),
                    settings: settings_for_pal.clone(),
                    host_rect: rect_for_pal.clone(),
                    me: me_for_pal.clone(),
                    host: host_for_pal.clone(),
                }
            })
            .global_shortcut(&accel_palette, summon_palette_global)
            .global_shortcut(&accel_summon, summon_palette_global)
            .on_focus(|_, focused, tx| {
                if !focused {
                    tx.close_window();

                }
            });

        let stream_target: SharedStreamTarget =
            Arc::new((Mutex::new(StreamTarget::default()), Condvar::new()));
        let poll_waker: PollWaker = Arc::new((Mutex::new(0u64), Condvar::new()));

        let pal_for_host = palette_handle.clone();
        let self_for_host = host_handle.clone();
        let sup_for_host = supervisor.clone();
        let rect_for_host = shared_host_rect.clone();
        let pip_for_host = pip_overlay.clone();
        let stream_for_host = stream_target.clone();
        let waker_for_host = poll_waker.clone();
        host_handle.update(move |h, _| {
            h.launcher = Some(pal_for_host);
            h.self_handle = Some(self_for_host);
            h.supervisor = sup_for_host;
            h.window_rect = rect_for_host;
            h.pip_overlay = Some(pip_for_host);
            h.stream_target = Some(stream_for_host);
            h.poll_waker = Some(waker_for_host);
            h.sync_stream_target();
        });

        if !headless {
            let insp_hud = inspect_handle.clone();
            let insp_ring = inspect_ring.clone();
            let insp_displays = displays_snapshot.clone();
            let global_inspector = Arc::new(inspector::GlobalInspector::start(move |ev| match ev {
                inspector::InspectEvent::Hover { frame, label: _ } => {
                    if let Some((fx, fy, fw, fh)) = frame {
                        if fw >= 4.0 && fh >= 4.0 {
                            insp_ring.set_display(DisplayTarget::Primary);
                            insp_ring.set_placement(Some(OverlayPlacement::Rect {
                                x: fx - 2.0,
                                y: fy - 2.0,
                                width: fw + 4.0,
                                height: fh + 4.0,
                            }));
                            insp_ring.update(|r, _| r.visible = true);
                            insp_ring.show();
                        }
                    }
                }
                inspector::InspectEvent::Clear => {
                    insp_ring.update(|r, _| r.visible = false);
                    insp_ring.hide();
                }
                inspector::InspectEvent::Select(target) => {
                    let (hx, hy, hw, hh) = clamp_hud_rect(&target, &insp_displays);
                    if let Some((fx, fy, fw, fh)) = target.frame {
                        if fw >= 4.0 && fh >= 4.0 {
                            insp_ring.set_display(DisplayTarget::Primary);
                            insp_ring.set_placement(Some(OverlayPlacement::Rect {
                                x: fx - 2.0,
                                y: fy - 2.0,
                                width: fw + 4.0,
                                height: fh + 4.0,
                            }));
                            insp_ring.update(|r, _| r.visible = true);
                            insp_ring.show();
                        }
                    }
                    insp_hud.place(
                        DisplayTarget::Primary,
                        OverlayPlacement::Rect {
                            x: hx,
                            y: hy,
                            width: hw,
                            height: hh,
                        },
                    );
                    insp_hud.update(move |st, _| {
                        st.target = target;
                        st.prompt.clear();
                        st.prompt.focused = true;
                        st.sending = false;
                        st.last_error = None;
                    });
                    insp_hud.open();
                }
            }));

            // Best-effort background Tailscale peer discovery (never blocks UI startup)
            let disc_host = host_handle.clone();
            std::thread::spawn(move || {
                let peers = hosts::discover_tailscale_peers();
                if !peers.is_empty() {
                    disc_host.update(move |h, _| {
                        h.merge_discovered_hosts(peers);
                    });
                }
            });

            // Background update check on launch (uses 6h cache, never blocks UI)
            let upd_host = host_handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                let phase = updater::check_for_update(false);
                if let updater::UpdatePhase::Available(ref ver) = phase {
                    updater::send_desktop_notification(
                        "World update available",
                        &format!("v{ver} is ready. Open World and click Restart to update."),
                    );
                }
                upd_host.update(move |h, _| {
                    if matches!(h.update_phase, updater::UpdatePhase::Idle) {
                        h.update_phase = phase;
                    }
                });
            });

            loops::spawn_frame_streamer(
                stream_target.clone(),
                host_handle.clone(),
                pip_overlay.clone(),
            );
            loops::spawn_snapshot_poller(
                host_handle.clone(),
                palette_handle.clone(),
                approval_overlay.clone(),
                pip_overlay.clone(),
                tray_slot.clone(),
                global_inspector.clone(),
                stream_target.clone(),
                poll_waker.clone(),
            );

            // No menu bar / status item on macOS (cleaner Dock-only desktop experience).
            #[cfg(not(target_os = "macos"))]
            {
                use rune::{TrayEvent, TraySpec};
                let tray_host = host_handle.clone();
                let tray_pal = palette_handle.clone();
                let tray_sup = supervisor.clone();
                let tray_insp = global_inspector.clone();
                let tray_slot_cb = tray_slot.clone();
                let spec = TraySpec::new("dev.world.app", "World", tray_icon())
                    .tooltip("World")
                    .menu(build_tray_menu(&[], true));
                match Tray::new(spec, move |event| match event {
                    TrayEvent::Activate { token } => {
                        if let Some(token) = token {
                            tray_host.activate(token);
                        } else {
                            tray_host.open();
                        }
                    }
                    TrayEvent::Menu(id) => match id.as_str() {
                        "open" => tray_host.open(),
                        "palette" => tray_pal.open(),
                        "toggle_inspector" => {
                            let on = tray_insp.toggle();
                            if let Ok(guard) = tray_slot_cb.lock() {
                                if let Some(tray) = guard.as_ref() {
                                    let apps = daemon::fetch_snapshot().apps;
                                    tray.set_menu(build_tray_menu(&apps, on));
                                }
                            }
                        }
                        "restart" => {
                            if let Some(sup) = &tray_sup {
                                let sup = sup.clone();
                                let ts = AppSettings::load().tailscale_enabled;
                                let pw = poll_waker.clone();
                                std::thread::spawn(move || {
                                    sup.restart(ts);
                                    wake_poll(&Some(pw));
                                });
                            }
                        }
                        "quit" => tray_host.quit(),
                        other if other.starts_with("app:") => {
                            let app_id = other.trim_start_matches("app:").to_string();
                            tray_host.update(move |h, _| h.open_app(&app_id));
                            tray_host.open();
                        }
                        _ => {}
                    },
                    _ => {}
                }) {
                    Ok(tray) => {
                        if let Ok(mut guard) = tray_slot.lock() {
                            *guard = Some(tray);
                        }
                    }
                    Err(e) => eprintln!("world-app: tray unavailable: {e}"),
                }
            }
        }

        let palette_options = if cfg!(target_os = "macos") {
            WindowOptions::launcher_panel()
                .min_size((460.0, 48.0))
                .macos(|m| m.corner_radius(rad::FRAME))
        } else {
            WindowOptions::default()
                .visible(false)
                .borderless(true)
                .transparent(true)
                .resizable(false)
                .min_size((460.0, 48.0))
        };

        let inspect_options = if cfg!(target_os = "macos") {
            WindowOptions::launcher_panel().macos(|m| m.corner_radius(rad::FRAME))
        } else {
            WindowOptions::default()
                .visible(false)
                .borderless(true)
                .transparent(true)
                .resizable(false)
                .min_size((320.0, 48.0))
        };

        let windows: Vec<rune::AnyWindowSpec> = vec![
            WindowSpec::from_app("world", host_app)
                .options(WindowOptions::default().min_size((840.0, 560.0)))
                .into(),
            WindowSpec::from_app("palette", palette_app)
                .options(palette_options)
                .into(),
            WindowSpec::from_app("inspector", inspect_app)
                .options(inspect_options)
                .into(),
        ];
        windows
    });
}
