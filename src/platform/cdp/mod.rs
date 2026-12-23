//! Minimal, optional Chrome DevTools Protocol (CDP) fallback bridge.
//!
//! Only activates when a running Chromium-family browser explicitly exposes
//! `--remote-debugging-port=<port>` (auto-detected from process command lines).
//! Zero external crates: uses plain loopback TCP for HTTP/1.1 and RFC 6455 WebSocket.
//!
//! Chrome integration:
//! 1. Opening URLs via `/json/new?<url>` (or `Target.createTarget`) when Chrome's SingletonLock blocks `--new-tab`.
//! 2. DOM/ARIA control fallback for `world ax` when OS accessibility (e.g. AT-SPI2) is unavailable or empty.
//! 3. Pressing a `cdp:<idx>` control via `world ax --press`.
//! 4. Explicit selector-based fill, click and wait steps on the focused page.

mod actions;
mod discovery;
mod dom;
mod transport;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use actions::{open_url, press_control, wait_page_ready, CdpWebSession};
#[allow(unused_imports)]
pub use discovery::{detect_port_for_windows, is_chromium_app, parse_debugging_port_from_args};
pub use dom::{eval_on_port, list_ax_on_port, list_controls, read_page_meta, read_page_text};
#[allow(unused_imports)]
pub use transport::wait_for_port;
