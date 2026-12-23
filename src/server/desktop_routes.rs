//! Desktop inspection, input, accessibility, and event routes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};

use super::displays_routes;
use super::run_engine::{execute_run, wait_after_open};
use super::{
    CoordMapper, LastView, RespBody, ServerState, collect_inline_ax, json_resp,
};
use crate::events::event_matches_filter;
use crate::platform::DesktopDriver;
use crate::types::{
    AxMode, AxRequest, AxResponse, ClipboardRequest, ClipboardResponse, CoordSpace,
    EventEmitRequest, EventEmitResponse, EventsPollRequest, EventsPollResponse, FocusRequest,
    ImageFormatKind, OpenRequest, RunRequest, SeeRequest, SeeResponse, StatusResponse,
    WindowsResponse, WorldEvent,
};

pub(super) async fn dispatch_desktop(
    state: Arc<ServerState>,
    driver: Arc<dyn DesktopDriver>,
    method: Method,
    path: &str,
    body: Bytes,
    caller: String,
    target_display: Option<String>,
) -> Result<Option<Response<RespBody>>> {
    match (method, path) {
        (Method::GET, "/status" | "/health") => {
            let (st, active, open_apps, pointer) =
                tokio::task::spawn_blocking(move || -> Result<_> {
                    let st = driver.status()?;
                    let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
                    let mut open_apps: Vec<String> = Vec::new();
                    for w in &wins {
                        if !w.app.is_empty() && !open_apps.iter().any(|a| a == &w.app) {
                            open_apps.push(w.app.clone());
                        }
                    }
                    let pointer = driver.pointer();
                    Ok((st, active, open_apps, pointer))
                })
                .await??;
            let (ts_dns, ts_ip, ts_mode, ts_url, ts_auth_url) = state
                .ts
                .read()
                .map(|g| {
                    (
                        g.self_id.as_ref().map(|s| s.dns_name.clone()),
                        g.self_id.as_ref().map(|s| s.ip.to_string()),
                        g.mode.clone(),
                        g.url.clone(),
                        g.auth_url.clone(),
                    )
                })
                .unwrap_or((None, None, None, None, None));
            let auth_mode = ts_mode.as_ref().map(|_| state.auth_policy.label().to_string());
            Ok(Some(json_resp(
                StatusCode::OK,
                &StatusResponse {
                    ok: true,
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    platform: st.platform.to_string(),
                    hostname: state.hostname.clone(),
                    screen: st.screen,
                    screen_recording: st.screen_recording,
                    accessibility: st.accessibility,
                    exec_enabled: state.exec_enabled,
                    pid: std::process::id(),
                    active,
                    pointer,
                    open_apps,
                    tailscale_dns: ts_dns,
                    tailscale_ip: ts_ip,
                    tailscale_mode: ts_mode,
                    tailscale_url: ts_url,
                    tailscale_auth_url: ts_auth_url,
                    auth_mode,
                    caller: Some(caller),
                },
            )))
        }
        (Method::GET, "/windows") => {
            let hostname = state.hostname.clone();
            let exec_enabled = state.exec_enabled;
            let control =
                displays_routes::display_control_label(&state, target_display.as_deref());
            let (st, active, windows, pointer) =
                tokio::task::spawn_blocking(move || -> Result<_> {
                    let st = driver.status()?;
                    let (active, windows) = driver.windows()?;
                    let pointer = driver.pointer();
                    Ok((st, active, windows, pointer))
                })
                .await??;
            let mut val = serde_json::to_value(&WindowsResponse {
                ok: true,
                screen: st.screen,
                active,
                pointer,
                windows,
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
                platform: Some(st.platform.to_string()),
                hostname: Some(hostname),
                exec_enabled: Some(exec_enabled),
                screen_recording: Some(st.screen_recording),
                accessibility: Some(st.accessibility),
            })?;
            if let (Some(ctrl), Some(obj)) = (control, val.as_object_mut()) {
                obj.insert("control".into(), serde_json::Value::String(ctrl.to_string()));
            }
            Ok(Some(json_resp(StatusCode::OK, &val)))
        }
        (Method::POST, "/see") => {
            let req: SeeRequest = if body.is_empty() {
                SeeRequest {
                    max_width: 1024,
                    quality: 78,
                    format: ImageFormatKind::Jpeg,
                    region: None,
                    windows: false,
                    cursor: false,
                    ax: AxMode::None,
                    ax_limit: None,
                }
            } else {
                serde_json::from_slice(&body).context("invalid SeeRequest JSON")?
            };
            let t0 = Instant::now();
            let last_view = state.last_view.clone();
            let last_ax_hash = state.last_ax_hash.clone();
            let control =
                displays_routes::display_control_label(&state, target_display.as_deref());
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("see"));
            }
            let resp = tokio::task::spawn_blocking(move || -> Result<SeeResponse> {
                let st = driver.status()?;
                let cap = driver.capture(
                    req.max_width,
                    req.quality,
                    req.format,
                    req.region,
                    req.cursor,
                )?;
                // Only update LastView for full-screen captures so region crops never silently shift
                // subsequent full-screen image-space clicks.
                if cap.region.is_none() {
                    if let Ok(mut lv) = last_view.write() {
                        *lv = Some(LastView {
                            screen: st.screen,
                            width: cap.width,
                            height: cap.height,
                            scale_x: cap.scale_x,
                            scale_y: cap.scale_y,
                            region: None,
                        });
                    }
                }
                let (active, wins) = driver.windows().unwrap_or((None, Vec::new()));
                let pointer = driver.pointer();
                let (ax, ax_unchanged, ax_note) =
                    collect_inline_ax(&*driver, req.ax, req.ax_limit, &last_ax_hash);
                Ok(SeeResponse {
                    ok: true,
                    screen: st.screen,
                    width: cap.width,
                    height: cap.height,
                    scale_x: cap.scale_x,
                    scale_y: cap.scale_y,
                    format: cap.format,
                    region: cap.region,
                    active,
                    pointer,
                    windows: if req.windows { wins } else { Vec::new() },
                    ax,
                    ax_unchanged,
                    ax_note,
                    jpeg_b64: B64.encode(&cap.bytes),
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                })
            })
            .await??;
            let handoff = target_display.as_deref().and_then(|did| {
                let title = resp.active.as_ref().map(|w| w.title.as_str());
                let ctrls = resp.ax.as_deref().unwrap_or(&[]);
                displays_routes::check_and_handoff_if_sensitive(&state, did, None, title, ctrls)
            });
            if control.is_some() || handoff.is_some() {
                let mut val = serde_json::to_value(&resp)?;
                if let Some(obj) = val.as_object_mut() {
                    if let Some(sig) = handoff {
                        obj.insert("secret_handoff".into(), serde_json::Value::Bool(true));
                        obj.insert("secret_handoff_kind".into(), serde_json::Value::String(sig.kind));
                        obj.insert("secret_handoff_reason".into(), serde_json::Value::String(sig.reason));
                        obj.insert("control".into(), serde_json::Value::String("human".into()));
                    } else if let Some(ctrl) = control {
                        obj.insert("control".into(), serde_json::Value::String(ctrl.to_string()));
                    }
                }
                Ok(Some(json_resp(StatusCode::OK, &val)))
            } else {
                Ok(Some(json_resp(StatusCode::OK, &resp)))
            }
        }
        (Method::POST, "/clipboard") => {
            let req: ClipboardRequest = if body.is_empty() {
                ClipboardRequest { text: None }
            } else {
                serde_json::from_slice(&body).context("invalid ClipboardRequest JSON")?
            };
            if req.text.is_some() {
                if let Some(locked) = displays_routes::check_display_control_locked(
                    &state,
                    target_display.as_deref(),
                ) {
                    return Ok(Some(locked));
                }
            }
            let resp = tokio::task::spawn_blocking(move || -> Result<ClipboardResponse> {
                let text = match req.text {
                    Some(t) => {
                        driver.clipboard_set(&t)?;
                        t
                    }
                    None => driver.clipboard_get()?,
                };
                let size = text.len();
                Ok(ClipboardResponse { ok: true, text, size })
            })
            .await??;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::POST, "/focus") => {
            if let Some(locked) =
                displays_routes::check_display_control_locked(&state, target_display.as_deref())
            {
                return Ok(Some(locked));
            }
            let req: FocusRequest =
                serde_json::from_slice(&body).context("invalid FocusRequest")?;
            let (screen, active, pointer) = tokio::task::spawn_blocking(move || -> Result<_> {
                let active = driver.focus(req.id, req.query.as_deref())?;
                let st = driver.status()?;
                let pointer = driver.pointer();
                Ok((st.screen, active, pointer))
            })
            .await??;
            Ok(Some(json_resp(
                StatusCode::OK,
                &WindowsResponse {
                    ok: true,
                    screen,
                    active,
                    pointer,
                    windows: Vec::new(),
                    version: None,
                    platform: None,
                    hostname: None,
                    exec_enabled: None,
                    screen_recording: None,
                    accessibility: None,
                },
            )))
        }
        (Method::POST, "/open") => {
            if let Some(locked) =
                displays_routes::check_display_control_locked(&state, target_display.as_deref())
            {
                return Ok(Some(locked));
            }
            let req: OpenRequest = serde_json::from_slice(&body).context("invalid OpenRequest")?;
            let target_trimmed = req.target.trim().to_string();
            if let Some(ref did) = target_display {
                if let Some(policy) = state.displays.policy_for_display(did) {
                    if let Err(err_msg) = policy.check_url(&target_trimmed) {
                        let domain = crate::display_policy::extract_http_host(&target_trimmed)
                            .unwrap_or_else(|| target_trimmed.clone());
                        state.events.emit(
                            "policy_blocked",
                            &caller,
                            serde_json::json!({
                                "id": did,
                                "domain": domain,
                                "target": target_trimmed,
                                "error": err_msg,
                            }),
                        );
                        return Ok(Some(json_resp(
                            StatusCode::FORBIDDEN,
                            &serde_json::json!({
                                "ok": false,
                                "error": err_msg,
                                "policy_blocked": true,
                                "domain": domain,
                            }),
                        )));
                    }
                }
            }
            let is_url =
                target_trimmed.starts_with("http://") || target_trimmed.starts_with("https://");
            if let (Some(did), true) = (target_display.clone(), is_url) {
                let mgr = state.displays.clone();
                let resp = tokio::task::spawn_blocking(move || -> Result<serde_json::Value> {
                    let prev_active = driver.windows().ok().and_then(|(a, _)| a);
                    let mut open_val = mgr.open_in_display(&did, &req.target)?;
                    if let Some(ref wait_q) = req.wait {
                        let matched = wait_after_open(
                            &*driver,
                            &req.target,
                            wait_q,
                            req.app.as_deref(),
                            prev_active.as_ref(),
                            req.timeout_ms,
                        )?;
                        if let Some(obj) = open_val.as_object_mut() {
                            obj.insert("matched_window".into(), serde_json::to_value(&matched)?);
                        }
                    }
                    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                    if let Some(obj) = open_val.as_object_mut() {
                        obj.insert("active".into(), serde_json::to_value(&active)?);
                    }
                    Ok(open_val)
                })
                .await??;
                return Ok(Some(json_resp(StatusCode::OK, &resp)));
            }
            let resp = tokio::task::spawn_blocking(move || -> Result<serde_json::Value> {
                let prev_active = driver.windows().ok().and_then(|(a, _)| a);
                let note = driver.open(&req.target)?;
                if let Some(ref wait_q) = req.wait {
                    let matched = wait_after_open(
                        &*driver,
                        &req.target,
                        wait_q,
                        req.app.as_deref(),
                        prev_active.as_ref(),
                        req.timeout_ms,
                    )?;
                    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                    return Ok(serde_json::json!({
                        "ok": true,
                        "note": format!("{note} (matched {matched:?})"),
                        "matched_window": matched,
                        "active": active,
                    }));
                }
                let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                Ok(serde_json::json!({ "ok": true, "note": note, "active": active }))
            })
            .await??;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::POST, "/ax") => {
            let req: AxRequest = if body.is_empty() {
                AxRequest {
                    query: None,
                    press: None,
                    window: None,
                    at: None,
                    coord_space: CoordSpace::Screen,
                    coord_width: None,
                    coord_height: None,
                    limit: None,
                    text: false,
                }
            } else {
                serde_json::from_slice(&body).context("invalid AxRequest")?
            };
            if req.press.is_some() {
                if let Some(locked) = displays_routes::check_display_control_locked(
                    &state,
                    target_display.as_deref(),
                ) {
                    return Ok(Some(locked));
                }
            }
            let _press_permit = if req.press.is_some() {
                Some(
                    state
                        .exec_lock
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| anyhow!("server shutting down"))?,
                )
            } else {
                None
            };
            let display_cdp_port = target_display
                .as_deref()
                .and_then(|did| state.displays.cdp_port_for_display(did));
            let control =
                displays_routes::display_control_label(&state, target_display.as_deref());
            let last_view = state.last_view.clone();
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("ax"));
            }
            let resp = tokio::task::spawn_blocking(move || -> Result<AxResponse> {
                if let Some(ref pid) = req.press {
                    let pressed = driver.ax_press(pid, req.window)?;
                    let (active, _) = driver.windows().unwrap_or((None, Vec::new()));
                    return Ok(AxResponse {
                        ok: pressed,
                        active,
                        pressed: Some(pressed),
                        controls: Vec::new(),
                        page_text: None,
                        page_url: None,
                        page_title: None,
                        note: if pressed {
                            None
                        } else {
                            Some(format!("control {pid} not found"))
                        },
                    });
                }
                let (active, mut controls, note) =
                    driver.ax_controls(req.query.as_deref(), req.window)?;
                if let Some((raw_x, raw_y)) = req.at {
                    let st = driver.status()?;
                    let lv = last_view.read().ok().and_then(|g| *g);
                    let mapper = CoordMapper::resolve(
                        req.coord_space,
                        req.coord_width,
                        req.coord_height,
                        st.screen,
                        lv,
                    )?;
                    let (px, py) = mapper.map_xy(raw_x, raw_y);
                    // Hit-test: keep controls whose bounds contain (px, py), sorted smallest area first (most specific element first)
                    controls.retain(|c| {
                        c.bounds.is_some_and(|b| {
                            px >= b.x && px <= b.x + b.w && py >= b.y && py <= b.y + b.h
                        })
                    });
                    controls.sort_by_key(|c| {
                        c.bounds
                            .map(|b| i64::from(b.w.max(1)) * i64::from(b.h.max(1)))
                            .unwrap_or(i64::MAX)
                    });
                }
                if let Some(lim) = req.limit {
                    controls.truncate(lim.clamp(1, 500));
                }
                let (mut page_url, mut page_title, mut page_text) = (None, None, None);
                let is_cdp_note = note.as_deref().is_some_and(|n| n.contains("CDP"));
                if display_cdp_port.is_some()
                    || req.text
                    || is_cdp_note
                    || active
                        .as_ref()
                        .is_some_and(|w| crate::platform::cdp::is_chromium_app(&w.app))
                {
                    let (act, wins) = driver.windows().unwrap_or((None, Vec::new()));
                    let target = match req.window {
                        Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(act),
                        None => act,
                    };
                    let port = display_cdp_port.or_else(|| {
                        target
                            .as_ref()
                            .filter(|tw| crate::platform::cdp::is_chromium_app(&tw.app))
                            .and_then(|tw| {
                                crate::platform::cdp::detect_port_for_windows(Some(tw.pid), &wins)
                            })
                    });
                    if let Some(port) = port {
                        let tw_ref = target
                            .as_ref()
                            .filter(|tw| crate::platform::cdp::is_chromium_app(&tw.app));
                        if req.text {
                            if let Ok((u, t, txt)) =
                                crate::platform::cdp::read_page_text(port, tw_ref, 12_000)
                            {
                                page_url = (!u.is_empty()).then_some(u);
                                page_title = (!t.is_empty()).then_some(t);
                                page_text = Some(txt);
                            }
                        } else if let Ok((u, t)) =
                            crate::platform::cdp::read_page_meta(port, tw_ref)
                        {
                            page_url = (!u.is_empty()).then_some(u);
                            page_title = (!t.is_empty()).then_some(t);
                        }
                    }
                }
                if req.text && page_text.is_none() {
                    if let Ok(Some(txt)) = driver.ax_text(req.window, 12_000) {
                        page_text = Some(txt);
                    }
                }
                Ok(AxResponse {
                    ok: true,
                    active,
                    pressed: None,
                    controls,
                    page_text,
                    page_url,
                    page_title,
                    note,
                })
            })
            .await??;
            let handoff = target_display.as_deref().and_then(|did| {
                let title = resp
                    .page_title
                    .as_deref()
                    .or_else(|| resp.active.as_ref().map(|w| w.title.as_str()));
                displays_routes::check_and_handoff_if_sensitive(
                    &state,
                    did,
                    resp.page_url.as_deref(),
                    title,
                    &resp.controls,
                )
            });
            if control.is_some() || handoff.is_some() {
                let mut val = serde_json::to_value(&resp)?;
                if let Some(obj) = val.as_object_mut() {
                    if let Some(sig) = handoff {
                        obj.insert("secret_handoff".into(), serde_json::Value::Bool(true));
                        obj.insert("secret_handoff_kind".into(), serde_json::Value::String(sig.kind));
                        obj.insert("secret_handoff_reason".into(), serde_json::Value::String(sig.reason));
                        obj.insert("control".into(), serde_json::Value::String("human".into()));
                    } else if let Some(ctrl) = control {
                        obj.insert("control".into(), serde_json::Value::String(ctrl.to_string()));
                    }
                }
                Ok(Some(json_resp(StatusCode::OK, &val)))
            } else {
                Ok(Some(json_resp(StatusCode::OK, &resp)))
            }
        }
        (Method::POST, "/run") => {
            if let Some(locked) =
                displays_routes::check_display_control_locked(&state, target_display.as_deref())
            {
                return Ok(Some(locked));
            }
            let req: RunRequest = serde_json::from_slice(&body).context("invalid RunRequest")?;
            ensure!(
                !req.steps.is_empty() && req.steps.len() <= 256,
                "steps must be 1..=256"
            );
            if let Some(ref did) = target_display {
                state.displays.touch_activity(did, Some("run"));
                if let Some(blocked) = displays_routes::preflight_run_display_policy(
                    &state,
                    &driver,
                    did,
                    &caller,
                    &req.steps,
                )
                .await?
                {
                    return Ok(Some(blocked));
                }
            }
            let last_view = state.last_view.clone();
            let last_ax_hash = state.last_ax_hash.clone();
            let resp = tokio::task::spawn_blocking(move || {
                execute_run(&*driver, req, &last_view, &last_ax_hash)
            })
            .await??;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::POST, "/events/poll") => {
            let req: EventsPollRequest = if body.is_empty() {
                EventsPollRequest::default()
            } else {
                serde_json::from_slice(&body).context("invalid EventsPollRequest")?
            };
            let limit = req.limit.unwrap_or(64).clamp(1, 256);
            let mut rx = state.events.subscribe();
            let mut matched: Vec<WorldEvent> = state
                .events
                .recent_filtered(req.since, &req.kinds, limit);

            if matched.is_empty() {
                let wait_ms = req.wait_ms.unwrap_or(0).min(25_000);
                if wait_ms > 0 {
                    let deadline =
                        tokio::time::Instant::now() + Duration::from_millis(wait_ms);
                    loop {
                        let rem =
                            deadline.saturating_duration_since(tokio::time::Instant::now());
                        if rem.is_zero() {
                            break;
                        }
                        match tokio::time::timeout(rem, rx.recv()).await {
                            Ok(Ok(ev)) => {
                                if event_matches_filter(&ev, &req.kinds) {
                                    matched.push(ev);
                                    // Drain any immediately queued matching events
                                    while matched.len() < limit {
                                        match rx.try_recv() {
                                            Ok(next) if event_matches_filter(&next, &req.kinds) => {
                                                matched.push(next)
                                            }
                                            Ok(_) => continue,
                                            Err(_) => break,
                                        }
                                    }
                                    break;
                                }
                            }
                            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                                continue
                            }
                            _ => break,
                        }
                    }
                }
            }
            let next_seq = matched
                .last()
                .map(|e| e.seq)
                .unwrap_or_else(|| state.events.latest_seq().max(req.since.unwrap_or(0)));
            Ok(Some(json_resp(
                StatusCode::OK,
                &EventsPollResponse { ok: true, events: matched, next_seq },
            )))
        }
        (Method::POST, "/events/emit") => {
            let req: EventEmitRequest =
                serde_json::from_slice(&body).context("invalid EventEmitRequest")?;
            ensure!(!req.kind.trim().is_empty(), "event kind cannot be empty");
            let source = req.source.unwrap_or_else(|| caller.clone());
            let event = state.events.emit(req.kind.trim(), &source, req.data);
            Ok(Some(json_resp(
                StatusCode::OK,
                &EventEmitResponse { ok: true, event },
            )))
        }
        _ => Ok(None),
    }
}

