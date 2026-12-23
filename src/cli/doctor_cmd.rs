//! Fast diagnostic self-test (`world doctor`) and zero-friction bootstrap (`world setup`).
//!
//! All checks are bounded (< 1s total) and never mutate state in `world doctor`.
//! `world setup` ensures `~/.local/bin/world` points at `~/.world/bin/world` when applicable,
//! installs World's built-in skill for detected agents via `crate::skill`, and prints a
//! `world doctor` summary.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use hyper::Method;
use serde::Serialize;

use crate::client::Client;
use crate::tailscale;
use crate::ui;
use crate::widgets;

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
    pub mcp_configured: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_devices_count: Option<usize>,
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

pub use super::setup_cmd::handle_setup;

pub async fn collect_doctor_report(server_arg: Option<&str>) -> DoctorReport {
    let home = home_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut checks: Vec<CheckItem> = Vec::new();

    // 1. Binary path & duplicate detection on PATH + well-known locations.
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
            hint: Some("Remove stale copies or run `world setup` so ~/.local/bin/world symlinks to ~/.world/bin/world".into()),
        });
    }

    // 2. Daemon reachability (/me) — bounded timeout, never autostart during doctor.
    let mut daemon_reachable = false;
    let mut daemon_version: Option<String> = None;
    let mut push_devices_count: Option<usize> = None;
    let mut status_resp = None;

    match tokio::time::timeout(
        DAEMON_PROBE_TIMEOUT,
        Client::resolve(server_arg, DAEMON_PROBE_TIMEOUT, false),
    )
    .await
    {
        Ok(Ok(client)) => match tokio::time::timeout(DAEMON_PROBE_TIMEOUT, client.status()).await {
            Ok(Ok(st)) => {
                daemon_reachable = true;
                daemon_version = Some(st.version.clone());
                let detail = format!(
                    "running v{} on {} (pid {})",
                    st.version, st.hostname, st.pid
                );
                let version_mismatch = st.version != env!("CARGO_PKG_VERSION");
                checks.push(CheckItem {
                    id: "daemon",
                    label: "Daemon",
                    status: if version_mismatch { CheckStatus::Warn } else { CheckStatus::Ok },
                    detail,
                    hint: if version_mismatch {
                        Some(format!(
                            "Daemon is v{} but CLI is v{}; run `world server restart`",
                            st.version,
                            env!("CARGO_PKG_VERSION")
                        ))
                    } else {
                        None
                    },
                });

                // Probe paired iOS push devices (bounded timeout).
                if server_arg.is_some() {
                    if let Ok(Ok(v)) = tokio::time::timeout(
                        DAEMON_PROBE_TIMEOUT,
                        client.raw_json(Method::GET, "/push/devices", None),
                    )
                    .await
                    {
                        let count = v
                            .get("devices")
                            .and_then(|d| d.as_array())
                            .map(|a| a.len())
                            .or_else(|| v.get("count").and_then(|c| c.as_u64()).map(|n| n as usize))
                            .unwrap_or(0);
                        push_devices_count = Some(count);
                    }
                } else if let Ok(devices) = widgets::list_push_devices() {
                    push_devices_count = Some(devices.len());
                }

                status_resp = Some(st);
            }
            Ok(Err(e)) => {
                checks.push(CheckItem {
                    id: "daemon",
                    label: "Daemon",
                    status: CheckStatus::Fail,
                    detail: format!("not reachable ({e})"),
                    hint: Some("Start it with `world server start`".into()),
                });
            }
            Err(_) => {
                checks.push(CheckItem {
                    id: "daemon",
                    label: "Daemon",
                    status: CheckStatus::Fail,
                    detail: "probe timed out (>650ms)".into(),
                    hint: Some("Check `world server logs` or restart with `world server restart`".into()),
                });
            }
        },
        Ok(Err(e)) => {
            checks.push(CheckItem {
                id: "daemon",
                label: "Daemon",
                status: CheckStatus::Fail,
                detail: format!("not running ({e})"),
                hint: Some("Start it with `world server start`".into()),
            });
        }
        Err(_) => {
            checks.push(CheckItem {
                id: "daemon",
                label: "Daemon",
                status: CheckStatus::Fail,
                detail: "resolve timed out (>650ms)".into(),
                hint: Some("Start it with `world server start`".into()),
            });
        }
    }

    // 3. world-tsnet presence
    let tsnet_path = tailscale::find_tsnet_helper_bin();
    let tsnet_present = tsnet_path.is_some();
    checks.push(CheckItem {
        id: "tsnet",
        label: "world-tsnet",
        status: if tsnet_present { CheckStatus::Ok } else { CheckStatus::Warn },
        detail: tsnet_path
            .as_ref()
            .map(|p| display_path(p, &home))
            .unwrap_or_else(|| "not found (dedicated tailnet node mode unavailable)".into()),
        hint: if tsnet_present {
            None
        } else {
            Some("Reinstall via `curl -fsSL https://world.abhia.dev/install.sh | sh` or `world update --force`".into())
        },
    });

    // 4. OS-specific dependencies / permissions
    #[cfg(target_os = "linux")]
    {
        let xvfb = which_in_path("Xvfb");
        let wm = ["openbox", "fluxbox", "xfwm4"]
            .into_iter()
            .find_map(|name| which_in_path(name).map(|p| (name, p)));
        let chrome = ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]
            .into_iter()
            .find_map(|name| which_in_path(name).map(|p| (name, p)));

        checks.push(CheckItem {
            id: "linux_xvfb",
            label: "Xvfb",
            status: if xvfb.is_some() { CheckStatus::Ok } else { CheckStatus::Fail },
            detail: xvfb
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "missing (required for isolated virtual displays)".into()),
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
                .unwrap_or_else(|| "none found (openbox/fluxbox/xfwm4 recommended for virtual display focus)".into()),
            hint: if wm.is_none() {
                Some("sudo apt-get install -y openbox".into())
            } else {
                None
            },
        });

        checks.push(CheckItem {
            id: "linux_chrome",
            label: "Chrome/Chromium",
            status: if chrome.is_some() { CheckStatus::Ok } else { CheckStatus::Warn },
            detail: chrome
                .as_ref()
                .map(|(name, p)| format!("{name} ({})", p.display()))
                .unwrap_or_else(|| "not found (needed for browser/CDP automation)".into()),
            hint: if chrome.is_none() {
                Some("sudo apt-get install -y chromium || sudo apt-get install -y chromium-browser".into())
            } else {
                None
            },
        });
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(ref st) = status_resp {
            checks.push(CheckItem {
                id: "macos_accessibility",
                label: "Accessibility",
                status: if st.accessibility { CheckStatus::Ok } else { CheckStatus::Fail },
                detail: if st.accessibility { "granted".into() } else { "not granted".into() },
                hint: if st.accessibility {
                    None
                } else {
                    Some("System Settings -> Privacy & Security -> Accessibility -> enable World".into())
                },
            });
            checks.push(CheckItem {
                id: "macos_screen_recording",
                label: "Screen Recording",
                status: if st.screen_recording { CheckStatus::Ok } else { CheckStatus::Fail },
                detail: if st.screen_recording { "granted".into() } else { "not granted".into() },
                hint: if st.screen_recording {
                    None
                } else {
                    Some("System Settings -> Privacy & Security -> Screen & System Audio Recording -> enable World".into())
                },
            });
        } else {
            checks.push(CheckItem {
                id: "macos_permissions",
                label: "macOS Permissions",
                status: CheckStatus::Warn,
                detail: "start daemon to inspect Accessibility & Screen Recording".into(),
                hint: Some("Run `world server start` then re-run `world doctor`".into()),
            });
        }
    }

    #[cfg(not(target_os = "macos"))]
    let _ = &status_resp;

    // 5. Paired iOS push devices
    if let Some(count) = push_devices_count {
        checks.push(CheckItem {
            id: "push_devices",
            label: "iOS Push Devices",
            status: if count > 0 { CheckStatus::Ok } else { CheckStatus::Info },
            detail: if count == 0 {
                "0 paired".into()
            } else {
                format!("{count} paired")
            },
            hint: if count == 0 {
                Some("Run `world pair` and scan the QR code in the World iOS app".into())
            } else {
                None
            },
        });
    }

    // 6. Detected agents & World skill/MCP status
    let agents = detect_agents(&home);
    let installed_count = agents.iter().filter(|a| a.installed).count();
    let connected_count = agents
        .iter()
        .filter(|a| a.installed && (a.skill_installed || a.mcp_configured))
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
                let mut tags = Vec::new();
                if a.skill_installed {
                    tags.push("skill");
                }
                if a.mcp_configured {
                    tags.push("mcp");
                }
                if tags.is_empty() {
                    format!("{} (unlinked)", a.name)
                } else {
                    format!("{} ({})", a.name, tags.join("+"))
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
                Some("Run `world setup --connect-all` to install World's skill for detected agents".into())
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
        push_devices_count,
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

/// Detect installed coding agents and whether World skill or MCP config is present.
pub(crate) fn detect_agents(home: &Path) -> Vec<AgentCheck> {
    let shared_skill = home.join(".agents/skills/world/SKILL.md").is_file();

    let claude_installed = home.join(".claude").exists() || which_in_path("claude").is_some();
    let claude_skill = home.join(".claude/skills/world/SKILL.md").is_file();
    let claude_mcp = file_contains(&home.join(".claude.json"), "\"world\"")
        || file_contains(&home.join(".claude/settings.json"), "\"world\"");

    let pi_installed = home.join(".pi").exists() || which_in_path("pi").is_some();
    let pi_skill = shared_skill || home.join(".pi/agent/skills/world/SKILL.md").is_file();
    let pi_mcp = home.join(".pi/agent/extensions/world.ts").is_file()
        || file_contains(&home.join(".pi/agent/settings.json"), "world");

    let codex_installed = home.join(".codex").exists() || which_in_path("codex").is_some();
    let codex_skill = shared_skill || home.join(".codex/skills/world/SKILL.md").is_file();
    let codex_mcp = file_contains(&home.join(".codex/config.toml"), "world");

    let opencode_installed = home.join(".config/opencode").exists()
        || home.join(".opencode").exists()
        || which_in_path("opencode").is_some();
    let opencode_skill = shared_skill || home.join(".config/opencode/skills/world/SKILL.md").is_file();
    let opencode_mcp = file_contains(&home.join(".config/opencode/opencode.json"), "\"world\"");

    let cursor_installed = home.join(".cursor").exists() || which_in_path("cursor").is_some();
    let cursor_skill = shared_skill || home.join(".cursor/skills/world/SKILL.md").is_file();
    let cursor_mcp = file_contains(&home.join(".cursor/mcp.json"), "\"world\"");

    vec![
        AgentCheck {
            id: "claude",
            name: "Claude Code",
            installed: claude_installed,
            skill_installed: claude_skill,
            mcp_configured: claude_mcp,
        },
        AgentCheck {
            id: "pi",
            name: "Pi",
            installed: pi_installed,
            skill_installed: pi_skill,
            mcp_configured: pi_mcp,
        },
        AgentCheck {
            id: "codex",
            name: "Codex",
            installed: codex_installed,
            skill_installed: codex_skill,
            mcp_configured: codex_mcp,
        },
        AgentCheck {
            id: "opencode",
            name: "OpenCode",
            installed: opencode_installed,
            skill_installed: opencode_skill,
            mcp_configured: opencode_mcp,
        },
        AgentCheck {
            id: "cursor",
            name: "Cursor",
            installed: cursor_installed,
            skill_installed: cursor_skill,
            mcp_configured: cursor_mcp,
        },
    ]
}

/// Find distinct `world` executables on PATH or in ~/.world/bin / ~/.local/bin that do not
/// canonicalize to `current_exe`.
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

/// Ensure `~/.local/bin/world` symlinks to `~/.world/bin/world` when the current binary is
/// installed under `~/.world/bin/world`. Returns `Ok(Some(message))` if created/updated.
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
            if let Ok(target) = std::fs::read_link(&link_path) {
                if target == world_bin || target.canonicalize().ok().as_deref() == Some(world_canon.as_path()) {
                    return Ok(None);
                }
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

fn file_contains(path: &Path, needle: &str) -> bool {
    // Bounded read (max 256 KB) to avoid reading huge config files.
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return false;
    }
    std::fs::read_to_string(path)
        .map(|s| s.contains(needle))
        .unwrap_or(false)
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
        std::fs::write(tmp.join(".cursor/mcp.json"), r#"{"mcpServers":{"world":{}}}"#).unwrap();

        let agents = detect_agents(&tmp);
        let claude = agents.iter().find(|a| a.id == "claude").unwrap();
        assert!(claude.installed);
        assert!(claude.skill_installed);

        let cursor = agents.iter().find(|a| a.id == "cursor").unwrap();
        assert!(cursor.installed);
        assert!(cursor.mcp_configured);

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
