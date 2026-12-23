use super::compact::{
    ToolOutput, compact_ax_resp, compact_see_meta, compact_windows_resp, mime_for,
    parse_ax_mode_arg, parse_coord_space_arg, parse_format_arg, parse_region_arg,
    parse_window_id_arg,
};
use super::helpers::{
    event_kinds_json, event_matches_where, parse_do_steps, parse_where_filters, run_resp_to_mcp,
};
use crate::client::Client;
use crate::types::*;
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use hyper::Method;
use serde_json::{Value, json};
use std::time::Duration;

pub(super) async fn call_tool(
    name: &str,
    args: Value,
    default_server: Option<&str>,
    timeout: Duration,
    autostart: bool,
) -> Result<ToolOutput> {
    let host_arg = args
        .get("host")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .or(default_server);
    let display_arg = args
        .get("display")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match name {
        "world_status" => {
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let st = c.status().await?;
            Ok(ToolOutput::text(serde_json::to_string(&st)?))
        }
        "world_windows" => {
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.windows().await?;
            Ok(ToolOutput::text(serde_json::to_string(&compact_windows_resp(&resp))?))
        }
        "world_see" => {
            let req = SeeRequest {
                max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                quality: args.get("quality").and_then(|v| v.as_u64()).unwrap_or(78) as u8,
                format: parse_format_arg(&args),
                region: parse_region_arg(&args)?,
                windows: args.get("windows").and_then(|v| v.as_bool()).unwrap_or(false),
                cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.see(&req).await?;
            let meta = compact_see_meta(&resp);
            Ok(ToolOutput::ok(vec![
                json!({ "type": "text", "text": serde_json::to_string(&meta)? }),
                json!({ "type": "image", "data": resp.jpeg_b64, "mimeType": mime_for(resp.format) }),
            ]))
        }
        "world_open" => {
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .context("world_open requires 'target'")?
                .to_string();
            let wait = match args.get("wait") {
                Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
                Some(Value::Bool(true)) => Some("__url__".to_string()),
                _ => None,
            };
            let app = args.get("app").and_then(|v| v.as_str()).map(str::to_string);
            let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(12_000);
            let see = args.get("see").and_then(|v| v.as_bool()).unwrap_or(false);
            if see {
                let req = RunRequest {
                    steps: vec![Step::Open { target, wait, app, timeout_ms }],
                    settle_ms: args.get("settle_ms").and_then(|v| v.as_u64()).unwrap_or(450),
                    see: true,
                    max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                    quality: 78,
                    format: ImageFormatKind::Jpeg,
                    region: None,
                    cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                    coord_space: CoordSpace::Image,
                    coord_width: None,
                    coord_height: None,
                    expect_window: None,
                    expect_app: None,
                    yield_human_ms: None,
                    continue_on_error: false,
                    ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                    ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
                };
                let c = Client::resolve(host_arg, timeout.max(req.estimated_timeout()), autostart).await?.with_display(display_arg);
                let resp = c.run(&req).await?;
                return run_resp_to_mcp(resp);
            }
            let open_req = OpenRequest { target, wait, app, timeout_ms };
            let c = Client::resolve(host_arg, timeout.max(open_req.estimated_timeout()), autostart).await?.with_display(display_arg);
            let resp = c.open(&open_req).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_focus" => {
            let (id, query) = match args.get("target") {
                Some(Value::Number(n)) => (n.as_u64().map(|v| v as u32), None),
                Some(Value::String(s)) => match s.trim().parse::<u32>() {
                    Ok(i) => (Some(i), None),
                    Err(_) => (None, Some(s.clone())),
                },
                _ => return Err(anyhow!("world_focus requires 'target'")),
            };
            let see = args.get("see").and_then(|v| v.as_bool()).unwrap_or(false);
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            if see {
                let req = RunRequest {
                    steps: vec![Step::Focus { id, query }],
                    settle_ms: 250,
                    see: true,
                    max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                    quality: 78,
                    format: ImageFormatKind::Jpeg,
                    region: None,
                    cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                    coord_space: CoordSpace::Image,
                    coord_width: None,
                    coord_height: None,
                    expect_window: None,
                    expect_app: None,
                    yield_human_ms: None,
                    continue_on_error: false,
                    ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                    ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
                };
                let resp = c.run(&req).await?;
                return run_resp_to_mcp(resp);
            }
            let resp = c.focus(&FocusRequest { id, query }).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_ax" => {
            let at = match args.get("at") {
                Some(Value::Array(arr)) if arr.len() == 2 => {
                    let x = arr[0].as_i64().context("at[0] must be integer")? as i32;
                    let y = arr[1].as_i64().context("at[1] must be integer")? as i32;
                    Some((x, y))
                }
                _ => None,
            };
            let req = AxRequest {
                query: args.get("query").and_then(|v| v.as_str()).map(str::to_string),
                press: args.get("press").and_then(|v| v.as_str()).map(str::to_string),
                window: parse_window_id_arg(&args),
                at,
                coord_space: parse_coord_space_arg(&args, CoordSpace::Image)?,
                coord_width: args.get("coord_width").and_then(|v| v.as_u64()).map(|v| v as u32),
                coord_height: args.get("coord_height").and_then(|v| v.as_u64()).map(|v| v as u32),
                limit: args.get("limit").and_then(|v| v.as_u64()).map(|v| v as usize),
                text: args.get("text").and_then(|v| v.as_bool()).unwrap_or(false),
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.ax(&req).await?;
            Ok(ToolOutput::text(serde_json::to_string(&compact_ax_resp(&resp))?))
        }
        "world_run" => {
            let steps_val = args
                .get("steps")
                .context("world_run requires 'steps' array")?;
            let raw_steps = serde_json::to_string(steps_val)?;
            let mut steps = parse_steps_json(&raw_steps)?;
            if let Some(wid) = parse_window_id_arg(&args) {
                for s in &mut steps {
                    match s {
                        Step::Click { window, .. } | Step::Press { window, .. } | Step::AxFill { window, .. } => {
                            if window.is_none() {
                                *window = Some(wid);
                            }
                        }
                        _ => {}
                    }
                }
            }
            let req = RunRequest {
                steps,
                settle_ms: args.get("settle_ms").and_then(|v| v.as_u64()).unwrap_or(550),
                see: args.get("see").and_then(|v| v.as_bool()).unwrap_or(true),
                max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                quality: args.get("quality").and_then(|v| v.as_u64()).unwrap_or(78) as u8,
                format: parse_format_arg(&args),
                region: parse_region_arg(&args)?,
                cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                coord_space: parse_coord_space_arg(&args, CoordSpace::Image)?,
                coord_width: args.get("coord_width").and_then(|v| v.as_u64()).map(|v| v as u32),
                coord_height: args.get("coord_height").and_then(|v| v.as_u64()).map(|v| v as u32),
                expect_window: args.get("expect_window").and_then(|v| v.as_str()).map(str::to_string),
                expect_app: args.get("expect_app").and_then(|v| v.as_str()).map(str::to_string),
                yield_human_ms: args.get("yield_human_ms").and_then(|v| v.as_u64()),
                continue_on_error: args.get("continue_on_error").and_then(|v| v.as_bool()).unwrap_or(false),
                ax: parse_ax_mode_arg(&args, AxMode::Diff)?,
                ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
            };
            let c = Client::resolve(host_arg, timeout.max(req.estimated_timeout()), autostart).await?.with_display(display_arg);
            let resp = c.run(&req).await?;
            run_resp_to_mcp(resp)
        }
        "world_do" => {
            let mut steps = parse_do_steps(&args)?;
            if let Some(wid) = parse_window_id_arg(&args) {
                for s in &mut steps {
                    match s {
                        Step::Click { window, .. } | Step::Press { window, .. } | Step::AxFill { window, .. } => {
                            if window.is_none() {
                                *window = Some(wid);
                            }
                        }
                        _ => {}
                    }
                }
            }
            let then_mode = args
                .get("then")
                .and_then(|v| v.as_str())
                .unwrap_or("ax")
                .trim()
                .to_ascii_lowercase();
            let (see, ax) = match then_mode.as_str() {
                "see" | "screenshot" => (true, AxMode::Diff),
                "both" | "see+ax" => (true, AxMode::Full),
                "none" => (false, AxMode::None),
                "diff" | "ax-diff" => (false, AxMode::Diff),
                "ax" | "full" | "" => (false, AxMode::Diff),
                other => return Err(anyhow!("invalid 'then' mode {other:?}; expected 'ax', 'diff', 'see', 'both', or 'none'")),
            };
            let req = RunRequest {
                steps,
                settle_ms: args.get("settle_ms").and_then(|v| v.as_u64()).unwrap_or(450),
                see,
                max_width: args.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32,
                quality: args.get("quality").and_then(|v| v.as_u64()).unwrap_or(78) as u8,
                format: parse_format_arg(&args),
                region: parse_region_arg(&args)?,
                cursor: args.get("cursor").and_then(|v| v.as_bool()).unwrap_or(true),
                coord_space: parse_coord_space_arg(&args, CoordSpace::Image)?,
                coord_width: args.get("coord_width").and_then(|v| v.as_u64()).map(|v| v as u32),
                coord_height: args.get("coord_height").and_then(|v| v.as_u64()).map(|v| v as u32),
                expect_window: args.get("expect_window").and_then(|v| v.as_str()).map(str::to_string),
                expect_app: args.get("expect_app").and_then(|v| v.as_str()).map(str::to_string),
                yield_human_ms: args.get("yield_human_ms").and_then(|v| v.as_u64()),
                continue_on_error: args.get("continue_on_error").and_then(|v| v.as_bool()).unwrap_or(false),
                ax,
                ax_limit: args.get("ax_limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(48)),
            };
            let c = Client::resolve(host_arg, timeout.max(req.estimated_timeout()), autostart)
                .await?
                .with_display(display_arg);
            let resp = c.run(&req).await?;
            run_resp_to_mcp(resp)
        }
        "world_display" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_display requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = match action.as_str() {
                "ls" | "list" => c.raw_json(Method::GET, "/displays", None).await?,
                "new" | "create" => {
                    let mut body = serde_json::Map::new();
                    if let Some(n) = args.get("name").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                        body.insert("name".into(), json!(n));
                    }
                    if let Some(w) = args.get("width").and_then(|v| v.as_u64()) {
                        body.insert("width".into(), json!(w));
                    }
                    if let Some(h) = args.get("height").and_then(|v| v.as_u64()) {
                        body.insert("height".into(), json!(h));
                    }
                    c.raw_json(Method::POST, "/displays", Some(&Value::Object(body))).await?
                }
                "rm" | "remove" | "destroy" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_display action:'rm' requires 'id'")?;
                    c.raw_json(Method::DELETE, &format!("/displays/{id}"), None).await?
                }
                "takeover" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_display action:'takeover' requires 'id'")?;
                    c.raw_json(Method::POST, &format!("/displays/{id}/takeover"), Some(&json!({}))).await?
                }
                "handback" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_display action:'handback' requires 'id'")?;
                    c.raw_json(Method::POST, &format!("/displays/{id}/handback"), Some(&json!({}))).await?
                }
                other => return Err(anyhow!("unknown world_display action {other:?}; expected ls|new|rm|takeover|handback")),
            };
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_widget" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_widget requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            if action == "schema" {
                return Ok(ToolOutput::text(serde_json::to_string(&crate::widgets::widget_schema_json())?));
            }
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = match action.as_str() {
                "ls" | "list" => c.raw_json(Method::GET, "/widgets", None).await?,
                "get" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_widget action:'get' requires 'id'")?;
                    c.raw_json(Method::GET, &format!("/widgets/{id}"), None).await?
                }
                "set" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_widget action:'set' requires 'id'")?;
                    let spec = args
                        .get("spec")
                        .context("world_widget action:'set' requires 'spec' object")?;
                    c.raw_json(Method::PUT, &format!("/widgets/{id}"), Some(spec)).await?
                }
                "rm" | "remove" | "delete" => {
                    let id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_widget action:'rm' requires 'id'")?;
                    c.raw_json(Method::DELETE, &format!("/widgets/{id}"), None).await?
                }
                other => return Err(anyhow!("unknown world_widget action {other:?}; expected ls|set|get|rm|schema")),
            };
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_notify" => {
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .context("world_notify requires 'title'")?;
            let body = args
                .get("body")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .context("world_notify requires 'body'")?;
            let mut payload = serde_json::Map::new();
            payload.insert("title".into(), json!(title));
            payload.insert("body".into(), json!(body));
            payload.insert("source".into(), json!("mcp"));
            if let Some(w) = args.get("widget").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                payload.insert("widget_id".into(), json!(w));
            }
            if let Some(s) = args.get("silent").and_then(|v| v.as_bool()) {
                payload.insert("silent".into(), json!(s));
            }
            if let Some(dk) = args.get("dedupe_key").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                payload.insert("dedupe_key".into(), json!(dk));
            }
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.raw_json(Method::POST, "/notifications", Some(&Value::Object(payload))).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_event" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_event requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            if action == "kinds" {
                return Ok(ToolOutput::text(serde_json::to_string(&event_kinds_json())?));
            }
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            match action.as_str() {
                "emit" => {
                    let kind = args
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_event action:'emit' requires 'kind'")?
                        .to_string();
                    let data = args.get("data").cloned().unwrap_or_else(|| json!({}));
                    let resp = c
                        .events_emit(&EventEmitRequest {
                            kind,
                            source: Some("mcp".into()),
                            data,
                        })
                        .await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                "tail" => {
                    let kinds = args
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| vec![s.to_string()])
                        .unwrap_or_default();
                    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).clamp(1, 256) as usize;
                    let filters = parse_where_filters(&args);
                    let resp = c
                        .events_poll(&EventsPollRequest {
                            since: args.get("since").and_then(|v| v.as_u64()),
                            kinds,
                            wait_ms: Some(0),
                            limit: Some(if filters.is_empty() { limit } else { 256 }),
                        })
                        .await?;
                    let filtered: Vec<WorldEvent> = resp
                        .events
                        .into_iter()
                        .filter(|ev| event_matches_where(ev, &filters))
                        .take(limit)
                        .collect();
                    Ok(ToolOutput::text(serde_json::to_string(&json!({
                        "ok": true,
                        "count": filtered.len(),
                        "next_seq": resp.next_seq,
                        "events": filtered
                    }))?))
                }
                "wait" => {
                    let kinds = args
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| vec![s.to_string()])
                        .unwrap_or_default();
                    let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(15_000).clamp(100, 25_000);
                    let filters = parse_where_filters(&args);
                    let wait_timeout = timeout.max(Duration::from_millis(timeout_ms + 5_000));
                    let c_wait = Client::resolve(host_arg, wait_timeout, autostart).await?;
                    // Advance cursor past already-buffered events unless caller passed explicit since
                    let mut since = match args.get("since").and_then(|v| v.as_u64()) {
                        Some(s) => Some(s),
                        None => {
                            let snap = c_wait
                                .events_poll(&EventsPollRequest {
                                    since: None,
                                    kinds: vec![],
                                    wait_ms: Some(0),
                                    limit: Some(256),
                                })
                                .await?;
                            Some(snap.next_seq)
                        }
                    };
                    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
                    loop {
                        let rem_ms = deadline
                            .saturating_duration_since(tokio::time::Instant::now())
                            .as_millis() as u64;
                        if rem_ms == 0 {
                            return Ok(ToolOutput::text(serde_json::to_string(&json!({
                                "ok": false,
                                "timed_out": true,
                                "next_seq": since.unwrap_or(0)
                            }))?));
                        }
                        let resp = c_wait
                            .events_poll(&EventsPollRequest {
                                since,
                                kinds: kinds.clone(),
                                wait_ms: Some(rem_ms.min(25_000)),
                                limit: Some(64),
                            })
                            .await?;
                        since = Some(resp.next_seq);
                        if let Some(ev) = resp.events.into_iter().find(|e| event_matches_where(e, &filters)) {
                            return Ok(ToolOutput::text(serde_json::to_string(&json!({
                                "ok": true,
                                "timed_out": false,
                                "event": ev,
                                "next_seq": resp.next_seq
                            }))?));
                        }
                    }
                }
                other => Err(anyhow!("unknown world_event action {other:?}; expected kinds|tail|wait|emit")),
            }
        }
        "world_web" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .context("world_web requires 'action'")?
                .trim()
                .to_ascii_lowercase();
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            match action.as_str() {
                "dom" => {
                    let req = AxRequest {
                        query: args.get("selector").and_then(|v| v.as_str()).map(str::to_string),
                        press: None,
                        window: parse_window_id_arg(&args),
                        at: None,
                        coord_space: CoordSpace::Image,
                        coord_width: None,
                        coord_height: None,
                        limit: args.get("limit").and_then(|v| v.as_u64()).map(|v| v as usize).or(Some(80)),
                        text: true,
                    };
                    let resp = c.ax(&req).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&compact_ax_resp(&resp))?))
                }
                "eval" => {
                    let expr = args
                        .get("expr")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'eval' requires 'expr'")?;
                    let resp = c.raw_json(Method::POST, "/web/eval", Some(&json!({ "expr": expr }))).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                "click" => {
                    let selector = args
                        .get("selector")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'click' requires 'selector'")?
                        .to_string();
                    let req = RunRequest {
                        steps: vec![Step::WebClick { selector }],
                        settle_ms: 350,
                        see: false,
                        max_width: 1024,
                        quality: 78,
                        format: ImageFormatKind::Jpeg,
                        region: None,
                        cursor: false,
                        coord_space: CoordSpace::Image,
                        coord_width: None,
                        coord_height: None,
                        expect_window: None,
                        expect_app: None,
                        yield_human_ms: None,
                        continue_on_error: false,
                        ax: AxMode::Diff,
                        ax_limit: Some(48),
                    };
                    let resp = c.run(&req).await?;
                    run_resp_to_mcp(resp)
                }
                "fill" => {
                    let selector = args
                        .get("selector")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'fill' requires 'selector'")?
                        .to_string();
                    let value = args
                        .get("value")
                        .and_then(|v| v.as_str())
                        .context("world_web action:'fill' requires 'value'")?
                        .to_string();
                    let enter = args.get("enter").and_then(|v| v.as_bool()).unwrap_or(false);
                    let req = RunRequest {
                        steps: vec![Step::WebFill { selector, text: value, enter }],
                        settle_ms: 350,
                        see: false,
                        max_width: 1024,
                        quality: 78,
                        format: ImageFormatKind::Jpeg,
                        region: None,
                        cursor: false,
                        coord_space: CoordSpace::Image,
                        coord_width: None,
                        coord_height: None,
                        expect_window: None,
                        expect_app: None,
                        yield_human_ms: None,
                        continue_on_error: false,
                        ax: AxMode::Diff,
                        ax_limit: Some(48),
                    };
                    let resp = c.run(&req).await?;
                    run_resp_to_mcp(resp)
                }
                "fetch" => {
                    let url = args
                        .get("url")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .context("world_web action:'fetch' requires 'url'")?;
                    let mut payload = serde_json::Map::new();
                    payload.insert("url".into(), json!(url));
                    if let Some(m) = args.get("method").and_then(|v| v.as_str()) {
                        payload.insert("method".into(), json!(m));
                    }
                    if let Some(b) = args.get("body") {
                        payload.insert("body".into(), b.clone());
                    }
                    if let Some(h) = args.get("headers") {
                        payload.insert("headers".into(), h.clone());
                    }
                    let resp = c.browser_fetch(&Value::Object(payload)).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                "captures" => {
                    let path = match args.get("url").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                        Some(host) => format!("/captures/{}", crate::widgets::encode_query_component(host)),
                        None => "/captures".to_string(),
                    };
                    let resp = c.raw_json(Method::GET, &path, None).await?;
                    Ok(ToolOutput::text(serde_json::to_string(&resp)?))
                }
                other => Err(anyhow!("unknown world_web action {other:?}; expected dom|eval|click|fill|fetch|captures")),
            }
        }
        "world_clipboard" => {
            let text = args.get("set").and_then(|v| v.as_str()).map(str::to_string);
            let c = Client::resolve(host_arg, timeout, autostart).await?.with_display(display_arg);
            let resp = c.clipboard(&ClipboardRequest { text }).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_sh" => {
            let command = args
                .get("command")
                .and_then(|v| v.as_str())
                .context("world_sh requires 'command'")?
                .to_string();
            let cwd = args.get("cwd").and_then(|v| v.as_str()).map(str::to_string);
            let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(30_000);
            let req_timeout = Duration::from_millis(timeout_ms.clamp(1000, 300_000) + 5000);
            let c = Client::resolve(host_arg, timeout.max(req_timeout), autostart).await?.with_display(display_arg);
            let resp = c.exec(&ExecRequest { command, cwd, timeout_ms, stdin: None }).await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_write" => {
            let path = args.get("path").and_then(|v| v.as_str()).context("world_write requires 'path'")?.to_string();
            let content = args.get("content").and_then(|v| v.as_str()).context("world_write requires 'content'")?;
            let mode = match args.get("mode").and_then(|v| v.as_str()) {
                Some(m) => Some(u32::from_str_radix(m.trim_start_matches("0o"), 8).context("invalid octal mode")?),
                None => None,
            };
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path,
                    data_b64: B64.encode(content.as_bytes()),
                    mkdirs: true,
                    mode,
                })
                .await?;
            Ok(ToolOutput::text(serde_json::to_string(&resp)?))
        }
        "world_read" => {
            let path = args.get("path").and_then(|v| v.as_str()).context("world_read requires 'path'")?.to_string();
            let c = Client::resolve(host_arg, timeout, autostart).await?;
            let resp = c.fs_read(&FileReadRequest { path }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let content = String::from_utf8_lossy(&bytes).into_owned();
            Ok(ToolOutput::text(serde_json::to_string(&json!({
                "ok": true,
                "path": resp.path,
                "size": resp.size,
                "content": content
            }))?))
        }
        other => Err(anyhow!("unknown tool {other:?}")),
    }
}

