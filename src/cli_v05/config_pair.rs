//! CLI handlers for world config and world pair.
use std::time::Duration;

use anyhow::{Context, Result};

use crate::client::Client;
use crate::{ConfigCmd, apps, config, mods, ui, widgets};

const STARTER_CONFIG_JS: &str = r#"// World configuration (~/.world/config.js)
// Edit directly or ask your agent to customize keybinds, theme, or custom ⌘K commands.
// Reload live from World.app → Settings → Shortcuts → Reload.

const world = require("@world/config");

// Optional: override theme ("default" | "nord" | "solarized" | "everforest" | "dracula" | "monochrome")
// and appearance ("system" | "dark" | "light"):
// world.theme("default", "system");

// Override any shortcut ("cmd+k", "cmd+\\", "cmd+shift+o", "cmd+,", "ctrl+space", etc.)
world.keybinds({
  "palette.global": "cmd+shift+k",
  "palette.summon": "cmd+shift+\\",
  "palette.local": "cmd+k",
  "sidebar.toggle": "cmd+\\",
  "space.popout": "cmd+shift+o",
  "settings.open": "cmd+,",
});

// Register custom commands in ⌘K:
//   actions: "open_app:<id>" | "ask:<prompt>" | "open_url:<url>" | "reload"
// world.command("daily-brief", "Daily Brief", "ask:Summarize my open triage items and calendar");
"#;

pub(crate) fn handle_config(cmd: Option<ConfigCmd>, json_mode: bool) -> Result<()> {
    let root = config::world_dir();
    let cfg_js = config::user_config_path();
    let settings_json = config::settings_path();

    match cmd.unwrap_or(ConfigCmd::Show) {
        ConfigCmd::Path => {
            let payload = serde_json::json!({
                "world_home": root.display().to_string(),
                "config_js": cfg_js.display().to_string(),
                "settings_json": settings_json.display().to_string(),
                "hosts_json": config::hosts_path().display().to_string(),
                "apps_dir": apps::apps_dir().display().to_string(),
                "state_dir": apps::state_dir().display().to_string(),
                "mods_dir": mods::mods_dir().display().to_string(),
                "captures_dir": root.join("captures").display().to_string(),
                "browser_extension_dir": config::browser_extension_dir().display().to_string(),
                "runtime_dir": config::runtime_dir().display().to_string(),
            });
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                ui::heading("World Paths (~/.world/)");
                for (k, v) in payload.as_object().unwrap() {
                    ui::kv(k, v.as_str().unwrap_or(""));
                }
            }
        }
        ConfigCmd::Init => {
            std::fs::create_dir_all(&root)?;
            let created = if !cfg_js.exists() {
                std::fs::write(&cfg_js, STARTER_CONFIG_JS)?;
                true
            } else {
                false
            };
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "created": created,
                    "path": cfg_js.display().to_string(),
                }))?);
            } else if created {
                ui::ok_line(&format!("created {}", cfg_js.display()));
            } else {
                ui::ok_line(&format!("already exists: {}", cfg_js.display()));
            }
        }
        ConfigCmd::Show => {
            let cfg_src = std::fs::read_to_string(&cfg_js).ok();
            let settings_val: Option<serde_json::Value> = std::fs::read_to_string(&settings_json)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "world_home": root.display().to_string(),
                    "config_js_path": cfg_js.display().to_string(),
                    "config_js": cfg_src,
                    "settings_json_path": settings_json.display().to_string(),
                    "settings": settings_val,
                }))?);
            } else {
                ui::heading("World Configuration");
                ui::kv("home", &root.display().to_string());
                ui::kv("config.js", &cfg_js.display().to_string());
                ui::kv("settings.json", &settings_json.display().to_string());
                if let Some(val) = settings_val {
                    println!("\n# settings.json\n{}", serde_json::to_string_pretty(&val)?);
                }
                if let Some(src) = cfg_src {
                    println!("\n# config.js\n{src}");
                } else {
                    println!("\n(config.js not yet created — run 'world config init')");
                }
            }
        }
        ConfigCmd::Theme { theme, mode } => {
            std::fs::create_dir_all(&root)?;
            let mut val: serde_json::Value = std::fs::read_to_string(&settings_json)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            let obj = val.as_object_mut().context("settings.json must be a JSON object")?;
            if let Some(t) = theme {
                let canonical = match t.trim().to_lowercase().as_str() {
                    "default" | "obsidian" => "Obsidian",
                    "nord" | "abyssal" => "Abyssal",
                    "solarized" | "amber" => "Amber",
                    "everforest" | "emerald" => "Emerald",
                    "dracula" | "dusk" => "Dusk",
                    "monochrome" | "paper" => "Paper",
                    other => anyhow::bail!(
                        "unknown theme '{other}' (expected: default, nord, solarized, everforest, dracula, monochrome)"
                    ),
                };
                obj.insert("theme".to_string(), serde_json::Value::String(canonical.to_string()));
            }
            if let Some(m) = mode {
                let canonical = match m.trim().to_lowercase().as_str() {
                    "system" => "System",
                    "dark" => "Dark",
                    "light" => "Light",
                    other => anyhow::bail!("unknown mode '{other}' (expected: system, dark, light)"),
                };
                obj.insert("appearance".to_string(), serde_json::Value::String(canonical.to_string()));
            }
            std::fs::write(&settings_json, serde_json::to_string_pretty(&val)?)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "path": settings_json.display().to_string(),
                    "settings": val,
                }))?);
            } else {
                ui::ok_line(&format!("updated {}", settings_json.display()));
            }
        }
        ConfigCmd::Open => {
            if !cfg_js.exists() {
                std::fs::create_dir_all(&root)?;
                std::fs::write(&cfg_js, STARTER_CONFIG_JS)?;
            }
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&cfg_js).spawn();
            #[cfg(not(target_os = "macos"))]
            let _ = std::process::Command::new("xdg-open").arg(&cfg_js).spawn();
            ui::ok_line(&format!("opened {}", cfg_js.display()));
        }
    }
    Ok(())
}


