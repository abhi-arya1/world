use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use super::{ServeOptions, clear_tcc_prompt_stamp, prompt_disabled_by_env, prompt_enabled_by_env};
use crate::config;
use crate::tailscale::TailscaleMode;

pub async fn start_background(opts: ServeOptions) -> Result<PathBuf> {
    let sock = opts.socket.unwrap_or_else(config::default_socket_path);
    if !opts.no_prompt && !prompt_disabled_by_env() && prompt_enabled_by_env() {
        clear_tcc_prompt_stamp();
    }
    if sock.exists() {
        if let Ok(st) = crate::client::Client::local().status().await {
            let ts_active = st.tailscale_ip.is_some() || st.tailscale_auth_url.is_some();
            let mode_mismatch = opts.tailscale
                && match opts.tailscale_mode {
                    TailscaleMode::Node => !st.tailscale_mode.as_deref().unwrap_or("").starts_with("node"),
                    TailscaleMode::Serve => st.tailscale_mode.as_deref() != Some("tailnet-serve"),
                    TailscaleMode::Host => st.tailscale_mode.as_deref() != Some("host-tailnet"),
                    TailscaleMode::Auto => false,
                };
            let needs_restart = (opts.tailscale && !ts_active)
                || (!opts.tailscale && ts_active)
                || mode_mismatch
                || (opts.no_exec && st.exec_enabled)
                || (!opts.no_exec && !st.exec_enabled)
                || st.version != env!("CARGO_PKG_VERSION");
            if !needs_restart {
                return Ok(sock);
            }
            let _ = stop_background();
            if sock.exists() {
                let _ = std::fs::remove_file(&sock);
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }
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
        let mode_str = match opts.tailscale_mode {
            TailscaleMode::Auto => "auto",
            TailscaleMode::Host => "host",
            TailscaleMode::Serve => "serve",
            TailscaleMode::Node => "node",
        };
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
        if let Ok(st) = crate::client::Client::local().status().await {
            if st.pid == expected_pid {
                return Ok(sock);
            }
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    bail!("world server did not come up in 12s (check {})", log_path.display())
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

pub fn stop_background() -> Result<bool> {
    let pid_path = config::default_pid_path();
    let Ok(raw) = std::fs::read_to_string(&pid_path) else {
        return Ok(false);
    };
    let pid: i32 = raw.trim().parse().context("invalid server.pid")?;
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let rc = unsafe { kill(pid, 15) };
        if rc != 0 {
            let _ = std::fs::remove_file(&pid_path);
            return Ok(false);
        }
    }
    for _ in 0..30 {
        if !pid_path.exists() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&pid_path);
    Ok(true)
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
    let exe = std::env::current_exe()?.canonicalize()?;
    let exe_str = exe.display().to_string();
    let mode_str = match tailscale_mode {
        TailscaleMode::Auto => "auto",
        TailscaleMode::Host => "host",
        TailscaleMode::Serve => "serve",
        TailscaleMode::Node => "node",
    };

    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let uid = unsafe { geteuid() };
        ensure!(
            uid != 0,
            "do not run `world server install` with sudo — a macOS LaunchAgent runs in your user GUI session (run `world server install` without sudo)"
        );

        // Stop any detached server first so launchd owns the socket and Tailscale port cleanly.
        let _ = stop_background();
        if !no_prompt && !prompt_disabled_by_env() {
            clear_tcc_prompt_stamp();
        }

        let home = std::env::var("HOME").context("HOME not set")?;
        let agents_dir = PathBuf::from(&home).join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents_dir)?;
        let plist_path = agents_dir.join("dev.world.server.plist");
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
        let launch_path = format!(
            "{home}/.world/bin:{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/Applications/Tailscale.app/Contents/MacOS:/usr/bin:/bin:/usr/sbin:/sbin"
        );
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
    <key>Label</key>\n\
    <string>dev.world.server</string>\n\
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
        let service = format!("{domain}/dev.world.server");
        // Quietly clear any prior registration without spamming "Unload failed: 5"
        let _ = std::process::Command::new("launchctl")
            .args(["bootout", &service])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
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
            // Fallback: if already bootstrapped (race), kickstart it cleanly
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
        Ok(format!("installed and started macOS LaunchAgent {} ({service})", plist_path.display()))
    }

    #[cfg(target_os = "linux")]
    {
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
        let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        let st = std::process::Command::new("systemctl").args(["--user", "enable", "--now", "world.service"]).status()?;
        ensure!(st.success(), "systemctl --user enable --now world.service failed");
        Ok(format!("installed systemd user service {}", unit_path.display()))
    }
}

pub fn uninstall_service() -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let uid = unsafe { geteuid() };
        ensure!(
            uid != 0,
            "do not run `world server uninstall` with sudo — run it as your normal user"
        );
        let home = std::env::var("HOME").context("HOME not set")?;
        let plist_path = PathBuf::from(&home).join("Library/LaunchAgents/dev.world.server.plist");
        let service = format!("gui/{uid}/dev.world.server");
        let _ = std::process::Command::new("launchctl")
            .args(["bootout", &service])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = std::fs::remove_file(&plist_path);
        Ok(format!("removed {}", plist_path.display()))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").context("HOME not set")?;
        let unit_path = PathBuf::from(&home).join(".config/systemd/user/world.service");
        let _ = std::process::Command::new("systemctl").args(["--user", "disable", "--now", "world.service"]).status();
        let _ = std::fs::remove_file(&unit_path);
        let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        Ok(format!("removed {}", unit_path.display()))
    }
}

