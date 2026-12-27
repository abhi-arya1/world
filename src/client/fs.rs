//! Streaming file and directory transfer methods on `Client` (`/fs/raw` and `/fs/tar`).

use std::path::Path;

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::Method;
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::types::{
    ChannelBody, ErrorResponse, FileReadRequest, FileReadResponse, FileWriteRequest,
    FileWriteResponse, STREAM_CHUNK_BYTES,
};

use super::{Client, percent_encode};

enum PutBodyErr {
    NotFound,
    Other(anyhow::Error),
}


impl Client {
    /// Stream a remote file directly into any async writer via `GET /fs/raw` (zero base64, O(64 KiB) RAM).
    pub async fn fs_pull_stream<W: AsyncWrite + Unpin>(
        &self,
        remote_path: &str,
        writer: &mut W,
    ) -> Result<(String, u64)> {
        let uri = format!("/fs/raw?path={}", percent_encode(remote_path));
        let resp = self
            .send_raw(
                Method::GET,
                &uri,
                "application/octet-stream",
                Full::new(Bytes::new()).boxed(),
                None,
            )
            .await?;
        let status = resp.status();
        if status == hyper::StatusCode::NOT_FOUND {
            // Backwards compatibility with older remote daemons lacking GET /fs/raw.
            let fallback: FileReadResponse = self
                .request(Method::POST, "/fs/read", Some(&FileReadRequest { path: remote_path.to_string() }))
                .await?;
            let raw = B64.decode(&fallback.data_b64).context("invalid base64 from server")?;
            writer.write_all(&raw).await?;
            writer.flush().await?;
            return Ok((fallback.path, raw.len() as u64));
        }
        if !status.is_success() {
            let bytes = resp.into_body().collect().await?.to_bytes();
            if let Ok(err) = serde_json::from_slice::<ErrorResponse>(&bytes) {
                bail!("{}", err.error);
            }
            bail!("world server returned {}: {}", status, String::from_utf8_lossy(&bytes));
        }
        let resolved_path = resp
            .headers()
            .get("x-world-path")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(remote_path)
            .to_string();
        let mut body = resp.into_body();
        let mut total = 0u64;
        while let Some(frame_res) = tokio::time::timeout(self.timeout, body.frame())
            .await
            .context("file download timed out")?
        {
            let frame = frame_res.context("error reading file stream")?;
            if let Ok(chunk) = frame.into_data() {
                writer.write_all(&chunk).await.context("failed writing downloaded chunk")?;
                total += chunk.len() as u64;
            }
        }
        writer.flush().await?;
        Ok((resolved_path, total))
    }

