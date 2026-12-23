//! CLI handlers for world events and world mod.
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::client::Client;
use crate::types::{
    EventEmitRequest, EventsPollRequest, ModInitRequest, ModSurface, ModToggleRequest,
};
use crate::{EventsCmd, ModCmd, config, mods, ui};

fn parse_mod_surface(s: &str) -> Result<ModSurface> {
    match s.trim().to_ascii_lowercase().as_str() {
        "browser" | "web" => Ok(ModSurface::Browser),
        "event" | "os" => Ok(ModSurface::Event),
        other => bail!("invalid surface '{other}' (expected: browser or event)"),
    }
}

pub(crate) async fn handle_events(
    cmd: EventsCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    if matches!(cmd, EventsCmd::Kinds) {
        let specs = crate::events::event_kind_specs();
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "kinds": specs }))?);
            return Ok(());
        }
        ui::heading("Event Kinds");
        for s in specs {
            println!("  {}  {}", ui::bold_cyan(&s.kind), s.description);
        }
        return Ok(());
    }

    let poll_timeout = timeout.max(Duration::from_secs(35));
    let c = Client::resolve(server_arg, poll_timeout, autostart).await?;
    match cmd {
        EventsCmd::Kinds => unreachable!(),
        EventsCmd::Tail { kinds, where_filters, limit } => {
            let filters = crate::cli_parse::parse_where_filters(&where_filters)?;
            let canonical_kinds: Vec<String> = kinds.iter().map(|k| crate::events::canonical_event_kind(k)).collect();
            let resp = c
                .events_poll(&EventsPollRequest {
                    since: Some(0),
                    kinds: canonical_kinds,
                    wait_ms: Some(0),
                    limit: Some(limit.clamp(1, 500)),
                })
                .await?;
            let matched: Vec<_> = resp
                .events
                .into_iter()
                .filter(|ev| crate::cli_parse::event_matches_where(&ev.data, &filters))
                .collect();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "events": matched }))?);
            } else {
                for ev in matched {
                    println!("{}", serde_json::to_string(&ev)?);
                }
            }
            Ok(())
        }
        EventsCmd::Watch { kinds, where_filters, since, max, once } => {
            let filters = crate::cli_parse::parse_where_filters(&where_filters)?;
            let canonical_kinds: Vec<String> = kinds.iter().map(|k| crate::events::canonical_event_kind(k)).collect();
            let mut cursor = since;
            let mut printed: usize = 0;
            loop {
                let resp = c
                    .events_poll(&EventsPollRequest {
                        since: cursor,
                        kinds: canonical_kinds.clone(),
                        wait_ms: if once { Some(0) } else { Some(15_000) },
                        limit: Some(64),
                    })
                    .await?;
                for ev in resp.events {
                    cursor = Some(ev.seq);
                    if !crate::cli_parse::event_matches_where(&ev.data, &filters) {
                        continue;
                    }
                    println!("{}", serde_json::to_string(&ev)?);
                    printed += 1;
                    if let Some(m) = max {
                        if printed >= m {
                            return Ok(());
                        }
                    }
                }
                if once {
                    return Ok(());
                }
                if cursor.is_none() && resp.next_seq > 0 {
                    cursor = Some(resp.next_seq);
                }
            }
        }
        EventsCmd::Emit { kind, data, source } => {
            let parsed: serde_json::Value =
                serde_json::from_str(&data).context("--data must be valid JSON")?;
            let canonical = crate::events::canonical_event_kind(&kind);
            let resp = c.events_emit(&EventEmitRequest { kind: canonical, source, data: parsed }).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!("emitted {} {} {}", ui::dim(&format!("#{}", resp.event.seq)), ui::bold_cyan(&resp.event.kind), ui::dim(&format!("({})", resp.event.source))));
            }
            Ok(())
        }
        EventsCmd::Wait { kinds, where_filters, contains, wait_timeout } => {
            let wait_dur = crate::cli_parse::parse_duration(&wait_timeout)?;
            let filters = crate::cli_parse::parse_where_filters(&where_filters)?;
            let canonical_kinds: Vec<String> = kinds.iter().map(|k| crate::events::canonical_event_kind(k)).collect();
            let deadline = std::time::Instant::now() + wait_dur;
            let init = c
                .events_poll(&EventsPollRequest {
                    since: None,
                    kinds: vec![],
                    wait_ms: Some(0),
                    limit: Some(1),
                })
                .await?;
            let mut cursor = Some(init.next_seq);
            let needle = contains.as_deref().map(|s| s.to_lowercase());
            loop {
                let now = std::time::Instant::now();
                if now >= deadline {
                    anyhow::bail!("timed out after {}s waiting for event", wait_dur.as_secs_f64());
                }
                let rem_ms = (deadline - now).as_millis().min(15_000) as u64;
                let resp = c
                    .events_poll(&EventsPollRequest {
                        since: cursor,
                        kinds: canonical_kinds.clone(),
                        wait_ms: Some(rem_ms.max(200)),
                        limit: Some(64),
                    })
                    .await?;
                for ev in resp.events {
                    cursor = Some(ev.seq);
                    if !crate::cli_parse::event_matches_where(&ev.data, &filters) {
                        continue;
                    }
                    let raw = serde_json::to_string(&ev)?;
                    let matched = match &needle {
                        None => true,
                        Some(n) => raw.to_lowercase().contains(n),
                    };
                    if matched {
                        println!("{raw}");
                        return Ok(());
                    }
                }
                if resp.next_seq > cursor.unwrap_or(0) {
                    cursor = Some(resp.next_seq);
                }
            }
        }
    }
}