pub(crate) async fn handle_pair(
    url_override: Option<String>,
    name_override: Option<String>,
    no_qr: bool,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let c = Client::resolve(server_arg, timeout, autostart).await?;
    let st = c.status().await?;

    let display_name = name_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| st.hostname.clone());

    let (server_url, transport) = if let Some(u) = url_override.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        (u, "custom")
    } else if let Some(ts_url) = st.tailscale_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (ts_url.to_string(), "tailscale")
    } else if let Some(dns) = st.tailscale_dns.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (format!("https://{}", dns.trim_end_matches('.')), "tailscale")
    } else if let Some(ip) = st.tailscale_ip.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (format!("http://{ip}:{}", crate::types::DEFAULT_PORT), "tailscale-ip")
    } else {
        (format!("http://127.0.0.1:{}", crate::types::DEFAULT_BRIDGE_PORT), "local")
    };

    let pair_url = widgets::build_pair_url(&server_url, &display_name);
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "name": display_name,
                "server_url": server_url,
                "transport": transport,
                "pair_url": pair_url,
            }))?
        );
        return Ok(());
    }

    ui::heading("Pair World for iOS");
    println!("  {}  {}", ui::dim("Server:"), ui::bold(&display_name));
    println!("  {}     {}", ui::dim("URL:"), ui::cyan(&server_url));
    println!("  {}    {}", ui::dim("Link:"), pair_url);
    if transport == "local" {
        println!(
            "  {}  Tailscale is off on this server — turn it on (`world server tailscale on`) or pass `--url` so your iPhone can reach it.",
            ui::yellow("Note:"),
        );
    }
    if !no_qr {
        println!();
        let qr = widgets::render_terminal_qr(&pair_url)?;
        for line in qr.lines() {
            println!("  {line}");
        }
        println!("  {}", ui::dim("Scan with your iPhone camera or the World iOS app."));
    }
    Ok(())
}

