//! Chromium remote-debugging port discovery from process command lines.

use crate::types::WindowInfo;

/// Extract `--remote-debugging-port=<N>` from a process's argv slice.
pub fn parse_debugging_port_from_args(args: &[String]) -> Option<u16> {
    let mut i = 0;
    while i < args.len() {
        if let Some(val) = args[i].strip_prefix("--remote-debugging-port=") {
            if let Ok(p) = val.trim().parse::<u16>() {
                if p > 0 {
                    return Some(p);
                }
            }
        } else if args[i] == "--remote-debugging-port" && i + 1 < args.len() {
            if let Ok(p) = args[i + 1].trim().parse::<u16>() {
                if p > 0 {
                    return Some(p);
                }
            }
        }
        i += 1;
    }
    None
}

/// Detect a localhost CDP port from a specific PID (Linux `/proc/<pid>/cmdline`,
/// macOS `ps -o command= -p <pid>`) or from any Chromium window in `wins`.
pub fn detect_port_for_windows(target_pid: Option<u32>, wins: &[WindowInfo]) -> Option<u16> {
    if let Some(pid) = target_pid {
        if pid > 0 {
            if let Some(p) = port_for_pid(pid) {
                return Some(p);
            }
        }
    }
    for w in wins {
        if w.pid > 0 && is_chromium_app(&w.app) {
            if let Some(p) = port_for_pid(w.pid) {
                return Some(p);
            }
        }
    }
    // Scan /proc on Linux in case the browser window PID is a helper or parent mismatch
    #[cfg(target_os = "linux")]
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            if let Some(args) = read_pid_cmdline(pid) {
                let is_browser = args.first().is_some_and(|b| {
                    let lc = b.to_ascii_lowercase();
                    lc.contains("chrome") || lc.contains("chromium") || lc.contains("brave") || lc.contains("msedge")
                });
                if is_browser {
                    if let Some(p) = parse_debugging_port_from_args(&args) {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

pub fn is_chromium_app(app: &str) -> bool {
    let lc = app.trim().to_ascii_lowercase();
    lc.contains("chrome")
        || lc.contains("chromium")
        || lc.contains("brave")
        || lc.contains("msedge")
        || lc.contains("microsoft edge")
        || lc.contains("vivaldi")
        || lc == "edge"
        || lc == "edge.exe"
        || lc == "arc"
        || lc == "arc.exe"
        || lc.starts_with("arc ")
}

pub(super) fn port_for_pid(pid: u32) -> Option<u16> {
    if let Some(args) = read_pid_cmdline(pid) {
        if let Some(p) = parse_debugging_port_from_args(&args) {
            return Some(p);
        }
    }
    // Walk up to 4 ancestor PIDs within the same process tree (handles Linux Snap/Flatpak/helper PIDs)
    #[cfg(target_os = "linux")]
    {
        let mut cur = pid;
        for _ in 0..4 {
            let Some(ppid) = read_linux_ppid(cur) else { break };
            if ppid <= 1 || ppid == cur { break; }
            if let Some(args) = read_pid_cmdline(ppid) {
                if let Some(p) = parse_debugging_port_from_args(&args) {
                    return Some(p);
                }
            }
            cur = ppid;
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_linux_ppid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(") ")?.1;
    // Fields after ") ": state(0) ppid(1) ...
    after_comm.split_whitespace().nth(1)?.parse::<u32>().ok()
}

#[cfg(target_os = "linux")]
fn read_pid_cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    // Chromium/Electron on Linux often rewrite argv in-place with ASCII spaces instead of NUL
    // separators, leaving the entire command line inside a single NUL-delimited token.
    // Split on NUL first, and if a token contains "--remote-debugging-port" alongside spaces,
    // also split whitespace tokens so flag parsing works reliably on real Chrome processes.
    let mut args: Vec<String> = Vec::new();
    for part in raw.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let s = String::from_utf8_lossy(part);
        if s.contains(' ') && s.contains("--") {
            for tok in s.split_whitespace() {
                args.push(tok.to_string());
            }
        } else {
            args.push(s.into_owned());
        }
    }
    (!args.is_empty()).then_some(args)
}

#[cfg(target_os = "macos")]
fn read_pid_cmdline(pid: u32) -> Option<Vec<String>> {
    let out = std::process::Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let args: Vec<String> = s.split_whitespace().map(str::to_string).collect();
    (!args.is_empty()).then_some(args)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read_pid_cmdline(_pid: u32) -> Option<Vec<String>> {
    None
}

