//! CLI handlers for desktop CUA commands (status, see, windows, sh, open, focus,
//! click, move, drag, scroll, key, type, paste, clipboard, ax, run, and legacy file aliases).
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};

use crate::cli_parse::*;
use crate::cli_v05::truncate;
use crate::client::Client;
use crate::types::{self, *};
use crate::ui;
use super::commands::Command;
use super::hosts_cmd::handle_hosts;
use super::subcommands::HostsCmd;

pub(crate) async fn handle_desktop(
    cmd: Command,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    match cmd {
        Command::Status => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let st = c.status().await?;
            print_status(&c, &st, json_mode)?;
            Ok(())
        }
        Command::See { out, max_width, quality, format, region, windows, cursor, ax, ax_limit } => {
            let region = region.as_deref().map(parse_region).transpose()?;
            let fmt = parse_image_format(format.as_deref(), out.as_ref())?;
            let ax_mode = parse_ax_mode_flag(ax.as_deref())?;
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.see(&SeeRequest { max_width, quality, format: fmt, region, windows, cursor, ax: ax_mode, ax_limit }).await?;
            let path = save_image(&resp.jpeg_b64, resp.format, out)?;
            if json_mode {
                let mut v = serde_json::to_value(&resp)?;
                if let Some(obj) = v.as_object_mut() {
                    obj.remove("jpeg_b64");
                    obj.insert("image_path".into(), serde_json::Value::String(path.display().to_string()));
                }
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let fmt_label = match resp.format {
                    ImageFormatKind::Png => "PNG",
                    ImageFormatKind::Jpeg => "JPEG",
                };
                ui::kv(
                    "image",
                    &format!(
                        "{} {}",
                        ui::cyan(&path.display().to_string()),
                        ui::dim(&format!(
                            "({}x{} {fmt_label} · coords 0..{}×0..{} · {}ms)",
                            resp.width, resp.height, resp.screen.0, resp.screen.1, resp.elapsed_ms
                        ))
                    ),
                );
                ui::kv("active", &fmt_active(&resp.active));
                ui::kv("pointer", &fmt_pointer(&resp.pointer));
                if !resp.windows.is_empty() {
                    ui::kv("windows", &ui::dim(&format!("{}", resp.windows.len())));
                    for w in &resp.windows {
                        let mark = if w.active { ui::bold_cyan("●") } else { ui::dim("·") };
                        let app_s = if w.active { ui::bold(&format!("{:<20}", truncate(&w.app, 20))) } else { ui::cyan(&format!("{:<20}", truncate(&w.app, 20))) };
                        let bounds = ui::dim(&format!("{}x{}@{},{}", w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y));
                        println!("  {mark} {:<8} {app_s} {:<44} {bounds}", ui::dim(&w.id.to_string()), truncate(&w.title, 44));
                    }
                }
            }
            Ok(())
        }
        Command::Windows => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.windows().await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::kv("screen", &format!("{}×{}", resp.screen.0, resp.screen.1));
                ui::kv("active", &fmt_active(&resp.active));
                ui::kv("pointer", &fmt_pointer(&resp.pointer));
                if !resp.windows.is_empty() {
                    println!();
                    println!(
                        "  {} {:<8} {:<20} {:<48} {}",
                        " ",
                        ui::dim("ID"),
                        ui::dim("APP"),
                        ui::dim("TITLE"),
                        ui::dim("BOUNDS")
                    );
                    for w in &resp.windows {
                        let mark = if w.active { ui::bold_cyan("●") } else { ui::dim("·") };
                        let id_s = ui::dim(&format!("{:<8}", w.id));
                        let app_raw = format!("{:<20}", truncate(&w.app, 20));
                        let app_s = if w.active { ui::bold(&app_raw) } else { ui::cyan(&app_raw) };
                        let title_s = format!("{:<48}", truncate(&w.title, 48));
                        let bounds = ui::dim(&format!("{}x{}@{},{}", w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y));
                        println!("  {mark} {id_s} {app_s} {title_s} {bounds}");
                    }
                }
            }
            Ok(())
        }
        Command::Sh { command, cwd, timeout_ms } => {
            let cmd_str = match command {
                Some(s) if s != "-" => s,
                _ => {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                }
            };
            let req_timeout = Duration::from_millis(timeout_ms.clamp(1000, 300_000) + 5000);
            let c = Client::resolve(server_arg, timeout.max(req_timeout), autostart).await?;
            let resp = c.exec(&ExecRequest { command: cmd_str, cwd, timeout_ms, stdin: None }).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                if !resp.stdout.is_empty() {
                    print!("{}", resp.stdout);
                }
                if !resp.stderr.is_empty() {
                    eprint!("{}", resp.stderr);
                }
            }
            if !resp.ok {
                std::process::exit(if resp.exit_code > 0 { resp.exit_code } else { 1 });
            }
            Ok(())
        }
        Command::Push { local, remote } => {
            let bytes = std::fs::read(&local)
                .with_context(|| format!("failed to read local file {}", local.display()))?;
            ensure!(
                bytes.len() <= MAX_TRANSFER_BYTES,
                "local file {} exceeds {} MiB transfer limit",
                local.display(),
                MAX_TRANSFER_BYTES / (1024 * 1024)
            );
            let mode = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::metadata(&local).ok().map(|m| m.permissions().mode() & 0o777)
                }
                #[cfg(not(unix))]
                { None }
            };
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path: remote,
                    data_b64: B64.encode(&bytes),
                    mkdirs: true,
                    mode,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("pushed {} -> {} ({} bytes)", local.display(), resp.path, resp.size);
            }
            Ok(())
        }
        Command::Pull { remote, local } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.fs_read(&FileReadRequest { path: remote.clone() }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let dst = match local {
                Some(p) => p,
                None => {
                    let name = std::path::Path::new(&resp.path)
                        .file_name()
                        .context("cannot infer local filename")?;
                    PathBuf::from(name)
                }
            };
            if let Some(parent) = dst.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::write(&dst, &bytes)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "remote": resp.path,
                        "local": dst.display().to_string(),
                        "size": resp.size,
                    }))?
                );
            } else {
                println!("pulled {} -> {} ({} bytes)", resp.path, dst.display(), resp.size);
            }
            Ok(())
        }
        Command::Write { remote, content, mode } => {
            let text = match content {
                Some(s) => s,
                None => {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                }
            };
            let bytes = text.as_bytes();
            ensure!(
                bytes.len() <= MAX_TRANSFER_BYTES,
                "content exceeds {} MiB transfer limit",
                MAX_TRANSFER_BYTES / (1024 * 1024)
            );
            let parsed_mode = match mode {
                Some(m) => Some(u32::from_str_radix(m.trim_start_matches("0o"), 8).context("invalid octal --mode")?),
                None => None,
            };
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path: remote,
                    data_b64: B64.encode(bytes),
                    mkdirs: true,
                    mode: parsed_mode,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("wrote {} ({} bytes)", resp.path, resp.size);
            }
            Ok(())
        }
        Command::Read { remote } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.fs_read(&FileReadRequest { path: remote }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let content = String::from_utf8_lossy(&bytes).into_owned();
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "path": resp.path,
                        "size": resp.size,
                        "content": content,
                    }))?
                );
            } else {
                print!("{content}");
            }
            Ok(())
        }
        Command::Use { label } => handle_hosts(HostsCmd::Default { label }, json_mode).await,
        Command::Open { target, wait, app, timeout_ms, settle, see, max_width, cursor, out } => {
            if see {
                let mut req = default_run_req(
                    vec![Step::Open { target, wait, app, timeout_ms }],
                    settle,
                    true,
                    out.as_ref(),
                );
                req.max_width = max_width;
                req.cursor = cursor;
                let c = Client::resolve(server_arg, timeout.max(req.estimated_timeout()), autostart).await?;
                let resp = c.run(&req).await?;
                return print_run_outcome(&resp, out, json_mode);
            }
            let open_req = OpenRequest { target, wait, app, timeout_ms };
            let c = Client::resolve(server_arg, timeout.max(open_req.estimated_timeout()), autostart).await?;
            let resp = c.open(&open_req).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("{}", resp["note"].as_str().unwrap_or("ok"));
            }
            Ok(())
        }
        Command::Focus { target, see, max_width, cursor, out } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let (id, query) = match target.trim().parse::<u32>() {
                Ok(id) => (Some(id), None),
                Err(_) => (None, Some(target)),
            };
            if see {
                let mut req = default_run_req(vec![Step::Focus { id, query }], 250, true, out.as_ref());
                req.max_width = max_width;
                req.cursor = cursor;
                let resp = c.run(&req).await?;
                return print_run_outcome(&resp, out, json_mode);
            }
            let resp = c.focus(&FocusRequest { id, query }).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("active: {}", fmt_active(&resp.active));
            }
            Ok(())
        }
        Command::Click { x, y, right, middle, double, triple, count, gap, modifiers, coord_space, settle, see, cursor, out } => {
            let button = if right { 3 } else if middle { 2 } else { 1 };
            let clicks = if triple { 3 } else if double { 2 } else { 1 };
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let mut req = default_run_req(
                vec![Step::Click { x: Some(x), y: Some(y), text: None, id: None, window: None, button, clicks, count, gap_ms: gap, modifiers }],
                settle,
                see,
                out.as_ref(),
            );
            req.cursor = cursor;
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Move { x, y, coord_space, instant } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let mut req = default_run_req(vec![Step::Move { x, y, instant }], 0, false, None);
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, None, json_mode)
        }
        Command::Drag { x1, y1, x2, y2, right, ms, count, gap, modifiers, coord_space, settle, see, cursor, out } => {
            let button = if right { 3 } else { 1 };
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let mut req = default_run_req(
                vec![Step::Drag { x1, y1, x2, y2, button, ms, count, gap_ms: gap, modifiers }],
                settle,
                see,
                out.as_ref(),
            );
            req.cursor = cursor;
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Scroll { x, y, dy, dx, modifiers, coord_space, settle, see, cursor, out } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let mut req = default_run_req(
                vec![Step::Scroll { x: Some(x), y: Some(y), dx, dy, modifiers }],
                settle,
                see,
                out.as_ref(),
            );
            req.cursor = cursor;
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Key { combo, count, settle, see, out } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::Key { combo, count }], settle, see, out.as_ref()))
                .await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::KeyHold { key, ms } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::KeyHold { key, ms }], 0, false, None))
                .await?;
            print_run_outcome(&resp, None, json_mode)
        }
        Command::Type { text, enter, settle, see, out } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::Type { text, enter }], settle, see, out.as_ref()))
                .await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Paste { text, enter, settle, see, out } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::Paste { text, enter }], settle, see, out.as_ref()))
                .await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Clipboard { set } => {
            let is_set = set.is_some();
            let text = match set {
                Some(s) if s == "-" => {
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf)?;
                    Some(buf)
                }
                other => other,
            };
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.clipboard(&ClipboardRequest { text }).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else if is_set {
                println!("clipboard set ({} bytes)", resp.size);
            } else if resp.text.ends_with('\n') || resp.text.is_empty() {
                print!("{}", resp.text);
            } else {
                println!("{}", resp.text);
            }
            Ok(())
        }
        Command::Ax { query, press, window, at, coord_space, limit, text } => {
            let at = at.as_deref().map(parse_point).transpose()?;
            let (space, cw, ch) = match coord_space.as_deref() {
                Some(cs) => parse_coord_space_flag(cs)?,
                None => (CoordSpace::Screen, None, None),
            };
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let resp = c.ax(&AxRequest { query, press, window, at, coord_space: space, coord_width: cw, coord_height: ch, limit, text }).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("active: {}", fmt_active(&resp.active));
                if let Some(u) = &resp.page_url {
                    println!("url:    {u}");
                }
                if let Some(t) = &resp.page_title {
                    println!("title:  {t}");
                }
                if let Some(note) = &resp.note {
                    println!("note:   {note}");
                }
                if let Some(pressed) = resp.pressed {
                    println!("pressed: {pressed}");
                } else {
                    for ctrl in &resp.controls {
                        let b = ctrl
                            .bounds
                            .map(|r| format!("{}x{}@{},{}", r.w, r.h, r.x, r.y))
                            .unwrap_or_else(|| "-".into());
                        let state = if !ctrl.enabled {
                            " [disabled]"
                        } else if ctrl.focused {
                            " [focused]"
                        } else {
                            ""
                        };
                        let sel = ctrl
                            .selector
                            .as_deref()
                            .map(|s| format!("  sel={s}"))
                            .unwrap_or_default();
                        println!(
                            "  {}  {:<20} {:<40} {}{}{}",
                            ctrl.id,
                            truncate(&ctrl.role, 20),
                            truncate(&ctrl.name, 40),
                            b,
                            state,
                            sel
                        );
                    }
                    if let Some(pt) = &resp.page_text {
                        println!("--- page_text ---\n{pt}");
                    }
                }
            }
            Ok(())
        }
        Command::Run {
            input,
            steps: inline_json,
            step: dsl_steps,
            coord_space,
            settle,
            expect_window,
            expect_app,
            yield_human_ms,
            continue_on_error,
            region,
            max_width,
            format,
            see,
            cursor,
            out,
            ax,
            ax_limit,
        } => {
            let mut req: RunRequest = if !dsl_steps.is_empty() {
                let parsed: Vec<Step> = dsl_steps
                    .iter()
                    .map(|s| parse_step_dsl(s))
                    .collect::<Result<_>>()?;
                default_run_req(parsed, 300, false, out.as_ref())
            } else {
                let raw = if let Some(j) = inline_json {
                    j
                } else if input == "-" {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                } else {
                    std::fs::read_to_string(&input)
                        .with_context(|| format!("failed to read batch file {input:?}"))?
                };
                let trimmed = raw.trim_start();
                if trimmed.starts_with('{') {
                    serde_json::from_str::<RunRequest>(trimmed)
                        .context("invalid RunRequest JSON object")?
                } else if trimmed.starts_with('[') {
                    let steps: Vec<Step> = types::parse_steps_json(trimmed)
                        .context("invalid JSON array of steps")?;
                    default_run_req(steps, 300, false, out.as_ref())
                } else {
                    bail!("input must be a JSON object ({{steps:[...]}}) or JSON array ([...])");
                }
            };
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            if let Some(s) = settle { req.settle_ms = s; }
            if let Some(w) = expect_window { req.expect_window = Some(w); }
            if let Some(a) = expect_app { req.expect_app = Some(a); }
            if let Some(y) = yield_human_ms { req.yield_human_ms = Some(y); }
            if continue_on_error { req.continue_on_error = true; }
            if let Some(r) = region.as_deref() { req.region = Some(parse_region(r)?); }
            if max_width != 1024 { req.max_width = max_width; }
            if format.is_some() || out.as_ref().is_some_and(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png"))) {
                req.format = parse_image_format(format.as_deref(), out.as_ref())?;
            }
            if see { req.see = true; }
            if cursor { req.cursor = true; }
            let ax_mode = parse_ax_mode_flag(ax.as_deref())?;
            if ax_mode.is_enabled() { req.ax = ax_mode; }
            if ax_limit.is_some() { req.ax_limit = ax_limit; }
            let req_timeout = timeout.max(req.estimated_timeout());
            let c = Client::resolve(server_arg, req_timeout, autostart).await?;
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, json_mode)
        }
        _ => unreachable!("non-desktop command routed to handle_desktop"),
    }
}

