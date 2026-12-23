use std::time::Duration;

#[cfg(target_os = "macos")]
use anyhow::ensure;
use anyhow::{Context, Result, bail};

use crate::client::Client;
use crate::types::{
    EventEmitRequest, EventsPollRequest, ModInitRequest, ModSurface, ModToggleRequest,
};
use crate::{AppsCmd, ConfigCmd, EventsCmd, ModCmd, DisplaysCmd, WebhookCmd, WidgetsCmd, apps, config, mods, ui, widgets};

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

pub(crate) async fn handle_app(
    url_only: bool,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let c = Client::resolve(server_arg, timeout, autostart).await?;
    let st = c.status().await?;

    // Prefer tailnet HTTPS URL (zero tokens); fall back to authenticated local bridge URL.
    let url = if let Some(dns) = st.tailscale_dns.as_deref().filter(|s| !s.is_empty()) {
        format!("https://{dns}/")
    } else {
        let token = std::fs::read_to_string(config::bridge_token_path())
            .unwrap_or_default()
            .trim()
            .to_string();
        if token.is_empty() {
            "http://127.0.0.1:47832/".to_string()
        } else {
            format!("http://127.0.0.1:47832/?token={token}")
        }
    };

    if url_only {
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "url": url }))?);
        } else {
            println!("{url}");
        }
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        if server_arg.is_none() && std::path::Path::new("/Applications/World.app").exists() {
            let status = std::process::Command::new("open")
                .args(["-a", "/Applications/World.app"])
                .status()
                .context("launch /Applications/World.app")?;
            ensure!(status.success(), "failed to launch /Applications/World.app");
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "app": "/Applications/World.app", "url": url }))?);
            } else {
                ui::ok_line("opened World.app");
            }
            return Ok(());
        }
    }

    // Linux (or remote target): open the anti-slop Surface Host in a clean chromeless app window.
    let profile_dir = config::state_dir().join("app-profile");
    let _ = std::fs::create_dir_all(&profile_dir);
    let browsers = [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "brave-browser",
    ];
    let mut launched: Option<&str> = None;
    for bin in browsers {
        let mut cmd = std::process::Command::new(bin);
        cmd.arg(format!("--app={url}"))
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg("--class=WorldApp")
            .arg("--window-size=1120,720")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if cmd.spawn().is_ok() {
            launched = Some(bin);
            break;
        }
    }

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": launched.is_some(),
                "browser": launched,
                "url": url,
            }))?
        );
    } else if let Some(b) = launched {
        ui::ok_line(&format!("opened World Surface Host ({b})"));
        ui::kv("URL", &ui::cyan(&url));
    } else {
        println!("{url}");
    }
    Ok(())
}

