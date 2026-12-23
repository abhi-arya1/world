//! Background loops for the World desktop app:
//! - Condvar-gated ~8 FPS display RGBA frame streamer (zero CPU/HTTP when Displays + PiP are hidden)
//! - Adaptive diff-gated snapshot / permissions / tray poll loop (1s active, 3s idle)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{AppHandle, OverlayHandle, Pixels, Tray};

use crate::daemon::{self, DaemonSnapshot};
use crate::displays_ui::DisplayPipState;
use crate::inspector::{self, GlobalInspector};
use crate::overlays::{ApprovalOverlayState, PaletteState};
use crate::tray::build_tray_menu;
use crate::{DaemonTransition, HostState, PollWaker, SharedStreamTarget};

pub(crate) fn spawn_frame_streamer(
    stream_shared: SharedStreamTarget,
    stream_host: AppHandle<HostState>,
    stream_pip: OverlayHandle<DisplayPipState>,
) {
    // Dedicated ~8 FPS display frame streamer — fully gated on visibility via Condvar
    // so zero HTTP requests and zero CPU occur when Displays and PiP are not visible.
    std::thread::spawn(move || loop {
        let target = {
            let (lock, cv) = &*stream_shared;
            let Ok(guard) = lock.lock() else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            if guard.display_id.is_none() || (!guard.send_to_host && !guard.send_to_pip) {
                let _ = cv.wait_timeout(guard, Duration::from_millis(500));
                continue;
            }
            guard.clone()
        };

        let Some(ref did) = target.display_id else {
            continue;
        };
        let started = std::time::Instant::now();
        if let Some((w, h, rgba)) = daemon::fetch_display_frame_rgba(did) {
            let px = Pixels::from_rgba(w, h, rgba);
            match (target.send_to_host, target.send_to_pip) {
                (true, true) => {
                    let px_pip = px.clone();
                    stream_host.update(move |h, _| {
                        h.display_frame = Some(px);
                    });
                    stream_pip.update(move |pip, _| {
                        pip.frame = Some(px_pip);
                    });
                }
                (true, false) => {
                    stream_host.update(move |h, _| {
                        h.display_frame = Some(px);
                    });
                }
                (false, true) => {
                    stream_pip.update(move |pip, _| {
                        pip.frame = Some(px);
                    });
                }
                (false, false) => {}
            }
        }
        let elapsed = started.elapsed();
        if elapsed < Duration::from_millis(120) {
            let rem = Duration::from_millis(120) - elapsed;
            let (lock, cv) = &*stream_shared;
            if let Ok(guard) = lock.lock() {
                if *guard == target {
                    let _ = cv.wait_timeout(guard, rem);
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_snapshot_poller(
    poll_host: AppHandle<HostState>,
    poll_pal: AppHandle<PaletteState>,
    poll_overlay: OverlayHandle<ApprovalOverlayState>,
    poll_pip: OverlayHandle<DisplayPipState>,
    poll_tray: Arc<Mutex<Option<Tray>>>,
    poll_insp: Arc<GlobalInspector>,
    poll_stream_target: SharedStreamTarget,
    poll_waker_loop: PollWaker,
) {
    let overlay_shown = Arc::new(AtomicBool::new(false));
    let transition_active = Arc::new(AtomicBool::new(true));
    std::thread::spawn(move || {
        let mut last_target: Option<daemon::TargetEndpoint> = None;
        let mut last_snap: Option<DaemonSnapshot> = None;
        let mut last_perms: Option<inspector::PermissionsStatus> = None;
        let mut last_pip_display: Option<Option<daemon::DisplayEntry>> = None;
        let mut last_pal_apps: Option<Vec<daemon::WorldAppEntry>> = None;
        let mut last_approvals: Option<Vec<daemon::ApprovalItem>> = None;
        let mut last_tray_apps: Option<Vec<daemon::WorldAppEntry>> = None;
        let mut last_insp_enabled: Option<bool> = None;
        let mut notified_server_mismatch: Option<(u32, String)> = None;
        let mut last_cli_check = std::time::Instant::now() - Duration::from_secs(60);
        let mut cached_cli_version: Option<String> = None;
        let started_at = std::time::Instant::now();

        loop {
            let wake_seq = poll_waker_loop.0.lock().map(|g| *g).unwrap_or(0);

            let active_target = daemon::active_target();
            let is_local = matches!(active_target, daemon::TargetEndpoint::Local);
            let snap = daemon::fetch_snapshot();
            let perms = inspector::check_permissions();
            let has_approvals = !snap.pending_approvals.is_empty();
            let insp_enabled = poll_insp.is_enabled();
            let transitioning = transition_active.load(Ordering::Relaxed);

            if is_local && last_cli_check.elapsed() >= Duration::from_secs(30) {
                cached_cli_version = crate::updater::installed_cli_version();
                last_cli_check = std::time::Instant::now();
            }
            let restart_target = if is_local && snap.online {
                crate::updater::server_needs_restart(&snap.version, cached_cli_version.as_deref())
            } else {
                None
            };
            if let Some(ref target) = restart_target {
                let key = (snap.pid, target.clone());
                if notified_server_mismatch.as_ref() != Some(&key) {
                    notified_server_mismatch = Some(key);
                    crate::updater::send_desktop_notification(
                        "World Server restart needed",
                        &format!(
                            "Running v{}, but v{} is installed. Click Restart Server in World.",
                            snap.version, target
                        ),
                    );
                }
            } else if !snap.online {
                notified_server_mismatch = None;
            }

            let target_changed = last_target.as_ref() != Some(&active_target);
            let snap_changed = target_changed || last_snap.as_ref() != Some(&snap);
            let perms_changed = last_perms.as_ref() != Some(&perms);

            if snap_changed || perms_changed || transitioning {
                let snap_for_host = snap.clone();
                let trans_flag = transition_active.clone();
                let restart_for_host = restart_target.clone();
                poll_host.update(move |h, _| {
                    if let Some((kind, since)) = h.daemon_transition {
                        let elapsed = since.elapsed().as_secs_f32();
                        let ts_is_on = snap_for_host.tailscale_ip.is_some()
                            || snap_for_host.tailscale_url.is_some()
                            || snap_for_host.tailscale_auth_url.is_some()
                            || snap_for_host.tailscale_mode.is_some();
                        let done = match kind {
                            DaemonTransition::Starting => {
                                snap_for_host.online || elapsed > 15.0
                            }
                            DaemonTransition::Stopping => {
                                !snap_for_host.online || elapsed > 8.0
                            }
                            DaemonTransition::Restarting { old_pid } => {
                                (snap_for_host.online
                                    && (old_pid == 0 || snap_for_host.pid != old_pid))
                                    || elapsed > 15.0
                            }
                            DaemonTransition::SwitchingTailscale {
                                old_pid,
                                target_enabled,
                            } => {
                                let new_daemon = snap_for_host.online
                                    && (old_pid == 0 || snap_for_host.pid != old_pid)
                                    && (ts_is_on == target_enabled);
                                new_daemon || elapsed > 15.0
                            }
                        };
                        if done {
                            h.daemon_transition = None;
                        }
                    }
                    trans_flag.store(h.daemon_transition.is_some(), Ordering::Relaxed);
                    if h.selected_display
                        .as_ref()
                        .is_none_or(|id| !snap_for_host.displays.iter().any(|d| &d.id == id))
                    {
                        h.selected_display =
                            snap_for_host.displays.first().map(|d| d.id.clone());
                    }
                    if snap_for_host.displays.is_empty() {
                        h.display_frame = None;
                    }
                    h.snap = snap_for_host;
                    h.perms = perms;
                    h.server_restart_target = restart_for_host;
                    h.sync_stream_target();
                });
                last_target = Some(active_target.clone());
                last_snap = Some(snap.clone());
                last_perms = Some(perms);
            }

            let active_display = {
                let sel_id = poll_stream_target
                    .0
                    .lock()
                    .ok()
                    .and_then(|g| g.display_id.clone());
                sel_id
                    .as_deref()
                    .and_then(|id| snap.displays.iter().find(|d| d.id == id))
                    .or_else(|| snap.displays.first())
                    .cloned()
            };
            if last_pip_display.as_ref() != Some(&active_display) {
                let pip_disp = active_display.clone();
                poll_pip.update(move |pip, _| {
                    let clear = pip_disp.is_none();
                    pip.display = pip_disp;
                    if clear {
                        pip.frame = None;
                    }
                });
                last_pip_display = Some(active_display);
            }

            if last_pal_apps.as_ref() != Some(&snap.apps) {
                let apps_for_pal = snap.apps.clone();
                poll_pal.update(move |p, _| {
                    p.apps = apps_for_pal;
                });
                last_pal_apps = Some(snap.apps.clone());
            }

            if last_approvals.as_ref() != Some(&snap.pending_approvals) {
                let approvals = snap.pending_approvals.clone();
                poll_overlay.update(move |o, _| {
                    o.items = approvals;
                });
                last_approvals = Some(snap.pending_approvals.clone());
            }

            let was_shown = overlay_shown.swap(has_approvals, Ordering::Relaxed);
            if has_approvals && !was_shown {
                poll_overlay.show();
            } else if !has_approvals && was_shown {
                poll_overlay.hide();
            }

            if last_tray_apps.as_ref() != Some(&snap.apps)
                || last_insp_enabled != Some(insp_enabled)
            {
                if let Ok(guard) = poll_tray.lock() {
                    if let Some(tray) = guard.as_ref() {
                        tray.set_menu(build_tray_menu(&snap.apps, insp_enabled));
                        last_tray_apps = Some(snap.apps.clone());
                        last_insp_enabled = Some(insp_enabled);
                    }
                }
            }

            // Adaptive poll cadence: 1s when active/transitioning/startup-offline, 3s when steady-state idle.
            let startup_offline = !snap.online && started_at.elapsed() < Duration::from_secs(20);
            let fast_poll = transitioning
                || transition_active.load(Ordering::Relaxed)
                || !snap.displays.is_empty()
                || has_approvals
                || startup_offline;
            let interval = if fast_poll {
                Duration::from_secs(1)
            } else {
                Duration::from_secs(3)
            };

            let (lock, cv) = &*poll_waker_loop;
            if let Ok(guard) = lock.lock() {
                if *guard == wake_seq {
                    let _ = cv.wait_timeout(guard, interval);
                }
            }
        }
    });
}
