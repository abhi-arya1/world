//! Zero-friction local bootstrap (`world setup`).
//!
//! Ensures `~/.local/bin/world` points at `~/.world/bin/world` when applicable,
//! installs World's built-in skill for detected agents via `crate::skill`, and prints a
//! `world doctor` summary.

use std::io::{self, IsTerminal, Write};
use std::path::Path;

use anyhow::Result;

use super::doctor_cmd::{
    collect_doctor_report, detect_agents, ensure_local_bin_symlink, home_dir,
    print_doctor_report, which_in_path, AgentCheck,
};
use crate::skill::{self, SkillCmd};
use crate::ui;

pub async fn handle_setup(
    connect_all: bool,
    yes: bool,
    server_arg: Option<&str>,
    json_mode: bool,
) -> Result<()> {
    let home = home_dir()?;
    let mut actions: Vec<serde_json::Value> = Vec::new();

    // 1. Ensure ~/.local/bin/world symlink when installed under ~/.world/bin/world.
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

    // 2. Detect installed agents and install built-in World skill.
    let detected = detect_agents(&home);
    let installed_agents: Vec<&AgentCheck> = detected.iter().filter(|a| a.installed).collect();

    let should_install_skills = if installed_agents.is_empty() {
        if !json_mode {
            ui::hint_line("No supported agent directories detected (~/.claude, ~/.pi, ~/.codex, ~/.config/opencode, ~/.cursor).");
        }
        false
    } else if connect_all || yes {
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

    // 3. Print doctor summary.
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
