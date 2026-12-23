//! Browser DOM/CDP & authenticated extension commands (world web).

use std::time::Duration;

use anyhow::{Result, bail};
use clap::Subcommand;
use hyper::Method;

use crate::client::Client;
use crate::ui;

#[derive(Subcommand)]
pub(crate) enum WebCmd {
    /// Inspect interactive DOM/ARIA controls and page metadata via CDP (respects -D <display>)
    Dom {
        /// Filter controls by substring
        #[arg(short, long)]
        query: Option<String>,
        /// Max controls to return (default 80)
        #[arg(long, default_value_t = 80)]
        limit: usize,
        /// Also include visible page text
        #[arg(long)]
        text: bool,
    },
    /// Evaluate a JavaScript expression in the active Chromium page via CDP
    Eval {
        /// JavaScript expression to evaluate
        expr: String,
    },
    /// Click an element by CSS selector via CDP
    Click {
        /// CSS selector (e.g. "button[type=submit]", "#login")
        selector: String,
    },
    /// Fill an input element by CSS selector via CDP
    Fill {
        /// CSS selector
        selector: String,
        /// Text value to enter
        value: String,
        /// Press Enter after filling
        #[arg(long)]
        enter: bool,
    },
    /// Execute an authenticated fetch inside the user's Chrome tab via the World extension
    Fetch {
        /// Target URL to fetch
        url: String,
        /// HTTP method (GET, POST, PUT, PATCH, DELETE)
        #[arg(short = 'X', long, default_value = "GET")]
        method: String,
        /// Optional JSON body string
        #[arg(short = 'd', long)]
        body: Option<String>,
        /// Optional extra header as 'Name: Value' (repeatable)
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// Optional tab hostname substring to execute inside
        #[arg(long)]
        host_match: Option<String>,
        /// Timeout in milliseconds (default 15000)
        #[arg(long, default_value_t = 15000)]
        timeout_ms: u64,
    },
    /// List Browser API Captures recorded automatically by the World Chrome extension
    Captures {
        /// Maximum number of captures to show
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Print full endpoints JSON for a specific capture ID or host
        #[arg(long)]
        id: Option<String>,
        /// Filter captures by hostname substring
        #[arg(long)]
        host: Option<String>,
    },
}

pub(crate) async fn handle_web(
    cmd: WebCmd,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    match cmd {
        WebCmd::Captures { limit, id, host } => {
            crate::cli_v05::handle_captures(limit, id, host, json_mode)
        }
        WebCmd::Fetch { url, method, body, headers, host_match, timeout_ms } => {
            crate::cli_v05::handle_browser_fetch(
                url, method, body, headers, host_match, timeout_ms, server_arg, timeout, autostart, json_mode,
            )
            .await
        }
        WebCmd::Dom { query, limit, text } => {
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let payload = serde_json::json!({
                "query": query,
                "limit": limit,
                "text": text,
            });
            let v = c.raw_json(Method::POST, "/web/dom", Some(&payload)).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            if let Some(url) = v.get("page_url").and_then(|x| x.as_str()) {
                ui::kv("url", url);
            }
            if let Some(title) = v.get("page_title").and_then(|x| x.as_str()) {
                ui::kv("title", title);
            }
            let controls = v.get("controls").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            ui::kv("controls", &controls.len().to_string());
            for ctrl in controls.iter().take(limit) {
                let id = ctrl.get("id").and_then(|x| x.as_str()).unwrap_or("-");
                let role = ctrl.get("role").and_then(|x| x.as_str()).unwrap_or("-");
                let name = ctrl.get("name").and_then(|x| x.as_str()).unwrap_or("");
                println!("  {}  {}  {}", ui::bold_cyan(id), ui::dim(role), name);
            }
            if let Some(txt) = v.get("page_text").and_then(|x| x.as_str()) {
                if !txt.is_empty() {
                    println!("\n{txt}");
                }
            }
            Ok(())
        }
        WebCmd::Eval { expr } => {
            if expr.trim().is_empty() {
                bail!("expr must not be empty");
            }
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let v = c
                .raw_json(Method::POST, "/web/eval", Some(&serde_json::json!({ "expr": expr })))
                .await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        WebCmd::Click { selector } => {
            if selector.trim().is_empty() {
                bail!("selector must not be empty");
            }
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let v = c
                .raw_json(Method::POST, "/web/click", Some(&serde_json::json!({ "selector": selector })))
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("clicked {selector}"));
            }
            Ok(())
        }
        WebCmd::Fill { selector, value, enter } => {
            if selector.trim().is_empty() {
                bail!("selector must not be empty");
            }
            let c = Client::resolve(server_arg, timeout, autostart).await?;
            let v = c
                .raw_json(
                    Method::POST,
                    "/web/fill",
                    Some(&serde_json::json!({ "selector": selector, "value": value, "enter": enter })),
                )
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                ui::ok_line(&format!("filled {selector}"));
            }
            Ok(())
        }
    }
}
