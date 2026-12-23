use rune::{El, col, el, icon, row, text};
#[cfg(target_os = "macos")]
use rune::{Icon, Tx};

use super::section_card;
use crate::design::{Palette, primary_button, quiet_button, rad, ty};
#[cfg(target_os = "macos")]
use crate::design::ui_icon;
use crate::icons;
#[cfg(target_os = "macos")]
use crate::inspector;
use crate::HostState;

pub(super) fn server_pane(s: &HostState, p: Palette) -> El {
    let active_host = s.active_host();
    if !active_host.is_local {
        return crate::hosts_view::remote_server_pane(s, &active_host, p);
    }
    let online = s.snap.online;
    let transition = s.daemon_transition.map(|(k, _)| k);
    let ver = if s.snap.version.is_empty() {
        env!("CARGO_PKG_VERSION").to_string()
    } else {
        s.snap.version.clone()
    };
    let ts_connected = s.snap.tailscale_ip.is_some() || s.snap.tailscale_url.is_some();
    let ts_needs_auth = s.snap.tailscale_auth_url.is_some() && !ts_connected;
    let ts_enabled = s.settings.tailscale_enabled;
    let is_switching_ts = matches!(
        transition,
        Some(crate::DaemonTransition::SwitchingTailscale { .. })
    );
    let ts_connecting = ts_enabled
        && !ts_connected
        && !ts_needs_auth
        && (s.snap.tailscale_mode.is_some()
            || is_switching_ts
            || matches!(transition, Some(crate::DaemonTransition::Starting)));
    let auth_url = s.snap.tailscale_auth_url.clone();
    let has_node_info = s.snap.tailscale_url.is_some()
        || s.snap.tailscale_dns.is_some()
        || s.snap.tailscale_ip.is_some();

    let (server_dot, server_status_text, server_btn_label) = match transition {
        Some(crate::DaemonTransition::Starting) => {
            (p.pending, "Starting World Server…".to_string(), "Starting…")
        }
        Some(crate::DaemonTransition::Stopping) => {
            (p.pending, "Stopping World Server…".to_string(), "Stopping…")
        }
        Some(crate::DaemonTransition::Restarting { .. }) => {
            (p.pending, "Restarting World Server…".to_string(), "Restarting…")
        }
        _ if online => {
            if let Some(ref target) = s.server_restart_target {
                (
                    p.pending,
                    format!(
                        "Running v{ver} · v{target} installed — restart server to apply update"
                    ),
                    "Stop",
                )
            } else {
                (
                    p.live,
                    format!("Running · v{ver} · {}", s.snap.hostname),
                    "Stop",
                )
            }
        }
        _ => (p.danger, "Stopped".to_string(), "Start"),
    };

    let ts_title = if !ts_enabled {
        "Tailscale is off"
    } else if ts_connected {
        "Connected on Tailscale"
    } else if ts_needs_auth {
        "Sign in to Tailscale"
    } else if ts_connecting {
        "Connecting to Tailscale…"
    } else if online {
        "Tailscale not connected"
    } else {
        "Tailscale standby"
    };

    // Plain-language summary of what Tailscale does; node details live in the expandable Info section.
    let ts_detail = if !ts_enabled {
        "This computer only. Turn on to connect from your phone or other computers over Tailscale."
    } else if ts_needs_auth {
        "Sign in once to connect this computer to your Tailscale network."
    } else {
        "Connect to this computer from your phone or other computers over Tailscale."
    };

    let mut ts_actions = row().gap(8.0).center_y();
    if has_node_info {
        ts_actions = ts_actions.child(quiet_button(
            p,
            "ts-info-btn",
            if s.tailscale_info_open { "Hide Info" } else { "Info" },
            |s: &mut HostState, _| {
                s.tailscale_info_open = !s.tailscale_info_open;
            },
        ));
    }
    ts_actions = ts_actions.child(quiet_button(
        p,
        "ts-toggle-btn",
        if is_switching_ts {
            "Applying…"
        } else if ts_enabled {
            "Turn Off"
        } else {
            "Turn On"
        },
        |s: &mut HostState, _| {
            if s.daemon_transition.is_some() {
                return;
            }
            let was_online = s.snap.online;
            let old_pid = s.snap.pid;
            s.settings.tailscale_enabled = !s.settings.tailscale_enabled;
            s.settings.save();
            let ts = s.settings.tailscale_enabled;
            if !was_online {
                // Server is stopped: persist the preference without starting the server.
                return;
            }
            s.daemon_transition = Some((
                crate::DaemonTransition::SwitchingTailscale {
                    old_pid,
                    target_enabled: ts,
                },
                std::time::Instant::now(),
            ));
            if let Some(sup) = s.supervisor.clone() {
                std::thread::spawn(move || sup.restart_if_running(ts));
            }
        },
    ));
    if let Some(url) = auth_url {
        ts_actions = ts_actions.child(primary_button(
            p,
            "ts-signin-btn",
            "Sign In",
            move |_: &mut HostState, _| crate::open_url_detached(&url),
        ));
    }

    let ts_icon_color = if ts_connected {
        p.live
    } else if ts_connecting {
        p.pending
    } else {
        p.ink
    };
    let ts_badge_fill = if ts_connected {
        p.live.alpha(0.14)
    } else if ts_connecting {
        p.pending.alpha(0.14)
    } else {
        p.bg_deep
    };
    let ts_badge_border = if ts_connected {
        p.live.alpha(0.35)
    } else if ts_connecting {
        p.pending.alpha(0.35)
    } else {
        p.hairline_strong
    };

    let mut ts_card_body = col().w_full().child(
        row()
            .w_full()
            .px(16.0)
            .py(14.0)
            .gap(12.0)
            .center_y()
            .child(
                el().w(44.0)
                    .h(44.0)
                    .radius(12.0)
                    .continuous_corners()
                    .fill(ts_badge_fill)
                    .border(0.75, ts_badge_border)
                    .center()
                    .child(icon(&icons::TAILSCALE, 24.0).color(ts_icon_color)),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(ts_title).font(ty::CONTROL).color(p.ink))
                    .child(
                        text(ts_detail)
                            .font(ty::LABEL)
                            .color(p.ink_tertiary)
                            .wrap(),
                    ),
            )
            .child(ts_actions),
    );

    if s.tailscale_info_open && has_node_info {
        let mut info_rows = col()
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(6.0);
        if let Some(url) = &s.snap.tailscale_url {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("URL").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(
                        text(url.clone())
                            .font(ty::MONO)
                            .color(p.ink_secondary)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            );
        }
        if let Some(dns) = &s.snap.tailscale_dns {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("Node").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(
                        text(dns.clone())
                            .font(ty::MONO)
                            .color(p.ink_secondary)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            );
        }
        if let Some(ip) = &s.snap.tailscale_ip {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("Tailnet IP").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(text(ip.clone()).font(ty::MONO).color(p.ink_secondary)),
            );
        }
        if let Some(mode) = &s.snap.tailscale_mode {
            info_rows = info_rows.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text("Mode").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(text(mode.clone()).font(ty::MONO).color(p.ink_secondary)),
            );
        }
        ts_card_body = ts_card_body.child(el().w_full().h(1.0).fill(p.hairline)).child(info_rows);
    }

    if ts_enabled {
        let mcp_enabled = s.settings.mcp_http_enabled;
        let mcp_endpoint = s
            .snap
            .tailscale_url
            .as_deref()
            .map(|u| format!("{}/mcp", u.trim_end_matches('/')))
            .unwrap_or_else(|| "https://world-<device>.tailnet.ts.net/mcp".to_string());
        let mcp_detail = if mcp_enabled {
            format!("Available at {mcp_endpoint} — only your Tailscale account can connect.")
        } else {
            "Let remote agents connect to this computer over Tailscale at /mcp.".to_string()
        };

        ts_card_body = ts_card_body
            .child(el().w_full().h(1.0).fill(p.hairline))
            .child(
                row()
                    .w_full()
                    .px(16.0)
                    .py(12.0)
                    .gap(12.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text("Remote Agent Access (/mcp)").font(ty::CONTROL).color(p.ink))
                            .child(
                                text(mcp_detail)
                                    .font(ty::LABEL)
                                    .color(p.ink_tertiary)
                                    .wrap(),
                            ),
                    )
                    .child(quiet_button(
                        p,
                        "mcp-http-toggle-btn",
                        if mcp_enabled { "Turn Off" } else { "Turn On" },
                        |s: &mut HostState, _| {
                            s.settings.mcp_http_enabled = !s.settings.mcp_http_enabled;
                            s.settings.save();
                        },
                    )),
            );
    }

    #[allow(unused_mut)]
    let mut pane = col()
        .key("settings-server-pane")
        .w_full()
        .gap(20.0)
        .child(section_card(
            p,
            "server-status-card",
            row()
                .w_full()
                .px(16.0)
                .py(14.0)
                .gap(12.0)
                .child(
                    col()
                        .pt(5.0)
                        .child(
                            el().w(9.0)
                                .h(9.0)
                                .radius(rad::PILL)
                                .fill(server_dot),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text("World Server").font(ty::TITLE).color(p.ink))
                        .child(
                            text(server_status_text)
                                .font(ty::LABEL)
                                .color(p.ink_tertiary)
                                .wrap(),
                        ),
                )
                .child({
                    let mut btns = row().gap(8.0).center_y();
                    if online && s.server_restart_target.is_some() {
                        btns = btns.child(primary_button(
                            p,
                            "server-restart-update-btn",
                            "Restart Server",
                            |s: &mut HostState, _| {
                                if s.daemon_transition.is_some() {
                                    return;
                                }
                                let ts = s.settings.tailscale_enabled;
                                let old_pid = s.snap.pid;
                                if let Some(sup) = s.supervisor.clone() {
                                    s.daemon_transition = Some((
                                        crate::DaemonTransition::Restarting { old_pid },
                                        std::time::Instant::now(),
                                    ));
                                    crate::wake_poll(&s.poll_waker);
                                    std::thread::spawn(move || sup.restart(ts));
                                }
                            },
                        ));
                    }
                    btns.child(quiet_button(
                            p,
                            "server-toggle-btn",
                            server_btn_label,
                            |s: &mut HostState, _| {
                                if s.daemon_transition.is_some() {
                                    return;
                                }
                                let is_online = s.snap.online;
                                let ts = s.settings.tailscale_enabled;
                                if let Some(sup) = s.supervisor.clone() {
                                    if is_online {
                                        s.daemon_transition = Some((
                                            crate::DaemonTransition::Stopping,
                                            std::time::Instant::now(),
                                        ));
                                        std::thread::spawn(move || sup.stop());
                                    } else {
                                        s.daemon_transition = Some((
                                            crate::DaemonTransition::Starting,
                                            std::time::Instant::now(),
                                        ));
                                        std::thread::spawn(move || sup.start(ts));
                                    }
                                }
                            },
                        ))
                }),
        ))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Tailscale").font(ty::TITLE).color(p.ink))
                .child(section_card(p, "tailscale-card", ts_card_body)),
        );
    #[cfg(target_os = "macos")]
    {
        pane = pane.child(permissions_card(s, p));
    }
    pane
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Privacy").font(ty::TITLE).color(p.ink))
                .child(section_card(
                    p,
                    "telemetry-card",
                    row()
                        .w_full()
                        .px(16.0)
                        .py(12.0)
                        .gap(12.0)
                        .center_y()
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(text("Usage Stats").font(ty::CONTROL).color(p.ink))
                                .child(
                                    text("Sends anonymous usage counts so we know what's working. Read the docs to see everything collected.")
                                        .font(ty::LABEL)
                                        .color(p.ink_tertiary)
                                        .wrap(),
                                ),
                        )
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(quiet_button(
                                    p,
                                    "telemetry-docs-btn",
                                    "Docs",
                                    |_: &mut HostState, _| {
                                        crate::open_url_detached("https://world.abhia.dev/docs/telemetry/");
                                    },
                                ))
                                .child(quiet_button(
                                    p,
                                    "telemetry-toggle-btn",
                                    if s.settings.telemetry_enabled { "Turn Off" } else { "Turn On" },
                                    |s: &mut HostState, _| {
                                        s.settings.telemetry_enabled = !s.settings.telemetry_enabled;
                                        s.settings.save();
                                    },
                                )),
                        ),
                )),
        )
        .child(crate::hosts_view::remote_hosts_card(s, p))
        .child(updates_card(s, p))
}

