//! Shell execution (buffered & streaming NDJSON) and file transfer (streaming raw & JSON) routes.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::{Method, Response, StatusCode};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;

use super::{RespBody, ServerState, err_resp, json_resp};
use crate::types::{
    ChannelBody, ExecRequest, ExecResponse, ExecStreamEvent, FileReadRequest, FileReadResponse,
    FileWriteRequest, FileWriteResponse, MAX_EXEC_OUTPUT_BYTES, MAX_TRANSFER_BYTES,
    STREAM_CHUNK_BYTES,
};

pub(super) fn expand_tilde(path: &str) -> PathBuf {
    let trimmed = path.trim();
    if trimmed == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(trimmed)
}

pub(super) fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(super) fn parse_query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn build_shell_command(req: &ExecRequest, display: Option<&str>) -> Command {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| Path::new(s).is_file())
        .unwrap_or_else(|| "/bin/sh".to_string());

    let mut cmd = Command::new(&shell);
    let existing_path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let extra = format!(
        "{home}/.world/bin:{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    );
    let merged_path = if existing_path.is_empty() {
        extra
    } else {
        format!("{existing_path}:{extra}")
    };
    cmd.arg("-c")
        .arg(&req.command)
        .env("PATH", merged_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(not(target_os = "linux"))]
    let _ = display;
    #[cfg(target_os = "linux")]
    {
        let resolved_display = display
            .map(str::to_string)
            .or_else(|| std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()));
        if let Some(d) = resolved_display {
            cmd.env("DISPLAY", d)
                .env_remove("WAYLAND_DISPLAY")
                .env("GDK_BACKEND", "x11")
                .env("QT_QPA_PLATFORM", "xcb")
                .env("GTK_MODULES", "gail:atk-bridge")
                .env("SAL_USE_VCLPLUGIN", "gtk3")
                .env("QT_ACCESSIBILITY", "1")
                .env("ACCESSIBILITY_ENABLED", "1");
        }
    }
    if req.stdin.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    } else {
        cmd.stdin(std::process::Stdio::null());
    }
    if let Some(ref cwd) = req.cwd {
        cmd.current_dir(expand_tilde(cwd));
    } else if !home.is_empty() {
        cmd.current_dir(&home);
    }
    cmd
}

/// Read up to `max_bytes` from an async stream, draining any remainder so the child never deadlocks on a full pipe.
async fn read_bounded<R: AsyncRead + Unpin>(mut reader: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                if out.len() < max_bytes {
                    let take = (max_bytes - out.len()).min(n);
                    out.extend_from_slice(&buf[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(_) => break,
        }
    }
    (out, truncated)
}

pub(super) async fn execute_shell(
    req: ExecRequest,
    display: Option<&str>,
) -> Result<ExecResponse> {
    let t0 = Instant::now();
    let mut cmd = build_shell_command(&req, display);
    let mut child = cmd.spawn().context("failed to spawn shell")?;

    if let Some(input) = req.stdin
        && let Some(mut stdin) = child.stdin.take()
    {
        tokio::spawn(async move {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        match stdout_pipe {
            Some(r) => read_bounded(r, MAX_EXEC_OUTPUT_BYTES).await,
            None => (Vec::new(), false),
        }
    });
    let stderr_task = tokio::spawn(async move {
        match stderr_pipe {
            Some(r) => read_bounded(r, MAX_EXEC_OUTPUT_BYTES).await,
            None => (Vec::new(), false),
        }
    });

    let timeout = Duration::from_millis(req.timeout_ms.clamp(250, 300_000));
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            let (out_bytes, stdout_truncated) = stdout_task.await.unwrap_or_default();
            let (err_bytes, stderr_truncated) = stderr_task.await.unwrap_or_default();
            let code = status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out_bytes).into_owned();
            let mut stderr = String::from_utf8_lossy(&err_bytes).into_owned();
            #[cfg(unix)]
            if status.code().is_none() {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = status.signal() {
                    if !stderr.is_empty() && !stderr.ends_with('\n') {
                        stderr.push('\n');
                    }
                    stderr.push_str(&format!("terminated by signal {sig}"));
                }
            }
            Ok(ExecResponse {
                ok: status.success(),
                exit_code: code,
                stdout,
                stderr,
                timed_out: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                stdout_truncated,
                stderr_truncated,
            })
        }
        Ok(Err(e)) => {
            stdout_task.abort();
            stderr_task.abort();
            Err(e).context("shell process wait failed")
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let (out_bytes, stdout_truncated) = stdout_task.await.unwrap_or_default();
            let (err_bytes, stderr_truncated) = stderr_task.await.unwrap_or_default();
            let stdout = String::from_utf8_lossy(&out_bytes).into_owned();
            let mut stderr = String::from_utf8_lossy(&err_bytes).into_owned();
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str(&format!("command timed out after {}ms", timeout.as_millis()));
            Ok(ExecResponse {
                ok: false,
                exit_code: -1,
                stdout,
                stderr,
                timed_out: true,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                stdout_truncated,
                stderr_truncated,
            })
        }
    }
}

