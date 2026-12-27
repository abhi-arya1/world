//! Streaming TAR directory transfer (`GET/PUT /fs/tar`) with strict path-traversal rejection.
//! Uses O(64 KiB) bounded channels — arbitrary directory sizes without buffering the archive in RAM.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::{Response, StatusCode};
use tokio::sync::mpsc;

use crate::types::{ChannelBody, STREAM_CHUNK_BYTES};

use super::fs_routes::{expand_tilde, parse_query_param};
use super::{RespBody, json_resp};

/// Synchronous `std::io::Write` adapter that forwards chunks into a bounded Tokio mpsc channel.
pub(crate) struct ChannelWriter {
    tx: mpsc::Sender<Bytes>,
    buf: Vec<u8>,
}

impl ChannelWriter {
    pub(crate) fn new(tx: mpsc::Sender<Bytes>) -> Self {
        Self { tx, buf: Vec::with_capacity(STREAM_CHUNK_BYTES) }
    }

    fn flush_buf(&mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            let chunk = Bytes::copy_from_slice(&self.buf);
            self.buf.clear();
            self.tx
                .blocking_send(chunk)
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "receiver closed"))?;
        }
        Ok(())
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        while self.buf.len() >= STREAM_CHUNK_BYTES {
            let chunk = Bytes::copy_from_slice(&self.buf[..STREAM_CHUNK_BYTES]);
            self.buf.drain(..STREAM_CHUNK_BYTES);
            self.tx
                .blocking_send(chunk)
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "receiver closed"))?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flush_buf()
    }
}

impl Drop for ChannelWriter {
    fn drop(&mut self) {
        let _ = self.flush_buf();
    }
}

/// Synchronous `std::io::Read` adapter backed by a bounded Tokio mpsc channel.
pub(crate) struct ChannelReader {
    rx: mpsc::Receiver<Bytes>,
    cur: Bytes,
}

impl ChannelReader {
    pub(crate) fn new(rx: mpsc::Receiver<Bytes>) -> Self {
        Self { rx, cur: Bytes::new() }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.cur.is_empty() {
            match self.rx.blocking_recv() {
                Some(b) => self.cur = b,
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.cur.len());
        out[..n].copy_from_slice(&self.cur[..n]);
        let _ = self.cur.split_to(n);
        Ok(n)
    }
}

/// Validate a tar entry path is strictly relative and contains no `..`, root, or prefix components.
pub(crate) fn sanitize_tar_rel_path(raw: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in raw.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("unsafe path in tar archive: {}", raw.display());
            }
        }
    }
    Ok(clean)
}