pub(crate) fn handle_apps(cmd: AppsCmd, json_mode: bool) -> Result<()> {
    match cmd {
        AppsCmd::Dir => {
            let dir = apps::apps_dir();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "dir": dir.display().to_string() }))?);
            } else {
                println!("{}", dir.display());
            }
            Ok(())
        }
        AppsCmd::List => {
            let list = apps::list_apps()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "apps_dir": apps::apps_dir().display().to_string(),
                    "apps": list,
                }))?);
            } else if list.is_empty() {
                ui::kv("Apps", &ui::dim("none"));
                ui::next_step("Create an app", "world apps init <id>");
            } else {
                for a in &list {
                    let dir = apps::app_dir(&a.id).map(|p| p.display().to_string()).unwrap_or_default();
                    println!("  {:<22} {}  {}", ui::bold(&a.id), a.title, ui::dim(&dir));
                }
            }
            Ok(())
        }
        AppsCmd::Init { id, title, description } => {
            let (manifest, dir) = apps::init_app(&id, title.as_deref(), description.as_deref())?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "app": manifest, "path": dir.display().to_string() }))?);
            } else {
                ui::ok_line(&format!("created app {} at {}", ui::bold(&manifest.id), dir.display()));
            }
            Ok(())
        }
        AppsCmd::Fork { from, to } => {
            let (manifest, dir) = apps::fork_app(&from, &to, None)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "app": manifest, "path": dir.display().to_string() }))?);
            } else {
                ui::ok_line(&format!("forked {} -> {} ({})", ui::bold(&from), ui::bold(&manifest.id), dir.display()));
            }
            Ok(())
        }
        AppsCmd::Checkpoint { id, message } => {
            let res = apps::checkpoint_app(&id, &message)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                let commit = res.get("commit").and_then(|v| v.as_str()).unwrap_or("ok");
                ui::ok_line(&format!("checkpoint {} ({})", ui::bold(&id), ui::dim(commit)));
            }
            Ok(())
        }
        AppsCmd::Undo { id } => {
            let summary = apps::undo_app(&id)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                let msg = summary.get("action").and_then(|v| v.as_str()).unwrap_or("reverted");
                ui::ok_line(&format!("undid {}: {msg}", ui::bold(&id)));
            }
            Ok(())
        }
        AppsCmd::History { id, limit } => {
            let commits = apps::app_history(&id, limit)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "commits": commits }))?);
            } else if commits.is_empty() {
                ui::kv("History", &ui::dim("no commits yet"));
            } else {
                for c in commits {
                    let hash = c.get("commit").and_then(|v| v.as_str()).unwrap_or("?");
                    let msg = c.get("message").and_then(|v| v.as_str()).unwrap_or("");
                    let ts = c.get("ts").and_then(|v| v.as_u64()).unwrap_or(0);
                    println!("  {}  {}  {}", ui::cyan(hash), msg, ui::dim(&ts.to_string()));
                }
            }
            Ok(())
        }
        AppsCmd::Remove { id } => {
            let removed = apps::remove_app(&id)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "removed": removed }))?);
            } else if removed {
                ui::ok_line(&format!("removed app {}", ui::bold(&id)));
            } else {
                ui::kv("App", &ui::dim(&format!("{id} not found")));
            }
            Ok(())
        }
    }
}

pub(crate) fn handle_webhook(cmd: WebhookCmd, json_mode: bool) -> Result<()> {
    match cmd {
        WebhookCmd::List => {
            let list = apps::list_webhooks()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "webhooks": list }))?);
            } else if list.is_empty() {
                ui::kv("Webhooks", &ui::dim("none"));
            } else {
                for h in list {
                    println!("  {}  {}  {}", ui::bold(&h.id), h.url, ui::dim(&h.events.join(",")));
                }
            }
            Ok(())
        }
        WebhookCmd::Add { url, events } => {
            let hook = apps::add_webhook(&url, events)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "webhook": hook }))?);
            } else {
                ui::ok_line(&format!("registered webhook {} -> {}", ui::bold(&hook.id), hook.url));
            }
            Ok(())
        }
        WebhookCmd::Remove { id } => {
            let removed = apps::remove_webhook(&id)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "removed": removed }))?);
            } else if removed {
                ui::ok_line(&format!("removed webhook {}", ui::bold(&id)));
            } else {
                ui::kv("Webhook", &ui::dim(&format!("{id} not found")));
            }
            Ok(())
        }
    }
}

