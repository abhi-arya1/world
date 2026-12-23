//! Calm, high-craft Home Quickstart & Status surface for World.app.
//! Replaces freeform agent chat with live environment readiness, 1-click skill copy,
//! and quick-jump tiles for Displays, Spaces, and Inspect / Hosts.

use std::io::Write;
use std::process::{Command, Stdio};

use rune::{Color, El, Tx, col, el, row, text};

use crate::bridge::open_url_detached;
use crate::design::{
    Palette, orbital_mark, primary_button, quiet_button, rad, shortcut_badge, ty, ui_icon,
};
use crate::settings_view::SettingsSection;
use crate::{DaemonTransition, HostState, icons};

const SKILL_COPY_CMD: &str = "curl -fsSL https://world.abhia.dev/SKILL.md";
const DOCS_URL: &str = "https://world.abhia.dev/docs";

fn copy_to_clipboard(content: &str) -> bool {
    let candidates: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else {
        &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ]
    };

    for (bin, args) in candidates {
        if let Ok(mut child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(content.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

fn status_pill(p: Palette, dot_color: Color, label: String) -> El {
    row()
        .h(24.0)
        .px(9.0)
        .gap(6.0)
        .center_y()
        .radius(rad::PILL)
        .fill(p.surface)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(el().w(7.0).h(7.0).radius(rad::PILL).fill(dot_color))
        .child(text(label).font(ty::LABEL).color(p.ink_secondary))
}

fn checklist_row(
    p: Palette,
    key: &'static str,
    dot_or_icon: El,
    title: &'static str,
    detail: String,
    trailing: El,
) -> El {
    row()
        .key(key)
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .child(dot_or_icon)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(ty::CONTROL).color(p.ink))
                .child(text(detail).font(ty::LABEL).color(p.ink_tertiary).wrap()),
        )
        .child(trailing)
}

fn quick_tile(
    p: Palette,
    key: &'static str,
    label: &'static str,
    ic: &'static rune::Icon,
    subtitle: String,
    badge: Option<El>,
    on_press: impl Fn(&mut HostState, &mut Tx) + 'static,
) -> El {
    let mut top = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(ui_icon(ic, p.ink_secondary))
        .child(el().grow(1.0));
    if let Some(b) = badge {
        top = top.child(b);
    }

    col()
        .key(key)
        .role("button")
        .label(label)
        .grow(1.0)
        .min_w(0.0)
        .px(14.0)
        .py(14.0)
        .gap(10.0)
        .radius(rad::CARD)
        .continuous_corners()
        .fill(p.surface)
        .hover(p.hover)
        .press(p.press)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .on_press(on_press)
        .child(top)
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(text(label).font(ty::CONTROL).color(p.ink))
                .child(text(subtitle).font(ty::LABEL).color(p.ink_tertiary)),
        )
}