/// Safely unpack a tar stream into `dest` rejecting path traversal, absolute symlinks, and special devices.
/// Returns `(files_count, total_bytes)`.
pub(crate) fn unpack_tar_safe<R: Read>(reader: R, dest: &Path) -> Result<(u64, u64)> {
    std::fs::create_dir_all(dest)
        .with_context(|| format!("failed to create destination dir {}", dest.display()))?;
    let mut archive = tar::Archive::new(reader);
    archive.set_preserve_permissions(true);
    archive.set_preserve_mtime(true);

    let mut files: u64 = 0;
    let mut total_bytes: u64 = 0;

    for entry_res in archive.entries().context("invalid tar archive stream")? {
        let mut entry = entry_res.context("corrupt tar entry")?;
        let raw_path = entry.path().context("invalid tar entry path")?.into_owned();
        let rel = sanitize_tar_rel_path(&raw_path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = dest.join(&rel);
        let etype = entry.header().entry_type();

        if etype.is_dir() {
            std::fs::create_dir_all(&out_path)
                .with_context(|| format!("failed to create dir {}", out_path.display()))?;
        } else if etype.is_file() {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let size = entry.header().size().unwrap_or(0);
            entry
                .unpack(&out_path)
                .with_context(|| format!("failed to unpack {}", out_path.display()))?;
            files += 1;
            total_bytes += size;
        } else if etype.is_symlink() {
            let link = entry
                .link_name()
                .context("invalid symlink target")?
                .context("missing symlink target")?;
            ensure!(
                !link.is_absolute()
                    && !link
                        .components()
                        .any(|c| matches!(c, Component::ParentDir)),
                "unsafe symlink target in tar archive: {}",
                link.display()
            );
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if out_path.exists() || out_path.symlink_metadata().is_ok() {
                let _ = std::fs::remove_file(&out_path);
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(&link, &out_path)
                .with_context(|| format!("failed to create symlink {}", out_path.display()))?;
            files += 1;
        }
    }

    Ok((files, total_bytes))
}

/// Stream a directory as a TAR archive (`GET /fs/tar?path=...`).
pub(super) async fn stream_fs_tar_read(query: &str) -> Result<Response<RespBody>> {
    let raw_path = parse_query_param(query, "path")
        .filter(|s| !s.trim().is_empty())
        .context("missing ?path= query parameter")?;
    let p = expand_tilde(&raw_path);
    let meta = tokio::fs::metadata(&p)
        .await
        .with_context(|| format!("cannot stat {}", p.display()))?;
    ensure!(meta.is_dir(), "{} is not a directory", p.display());

    let (tx, rx) = mpsc::channel::<Bytes>(8);
    let src = p.clone();
    tokio::task::spawn_blocking(move || {
        let mut writer = ChannelWriter::new(tx);
        let mut builder = tar::Builder::new(&mut writer);
        builder.follow_symlinks(false);
        let _ = builder.append_dir_all(".", &src);
        let _ = builder.finish();
        drop(builder);
        let _ = writer.flush();
    });

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/x-tar")
        .header("x-world-path", p.display().to_string())
        .body(ChannelBody::boxed(rx, None))
        .unwrap())
}

/// Receive a streamed TAR archive and unpack it into `?path=...` (`PUT /fs/tar?path=...`).
pub(super) async fn stream_fs_tar_write(
    query: &str,
    mut incoming: Incoming,
) -> Result<Response<RespBody>> {
    let raw_path = parse_query_param(query, "path")
        .filter(|s| !s.trim().is_empty())
        .context("missing ?path= query parameter")?;
    let dest = expand_tilde(&raw_path);

    let (tx, rx) = mpsc::channel::<Bytes>(8);
    let dest_clone = dest.clone();
    let unpack_task = tokio::task::spawn_blocking(move || {
        let reader = ChannelReader::new(rx);
        unpack_tar_safe(reader, &dest_clone)
    });

    let mut read_err: Option<anyhow::Error> = None;
    while let Some(frame_res) = incoming.frame().await {
        match frame_res {
            Ok(frame) => {
                if let Ok(data) = frame.into_data()
                    && tx.send(data).await.is_err()
                {
                    break;
                }
            }
            Err(e) => {
                read_err = Some(anyhow::anyhow!("error reading tar upload stream: {e}"));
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

    Ok(json_resp(
        StatusCode::OK,
        &serde_json::json!({
            "ok": true,
            "path": dest.display().to_string(),
            "files": files,
            "bytes": bytes,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_tar_rel_path_blocks_traversal() {
        assert_eq!(sanitize_tar_rel_path(Path::new("./a/b.txt")).unwrap(), PathBuf::from("a/b.txt"));
        assert!(sanitize_tar_rel_path(Path::new("../escape.txt")).is_err());
        assert!(sanitize_tar_rel_path(Path::new("a/../../escape.txt")).is_err());
        assert!(sanitize_tar_rel_path(Path::new("/etc/passwd")).is_err());
    }

    #[test]
    fn pack_and_safe_unpack_roundtrip() {
        let base = std::env::temp_dir().join(format!("world-tar-test-{}", std::process::id()));
        let src = base.join("src");
        let dst = base.join("dst");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(src.join("nested")).unwrap();
        std::fs::write(src.join("hello.txt"), b"hello world").unwrap();
        std::fs::write(src.join("nested/data.bin"), vec![42u8; 4096]).unwrap();

        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            builder.append_dir_all(".", &src).unwrap();
            builder.finish().unwrap();
        }

        let (files, bytes) = unpack_tar_safe(std::io::Cursor::new(tar_bytes), &dst).unwrap();
        assert_eq!(files, 2);
        assert_eq!(bytes, 11 + 4096);
        assert_eq!(std::fs::read(dst.join("hello.txt")).unwrap(), b"hello world");
        assert_eq!(std::fs::read(dst.join("nested/data.bin")).unwrap(), vec![42u8; 4096]);
        let _ = std::fs::remove_dir_all(&base);
    }
}
