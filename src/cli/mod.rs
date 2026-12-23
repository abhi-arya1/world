//! Clean, encapsulated CLI command modules for World.
//!
//! Each module owns one orthogonal noun/verb:
//! - commands / subcommands: clap CLI definitions
//! - desktop_cmd: desktop CUA & status commands (see, windows, sh, open, click, ax, run, ...)
//! - hosts_cmd: saved host management (world hosts, world use)
//! - do_cmd: single action verb (world do) with semantic @eN targets and --then ax|diff|see|none
//! - web_cmd: browser/CDP & extension web commands (world web dom|eval|click|fill|fetch|captures)
//! - fs_cmd: unified file operations (world fs read|write|push|pull)
//! - notify_cmd: closed-loop notifications (world notify + --dedupe-key + delivery report)
//! - doctor_cmd: fast diagnostic self-test (world doctor) and zero-friction bootstrap (world setup)

pub mod activity_cmd;
pub mod commands;
pub mod desktop_cmd;
pub mod do_cmd;
pub mod doctor_cmd;
pub mod fs_cmd;
pub mod hosts_cmd;
pub mod notify_cmd;
pub mod record_cmd;
pub mod setup_cmd;
pub mod subcommands;
pub mod web_cmd;
