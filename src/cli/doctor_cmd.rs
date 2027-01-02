//! Fast diagnostic self-test (world doctor) and zero-friction bootstrap (world setup).
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::client::Client;
use crate::tailscale;
use crate::ui;

const DAEMON_PROBE_TIMEOUT: Duration = Duration::from_millis(650);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
    Info,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckItem {
    pub id: &'static str,
    pub label: &'static str,
    pub status: CheckStatus,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentCheck {
    pub id: &'static str,
    pub name: &'static str,
    pub installed: bool,
    pub skill_installed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub ok: bool,
    pub binary: String,
    pub duplicate_binaries: Vec<String>,
    pub daemon_reachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daemon_version: Option<String>,
    pub tsnet_present: bool,
    pub agents: Vec<AgentCheck>,
    pub checks: Vec<CheckItem>,
}

pub async fn handle_doctor(server_arg: Option<&str>, json_mode: bool) -> Result<()> {
    let report = collect_doctor_report(server_arg).await;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_doctor_report(&report);
    }
    Ok(())
}

pub use super::setup_cmd::{SetupOptions, handle_setup};

pub async fn collect_doctor_report(server_arg: Option<&str>) -> DoctorReport {
    let home = home_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut checks: Vec<CheckItem> = Vec::new();

    let current_exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok().or(Some(p)))
        .unwrap_or_else(|| PathBuf::from("world"));
    let current_exe_str = current_exe.display().to_string();
    let duplicates = find_duplicate_world_binaries(&home, &current_exe);
    if duplicates.is_empty() {
        checks.push(CheckItem {
            id: "binary",
            label: "Binary",
            status: CheckStatus::Ok,
            detail: format!("{} (v{})", display_path(&current_exe, &home), env!("CARGO_PKG_VERSION")),
            hint: None,
        });
    } else {
        checks.push(CheckItem {
            id: "binary",
            label: "Binary",
            status: CheckStatus::Warn,
            detail: format!(
                "{} (v{}); {} duplicate(s): {}",
                display_path(&current_exe, &home),
                env!("CARGO_PKG_VERSION"),
                duplicates.len(),
                duplicates.join(", ")
            ),
            hint: Some("Remove stale copies or run 'world setup' so ~/.local/bin/world symlinks to ~/.world/bin/world".into()),
        });
    }

    let mut daemon_reachable = false;
    let mut daemon_version: Option<String> = None;
    let mut status_resp = None;

    match tokio::time::timeout(
        DAEMON_PROBE_TIMEOUT,
        Client::resolve(server_arg, None, DAEMON_PROBE_TIMEOUT, false),
    )
    .await
    {
        Ok(Ok(client)) => match tokio::time::timeout(DAEMON_PROBE_TIMEOUT, client.status()).await {
            Ok(Ok(st)) => {
                daemon_reachable = true;
                daemon_version = Some(st.version.clone());
                let detail = format!("running v{} on {} (pid {})", st.version, st.hostname, st.pid);
                let version_mismatch = st.version != env!("CARGO_PKG_VERSION");
                checks.push(CheckItem {
                    id: "daemon",
                    label: "Daemon",
                    status: if version_mismatch { CheckStatus::Warn } else { CheckStatus::Ok },
                    detail,
                    hint: if version_mismatch {
                        Some("Restart daemon with 'world server restart' to match CLI version".into())
                    } else {
                        None
                    },
                });
                status_resp = Some(st);
            }
            Ok(Err(e)) => {
                checks.push(CheckItem {
                    id: "daemon",
                    label: "Daemon",
                    status: CheckStatus::Fail,
                    detail: format!("not reachable ({e})"),
                    hint: Some("Start it with 'world server start'".into()),
                });
            }
            Err(_) => {
                checks.push(CheckItem {
                    id: "daemon",
                    label: "Daemon",
                    status: CheckStatus::Fail,
                    detail: "probe timed out (>650ms)".into(),
                    hint: Some("Check 'world server logs' or restart with 'world server restart'".into()),
                });
            }
        },
        Ok(Err(e)) => {
            checks.push(CheckItem {
                id: "daemon",
                label: "Daemon",
                status: CheckStatus::Fail,
                detail: format!("not running ({e})"),
                hint: Some("Start it with 'world server start'".into()),
            });
        }
        Err(_) => {
            checks.push(CheckItem {
                id: "daemon",
                label: "Daemon",
                status: CheckStatus::Fail,
                detail: "resolve timed out (>650ms)".into(),
                hint: Some("Start it with 'world server start'".into()),
            });
        }
    }

    let tsnet_path = tailscale::find_tsnet_helper_bin();
    let tsnet_present = tsnet_path.is_some();
    checks.push(CheckItem {
        id: "tsnet",
        label: "world-tsnet",
        status: if tsnet_present { CheckStatus::Ok } else { CheckStatus::Info },
        detail: tsnet_path
            .as_ref()
            .map(|p| display_path(p, &home))
            .unwrap_or_else(|| "not found (host Tailscale daemon mode still works)".into()),
        hint: None,
    });

    #[cfg(target_os = "linux")]
    {
        let xvfb = which_in_path("Xvfb");
        let wm = ["openbox", "fluxbox", "xfwm4"]
            .into_iter()
            .find_map(|name| which_in_path(name).map(|p| (name, p)));

        checks.push(CheckItem {
            id: "linux_xvfb",
            label: "Xvfb",
            status: if xvfb.is_some() { CheckStatus::Ok } else { CheckStatus::Warn },
            detail: xvfb
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "missing (needed for isolated virtual displays)".into()),
            hint: if xvfb.is_none() {
                Some("sudo apt-get update && sudo apt-get install -y xvfb openbox".into())
            } else {
                None
            },
        });

        checks.push(CheckItem {
            id: "linux_wm",
            label: "EWMH WM",
            status: if wm.is_some() { CheckStatus::Ok } else { CheckStatus::Warn },
            detail: wm
                .as_ref()
                .map(|(name, p)| format!("{name} ({})", p.display()))
                .unwrap_or_else(|| "none found (openbox/fluxbox/xfwm4 recommended for virtual displays)".into()),
            hint: if wm.is_none() {
                Some("sudo apt-get install -y openbox".into())
            } else {
                None
            },
        });
    }

    #[cfg(target_os = "macos")]
    {
        let app_bundle = crate::platform::find_world_app_bundle();
        let legacy_apps = crate::platform::find_legacy_world_apps();
        if let Some(ref app) = app_bundle {
            checks.push(CheckItem {
                id: "macos_app_bundle",
                label: "App Bundle",
                status: CheckStatus::Ok,
                detail: format!("{} ({})", display_path(app, &home), crate::platform::WORLD_BUNDLE_ID),
                hint: None,
            });
        } else {
            checks.push(CheckItem {
                id: "macos_app_bundle",
                label: "App Bundle",
                status: CheckStatus::Warn,
                detail: "bare CLI binary (World.app not installed)".into(),
                hint: Some("Reinstall via install.sh or 'world update --force' so macOS TCC pins to /Applications/World.app".into()),
            });
        }

        if !legacy_apps.is_empty() {
            let paths: Vec<String> = legacy_apps.iter().map(|p| display_path(p, &home)).collect();
            checks.push(CheckItem {
                id: "macos_legacy_app",
                label: "Legacy World.app",
                status: CheckStatus::Warn,
                detail: format!("stale desktop app at {} conflicts with System Settings", paths.join(", ")),
                hint: Some("Remove the stale bundle (rm -rf /Applications/World.app) and reinstall current World.app".into()),
            });
        }

        let (sr, ax, fda, tcc, source) = if let Some(ref st) = status_resp {
            (
                st.screen_recording,
                st.accessibility,
                st.full_disk_access.unwrap_or(false),
                st.tcc_identity.clone(),
                "daemon",
            )
        } else {
            let p = crate::platform::check_permissions();
            (
                p.screen_recording,
                p.accessibility,
                p.full_disk_access,
                crate::platform::current_tcc_identity(),
                "cli",
            )
        };

        if let Some(ref id) = tcc {
            let identity_ok = id.is_world_bundle;
            checks.push(CheckItem {
                id: "macos_tcc_identity",
                label: "TCC Identity",
                status: if identity_ok { CheckStatus::Ok } else { CheckStatus::Warn },
                detail: if identity_ok {
                    format!("{} ({}) [pid {}]", id.display_name, display_path(Path::new(&id.path), &home), id.responsible_pid)
                } else {
                    format!("charged to {} ({}) instead of World.app", id.display_name, display_path(Path::new(&id.path), &home))
                },
                hint: if identity_ok {
                    None
                } else {
                    Some("Run 'world setup' or 'world server restart' so launchd owns World.app directly".into())
                },
            });
        }

        checks.push(CheckItem {
            id: "macos_accessibility",
            label: "Accessibility",
            status: if ax { CheckStatus::Ok } else { CheckStatus::Fail },
            detail: if ax {
                format!("granted ({source})")
            } else {
                format!("not granted ({source})")
            },
            hint: if ax {
                None
            } else {
                Some("Run 'world setup --permissions' to enable World in Privacy & Security -> Accessibility".into())
            },
        });
        checks.push(CheckItem {
            id: "macos_screen_recording",
            label: "Screen Recording",
            status: if sr { CheckStatus::Ok } else { CheckStatus::Fail },
            detail: if sr {
                format!("granted ({source})")
            } else {
                format!("not granted ({source})")
            },
            hint: if sr {
                None
            } else {
                Some("Run 'world setup --permissions' to enable World in Privacy & Security -> Screen Recording".into())
            },
        });
        checks.push(CheckItem {
            id: "macos_full_disk_access",
            label: "Full Disk Access",
            status: if fda { CheckStatus::Ok } else { CheckStatus::Warn },
            detail: if fda {
                format!("granted ({source})")
            } else {
                format!("not granted ({source}) — needed for Messages/Mail/Safari/protected files")
            },
            hint: if fda {
                None
            } else {
                Some("Run 'world setup --permissions' to add /Applications/World.app in Privacy & Security -> Full Disk Access".into())
            },
        });
    }

    #[cfg(not(target_os = "macos"))]
    let _ = &status_resp;

    let agents = detect_agents(&home);
    let installed_count = agents.iter().filter(|a| a.installed).count();
    let connected_count = agents
        .iter()
        .filter(|a| a.installed && a.skill_installed)
        .count();
    if installed_count == 0 {
        checks.push(CheckItem {
            id: "agents",
            label: "Agents",
            status: CheckStatus::Info,
            detail: "none detected (~/.claude, ~/.pi, ~/.codex, ~/.config/opencode, ~/.cursor)".into(),
            hint: None,
        });
    } else {
        let names: Vec<String> = agents
            .iter()
            .filter(|a| a.installed)
            .map(|a| {
                if a.skill_installed {
                    format!("{} (skill)", a.name)
                } else {
                    format!("{} (unlinked)", a.name)
                }
            })
            .collect();
        let all_linked = connected_count == installed_count;
        checks.push(CheckItem {
            id: "agents",
            label: "Agents",
            status: if all_linked { CheckStatus::Ok } else { CheckStatus::Warn },
            detail: names.join(", "),
            hint: if all_linked {
                None
            } else {
                Some("Run 'world setup --connect-all' to install World's skill for detected agents".into())
            },
        });
    }

    let ok = !checks.iter().any(|c| c.status == CheckStatus::Fail);

    DoctorReport {
        ok,
        binary: current_exe_str,
        duplicate_binaries: duplicates,
        daemon_reachable,
        daemon_version,
        tsnet_present,
        agents,
        checks,
    }
}