#[cfg(target_os = "macos")]
fn permissions_card(s: &HostState, p: Palette) -> El {
    let ax_ok = s.perms.accessibility;
    let sr_ok = s.perms.screen_recording;

    let perm_row = |key: &'static str,
                    allow_key: &'static str,
                    ic: &'static Icon,
                    title: &'static str,
                    desc: &'static str,
                    granted: bool,
                    on_allow: fn(&mut HostState, &mut Tx)| {
        let control = if granted {
            row()
                .key(format!("{key}-granted"))
                .h(28.0)
                .px(6.0)
                .gap(5.0)
                .center_y()
                .child(ui_icon(&icons::CHECK, p.live))
                .child(text("Allowed").font(ty::CONTROL).color(p.ink_secondary))
        } else {
            primary_button(p, allow_key, "Allow", on_allow)
        };

        row()
            .key(key)
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(12.0)
            .center_y()
            .child(ui_icon(ic, if granted { p.ink_secondary } else { p.pending }))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(title).font(ty::CONTROL).color(p.ink))
                    .child(text(desc).font(ty::LABEL).color(p.ink_tertiary).wrap()),
            )
            .child(control)
    };

    let mut header = row().w_full().center_y().justify_between().child(
        text("Permissions").font(ty::TITLE).color(p.ink),
    );
    if !ax_ok || !sr_ok {
        header = header.child(
            row()
                .gap(6.0)
                .center_y()
                .child(el().w(7.0).h(7.0).radius(rad::PILL).fill(p.pending))
                .child(
                    text("Action needed")
                        .font(ty::LABEL)
                        .color(p.pending),
                ),
        );
    }

    let body = col()
        .w_full()
        .child(perm_row(
            "settings-perm-ax",
            "settings-perm-ax-allow",
            &icons::POINTER,
            "Accessibility",
            "Inspect elements and act across your apps.",
            ax_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::open_accessibility_settings();
                s.perms = inspector::check_permissions();
            },
        ))
        .child(el().w_full().h(1.0).fill(p.hairline))
        .child(perm_row(
            "settings-perm-sr",
            "settings-perm-sr-allow",
            &icons::SCREEN,
            "Screen Recording",
            "See windows and displays when you ask for help.",
            sr_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::request_screen_recording_prompt();
                inspector::open_screen_recording_settings();
                s.perms = inspector::check_permissions();
            },
        ));

    col()
        .w_full()
        .gap(8.0)
        .child(header)
        .child(section_card(p, "permissions-card", body))
}

