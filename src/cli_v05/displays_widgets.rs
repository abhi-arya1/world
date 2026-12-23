//! CLI handlers for world display and world widget.
use std::time::Duration;

use anyhow::{Context, Result};

use crate::client::Client;
use crate::{DisplaysCmd, WidgetsCmd, ui, widgets};

pub(crate) async fn handle_displays(
    cmd: DisplaysCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let c = Client::resolve(server_arg, timeout, autostart).await?;
    use hyper::Method;
    match cmd {
        DisplaysCmd::List => {
            let v = c.raw_json(Method::GET, "/displays", None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let list = v.get("displays").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            if list.is_empty() {
                println!("{} no virtual agent displays active — run `world displays create`", ui::dim("·"));
                return Ok(());
            }
            ui::heading("Virtual Agent Displays");
            for d in list {
                let id = d.get("id").and_then(|x| x.as_str()).unwrap_or("-");
                let name = d.get("name").and_then(|x| x.as_str()).unwrap_or("-");
                let disp = d
                    .get("display_ref")
                    .or_else(|| d.get("display"))
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("-");
                let w = d.get("width").and_then(|x| x.as_u64()).unwrap_or(0);
                let h = d.get("height").and_then(|x| x.as_u64()).unwrap_or(0);
                let ctrl = d.get("control").and_then(|x| x.as_str()).unwrap_or("agent");
                let badge = if ctrl == "human" { ui::yellow("HUMAN TAKEOVER") } else { ui::green("agent") };
                let policy_tag = format_display_policy_tag(d.get("policy"));
                if policy_tag.is_empty() {
                    println!("  {}  {}  {}  {}x{}  [{}]", ui::bold(id), name, ui::cyan(disp), w, h, badge);
                } else {
                    println!("  {}  {}  {}  {}x{}  [{}]  {}", ui::bold(id), name, ui::cyan(disp), w, h, badge, ui::dim(&policy_tag));
                }
            }
        }
        DisplaysCmd::Create { name, width, height, allow_domains, approve_actions, redact_secrets, ttl, idle_ttl } => {
            let ttl_secs = ttl.as_deref().map(crate::displays::parse_duration_secs).transpose()?;
            let idle_ttl_secs = idle_ttl.as_deref().map(crate::displays::parse_duration_secs).transpose()?;
            let mut payload = serde_json::json!({
                "name": name, "width": width, "height": height,
                "allow_domains": allow_domains, "approve_actions": approve_actions, "redact_secrets": redact_secrets,
            });
            if let Some(obj) = payload.as_object_mut() {
                if let Some(v) = ttl_secs {
                    obj.insert("ttl_secs".into(), serde_json::json!(v));
                }
                if let Some(v) = idle_ttl_secs {
                    obj.insert("idle_ttl_secs".into(), serde_json::json!(v));
                }
            }
            let v = c.raw_json(Method::POST, "/displays", Some(&payload)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if let Some(d) = v.get("display") {
                ui::ok_line(&format!(
                    "created virtual display {} ({}, {}x{}, backend={})",
                    d.get("id").and_then(|x| x.as_str()).unwrap_or("-"),
                    d.get("display_ref").or_else(|| d.get("display")).and_then(|x| x.as_str()).unwrap_or("-"),
                    d.get("width").and_then(|x| x.as_u64()).unwrap_or(0),
                    d.get("height").and_then(|x| x.as_u64()).unwrap_or(0),
                    d.get("backend").and_then(|x| x.as_str()).unwrap_or("-"),
                ));
            }
        }
        DisplaysCmd::Open { id, target } => {
            let v = c.raw_json(Method::POST, &format!("/displays/{id}/open"), Some(&serde_json::json!({ "target": target }))).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("launched in {id} (pid={})", v.get("pid").and_then(|x| x.as_u64()).unwrap_or(0)));
            }
        }
        DisplaysCmd::See { id, max_width: _, out } => {
            let v = c.raw_json(Method::GET, &format!("/displays/{id}/frame.json"), None).await?;
            let b64 = v.get("image_b64").and_then(|x| x.as_str()).unwrap_or("");
            let path = crate::cli_parse::save_image(b64, crate::types::ImageFormatKind::Jpeg, out)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "id": id,
                    "path": path.display().to_string(),
                    "width": v.get("width"),
                    "height": v.get("height"),
                }))?);
            } else {
                ui::ok_line(&format!("captured {id} -> {}", path.display()));
            }
        }
        DisplaysCmd::Input { id, op, x, y, text, key, dy, human } => {
            let payload = serde_json::json!({ "op": op, "x": x, "y": y, "text": text, "key": key, "dy": dy, "human": human });
            let v = c.raw_json(Method::POST, &format!("/displays/{id}/input"), Some(&payload)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("sent {op} to {id}"));
            }
        }
        DisplaysCmd::Record { cmd } => {
            return crate::cli::record_cmd::handle_record(&c, cmd, json_mode).await;
        }
        DisplaysCmd::Takeover { ref id } | DisplaysCmd::Handback { ref id } => {
            let is_takeover = matches!(cmd, DisplaysCmd::Takeover { .. });
            let ep = if is_takeover { "takeover" } else { "handback" };
            let v = c.raw_json(Method::POST, &format!("/displays/{id}/{ep}"), Some(&serde_json::json!({}))).await?;
            if json_mode { println!("{}", serde_json::to_string_pretty(&v)?); }
            else if is_takeover { ui::ok_line(&format!("human takeover active on {id} (agent input paused)")); }
            else { ui::ok_line(&format!("handed control of {id} back to agent")); }
        }
        DisplaysCmd::Destroy { id } => {
            let v = c.raw_json(Method::DELETE, &format!("/displays/{id}"), None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("destroyed virtual display {id}"));
            }
        }
    }
    Ok(())
}