    /// Stream a local directory as a TAR archive to `PUT /fs/tar?path=...` (O(64 KiB) RAM, arbitrary size).
    /// Returns `(resolved_remote_path, files_count, total_bytes)`.
    pub async fn fs_push_dir(&self, local_dir: &Path, remote_dir: &str) -> Result<(String, u64, u64)> {
        let meta = std::fs::metadata(local_dir)
            .with_context(|| format!("cannot stat {}", local_dir.display()))?;
        anyhow::ensure!(meta.is_dir(), "{} is not a directory", local_dir.display());

        let (tx, rx) = mpsc::channel::<Bytes>(8);
        let src = local_dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let mut w = crate::server::tar_stream::ChannelWriter::new(tx);
            let mut builder = tar::Builder::new(&mut w);
            builder.follow_symlinks(false);
            let _ = builder.append_dir_all(".", &src);
            let _ = builder.finish();
            drop(builder);
            let _ = std::io::Write::flush(&mut w);
        });

        let target = format!("/fs/tar?path={}", percent_encode(remote_dir));
        let resp = self
            .send_raw(Method::PUT, &target, "application/x-tar", ChannelBody::boxed(rx, None), None)
            .await?;
        let status = resp.status();
        let bytes = resp.into_body().collect().await?.to_bytes();
        if status.as_u16() == 404 {
            bail!("target server does not support directory transfers (PUT /fs/tar); upgrade target to world v0.6.2+");
        }
        if !status.is_success() {
            let msg = serde_json::from_slice::<ErrorResponse>(&bytes)
                .map(|e| e.error)
                .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
            bail!("HTTP {}: {msg}", status.as_u16());
        }
        let v: serde_json::Value = serde_json::from_slice(&bytes).context("invalid /fs/tar JSON response")?;
        let path = v.get("path").and_then(|x| x.as_str()).unwrap_or(remote_dir).to_string();
        let files = v.get("files").and_then(|x| x.as_u64()).unwrap_or(0);
        let total = v.get("bytes").and_then(|x| x.as_u64()).unwrap_or(0);
        Ok((path, files, total))
    }

    /// Stream a remote directory as a TAR archive from `GET /fs/tar?path=...` and safely unpack into `local_dir`.
    /// Returns `(resolved_remote_path, files_count, total_bytes)`.
    pub async fn fs_pull_dir(&self, remote_dir: &str, local_dir: &Path) -> Result<(String, u64, u64)> {
        let target = format!("/fs/tar?path={}", percent_encode(remote_dir));
        let resp = self
            .send_raw(
                Method::GET,
                &target,
                "application/octet-stream",
                Full::new(Bytes::new()).map_err(|never| match never {}).boxed(),
                None,
            )
            .await?;
        let status = resp.status();
        if status.as_u16() == 404 {
            bail!("target server does not support directory transfers (GET /fs/tar); upgrade target to world v0.6.2+");
        }
        if !status.is_success() {
            let bytes = resp.into_body().collect().await?.to_bytes();
            let msg = serde_json::from_slice::<ErrorResponse>(&bytes)
                .map(|e| e.error)
                .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
            bail!("HTTP {}: {msg}", status.as_u16());
        }
        let resolved_path = resp
            .headers()
            .get("x-world-path")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(remote_dir)
            .to_string();

        let (tx, rx) = mpsc::channel::<Bytes>(8);
        let dest = local_dir.to_path_buf();
        let unpack_task = tokio::task::spawn_blocking(move || {
            let reader = crate::server::tar_stream::ChannelReader::new(rx);
            crate::server::tar_stream::unpack_tar_safe(reader, &dest)
        });

        let mut body = resp.into_body();
        let mut read_err: Option<anyhow::Error> = None;
        while let Some(frame_res) = body.frame().await {
            match frame_res {
                Ok(frame) => {
                    if let Ok(data) = frame.into_data()
                        && tx.send(data).await.is_err()
                    {
                        break;
                    }
                }
                Err(e) => {
                    read_err = Some(anyhow::anyhow!("error reading tar download stream: {e}"));
                    break;
                }
            }
        }
        drop(tx);

        let unpack_res = unpack_task.await.context("tar unpack task panicked")?;
        if let Some(e) = read_err {
            return Err(e);
        }
        let (files, bytes) = unpack_res?;
        Ok((resolved_path, files, bytes))
    }

    /// Stream a local file directly to the remote host via `PUT /fs/raw` (zero base64, O(64 KiB) RAM).
    pub async fn fs_push_file(
        &self,
        local: &Path,
        remote_path: &str,
        mode: Option<u32>,
    ) -> Result<FileWriteResponse> {
        let meta = tokio::fs::metadata(local)
            .await
            .with_context(|| format!("failed to stat {}", local.display()))?;
        let len = meta.len();
        let mut file = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("failed to open {}", local.display()))?;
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
        let body = ChannelBody::boxed(rx, Some(len));
        match self.fs_put_body(remote_path, mode, body, Some(len)).await {
            Ok(r) => Ok(r),
            Err(PutBodyErr::NotFound) => {
                let raw = tokio::fs::read(local).await?;
                self.request(
                    Method::POST,
                    "/fs/write",
                    Some(&FileWriteRequest {
                        path: remote_path.to_string(),
                        data_b64: B64.encode(&raw),
                        mkdirs: true,
                        mode,
                    }),
                )
                .await
            }
            Err(PutBodyErr::Other(e)) => Err(e),
        }
    }

    /// Stream raw bytes to a remote file via `PUT /fs/raw` (zero base64 overhead).
    pub async fn fs_put_bytes(
        &self,
        remote_path: &str,
        bytes: Bytes,
        mode: Option<u32>,
    ) -> Result<FileWriteResponse> {
        let len = bytes.len() as u64;
        match self
            .fs_put_body(remote_path, mode, Full::new(bytes.clone()).boxed(), Some(len))
            .await
        {
            Ok(r) => Ok(r),
            Err(PutBodyErr::NotFound) => {
                self.request(
                    Method::POST,
                    "/fs/write",
                    Some(&FileWriteRequest {
                        path: remote_path.to_string(),
                        data_b64: B64.encode(&bytes),
                        mkdirs: true,
                        mode,
                    }),
                )
                .await
            }
            Err(PutBodyErr::Other(e)) => Err(e),
        }
    }

    async fn fs_put_body(
        &self,
        remote_path: &str,
        mode: Option<u32>,
        body: BoxBody<Bytes, std::convert::Infallible>,
        content_length: Option<u64>,
    ) -> std::result::Result<FileWriteResponse, PutBodyErr> {
        let mut uri = format!("/fs/raw?path={}&mkdirs=true", percent_encode(remote_path));
        if let Some(m) = mode {
            uri.push_str(&format!("&mode={m:o}"));
        }
        let resp = self
            .send_raw(Method::PUT, &uri, "application/octet-stream", body, content_length)
            .await
            .map_err(PutBodyErr::Other)?;
        let status = resp.status();
        let bytes = tokio::time::timeout(self.timeout, resp.into_body().collect())
            .await
            .context("file upload response timed out")
            .map_err(PutBodyErr::Other)?
            .map_err(|e| PutBodyErr::Other(e.into()))?
            .to_bytes();
        if status == hyper::StatusCode::NOT_FOUND {
            return Err(PutBodyErr::NotFound);
        }
        if !status.is_success() {
            if let Ok(err) = serde_json::from_slice::<ErrorResponse>(&bytes) {
                return Err(PutBodyErr::Other(anyhow::anyhow!("{}", err.error)));
            }
            return Err(PutBodyErr::Other(anyhow::anyhow!(
                "world server returned {}: {}",
                status,
                String::from_utf8_lossy(&bytes)
            )));
        }
        serde_json::from_slice(&bytes)
            .context("invalid FileWriteResponse JSON")
            .map_err(PutBodyErr::Other)
    }

}
