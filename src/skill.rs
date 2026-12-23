//! `world skill` — show, inspect, install, and remove the built-in agent skill.
//!
//! Embeds `skills/world/SKILL.md` directly into the `world` binary so upgrading
//! World automatically carries the latest workflow-first skill, and `world skill setup`
//! idempotently installs it into detected coding agents (Claude Code, Codex, OpenCode,
//! Pi, Antigravity) or the shared `~/.agents/skills/world` directory.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use serde::Serialize;

use crate::ui;

/// Embedded workflow-first skill guide (single source of truth in `skills/world/SKILL.md`).
pub const SKILL_MD: &str = include_str!("../skills/world/SKILL.md");

const SKILL_NAME: &str = "world";
const MANAGED_MARKER: &str = "<!-- managed-by: world-skill -->\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    Opencode,
    Pi,
    Agy,
}

impl AgentKind {
    const ALL: &'static [AgentKind] = &[
        AgentKind::Claude,
        AgentKind::Codex,
        AgentKind::Opencode,
        AgentKind::Pi,
        AgentKind::Agy,
    ];

    fn display_name(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude Code",
            AgentKind::Codex => "Codex",
            AgentKind::Opencode => "OpenCode",
            AgentKind::Pi => "Pi",
            AgentKind::Agy => "Antigravity CLI",
        }
    }

    fn key(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
            AgentKind::Agy => "agy",
        }
    }

    /// Detect whether this agent appears installed on the machine.
    fn is_installed(self, home: &Path) -> bool {
        match self {
            AgentKind::Claude => {
                which_exists("claude")
                    || env_dir("CLAUDE_CONFIG_DIR").is_some_and(|p| p.exists())
                    || home.join(".claude").exists()
            }
            AgentKind::Codex => {
                which_exists("codex")
                    || env_dir("CODEX_HOME").is_some_and(|p| p.exists())
                    || home.join(".codex").exists()
            }
            AgentKind::Opencode => {
                which_exists("opencode")
                    || home.join(".config/opencode").exists()
                    || home.join(".opencode").exists()
            }
            AgentKind::Pi => {
                which_exists("pi")
                    || env_dir("PI_CODING_AGENT_DIR").is_some_and(|p| p.exists())
                    || home.join(".pi").exists()
            }
            AgentKind::Agy => {
                which_exists("agy") || home.join(".gemini/antigravity").exists()
            }
        }
    }

    /// Primary skill directory for this agent (account-level or `--project`).
    fn skill_dir(self, home: &Path, project_root: Option<&Path>) -> PathBuf {
        if let Some(root) = project_root {
            return match self {
                AgentKind::Claude => root.join(".claude/skills").join(SKILL_NAME),
                AgentKind::Codex | AgentKind::Opencode | AgentKind::Pi | AgentKind::Agy => {
                    root.join(".agents/skills").join(SKILL_NAME)
                }
            };
        }
        match self {
            AgentKind::Claude => env_dir("CLAUDE_CONFIG_DIR")
                .unwrap_or_else(|| home.join(".claude"))
                .join("skills")
                .join(SKILL_NAME),
            AgentKind::Codex | AgentKind::Opencode | AgentKind::Pi | AgentKind::Agy => {
                home.join(".agents/skills").join(SKILL_NAME)
            }
        }
    }

    /// Legacy/alternate skill locations cleaned up by `remove` if managed by World.
    fn legacy_skill_dirs(self, home: &Path, project_root: Option<&Path>) -> Vec<PathBuf> {
        if project_root.is_some() {
            return Vec::new();
        }
        match self {
            AgentKind::Pi => vec![env_dir("PI_CODING_AGENT_DIR")
                .unwrap_or_else(|| home.join(".pi/agent"))
                .join("skills")
                .join(SKILL_NAME)],
            AgentKind::Codex => vec![env_dir("CODEX_HOME")
                .unwrap_or_else(|| home.join(".codex"))
                .join("skills")
                .join(SKILL_NAME)],
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum SkillCmd {
    /// Print the embedded SKILL.md to stdout
    Show,
    /// Report whether World's skill is installed for each agent (read-only)
    Status {
        /// Inspect the current repository instead of your account
        #[arg(long)]
        project: bool,
    },
    /// Install or update World's skill into detected agents (idempotent)
    Setup {
        /// Target only specific agent(s) (repeatable)
        #[arg(long = "agent", value_enum)]
        agents: Vec<AgentKind>,
        /// Install into the current repository instead of your account
        #[arg(long)]
        project: bool,
        /// Show what would change without modifying any files
        #[arg(long)]
        dry_run: bool,
        /// Replace an existing `world` skill not managed by World
        #[arg(long)]
        force: bool,
    },
    /// Remove World-managed skill files from agents
    Remove {
        /// Target only specific agent(s) (repeatable)
        #[arg(long = "agent", value_enum)]
        agents: Vec<AgentKind>,
        /// Remove from the current repository instead of your account
        #[arg(long)]
        project: bool,
        /// Show what would change without modifying any files
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillState {
    Current,
    Outdated,
    Missing,
    Foreign,
    Unreadable,
}

impl SkillState {
    fn as_str(self) -> &'static str {
        match self {
            SkillState::Current => "current",
            SkillState::Outdated => "outdated",
            SkillState::Missing => "missing",
            SkillState::Foreign => "foreign",
            SkillState::Unreadable => "unreadable",
        }
    }
}

#[derive(Debug, Serialize)]
struct AgentStatusRow {
    agent: &'static str,
    name: &'static str,
    found: bool,
    state: SkillState,
    path: String,
}

#[derive(Debug, Serialize)]
struct ActionResultRow {
    path: String,
    action: &'static str,
    agents: Vec<&'static str>,
}

/// Render the managed SKILL.md payload written to disk.
pub fn rendered_skill_md() -> String {
    // Keep YAML frontmatter at byte 0 (required by agent skill loaders),
    // and place the managed marker right after the closing `---` fence.
    if let Some(rest) = SKILL_MD.strip_prefix("---\n")
        && let Some(end_idx) = rest.find("\n---\n")
    {
        let split_at = 4 + end_idx + 5;
        let (frontmatter, body) = SKILL_MD.split_at(split_at);
        return format!("{frontmatter}{MANAGED_MARKER}{body}");
    }
    format!("{MANAGED_MARKER}{SKILL_MD}")
}

fn is_managed_by_world(content: &str) -> bool {
    content.contains(MANAGED_MARKER)
}

fn inspect_skill_dir(dir: &Path, expected: &str) -> SkillState {
    let file = dir.join("SKILL.md");
    if !file.exists() {
        return SkillState::Missing;
    }
    match std::fs::read_to_string(&file) {
        Ok(content) => {
            if content == expected {
                SkillState::Current
            } else if is_managed_by_world(&content) {
                SkillState::Outdated
            } else {
                SkillState::Foreign
            }
        }
        Err(_) => SkillState::Unreadable,
    }
}

pub fn handle_skill(cmd: Option<SkillCmd>, json: bool) -> Result<()> {
    match cmd {
        None | Some(SkillCmd::Show) => {
            print!("{}", SKILL_MD);
            Ok(())
        }
        Some(SkillCmd::Status { project }) => run_status(project, json),
        Some(SkillCmd::Setup { agents, project, dry_run, force }) => {
            run_setup(&agents, project, dry_run, force, json)
        }
        Some(SkillCmd::Remove { agents, project, dry_run }) => {
            run_remove(&agents, project, dry_run, json)
        }
    }
}

fn run_status(project: bool, json: bool) -> Result<()> {
    let home = home_dir()?;
    let project_root = if project { Some(std::env::current_dir()?) } else { None };
    let expected = rendered_skill_md();

    let rows: Vec<AgentStatusRow> = AgentKind::ALL
        .iter()
        .map(|&agent| {
            let dir = agent.skill_dir(&home, project_root.as_deref());
            let state = inspect_skill_dir(&dir, &expected);
            AgentStatusRow {
                agent: agent.key(),
                name: agent.display_name(),
                found: agent.is_installed(&home),
                state,
                path: display_path(&dir, &home),
            }
        })
        .collect();

    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }

    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let found_tag = if row.found {
            ui::green("(found)")
        } else {
            ui::dim("(not found)")
        };
        println!("{} {}", ui::bold(row.name), found_tag);
        let state_str = match row.state {
            SkillState::Current => ui::green(&format!("{:<11}", row.state.as_str())),
            SkillState::Outdated => ui::yellow(&format!("{:<11}", row.state.as_str())),
            SkillState::Missing => ui::dim(&format!("{:<11}", row.state.as_str())),
            SkillState::Foreign | SkillState::Unreadable => {
                ui::red(&format!("{:<11}", row.state.as_str()))
            }
        };
        println!("  {}  {}  {}", ui::dim("skill"), state_str, row.path);
    }
    Ok(())
}

fn run_setup(
    requested: &[AgentKind],
    project: bool,
    dry_run: bool,
    force: bool,
    json: bool,
) -> Result<()> {
    let home = home_dir()?;
    let project_root = if project { Some(std::env::current_dir()?) } else { None };
    let expected = rendered_skill_md();

    let targets: Vec<AgentKind> = if !requested.is_empty() {
        let mut set = BTreeSet::new();
        for &a in requested {
            set.insert(a);
        }
        set.into_iter().collect()
    } else {
        let detected: Vec<AgentKind> = AgentKind::ALL
            .iter()
            .copied()
            .filter(|a| a.is_installed(&home))
            .collect();
        if detected.is_empty() {
            // Fall back to shared ~/.agents/skills/world (or ./.agents/skills/world)
            vec![AgentKind::Codex]
        } else {
            detected
        }
    };

    // Group agents that share the same destination directory so each path is written once.
    let mut dir_groups: Vec<(PathBuf, Vec<AgentKind>)> = Vec::new();
    for agent in targets {
        let dir = agent.skill_dir(&home, project_root.as_deref());
        if let Some((_, list)) = dir_groups.iter_mut().find(|(d, _)| d == &dir) {
            list.push(agent);
        } else {
            dir_groups.push((dir, vec![agent]));
        }
    }

    let mut results = Vec::new();
    let mut had_conflict = false;

    for (dir, agents) in dir_groups {
        let state = inspect_skill_dir(&dir, &expected);
        let action = match state {
            SkillState::Current => "unchanged",
            SkillState::Missing | SkillState::Outdated => {
                if !dry_run {
                    write_skill_dir(&dir, &expected)?;
                }
                if state == SkillState::Missing {
                    if dry_run { "would_install" } else { "installed" }
                } else if dry_run {
                    "would_update"
                } else {
                    "updated"
                }
            }
            SkillState::Foreign => {
                if force {
                    if !dry_run {
                        write_skill_dir(&dir, &expected)?;
                    }
                    if dry_run { "would_replace" } else { "replaced" }
                } else {
                    had_conflict = true;
                    "conflict"
                }
            }
            SkillState::Unreadable => {
                had_conflict = true;
                "unreadable"
            }
        };

        results.push(ActionResultRow {
            path: display_path(&dir, &home),
            action,
            agents: agents.iter().map(|a| a.key()).collect(),
        });
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&results)?);
    } else {
        for row in &results {
            let label = match row.action {
                "installed" | "updated" | "replaced" => ui::green(&format!("{:<13}", row.action)),
                "would_install" | "would_update" | "would_replace" => {
                    ui::cyan(&format!("{:<13}", row.action))
                }
                "unchanged" => ui::dim(&format!("{:<13}", row.action)),
                _ => ui::red(&format!("{:<13}", row.action)),
            };
            let agent_list = row.agents.join(", ");
            println!("{} {} {}", label, row.path, ui::dim(&format!("({agent_list})")));
        }
        if had_conflict {
            eprintln!(
                "{}",
                ui::yellow("Some existing `world` skills were not installed by World; pass --force to replace them.")
            );
        }
    }

    if had_conflict {
        bail!("existing non-World skill conflict (re-run with --force to replace)");
    }
    Ok(())
}

