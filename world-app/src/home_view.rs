//! Calm, high-craft Home Quickstart & Status surface for World.app.
//! Replaces freeform agent chat with live environment readiness, 1-click skill copy,
//! and quick-jump tiles for Displays, Spaces, and Inspect / Hosts.

use std::io::Write;
use std::process::{Command, Stdio};

use rune::{Color, El, Tx, col, el, icon, row, text};

use crate::bridge::open_url_detached;
use crate::design::{
    Palette, orbital_mark, primary_button, quiet_button, rad, ty, ui_icon,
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

fn agent_logo_badge(p: Palette, ic: &'static rune::Icon, color: Color) -> El {
    row()
        .size(22.0, 22.0)
        .center()
        .radius(rad::PILL)
        .fill(p.canvas)
        .border(1.5, p.surface)
        .child(icon(ic, 12.0).color(color))
}

fn agent_logos_cluster(p: Palette) -> El {
    let claude = Color::srgb_u8(0xD9, 0x77, 0x57);
    row()
        .center_y()
        .child(agent_logo_badge(p, &icons::AGENT_CLAUDE, claude))
        .child(agent_logo_badge(p, &icons::AGENT_CODEX, p.ink).ml(-6.0))
        .child(agent_logo_badge(p, &icons::AGENT_CURSOR, p.ink).ml(-6.0))
}

fn checklist_row(
    p: Palette,
    key: &'static str,
    dot_or_icon: El,
    title: &'static str,
    detail: Option<String>,
    trailing: El,
) -> El {
    let mut body = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(title).font(ty::CONTROL).color(p.ink));
    if let Some(d) = detail {
        body = body.child(text(d).font(ty::LABEL).color(p.ink_tertiary).wrap());
    }
    row()
        .key(key)
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .child(dot_or_icon)
        .child(body)
        .child(trailing)
}

fn quick_tile(
    p: Palette,
    key: &'static str,
    label: &'static str,
    ic: &'static rune::Icon,
    subtitle: Option<String>,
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

    let mut body = col()
        .w_full()
        .gap(2.0)
        .child(text(label).font(ty::CONTROL).color(p.ink));
    if let Some(sub) = subtitle {
        body = body.child(text(sub).font(ty::LABEL).color(p.ink_tertiary));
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
        .child(body)
}

pub(crate) fn home_view(s: &HostState, p: Palette) -> El {
    let active_host = s.active_host();
    let host_title = if !s.snap.hostname.is_empty() && active_host.is_local {
        s.snap.hostname.clone()
    } else {
        active_host.name.clone()
    };

    let status_dot = match &s.daemon_transition {
        Some(_) => p.pending,
        None if s.snap.online => p.live,
        None => p.ink_tertiary,
    };

    let header = row()
        .key("home-header")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(orbital_mark(30.0, p.dark))
        .child(text(host_title).font(ty::DISPLAY).color(p.ink));

    // Readiness Card
    let daemon_detail = if s.snap.online {
        if s.snap.version.is_empty() {
            "Server running and ready for agents".to_string()
        } else {
            format!("Running v{} on {}", s.snap.version, active_host.name)
        }
    } else if s.daemon_transition.is_some() {
        "Updating server state…".to_string()
    } else if active_host.is_local {
        "Local server is stopped".to_string()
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
        "World Server",
        Some(daemon_detail),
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
                Some(perm_detail),
                perm_trailing,
            ));
    }

    // Connect an Agent row
    let skill_copied = s
        .skill_copied_at
        .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(2));
    let copy_skill_btn = row()
        .key("home-copy-skill")
        .role("button")
        .label(if skill_copied { "Copied" } else { "Copy Skill" })
        .h(28.0)
        .px(11.0)
        .gap(5.0)
        .center()
        .radius(rad::CONTROL)
        .continuous_corners()
        .fill(if skill_copied { p.press } else { Color::TRANSPARENT })
        .hover(p.hover)
        .press(p.press)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .on_press(|s: &mut HostState, _tx: &mut Tx| {
            if copy_to_clipboard(SKILL_COPY_CMD) {
                s.skill_copied_at = Some(std::time::Instant::now());
                if let Some(w) = s.waker.clone() {
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(2050));
                        w();
                    });
                }
            } else {
                s.status_note = Some(format!("Skill URL: {SKILL_COPY_CMD}"));
            }
        });
    let copy_skill_btn = if skill_copied {
        copy_skill_btn
            .child(ui_icon(&icons::CHECK, p.live))
            .child(text("Copied").font(ty::CONTROL).color(p.ink))
    } else {
        copy_skill_btn.child(text("Copy Skill").font(ty::CONTROL).color(p.ink))
    };

    let agent_actions = row()
        .gap(8.0)
        .center_y()
        .child(copy_skill_btn)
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
            agent_logos_cluster(p),
            "Connect an Agent",
            None,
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
            Some(format!("{disp_count} active")),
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
            Some(if spaces_count == 1 {
                "1 space".to_string()
            } else {
                format!("{spaces_count} spaces")
            }),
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
            Some("⌥⇧ Click".to_string()),
            None,
            |s: &mut HostState, _| {
                s.show_settings = true;
                s.show_displays = false;
                s.settings_section = SettingsSection::Server;
                s.sync_stream_target();
            },
        ));

    let mut root = col()
        .key("home-column")
        .w(560.0)
        .max_w(560.0)
        .gap(18.0)
        .child(header)
        .child(readiness_card)
        .child(tiles);

    if let Some(note) = &s.status_note {
        root = root.child(text(note.clone()).font(ty::LABEL).color(p.ink_secondary));
    }

    root
}