pub(crate) async fn handle_approve(
    action: String,
    app: Option<String>,
    detail: String,
    timeout_secs: u64,
    no_wait: bool,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let parsed_detail: serde_json::Value =
        serde_json::from_str(&detail).context("--detail must be valid JSON")?;
    let rec = apps::create_approval(app, action, parsed_detail, Some("cli".to_string()))?;
    let poll_timeout = timeout.max(Duration::from_secs(35));
    let c = Client::resolve(server_arg, poll_timeout, autostart).await?;
    let _ = c
        .events_emit(&EventEmitRequest {
            kind: "approval_requested".to_string(),
            source: Some("cli".to_string()),
            data: serde_json::to_value(&rec).unwrap_or_default(),
        })
        .await;
    apps::dispatch_webhooks("approval", serde_json::to_value(&rec).unwrap_or_default());

    if no_wait {
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "approval": rec }))?);
        } else {
            ui::ok_line(&format!("approval requested {} — {}", ui::bold(&rec.id), rec.action));
        }
        return Ok(());
    }

    if !json_mode {
        eprintln!("  {} waiting for approval {} ({})", ui::dim("●"), ui::bold(&rec.id), rec.action);
    }

    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
    let init = c
        .events_poll(&EventsPollRequest {
            since: None,
            kinds: vec![],
            wait_ms: Some(0),
            limit: Some(1),
        })
        .await?;
    let mut cursor = Some(init.next_seq);

    loop {
        // Also check disk directly in case approval happened before poll cursor
        if let Ok(list) = apps::list_approvals(false) {
            if let Some(found) = list.into_iter().find(|a| a.id == rec.id && a.status != "pending") {
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": found.status == "approved", "approval": found }))?);
                } else if found.status == "approved" {
                    ui::ok_line(&format!("approved {}", ui::bold(&found.id)));
                } else {
                    anyhow::bail!("denied approval {} ({})", found.id, found.action);
                }
                if found.status != "approved" {
                    anyhow::bail!("approval denied");
                }
                return Ok(());
            }
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            anyhow::bail!("timed out after {timeout_secs}s waiting for approval {}", rec.id);
        }
        let rem_ms = (deadline - now).as_millis().min(10_000) as u64;
        let resp = c
            .events_poll(&EventsPollRequest {
                since: cursor,
                kinds: vec!["approval_decided".to_string()],
                wait_ms: Some(rem_ms.max(250)),
                limit: Some(32),
            })
            .await?;
        for ev in resp.events {
            cursor = Some(ev.seq);
            if ev.data.get("id").and_then(|v| v.as_str()) == Some(rec.id.as_str()) {
                let status = ev.data.get("status").and_then(|v| v.as_str()).unwrap_or("denied");
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": status == "approved", "approval": ev.data }))?);
                } else if status == "approved" {
                    ui::ok_line(&format!("approved {}", ui::bold(&rec.id)));
                }
                if status != "approved" {
                    anyhow::bail!("approval {} denied", rec.id);
                }
                return Ok(());
            }
        }
        if resp.next_seq > cursor.unwrap_or(0) {
            cursor = Some(resp.next_seq);
        }
    }
}

pub(crate) fn handle_captures(limit: usize, id: Option<String>, host: Option<String>, json_mode: bool) -> Result<()> {
    let mut list = apps::list_api_captures(limit.max(100))?;
    if let Some(h) = host {
        let needle = h.to_lowercase();
        list.retain(|c| c.host.to_lowercase().contains(&needle) || c.id.to_lowercase().contains(&needle));
    }
    if let Some(target) = id {
        let needle = target.to_lowercase();
        let found = list.into_iter().find(|c| c.id.to_lowercase() == needle || c.host.to_lowercase() == needle);
        match found {
            Some(cap) => {
                println!("{}", serde_json::to_string_pretty(&cap)?);
                return Ok(());
            }
            None => anyhow::bail!("capture '{target}' not found"),
        }
    }
    let trimmed: Vec<_> = list.into_iter().take(limit).collect();
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "captures": trimmed }))?);
    } else if trimmed.is_empty() {
        ui::kv("Captures", &ui::dim("none yet — browse any site with the World Chrome extension loaded"));
    } else {
        for c in trimmed {
            println!(
                "  {}  {}  {}",
                ui::bold(&c.id),
                ui::bold_cyan(&c.host),
                ui::dim(&format!("{} endpoints", c.endpoints.len()))
            );
        }
    }
    Ok(())
}

pub(crate) async fn handle_browser_fetch(
    url: String,
    method: String,
    body: Option<String>,
    headers: Vec<String>,
    host_match: Option<String>,
    timeout_ms: u64,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let eff_timeout = timeout.max(Duration::from_millis(timeout_ms + 5000));
    let c = Client::resolve(server_arg, eff_timeout, autostart).await?;
    let mut hdr_map = serde_json::Map::new();
    for h in headers {
        if let Some((k, v)) = h.split_once(':') {
            hdr_map.insert(k.trim().to_string(), serde_json::Value::String(v.trim().to_string()));
        }
    }
    let payload = serde_json::json!({
        "url": url,
        "method": method.to_uppercase(),
        "headers": hdr_map,
        "body": body,
        "host_match": host_match,
        "timeout_ms": timeout_ms,
    });
    let resp = c.browser_fetch(&payload).await?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&resp)?);
    } else if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        let st = resp.get("status").and_then(|v| v.as_u64()).unwrap_or(200);
        ui::ok_line(&format!("HTTP {st} {}", ui::bold(&url)));
        if let Some(j) = resp.get("json").filter(|v| !v.is_null()) {
            println!("{}", serde_json::to_string_pretty(j)?);
        } else if let Some(b) = resp.get("body").and_then(|v| v.as_str()) {
            println!("{b}");
        }
    } else {
        let err = resp.get("error").and_then(|v| v.as_str()).unwrap_or("browser fetch failed");
        anyhow::bail!("{err}");
    }
    Ok(())
}

