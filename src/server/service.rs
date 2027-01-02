use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use super::{ServeOptions, clear_tcc_prompt_stamp, env_truthy};
use crate::config;
use crate::tailscale::TailscaleMode;

#[cfg(target_os = "macos")]
const LAUNCHD_LABEL: &str = "dev.world.server";

#[cfg(target_os = "macos")]
pub fn launchagent_plist_path() -> Result<PathBuf> {
    let home = std::env::var("HOME").context("HOME not set")?;
    Ok(PathBuf::from(home)
        .join("Library/LaunchAgents")
        .join(format!("{LAUNCHD_LABEL}.plist")))
}

#[cfg(target_os = "macos")]
pub fn is_launchagent_installed() -> bool {
    launchagent_plist_path().map(|p| p.is_file()).unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn launchd_uid() -> Result<u32> {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    let uid = unsafe { geteuid() };
    ensure!(
        uid != 0,
        "do not run world server service commands with sudo — a macOS LaunchAgent runs in your user GUI session"
    );
    Ok(uid)
}

#[cfg(target_os = "macos")]
fn launchctl_bootout(uid: u32) {
    let service = format!("gui/{uid}/{LAUNCHD_LABEL}");
    let _ = std::process::Command::new("launchctl")
        .args(["bootout", &service])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Kill any running `world server run` processes (including orphaned daemons whose
/// `server.pid` was overwritten or removed) so only one daemon ever owns the socket
/// and Tailscale node.
#[cfg(unix)]
fn terminate_all_world_daemons() -> bool {
    let mut stopped_any = false;
    let my_pid = std::process::id() as i32;

    let pid_path = config::default_pid_path();
    if let Ok(raw) = std::fs::read_to_string(&pid_path)
        && let Ok(pid) = raw.trim().parse::<i32>()
        && pid > 1
        && pid != my_pid
        && send_signal(pid, 15)
    {
        stopped_any = true;
    }

    // Also sweep any orphaned `world server run` processes left behind by earlier runs.
    let mut orphan_pids = find_world_server_pids(my_pid);
    for &pid in &orphan_pids {
        if send_signal(pid, 15) {
            stopped_any = true;
        }
    }

    if stopped_any {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            orphan_pids.retain(|&p| process_alive(p));
            if orphan_pids.is_empty() && !pid_path.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        for &pid in &orphan_pids {
            if process_alive(pid) {
                let _ = send_signal(pid, 9);
            }
        }
    }

    let _ = std::fs::remove_file(&pid_path);
    let sock = config::default_socket_path();
    if sock.exists() && find_world_server_pids(my_pid).is_empty() {
        let _ = std::fs::remove_file(&sock);
    }
    stopped_any
}

#[cfg(unix)]
fn send_signal(pid: i32, sig: i32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe { kill(pid, sig) == 0 }
}

#[cfg(unix)]
fn process_alive(pid: i32) -> bool {
    send_signal(pid, 0)
}

#[cfg(unix)]
fn find_world_server_pids(exclude_pid: i32) -> Vec<i32> {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,args="])
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut pids = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some((pid_s, args)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(pid) = pid_s.trim().parse::<i32>() else {
            continue;
        };
        if pid <= 1 || pid == exclude_pid {
            continue;
        }
        if is_world_server_command(args.trim()) {
            pids.push(pid);
        }
    }
    pids
}

fn is_world_server_command(cmdline: &str) -> bool {
    let tokens: Vec<&str> = cmdline.split_whitespace().collect();
    if tokens.len() < 3 {
        return false;
    }
    let bin = std::path::Path::new(tokens[0])
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if bin != "world" {
        return false;
    }
    tokens.windows(2).any(|w| w[0] == "server" && w[1] == "run")
}

/// Start the background daemon.
///
/// On macOS, when not using a custom socket or explicit `WORLD_DETACHED=1`, this installs
/// and starts the user LaunchAgent pointing at `World.app/Contents/MacOS/world` (when present).
/// That guarantees launchd owns the daemon process so macOS TCC always attributes Accessibility,
/// Screen Recording, and Full Disk Access to `World.app` (`dev.abhia.world`) instead of
/// whichever terminal emulator (Ghostty, Rex, iTerm, Terminal, SSH) ran `world server start`.
pub async fn start_background(opts: ServeOptions) -> Result<PathBuf> {
    let custom_socket = opts.socket.is_some();
    let sock = opts.socket.clone().unwrap_or_else(config::default_socket_path);
    if !opts.no_prompt && !env_truthy("WORLD_NO_PROMPT") && env_truthy("WORLD_PROMPT_PERMISSIONS") {
        clear_tcc_prompt_stamp();
    }

    if sock.exists()
        && let Ok(st) = crate::client::Client::local().status().await
    {
        let ts_active = st.tailscale_ip.is_some()
            || st.tailscale_auth_url.is_some()
            || st.tailscale_mode.is_some();
        let mode_mismatch = opts.tailscale
            && match opts.tailscale_mode {
                TailscaleMode::Node => {
                    !st.tailscale_mode.as_deref().unwrap_or("").starts_with("node")
                }
                TailscaleMode::Serve => st.tailscale_mode.as_deref() != Some("tailnet-serve"),
                TailscaleMode::Host => st.tailscale_mode.as_deref() != Some("host-tailnet"),
                TailscaleMode::Auto => false,
            };
        #[cfg(target_os = "macos")]
        let wrong_tcc_identity = crate::platform::find_world_app_bundle().is_some()
            && !st.tcc_identity.as_ref().is_some_and(|id| id.is_world_bundle);
        #[cfg(not(target_os = "macos"))]
        let wrong_tcc_identity = false;

        let needs_restart = (opts.tailscale && !ts_active)
            || (!opts.tailscale && ts_active)
            || mode_mismatch
            || (opts.no_exec && st.exec_enabled)
            || (!opts.no_exec && !st.exec_enabled)
            || st.version != env!("CARGO_PKG_VERSION")
            || wrong_tcc_identity;
        if !needs_restart {
            return Ok(sock);
        }
    }

    // On macOS, prefer the user LaunchAgent whenever we are managing the default local daemon
    // (unless WORLD_DETACHED=1 or running as root / with one-time auth key env).
    #[cfg(target_os = "macos")]
    {
        let can_use_launchd = !custom_socket
            && !env_truthy("WORLD_DETACHED")
            && opts.tailscale_auth_key.is_none()
            && opts.display.is_none()
            && launchd_uid().is_ok();
        if can_use_launchd {
            let _ = install_service(
                opts.tailscale,
                opts.tailscale_mode,
                opts.tailscale_hostname.as_deref(),
                opts.port,
                opts.allow_members,
                opts.no_exec,
                opts.no_prompt,
            )?;
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                if crate::client::Client::local().status().await.is_ok() {
                    return Ok(sock);
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            let log_path = config::default_log_path();
            bail!(
                "world LaunchAgent did not become ready in 15s (check {})",
                log_path.display()
            );
        }
    }

    let _ = custom_socket;
    spawn_detached(opts, sock).await
}

async fn spawn_detached(opts: ServeOptions, sock: PathBuf) -> Result<PathBuf> {
    let _ = stop_background();
    if sock.exists() {
        let _ = std::fs::remove_file(&sock);
    }
    tokio::time::sleep(Duration::from_millis(120)).await;

    #[cfg(target_os = "macos")]
    let exe = crate::platform::preferred_daemon_executable();
    #[cfg(not(target_os = "macos"))]
    let exe = std::env::current_exe().context("cannot determine current executable")?;

    let log_path = config::default_log_path();
    if let Some(p) = log_path.parent() {
        config::ensure_private_dir(p)?;
    }
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| format!("cannot open log {}", log_path.display()))?;
    let err_file = log_file.try_clone()?;

    let mut cmd = std::process::Command::new(exe);
    cmd.arg("server").arg("run");
    if opts.tailscale {
        cmd.arg("--tailscale");
        cmd.arg("--port").arg(opts.port.to_string());
        let mode_str = tailscale_mode_str(opts.tailscale_mode);
        cmd.arg("--tailscale-mode").arg(mode_str);
        if let Some(ref hn) = opts.tailscale_hostname {
            cmd.arg("--tailscale-hostname").arg(hn);
        }
    }
    if opts.allow_members {
        cmd.arg("--tailscale-allow-members");
    }
    if opts.no_exec {
        cmd.arg("--no-exec");
    }
    if opts.no_prompt {
        cmd.arg("--no-prompt");
    }
    if let Some(ref d) = opts.display {
        cmd.arg("--display").arg(d);
    }
    if let Some(ref k) = opts.tailscale_auth_key {
        cmd.env("WORLD_TS_AUTHKEY", k);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc_setsid();
                Ok(())
            });
        }
    }
    let child = cmd.spawn().context("failed to spawn detached world server")?;
    let expected_pid = child.id();

    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok(st) = crate::client::Client::local().status().await
            && st.pid == expected_pid
        {
            return Ok(sock);
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    bail!("world server did not come up in 15s (check {})", log_path.display())
}

#[cfg(unix)]
fn libc_setsid() {
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        let _ = setsid();
    }
}