/// Stream live stdout/stderr chunks as newline-delimited JSON (`application/x-ndjson`) via `POST /exec/stream`.
pub(super) async fn execute_shell_stream(
    req: ExecRequest,
    display: Option<&str>,
) -> Result<Response<RespBody>> {
    let t0 = Instant::now();
    let timeout = Duration::from_millis(req.timeout_ms.clamp(250, 300_000));
    let mut cmd = build_shell_command(&req, display);
    let mut child = cmd.spawn().context("failed to spawn shell")?;

    if let Some(input) = req.stdin
        && let Some(mut stdin) = child.stdin.take()
    {
        tokio::spawn(async move {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (tx, rx) = mpsc::channel::<Bytes>(64);

    tokio::spawn(async move {
        let tx_out = tx.clone();
        let out_task = tokio::spawn(async move {
            let Some(mut r) = stdout_pipe else { return };
            let mut buf = [0u8; 8 * 1024];
            while let Ok(n) = r.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let ev = ExecStreamEvent::Stdout {
                    data: String::from_utf8_lossy(&buf[..n]).into_owned(),
                };
                if let Ok(mut line) = serde_json::to_vec(&ev) {
                    line.push(b'\n');
                    if tx_out.send(Bytes::from(line)).await.is_err() {
                        break;
                    }
                }
            }
        });

        let tx_err = tx.clone();
        let err_task = tokio::spawn(async move {
            let Some(mut r) = stderr_pipe else { return };
            let mut buf = [0u8; 8 * 1024];
            while let Ok(n) = r.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let ev = ExecStreamEvent::Stderr {
                    data: String::from_utf8_lossy(&buf[..n]).into_owned(),
                };
                if let Ok(mut line) = serde_json::to_vec(&ev) {
                    line.push(b'\n');
                    if tx_err.send(Bytes::from(line)).await.is_err() {
                        break;
                    }
                }
            }
        });

        let (ok, exit_code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(Ok(status)) => (status.success(), status.code().unwrap_or(-1), false),
            Ok(Err(_)) => (false, -1, false),
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let ev = ExecStreamEvent::Stderr {
                    data: format!("command timed out after {}ms\n", timeout.as_millis()),
                };
                if let Ok(mut line) = serde_json::to_vec(&ev) {
                    line.push(b'\n');
                    let _ = tx.send(Bytes::from(line)).await;
                }
                (false, -1, true)
            }
        };

        let _ = tokio::time::timeout(Duration::from_secs(2), out_task).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), err_task).await;

        let exit_ev = ExecStreamEvent::Exit {
            ok,
            exit_code,
            timed_out,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        };
        if let Ok(mut line) = serde_json::to_vec(&exit_ev) {
            line.push(b'\n');
            let _ = tx.send(Bytes::from(line)).await;
        }
    });

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/x-ndjson")
        .header("cache-control", "no-store")
        .body(ChannelBody::boxed(rx, None))
        .unwrap())
}

