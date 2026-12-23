//! World — pure-Rust, model-native computer-use CLI & daemon.
//!
//! Designed like rex: one binary serves locally or over Tailscale (owner-only auth via
//! tailscaled LocalAPI / Tailscale Serve / userspace world-<device> node), and models drive
//! any macOS or Linux desktop with clean subcommands and single-round-trip batches.
mod activities;
mod apps;
mod cli;
mod cli_parse;
mod cli_v05;
mod client;
mod config;
mod display_policy;
mod display_record;
mod displays;
mod events;
mod mcp;
mod mods;
mod platform;
mod push_delivery;
mod sdk;
mod server;
mod server_cmd;
mod skill;
mod tailscale;
mod telemetry;
mod types;
mod ui;
mod update;
mod web_ui;
mod widgets;

use anyhow::Result;
use clap::Parser;
use std::time::Duration;

use client::Client;
use cli::commands::{Cli, Command};
use cli::hosts_cmd::handle_hosts;
pub(crate) use cli::subcommands::{
    AppsCmd, ConfigCmd, DisplaysCmd, EventsCmd, HostsCmd, ModCmd, ServerCmd, WebhookCmd,
    WidgetsCmd,
};
use cli_v05::*;
use server_cmd::handle_server;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    if let Some(ref disp) = cli.display {
        if !disp.trim().is_empty() {
            // Propagate to Client::resolve so every CUA / shell / MCP command honors -D/--display uniformly.
            unsafe { std::env::set_var("WORLD_DISPLAY", disp.trim()) };
        }
    }
    ui::set_color(if cli.json { ui::ColorChoice::Never } else { cli.color });
    let timeout = Duration::from_secs(cli.timeout.clamp(1, 120));
    let autostart = !cli.no_autostart;

    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            ui::print_error(&e.into());
            std::process::exit(1);
        }
    };
    if let Err(err) = rt.block_on(run_cli(cli, timeout, autostart)) {
        ui::print_error(&err);
        std::process::exit(1);
    }
}

