//! CLI handlers for desktop CUA & shell commands (status, see, windows, sh, open, focus,
//! click, move, drag, scroll, key, type, paste, clipboard, ax, run).
use std::io::Read;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::commands::Command;
use super::hosts_cmd::handle_hosts;
use super::subcommands::HostsCmd;
use crate::cli::truncate;
use crate::cli_parse::*;
use crate::client::Client;
use crate::types::{self, *};
use crate::ui;

pub(crate) async fn handle_desktop(
    cmd: Command,
    server_arg: Option<&str>,
    display_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    match cmd {
        Command::Status => {
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let st = c.status().await?;
            print_status(&c, &st, json_mode)?;
            Ok(())
        }
        Command::See { out, max_width, quality, format, region, windows, cursor, ax, ax_limit } => {
            let region = region.as_deref().map(parse_region).transpose()?;
            let fmt = parse_image_format(format.as_deref(), out.as_ref())?;
            let ax_mode = parse_ax_mode_flag(ax.as_deref())?;
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let resp = c
                .see(&SeeRequest {
                    max_width,
                    quality,
                    format: fmt,
                    region,
                    windows,
                    cursor,
                    ax: ax_mode,
                    ax_limit,
                })
                .await?;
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
                        let app_s = if w.active {
                            ui::bold(&format!("{:<20}", truncate(&w.app, 20)))
                        } else {
                            ui::cyan(&format!("{:<20}", truncate(&w.app, 20)))
                        };
                        let bounds = ui::dim(&format!(
                            "{}x{}@{},{}",
                            w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y
                        ));
                        println!(
                            "  {mark} {:<8} {app_s} {:<44} {bounds}",
                            ui::dim(&w.id.to_string()),
                            truncate(&w.title, 44)
                        );
                    }
                }
                if let Some(ref ctrls) = resp.ax {
                    ui::kv("ax", &ui::dim(&format!("{} controls", ctrls.len())));
                    for ctrl in ctrls {
                        let b = ctrl
                            .bounds
                            .map(|r| format!("{}x{}@{},{}", r.w, r.h, r.x, r.y))
                            .unwrap_or_else(|| "-".into());
                        println!(
                            "  {}  {:<18} {:<36} {}",
                            ctrl.id,
                            truncate(&ctrl.role, 18),
                            truncate(&ctrl.name, 36),
                            ui::dim(&b)
                        );
                    }
                }
            }
            Ok(())
        }
        Command::Windows => {
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let resp = c.windows().await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::kv("screen", &format!("{}×{}", resp.screen.0, resp.screen.1));
                ui::kv("active", &fmt_active(&resp.active));
                ui::kv("pointer", &fmt_pointer(&resp.pointer));
                for w in &resp.windows {
                    let mark = if w.active { ui::bold_cyan("●") } else { ui::dim("·") };
                    let app_s = if w.active {
                        ui::bold(&format!("{:<20}", truncate(&w.app, 20)))
                    } else {
                        ui::cyan(&format!("{:<20}", truncate(&w.app, 20)))
                    };
                    let bounds = ui::dim(&format!(
                        "{}x{}@{},{}",
                        w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y
                    ));
                    println!(
                        "  {mark} {:<8} {app_s} {:<44} {bounds}",
                        ui::dim(&w.id.to_string()),
                        truncate(&w.title, 44)
                    );
                }
            }
            Ok(())
        }
        Command::Sh { command, cwd, cmd_timeout, timeout_ms } => {
            let cmd_str = command.join(" ");
            let effective_ms = match cmd_timeout.as_deref() {
                Some(raw) => (crate::cli_parse::parse_duration(raw)?.as_millis() as u64).clamp(250, 300_000),
                None => timeout_ms.clamp(250, 300_000),
            };
            let req_timeout = timeout.max(Duration::from_millis(effective_ms + 5000));
            let timeout_ms = effective_ms;
            let c = Client::resolve(server_arg, display_arg, req_timeout, autostart).await?;
            let req = ExecRequest { command: cmd_str, cwd, timeout_ms, stdin: None };
            if json_mode {
                let resp = c.exec(&req).await?;
                println!("{}", serde_json::to_string_pretty(&resp)?);
                if !resp.ok {
                    std::process::exit(if resp.exit_code > 0 { resp.exit_code } else { 1 });
                }
            } else {
                use std::io::Write;
                let (ok, exit_code, _timed_out, _elapsed) = c
                    .exec_stream(
                        &req,
                        |chunk| {
                            let _ = std::io::stdout().write_all(chunk.as_bytes());
                            let _ = std::io::stdout().flush();
                        },
                        |chunk| {
                            let _ = std::io::stderr().write_all(chunk.as_bytes());
                            let _ = std::io::stderr().flush();
                        },
                    )
                    .await?;
                if !ok {
                    std::process::exit(if exit_code > 0 { exit_code } else { 1 });
                }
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
                let c = Client::resolve(
                    server_arg,
                    display_arg,
                    timeout.max(req.estimated_timeout()),
                    autostart,
                )
                .await?;
                let resp = c.run(&req).await?;
                return print_run_outcome(&resp, out, json_mode);
            }
            let open_req = OpenRequest { target, wait, app, timeout_ms };
            let c = Client::resolve(
                server_arg,
                display_arg,
                timeout.max(open_req.estimated_timeout()),
                autostart,
            )
            .await?;
            let resp = c.open(&open_req).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("{}", resp["note"].as_str().unwrap_or("ok"));
            }
            Ok(())
        }
        Command::Focus { target, see, max_width, cursor, out } => {
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let (id, query) = match target.trim().parse::<u32>() {
                Ok(id) => (Some(id), None),
                Err(_) => (None, Some(target)),
            };
            if see {
                let mut req =
                    default_run_req(vec![Step::Focus { id, query }], 250, true, out.as_ref());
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
        Command::Click {
            x,
            y,
            right,
            middle,
            double,
            triple,
            count,
            gap,
            modifiers,
            coord_space,
            settle,
            see,
            cursor,
            out,
        } => {
            let button = if right { 3 } else if middle { 2 } else { 1 };
            let clicks = if triple { 3 } else if double { 2 } else { 1 };
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let mut req = default_run_req(
                vec![Step::Click {
                    x: Some(x),
                    y: Some(y),
                    text: None,
                    id: None,
                    window: None,
                    button,
                    clicks,
                    count,
                    gap_ms: gap,
                    modifiers,
                }],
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
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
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
        Command::Drag {
            x1,
            y1,
            x2,
            y2,
            right,
            ms,
            count,
            gap,
            modifiers,
            coord_space,
            settle,
            see,
            cursor,
            out,
        } => {
            let button = if right { 3 } else { 1 };
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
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
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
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
        Command::Key { combo, count, settle, see, cursor, out } => {
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let mut req =
                default_run_req(vec![Step::Key { combo, count }], settle, see, out.as_ref());
            req.cursor = cursor;
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Type { text, enter, settle, see, cursor, out } => {
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let mut req =
                default_run_req(vec![Step::Type { text, enter }], settle, see, out.as_ref());
            req.cursor = cursor;
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Paste { text, enter, settle, see, cursor, out } => {
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let mut req =
                default_run_req(vec![Step::Paste { text, enter }], settle, see, out.as_ref());
            req.cursor = cursor;
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, json_mode)
        }
        Command::Clipboard { text } => {
            let is_set = text.is_some();
            let text = match text {
                Some(s) if s == "-" => {
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf)?;
                    Some(buf)
                }
                other => other,
            };
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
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
            let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
            let resp = c
                .ax(&AxRequest {
                    query,
                    press,
                    window,
                    at,
                    coord_space: space,
                    coord_width: cw,
                    coord_height: ch,
                    limit,
                    text,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("active: {}", fmt_active(&resp.active));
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
                        println!(
                            "  {}  {:<20} {:<40} {}{}",
                            ctrl.id,
                            truncate(&ctrl.role, 20),
                            truncate(&ctrl.name, 40),
                            b,
                            state,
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
                let parsed: Vec<Step> =
                    dsl_steps.iter().map(|s| parse_step_dsl(s)).collect::<Result<_>>()?;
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
            if let Some(s) = settle {
                req.settle_ms = s;
            }
            if let Some(w) = expect_window {
                req.expect_window = Some(w);
            }
            if let Some(a) = expect_app {
                req.expect_app = Some(a);
            }
            if continue_on_error {
                req.continue_on_error = true;
            }
            if let Some(r) = region.as_deref() {
                req.region = Some(parse_region(r)?);
            }
            if let Some(mw) = max_width {
                req.max_width = mw;
            }
            if format.is_some()
                || out.as_ref().is_some_and(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                })
            {
                req.format = parse_image_format(format.as_deref(), out.as_ref())?;
            }
            if see {
                req.see = true;
            }
            if cursor {
                req.cursor = true;
            }
            let ax_mode = parse_ax_mode_flag(ax.as_deref())?;
            if ax_mode.is_enabled() {
                req.ax = ax_mode;
            }
            if ax_limit.is_some() {
                req.ax_limit = ax_limit;
            }
            let req_timeout = timeout.max(req.estimated_timeout());
            let c = Client::resolve(server_arg, display_arg, req_timeout, autostart).await?;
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
        ui::kv(
            "Tailscale",
            &format!(
                "{}  {}",
                ui::bold_cyan(url_disp),
                ui::dim(st.tailscale_ip.as_deref().unwrap_or(""))
            ),
        );
    } else if let Some(auth_url) = &st.tailscale_auth_url {
        ui::kv("Tailscale", &ui::yellow("Waiting for approval"));
        ui::kv("Approve", &ui::bold_cyan(auth_url));
    } else {
        ui::kv("Tailscale", &ui::dim("Off  (local only)"));
    }

    let perms_str = if st.platform == "macos" {
        let fda = st.full_disk_access.unwrap_or(false);
        if st.screen_recording && st.accessibility && fda {
            format!("{} All granted  {}", ui::green("✓"), ui::dim("(Screen, Accessibility, Full Disk)"))
        } else {
            format!(
                "{}   {}   {}",
                ui::flag("Screen", st.screen_recording),
                ui::flag("Accessibility", st.accessibility),
                ui::flag("Full Disk", fda),
            )
        }
    } else if st.screen_recording && st.accessibility {
        format!("{} All granted", ui::green("✓"))
    } else {
        format!(
            "{}   {}",
            ui::flag("Screen", st.screen_recording),
            ui::flag("Accessibility", st.accessibility),
        )
    };
    ui::kv("Access", &perms_str);

    if st.platform == "macos"
        && let Some(ref tcc) = st.tcc_identity
    {
        if tcc.is_world_bundle {
            ui::kv("Identity", &format!("{}  {}", tcc.display_name, ui::dim(&tcc.path)));
        } else {
            ui::kv(
                "Identity",
                &format!(
                    "{} {}  {}",
                    ui::yellow("!"),
                    ui::yellow(&format!("inherited from {}", tcc.display_name)),
                    ui::dim(&tcc.path)
                ),
            );
        }
    }

    if let Some(w) = &st.active
        && !w.app.is_empty() {
            let active_disp = if w.title.is_empty() || w.title == w.app {
                w.app.clone()
            } else {
                format!("{}  {}", w.app, ui::dim(&w.title))
            };
            ui::kv("Active", &active_disp);
        }

    if !client.display_endpoint().starts_with("unix://") {
        ui::kv("Target", &ui::dim(&client.display_endpoint()));
    }

    if let Some(auth_url) = &st.tailscale_auth_url {
        println!();
        ui::next_step(
            &format!("Open {} to approve this device on your tailnet", ui::bold_cyan(auth_url)),
            "",
        );
    } else if st.platform == "macos" {
        let fda_missing = st.full_disk_access == Some(false);
        let bad_tcc = st.tcc_identity.as_ref().is_some_and(|id| !id.is_world_bundle);
        if bad_tcc {
            println!();
            ui::next_step(
                &format!("Run {} to move the daemon into World.app (fixes terminal TCC inheritance)", ui::cyan("world setup")),
                "",
            );
        } else if !st.screen_recording || !st.accessibility || fda_missing {
            println!();
            ui::next_step(
                &format!("Run {} to grant missing macOS permissions", ui::cyan("world setup --permissions")),
                "",
            );
        }
    }
    Ok(())
}
