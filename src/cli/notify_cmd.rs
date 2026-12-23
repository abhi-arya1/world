//! Closed-loop desktop + mobile push notifications (world notify).

use std::time::Duration;

use anyhow::Result;
use hyper::Method;

use crate::client::Client;
use crate::ui;
use crate::widgets::{self, NotifyRequest};

pub struct NotifyArgs {
    pub title: String,
    pub body: String,
    pub widget: Option<String>,
    pub target: Option<String>,
    pub silent: bool,
    pub dedupe_key: Option<String>,
    pub webhook: Option<String>,
}

pub async fn handle_notify(
    args: NotifyArgs,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    if let Some(srv) = server_arg {
        let c = Client::resolve(Some(srv), timeout, autostart).await?;
        let payload = serde_json::json!({
            "title": args.title,
            "body": args.body,
            "source": "cli",
            "widget_id": args.widget,
            "target": args.target,
            "silent": args.silent,
            "dedupe_key": args.dedupe_key,
            "webhook_url": args.webhook,
        });
        let v = c.raw_json(Method::POST, "/notifications", Some(&payload)).await?;
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&v)?);
        } else {
            let title = v.pointer("/notification/title").and_then(|x| x.as_str()).unwrap_or(&args.title);
            let id = v.pointer("/notification/id").and_then(|x| x.as_str()).unwrap_or("-");
            let apns_ok = v.pointer("/delivery/apns_delivered").and_then(|x| x.as_u64()).unwrap_or(0);
            let apns_att = v.pointer("/delivery/apns_attempted").and_then(|x| x.as_u64()).unwrap_or(0);
            let desk = v.pointer("/delivery/desktop_delivered").and_then(|x| x.as_bool()).unwrap_or(false);
            ui::ok_line(&format!(
                "notify {} ({}) · desktop={} · mobile={}/{}",
                ui::bold(title),
                ui::dim(id),
                if desk { "delivered" } else { "skipped" },
                apns_ok,
                apns_att
            ));
            if let Some(warn) = v.pointer("/delivery/warning").and_then(|x| x.as_str()) {
                println!("  {} {warn}", ui::yellow("warning:"));
            }
        }
        return Ok(());
    }

    let outcome = widgets::push_notification_outcome(NotifyRequest {
        title: args.title,
        body: args.body,
        source: Some("cli".into()),
        widget_id: args.widget,
        target: args.target,
        silent: args.silent,
        dedupe_key: args.dedupe_key,
        webhook_url: args.webhook,
    })?;
    if let Some(ref url) = outcome.notification.webhook_url {
        crate::apps::dispatch_single_webhook(
            url,
            "notification_created",
            serde_json::json!({
                "id": outcome.notification.id,
                "title": outcome.notification.title,
                "body": outcome.notification.body,
                "widget_id": outcome.notification.widget_id,
                "dedupe_key": outcome.notification.dedupe_key,
                "replaced": outcome.replaced,
            }),
        );
    }

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "notification": outcome.notification,
                "delivery": outcome.delivery,
                "replaced": outcome.replaced,
            }))?
        );
    } else {
        let d = &outcome.delivery;
        let replaced_tag = if outcome.replaced { " (updated)" } else { "" };
        ui::ok_line(&format!(
            "notify {} ({}){} · desktop={} · mobile={}/{}",
            ui::bold(&outcome.notification.title),
            ui::dim(&outcome.notification.id),
            replaced_tag,
            if d.desktop_delivered { "delivered" } else { "skipped" },
            d.apns_delivered,
            d.apns_attempted
        ));
        if let Some(ref warn) = d.warning {
            println!("  {} {warn}", ui::yellow("warning:"));
        }
    }
    Ok(())
}

pub async fn handle_notify_devices(
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    if let Some(srv) = server_arg {
        let c = Client::resolve(Some(srv), timeout, autostart).await?;
        let v = c.raw_json(Method::GET, "/push/devices", None).await?;
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let devices = widgets::list_push_devices()?;
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "count": devices.len(),
                "devices": devices,
            }))?
        );
        return Ok(());
    }
    if devices.is_empty() {
        println!(
            "{} no push devices registered — open World on iOS and pair via world pair",
            ui::dim("·")
        );
        return Ok(());
    }
    ui::heading("Registered Push Devices");
    for d in devices {
        let name = d.device_name.as_deref().unwrap_or("iOS device");
        let short_tok: String = d.token.chars().take(10).collect();
        let env_label = if d.sandbox { "sandbox" } else { "production" };
        println!(
            "  {}  {}  {}  {}",
            ui::bold(name),
            ui::dim(&format!("{}/{}", d.platform, env_label)),
            ui::cyan(&format!("{short_tok}…")),
            ui::dim(&d.updated_at_ms.to_string()),
        );
    }
    Ok(())
}