const STARTER_CONFIG_JS: &str = r#"// World configuration (~/.world/config.js)
// Edit directly or ask your agent to customize keybinds, theme, or custom ⌘K commands.
// Reload live from World.app → Settings → Shortcuts → Reload.

const world = require("@world/config");

// Optional: override theme ("default" | "nord" | "solarized" | "everforest" | "dracula" | "monochrome")
// and appearance ("system" | "dark" | "light"):
// world.theme("default", "system");

// Override any shortcut ("cmd+k", "cmd+\\", "cmd+shift+o", "cmd+,", "ctrl+space", etc.)
world.keybinds({
  "palette.global": "cmd+shift+k",
  "palette.summon": "cmd+shift+\\",
  "palette.local": "cmd+k",
  "sidebar.toggle": "cmd+\\",
  "space.popout": "cmd+shift+o",
  "settings.open": "cmd+,",
});

// Register custom commands in ⌘K:
//   actions: "open_app:<id>" | "ask:<prompt>" | "open_url:<url>" | "reload"
// world.command("daily-brief", "Daily Brief", "ask:Summarize my open triage items and calendar");
"#;

pub(crate) fn handle_config(cmd: Option<ConfigCmd>, json_mode: bool) -> Result<()> {
    let root = config::world_dir();
    let cfg_js = config::user_config_path();
    let settings_json = config::settings_path();

    match cmd.unwrap_or(ConfigCmd::Show) {
        ConfigCmd::Path => {
            let payload = serde_json::json!({
                "world_home": root.display().to_string(),
                "config_js": cfg_js.display().to_string(),
                "settings_json": settings_json.display().to_string(),
                "hosts_json": config::hosts_path().display().to_string(),
                "apps_dir": apps::apps_dir().display().to_string(),
                "state_dir": apps::state_dir().display().to_string(),
                "mods_dir": mods::mods_dir().display().to_string(),
                "captures_dir": root.join("captures").display().to_string(),
                "browser_extension_dir": config::browser_extension_dir().display().to_string(),
                "runtime_dir": config::runtime_dir().display().to_string(),
            });
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                ui::heading("World Paths (~/.world/)");
                for (k, v) in payload.as_object().unwrap() {
                    ui::kv(k, v.as_str().unwrap_or(""));
                }
            }
        }
        ConfigCmd::Init => {
            std::fs::create_dir_all(&root)?;
            let created = if !cfg_js.exists() {
                std::fs::write(&cfg_js, STARTER_CONFIG_JS)?;
                true
            } else {
                false
            };
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "created": created,
                    "path": cfg_js.display().to_string(),
                }))?);
            } else if created {
                ui::ok_line(&format!("created {}", cfg_js.display()));
            } else {
                ui::ok_line(&format!("already exists: {}", cfg_js.display()));
            }
        }
        ConfigCmd::Show => {
            let cfg_src = std::fs::read_to_string(&cfg_js).ok();
            let settings_val: Option<serde_json::Value> = std::fs::read_to_string(&settings_json)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "world_home": root.display().to_string(),
                    "config_js_path": cfg_js.display().to_string(),
                    "config_js": cfg_src,
                    "settings_json_path": settings_json.display().to_string(),
                    "settings": settings_val,
                }))?);
            } else {
                ui::heading("World Configuration");
                ui::kv("home", &root.display().to_string());
                ui::kv("config.js", &cfg_js.display().to_string());
                ui::kv("settings.json", &settings_json.display().to_string());
                if let Some(val) = settings_val {
                    println!("\n# settings.json\n{}", serde_json::to_string_pretty(&val)?);
                }
                if let Some(src) = cfg_src {
                    println!("\n# config.js\n{src}");
                } else {
                    println!("\n(config.js not yet created — run 'world config init')");
                }
            }
        }
        ConfigCmd::Theme { theme, mode } => {
            std::fs::create_dir_all(&root)?;
            let mut val: serde_json::Value = std::fs::read_to_string(&settings_json)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            let obj = val.as_object_mut().context("settings.json must be a JSON object")?;
            if let Some(t) = theme {
                let canonical = match t.trim().to_lowercase().as_str() {
                    "default" | "obsidian" => "Obsidian",
                    "nord" | "abyssal" => "Abyssal",
                    "solarized" | "amber" => "Amber",
                    "everforest" | "emerald" => "Emerald",
                    "dracula" | "dusk" => "Dusk",
                    "monochrome" | "paper" => "Paper",
                    other => anyhow::bail!(
                        "unknown theme '{other}' (expected: default, nord, solarized, everforest, dracula, monochrome)"
                    ),
                };
                obj.insert("theme".to_string(), serde_json::Value::String(canonical.to_string()));
            }
            if let Some(m) = mode {
                let canonical = match m.trim().to_lowercase().as_str() {
                    "system" => "System",
                    "dark" => "Dark",
                    "light" => "Light",
                    other => anyhow::bail!("unknown mode '{other}' (expected: system, dark, light)"),
                };
                obj.insert("appearance".to_string(), serde_json::Value::String(canonical.to_string()));
            }
            std::fs::write(&settings_json, serde_json::to_string_pretty(&val)?)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "path": settings_json.display().to_string(),
                    "settings": val,
                }))?);
            } else {
                ui::ok_line(&format!("updated {}", settings_json.display()));
            }
        }
        ConfigCmd::Open => {
            if !cfg_js.exists() {
                std::fs::create_dir_all(&root)?;
                std::fs::write(&cfg_js, STARTER_CONFIG_JS)?;
            }
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&cfg_js).spawn();
            #[cfg(not(target_os = "macos"))]
            let _ = std::process::Command::new("xdg-open").arg(&cfg_js).spawn();
            ui::ok_line(&format!("opened {}", cfg_js.display()));
        }
    }
    Ok(())
}

