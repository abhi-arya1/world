//! Unified file transfer and read/write commands (world fs).

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use clap::Subcommand;

use crate::client::Client;
use crate::types::{FileReadRequest, FileWriteRequest};
use crate::ui;

#[derive(Subcommand)]
pub(crate) enum FsCmd {
    /// Read a UTF-8 text file directly from the target machine to stdout
    Read {
        /// Source path on the target machine (supports ~/...)
        remote: String,
    },
    /// Write UTF-8 text (from --content or stdin) directly to a file on the target machine
    Write {
        /// Destination path on the target machine (supports ~/...)
        remote: String,
        /// Text content to write (reads stdin if omitted)
        #[arg(long)]
        content: Option<String>,
        /// Optional octal file mode (e.g. 755)
        #[arg(long)]
        mode: Option<String>,
    },
    /// Copy a local file to the target machine
    Push {
        /// Local source file path
        local: PathBuf,
        /// Destination path on the target machine (supports ~/...)
        remote: String,
    },
    /// Copy a file from the target machine to this machine
    Pull {
        /// Source path on the target machine (supports ~/...)
        remote: String,
        /// Local destination file path (defaults to basename in cwd)
        local: Option<PathBuf>,
    },
}

pub(crate) async fn handle_fs(
    cmd: FsCmd,
    server_arg: Option<&str>,
    display_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let c = Client::resolve(server_arg, display_arg, timeout, autostart).await?;
    match cmd {
        FsCmd::Read { remote } => {
            let resp = c.fs_read(&FileReadRequest { path: remote }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            if json_mode {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "path": resp.path,
                        "bytes": resp.size,
                        "content": text,
                    }))?
                );
            } else {
                use std::io::Write;
                std::io::stdout().write_all(&bytes)?;
            }
            Ok(())
        }
        FsCmd::Write { remote, content, mode } => {
            let text = match content {
                Some(s) => s,
                None => {
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf)?;
                    buf
                }
            };
            let mode_u32 = mode
                .as_deref()
                .map(|m| u32::from_str_radix(m.trim_start_matches("0o"), 8))
                .transpose()
                .context("invalid octal --mode")?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path: remote,
                    data_b64: B64.encode(text.as_bytes()),
                    mkdirs: true,
                    mode: mode_u32,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!("wrote {} bytes -> {}", resp.size, resp.path));
            }
            Ok(())
        }
        FsCmd::Push { local, remote } => {
            let bytes = std::fs::read(&local)
                .with_context(|| format!("failed to read {}", local.display()))?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path: remote,
                    data_b64: B64.encode(&bytes),
                    mkdirs: true,
                    mode: None,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!("pushed {} ({} bytes) -> {}", local.display(), resp.size, resp.path));
            }
            Ok(())
        }
        FsCmd::Pull { remote, local } => {
            let resp = c.fs_read(&FileReadRequest { path: remote.clone() }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let dest = local.unwrap_or_else(|| {
                PathBuf::from(
                    std::path::Path::new(&remote)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("pulled-file"),
                )
            });
            std::fs::write(&dest, &bytes)
                .with_context(|| format!("failed to write {}", dest.display()))?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "remote": resp.path,
                        "local": dest.display().to_string(),
                        "bytes": resp.size,
                    }))?
                );
            } else {
                ui::ok_line(&format!("pulled {} ({} bytes) -> {}", resp.path, resp.size, dest.display()));
            }
            Ok(())
        }
    }
}