/// Stream a file directly off disk as raw bytes (`GET /fs/raw?path=...`) with zero base64 overhead and O(64 KiB) RAM.
pub(super) async fn stream_fs_read(query: &str) -> Result<Response<RespBody>> {
    let raw_path = parse_query_param(query, "path")
        .filter(|s| !s.trim().is_empty())
        .context("missing ?path= query parameter")?;
    let p = expand_tilde(&raw_path);
    let meta = tokio::fs::metadata(&p)
        .await
        .with_context(|| format!("cannot stat {}", p.display()))?;
    ensure!(meta.is_file(), "{} is not a regular file", p.display());
    let total_len = meta.len();
    let mut file = tokio::fs::File::open(&p)
        .await
        .with_context(|| format!("failed to open {}", p.display()))?;

    let (tx, rx) = mpsc::channel::<Bytes>(8);
    tokio::spawn(async move {
        let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
        loop {
            match file.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(Bytes::copy_from_slice(&buf[..n])).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/octet-stream")
        .header("content-length", total_len.to_string())
        .header("x-world-path", p.display().to_string());
    if let Some(hdr) = resp.headers_mut() {
        let _ = hdr;
    }
    Ok(resp.body(ChannelBody::boxed(rx, Some(total_len))).unwrap())
}

/// Stream raw request body directly to a temp file and atomically rename into place (`PUT /fs/raw?path=...`).
pub(super) async fn stream_fs_write(
    query: &str,
    mut incoming: Incoming,
) -> Result<Response<RespBody>> {
    let raw_path = parse_query_param(query, "path")
        .filter(|s| !s.trim().is_empty())
        .context("missing ?path= query parameter")?;
    let mkdirs = parse_query_param(query, "mkdirs")
        .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "no"))
        .unwrap_or(true);
    let mode_u32 = parse_query_param(query, "mode")
        .filter(|s| !s.is_empty())
        .map(|m| u32::from_str_radix(m.trim_start_matches("0o"), 8))
        .transpose()
        .context("invalid octal mode parameter")?;

    let dest = expand_tilde(&raw_path);
    if mkdirs
        && let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("failed to create dir {}", parent.display()))?;
    }

    let parent_dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("world-upload");
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent_dir.join(format!(".{file_name}.world-tmp-{}-{nonce}", std::process::id()));

    let mut tmp_file = tokio::fs::File::create(&tmp_path)
        .await
        .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;

    let mut written: u64 = 0;
    let write_res: Result<()> = async {
        while let Some(frame_res) = incoming.frame().await {
            let frame = frame_res.context("error reading upload stream")?;
            if let Ok(data) = frame.into_data() {
                tmp_file
                    .write_all(&data)
                    .await
                    .context("failed writing upload chunk")?;
                written += data.len() as u64;
            }
        }
        tmp_file.flush().await.context("failed flushing upload")?;
        drop(tmp_file);
        #[cfg(unix)]
        if let Some(m) = mode_u32 {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(m));
        }
        tokio::fs::rename(&tmp_path, &dest)
            .await
            .with_context(|| format!("failed to move upload into {}", dest.display()))?;
        Ok(())
    }
    .await;

    if let Err(e) = write_res {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(e);
    }

    Ok(json_resp(
        StatusCode::OK,
        &FileWriteResponse {
            ok: true,
            path: dest.display().to_string(),
            size: written as usize,
        },
    ))
}

pub(super) fn read_file_b64(path: &str) -> Result<FileReadResponse> {
    let p = expand_tilde(path);
    let meta = std::fs::metadata(&p).with_context(|| format!("cannot stat {}", p.display()))?;
    ensure!(meta.is_file(), "{} is not a regular file", p.display());
    ensure!(
        meta.len() as usize <= MAX_TRANSFER_BYTES,
        "file {} exceeds {} MiB JSON transfer limit (use GET /fs/raw for arbitrary sizes)",
        p.display(),
        MAX_TRANSFER_BYTES / (1024 * 1024)
    );
    let bytes = std::fs::read(&p).with_context(|| format!("failed to read {}", p.display()))?;
    Ok(FileReadResponse {
        ok: true,
        path: p.display().to_string(),
        size: bytes.len(),
        data_b64: B64.encode(&bytes),
    })
}

pub(super) fn write_file_b64(req: &FileWriteRequest) -> Result<FileWriteResponse> {
    let p = expand_tilde(&req.path);
    let bytes = B64.decode(&req.data_b64).context("invalid base64 data")?;
    ensure!(
        bytes.len() <= MAX_TRANSFER_BYTES,
        "payload exceeds {} MiB JSON transfer limit (use PUT /fs/raw for arbitrary sizes)",
        MAX_TRANSFER_BYTES / (1024 * 1024)
    );
    if req.mkdirs
        && let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create dir {}", parent.display()))?;
    }
    std::fs::write(&p, &bytes).with_context(|| format!("failed to write {}", p.display()))?;
    #[cfg(unix)]
    if let Some(m) = req.mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(m));
    }
    Ok(FileWriteResponse {
        ok: true,
        path: p.display().to_string(),
        size: bytes.len(),
    })
}