async fn run_cli(cli: Cli, timeout: Duration, autostart: bool) -> Result<()> {
    // Ultra-fast (< 0.2 ms) cached version notice for interactive CLI commands.
    // Skipped for MCP, foreground server, JSON mode, non-TTY, or WORLD_AUTO_UPDATE=0.
    let skip_update_notice = matches!(
        cli.cmd.as_ref(),
        Command::Mcp { .. }
            | Command::Update { .. }
            | Command::Skill { .. }
            | Command::Server { cmd: ServerCmd::Run { .. } }
    );
    if !skip_update_notice {
        update::maybe_notify_update(cli.json);
    }

    match *cli.cmd {
        Command::Update { check, version, force, no_app, app_only, check_background } => {
            if check_background {
                update::run_background_check();
                return Ok(());
            }
            update::run_update(check, version, force, !no_app, app_only, cli.json)
        }
        Command::Skill { cmd } => skill::handle_skill(cmd, cli.json),
        Command::Doctor => cli::doctor_cmd::handle_doctor(cli.server.as_deref(), cli.json).await,
        Command::Setup { connect_all, yes } => {
            cli::doctor_cmd::handle_setup(connect_all, yes, cli.server.as_deref(), cli.json).await
        }
        Command::Mcp { with_fs } => mcp::run_stdio(cli.server, timeout, autostart, with_fs).await,
        Command::Server { cmd } => handle_server(cmd, cli.server.as_deref(), timeout, cli.json).await,
        Command::Hosts { cmd } => handle_hosts(cmd.unwrap_or(HostsCmd::List), cli.json).await,
        Command::Do { steps, then, coord_space, dry_run, max_width, ax_limit, out } => {
            cli::do_cmd::handle_do(
                cli::do_cmd::DoArgs { steps, then, coord_space, dry_run, max_width, ax_limit, out },
                cli.server.as_deref(),
                timeout,
                autostart,
                cli.json,
            )
            .await
        }
        Command::Fs { cmd } => {
            cli::fs_cmd::handle_fs(*cmd, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Web { cmd } => {
            cli::web_cmd::handle_web(*cmd, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Events { cmd } => {
            handle_events(
                cmd.unwrap_or(EventsCmd::Watch {
                    kinds: vec![],
                    where_filters: vec![],
                    since: None,
                    max: None,
                    once: false,
                }),
                cli.server.as_deref(),
                timeout,
                autostart,
                cli.json,
            )
            .await
        }
        Command::Mod { cmd } => {
            handle_mod(cmd.unwrap_or(ModCmd::List), cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::App { url_only } => {
            handle_app(url_only, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Apps { cmd } => {
            handle_apps(cmd.unwrap_or(AppsCmd::List), cli.json)
        }
        Command::Webhook { cmd } => {
            handle_webhook(cmd.unwrap_or(WebhookCmd::List), cli.json)
        }
        Command::Approve { action, app, detail, timeout_secs, no_wait } => {
            handle_approve(action, app, detail, timeout_secs, no_wait, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Captures { limit, id, host } => {
            handle_captures(limit, id, host, cli.json)
        }
        Command::BrowserFetch { url, method, body, headers, host_match, timeout_ms } => {
            handle_browser_fetch(url, method, body, headers, host_match, timeout_ms, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Config { cmd } => handle_config(cmd, cli.json),
        Command::Activity { cmd } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            cli::activity_cmd::handle_activity(&c, cmd, cli.json).await
        }
        Command::Displays { cmd } => handle_displays(cmd, cli.server.as_deref(), timeout, autostart, cli.json).await,
        Command::Widgets { cmd } => handle_widgets(cmd, cli.server.as_deref(), timeout, autostart, cli.json).await,
        Command::Notify { title, body, widget, target, silent, dedupe_key, webhook } => {
            if title == "devices" && body.is_none() {
                cli::notify_cmd::handle_notify_devices(
                    cli.server.as_deref(),
                    timeout,
                    autostart,
                    cli.json,
                )
                .await
            } else {
                let body = body.unwrap_or_default();
                cli::notify_cmd::handle_notify(
                    cli::notify_cmd::NotifyArgs {
                        title,
                        body,
                        widget,
                        target,
                        silent,
                        dedupe_key,
                        webhook,
                    },
                    cli.server.as_deref(),
                    timeout,
                    autostart,
                    cli.json,
                )
                .await
            }
        }
        Command::Pair { url, name, no_qr } => {
            handle_pair(url, name, no_qr, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        other => {
            cli::desktop_cmd::handle_desktop(
                other,
                cli.server.as_deref(),
                timeout,
                autostart,
                cli.json,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::cli_parse::*;
    use crate::types::*;

    #[test]
    fn widget_set_json_input_and_json_output_are_independent() {
        let payload = r#"{"title":"Agent Status"}"#;
        for (options, output, input) in [
            (vec!["widgets", "set", "agent-status"], false, None),
            (vec!["--json", "widgets", "set", "agent-status"], true, None),
            (vec!["widgets", "set", "agent-status", "--json", payload], false, Some(payload)),
            (vec!["--json", "widgets", "set", "agent-status", "--json", payload], true, Some(payload)),
            (vec!["widgets", "set", "agent-status", "--json-output", "--json", payload], true, Some(payload)),
        ] {
            let cli = Cli::try_parse_from(std::iter::once("world").chain(options)).unwrap();
            assert_eq!(cli.json, output);
            let Command::Widgets { cmd: WidgetsCmd::Set { widget_json, json_output, .. } } = *cli.cmd else {
                panic!("expected widgets set");
            };
            assert_eq!(widget_json.as_deref(), input);
            assert_eq!(json_output, output);
        }
    }

    #[test]
    fn parse_region_ok_and_err() {
        assert_eq!(parse_region("10,20,300,400").unwrap(), Rect { x: 10, y: 20, w: 300, h: 400 });
        assert!(parse_region("10,20,0,100").is_err());
        assert!(parse_region("bad").is_err());
    }

    #[test]
    fn step_json_roundtrip_all_ops() {
        let raw = r#"{
            "expect_window": "Editor",
            "yield_human_ms": 200,
            "settle_ms": 400,
            "see": true,
            "steps": [
                {"op":"open","target":"https://example.com","wait":"Example"},
                {"op":"paste_lines","lines":["alpha","beta"]},
                {"op":"click","x":500,"y":400,"button":"right","count":3,"gap_ms":40},
                {"op":"drag","x1":500,"y1":400,"x2":600,"y2":300,"ms":200,"count":2},
                {"op":"press","query":"Done"},
                {"op":"expect","window":"Editor"},
                {"op":"settle","max_ms":500},
                {"op":"wait","ax":"Save","timeout_ms":3000}
            ]
        }"#;
        let req: RunRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.steps.len(), 8);
        assert_eq!(req.expect_window.as_deref(), Some("Editor"));
        assert_eq!(req.yield_human_ms, Some(200));
    }

    #[test]
    fn forgiving_externally_tagged_steps_parse() {
        // Agents sometimes guess {click: {x, y}} instead of {op: "click", x, y} — accept both!
        let raw = r#"[
            {"click": {"x": 450, "y": 240, "button": "right"}},
            {"paste": {"text": "hello world", "enter": true}},
            {"focus": {"target": "Browser"}},
            {"key": {"combo": "cmd+l"}},
            {"sleep": {"ms": 100}}
        ]"#;
        let steps: Vec<Step> = types::parse_steps_json(raw).unwrap();
        assert_eq!(steps.len(), 5);
        match &steps[0] {
            Step::Click { x: Some(450), y: Some(240), button: 3, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        match &steps[2] {
            Step::Focus { query: Some(t), .. } if t == "Browser" => {}
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn browser_steps() {
        assert!(matches!(parse_step_dsl("press cdp:12").unwrap(),
            Step::Press { id: Some(id), query: None, .. } if id == "cdp:12"));
        let steps: Vec<Step> = serde_json::from_str(r##"[
            {"op":"web_fill","selector":"#field","text":"hi"},
            {"op":"web_click","selector":"#go"},
            {"op":"web_wait","selector":".result"},
            {"op":"web_wait","selector":".other","timeout_ms":700}
        ]"##).unwrap();
        assert!(matches!(&steps[0], Step::WebFill { enter: false, .. }));
        assert!(matches!(&steps[1], Step::WebClick { .. }));
        assert!(matches!(&steps[2], Step::WebWait { timeout_ms: 12_000, .. }));
        assert!(matches!(&steps[3], Step::WebWait { timeout_ms: 700, .. }));
    }

    #[test]
    fn parse_step_dsl_works() {
        match parse_step_dsl("click 520 238 double x2").unwrap() {
            Step::Click { x: Some(520), y: Some(238), clicks: 2, count: 2, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("drag 1260 760 1260 360 350 x3").unwrap() {
            Step::Drag { x1: 1260, y1: 760, x2: 1260, y2: 360, ms: 350, count: 3, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("paste_enter z = sin(x) + cos(y)").unwrap() {
            Step::Paste { text, enter: true } if text == "z = sin(x) + cos(y)" => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("press Settings").unwrap() {
            Step::Press { id: None, query: Some(q), .. } if q == "Settings" => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("press ax-abc123").unwrap() {
            Step::Press { id: Some(id), query: None, .. } if id == "ax-abc123" => {}
            other => panic!("unexpected {other:?}"),
        }
        assert!(parse_step_dsl("bogus 1 2").is_err());
    }

    #[test]
    fn v06_click_by_text_scroll_optional_and_png_format() {
        let raw = r#"[
            {"op": "click", "text": "Submit"},
            {"op": "scroll", "dy": 5}
        ]"#;
        let steps = types::parse_steps_json(raw).unwrap();
        assert_eq!(steps.len(), 2);
        match &steps[0] {
            Step::Click { x: None, y: None, text: Some(t), .. } if t == "Submit" => {}
            other => panic!("unexpected {other:?}"),
        }
        match &steps[1] {
            Step::Scroll { x: None, y: None, dy: 5, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(parse_image_format(None, Some(&PathBuf::from("/tmp/x.png"))).unwrap(), ImageFormatKind::Png);
        assert_eq!(parse_image_format(Some("png"), None).unwrap(), ImageFormatKind::Png);
        assert_eq!(parse_image_format(None, None).unwrap(), ImageFormatKind::Jpeg);
        assert_eq!(parse_point("120,340").unwrap(), (120, 340));
        assert_eq!(parse_coord_space_flag("image").unwrap(), (CoordSpace::Image, None, None));
        assert_eq!(parse_coord_space_flag("screen").unwrap(), (CoordSpace::Screen, None, None));
        assert_eq!(parse_coord_space_flag("1024x768").unwrap(), (CoordSpace::Image, Some(1024), Some(768)));
        assert!(parse_coord_space_flag("0x768").is_err());
        assert!(parse_coord_space_flag("bogus").is_err());
    }
}
