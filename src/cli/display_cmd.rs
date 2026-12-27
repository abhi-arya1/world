//! CLI handler for isolated virtual displays (world display).
use std::time::Duration;

use anyhow::{Context, Result};
use hyper::Method;

use crate::cli::record_cmd::handle_record;
use crate::cli::subcommands::DisplaysCmd;
use crate::cli_parse::save_image;
use crate::client::Client;
use crate::types::ImageFormatKind;
use crate::ui;

pub(crate) async fn handle_displays(
    cmd: DisplaysCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let c = Client::resolve(server_arg, None, timeout, autostart).await?;
    match cmd {
        DisplaysCmd::List => {
            let v = c.raw_json(Method::GET, "/displays", None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let items = v["displays"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{}", ui::dim("No active virtual displays. Run 'world display new'."));
                return Ok(());
            }
            for d in items {
                let id = d["id"].as_str().unwrap_or("-");
                let name = d["name"].as_str().unwrap_or("-");
                let backend = d["backend"].as_str().unwrap_or("-");
                let dref = d["display_ref"].as_str().unwrap_or("-");
                let w = d["width"].as_u64().unwrap_or(0);
                let h = d["height"].as_u64().unwrap_or(0);
                let ctrl = d["control"].as_str().unwrap_or("agent");
                let badge = if ctrl == "human" {
                    ui::yellow("human")
                } else {
                    ui::green("agent")
                };
                println!(
                    "  {}  {:<20} {}x{}  {}  {}  {}",
                    ui::cyan(id),
                    name,
                    w,
                    h,
                    badge,
                    ui::dim(backend),
                    ui::dim(dref)
                );
            }
            Ok(())
        }
        DisplaysCmd::Create { name, width, height } => {
            let payload = serde_json::json!({
                "name": name,
                "width": width,
                "height": height,
            });
            let v = c.raw_json(Method::POST, "/displays", Some(&payload)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let d = &v["display"];
                let id = d["id"].as_str().unwrap_or("-");
                let dref = d["display_ref"].as_str().unwrap_or("-");
                let w = d["width"].as_u64().unwrap_or(0);
                let h = d["height"].as_u64().unwrap_or(0);
                ui::ok_line(&format!(
                    "created display {} ({w}x{h} · {dref})",
                    ui::bold_cyan(id)
                ));
                if let Some(url) = v["url"].as_str() {
                    ui::kv("view", &ui::cyan(url));
                }
            }
            Ok(())
        }
        DisplaysCmd::Open { id, target } => {
            let payload = serde_json::json!({ "target": target });
            let v = c
                .raw_json(Method::POST, &format!("/displays/{id}/open"), Some(&payload))
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("opened {target} in {}", ui::cyan(&id)));
            }
            Ok(())
        }
        DisplaysCmd::Frame { id, max_width, out } => {
            let v = c
                .raw_json(
                    Method::GET,
                    &format!("/displays/{id}/frame.json?max_width={max_width}"),
                    None,
                )
                .await?;
            let b64 = v["jpeg_b64"]
                .as_str()
                .context("server response missing jpeg_b64")?;
            let path = save_image(b64, ImageFormatKind::Jpeg, out)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "id": id,
                        "width": v["width"],
                        "height": v["height"],
                        "image_path": path.display().to_string(),
                    }))?
                );
            } else {
                ui::kv("image", &ui::cyan(&path.display().to_string()));
            }
            Ok(())
        }
        DisplaysCmd::Input { id, op, x, y, text, key, dy, human } => {
            let payload = serde_json::json!({
                "op": op,
                "human": human,
                "x": x,
                "y": y,
                "text": text,
                "key": key,
                "dy": dy,
            });
            let v = c
                .raw_json(Method::POST, &format!("/displays/{id}/input"), Some(&payload))
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("sent {op} to {}", ui::cyan(&id)));
            }
            Ok(())
        }
        DisplaysCmd::Takeover { id } => {
            let v = c
                .raw_json(Method::POST, &format!("/displays/{id}/takeover"), None)
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!(
                    "you have control of {} (agent paused)",
                    ui::cyan(&id)
                ));
                if let Some(url) = v["url"].as_str() {
                    ui::kv("open", &ui::cyan(url));
                }
            }
            Ok(())
        }
        DisplaysCmd::Handback { id } => {
            let v = c
                .raw_json(Method::POST, &format!("/displays/{id}/handback"), None)
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("handed control of {} back to agent", ui::cyan(&id)));
            }
            Ok(())
        }
        DisplaysCmd::Record { cmd } => handle_record(&c, cmd, json_mode).await,
        DisplaysCmd::Destroy { id } => {
            let v = c
                .raw_json(Method::DELETE, &format!("/displays/{id}"), None)
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("destroyed display {}", ui::cyan(&id)));
            }
            Ok(())
        }
    }
}