fn run_remove(requested: &[AgentKind], project: bool, dry_run: bool, json: bool) -> Result<()> {
    let home = home_dir()?;
    let project_root = if project { Some(std::env::current_dir()?) } else { None };
    let expected = rendered_skill_md();

    let targets: Vec<AgentKind> = if !requested.is_empty() {
        requested.to_vec()
    } else {
        AgentKind::ALL.to_vec()
    };

    let mut seen_dirs = BTreeSet::new();
    let mut dirs_to_check: Vec<(PathBuf, Vec<&'static str>)> = Vec::new();
    for agent in targets {
        let mut candidates = vec![agent.skill_dir(&home, project_root.as_deref())];
        candidates.extend(agent.legacy_skill_dirs(&home, project_root.as_deref()));
        for dir in candidates {
            if seen_dirs.insert(dir.clone()) {
                dirs_to_check.push((dir, vec![agent.key()]));
            } else if let Some((_, list)) = dirs_to_check.iter_mut().find(|(d, _)| d == &dir)
                && !list.contains(&agent.key())
            {
                list.push(agent.key());
            }
        }
    }

    let mut results = Vec::new();
    for (dir, agents) in dirs_to_check {
        let state = inspect_skill_dir(&dir, &expected);
        let action = match state {
            SkillState::Missing => continue,
            SkillState::Current | SkillState::Outdated => {
                if !dry_run {
                    let file = dir.join("SKILL.md");
                    let _ = std::fs::remove_file(&file);
                    let _ = std::fs::remove_dir(&dir);
                }
                if dry_run { "would_remove" } else { "removed" }
            }
            SkillState::Foreign => "skipped_foreign",
            SkillState::Unreadable => "unreadable",
        };
        results.push(ActionResultRow {
            path: display_path(&dir, &home),
            action,
            agents,
        });
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&results)?);
    } else if results.is_empty() {
        println!("{}", ui::dim("No World-managed skill files found."));
    } else {
        for row in &results {
            let label = match row.action {
                "removed" => ui::green(&format!("{:<15}", row.action)),
                "would_remove" => ui::cyan(&format!("{:<15}", row.action)),
                _ => ui::yellow(&format!("{:<15}", row.action)),
            };
            println!("{} {}", label, row.path);
        }
    }
    Ok(())
}