pub(crate) fn print_doctor_report(report: &DoctorReport) {
    let dot = if report.ok { ui::green("●") } else { ui::red("●") };
    let subtitle = if report.ok { "healthy" } else { "issues detected" };
    ui::header(&dot, "World Doctor", subtitle);
    println!();

    for c in &report.checks {
        let badge = match c.status {
            CheckStatus::Ok => ui::green("✓"),
            CheckStatus::Warn => ui::yellow("!"),
            CheckStatus::Fail => ui::red("✗"),
            CheckStatus::Info => ui::dim("·"),
        };
        println!("  {} {:<18} {}", badge, ui::bold(c.label), c.detail);
        if let Some(ref hint) = c.hint {
            println!("    {} {}", ui::dim("→"), ui::dim(hint));
        }
    }
    println!();
}

pub(crate) fn detect_agents(home: &Path) -> Vec<AgentCheck> {
    let shared_skill = home.join(".agents/skills/world/SKILL.md").is_file();

    let claude_installed = home.join(".claude").exists() || which_in_path("claude").is_some();
    let claude_skill = home.join(".claude/skills/world/SKILL.md").is_file();

    let pi_installed = home.join(".pi").exists() || which_in_path("pi").is_some();
    let pi_skill = shared_skill || home.join(".pi/agent/skills/world/SKILL.md").is_file();

    let codex_installed = home.join(".codex").exists() || which_in_path("codex").is_some();
    let codex_skill = shared_skill || home.join(".codex/skills/world/SKILL.md").is_file();

    let opencode_installed = home.join(".config/opencode").exists()
        || home.join(".opencode").exists()
        || which_in_path("opencode").is_some();
    let opencode_skill = shared_skill || home.join(".config/opencode/skills/world/SKILL.md").is_file();

    let cursor_installed = home.join(".cursor").exists() || which_in_path("cursor").is_some();
    let cursor_skill = shared_skill || home.join(".cursor/skills/world/SKILL.md").is_file();

    vec![
        AgentCheck { id: "claude", name: "Claude Code", installed: claude_installed, skill_installed: claude_skill },
        AgentCheck { id: "pi", name: "Pi", installed: pi_installed, skill_installed: pi_skill },
        AgentCheck { id: "codex", name: "Codex", installed: codex_installed, skill_installed: codex_skill },
        AgentCheck { id: "opencode", name: "OpenCode", installed: opencode_installed, skill_installed: opencode_skill },
        AgentCheck { id: "cursor", name: "Cursor", installed: cursor_installed, skill_installed: cursor_skill },
    ]
}