fn updates_card(s: &HostState, p: Palette) -> El {
    let subtitle = match &s.update_phase {
        crate::updater::UpdatePhase::Idle => {
            format!("Version v{} · checks automatically for new releases", crate::updater::CURRENT_VERSION)
        }
        crate::updater::UpdatePhase::Checking => "Checking for updates…".to_string(),
        crate::updater::UpdatePhase::UpToDate => {
            format!("World v{} is up to date", crate::updater::CURRENT_VERSION)
        }
        crate::updater::UpdatePhase::Available(v) => {
            format!("Version v{v} is ready to install (current: v{})", crate::updater::CURRENT_VERSION)
        }
        crate::updater::UpdatePhase::Installing(v) => {
            format!("Installing v{v} and restarting…")
        }
        crate::updater::UpdatePhase::Failed(err) => format!("Update check failed: {err}"),
    };

    let mut actions = row().gap(8.0).center_y();
    actions = actions.child(quiet_button(
        p,
        "updates-changelog-btn",
        "Changelog",
        |_: &mut HostState, _| {
            crate::bridge::open_url_detached(crate::updater::CHANGELOG_URL);
        },
    ));

    match &s.update_phase {
        crate::updater::UpdatePhase::Available(v) => {
            let target = v.clone();
            actions = actions.child(quiet_button(
                p,
                "updates-action-btn",
                "Restart to update",
                move |s: &mut HostState, _| {
                    let ver = target.clone();
                    s.update_phase = crate::updater::UpdatePhase::Installing(ver.clone());
                    if let Some(handle) = s.self_handle.clone() {
                        std::thread::spawn(move || {
                            if let Err(err) = crate::updater::install_update_and_restart(&ver) {
                                handle.update(move |h, _| {
                                    h.update_phase = crate::updater::UpdatePhase::Failed(err);
                                });
                            }
                        });
                    }
                },
            ));
        }
        crate::updater::UpdatePhase::Checking => {
            actions = actions.child(
                quiet_button(p, "updates-action-btn", "Checking…", |_: &mut HostState, _| {})
                    .opacity(0.6),
            );
        }
        crate::updater::UpdatePhase::Installing(_) => {
            actions = actions.child(
                quiet_button(p, "updates-action-btn", "Updating…", |_: &mut HostState, _| {})
                    .opacity(0.6),
            );
        }
        _ => {
            actions = actions.child(quiet_button(
                p,
                "updates-action-btn",
                "Check now",
                |s: &mut HostState, _| {
                    s.update_phase = crate::updater::UpdatePhase::Checking;
                    if let Some(handle) = s.self_handle.clone() {
                        std::thread::spawn(move || {
                            let phase = crate::updater::check_for_update(true);
                            handle.update(move |h, _| {
                                h.update_phase = phase;
                            });
                        });
                    }
                },
            ));
        }
    }

    col()
        .w_full()
        .gap(8.0)
        .child(text("Updates").font(ty::TITLE).color(p.ink))
        .child(section_card(
            p,
            "updates-card",
            row()
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(format!("World v{}", crate::updater::CURRENT_VERSION))
                                .font(ty::CONTROL)
                                .color(p.ink),
                        )
                        .child(
                            text(subtitle)
                                .font(ty::LABEL)
                                .color(p.ink_tertiary)
                                .wrap(),
                        ),
                )
                .child(actions),
        ))
}

