//! CLI handler for world hosts and world use.
use std::time::Duration;

use anyhow::{Result, ensure};

use crate::cli::truncate;
use crate::client::Client;
use crate::{config, tailscale, ui};
use super::subcommands::HostsCmd;

pub(crate) async fn handle_hosts(cmd: HostsCmd, json_mode: bool) -> Result<()> {
    match cmd {
        HostsCmd::List => {
            let cfg = config::load_hosts()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&cfg)?);
                return Ok(());
            }
            if cfg.hosts.is_empty() {
                println!("{}", ui::dim("No hosts saved yet."));
                ui::hint_line(&format!("discover Tailscale devices: {}", ui::cyan("world hosts discover")));
                ui::hint_line(&format!("or add one directly:        {}", ui::cyan("world hosts add mbp <tailscale-name>")));
                return Ok(());
            }
            println!("    {:<16} {:<36} {}", ui::dim("LABEL"), ui::dim("ENDPOINT"), ui::dim("OS"));
            for (name, h) in &cfg.hosts {
                let is_def = cfg.default.as_deref() == Some(name.as_str());
                let mark = if is_def { ui::bold_cyan("★") } else { ui::dim("·") };
                let lbl_raw = format!("{:<16}", name);
                let lbl = if is_def { ui::bold_cyan(&lbl_raw) } else { ui::cyan(&lbl_raw) };
                let ep = format!("{:<36}", h.endpoint);
                let os = ui::dim(h.os.as_deref().unwrap_or("-"));
                println!("  {mark} {lbl} {ep} {os}");
            }
            Ok(())
        }
        HostsCmd::Add { label, endpoint, default } => {
            ensure!(config::valid_label(&label), "invalid host label {label:?}");
            let mut norm = config::normalize_endpoint(&endpoint)?;
            let mut os = None;
            let mut ts_dns = None;
            if let Some(target) = norm.strip_prefix("tailnet://") {
                let host = target.split(':').next().unwrap_or(target);
                if let Ok((_, Some(peer))) = tailscale::resolve_peer(host).await {
                    os = Some(peer.os);
                    ts_dns = Some(peer.dns_name.clone());
                    if !peer.short_name.is_empty() && !target.contains(':') {
                        norm = format!("tailnet://{}", peer.short_name);
                    }
                }
            }
            let mut cfg = config::load_hosts()?;
            cfg.hosts.insert(
                label.clone(),
                config::HostEntry { endpoint: norm.clone(), os, tailscale_dns: ts_dns },
            );
            if default {
                cfg.default = Some(label.clone());
            }
            config::save_hosts(&cfg)?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "label": label, "endpoint": norm }));
            } else {
                ui::ok_line(&format!("added host {} → {}", ui::bold_cyan(&label), ui::cyan(&norm)));
            }
            Ok(())
        }
        HostsCmd::Remove { label } => {
            let mut cfg = config::load_hosts()?;
            let removed = cfg.hosts.remove(&label).is_some();
            if cfg.default.as_deref() == Some(label.as_str()) {
                cfg.default = None;
            }
            config::save_hosts(&cfg)?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "removed": removed }));
            } else if removed {
                ui::ok_line(&format!("removed host {}", ui::cyan(&label)));
            } else {
                println!("{}", ui::dim(&format!("host {label} not found")));
            }
            Ok(())
        }
        HostsCmd::Default { label } => {
            let mut cfg = config::load_hosts()?;
            if label == "local" || label == "none" || label == "-" {
                cfg.default = None;
                config::save_hosts(&cfg)?;
                ui::ok_line("default target reset to local");
                return Ok(());
            }
            ensure!(cfg.hosts.contains_key(&label), "unknown host {label:?} (add it with 'world hosts add')");
            cfg.default = Some(label.clone());
            config::save_hosts(&cfg)?;
            ui::ok_line(&format!("default host set to {}", ui::bold_cyan(&label)));
            Ok(())
        }
        HostsCmd::Check => {
            let cfg = config::load_hosts()?;
            let mut rows = Vec::new();
            for (name, h) in &cfg.hosts {
                let res = match Client::resolve(Some(&h.endpoint), None, Duration::from_secs(3), false).await {
                    Ok(c) => match c.status().await {
                        Ok(st) => Ok(st),
                        Err(e) => Err(format!("{e:#}")),
                    },
                    Err(e) => Err(format!("{e:#}")),
                };
                if json_mode {
                    rows.push(serde_json::json!({
                        "label": name,
                        "endpoint": h.endpoint,
                        "reachable": res.is_ok(),
                        "status": res.as_ref().ok(),
                        "error": res.as_ref().err(),
                    }));
                } else {
                    match res {
                        Ok(st) => println!(
                            "  {}  {:<16} {:<32} {} {} {}",
                            ui::dot_ok("ok  "),
                            ui::cyan(name),
                            ui::dim(&h.endpoint),
                            ui::dim(&format!("{} {}×{}", st.platform, st.screen.0, st.screen.1)),
                            ui::flag("ax", st.accessibility),
                            ui::flag("sr", st.screen_recording),
                        ),
                        Err(e) => println!(
                            "  {}  {:<16} {:<32} {}",
                            ui::dot_err("down"),
                            ui::cyan(name),
                            ui::dim(&h.endpoint),
                            ui::red(&truncate(&e, 60))
                        ),
                    }
                }
            }
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            }
            Ok(())
        }
        HostsCmd::Discover { add } => {
            let (me, peers) = tailscale::status(true).await?;
            let owned: Vec<_> = peers.into_iter().filter(|p| p.user_id == me.user_id).collect();
            let mut cfg = config::load_hosts()?;
            let mut results = Vec::new();

            let mut futs = Vec::new();
            for p in owned {
                futs.push(tokio::spawn(async move {
                    let world_st = if p.online {
                        match Client::resolve(Some(&p.ip.to_string()), None, Duration::from_millis(1500), false).await {
                            Ok(c) => c.status().await.ok(),
                            Err(_) => None,
                        }
                    } else {
                        None
                    };
                    (p, world_st)
                }));
            }
            for f in futs {
                if let Ok((p, st)) = f.await {
                    if add && st.is_some() && !p.short_name.is_empty() {
                        cfg.hosts.entry(p.short_name.clone()).or_insert(config::HostEntry {
                            endpoint: format!("tailnet://{}", p.short_name),
                            os: Some(p.os.clone()),
                            tailscale_dns: Some(p.dns_name.clone()),
                        });
                    }
                    results.push((p, st));
                }
            }
            if add {
                config::save_hosts(&cfg)?;
            }
            if json_mode {
                let out: Vec<_> = results
                    .iter()
                    .map(|(p, st)| serde_json::json!({ "peer": p, "world": st }))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                ui::kv("this device", &format!("{} {}", ui::bold_cyan(&me.dns_name), ui::dim(&format!("({})", me.ip))));
                println!();
                println!(
                    "  {:<9} {:<28} {:<15} {:<8} {}",
                    ui::dim("STATUS"),
                    ui::dim("DEVICE"),
                    ui::dim("IP"),
                    ui::dim("OS"),
                    ui::dim("WORLD")
                );
                for (p, st) in &results {
                    let net = if p.online { ui::dot_ok("online ") } else { ui::dot_off("offline") };
                    let name_raw = format!("{:<28}", truncate(&p.short_name, 28));
                    let name_s = if p.short_name.starts_with("world-") || st.is_some() {
                        ui::bold_cyan(&name_raw)
                    } else if p.online {
                        name_raw
                    } else {
                        ui::dim(&name_raw)
                    };
                    let w = match st {
                        Some(s) => ui::bold_green(&format!("world v{} {}×{}", s.version, s.screen.0, s.screen.1)),
                        None => ui::dim("—"),
                    };
                    println!(
                        "  {net}  {name_s} {:<15} {:<8} {w}",
                        ui::dim(&p.ip.to_string()),
                        ui::dim(&p.os),
                    );
                }
            }
            Ok(())
        }
    }
}