pub(crate) fn find_duplicate_world_binaries(home: &Path, current_exe: &Path) -> Vec<String> {
    let current_canon = current_exe
        .canonicalize()
        .unwrap_or_else(|_| current_exe.to_path_buf());
    let mut candidates: Vec<PathBuf> = vec![
        home.join(".world/bin/world"),
        home.join(".local/bin/world"),
    ];
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("world"));
        }
    }

    let mut seen_canon: BTreeSet<PathBuf> = BTreeSet::new();
    seen_canon.insert(current_canon);

    let mut dupes = Vec::new();
    for p in candidates {
        if !p.is_file() {
            continue;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if seen_canon.insert(canon) {
            dupes.push(display_path(&p, home));
        }
    }
    dupes
}

pub(crate) fn ensure_local_bin_symlink(home: &Path) -> Result<Option<String>> {
    let world_bin = home.join(".world/bin/world");
    if !world_bin.is_file() {
        return Ok(None);
    }
    let current_exe = std::env::current_exe().context("resolve current_exe")?;
    let world_canon = world_bin.canonicalize().unwrap_or_else(|_| world_bin.clone());
    let exe_canon = current_exe.canonicalize().unwrap_or(current_exe);
    if exe_canon != world_canon {
        return Ok(None);
    }

    let local_bin_dir = home.join(".local/bin");
    std::fs::create_dir_all(&local_bin_dir)
        .with_context(|| format!("create {}", local_bin_dir.display()))?;
    let link_path = local_bin_dir.join("world");

    if let Ok(meta) = std::fs::symlink_metadata(&link_path) {
        if meta.file_type().is_symlink() {
            if let Ok(target) = std::fs::read_link(&link_path)
                && (target == world_bin
                    || target.canonicalize().ok().as_deref() == Some(world_canon.as_path()))
                {
                    return Ok(None);
                }
            std::fs::remove_file(&link_path)
                .with_context(|| format!("replace stale symlink {}", link_path.display()))?;
        } else {
            anyhow::bail!(
                "{} is a regular file (not a symlink); remove it if you want it symlinked to {}",
                link_path.display(),
                world_bin.display()
            );
        }
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&world_bin, &link_path).with_context(|| {
            format!("symlink {} -> {}", link_path.display(), world_bin.display())
        })?;
        Ok(Some(format!(
            "linked {} -> {}",
            display_path(&link_path, home),
            display_path(&world_bin, home)
        )))
    }
    #[cfg(not(unix))]
    {
        Ok(None)
    }
}

