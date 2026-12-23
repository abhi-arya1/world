//! Clean, encapsulated CLI command modules for World v0.4.2.
//!
//! Each module owns one orthogonal noun/verb:
//! - `do_cmd`: single action verb (`world do`) with semantic `@eN` targets and `--then ax|diff|see|none`
//! - `web_cmd`: browser/CDP & extension web commands (`world web dom|eval|click|fill|fetch|captures`)
//! - `fs_cmd`: unified file operations (`world fs read|write|push|pull`)
//! - `notify_cmd`: closed-loop notifications (`world notify` + `--dedupe-key` + delivery report)
//! - `doctor_cmd`: fast diagnostic self-test (`world doctor`) and zero-friction bootstrap (`world setup`)

pub mod do_cmd;
pub mod doctor_cmd;
pub mod activity_cmd;
pub mod record_cmd;
pub mod setup_cmd;
pub mod fs_cmd;
pub mod notify_cmd;
pub mod web_cmd;
