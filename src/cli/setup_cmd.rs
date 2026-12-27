//! Zero-friction local bootstrap (`world setup`).
//!
//! 1. Ensures `~/.local/bin/world` points at `~/.world/bin/world` when applicable.
//! 2. Ensures the local daemon is running (or optionally installed as a login service).
//! 3. On macOS, guides the user cleanly through Screen Recording & Accessibility TCC permissions
//!    (triggers native prompts on the daemon process itself, opens the exact System Settings pane,
//!    and polls until both grants turn green — restarting the daemon if Screen Recording needed a
//!    fresh process to pick up TCC).
//! 4. Installs World's built-in skill for detected agents via `crate::skill`.
//! 5. Prints a `world doctor` health summary.

use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::Result;

use super::doctor_cmd::{
    AgentCheck, collect_doctor_report, detect_agents, ensure_local_bin_symlink, home_dir,
    print_doctor_report, which_in_path,
};
use crate::client::Client;
use crate::server;
use crate::skill::{self, SkillCmd};
use crate::tailscale::TailscaleMode;
use crate::types::DEFAULT_PORT;
use crate::ui;

pub struct SetupOptions {
    pub connect_all: bool,
    pub yes: bool,
    pub skip_permissions: bool,
    pub permissions_only: bool,
    pub install_service: bool,
}

pub async fn handle_setup(
    opts: SetupOptions,
    server_arg: Option<&str>,
    json_mode: bool,
) -> Result<()> {
    let home = home_dir()?;
    let mut actions: Vec<serde_json::Value> = Vec::new();
    let is_local = server_arg.is_none() || matches!(server_arg, Some("local" | "localhost"));

    // 1. Ensure ~/.local/bin/world symlink when installed under ~/.world/bin/world.
    if !opts.permissions_only {
        let symlink_outcome = ensure_local_bin_symlink(&home);
        match &symlink_outcome {
            Ok(Some(msg)) => {
                if !json_mode {
                    ui::ok_line(msg);
                }
                actions.push(serde_json::json!({ "step": "symlink", "status": "ok", "detail": msg }));
            }
            Ok(None) => {
                actions.push(serde_json::json!({ "step": "symlink", "status": "unchanged" }));
            }
            Err(e) => {
                if !json_mode {
                    println!("  {} symlink skipped: {e:#}", ui::yellow("warn:"));
                }
                actions.push(serde_json::json!({
                    "step": "symlink",
                    "status": "warn",
                    "detail": format!("{e:#}"),
                }));
            }
        }
    }

    // 2. Ensure local daemon is running (or install login service if requested).
    if is_local {
        let daemon_action = ensure_local_daemon(&opts, json_mode).await;
        actions.push(daemon_action);
    }

    // 3. macOS TCC permissions (Screen Recording + Accessibility).
    #[cfg(target_os = "macos")]
    if is_local && !opts.skip_permissions {
        let perm_action = guide_macos_permissions(&opts, json_mode).await;
        actions.push(perm_action);
    }
    #[cfg(not(target_os = "macos"))]
    if !opts.skip_permissions && opts.permissions_only && !json_mode {
        ui::ok_line("No OS permission prompts required on Linux.");
    }

    // 4. Detect installed agents and install built-in World skill.
    if !opts.permissions_only {
        let detected = detect_agents(&home);
        let installed_agents: Vec<&AgentCheck> = detected.iter().filter(|a| a.installed).collect();

        let should_install_skills = if installed_agents.is_empty() {
            if !json_mode {
                ui::hint_line(
                    "No supported agent directories detected (~/.claude, ~/.pi, ~/.codex, ~/.config/opencode, ~/.cursor).",
                );
            }
            false
        } else if opts.connect_all || opts.yes {
            true
        } else if !json_mode && io::stdin().is_terminal() {
            let names: Vec<&str> = installed_agents.iter().map(|a| a.name).collect();
            print!(
                "Install World skill for {}? [Y/n] ",
                ui::bold(&names.join(", "))
            );
            let _ = io::stdout().flush();
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            let ans = line.trim().to_ascii_lowercase();
            ans.is_empty() || ans == "y" || ans == "yes"
        } else {
            false
        };

        if should_install_skills {
            if !json_mode {
                ui::heading("Agent skills");
            }
            let skill_res = if json_mode {
                install_skills_quiet(&home)
            } else {
                skill::handle_skill(
                    Some(SkillCmd::Setup {
                        agents: vec![],
                        project: false,
                        dry_run: false,
                        force: false,
                    }),
                    false,
                )
                .map(|_| vec!["installed via world skill setup".to_string()])
            };
            match skill_res {
                Ok(details) => {
                    actions.push(serde_json::json!({
                        "step": "skills",
                        "status": "ok",
                        "details": details,
                    }));
                }
                Err(e) => {
                    if !json_mode {
                        println!("  {} skill setup failed: {e:#}", ui::yellow("warn:"));
                    }
                    actions.push(serde_json::json!({
                        "step": "skills",
                        "status": "warn",
                        "detail": format!("{e:#}"),
                    }));
                }
            }
        } else if !installed_agents.is_empty() {
            let hint = "re-run with `world setup --connect-all` (or `--yes`) to install World's skill non-interactively";
            if !json_mode {
                ui::hint_line(hint);
            }
            actions.push(serde_json::json!({
                "step": "skills",
                "status": "skipped",
                "hint": hint,
            }));
        }
    }

    // 5. Print doctor summary.
    let report = collect_doctor_report(server_arg).await;
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": report.ok,
                "actions": actions,
                "doctor": report,
            }))?
        );
    } else {
        println!();
        print_doctor_report(&report);
    }
    Ok(())
}

