//! World Apps, State, Asks, and Webhooks — the core primitives for agent-built local software.
//!
//! Directory layout under `~/.world/` (override with `WORLD_HOME`):
//!   apps/<id>/
//!     manifest.json   — { id, title, icon?, order?, description?, style? }
//!     index.html      — plain HTML/CSS/JS (auto-injected with world.css + window.world)
//!     ...assets       — optional static files served at /apps/<id>/<path>
//!   state/<id>.json   — durable JSON state for app <id> (live-synced via SSE)
//!   asks.jsonl        — human -> agent requests from ⌘K or world.ask()
//!   webhooks.json     — registered agent webhook URLs (replaces external relay sidecars)

mod approvals_captures;
mod registry;
mod state_asks;
mod watcher_git;
mod webhooks;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use approvals_captures::{
    ApiCapture, ApprovalRecord, CapturedEndpoint, LiveActivity, activities_path, approvals_path,
    captures_dir, create_approval, decide_approval, list_activities, list_api_captures,
    list_approvals, remove_activity, upsert_api_capture,
};
#[allow(unused_imports)]
pub use registry::{
    AppManifest, WindowSpec, app_dir, apps_dir, asks_path, custom_shell_path, get_app, init_app,
    list_apps, read_custom_shell_html, read_theme_css, remove_app, resolve_app_asset, state_dir,
    state_path, theme_css_path, validate_id, webhooks_path, world_home_dir,
};
use registry::invalidate_apps_cache;
#[allow(unused_imports)]
pub use state_asks::{
    AskRecord, create_ask, get_state, list_asks, merge_json, patch_state, reply_ask, set_state,
};
use state_asks::random_short_id;
#[allow(unused_imports)]
pub use watcher_git::{
    app_history, checkpoint_app, ensure_app_git, fork_app, inject_sdk_into_html, spawn_fs_watcher,
    undo_app,
};
#[allow(unused_imports)]
pub use webhooks::{
    WebhookEntry, add_webhook, dispatch_single_webhook, dispatch_webhooks, list_webhooks,
    remove_webhook, spawn_event_webhook_dispatcher, validate_webhook_url, webhook_pattern_matches,
};
