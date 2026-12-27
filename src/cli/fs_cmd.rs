//! Unified streaming file transfer and read/write commands (world fs).
//! Uses raw binary HTTP streaming (GET/PUT /fs/raw) — zero base64 overhead, arbitrary file sizes, O(64 KiB) RAM.

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use bytes::Bytes;
use clap::Subcommand;

use crate::client::Client;
use crate::ui;

#[derive(Subcommand)]
pub(crate) enum FsCmd {
    /// Read a file directly from the target machine to stdout
    Read {
        /// Source path on the target machine (supports ~/...)
        remote: String,
    },
    /// Write text (from --content or stdin) directly to a file on the target machine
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
    /// Copy a local file to the target machine (streaming binary transfer, any size)
    Push {
        /// Local source file path
        local: PathBuf,
        /// Destination path on the target machine (supports ~/...)
        remote: String,
    },
    /// Copy a file from the target machine to this machine (streaming binary transfer, any size)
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
            if json_mode {
                let mut buf = Vec::new();
                let (path, size) = c.fs_pull_stream(&remote, &mut buf).await?;
                let text = String::from_utf8_lossy(&buf).into_owned();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "path": path,
                        "bytes": size,
                        "content": text,
                    }))?
                );
            } else {
                let mut stdout = tokio::io::stdout();
                let _ = c.fs_pull_stream(&remote, &mut stdout).await?;
            }
            Ok(())
        }
        FsCmd::Write { remote, content, mode } => {
            let bytes = match content {
                Some(s) => Bytes::from(s.into_bytes()),
                None => {
                    let mut buf = Vec::new();
                    std::io::stdin().read_to_end(&mut buf)?;
                    Bytes::from(buf)
                }
            };
            let mode_u32 = mode
                .as_deref()
                .map(|m| u32::from_str_radix(m.trim_start_matches("0o"), 8))
                .transpose()
                .context("invalid octal --mode")?;
            let resp = c.fs_put_bytes(&remote, bytes, mode_u32).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!("wrote {} bytes -> {}", resp.size, resp.path));
            }
            Ok(())
        }
        FsCmd::Push { local, remote } => {
            let resp = c.fs_push_file(&local, &remote, None).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::ok_line(&format!(
                    "pushed {} ({} bytes) -> {}",
                    local.display(),
                    resp.size,
                    resp.path
                ));
            }
            Ok(())
        }
        FsCmd::Pull { remote, local } => {
            let dest = local.unwrap_or_else(|| {
                PathBuf::from(
                    std::path::Path::new(&remote)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("pulled-file"),
                )
            });
            let mut file = tokio::fs::File::create(&dest)
                .await
                .with_context(|| format!("failed to create {}", dest.display()))?;
            let (resolved, bytes) = match c.fs_pull_stream(&remote, &mut file).await {
                Ok(r) => r,
                Err(e) => {
                    drop(file);
                    let _ = tokio::fs::remove_file(&dest).await;
                    return Err(e);
                }
            };
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "remote": resolved,
                        "local": dest.display().to_string(),
                        "bytes": bytes,
                    }))?
                );
            } else {
                ui::ok_line(&format!(
                    "pulled {} ({} bytes) -> {}",
                    resolved,
                    bytes,
                    dest.display()
                ));
            }
            Ok(())
        }
    }
}
