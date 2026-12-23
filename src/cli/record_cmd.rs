//! CLI handlers for display trajectory recording (`world display record start|stop|status`).

use anyhow::{Result, bail};
use clap::Subcommand;
use hyper::Method;

use crate::client::Client;
use crate::display_record::RecordingInfo;
use crate::ui;

#[derive(Subcommand, Debug, Clone)]
pub enum RecordCommand {
    /// Start recording frames and trace.jsonl on a virtual display
    Start {
        /// Target display ID (e.g. disp-a1b2c3)
        id: String,
        /// Optional output MP4 path (defaults to ~/.world/recordings/<id>/recording.mp4)
        #[arg(long)]
        out: Option<String>,
        /// Target capture framerate (clamped to 1..=15)
        #[arg(long, default_value_t = 6)]
        fps: u32,
        /// Record cursor trail metadata in trace.jsonl
        #[arg(long, default_value_t = true)]
        cursor_trails: bool,
    },
    /// Stop an active recording and mux an MP4 if ffmpeg is installed
    Stop {
        /// Target display ID
        id: String,
    },
    /// Show current or latest recording status for a virtual display
    Status {
        /// Target display ID
        id: String,
    },
}

pub async fn handle_record(
    client: &Client,
    cmd: RecordCommand,
    json_out: bool,
) -> Result<()> {
    match cmd {
        RecordCommand::Start { id, out, fps, cursor_trails } => {
            let clean_id = validate_display_id(&id)?;
            let path = format!("/displays/{clean_id}/record/start");
            let body = serde_json::json!({
                "out": out,
                "fps": fps,
                "cursor_trails": cursor_trails,
            });
            let v = client.raw_json(Method::POST, &path, Some(&body)).await?;
            render_recording_response("started", &v, json_out)
        }
        RecordCommand::Stop { id } => {
            let clean_id = validate_display_id(&id)?;
            let path = format!("/displays/{clean_id}/record/stop");
            let v = client.raw_json(Method::POST, &path, None).await?;
            render_recording_response("stopped", &v, json_out)
        }
        RecordCommand::Status { id } => {
            let clean_id = validate_display_id(&id)?;
            let path = format!("/displays/{clean_id}/record");
            let v = client.raw_json(Method::GET, &path, None).await?;
            render_recording_response("status", &v, json_out)
        }
    }
}

fn validate_display_id(id: &str) -> Result<&str> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains("..") {
        bail!("invalid display id {:?}", id);
    }
    Ok(trimmed)
}

fn render_recording_response(
    verb: &str,
    v: &serde_json::Value,
    json_out: bool,
) -> Result<()> {
    if json_out {
        println!("{}", serde_json::to_string_pretty(v)?);
        return Ok(());
    }

    let rec_val = v.get("recording").unwrap_or(v);
    if rec_val.is_null() {
        println!("{} no recording found", ui::dim("·"));
        return Ok(());
    }

    let info: RecordingInfo = match serde_json::from_value(rec_val.clone()) {
        Ok(parsed) => parsed,
        Err(_) => {
            println!("{}", serde_json::to_string_pretty(v)?);
            return Ok(());
        }
    };

    let badge = if info.status == "recording" {
        ui::dot_ok("recording")
    } else {
        ui::dot_off(&info.status)
    };
    ui::ok_line(&format!(
        "record {verb} {} · {} · {} ({} fps, {} frames)",
        ui::bold(&info.display_id),
        badge,
        ui::dim(&info.id),
        info.fps,
        info.frames_captured
    ));
    ui::kv("out_dir", &info.out_dir);
    ui::kv("trace", &info.trace_path);
    if let Some(ref mp4) = info.mp4_path {
        ui::kv("mp4", mp4);
    }
    if let Some(ref note) = info.note {
        println!("  {} {note}", ui::yellow("note:"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_display_id_rejects_traversal_and_empty() {
        assert!(validate_display_id("").is_err());
        assert!(validate_display_id("   ").is_err());
        assert!(validate_display_id("../etc").is_err());
        assert!(validate_display_id("disp/1").is_err());
        assert_eq!(validate_display_id("disp-a1b2c3").unwrap(), "disp-a1b2c3");
    }
}
