//! Unified streaming file & directory transfer commands (`world fs` and `world cp`).
//! Uses raw binary HTTP streaming (`GET/PUT /fs/raw`) for files and streaming TAR (`GET/PUT /fs/tar`)
//! for directories — zero base64 overhead, arbitrary sizes, O(64 KiB) RAM.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use clap::Subcommand;

use crate::client::Client;
use crate::ui;

#[derive(Subcommand)]
pub(crate) enum FsCmd {
    /// Read a file from the target machine to stdout
    Read {
        /// Source path on the target machine (supports ~/...)
        remote: String,
    },
    /// Write text (from --content or stdin) to a file on the target machine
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
    /// Copy a local file or directory (-r) to the target machine
    Push {
        /// Local source file or directory
        local: PathBuf,
        /// Destination path on the target machine (supports ~/...)
        remote: String,
        /// Recursively copy a directory (streaming tar)
        #[arg(short = 'r', long = "recursive")]
        recursive: bool,
    },
    /// Copy a file or directory (-r) from the target machine to this machine
    Pull {
        /// Source path on the target machine (supports ~/...)
        remote: String,
        /// Local destination path (defaults to basename in current directory)
        local: Option<PathBuf>,
        /// Recursively copy a directory (streaming tar)
        #[arg(short = 'r', long = "recursive")]
        recursive: bool,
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
        FsCmd::Push { local, remote, recursive } => {
            push_path(&c, &local, &remote, recursive, json_mode).await
        }
        FsCmd::Pull { remote, local, recursive } => {
            pull_path(&c, &remote, local, recursive, json_mode).await
        }
    }
}

pub(crate) struct CpArgs {
    pub(crate) src: String,
    pub(crate) dst: String,
    pub(crate) recursive: bool,
}

/// `world cp [-r] <SRC> <DST>`: scp-style copy between local and remote machines.
/// Prefix a path with `:` (uses `-S` / default host) or `<host>:` (e.g. `mac:~/build.ipa`).
pub(crate) async fn handle_cp(
    args: CpArgs,
    server_arg: Option<&str>,
    display_arg: Option<&str>,
    timeout: Duration,
    autostart: bool,
    json_mode: bool,
) -> Result<()> {
    let CpArgs { src, dst, recursive } = args;
    let src_spec = parse_cp_spec(&src);
    let dst_spec = parse_cp_spec(&dst);

    match (src_spec, dst_spec) {
        (CpSpec::Local(local), CpSpec::Remote { host, path }) => {
            let eff_server = host.as_deref().or(server_arg);
            let c = Client::resolve(eff_server, display_arg, timeout, autostart).await?;
            push_path(&c, &local, &path, recursive, json_mode).await
        }
        (CpSpec::Remote { host, path }, CpSpec::Local(local)) => {
            let eff_server = host.as_deref().or(server_arg);
            let c = Client::resolve(eff_server, display_arg, timeout, autostart).await?;
            pull_path(&c, &path, Some(local), recursive, json_mode).await
        }
        (CpSpec::Remote { .. }, CpSpec::Remote { .. }) => {
            bail!(
                "cannot copy between two remote hosts directly; pull to a local path then push"
            );
        }
        (CpSpec::Local(_), CpSpec::Local(_)) => {
            bail!(
                "expected one remote path prefixed with ':' or '<host>:' (e.g. world cp ./app mac:~/app or world -S mac cp :~/out.log .)"
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CpSpec {
    Local(PathBuf),
    Remote { host: Option<String>, path: String },
}

fn parse_cp_spec(raw: &str) -> CpSpec {
    if let Some(rest) = raw.strip_prefix(':') {
        return CpSpec::Remote { host: None, path: rest.to_string() };
    }
    if let Some((prefix, rest)) = raw.split_once(':')
        && !prefix.is_empty()
        && !prefix.contains('/')
        && !prefix.contains('\\')
        && !prefix.starts_with('.')
        && !rest.is_empty()
    {
        return CpSpec::Remote {
            host: Some(prefix.to_string()),
            path: rest.to_string(),
        };
    }
    CpSpec::Local(PathBuf::from(raw))
}

async fn push_path(
    c: &Client,
    local: &Path,
    remote: &str,
    recursive: bool,
    json_mode: bool,
) -> Result<()> {
    let meta = tokio::fs::metadata(local)
        .await
        .with_context(|| format!("cannot stat {}", local.display()))?;
    if meta.is_dir() {
        if !recursive {
            bail!("{} is a directory; pass -r to copy directories recursively", local.display());
        }
        let (path, files, bytes) = c.fs_push_dir(local, remote).await?;
        if json_mode {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "kind": "directory",
                    "local": local.display().to_string(),
                    "path": path,
                    "files": files,
                    "bytes": bytes,
                }))?
            );
        } else {
            ui::ok_line(&format!(
                "pushed dir {} ({files} files, {bytes} bytes) -> {path}",
                local.display()
            ));
        }
        return Ok(());
    }

    let resp = c.fs_push_file(local, remote, None).await?;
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

async fn pull_path(
    c: &Client,
    remote: &str,
    local: Option<PathBuf>,
    recursive: bool,
    json_mode: bool,
) -> Result<()> {
    let basename = Path::new(remote.trim_end_matches('/'))
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("pulled");

    if recursive {
        let dest = match local {
            Some(p) if p.is_dir() && p.as_os_str() == "." => PathBuf::from(basename),
            Some(p) => p,
            None => PathBuf::from(basename),
        };
        let (resolved, files, bytes) = c.fs_pull_dir(remote, &dest).await?;
        if json_mode {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "kind": "directory",
                    "remote": resolved,
                    "local": dest.display().to_string(),
                    "files": files,
                    "bytes": bytes,
                }))?
            );
        } else {
            ui::ok_line(&format!(
                "pulled dir {resolved} ({files} files, {bytes} bytes) -> {}",
                dest.display()
            ));
        }
        return Ok(());
    }

    let dest = match local {
        Some(p) if p.is_dir() => p.join(basename),
        Some(p) => p,
        None => PathBuf::from(basename),
    };
    let mut file = tokio::fs::File::create(&dest)
        .await
        .with_context(|| format!("failed to create {}", dest.display()))?;
    let (resolved, bytes) = match c.fs_pull_stream(remote, &mut file).await {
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
            "pulled {resolved} ({bytes} bytes) -> {}",
            dest.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cp_spec_parses_local_colon_and_host_prefixes() {
        assert_eq!(parse_cp_spec("./dist"), CpSpec::Local(PathBuf::from("./dist")));
        assert_eq!(parse_cp_spec("/tmp/a.txt"), CpSpec::Local(PathBuf::from("/tmp/a.txt")));
        assert_eq!(
            parse_cp_spec(":~/out.log"),
            CpSpec::Remote { host: None, path: "~/out.log".into() }
        );
        assert_eq!(
            parse_cp_spec("mac:~/src/app"),
            CpSpec::Remote { host: Some("mac".into()), path: "~/src/app".into() }
        );
    }
}