fn tailscale_mode_str(mode: TailscaleMode) -> &'static str {
    match mode {
        TailscaleMode::Auto => "auto",
        TailscaleMode::Host => "host",
        TailscaleMode::Serve => "serve",
        TailscaleMode::Node => "node",
    }
}

/// Stop the local background server (unloads LaunchAgent if active on macOS and cleans up
/// any detached or orphaned `world server run` processes).
pub fn stop_background() -> Result<bool> {
    let mut stopped = false;

    #[cfg(target_os = "macos")]
    {
        if let Ok(uid) = launchd_uid() {
            let service = format!("gui/{uid}/{LAUNCHD_LABEL}");
            let was_loaded = std::process::Command::new("launchctl")
                .args(["print", &service])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if was_loaded {
                launchctl_bootout(uid);
                stopped = true;
            }
        }
    }

    #[cfg(unix)]
    {
        if terminate_all_world_daemons() {
            stopped = true;
        }
    }

    Ok(stopped)
}

fn default_local_opts() -> ServeOptions {
    ServeOptions {
        socket: None,
        tailscale: false,
        tailscale_mode: TailscaleMode::Auto,
        tailscale_hostname: None,
        tailscale_auth_key: None,
        port: crate::types::DEFAULT_PORT,
        allow_members: false,
        no_exec: false,
        no_prompt: true,
        display: None,
    }
}