pub(crate) async fn handle_mod(
    cmd: ModCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    match cmd {
        ModCmd::ExportExtension { out, port } => {
            let dest = out.unwrap_or_else(config::browser_extension_dir);
            let path = mods::export_browser_extension(&dest, port)?;
            let token = config::load_or_create_bridge_token()?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "path": path.display().to_string(),
                        "bridge_url": format!("http://127.0.0.1:{port}"),
                        "token_path": config::bridge_token_path().display().to_string(),
                        "token": token,
                    }))?
                );
            } else {
                ui::ok_line(&format!("exported World Browser Mods extension -> {}", path.display()));
                ui::hint_line("1. Open chrome://extensions (or arc://extensions) and enable Developer Mode");
                ui::hint_line(&format!("2. Click 'Load unpacked' and select: {}", path.display()));
                ui::hint_line("3. Toggle 'Allow User Scripts' in extension details (auto-paired via config.json — no key to paste)");
            }
            Ok(())
        }
        ModCmd::BridgeToken => {
            let token = config::load_or_create_bridge_token()?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "token": token,
                        "path": config::bridge_token_path().display().to_string(),
                    })
                );
            } else {
                println!("{token}");
            }
            Ok(())
        }
        ModCmd::List => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.mods_list().await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::kv("mods_dir", &ui::dim(&resp.mods_dir));
                if let Some(b) = &resp.bridge_url {
                    ui::kv("bridge", &ui::cyan(b));
                }
                if resp.mods.is_empty() {
                    println!();
                    ui::hint_line(&format!("no mods installed — try {}", ui::cyan("world mod init my-mod --surface browser|event|hud")));
                } else {
                    println!();
                    println!(
                        "  {:<6} {:<22} {:<9} {}",
                        ui::dim("STATE"),
                        ui::dim("ID"),
                        ui::dim("SURFACE"),
                        ui::dim("NAME")
                    );
                    for m in &resp.mods {
                        let badge = if m.manifest.enabled { ui::dot_ok("on ") } else { ui::dot_off("off") };
                        let surf = format!("{:?}", m.manifest.surface).to_lowercase();
                        let surf_pad = format!("{:<9}", surf);
                        let surf_c = match m.manifest.surface {
                            ModSurface::Browser => ui::magenta(&surf_pad),
                            ModSurface::Event => ui::cyan(&surf_pad),
                        };
                        println!(
                            "  {badge} {:<22} {surf_c} {} {}",
                            ui::bold(&format!("{:<22}", m.manifest.id)),
                            m.manifest.name,
                            ui::dim(&format!("({})", m.files.join(", ")))
                        );
                    }
                }
            }
            Ok(())
        }
        ModCmd::Init { id, surface, name, urls, events, app } => {
            let surf = parse_mod_surface(&surface)?;
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c
                .mods_init(&ModInitRequest { id: id.clone(), surface: surf, name, urls, events, app })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                let p = resp.pointer("/mod/path").and_then(|v| v.as_str()).unwrap_or("");
                ui::ok_line(&format!("created {} mod {} → {}", ui::cyan(&surface), ui::bold(&id), ui::dim(p)));
            }
            Ok(())
        }
        ModCmd::Enable { id } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.mods_toggle(&ModToggleRequest { id: id.clone(), enabled: true }).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!("enabled mod {}", ui::bold(&id)));
            }
            Ok(())
        }
        ModCmd::Disable { id } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.mods_toggle(&ModToggleRequest { id: id.clone(), enabled: false }).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!("disabled mod {}", ui::bold(&id)));
            }
            Ok(())
        }
        ModCmd::Remove { id } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.mods_remove(&id).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!("removed mod {}", ui::bold(&id)));
            }
            Ok(())
        }
    }
}