pub(crate) fn home_view(s: &HostState, p: Palette) -> El {
    let active_host = s.active_host();
    let host_title = if !s.snap.hostname.is_empty() && active_host.is_local {
        s.snap.hostname.clone()
    } else {
        active_host.name.clone()
    };

    let (status_dot, status_label) = match &s.daemon_transition {
        Some((DaemonTransition::Starting, _)) => (p.pending, "Starting…".to_string()),
        Some((DaemonTransition::Stopping, _)) => (p.pending, "Stopping…".to_string()),
        Some((DaemonTransition::Restarting { .. }, _)) => (p.pending, "Restarting…".to_string()),
        Some((DaemonTransition::SwitchingTailscale { .. }, _)) => {
            (p.pending, "Switching Tailscale…".to_string())
        }
        None if s.snap.online => {
            let ver = if s.snap.version.is_empty() {
                "Online".to_string()
            } else {
                format!("Online · v{}", s.snap.version)
            };
            (p.live, ver)
        }
        None => (p.ink_tertiary, "Offline".to_string()),
    };

    let tailscale_addr = s
        .snap
        .tailscale_dns
        .clone()
        .or_else(|| s.snap.tailscale_ip.clone());

    let mut pills = row()
        .gap(8.0)
        .center_y()
        .child(status_pill(p, status_dot, status_label));

    if let Some(addr) = tailscale_addr {
        pills = pills.child(
            row()
                .h(24.0)
                .px(9.0)
                .gap(5.0)
                .center_y()
                .radius(rad::PILL)
                .fill(p.surface)
                .border_gradient(0.5, p.rim_top, p.rim_bottom)
                .child(ui_icon(&icons::TAILSCALE, p.ink_secondary))
                .child(text(addr).font(ty::MONO).color(p.ink_secondary)),
        );
    }

    let header = col()
        .key("home-header")
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(orbital_mark(30.0, p.dark))
                .child(text(host_title).font(ty::DISPLAY).color(p.ink)),
        )
        .child(pills);

    // Readiness Card
    let daemon_detail = if s.snap.online {
        if s.snap.version.is_empty() {
            "Daemon running and ready for agents".to_string()
        } else {
            format!("Running v{} on {}", s.snap.version, active_host.name)
        }
    } else if s.daemon_transition.is_some() {
        "Updating daemon state…".to_string()
    } else if active_host.is_local {
        "Local daemon is stopped".to_string()
    } else {
        format!("Cannot reach {}", active_host.base_url)
    };

    let daemon_trailing = if s.snap.online {
        row()
            .gap(5.0)
            .center_y()
            .child(ui_icon(&icons::CHECK, p.live))
            .child(text("Running").font(ty::LABEL).color(p.ink_secondary))
    } else if active_host.is_local && s.daemon_transition.is_none() {
        primary_button(p, "home-start-daemon", "Start", |s: &mut HostState, _| {
            if s.daemon_transition.is_some() {
                return;
            }
            let ts = s.settings.tailscale_enabled;
            if let Some(sup) = s.supervisor.clone() {
                s.daemon_transition = Some((DaemonTransition::Starting, std::time::Instant::now()));
                crate::wake_poll(&s.poll_waker);
                std::thread::spawn(move || sup.start(ts));
            }
        })
    } else {
        text(if s.daemon_transition.is_some() {
            "Working…"
        } else {
            "Offline"
        })
        .font(ty::LABEL)
        .color(p.ink_tertiary)
    };

    let mut readiness = col().w_full().child(checklist_row(
        p,
        "home-check-daemon",
        el().w(8.0)
            .h(8.0)
            .radius(rad::PILL)
            .fill(if s.snap.online { p.live } else { status_dot }),
        "World Daemon",
        daemon_detail,
        daemon_trailing,
    ));

    // Permissions row on local macOS
    #[cfg(target_os = "macos")]
    if active_host.is_local {
        let perms_ok = s.perms.all_granted();
        let perm_detail = if perms_ok {
            "Screen & Accessibility ready".to_string()
        } else {
            let mut missing = Vec::new();
            if !s.perms.accessibility {
                missing.push("Accessibility");
            }
            if !s.perms.screen_recording {
                missing.push("Screen Recording");
            }
            format!("Missing: {}", missing.join(" & "))
        };
        let perm_trailing = if perms_ok {
            row()
                .gap(5.0)
                .center_y()
                .child(ui_icon(&icons::CHECK, p.live))
                .child(text("Ready").font(ty::LABEL).color(p.ink_secondary))
        } else {
            quiet_button(
                p,
                "home-open-perms",
                "Open Settings",
                |s: &mut HostState, _| {
                    s.show_settings = true;
                    s.show_displays = false;
                    s.settings_section = SettingsSection::Server;
                    s.sync_stream_target();
                },
            )
        };
        readiness = readiness
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(checklist_row(
                p,
                "home-check-perms",
                ui_icon(
                    if perms_ok {
                        &icons::CHECK
                    } else {
                        &icons::POINTER
                    },
                    if perms_ok { p.live } else { p.pending },
                ),
                "Permissions",
                perm_detail,
                perm_trailing,
            ));
    }

    // Connect an Agent row
    let mcp_note = if s.settings.mcp_http_enabled {
        "MCP over Tailscale enabled · world skill · world displays create".to_string()
    } else {
        "world skill · world doctor · world displays create".to_string()
    };
    let agent_actions = row()
        .gap(8.0)
        .center_y()
        .child(quiet_button(
            p,
            "home-copy-skill",
            "Copy Skill",
            |s: &mut HostState, _| {
                if copy_to_clipboard(SKILL_COPY_CMD) {
                    s.status_note = Some("Copied skill command".to_string());
                } else {
                    s.status_note = Some(format!("Skill URL: {SKILL_COPY_CMD}"));
                }
            },
        ))
        .child(quiet_button(
            p,
            "home-open-docs",
            "Docs",
            |_: &mut HostState, _| open_url_detached(DOCS_URL),
        ));

    readiness = readiness
        .child(el().w_full().h(0.5).fill(p.hairline))
        .child(checklist_row(
            p,
            "home-check-agent",
            ui_icon(&icons::SPARKLES, p.accent),
            "Connect an Agent",
            mcp_note,
            agent_actions,
        ));

    let readiness_card = el()
        .key("home-readiness-card")
        .w_full()
        .radius(rad::CARD)
        .continuous_corners()
        .fill(p.surface)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(readiness);

    // Quick Jump tiles row
    let disp_count = s.snap.displays.len();
    let spaces_count = s.snap.apps.len();
    let hosts_count = s.hosts.len();
    let first_space_id = s.snap.apps.first().map(|a| a.id.clone());

    let tiles = row()
        .key("home-quick-tiles")
        .w_full()
        .gap(10.0)
        .child(quick_tile(
            p,
            "home-tile-displays",
            "Displays",
            &icons::SCREEN,
            format!("{disp_count} active"),
            None,
            |s: &mut HostState, _| {
                s.active_app = None;
                s.show_settings = false;
                s.show_displays = true;
                s.script = None;
                s.script_dir = None;
                if s.selected_display.is_none() {
                    s.selected_display = s.snap.displays.first().map(|d| d.id.clone());
                }
                s.sync_stream_target();
                s.wake_poller();
            },
        ))
        .child(quick_tile(
            p,
            "home-tile-spaces",
            "Spaces",
            &icons::SPACE,
            if spaces_count == 1 {
                "1 space".to_string()
            } else {
                format!("{spaces_count} spaces")
            },
            None,
            move |s: &mut HostState, _| {
                if let Some(id) = first_space_id.as_deref() {
                    s.open_app(id);
                } else {
                    s.show_settings = true;
                    s.show_displays = false;
                    s.settings_section = SettingsSection::Server;
                    s.sync_stream_target();
                }
            },
        ))
        .child(quick_tile(
            p,
            "home-tile-inspect",
            "Inspect",
            &icons::INSPECT,
            if hosts_count == 1 {
                "1 host".to_string()
            } else {
                format!("{hosts_count} hosts")
            },
            Some(shortcut_badge(
                p,
                &[&icons::OPTION, &icons::SHIFT],
                Some("Click"),
            )),
            |s: &mut HostState, _| {
                s.show_settings = true;
                s.show_displays = false;
                s.settings_section = SettingsSection::Server;
                s.sync_stream_target();
            },
        ));

    // Footer shortcut hints + optional status note
    let mut footer = col().key("home-footer").w_full().gap(6.0).child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(shortcut_badge(p, &[&icons::COMMAND], Some("K")))
                    .child(text("Jump").font(ty::LABEL).color(p.ink_tertiary)),
            )
            .child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(shortcut_badge(
                        p,
                        &[&icons::OPTION, &icons::SHIFT],
                        Some("Click"),
                    ))
                    .child(text("Inspect").font(ty::LABEL).color(p.ink_tertiary)),
            )
            .child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(shortcut_badge(p, &[&icons::COMMAND], Some(",")))
                    .child(text("Settings").font(ty::LABEL).color(p.ink_tertiary)),
            )
            .child(el().grow(1.0)),
    );

    if let Some(note) = &s.status_note {
        footer = footer.child(text(note.clone()).font(ty::LABEL).color(p.ink_secondary));
    }

    col()
        .key("home-column")
        .w(560.0)
        .max_w(560.0)
        .gap(18.0)
        .child(header)
        .child(readiness_card)
        .child(tiles)
        .child(footer)
}
