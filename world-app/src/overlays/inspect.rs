use rune::{
    AppHandle, Cx, El, Key, KeyEvent, OverlayHandle, TextEdit, Tx, col, el, row, text, text_input,
};

use super::{AskDelivery, post_ask_and_check_delivery};
use crate::daemon::{self, ApprovalItem};
use crate::design::{
    Palette, floating_panel, primary_button, quiet_button, rad, send_orb, ty,
};
use crate::{HostState, inspector};

pub(crate) struct ApprovalOverlayState {
    pub(crate) items: Vec<ApprovalItem>,
    pub(crate) host: AppHandle<HostState>,
}

/// Calm, unmistakable floating approval card.
pub(crate) fn approval_overlay_view(s: &ApprovalOverlayState, cx: &mut Cx<ApprovalOverlayState>) -> El {
    let p = Palette::of(cx.system_dark());
    let Some(first) = s.items.first() else {
        return el().size(1.0, 1.0);
    };

    let id_approve = first.id.clone();
    let id_deny = first.id.clone();

    let content = col()
        .w_full()
        .h_full()
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .child(
            text(first.action.clone())
                .w_full()
                .wrap()
                .font(ty::BODY)
                .color(p.ink),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(quiet_button(
                    p,
                    "apr-deny",
                    "Deny",
                    move |s: &mut ApprovalOverlayState, _| {
                        let id = id_deny.clone();
                        let id2 = id.clone();
                        s.items.retain(|a| a.id != id);
                        std::thread::spawn(move || {
                            let _ = daemon::decide_approval(&id, false);
                        });
                        s.host.update(move |h, _| {
                            h.snap.pending_approvals.retain(|a| a.id != id2);
                        });
                    },
                ))
                .child(primary_button(
                    p,
                    "apr-approve",
                    "Approve",
                    move |s: &mut ApprovalOverlayState, _| {
                        let id = id_approve.clone();
                        let id2 = id.clone();
                        s.items.retain(|a| a.id != id);
                        std::thread::spawn(move || {
                            let _ = daemon::decide_approval(&id, true);
                        });
                        s.host.update(move |h, _| {
                            h.snap.pending_approvals.retain(|a| a.id != id2);
                        });
                    },
                )),
        );

    floating_panel(p, "approval-panel", rad::CARD, content)
}

pub(crate) struct InspectRingState {
    pub(crate) visible: bool,
}

pub(crate) fn inspect_ring_view(s: &InspectRingState, cx: &mut Cx<InspectRingState>) -> El {
    if !s.visible {
        return el().size(1.0, 1.0);
    }
    let p = Palette::of(cx.system_dark());
    el().key("inspect-ring")
        .w_full()
        .h_full()
        .radius(8.0)
        .continuous_corners()
        .fill(p.accent.alpha(0.06))
        .border(1.5, p.accent.alpha(0.88))
}

pub(crate) struct InspectHudState {
    pub(crate) target: inspector::InspectTarget,
    pub(crate) prompt: TextEdit,
    pub(crate) sending: bool,
    pub(crate) last_error: Option<String>,
    pub(crate) me: AppHandle<InspectHudState>,
    pub(crate) host: AppHandle<HostState>,
    pub(crate) ring: OverlayHandle<InspectRingState>,
}

fn submit_inspect_ask(s: &mut InspectHudState, tx: &mut Tx) {
    let prompt_text = s.prompt.text.trim().to_string();
    if prompt_text.is_empty() || s.sending {
        return;
    }
    s.sending = true;
    s.last_error = None;
    let target = s.target.clone();
    let me = s.me.clone();
    let host = s.host.clone();
    let ring = s.ring.clone();
    std::thread::spawn(move || {
        let context = target.to_ask_context_json(&prompt_text);
        let delivery = post_ask_and_check_delivery("os-inspector", &prompt_text, context);
        let status_line = delivery.status_line();
        let succeeded = !matches!(delivery, AskDelivery::Failed);
        host.update(move |h, _| h.set_status_note(status_line));
        me.update(move |st, tx| {
            st.sending = false;
            if succeeded {
                st.last_error = None;
                st.prompt.clear();
                ring.hide();
                tx.close_window();
            } else {
                st.last_error = Some("World server offline".to_string());
            }
        });
    });
    let _ = tx;
}

