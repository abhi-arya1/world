//! Single action verb (world do) for agents.
//!
//! Accepts one or more DSL steps ("click @e12", "fill @e3 'hello'", "wait text 'Done' 5s",
//! "press Return", etc.) and optionally returns fresh post-action observability via
//! --then ax | diff | see | both | none.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};

use crate::cli_parse::{default_run_req, parse_coord_space_flag, parse_step_dsl, print_run_outcome};
use crate::client::Client;
use crate::types::{AxMode, Step};

pub struct DoArgs {
    pub steps: Vec<String>,
    pub then: String,
    pub coord_space: String,
    pub dry_run: bool,
    pub max_width: u32,
    pub ax_limit: Option<usize>,
    pub out: Option<PathBuf>,
}

pub async fn handle_do(
    args: DoArgs,
    server_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    if args.steps.is_empty() {
        bail!("provide at least one step, e.g. world do 'click @e12' or world do 'type hello' 'key return'");
    }

    let mut parsed: Vec<Step> = Vec::with_capacity(args.steps.len());
    for raw in &args.steps {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let step = if trimmed.starts_with('{') {
            serde_json::from_str::<Step>(trimmed)?
        } else {
            parse_step_dsl(trimmed)?
        };
        parsed.push(step);
    }
    if parsed.is_empty() {
        bail!("no valid steps provided");
    }

    let (see, ax_mode) = parse_then_mode(&args.then)?;

    if args.dry_run {
        let preview = serde_json::json!({
            "ok": true,
            "dry_run": true,
            "steps": parsed,
            "then": args.then,
        });
        println!("{}", serde_json::to_string_pretty(&preview)?);
        return Ok(());
    }

    let (coord_space, coord_width, coord_height) = parse_coord_space_flag(&args.coord_space)?;
    let mut req = default_run_req(parsed, 350, see, args.out.as_ref());
    req.coord_space = coord_space;
    req.coord_width = coord_width;
    req.coord_height = coord_height;
    req.max_width = args.max_width;
    req.ax = ax_mode;
    req.ax_limit = args.ax_limit.or(Some(80));

    let c = Client::resolve(server_arg, timeout, autostart).await?;
    let resp = c.run(&req).await?;
    print_run_outcome(&resp, args.out, json_mode)?;
    if !resp.ok {
        bail!("{}", resp.error.unwrap_or_else(|| "step failed".into()));
    }
    Ok(())
}

/// Parse the `--then` post-action observability mode.
///
/// `ax` / `diff` skip JPEG capture (`see = false`) so text-first agent loops stay fast
/// and zero-image. Only `see` / `screenshot` / `both` / `see+ax` request a screenshot.
pub(crate) fn parse_then_mode(raw: &str) -> Result<(bool, AxMode)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "none" | "" => Ok((false, AxMode::None)),
        "ax" | "full" => Ok((false, AxMode::Full)),
        "diff" | "ax-diff" => Ok((false, AxMode::Diff)),
        "see" | "screenshot" => Ok((true, AxMode::None)),
        "both" | "see+ax" => Ok((true, AxMode::Full)),
        other => bail!(
            "invalid --then value '{other}' (expected: ax, diff, see, both, or none)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn then_ax_and_diff_skip_jpeg_capture() {
        assert_eq!(parse_then_mode("ax").unwrap(), (false, AxMode::Full));
        assert_eq!(parse_then_mode("full").unwrap(), (false, AxMode::Full));
        assert_eq!(parse_then_mode("diff").unwrap(), (false, AxMode::Diff));
        assert_eq!(parse_then_mode("ax-diff").unwrap(), (false, AxMode::Diff));
        assert_eq!(parse_then_mode("none").unwrap(), (false, AxMode::None));
        assert_eq!(parse_then_mode("").unwrap(), (false, AxMode::None));
        assert_eq!(parse_then_mode("see").unwrap(), (true, AxMode::None));
        assert_eq!(parse_then_mode("screenshot").unwrap(), (true, AxMode::None));
        assert_eq!(parse_then_mode("both").unwrap(), (true, AxMode::Full));
        assert_eq!(parse_then_mode("see+ax").unwrap(), (true, AxMode::Full));
        assert!(parse_then_mode("bogus").is_err());
    }
}