pub(super) async fn dispatch_fs(
    state: Arc<ServerState>,
    method: Method,
    path: &str,
    body: Bytes,
    exec_display_override: Option<String>,
    target_display: Option<&str>,
) -> Result<Option<Response<RespBody>>> {
    match (method, path) {
        (Method::POST, "/exec") => {
            if !state.exec_enabled {
                return Ok(Some(err_resp(
                    StatusCode::FORBIDDEN,
                    "shell execution is disabled on this server (--no-exec)",
                )));
            }
            let req: ExecRequest = serde_json::from_slice(&body).context("invalid ExecRequest")?;
            if let Some(did) = target_display {
                state.displays.touch_activity(did, Some("sh"));
                state.recorder.record_action_event(
                    did,
                    "exec",
                    serde_json::json!({ "command": req.command }),
                );
            }
            let resp = execute_shell(req, exec_display_override.as_deref()).await?;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::POST, "/exec/stream") => {
            if !state.exec_enabled {
                return Ok(Some(err_resp(
                    StatusCode::FORBIDDEN,
                    "shell execution is disabled on this server (--no-exec)",
                )));
            }
            let req: ExecRequest = serde_json::from_slice(&body).context("invalid ExecRequest")?;
            if let Some(did) = target_display {
                state.displays.touch_activity(did, Some("sh"));
                state.recorder.record_action_event(
                    did,
                    "exec",
                    serde_json::json!({ "command": req.command }),
                );
            }
            let resp = execute_shell_stream(req, exec_display_override.as_deref()).await?;
            Ok(Some(resp))
        }
        (Method::POST, "/fs/read") => {
            if !state.exec_enabled {
                return Ok(Some(err_resp(
                    StatusCode::FORBIDDEN,
                    "file transfer is disabled on this server (--no-exec)",
                )));
            }
            let req: FileReadRequest =
                serde_json::from_slice(&body).context("invalid FileReadRequest")?;
            let resp = tokio::task::spawn_blocking(move || read_file_b64(&req.path)).await??;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        (Method::POST, "/fs/write") => {
            if !state.exec_enabled {
                return Ok(Some(err_resp(
                    StatusCode::FORBIDDEN,
                    "file transfer is disabled on this server (--no-exec)",
                )));
            }
            let req: FileWriteRequest =
                serde_json::from_slice(&body).context("invalid FileWriteRequest")?;
            let resp = tokio::task::spawn_blocking(move || write_file_b64(&req)).await??;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_handles_spaces_and_special_chars() {
        assert_eq!(percent_decode("~/My%20Docs/a%2Bb%25c.txt"), "~/My Docs/a+b%c.txt");
        assert_eq!(percent_decode("/tmp/hello+world"), "/tmp/hello world");
    }

    #[tokio::test]
    async fn read_bounded_caps_output_and_flags_truncation() {
        let payload = vec![b'x'; 256];
        let (buf, trunc) = read_bounded(std::io::Cursor::new(payload), 64).await;
        assert_eq!(buf.len(), 64);
        assert!(trunc);

        let small = vec![b'y'; 32];
        let (buf2, trunc2) = read_bounded(std::io::Cursor::new(small), 64).await;
        assert_eq!(buf2.len(), 32);
        assert!(!trunc2);
    }

    #[tokio::test]
    async fn execute_shell_captures_stdout_stderr_and_exit_code() {
        let resp = execute_shell(
            ExecRequest {
                command: "printf 'out1'; printf 'err1' >&2; exit 7".into(),
                cwd: None,
                timeout_ms: 5_000,
                stdin: None,
            },
            None,
        )
        .await
        .unwrap();
        assert!(!resp.ok);
        assert_eq!(resp.exit_code, 7);
        assert_eq!(resp.stdout, "out1");
        assert_eq!(resp.stderr, "err1");
        assert!(!resp.timed_out);
        assert!(!resp.stdout_truncated);
        assert!(!resp.stderr_truncated);
    }
}
