//! Compact, zero-fluff Multi-Host Switcher & Remote Host Settings UI.
//! Keeps host_view.rs and settings_view/server_pane.rs well under the 800-LOC cap.

use rune::{El, PopupItem, PopupMenu, Tx, col, el, icon, row, text, text_input};

use crate::design::{Palette, primary_button, quiet_button, rad, ty, ui_icon};
use crate::hosts::{HostEntry, HostSource, LOCAL_HOST_ID};
use crate::icons;
use crate::settings_view::SettingsSection;
use crate::HostState;

const ADD_HOST_MENU_ID: &str = "__world_add_host__";

/// Compact host selector pill for the top of the sidebar rail.
/// Opens a native floating PopupMenu so the sidebar never shifts and long hostnames never collide.
pub(crate) fn sidebar_host_switcher(s: &HostState, p: Palette) -> El {
    let active = s.active_host();
    let dot_color = if s.snap.online { p.live } else { p.danger };
    let label = active.name.clone();

    row()
        .key("sidebar-host-pill")
        .role("button")
        .label(format!("Host: {label}"))
        .w_full()
        .h(30.0)
        .mb(8.0)
        .px(10.0)
        .gap(7.0)
        .center_y()
        .radius(rad::ROW)
        .continuous_corners()
        .fill(p.surface)
        .hover(p.hover)
        .press(p.press)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .on_press(|s: &mut HostState, tx: &mut Tx| {
            let mut menu = PopupMenu::new().selected(s.selected_host_id.clone());
            for host in &s.hosts {
                let checked = host.id == s.selected_host_id;
                let badge = if host.is_local {
                    "Local"
                } else {
                    host.source.label()
                };
                menu = menu.item(
                    PopupItem::new(host.id.clone(), host.name.clone())
                        .checked(checked)
                        .badge(badge),
                );
            }
            menu = menu
                .separator()
                .item(PopupItem::new(ADD_HOST_MENU_ID, "Add Host…"));

            tx.popup_menu(menu, "sidebar-host-pill", |s: &mut HostState, picked, _| {
                let Some(id) = picked else { return };
                if id == ADD_HOST_MENU_ID {
                    s.show_settings = true;
                    s.show_displays = false;
                    s.settings_section = SettingsSection::Server;
                    s.add_host_input.focused = true;
                    s.sync_stream_target();
                } else {
                    s.select_host(id);
                }
            });
        })
        .child(el().size(6.0, 6.0).radius(3.0).fill(dot_color))
        .child(
            text(label)
                .font(ty::CONTROL)
                .color(p.ink)
                .grow(1.0)
                .min_w(0.0)
                .truncate_fade(),
        )
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(p.ink_tertiary))
}

/// Settings -> Server view when a Remote host is currently selected.
pub(crate) fn remote_server_pane(s: &HostState, host: &HostEntry, p: Palette) -> El {
    let online = s.snap.online;
    let ver = if s.snap.version.is_empty() {
        "—".to_string()
    } else {
        format!("v{}", s.snap.version)
    };
    let status_text = if online {
        let hname = if s.snap.hostname.is_empty() {
            host.name.as_str()
        } else {
            s.snap.hostname.as_str()
        };
        format!("Connected · {ver} · {hname}")
    } else {
        "Unreachable — check Tailscale or remote World server".to_string()
    };
    let dot = if online { p.live } else { p.danger };

    let mut actions = row().gap(8.0).center_y().child(quiet_button(
        p,
        "remote-switch-local-btn",
        "Switch to Local",
        |s: &mut HostState, _| {
            s.select_host(LOCAL_HOST_ID);
        },
    ));
    if host.source == HostSource::Saved {
        let rm_id = host.id.clone();
        actions = actions.child(quiet_button(
            p,
            "remote-remove-host-btn",
            "Remove",
            move |s: &mut HostState, _| {
                s.remove_saved_host(&rm_id);
            },
        ));
    }

    let remote_card = card_shell(
        p,
        "remote-host-card",
        col()
            .w_full()
            .child(
                row()
                    .w_full()
                    .px(16.0)
                    .py(14.0)
                    .gap(12.0)
                    .center_y()
                    .child(ui_icon(&icons::SERVER, if online { p.live } else { p.danger }))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                row()
                                    .gap(8.0)
                                    .center_y()
                                    .child(text(host.name.clone()).font(ty::CONTROL).color(p.ink))
                                    .child(
                                        text(host.source.label())
                                            .font(ty::MONO)
                                            .color(p.ink_tertiary),
                                    ),
                            )
                            .child(
                                row()
                                    .gap(6.0)
                                    .center_y()
                                    .child(el().size(6.0, 6.0).radius(3.0).fill(dot))
                                    .child(text(status_text).font(ty::LABEL).color(p.ink_tertiary)),
                            ),
                    )
                    .child(actions),
            )
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(
                row()
                    .w_full()
                    .px(16.0)
                    .py(10.0)
                    .gap(12.0)
                    .center_y()
                    .child(text("URL").font(ty::LABEL).color(p.ink_tertiary).w(64.0))
                    .child(
                        text(host.base_url.clone())
                            .font(ty::MONO)
                            .color(p.ink_secondary),
                    ),
            ),
    );

    col()
        .key("remote-server-pane")
        .w_full()
        .max_w(600.0)
        .gap(20.0)
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("Remote Host").font(ty::TITLE).color(p.ink))
                .child(remote_card),
        )
        .child(remote_hosts_card(s, p))
}