pub(crate) fn print_status(client: &Client, st: &StatusResponse, json_mode: bool) -> Result<()> {
    if json_mode {
        println!("{}", serde_json::to_string_pretty(st)?);
        return Ok(());
    }
    // Apple HIG-inspired status: one crisp header, 3–4 scannable facts, one clear action only if needed.
    // Full telemetry (pointer, pid, open_apps, unix path) stays in --json for agents and scripts.
    let dot = if st.tailscale_auth_url.is_some() {
        ui::yellow("◐")
    } else {
        ui::green("●")
    };
    let clean_host = st.hostname.strip_suffix(".local").unwrap_or(&st.hostname);
    let subtitle = format!("{} · v{} · {}×{}", st.platform, st.version, st.screen.0, st.screen.1);
    ui::header(&dot, clean_host, &subtitle);

    if let Some(dns) = &st.tailscale_dns {
        let url_disp = st.tailscale_url.as_deref().unwrap_or(dns);
        ui::kv("Tailscale", &format!("{}  {}", ui::bold_cyan(url_disp), ui::dim(st.tailscale_ip.as_deref().unwrap_or(""))));
    } else if let Some(auth_url) = &st.tailscale_auth_url {
        ui::kv("Tailscale", &ui::yellow("Waiting for approval"));
        ui::kv("Approve", &ui::bold_cyan(auth_url));
    } else {
        ui::kv("Tailscale", &ui::dim("Off  (local only)"));
    }

    let perms_str = if st.screen_recording && st.accessibility {
        format!("{} All granted", ui::green("✓"))
    } else {
        format!(
            "{}   {}",
            ui::flag("Screen", st.screen_recording),
            ui::flag("Accessibility", st.accessibility),
        )
    };
    ui::kv("Access", &perms_str);

    if let Some(w) = &st.active {
        if !w.app.is_empty() {
            let active_disp = if w.title.is_empty() || w.title == w.app {
                w.app.clone()
            } else {
                format!("{}  {}", w.app, ui::dim(&w.title))
            };
            ui::kv("Active", &active_disp);
        }
    }

    if !client.display_endpoint().starts_with("unix://") {
        ui::kv("Target", &ui::dim(&client.display_endpoint()));
    }

    // Single contextual next step — never two competing hints
    if let Some(auth_url) = &st.tailscale_auth_url {
        println!();
        ui::next_step(
            &format!("Open {} to approve this device on your tailnet", ui::bold_cyan(auth_url)),
            "",
        );
    } else if st.platform == "macos" && (!st.screen_recording || !st.accessibility) {
        println!();
        ui::next_step(
            &format!("Open {} to grant Screen & Accessibility in one click", ui::bold("World.app")),
            "",
        );
    }
    Ok(())
}

