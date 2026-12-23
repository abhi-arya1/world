//! Live Activities CLI handler (`world activity start|update|end|ls`).

use anyhow::Result;
use clap::Subcommand;
use hyper::Method;

use crate::client::Client;
use crate::ui;

#[derive(Subcommand, Debug)]
pub enum ActivityCommand {
    /// Start a new Live Activity tracked by the World daemon.
    Start {
        /// Unique activity ID (e.g. deploy-42).
        id: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        status: String,
        #[arg(long)]
        progress: Option<f32>,
        #[arg(long)]
        display: Option<String>,
        #[arg(long)]
        approval: Option<String>,
        #[arg(long)]
        needs_human: bool,
        #[arg(long)]
        tone: Option<String>,
        /// Optional per-activity webhook URL fired on lifecycle transitions.
        #[arg(long)]
        webhook: Option<String>,
    },
    /// Update an active Live Activity and fan out to paired ActivityKit tokens.
    Update {
        /// Activity ID to update.
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        progress: Option<f32>,
        #[arg(long)]
        display: Option<String>,
        #[arg(long)]
        approval: Option<String>,
        #[arg(long)]
        needs_human: Option<bool>,
        #[arg(long)]
        tone: Option<String>,
        /// Optional per-activity webhook URL (updates or attaches webhook).
        #[arg(long)]
        webhook: Option<String>,
    },
    /// End a Live Activity and dismiss it on paired iOS devices.
    End {
        /// Activity ID to end.
        id: String,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        tone: Option<String>,
    },
    /// List active and recent Live Activities.
    #[command(alias = "list")]
    Ls,
}

pub async fn handle_activity(client: &Client, cmd: ActivityCommand, json_out: bool) -> Result<()> {
    match cmd {
        ActivityCommand::Start {
            id,
            title,
            status,
            progress,
            display,
            approval,
            needs_human,
            tone,
            webhook,
        } => {
            let payload = serde_json::json!({
                "id": id,
                "title": title,
                "status": status,
                "progress": progress,
                "display_id": display,
                "approval_id": approval,
                "needs_human": needs_human,
                "tone": tone,
                "webhook_url": webhook,
            });
            let v = client.raw_json(Method::POST, "/activities", Some(&payload)).await?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let act_id = v.pointer("/activity/id").and_then(|x| x.as_str()).unwrap_or(&id);
                let act_title = v.pointer("/activity/title").and_then(|x| x.as_str()).unwrap_or(&title);
                let delivered = v.pointer("/delivery/delivered").and_then(|x| x.as_u64()).unwrap_or(0);
                let attempted = v.pointer("/delivery/attempted").and_then(|x| x.as_u64()).unwrap_or(0);
                ui::ok_line(&format!(
                    "activity {} started · {} · push={}/{}",
                    ui::bold(act_id),
                    act_title,
                    delivered,
                    attempted
                ));
            }
        }
        ActivityCommand::Update {
            id,
            title,
            status,
            progress,
            display,
            approval,
            needs_human,
            tone,
            webhook,
        } => {
            let payload = serde_json::json!({
                "title": title,
                "status": status,
                "progress": progress,
                "display_id": display,
                "approval_id": approval,
                "needs_human": needs_human,
                "tone": tone,
                "webhook_url": webhook,
            });
            let path = format!("/activities/{id}/update");
            let v = client.raw_json(Method::POST, &path, Some(&payload)).await?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let act_status = v.pointer("/activity/status").and_then(|x| x.as_str()).unwrap_or("");
                let delivered = v.pointer("/delivery/delivered").and_then(|x| x.as_u64()).unwrap_or(0);
                let attempted = v.pointer("/delivery/attempted").and_then(|x| x.as_u64()).unwrap_or(0);
                ui::ok_line(&format!(
                    "activity {} updated · {} · push={}/{}",
                    ui::bold(&id),
                    ui::dim(act_status),
                    delivered,
                    attempted
                ));
            }
        }
        ActivityCommand::End { id, status, tone } => {
            let payload = serde_json::json!({
                "status": status,
                "tone": tone,
            });
            let path = format!("/activities/{id}/end");
            let v = client.raw_json(Method::POST, &path, Some(&payload)).await?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let delivered = v.pointer("/delivery/delivered").and_then(|x| x.as_u64()).unwrap_or(0);
                let attempted = v.pointer("/delivery/attempted").and_then(|x| x.as_u64()).unwrap_or(0);
                ui::ok_line(&format!(
                    "activity {} ended · push={}/{}",
                    ui::bold(&id),
                    delivered,
                    attempted
                ));
            }
        }
        ActivityCommand::Ls => {
            let v = client.raw_json(Method::GET, "/activities", None).await?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let list = v
                .get("activities")
                .and_then(|x| x.as_array())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if list.is_empty() {
                println!("{} no activities", ui::dim("·"));
                return Ok(());
            }
            ui::heading("Live Activities");
            for item in list {
                let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("-");
                let title = item.get("title").and_then(|x| x.as_str()).unwrap_or("");
                let status = item.get("status").and_then(|x| x.as_str()).unwrap_or("");
                let state = item.get("state").and_then(|x| x.as_str()).unwrap_or("active");
                let needs = item.get("needs_human").and_then(|x| x.as_bool()).unwrap_or(false);
                let pct = item
                    .get("progress")
                    .and_then(|x| x.as_f64())
                    .map(|p| format!(" {}%", (p * 100.0).round() as i64))
                    .unwrap_or_default();
                let flag = if needs { " [needs-human]" } else { "" };
                println!(
                    "  {}  {}  {}{}{}  {}",
                    ui::bold(id),
                    ui::dim(state),
                    title,
                    ui::cyan(&pct),
                    ui::yellow(flag),
                    ui::dim(status),
                );
            }
        }
    }
    Ok(())
}
