//! Shell execution, file transfer, and browser-fetch job queue routes.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bytes::Bytes;
use hyper::{Method, Response, StatusCode};

use super::{RespBody, ServerState, err_resp, json_resp};
use crate::types::{
    ExecRequest, ExecResponse, FileReadRequest, FileReadResponse, FileWriteRequest,
    FileWriteResponse, MAX_TRANSFER_BYTES,
};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct BrowserFetchJob {
    pub(super) id: String,
    pub(super) url: String,
    pub(super) method: String,
    #[serde(default)]
    pub(super) headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) host_match: Option<String>,
}

pub(super) struct BrowserFetchHub {
    queue: tokio::sync::Mutex<VecDeque<BrowserFetchJob>>,
    waiters: tokio::sync::Mutex<HashMap<String, tokio::sync::oneshot::Sender<serde_json::Value>>>,
    notify: tokio::sync::Notify,
}

impl BrowserFetchHub {
    pub(super) fn new() -> Self {
        Self {
            queue: tokio::sync::Mutex::new(VecDeque::new()),
            waiters: tokio::sync::Mutex::new(HashMap::new()),
            notify: tokio::sync::Notify::new(),
        }
    }

    pub(super) async fn enqueue(
        &self,
        job: BrowserFetchJob,
    ) -> tokio::sync::oneshot::Receiver<serde_json::Value> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut w = self.waiters.lock().await;
            w.insert(job.id.clone(), tx);
        }
        {
            let mut q = self.queue.lock().await;
            q.push_back(job);
        }
        self.notify.notify_waiters();
        rx
    }

    pub(super) async fn next_job(&self, timeout: Duration) -> Option<BrowserFetchJob> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let mut q = self.queue.lock().await;
                if let Some(job) = q.pop_front() {
                    return Some(job);
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return None;
            }
            let rem = deadline - now;
            let _ = tokio::time::timeout(rem, self.notify.notified()).await;
        }
    }

    pub(super) async fn complete(&self, id: &str, result: serde_json::Value) -> bool {
        let tx = {
            let mut w = self.waiters.lock().await;
            w.remove(id)
        };
        if let Some(tx) = tx {
            let _ = tx.send(result);
            true
        } else {
            false
        }
    }

    pub(super) async fn cancel(&self, id: &str) {
        let mut w = self.waiters.lock().await;
        w.remove(id);
    }
}

pub(super) fn expand_tilde(path: &str) -> PathBuf {
    let trimmed = path.trim();
    if trimmed == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

pub(super) async fn execute_shell(
    req: ExecRequest,
    display: Option<&str>,
    egress_proxy_port: Option<u16>,
) -> Result<ExecResponse> {
    use tokio::io::AsyncWriteExt;
    use tokio::process::Command;

    let t0 = Instant::now();
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| std::path::Path::new(s).is_file())
        .unwrap_or_else(|| "/bin/sh".to_string());

    let mut cmd = Command::new(&shell);
    // Use -c (and login-friendly PATH augmentation) so brew/local tools work out of the box on macOS & Linux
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
    if let Some(proxy_port) = egress_proxy_port {
        let proxy_url = format!("http://127.0.0.1:{proxy_port}");
        cmd.env("HTTP_PROXY", &proxy_url)
            .env("HTTPS_PROXY", &proxy_url)
            .env("http_proxy", &proxy_url)
            .env("https_proxy", &proxy_url)
            .env("ALL_PROXY", &proxy_url)
            .env("NO_PROXY", "");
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

    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn shell {shell}"))?;
    if let Some(input) = req.stdin {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }
    }

    let timeout = Duration::from_millis(req.timeout_ms.clamp(250, 300_000));
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => {
            let code = out.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            #[cfg(unix)]
            if out.status.code().is_none() {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = out.status.signal() {
                    if !stderr.is_empty() && !stderr.ends_with('\n') {
                        stderr.push('\n');
                    }
                    stderr.push_str(&format!("terminated by signal {sig}"));
                }
            }
            Ok(ExecResponse {
                ok: out.status.success(),
                exit_code: code,
                stdout,
                stderr,
                timed_out: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
            })
        }
        Ok(Err(e)) => Err(e).context("shell process wait failed"),
        Err(_) => Ok(ExecResponse {
            ok: false,
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("command timed out after {}ms", timeout.as_millis()),
            timed_out: true,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        }),
    }
}

pub(super) fn read_file_b64(path: &str) -> Result<FileReadResponse> {
    let p = expand_tilde(path);
    let meta = std::fs::metadata(&p).with_context(|| format!("cannot stat {}", p.display()))?;
    ensure!(meta.is_file(), "{} is not a regular file", p.display());
    ensure!(
        meta.len() as usize <= MAX_TRANSFER_BYTES,
        "file {} exceeds {} MiB transfer limit",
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
        "payload exceeds {} MiB transfer limit",
        MAX_TRANSFER_BYTES / (1024 * 1024)
    );
    if req.mkdirs {
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create dir {}", parent.display()))?;
            }
        }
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
            let proxy_port = target_display.and_then(|did| {
                state.displays.touch_activity(did, Some("sh"));
                state.displays.egress_proxy_port_for(did)
            });
            let resp = execute_shell(req, exec_display_override.as_deref(), proxy_port).await?;
            Ok(Some(json_resp(StatusCode::OK, &resp)))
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
