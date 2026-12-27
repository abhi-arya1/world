//! Clean, encapsulated CLI command modules for World.

pub mod commands;
pub mod desktop_cmd;
pub mod display_cmd;
pub mod do_cmd;
pub mod doctor_cmd;
pub mod fs_cmd;
pub mod hosts_cmd;
pub mod record_cmd;
pub mod setup_cmd;
pub mod subcommands;

pub(crate) fn truncate(s: &str, max: usize) -> String {
    let mut it = s.chars();
    let head: String = it.by_ref().take(max).collect();
    if it.next().is_some() && max > 1 {
        let mut cut: String = head.chars().take(max - 1).collect();
        cut.push('…');
        cut
    } else {
        head
    }
}
