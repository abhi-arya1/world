//! Zero-friction local bootstrap (`world setup`).
//!
//! 1. Ensures `~/.local/bin/world` points at `~/.world/bin/world` when applicable.
//! 2. Ensures the local daemon is running — on macOS, installs/updates the user LaunchAgent
//!    pointing at `World.app/Contents/MacOS/world` so TCC always attributes permissions to
//!    `World.app` (`dev.abhia.world`), never to whichever terminal emulator started it.
//! 3. On macOS, guides the user cleanly one-by-one through Accessibility, Screen Recording,
//!    and Full Disk Access (triggers native prompts on the daemon process, opens the exact
//!    System Settings pane, reveals `World.app` in Finder for Full Disk Access so zero
//!    hidden-folder hunting is ever needed, polls live, and restarts the LaunchAgent when
//!    Screen Recording or Full Disk Access needs a fresh process to pick up TCC).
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

    // 2. Ensure local daemon is running (and on macOS owned by LaunchAgent -> World.app).
    if is_local {
        let daemon_action = ensure_local_daemon(&opts, json_mode).await;
        actions.push(daemon_action);
    }

    // 3. macOS TCC permissions (Accessibility, Screen Recording, Full Disk Access).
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
        // On macOS, if the running daemon was launched from a terminal (wrong TCC identity)
        // or is an outdated version or not yet managed by LaunchAgent, migrate it cleanly now.
        #[cfg(target_os = "macos")]
        let needs_migration = {
            let wrong_identity = crate::platform::find_world_app_bundle().is_some()
                && !st.tcc_identity.as_ref().is_some_and(|id| id.is_world_bundle);
            let old_ver = st.version != env!("CARGO_PKG_VERSION");
            let missing_agent = !crate::server::service::is_launchagent_installed();
            wrong_identity || old_ver || missing_agent
        };
        #[cfg(not(target_os = "macos"))]
        let needs_migration = st.version != env!("CARGO_PKG_VERSION");

        if !needs_migration {
            return serde_json::json!({
                "step": "daemon",
                "status": "unchanged",
                "detail": format!("running v{} (pid {})", st.version, st.pid),
            });
        }

        match server::restart_background().await {
            Ok(_) => {
                let msg = "migrated local daemon to World LaunchAgent";
                if !json_mode {
                    ui::ok_line(msg);
                }
                return serde_json::json!({ "step": "daemon", "status": "ok", "detail": msg });
            }
            Err(e) => {
                if !json_mode {
                    println!("  {} daemon migration failed: {e:#}", ui::yellow("warn:"));
                }
                return serde_json::json!({ "step": "daemon", "status": "warn", "detail": format!("{e:#}") });
            }
        }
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
    let (mut sr, mut ax, mut fda, tcc, via_daemon) = read_macos_permission_state(&cli).await;

    if sr && ax && fda {
        if !json_mode {
            ui::ok_line("macOS permissions already granted (Accessibility, Screen Recording & Full Disk Access)");
        }
        return serde_json::json!({
            "step": "macos_permissions",
            "status": "ok",
            "screen_recording": true,
            "accessibility": true,
            "full_disk_access": true,
            "source": if via_daemon { "daemon" } else { "cli" },
        });
    }

    // Trigger native TCC prompts from the daemon process so macOS pre-populates World.app
    // in Privacy & Security -> Accessibility and Screen Recording automatically.
    if (!sr || !ax) && via_daemon {
        if let Ok(v) = cli.prompt_permissions().await {
            if let Some(b) = v.get("screen_recording").and_then(|x| x.as_bool()) {
                sr = b;
            }
            if let Some(b) = v.get("accessibility").and_then(|x| x.as_bool()) {
                ax = b;
            }
            if let Some(b) = v.get("full_disk_access").and_then(|x| x.as_bool()) {
                fda = b;
            }
        }
    } else if !sr || !ax {
        let rep = crate::platform::prompt_missing_permissions();
        sr = rep.screen_recording_granted;
        ax = rep.accessibility_granted;
        fda = rep.full_disk_access_granted;
    }

    if sr && ax && fda {
        if !json_mode {
            ui::ok_line("macOS permissions granted (Accessibility, Screen Recording & Full Disk Access)");
        }
        return serde_json::json!({
            "step": "macos_permissions",
            "status": "ok",
            "screen_recording": true,
            "accessibility": true,
            "full_disk_access": true,
        });
    }

    let app_bundle = crate::platform::find_world_app_bundle();
    let target_label = app_bundle
        .as_ref()
        .map(|p| format!("World ({})", p.display()))
        .or_else(|| tcc.as_ref().map(|id| format!("{} ({})", id.display_name, id.path)))
        .unwrap_or_else(|| "world".to_string());

    if json_mode || !io::stdin().is_terminal() {
        return serde_json::json!({
            "step": "macos_permissions",
            "status": "pending",
            "screen_recording": sr,
            "accessibility": ax,
            "full_disk_access": fda,
            "target": target_label,
            "hint": format!("Enable {target_label} in System Settings -> Privacy & Security (Accessibility, Screen Recording, Full Disk Access), then re-run 'world setup --permissions'."),
        });
    }

    ui::heading("macOS Permissions");
    println!(
        "  {} Accessibility      {}",
        if ax { ui::green("✓") } else { ui::yellow("○") },
        if ax { "granted" } else { "missing — needed for clicks, typing, and UI tree" }
    );
    println!(
        "  {} Screen Recording   {}",
        if sr { ui::green("✓") } else { ui::yellow("○") },
        if sr { "granted" } else { "missing — needed for screenshots and virtual displays" }
    );
    println!(
        "  {} Full Disk Access   {}",
        if fda { ui::green("✓") } else { ui::yellow("○") },
        if fda { "granted" } else { "missing — needed for Messages, Mail, Safari & protected files" }
    );
    println!("  {} App to enable: {}", ui::dim("→"), ui::bold(&target_label));
    if let Some(ref id) = tcc
        && !id.is_world_bundle
    {
        println!(
            "  {} Note: macOS currently attributes this process to {} ({}).",
            ui::yellow("!"),
            id.display_name,
            id.path
        );
    }
    println!();

    // Step A: Accessibility (takes effect live without restart)
    if !ax && ask_yes_no(opts.yes, "Open Privacy & Security -> Accessibility now? [Y/n] ") {
        crate::platform::open_privacy_pane("Privacy_Accessibility");
        println!(
            "  {} Toggle {} ON in Accessibility (waiting up to 90s; Ctrl+C to skip)...",
            ui::dim("→"),
            ui::bold(&target_label)
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(90);
        while std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(700)).await;
            let (cur_sr, cur_ax, cur_fda, _, _) = read_macos_permission_state(&cli).await;
            sr = sr || cur_sr;
            fda = fda || cur_fda;
            if cur_ax {
                ax = true;
                ui::ok_line("Accessibility granted");
                break;
            }
        }
    }

    // Step B: Screen Recording (macOS caches CGPreflightScreenCaptureAccess per process,
    // so after the user toggles World ON, restarting the LaunchAgent picks it up immediately)
    if !sr && ask_yes_no(opts.yes, "Open Privacy & Security -> Screen Recording now? [Y/n] ") {
        crate::platform::open_privacy_pane("Privacy_ScreenCapture");
        println!(
            "  {} Toggle {} ON in Screen & System Audio Recording.",
            ui::dim("→"),
            ui::bold(&target_label)
        );
        println!(
            "  {} Press Enter once you've toggled it ON (World will restart the daemon and verify)...",
            ui::dim("→")
        );
        let _ = read_line_async().await;
        let _ = server::restart_background().await;
        let (post_sr, post_ax, post_fda, _, _) = read_macos_permission_state(&cli).await;
        sr = post_sr;
        ax = ax || post_ax;
        fda = fda || post_fda;
        if sr {
            ui::ok_line("Screen Recording granted");
        } else {
            println!(
                "  {} Screen Recording still not detected — waiting up to 30s...",
                ui::yellow("!")
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while std::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let _ = server::restart_background().await;
                let (cur_sr, cur_ax, cur_fda, _, _) = read_macos_permission_state(&cli).await;
                ax = ax || cur_ax;
                fda = fda || cur_fda;
                if cur_sr {
                    sr = true;
                    ui::ok_line("Screen Recording granted");
                    break;
                }
            }
        }
    }

    // Step C: Full Disk Access (Apple has no auto-prompt API for FDA, so open the pane + reveal World.app in Finder)
    if !fda && ask_yes_no(opts.yes, "Open Privacy & Security -> Full Disk Access now? [Y/n] ") {
        crate::platform::open_privacy_pane("Privacy_AllFiles");
        if let Some(ref app) = app_bundle {
            crate::platform::reveal_in_finder(app);
            println!(
                "  {} Drag {} from Finder into the Full Disk Access list (or click '+' -> Applications -> World).",
                ui::dim("→"),
                ui::bold(&app.display().to_string())
            );
        } else {
            let exe = crate::platform::preferred_daemon_executable();
            crate::platform::reveal_in_finder(&exe);
            println!(
                "  {} Drag {} from Finder into the Full Disk Access list.",
                ui::dim("→"),
                ui::bold(&exe.display().to_string())
            );
        }
        println!(
            "  {} Press Enter once you've added and toggled {} ON (or Ctrl+C to skip)...",
            ui::dim("→"),
            ui::bold(&target_label)
        );
        let _ = read_line_async().await;
        let _ = server::restart_background().await;
        let (post_sr, post_ax, post_fda, _, _) = read_macos_permission_state(&cli).await;
        sr = sr || post_sr;
        ax = ax || post_ax;
        fda = post_fda;
        if fda {
            ui::ok_line("Full Disk Access granted");
        } else {
            println!(
                "  {} Full Disk Access still not detected — waiting up to 30s...",
                ui::yellow("!")
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while std::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let (_, _, cur_fda, _, _) = read_macos_permission_state(&cli).await;
                if cur_fda {
                    fda = true;
                    ui::ok_line("Full Disk Access granted");
                    break;
                }
            }
        }
    }

    let all_ok = sr && ax && fda;
    if all_ok {
        ui::ok_line("All macOS permissions verified");
    } else if !sr || !fda {
        println!();
        ui::hint_line(
            "If you just toggled Screen Recording or Full Disk Access, run 'world server restart && world doctor' to verify.",
        );
    }

    serde_json::json!({
        "step": "macos_permissions",
        "status": if all_ok { "ok" } else { "pending" },
        "screen_recording": sr,
        "accessibility": ax,
        "full_disk_access": fda,
    })
}

#[cfg(target_os = "macos")]
fn ask_yes_no(auto_yes: bool, prompt: &str) -> bool {
    if auto_yes {
        return true;
    }
    print!("{prompt}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
    let ans = line.trim().to_ascii_lowercase();
    ans.is_empty() || ans == "y" || ans == "yes"
}

#[cfg(target_os = "macos")]
async fn read_macos_permission_state(
    cli: &Client,
) -> (bool, bool, bool, Option<crate::platform::TccIdentity>, bool) {
    if let Ok(st) = cli.status().await {
        (
            st.screen_recording,
            st.accessibility,
            st.full_disk_access.unwrap_or(false),
            st.tcc_identity,
            true,
        )
    } else {
        let p = crate::platform::check_permissions();
        (
            p.screen_recording,
            p.accessibility,
            p.full_disk_access,
            crate::platform::current_tcc_identity(),
            false,
        )
    }
}

#[cfg(target_os = "macos")]
async fn read_line_async() -> Result<String> {
    tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        Ok(line)
    })
    .await?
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