/// Minimal Liquid Glass floating pill: just a cursor and ↑.
pub(crate) fn inspect_hud_view(s: &InspectHudState, cx: &mut Cx<InspectHudState>) -> El {
    let p = Palette::of(cx.system_dark());
    let has_text = !s.prompt.text.trim().is_empty();

    let content = row()
        .w_full()
        .h_full()
        .pl(16.0)
        .pr(7.0)
        .center_y()
        .gap(8.0)
        .child(
            text_input(&s.prompt, ty::INPUT)
                .key("inspect-prompt")
                .label("Ask")
                .single_line()
                .grow(1.0)
                .color(p.ink)
                .placeholder(
                    s.last_error.as_deref().unwrap_or("Ask anything…"),
                    if s.last_error.is_some() { p.danger } else { p.ink_tertiary },
                )
                .on_edit(|s: &mut InspectHudState| &mut s.prompt)
                .on_input_key(|s: &mut InspectHudState, ev: &KeyEvent, tx: &mut Tx| {
                    if ev.key == Key::Escape {
                        s.ring.hide();
                        tx.close_window();
                        return true;
                    }
                    false
                })
                .on_submit(|s: &mut InspectHudState, tx: &mut Tx| {
                    submit_inspect_ask(s, tx);
                }),
        )
        .child(send_orb(
            p,
            "inspect-send",
            has_text && !s.sending,
            |s: &mut InspectHudState, tx: &mut Tx| {
                submit_inspect_ask(s, tx);
            },
        ));

    floating_panel(p, "inspect-pill", rad::FRAME, content)
}

pub(crate) fn clamp_hud_rect(
    target: &inspector::InspectTarget,
    displays: &[rune::Display],
) -> (f32, f32, f32, f32) {
    let hud_w = 340.0_f32;
    let hud_h = 48.0_f32;
    let pad = 12.0_f32;

    let (el_x, el_y, el_w, el_h) = target
        .frame
        .unwrap_or((target.click_x - 20.0, target.click_y - 20.0, 40.0, 40.0));

    // Use native_bounds() (logical points on macOS) rather than physical Retina pixels!
    let (dx, dy, dw, dh) = displays
        .iter()
        .find(|d| {
            let [px, py, sw, sh] = d.native_bounds();
            let (px, py, sw, sh) = (px as f32, py as f32, sw as f32, sh as f32);
            target.click_x >= px
                && target.click_x <= px + sw
                && target.click_y >= py
                && target.click_y <= py + sh
        })
        .or_else(|| displays.first())
        .map(|d| {
            let [px, py, sw, sh] = d.native_bounds();
            (px as f32, py as f32, sw as f32, sh as f32)
        })
        .unwrap_or((0.0, 0.0, 1440.0, 900.0));

    let min_x = dx + pad;
    let max_x = (dx + dw - hud_w - pad).max(min_x);
    let min_y = dy + pad + 28.0;
    let max_y = (dy + dh - hud_h - pad).max(min_y);

    // If inspecting a large container (e.g. AXScrollArea / window), anchor right beside the click point.
    let (raw_x, raw_y) = if el_w > 480.0 || el_h > 240.0 {
        let prefer_x = if target.click_x + 16.0 + hud_w <= dx + dw - pad {
            target.click_x + 16.0
        } else {
            target.click_x - hud_w - 16.0
        };
        (prefer_x, target.click_y - hud_h * 0.5)
    } else if el_x + el_w + pad + hud_w <= dx + dw - pad {
        (el_x + el_w + pad, el_y + (el_h - hud_h) * 0.5)
    } else if el_x - pad - hud_w >= dx + pad {
        (el_x - pad - hud_w, el_y + (el_h - hud_h) * 0.5)
    } else if el_y + el_h + pad + hud_h <= dy + dh - pad {
        (el_x + (el_w - hud_w) * 0.5, el_y + el_h + pad)
    } else {
        (el_x + (el_w - hud_w) * 0.5, el_y - pad - hud_h)
    };

    let x = raw_x.clamp(min_x, max_x);
    let y = raw_y.clamp(min_y, max_y);

    (x, y, hud_w, hud_h)
}

