//! CLI handlers for events, mods, apps/approvals, config/pairing, displays, and widgets.

mod apps_approvals;
mod config_pair;
mod displays_widgets;
mod events_mods;

pub(crate) use apps_approvals::{
    handle_app, handle_approve, handle_apps, handle_browser_fetch, handle_captures, handle_webhook,
};
pub(crate) use config_pair::{handle_config, handle_pair};
pub(crate) use displays_widgets::{handle_displays, handle_widgets};
pub(crate) use events_mods::{handle_events, handle_mod};

pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