async fn ensure_local_daemon(opts: &SetupOptions, json_mode: bool) -> serde_json::Value {
    let cli = Client::local();
    if opts.install_service {
        match server::install_service(true, TailscaleMode::Auto, None, DEFAULT_PORT, false, false, true) {
            Ok(msg) => {
                for _ in 0..30 {
                    if cli.status().await.is_ok() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                if !json_mode {
                    ui::ok_line(&msg);
                }
                return serde_json::json!({ "step": "daemon", "status": "ok", "detail": msg });
            }
            Err(e) => {
                if !json_mode {
                    println!("  {} service install failed: {e:#}", ui::yellow("warn:"));
                }
                return serde_json::json!({ "step": "daemon", "status": "warn", "detail": format!("{e:#}") });
            }
        }
    }

    if let Ok(st) = cli.status().await {
        return serde_json::json!({
            "step": "daemon",
            "status": "unchanged",
            "detail": format!("running v{} (pid {})", st.version, st.pid),
        });
    }

    match server::start_background(server::ServeOptions {
        socket: None,
        tailscale: false,
        tailscale_mode: TailscaleMode::Auto,
        tailscale_hostname: None,
        tailscale_auth_key: None,
        port: DEFAULT_PORT,
        allow_members: false,
        no_exec: false,
        no_prompt: true,
        display: None,
    })
    .await
    {
        Ok(_) => {
            if !json_mode {
                ui::ok_line("started local world daemon");
            }
            serde_json::json!({ "step": "daemon", "status": "ok", "detail": "started local daemon" })
        }
        Err(e) => {
            if !json_mode {
                println!("  {} could not start local daemon: {e:#}", ui::yellow("warn:"));
            }
            serde_json::json!({ "step": "daemon", "status": "warn", "detail": format!("{e:#}") })
        }
    }
}

#[cfg(target_os = "macos")]
async fn guide_macos_permissions(opts: &SetupOptions, json_mode: bool) -> serde_json::Value {
    let cli = Client::local();
    let (mut sr, mut ax, via_daemon) = read_macos_permission_state(&cli).await;

    if sr && ax {
        if !json_mode {
            ui::ok_line("macOS permissions already granted (Accessibility & Screen Recording)");
        }
        return serde_json::json!({
            "step": "macos_permissions",
            "status": "ok",
            "screen_recording": true,
            "accessibility": true,
            "source": if via_daemon { "daemon" } else { "cli" },
        });
    }

    // Trigger native TCC prompts from the daemon process (when running) so macOS registers
    // the exact responsible identity (LaunchAgent / dev.abhia.world.cli or parent terminal).
    if via_daemon {
        if let Ok(v) = cli.prompt_permissions().await {
            if let Some(b) = v.get("screen_recording").and_then(|x| x.as_bool()) {
                sr = b;
            }
            if let Some(b) = v.get("accessibility").and_then(|x| x.as_bool()) {
                ax = b;
            }
        }
    } else {
        let rep = crate::platform::prompt_missing_permissions();
        sr = rep.screen_recording_granted;
        ax = rep.accessibility_granted;
    }

    if sr && ax {
        if !json_mode {
            ui::ok_line("macOS permissions granted (Accessibility & Screen Recording)");
        }
        return serde_json::json!({
            "step": "macos_permissions",
            "status": "ok",
            "screen_recording": true,
            "accessibility": true,
        });
    }

    if json_mode || !io::stdin().is_terminal() {
        return serde_json::json!({
            "step": "macos_permissions",
            "status": "pending",
            "screen_recording": sr,
            "accessibility": ax,
            "hint": "Enable world in System Settings -> Privacy & Security (Accessibility & Screen Recording), then re-run 'world setup'.",
        });
    }

    ui::heading("macOS Permissions");
    println!(
        "  {} Accessibility     {}",
        if ax { ui::green("✓") } else { ui::yellow("!") },
        if ax { "granted" } else { "missing — needed for clicks, typing, and UI tree (AX)" }
    );
    println!(
        "  {} Screen Recording  {}",
        if sr { ui::green("✓") } else { ui::yellow("!") },
        if sr { "granted" } else { "missing — needed for screenshots and virtual displays" }
    );
    println!();

    let should_open = if opts.yes {
        true
    } else {
        print!("Open System Settings to grant missing permissions now? [Y/n] ");
        let _ = io::stdout().flush();
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
        let ans = line.trim().to_ascii_lowercase();
        ans.is_empty() || ans == "y" || ans == "yes"
    };

    if should_open {
        crate::platform::open_permission_settings(!sr, !ax);
        println!(
            "  {} Toggle {} on in System Settings (if running from Terminal/Ghostty/iTerm, toggle that app or `world`).",
            ui::dim("→"),
            ui::bold("world")
        );
        println!(
            "  {} Waiting for macOS to report both permissions granted (press Ctrl+C to skip)...",
            ui::dim("→")
        );

        let initial_sr = sr;
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        while std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(800)).await;
            let (cur_sr, cur_ax, _) = read_macos_permission_state(&cli).await;
            if cur_ax && !ax {
                ax = true;
                ui::ok_line("Accessibility granted");
            }
            if cur_sr && !sr {
                sr = true;
                ui::ok_line("Screen Recording granted");
            }
            if sr && ax {
                break;
            }
            // Note: on some macOS versions, Screen Recording changes take effect only for
            // newly-spawned processes (CGPreflightScreenCaptureAccess caches per process).
            // Once Accessibility is granted, check the CLI process too or offer a clean restart.
            if !initial_sr && ax && !sr {
                let (cli_sr, _) = crate::platform::check_permissions();
                if cli_sr {
                    sr = true;
                    ui::ok_line("Screen Recording granted (restarting daemon so it picks up the new grant)");
                    restart_local_daemon_preserving_mode(&cli).await;
                    break;
                }
            }
        }
    }

    if sr && ax {
        ui::ok_line("All macOS permissions verified");
        serde_json::json!({
            "step": "macos_permissions",
            "status": "ok",
            "screen_recording": true,
            "accessibility": true,
        })
    } else {
        println!();
        ui::hint_line(
            "Note: macOS sometimes requires restarting the daemon after toggling Screen Recording:",
        );
        ui::hint_line("  world server stop && world server start && world doctor");
        serde_json::json!({
            "step": "macos_permissions",
            "status": "pending",
            "screen_recording": sr,
            "accessibility": ax,
        })
    }
}