/// Compact "Remote Hosts" card (list of known hosts + quick Add Remote Host input).
/// Shown in both Local and Remote Settings -> Server views.
pub(crate) fn remote_hosts_card(s: &HostState, p: Palette) -> El {
    let mut body = col().w_full();

    // Quick add input row
    body = body.child(
        row()
            .key("add-host-row")
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(8.0)
            .center_y()
            .child(
                el().grow(1.0)
                    .h(32.0)
                    .px(10.0)
                    .center_y()
                    .radius(rad::CONTROL)
                    .continuous_corners()
                    .fill(p.bg_deep)
                    .border_gradient(0.5, p.rim_top, p.rim_bottom)
                    .child(
                        text_input(&s.add_host_input, ty::INPUT)
                            .key("add-host-input")
                            .label("Add remote host")
                            .single_line()
                            .w_full()
                            .color(p.ink)
                            .placeholder(
                                "100.74.126.72 or world-box.ts.net",
                                p.ink_tertiary,
                            )
                            .on_edit(|s: &mut HostState| &mut s.add_host_input)
                            .on_submit(|s: &mut HostState, _| {
                                s.submit_add_host();
                            }),
                    ),
            )
            .child(primary_button(
                p,
                "add-host-btn",
                "Add",
                |s: &mut HostState, _| {
                    s.submit_add_host();
                },
            )),
    );

    if let Some(ref err) = s.add_host_error {
        body = body.child(
            row()
                .w_full()
                .px(16.0)
                .pb(10.0)
                .child(text(err.clone()).font(ty::LABEL).color(p.danger)),
        );
    }

    let remotes: Vec<&HostEntry> = s.hosts.iter().filter(|h| !h.is_local).collect();
    for host in remotes {
        let is_selected = host.id == s.selected_host_id;
        let pick_id = host.id.clone();
        let rm_id = host.id.clone();
        let is_saved = host.source == HostSource::Saved;

        let mut row_actions = row().gap(6.0).center_y();
        if !is_selected {
            row_actions = row_actions.child(small_action_btn(
                p,
                format!("connect-host-{}", host.id),
                "Connect",
                move |s: &mut HostState, _| {
                    s.select_host(&pick_id);
                },
            ));
        } else {
            row_actions = row_actions.child(
                text("Active").font(ty::LABEL).color(p.live),
            );
        }
        if is_saved {
            row_actions = row_actions.child(small_action_btn(
                p,
                format!("remove-host-{}", host.id),
                "Remove",
                move |s: &mut HostState, _| {
                    s.remove_saved_host(&rm_id);
                },
            ));
        }

        body = body
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(
                row()
                    .key(format!("known-host-{}", host.id))
                    .w_full()
                    .px(16.0)
                    .py(10.0)
                    .gap(10.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                row()
                                    .gap(6.0)
                                    .center_y()
                                    .child(text(host.name.clone()).font(ty::CONTROL).color(p.ink))
                                    .child(
                                        text(host.source.label())
                                            .font(ty::MONO)
                                            .color(p.ink_tertiary),
                                    ),
                            )
                            .child(
                                text(host.base_url.clone())
                                    .font(ty::MONO)
                                    .color(p.ink_tertiary),
                            ),
                    )
                    .child(row_actions),
            );
    }

    col()
        .w_full()
        .gap(8.0)
        .child(text("Remote Hosts").font(ty::TITLE).color(p.ink))
        .child(card_shell(p, "remote-hosts-card", body))
}

fn small_action_btn<F>(p: Palette, key: String, label: &'static str, on_press: F) -> El
where
    F: Fn(&mut HostState, &mut Tx) + 'static,
{
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(10.0)
        .center_y()
        .radius(rad::CONTROL)
        .continuous_corners()
        .fill(p.surface)
        .hover(p.hover)
        .press(p.press)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .on_press(on_press)
        .child(text(label).font(ty::CONTROL).color(p.ink))
}

fn card_shell(p: Palette, key: &str, inner: El) -> El {
    el().key(key)
        .w_full()
        .radius(rad::CARD)
        .continuous_corners()
        .clip_rounded(rad::CARD)
        .fill(p.surface)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(inner)
}