/// Start the local daemon preserving any existing LaunchAgent configuration
/// (e.g. Tailscale enabled/mode/hostname) instead of silently downgrading to local-only.
pub async fn start_or_resume_local() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    if let Some((tailscale, tailscale_mode, tailscale_hostname, no_exec, port, allow_members)) =
        read_macos_launchagent_opts()
    {
        return start_background(ServeOptions {
            tailscale,
            tailscale_mode,
            tailscale_hostname,
            port,
            allow_members,
            no_exec,
            ..default_local_opts()
        })
        .await;
    }
    start_background(default_local_opts()).await
}

/// Restart the local background server while preserving its current configuration
/// (Tailscale enabled/mode/hostname, --no-exec, and macOS LaunchAgent ownership).
///
/// On macOS, when the LaunchAgent plist is already installed and points at the
/// current `World.app` binary, uses `launchctl kickstart -k` directly (~300ms)
/// and waits for the new PID to answer on the local socket.
pub async fn restart_background() -> Result<PathBuf> {
    let prev = crate::client::Client::local().status().await.ok();

    #[cfg(target_os = "macos")]
    {
        let prev_pid = prev.as_ref().map(|s| s.pid);
        if let Some(sock) = try_fast_launchagent_kickstart(prev_pid).await {
            return Ok(sock);
        }
    }

    #[cfg(target_os = "macos")]
    let plist_opts = read_macos_launchagent_opts();

    let (tailscale, tailscale_mode, tailscale_hostname, no_exec, port, allow_members) =
        if let Some(ref st) = prev {
            let ts_on = st.tailscale_ip.is_some()
                || st.tailscale_auth_url.is_some()
                || st.tailscale_mode.is_some();
            let mode = match st.tailscale_mode.as_deref() {
                Some(m) if m.starts_with("node") => TailscaleMode::Node,
                Some("tailnet-serve") => TailscaleMode::Serve,
                Some("host-tailnet") => TailscaleMode::Host,
                _ => TailscaleMode::Auto,
            };
            let hn = st.tailscale_mode.as_deref().and_then(|m| {
                m.strip_prefix("node (")
                    .and_then(|rest| rest.strip_suffix(')'))
                    .map(str::to_string)
            });
            let allow_m = st
                .auth_mode
                .as_deref()
                .is_some_and(|a| a.contains("member"));
            #[cfg(target_os = "macos")]
            if !ts_on && let Some(p) = plist_opts && p.0 {
                p
            } else {
                (ts_on, mode, hn, !st.exec_enabled, crate::types::DEFAULT_PORT, allow_m)
            }
            #[cfg(not(target_os = "macos"))]
            { (ts_on, mode, hn, !st.exec_enabled, crate::types::DEFAULT_PORT, allow_m) }
        } else {
            #[cfg(target_os = "macos")]
            { plist_opts.unwrap_or((false, TailscaleMode::Auto, None, false, crate::types::DEFAULT_PORT, false)) }
            #[cfg(not(target_os = "macos"))]
            { (false, TailscaleMode::Auto, None, false, crate::types::DEFAULT_PORT, false) }
        };

    let _ = stop_background();
    tokio::time::sleep(Duration::from_millis(120)).await;

    start_background(ServeOptions {
        tailscale,
        tailscale_mode,
        tailscale_hostname,
        port,
        allow_members,
        no_exec,
        ..default_local_opts()
    })
    .await
}

