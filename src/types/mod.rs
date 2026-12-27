//! Wire protocol types shared between CLI client and daemon server.

mod desktop;
mod steps;

pub use desktop::*;
pub use steps::*;

pub const DEFAULT_PORT: u16 = 47831;
pub const NATIVE_HEADER: &str = "x-world-native";
pub const DISPLAY_HEADER: &str = "x-world-display";
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024; // 32 MiB cap for buffered JSON routes
pub const MAX_TRANSFER_BYTES: usize = 20 * 1024 * 1024; // 20 MiB cap for legacy base64 JSON /fs/read & /fs/write
pub const MAX_EXEC_OUTPUT_BYTES: usize = 4 * 1024 * 1024; // 4 MiB cap per stream (stdout/stderr) on buffered POST /exec
pub const STREAM_CHUNK_BYTES: usize = 64 * 1024; // 64 KiB chunk size for streaming /fs/raw and /exec/stream

/// Bounded-channel HTTP streaming body shared by client uploads and server responses.
/// Natural backpressure via `tokio::sync::mpsc` channel capacity — O(64 KiB) RAM regardless of stream size.
pub struct ChannelBody {
    rx: tokio::sync::mpsc::Receiver<bytes::Bytes>,
    size_hint: Option<u64>,
}

impl ChannelBody {
    pub fn boxed(
        rx: tokio::sync::mpsc::Receiver<bytes::Bytes>,
        size_hint: Option<u64>,
    ) -> http_body_util::combinators::BoxBody<bytes::Bytes, std::convert::Infallible> {
        http_body_util::BodyExt::boxed(Self { rx, size_hint })
    }
}

impl hyper::body::Body for ChannelBody {
    type Data = bytes::Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<std::result::Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        match self.rx.poll_recv(cx) {
            std::task::Poll::Ready(Some(chunk)) => std::task::Poll::Ready(Some(Ok(hyper::body::Frame::data(chunk)))),
            std::task::Poll::Ready(None) => std::task::Poll::Ready(None),
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        let mut hint = hyper::body::SizeHint::new();
        if let Some(len) = self.size_hint {
            hint.set_exact(len);
        }
        hint
    }
}

#[cfg(test)]
mod tests;
