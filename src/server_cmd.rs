//! CLI handler for world server (daemon lifecycle, service install, Tailscale control).
use std::time::Duration;

use anyhow::Result;

use crate::cli::desktop_cmd::print_status;
use crate::cli::subcommands::{ServerCmd, ServerTailscaleCmd};
use crate::cli_parse::read_auth_key;
use crate::client::Client;
use crate::tailscale::TailscaleMode;
use crate::types::DEFAULT_PORT;
use crate::{config, server, tailscale, ui};

pub(crate) async fn handle_server(cmd: ServerCmd, server_arg: Option<&str>, timeout: Duration, json_mode: bool) -> Result<()> {
    match cmd {
        ServerCmd::Run {
            tailscale,
            tailscale_mode,
            tailscale_hostname,
            tailscale_auth_key_file,
            tailscale_allow_members,
            no_exec,
            no_prompt,
            port,
            socket,
            display,
        } => {
            let mode = TailscaleMode::parse(&tailscale_mode)?;
            let auth_key = read_auth_key(tailscale_auth_key_file)?;
            server::run_foreground(server::ServeOptions {
                socket,
                tailscale,
                tailscale_mode: mode,
                tailscale_hostname,
                tailscale_auth_key: auth_key,
                port,
                allow_members: tailscale_allow_members,
                no_exec,
                no_prompt,
                display,
            })
            .await
        }
        ServerCmd::Start {
            tailscale,
            tailscale_mode,
            tailscale_hostname,
            tailscale_auth_key_file,
            tailscale_allow_members,
            no_exec,
            no_prompt,
            port,
            display,
        } => {
            let mode = TailscaleMode::parse(&tailscale_mode)?;
            let auth_key = read_auth_key(tailscale_auth_key_file)?;
            let sock = server::start_background(server::ServeOptions {
                socket: None,
                tailscale,
                tailscale_mode: mode,
                tailscale_hostname,
                tailscale_auth_key: auth_key,
                port,
                allow_members: tailscale_allow_members,
                no_exec,
                no_prompt,
                display,
            })
            .await?;
            let cli = Client::local();
            let st = cli.status().await?;
            let _ = sock;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                print_status(&cli, &st, false)?;
            }
            Ok(())
        }
        ServerCmd::Stop => {
            let stopped = server::stop_background()?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "stopped": stopped }));
            } else if stopped {
                ui::ok_line("stopped local world server");
            } else {
                println!("{}", ui::dim("no local world server was running"));
            }
            Ok(())
        }
        ServerCmd::Restart => {
            let _sock = server::restart_background().await?;
            let cli = Client::local();
            let st = cli.status().await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                ui::ok_line("restarted local world server");
                print_status(&cli, &st, false)?;
            }
            Ok(())
        }
        ServerCmd::Status => {
            let c = Client::resolve(server_arg, None, timeout, false).await?;
            let st = c.status().await?;
            print_status(&c, &st, json_mode)
        }
        ServerCmd::Logs { lines } => {
            let path = config::default_log_path();
            if !path.is_file() {
                println!("no log file at {}", path.display());
                return Ok(());
            }
            let raw = std::fs::read_to_string(&path)?;
            let all: Vec<&str> = raw.lines().collect();
            let start = all.len().saturating_sub(lines);
            for line in &all[start..] {
                println!("{line}");
            }
            Ok(())
        }
        ServerCmd::Install {
            tailscale,
            local_only,
            tailscale_mode,
            tailscale_hostname,
            tailscale_allow_members,
            no_exec,
            no_prompt,
            port,
        } => {
            let use_ts = tailscale && !local_only;
            let mode = TailscaleMode::parse(&tailscale_mode)?;
            let msg = server::install_service(
                use_ts,
                mode,
                tailscale_hostname.as_deref(),
                port,
                tailscale_allow_members,
                no_exec,
                no_prompt,
            )?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "message": msg, "tailscale": use_ts }));
            } else {
                println!("{msg}");
                #[cfg(target_os = "macos")]
                if !no_prompt {
                    let cli = Client::local();
                    for _ in 0..30 {
                        if let Ok(st) = cli.status().await {
                            if !st.screen_recording || !st.accessibility {
                                let _ = cli.prompt_permissions().await;
                                println!();
                                ui::hint_line(&format!(
                                    "macOS permissions needed (screen_recording={} accessibility={}).",
                                    st.screen_recording, st.accessibility
                                ));
                                ui::hint_line(
                                    "Run 'world setup' for guided permission approval (opens System Settings & verifies automatically).",
                                );
                            }
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
            Ok(())
        }
        ServerCmd::Uninstall => {
            let msg = server::uninstall_service()?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "message": msg }));
            } else {
                ui::ok_line(&msg);
            }
            Ok(())
        }
        ServerCmd::Tailscale { cmd } => {
            let sub = cmd.unwrap_or(ServerTailscaleCmd::Status);
            match sub {
                ServerTailscaleCmd::Status => {
                    let c = Client::resolve(server_arg, None, timeout, false).await?;
                    let st = c.status().await?;
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "ok": true,
                                "dns": st.tailscale_dns,
                                "ip": st.tailscale_ip,
                                "mode": st.tailscale_mode,
                                "url": st.tailscale_url,
                                "auth_url": st.tailscale_auth_url,
                                "auth_mode": st.auth_mode,
                            }))?
                        );
                    } else if let Some(dns) = &st.tailscale_dns {
                        ui::header(&ui::green("●"), dns, st.tailscale_ip.as_deref().unwrap_or(""));
                        if let Some(url) = &st.tailscale_url {
                            ui::kv("Dashboard", &ui::cyan(url));
                        }
                        if let Some(mode) = &st.tailscale_mode {
                            ui::kv("Mode", &ui::dim(mode));
                        }
                    } else if let Some(auth_url) = &st.tailscale_auth_url {
                        ui::header(&ui::yellow("◐"), "Tailscale sign-in required", "");
                        ui::kv("Approve", &ui::bold_cyan(auth_url));
                        println!();
                        ui::next_step("Open the link above once — World connects automatically", "");
                    } else {
                        ui::header(&ui::dim("○"), "Tailscale off", "local only");
                        println!();
                        ui::next_step(&format!("Run {}", ui::cyan("world server tailscale on")), "");
                    }
                    Ok(())
                }
                ServerTailscaleCmd::On { hostname, mode, auth_key_file, allow_members, no_prompt, port } => {
                    let parsed_mode = TailscaleMode::parse(&mode)?;
                    let auth_key = read_auth_key(auth_key_file)?;
                    let _sock = server::start_background(server::ServeOptions {
                        socket: None,
                        tailscale: true,
                        tailscale_mode: parsed_mode,
                        tailscale_hostname: hostname,
                        tailscale_auth_key: auth_key,
                        port,
                        allow_members,
                        no_exec: false,
                        no_prompt,
                        display: None,
                    })
                    .await?;
                    let cli = Client::local();
                    let st = cli.status().await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else if let Some(auth_url) = &st.tailscale_auth_url {
                        // Interactive approval flow: show the link front and center, wait up to 90s on a TTY so approval feels seamless!
                        ui::header(&ui::yellow("◐"), "Approve this device on Tailscale", "");
                        ui::kv("Link", &ui::bold_cyan(auth_url));
                        println!();
                        if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                            use std::io::Write;
                            print!("  {} Waiting for approval… ", ui::dim("→"));
                            let _ = std::io::stdout().flush();
                            let mut approved = None;
                            for _ in 0..90 {
                                tokio::time::sleep(Duration::from_secs(1)).await;
                                if let Ok(next) = cli.status().await
                                    && next.tailscale_dns.is_some() {
                                        approved = Some(next);
                                        break;
                                    }
                            }
                            if let Some(done) = approved {
                                println!("{}", ui::green("connected"));
                                println!();
                                print_status(&cli, &done, false)?;
                            } else {
                                println!("{}", ui::dim("still pending (continues in background)"));
                                ui::next_step(&format!("Check later with {}", ui::cyan("world status")), "");
                            }
                        } else {
                            ui::next_step("Open the link above once — World connects automatically", "");
                        }
                    } else {
                        print_status(&cli, &st, false)?;
                    }
                    Ok(())
                }
                ServerTailscaleCmd::Off => {
                    let _sock = server::start_background(server::ServeOptions {
                        socket: None,
                        tailscale: false,
                        tailscale_mode: TailscaleMode::Host,
                        tailscale_hostname: None,
                        tailscale_auth_key: None,
                        port: DEFAULT_PORT,
                        allow_members: false,
                        no_exec: false,
                        no_prompt: true,
                        display: None,
                    })
                    .await?;
                    if json_mode {
                        println!("{}", serde_json::json!({ "ok": true, "tailscale": false }));
                    } else {
                        ui::ok_line("tailscale disabled (local Unix socket still running)");
                    }
                    Ok(())
                }
                ServerTailscaleCmd::Rename { name } => {
                    let clean = tailscale::rename_managed_node(&config::state_dir(), &name).await?;
                    if json_mode {
                        println!("{}", serde_json::json!({ "ok": true, "hostname": clean }));
                    } else {
                        ui::ok_line(&format!("renamed Tailscale node to {}", ui::bold_cyan(&clean)));
                    }
                    Ok(())
                }
                ServerTailscaleCmd::Logout => {
                    tailscale::logout_managed_node(&config::state_dir()).await?;
                    let _ = server::start_background(server::ServeOptions {
                        socket: None,
                        tailscale: false,
                        tailscale_mode: TailscaleMode::Host,
                        tailscale_hostname: None,
                        tailscale_auth_key: None,
                        port: DEFAULT_PORT,
                        allow_members: false,
                        no_exec: false,
                        no_prompt: true,
                        display: None,
                    })
                    .await;
                    if json_mode {
                        println!("{}", serde_json::json!({ "ok": true, "logged_out": true }));
                    } else {
                        ui::ok_line("logged out managed world-<device> node and cleared tsnet state");
                    }
                    Ok(())
                }
            }
        }
    }
}