pub(crate) async fn handle_displays(
    cmd: DisplaysCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let c = Client::resolve(server_arg, timeout, autostart).await?;
    use hyper::Method;
    match cmd {
        DisplaysCmd::List => {
            let v = c.raw_json(Method::GET, "/displays", None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let list = v.get("displays").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            if list.is_empty() {
                println!("{} no virtual agent displays active — run `world displays create`", ui::dim("·"));
                return Ok(());
            }
            ui::heading("Virtual Agent Displays");
            for d in list {
                let id = d.get("id").and_then(|x| x.as_str()).unwrap_or("-");
                let name = d.get("name").and_then(|x| x.as_str()).unwrap_or("-");
                let disp = d.get("display").and_then(|x| x.as_str()).unwrap_or("-");
                let w = d.get("width").and_then(|x| x.as_u64()).unwrap_or(0);
                let h = d.get("height").and_then(|x| x.as_u64()).unwrap_or(0);
                let ctrl = d.get("control").and_then(|x| x.as_str()).unwrap_or("agent");
                let badge = if ctrl == "human" { ui::yellow("HUMAN TAKEOVER") } else { ui::green("agent") };
                println!("  {}  {}  {}  {}x{}  [{}]", ui::bold(id), name, ui::cyan(disp), w, h, badge);
            }
        }
        DisplaysCmd::Create { name, width, height, allow_domains, approve_actions, redact_secrets } => {
            let payload = serde_json::json!({
                "name": name, "width": width, "height": height,
                "allow_domains": allow_domains, "approve_actions": approve_actions, "redact_secrets": redact_secrets,
            });
            let v = c.raw_json(Method::POST, "/displays", Some(&payload)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if let Some(d) = v.get("display") {
                ui::ok_line(&format!(
                    "created virtual display {} ({}, {}x{}, backend={})",
                    d.get("id").and_then(|x| x.as_str()).unwrap_or("-"),
                    d.get("display").and_then(|x| x.as_str()).unwrap_or("-"),
                    d.get("width").and_then(|x| x.as_u64()).unwrap_or(0),
                    d.get("height").and_then(|x| x.as_u64()).unwrap_or(0),
                    d.get("backend").and_then(|x| x.as_str()).unwrap_or("-"),
                ));
            }
        }
        DisplaysCmd::Open { id, target } => {
            let v = c.raw_json(Method::POST, &format!("/displays/{id}/open"), Some(&serde_json::json!({ "target": target }))).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("launched in {id} (pid={})", v.get("pid").and_then(|x| x.as_u64()).unwrap_or(0)));
            }
        }
        DisplaysCmd::See { id, max_width: _, out } => {
            let v = c.raw_json(Method::GET, &format!("/displays/{id}/frame.json"), None).await?;
            let b64 = v.get("image_b64").and_then(|x| x.as_str()).unwrap_or("");
            let path = crate::cli_parse::save_image(b64, crate::types::ImageFormatKind::Jpeg, out)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "id": id,
                    "path": path.display().to_string(),
                    "width": v.get("width"),
                    "height": v.get("height"),
                }))?);
            } else {
                ui::ok_line(&format!("captured {id} -> {}", path.display()));
            }
        }
        DisplaysCmd::Input { id, op, x, y, text, key, dy, human } => {
            let payload = serde_json::json!({ "op": op, "x": x, "y": y, "text": text, "key": key, "dy": dy, "human": human });
            let v = c.raw_json(Method::POST, &format!("/displays/{id}/input"), Some(&payload)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("sent {op} to {id}"));
            }
        }
        DisplaysCmd::Record { cmd } => {
            return crate::cli::record_cmd::handle_record(&c, cmd, json_mode).await;
        }
        DisplaysCmd::Takeover { ref id } | DisplaysCmd::Handback { ref id } => {
            let is_takeover = matches!(cmd, DisplaysCmd::Takeover { .. });
            let ep = if is_takeover { "takeover" } else { "handback" };
            let v = c.raw_json(Method::POST, &format!("/displays/{id}/{ep}"), Some(&serde_json::json!({}))).await?;
            if json_mode { println!("{}", serde_json::to_string_pretty(&v)?); }
            else if is_takeover { ui::ok_line(&format!("human takeover active on {id} (agent input paused)")); }
            else { ui::ok_line(&format!("handed control of {id} back to agent")); }
        }
        DisplaysCmd::Destroy { id } => {
            let v = c.raw_json(Method::DELETE, &format!("/displays/{id}"), None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("destroyed virtual display {id}"));
            }
        }
    }
    Ok(())
}