pub(crate) async fn handle_widgets(
    cmd: WidgetsCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    if matches!(cmd, WidgetsCmd::Schema) {
        let schema = widgets::widget_schema_json();
        println!("{}", serde_json::to_string_pretty(&schema)?);
        return Ok(());
    }
    let c = Client::resolve(server_arg, timeout, autostart).await?;
    use hyper::Method;
    match cmd {
        WidgetsCmd::Schema => unreachable!(),
        WidgetsCmd::List => {
            let v = c.raw_json(Method::GET, "/widgets", None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let list = v.get("widgets").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            if list.is_empty() {
                println!("{} no widgets yet — run `world widgets set <id> --json '{{...}}'`", ui::dim("·"));
                return Ok(());
            }
            ui::heading("Widgets");
            for w in list {
                let id = w.get("id").and_then(|x| x.as_str()).unwrap_or("-");
                let title = w.get("title").and_then(|x| x.as_str()).unwrap_or("-");
                let items = w.get("items").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                let actions = w.get("actions").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                println!(
                    "  {}  {}  {}",
                    ui::bold(id),
                    title,
                    ui::dim(&format!("{items} items · {actions} actions")),
                );
            }
        }
        WidgetsCmd::Set { id, spec, widget_json, json_output, preview, dry_run } => {
            widgets::validate_widget_id(&id)?;
            let raw = match (spec, widget_json) {
                (Some(s), _) => crate::cli_parse::read_spec_arg(s.as_str())?,
                (None, Some(s)) => crate::cli_parse::read_spec_arg(s.as_str())?,
                (None, None) => crate::cli_parse::read_spec_arg("-")?,
            };
            let payload: serde_json::Value =
                serde_json::from_str(&raw).context("widget spec must be valid JSON")?;
            let req: widgets::UpsertWidgetRequest = serde_json::from_value(payload.clone())
                .context("widget spec does not match UpsertWidgetRequest schema — run world widget schema")?;
            let preview_spec = widgets::WidgetSpec {
                id: id.clone(),
                title: req.title,
                subtitle: req.subtitle,
                icon: req.icon,
                hide_header: req.hide_header,
                surface: req.surface,
                accent: req.accent,
                bg: req.bg,
                bg_end: req.bg_end,
                sizes: req.sizes.unwrap_or_else(|| vec![widgets::WidgetSize::Medium]),
                refresh_secs: req.refresh_secs,
                items: req.items,
                actions: req.actions,
                open_target: req.open_target,
                notify: req.notify,
                webhook_url: req.webhook_url,
                updated_at_ms: 0,
            };
            let warnings = widgets::validate_widget_spec(&preview_spec);
            if preview {
                println!("{}", widgets::render_widget_ascii_preview(&preview_spec));
            }
            if dry_run {
                if json_output || json_mode {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "dry_run": true,
                        "id": id,
                        "warnings": warnings,
                    }))?);
                } else if !preview {
                    ui::ok_line(&format!("validated widget {} ({} warning(s))", ui::bold(&id), warnings.len()));
                    for w in &warnings {
                        println!("  {} {w}", ui::yellow("warning:"));
                    }
                }
                return Ok(());
            }
            let v = c.raw_json(Method::PUT, &format!("/widgets/{id}"), Some(&payload)).await?;
            if json_output || json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let title = v
                    .get("widget")
                    .and_then(|w| w.get("title"))
                    .and_then(|t| t.as_str())
                    .unwrap_or(&id);
                ui::ok_line(&format!("saved widget {} ({})", ui::bold(&id), title));
                for w in &warnings {
                    println!("  {} {w}", ui::yellow("warning:"));
                }
            }
        }
        WidgetsCmd::Get { id } => {
            widgets::validate_widget_id(&id)?;
            let v = c.raw_json(Method::GET, &format!("/widgets/{id}"), None).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        WidgetsCmd::Rm { id } => {
            widgets::validate_widget_id(&id)?;
            let v = c.raw_json(Method::DELETE, &format!("/widgets/{id}"), None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let removed = v.get("removed").and_then(|b| b.as_bool()).unwrap_or(false);
                if removed {
                    ui::ok_line(&format!("removed widget {}", ui::bold(&id)));
                } else {
                    println!("{} widget '{}' not found", ui::dim("·"), id);
                }
            }
        }
        WidgetsCmd::Action { id, action_id, payload } => {
            widgets::validate_widget_id(&id)?;
            let parsed_payload = match payload {
                Some(p) => Some(serde_json::from_str::<serde_json::Value>(&p).context("--payload must be valid JSON")?),
                None => None,
            };
            let body = serde_json::json!({
                "action_id": action_id,
                "payload": parsed_payload,
                "device": "cli",
            });
            let v = c.raw_json(Method::POST, &format!("/widgets/{id}/action"), Some(&body)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("triggered {} on widget {}", ui::bold(&action_id), ui::bold(&id)));
            }
        }
    }
    Ok(())
}