pub(crate) fn which_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let p = dir.join(bin);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

pub(crate) fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME environment variable is not set")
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
    fn detect_agents_sees_installed_dirs_and_skills() {
        let tmp = std::env::temp_dir().join(format!("world-doctor-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join(".claude/skills/world")).unwrap();
        std::fs::write(tmp.join(".claude/skills/world/SKILL.md"), "# world").unwrap();
        std::fs::create_dir_all(tmp.join(".cursor")).unwrap();

        let agents = detect_agents(&tmp);
        let claude = agents.iter().find(|a| a.id == "claude").unwrap();
        assert!(claude.installed);
        assert!(claude.skill_installed);

        let cursor = agents.iter().find(|a| a.id == "cursor").unwrap();
        assert!(cursor.installed);
        assert!(!cursor.skill_installed);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn find_duplicate_binaries_ignores_symlinks_to_same_target() {
        let tmp = std::env::temp_dir().join(format!("world-doctor-dupe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join(".world/bin")).unwrap();
        std::fs::create_dir_all(tmp.join(".local/bin")).unwrap();
        let real_bin = tmp.join(".world/bin/world");
        std::fs::write(&real_bin, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real_bin, tmp.join(".local/bin/world")).unwrap();

        let dupes = find_duplicate_world_binaries(&tmp, &real_bin);
        assert!(
            !dupes.iter().any(|d| d == "~/.local/bin/world"),
            "symlink to same binary should not be flagged as duplicate: {dupes:?}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