pub(crate) async fn handle_widgets(
    cmd: WidgetsCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    if matches!(cmd, WidgetsCmd::Schema) {
        let schema = widgets::widget_schema_json();
        println!("{}", serde_json::to_string_pretty(&schema)?);
        return Ok(());
    }
    let c = Client::resolve(server_arg, timeout, autostart).await?;
    use hyper::Method;
    match cmd {
        WidgetsCmd::Schema => unreachable!(),
        WidgetsCmd::List => {
            let v = c.raw_json(Method::GET, "/widgets", None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let list = v.get("widgets").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            if list.is_empty() {
                println!("{} no widgets yet — run `world widgets set <id> --json '{{...}}'`", ui::dim("·"));
                return Ok(());
            }
            ui::heading("Widgets");
            for w in list {
                let id = w.get("id").and_then(|x| x.as_str()).unwrap_or("-");
                let title = w.get("title").and_then(|x| x.as_str()).unwrap_or("-");
                let items = w.get("items").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                let actions = w.get("actions").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                println!(
                    "  {}  {}  {}",
                    ui::bold(id),
                    title,
                    ui::dim(&format!("{items} items · {actions} actions")),
                );
            }
        }
        WidgetsCmd::Set { id, spec, widget_json, json_output, preview, dry_run } => {
            widgets::validate_widget_id(&id)?;
            let raw = match (spec, widget_json) {
                (Some(s), _) => crate::cli_parse::read_spec_arg(s.as_str())?,
                (None, Some(s)) => crate::cli_parse::read_spec_arg(s.as_str())?,
                (None, None) => crate::cli_parse::read_spec_arg("-")?,
            };
            let payload: serde_json::Value =
                serde_json::from_str(&raw).context("widget spec must be valid JSON")?;
            let req: widgets::UpsertWidgetRequest = serde_json::from_value(payload.clone())
                .context("widget spec does not match UpsertWidgetRequest schema — run world widget schema")?;
            let preview_spec = widgets::WidgetSpec {
                id: id.clone(),
                title: req.title,
                subtitle: req.subtitle,
                icon: req.icon,
                accent: req.accent,
                sizes: req.sizes.unwrap_or_else(|| vec![widgets::WidgetSize::Medium]),
                refresh_secs: req.refresh_secs,
                items: req.items,
                actions: req.actions,
                open_target: req.open_target,
                notify: req.notify,
                updated_at_ms: 0,
            };
            let warnings = widgets::validate_widget_spec(&preview_spec);
            if preview {
                println!("{}", widgets::render_widget_ascii_preview(&preview_spec));
            }
            if dry_run {
                if json_output || json_mode {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "dry_run": true,
                        "id": id,
                        "warnings": warnings,
                    }))?);
                } else if !preview {
                    ui::ok_line(&format!("validated widget {} ({} warning(s))", ui::bold(&id), warnings.len()));
                    for w in &warnings {
                        println!("  {} {w}", ui::yellow("warning:"));
                    }
                }
                return Ok(());
            }
            let v = c.raw_json(Method::PUT, &format!("/widgets/{id}"), Some(&payload)).await?;
            if json_output || json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let title = v
                    .get("widget")
                    .and_then(|w| w.get("title"))
                    .and_then(|t| t.as_str())
                    .unwrap_or(&id);
                ui::ok_line(&format!("saved widget {} ({})", ui::bold(&id), title));
                for w in &warnings {
                    println!("  {} {w}", ui::yellow("warning:"));
                }
            }
        }
        WidgetsCmd::Get { id } => {
            widgets::validate_widget_id(&id)?;
            let v = c.raw_json(Method::GET, &format!("/widgets/{id}"), None).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        WidgetsCmd::Rm { id } => {
            widgets::validate_widget_id(&id)?;
            let v = c.raw_json(Method::DELETE, &format!("/widgets/{id}"), None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let removed = v.get("removed").and_then(|b| b.as_bool()).unwrap_or(false);
                if removed {
                    ui::ok_line(&format!("removed widget {}", ui::bold(&id)));
                } else {
                    println!("{} widget '{}' not found", ui::dim("·"), id);
                }
            }
        }
        WidgetsCmd::Action { id, action_id, payload } => {
            widgets::validate_widget_id(&id)?;
            let parsed_payload = match payload {
                Some(p) => Some(serde_json::from_str::<serde_json::Value>(&p).context("--payload must be valid JSON")?),
                None => None,
            };
            let body = serde_json::json!({
                "action_id": action_id,
                "payload": parsed_payload,
                "device": "cli",
            });
            let v = c.raw_json(Method::POST, &format!("/widgets/{id}/action"), Some(&body)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("triggered {} on widget {}", ui::bold(&action_id), ui::bold(&id)));
            }
        }
    }
    Ok(())
}