#[cfg(target_os = "macos")]
async fn read_macos_permission_state(cli: &Client) -> (bool, bool, bool) {
    if let Ok(st) = cli.status().await {
        (st.screen_recording, st.accessibility, true)
    } else {
        let (sr, ax) = crate::platform::check_permissions();
        (sr, ax, false)
    }
}

#[cfg(target_os = "macos")]
async fn restart_local_daemon_preserving_mode(cli: &Client) {
    let prev = cli.status().await.ok();
    let use_ts = prev.as_ref().is_some_and(|s| s.tailscale_ip.is_some() || s.tailscale_mode.is_some());
    let no_exec = prev.as_ref().is_some_and(|s| !s.exec_enabled);
    let _ = server::stop_background();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = server::start_background(server::ServeOptions {
        socket: None,
        tailscale: use_ts,
        tailscale_mode: TailscaleMode::Auto,
        tailscale_hostname: None,
        tailscale_auth_key: None,
        port: DEFAULT_PORT,
        allow_members: false,
        no_exec,
        no_prompt: true,
        display: None,
    })
    .await;
}

/// Quietly install World's skill for detected agents when running `world setup --json`.
fn install_skills_quiet(home: &Path) -> Result<Vec<String>> {
    let content = skill::rendered_skill_md();
    let mut written = Vec::new();
    let targets = [
        (
            "claude",
            home.join(".claude").exists() || which_in_path("claude").is_some(),
            home.join(".claude/skills/world"),
        ),
        (
            "agents-shared",
            home.join(".codex").exists()
                || home.join(".pi").exists()
                || home.join(".config/opencode").exists()
                || which_in_path("codex").is_some()
                || which_in_path("pi").is_some()
                || which_in_path("opencode").is_some(),
            home.join(".agents/skills/world"),
        ),
    ];
    for (label, present, dir) in targets {
        if !present {
            continue;
        }
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("SKILL.md");
        if path.exists() {
            let existing = std::fs::read_to_string(&path).unwrap_or_default();
            if existing == content {
                written.push(format!("{label}: unchanged"));
                continue;
            }
            if !existing.contains("managed-by: world-skill") {
                written.push(format!("{label}: skipped (foreign SKILL.md)"));
                continue;
            }
        }
        std::fs::write(&path, &content)?;
        written.push(format!("{label}: installed at {}", path.display()));
    }
    Ok(written)
}