fn write_skill_dir(dir: &Path, content: &str) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("failed to create {}", dir.display()))?;
    let file = dir.join("SKILL.md");
    std::fs::write(&file, content)
        .with_context(|| format!("failed to write {}", file.display()))?;
    Ok(())
}

fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn which_exists(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return true;
        }
    }
    false
}

fn display_path(path: &Path, home: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(home) {
        format!("~/{}", rel.display())
    } else {
        path.display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendered_skill_keeps_yaml_frontmatter_at_start_and_is_managed() {
        let rendered = rendered_skill_md();
        assert!(rendered.starts_with("---\nname: world\n"));
        assert!(is_managed_by_world(&rendered));
        assert!(rendered.contains("world display new"));
        assert!(rendered.contains("world do"));
        assert!(rendered.contains("world widget schema"));
    }

    #[test]
    fn inspect_distinguishes_missing_current_outdated_and_foreign() {
        let tmp = std::env::temp_dir().join(format!(
            "world-skill-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let expected = rendered_skill_md();

        assert_eq!(inspect_skill_dir(&tmp, &expected), SkillState::Missing);

        write_skill_dir(&tmp, &expected).unwrap();
        assert_eq!(inspect_skill_dir(&tmp, &expected), SkillState::Current);

        std::fs::write(
            tmp.join("SKILL.md"),
            format!("---\nname: world\n---\n{MANAGED_MARKER}old"),
        )
        .unwrap();
        assert_eq!(inspect_skill_dir(&tmp, &expected), SkillState::Outdated);

        std::fs::write(
            tmp.join("SKILL.md"),
            "---\nname: world\n---\ncustom user skill\n",
        )
        .unwrap();
        assert_eq!(inspect_skill_dir(&tmp, &expected), SkillState::Foreign);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