pub(crate) async fn handle_pair(
    url_override: Option<String>,
    name_override: Option<String>,
    no_qr: bool,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let c = Client::resolve(server_arg, timeout, autostart).await?;
    let st = c.status().await?;

    let display_name = name_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| st.hostname.clone());

    let (server_url, transport) = if let Some(u) = url_override.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        (u, "custom")
    } else if let Some(ts_url) = st.tailscale_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (ts_url.to_string(), "tailscale")
    } else if let Some(dns) = st.tailscale_dns.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (format!("https://{}", dns.trim_end_matches('.')), "tailscale")
    } else if let Some(ip) = st.tailscale_ip.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (format!("http://{ip}:{}", crate::types::DEFAULT_PORT), "tailscale-ip")
    } else {
        (format!("http://127.0.0.1:{}", crate::types::DEFAULT_BRIDGE_PORT), "local")
    };

    let pair_url = widgets::build_pair_url(&server_url, &display_name);
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "name": display_name,
                "server_url": server_url,
                "transport": transport,
                "pair_url": pair_url,
            }))?
        );
        return Ok(());
    }

    ui::heading("Pair World for iOS");
    println!("  {}  {}", ui::dim("Server:"), ui::bold(&display_name));
    println!("  {}     {}", ui::dim("URL:"), ui::cyan(&server_url));
    println!("  {}    {}", ui::dim("Link:"), pair_url);
    if transport == "local" {
        println!(
            "  {}  Tailscale is off on this server — turn it on (`world server tailscale on`) or pass `--url` so your iPhone can reach it.",
            ui::yellow("Note:"),
        );
    }
    if !no_qr {
        println!();
        let qr = widgets::render_terminal_qr(&pair_url)?;
        for line in qr.lines() {
            println!("  {line}");
        }
        println!("  {}", ui::dim("Scan with your iPhone camera or the World iOS app."));
    }
    Ok(())
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