#[cfg(target_os = "macos")]
async fn try_fast_launchagent_kickstart(prev_pid: Option<u32>) -> Option<PathBuf> {
    let uid = launchd_uid().ok()?;
    let plist_path = launchagent_plist_path().ok()?;
    let raw = std::fs::read_to_string(&plist_path).ok()?;
    let expected_exe = crate::platform::preferred_daemon_executable();
    let expected_tag = format!("<string>{}</string>", expected_exe.display());
    if !raw.contains(&expected_tag) {
        return None;
    }

    let service = format!("gui/{uid}/{LAUNCHD_LABEL}");
    let ks = std::process::Command::new("launchctl")
        .args(["kickstart", "-k", &service])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    if !ks.success() {
        return None;
    }

    let sock = config::default_socket_path();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Ok(st) = crate::client::Client::local().status().await
            && (prev_pid.is_none() || Some(st.pid) != prev_pid)
        {
            return Some(sock);
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    None
}

#[cfg(target_os = "macos")]
fn read_macos_launchagent_opts() -> Option<(bool, TailscaleMode, Option<String>, bool, u16, bool)> {
    let path = launchagent_plist_path().ok()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let tailscale = raw.contains("<string>--tailscale</string>");
    let no_exec = raw.contains("<string>--no-exec</string>");
    let allow_members = raw.contains("<string>--tailscale-allow-members</string>");
    let mode = if raw.contains("<string>node</string>") {
        TailscaleMode::Node
    } else if raw.contains("<string>serve</string>") {
        TailscaleMode::Serve
    } else if raw.contains("<string>host</string>") {
        TailscaleMode::Host
    } else {
        TailscaleMode::Auto
    };
    let hostname = extract_plist_flag_value(&raw, "--tailscale-hostname");
    let port = extract_plist_flag_value(&raw, "--port")
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(crate::types::DEFAULT_PORT);
    Some((tailscale, mode, hostname, no_exec, port, allow_members))
}

#[cfg(target_os = "macos")]
fn extract_plist_flag_value(raw: &str, flag: &str) -> Option<String> {
    let needle = format!("<string>{flag}</string>");
    let idx = raw.find(&needle)?;
    let after = &raw[idx + needle.len()..];
    let start = after.find("<string>")? + "<string>".len();
    let rest = &after[start..];
    let end = rest.find("</string>")?;
    let val = rest[..end].trim();
    if val.is_empty() { None } else { Some(val.to_string()) }
}

/// Install a native login daemon (launchd LaunchAgent on macOS, systemd --user on Linux).
#[allow(unused_variables)]
pub fn install_service(
    tailscale: bool,
    tailscale_mode: TailscaleMode,
    tailscale_hostname: Option<&str>,
    port: u16,
    allow_members: bool,
    no_exec: bool,
    no_prompt: bool,
) -> Result<String> {
    let mode_str = tailscale_mode_str(tailscale_mode);

    #[cfg(target_os = "macos")]
    {
        let uid = launchd_uid()?;
        let exe = crate::platform::preferred_daemon_executable();
        let exe_str = exe.display().to_string();

        // Stop any detached or existing LaunchAgent server first so launchd owns the socket cleanly.
        let _ = stop_background();
        if !no_prompt && !env_truthy("WORLD_NO_PROMPT") {
            clear_tcc_prompt_stamp();
        }

        let home = std::env::var("HOME").context("HOME not set")?;
        let agents_dir = PathBuf::from(&home).join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents_dir)?;
        let plist_path = agents_dir.join(format!("{LAUNCHD_LABEL}.plist"));
        let log_path = config::default_log_path();
        if let Some(p) = log_path.parent() {
            config::ensure_private_dir(p)?;
        }

        let mut args = vec![
            format!("        <string>{exe_str}</string>"),
            "        <string>server</string>".to_string(),
            "        <string>run</string>".to_string(),
        ];
        if tailscale {
            args.push("        <string>--tailscale</string>".to_string());
            args.push("        <string>--tailscale-mode</string>".to_string());
            args.push(format!("        <string>{mode_str}</string>"));
            args.push("        <string>--port</string>".to_string());
            args.push(format!("        <string>{port}</string>"));
            if let Some(hn) = tailscale_hostname {
                args.push("        <string>--tailscale-hostname</string>".to_string());
                args.push(format!("        <string>{hn}</string>"));
            }
        }
        if allow_members {
            args.push("        <string>--tailscale-allow-members</string>".to_string());
        }
        if no_exec {
            args.push("        <string>--no-exec</string>".to_string());
        }
        if no_prompt {
            args.push("        <string>--no-prompt</string>".to_string());
        }

        let associated_bundle = if crate::platform::find_world_app_bundle().is_some() {
            format!(
                "    <key>AssociatedBundleIdentifiers</key>\n    <array>\n        <string>{}</string>\n    </array>\n",
                crate::platform::WORLD_BUNDLE_ID
            )
        } else {
            String::new()
        };

        let launch_path = format!(
            "{home}/.world/bin:{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/Applications/Tailscale.app/Contents/MacOS:/usr/bin:/bin:/usr/sbin:/sbin"
        );
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
    <key>Label</key>\n\
    <string>{LAUNCHD_LABEL}</string>\n\
{associated_bundle}\
    <key>ProgramArguments</key>\n\
    <array>\n\
{}\n\
    </array>\n\
    <key>EnvironmentVariables</key>\n\
    <dict>\n\
        <key>PATH</key>\n\
        <string>{}</string>\n\
    </dict>\n\
    <key>ProcessType</key>\n\
    <string>Interactive</string>\n\
    <key>LimitLoadToSessionType</key>\n\
    <string>Aqua</string>\n\
    <key>RunAtLoad</key>\n\
    <true/>\n\
    <key>KeepAlive</key>\n\
    <true/>\n\
    <key>StandardOutPath</key>\n\
    <string>{}</string>\n\
    <key>StandardErrorPath</key>\n\
    <string>{}</string>\n\
</dict>\n\
</plist>\n",
            args.join("\n"),
            launch_path,
            log_path.display(),
            log_path.display()
        );
        std::fs::write(&plist_path, plist)?;

        let domain = format!("gui/{uid}");
        let service = format!("{domain}/{LAUNCHD_LABEL}");
        launchctl_bootout(uid);
        let _ = std::process::Command::new("launchctl")
            .args(["enable", &service])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();

        let out = std::process::Command::new("launchctl")
            .args(["bootstrap", &domain])
            .arg(&plist_path)
            .stdin(std::process::Stdio::null())
            .output()
            .context("failed to run launchctl bootstrap")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let ks = std::process::Command::new("launchctl")
                .args(["kickstart", "-k", &service])
                .stdin(std::process::Stdio::null())
                .output();
            let ks_ok = ks.as_ref().map(|o| o.status.success()).unwrap_or(false);
            ensure!(
                ks_ok,
                "launchctl bootstrap {domain} {} failed: {stderr}",
                plist_path.display()
            );
        } else {
            let _ = std::process::Command::new("launchctl")
                .args(["kickstart", "-k", &service])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        Ok(format!(
            "installed and started macOS LaunchAgent {} ({service})",
            plist_path.display()
        ))
    }

    #[cfg(target_os = "linux")]
    {
        let exe = std::env::current_exe()?.canonicalize()?;
        let exe_str = exe.display().to_string();
        let home = std::env::var("HOME").context("HOME not set")?;
        let unit_dir = PathBuf::from(&home).join(".config/systemd/user");
        std::fs::create_dir_all(&unit_dir)?;
        let unit_path = unit_dir.join("world.service");
        let mut flags = String::from("server run");
        if tailscale {
            flags.push_str(&format!(" --tailscale --tailscale-mode {mode_str} --port {port}"));
            if let Some(hn) = tailscale_hostname {
                flags.push_str(&format!(" --tailscale-hostname {hn}"));
            }
        }
        if allow_members {
            flags.push_str(" --tailscale-allow-members");
        }
        if no_exec {
            flags.push_str(" --no-exec");
        }
        let mut env_lines = Vec::new();
        if let Some(d) = std::env::var("DISPLAY").ok().filter(|s| !s.is_empty()) {
            env_lines.push(format!("Environment=DISPLAY={d}"));
        }
        if let Some(xa) = std::env::var("XAUTHORITY").ok().filter(|s| !s.is_empty()) {
            env_lines.push(format!("Environment=XAUTHORITY={xa}"));
        }
        let env_block = if env_lines.is_empty() {
            String::new()
        } else {
            format!("{}\n", env_lines.join("\n"))
        };
        let unit = format!(
            "[Unit]\nDescription=World native desktop control server\nAfter=network-online.target graphical-session.target\nPartOf=graphical-session.target\n\n[Service]\n{env_block}ExecStart={exe_str} {flags}\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=graphical-session.target default.target\n"
        );
        std::fs::write(&unit_path, unit)?;
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status();
        let st = std::process::Command::new("systemctl")
            .args(["--user", "enable", "--now", "world.service"])
            .status()?;
        ensure!(st.success(), "systemctl --user enable --now world.service failed");
        Ok(format!("installed systemd user service {}", unit_path.display()))
    }
}

pub fn uninstall_service() -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        let uid = launchd_uid()?;
        let plist_path = launchagent_plist_path()?;
        launchctl_bootout(uid);
        let _ = std::fs::remove_file(&plist_path);
        let _ = terminate_all_world_daemons();
        Ok(format!("removed {}", plist_path.display()))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let unit_path = PathBuf::from(&home).join(".config/systemd/user/world.service");
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "disable", "--now", "world.service"])
            .status();
        let _ = std::fs::remove_file(&unit_path);
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status();
        Ok(format!("removed {}", unit_path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::is_world_server_command;

    #[test]
    fn detects_world_server_run_cmdlines() {
        assert!(is_world_server_command("/Applications/World.app/Contents/MacOS/world server run --tailscale"));
        assert!(is_world_server_command("/Users/ashwa/.world/bin/world server run"));
        assert!(is_world_server_command("world server run --no-prompt"));
        assert!(!is_world_server_command("/Applications/World.app/Contents/MacOS/world server status"));
        assert!(!is_world_server_command("/Users/ashwa/.world/bin/world-tsnet --sock /tmp/a"));
        assert!(!is_world_server_command("grep world server run"));
    }
}
