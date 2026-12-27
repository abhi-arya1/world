//! World — native pure-Rust computer-use & cross-machine CLI daemon for macOS and Linux.
//!
//! One binary serves locally over a 0600 Unix socket and optionally over Tailscale
//! (owner-only auth via tailscaled LocalAPI / Tailscale Serve / userspace world-<device> node),
//! giving humans and agents shell, files, clipboard, native GUI/AX, and isolated virtual displays.

mod cli;
mod cli_parse;
mod client;
mod config;
mod display_record;
mod displays;
mod platform;
mod server;
mod server_cmd;
mod skill;
mod tailscale;
mod types;
mod ui;
mod update;

use anyhow::Result;
use clap::Parser;
use std::time::Duration;

use cli::commands::{Cli, Command};
use cli::display_cmd::handle_displays;
use cli::hosts_cmd::handle_hosts;
use cli::subcommands::{HostsCmd, ServerCmd};
use server_cmd::handle_server;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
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
    let skip_update_notice = matches!(
        cli.cmd.as_ref(),
        Command::Update { .. }
            | Command::Skill { .. }
            | Command::Server { cmd: ServerCmd::Run { .. } }
    );
    if !skip_update_notice {
        update::maybe_notify_update(cli.json);
    }

    let server_arg = cli.server.as_deref();
    let display_arg = cli.display.as_deref();

    match *cli.cmd {
        Command::Update { check, version, force, check_background } => {
            if check_background {
                update::run_background_check();
                return Ok(());
            }
            update::run_update(check, version, force, cli.json)
        }
        Command::Skill { cmd } => skill::handle_skill(cmd, cli.json),
        Command::Doctor => cli::doctor_cmd::handle_doctor(server_arg, cli.json).await,
        Command::Setup { connect_all, yes, skip_permissions, permissions, service } => {
            cli::doctor_cmd::handle_setup(
                cli::doctor_cmd::SetupOptions {
                    connect_all,
                    yes,
                    skip_permissions,
                    permissions_only: permissions,
                    install_service: service,
                },
                server_arg,
                cli.json,
            )
            .await
        }
        Command::Server { cmd } => handle_server(cmd, server_arg, timeout, cli.json).await,
        Command::Hosts { cmd } => handle_hosts(cmd.unwrap_or(HostsCmd::List), cli.json).await,
        Command::Displays { cmd } => {
            handle_displays(cmd, server_arg, timeout, autostart, cli.json).await
        }
        Command::Do { steps, then, coord_space, dry_run, max_width, ax_limit, out } => {
            cli::do_cmd::handle_do(
                cli::do_cmd::DoArgs {
                    steps,
                    then,
                    coord_space,
                    dry_run,
                    max_width,
                    ax_limit,
                    out,
                },
                server_arg,
                display_arg,
                timeout,
                autostart,
                cli.json,
            )
            .await
        }
        Command::Fs { cmd } => {
            cli::fs_cmd::handle_fs(*cmd, server_arg, display_arg, timeout, autostart, cli.json)
                .await
        }
        other => {
            cli::desktop_cmd::handle_desktop(
                other,
                server_arg,
                display_arg,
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

    use crate::cli_parse::*;
    use crate::types::*;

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
    }

    #[test]
    fn forgiving_externally_tagged_steps_parse() {
        let raw = r#"[
            {"click": {"x": 450, "y": 240, "button": "right"}},
            {"paste": {"text": "hello world", "enter": true}},
            {"focus": {"target": "Browser"}},
            {"key": {"combo": "cmd+l"}},
            {"sleep": {"ms": 100}}
        ]"#;
        let steps: Vec<Step> = crate::types::parse_steps_json(raw).unwrap();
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
    fn click_by_text_scroll_optional_and_png_format() {
        let raw = r#"[
            {"op": "click", "text": "Submit"},
            {"op": "scroll", "dy": 5}
        ]"#;
        let steps = crate::types::parse_steps_json(raw).unwrap();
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
