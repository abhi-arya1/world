//! Wire protocol types shared between CLI client and daemon server.

mod desktop;
mod steps;

#[cfg(test)]
mod tests;

pub use desktop::*;
pub use steps::*;

pub const DEFAULT_PORT: u16 = 47831;
pub const NATIVE_HEADER: &str = "x-world-native";
pub const DISPLAY_HEADER: &str = "x-world-display";
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024; // 32 MiB cap (supports push/pull file transfer)
pub const MAX_TRANSFER_BYTES: usize = 20 * 1024 * 1024; // 20 MiB raw file cap