fn format_display_policy_tag(policy: Option<&serde_json::Value>) -> String {
    let Some(p) = policy.and_then(|v| v.as_object()) else {
        return String::new();
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(n) = p.get("allow_domains").and_then(|v| v.as_array()).map(|a| a.len()).filter(|&n| n > 0) {
        parts.push(format!("domains={n}"));
    }
    if let Some(n) = p.get("approve_actions").and_then(|v| v.as_array()).map(|a| a.len()).filter(|&n| n > 0) {
        parts.push(format!("approve={n}"));
    }
    if p.get("redact_secrets").and_then(|v| v.as_bool()).unwrap_or(false) {
        parts.push("redact".to_string());
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("policy: {}", parts.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::format_display_policy_tag;

    #[test]
    fn format_display_policy_tag_summarizes_active_guards() {
        assert_eq!(format_display_policy_tag(None), "");
        assert_eq!(format_display_policy_tag(Some(&serde_json::json!({}))), "");
        assert_eq!(
            format_display_policy_tag(Some(&serde_json::json!({
                "allow_domains": ["example.com", "github.com"],
                "approve_actions": ["#pay", "#del", "submit"],
                "redact_secrets": true,
            }))),
            "policy: domains=2 approve=3 redact"
        );
        assert_eq!(
            format_display_policy_tag(Some(&serde_json::json!({
                "allow_domains": ["example.com"],
                "redact_secrets": false,
            }))),
            "policy: domains=1"
        );
    }
}

