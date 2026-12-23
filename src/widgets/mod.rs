//! Widgets primitive — declarative, glanceable cards with 1-tap actions stored at `~/.world/widgets/<id>.json`.
//!
//! Agents create or update widgets with `world widgets set <id> --json ...`, and paired clients
//! (iOS WidgetKit, iOS app, macOS desktop widgets) render them natively and POST actions back
//! to `POST /widgets/:id/action`.

mod notifications;
mod preview;
mod schema;
mod spec;
mod store;
mod validate;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use notifications::{
    ApnsDeliveryOutcome, CreateNotificationRequest, NotificationRecord, NotifyDeliveryReport,
    NotifyRequest, PushNotificationOutcome, list_notifications, notifications_path,
    push_notification, push_notification_outcome, push_notification_with_report,
};
pub use preview::render_widget_ascii_preview;
pub use schema::widget_schema_json;
pub use validate::validate_widget_spec;
#[allow(unused_imports)]
pub use spec::{
    UpsertWidgetRequest, WidgetAction, WidgetColumn, WidgetItem, WidgetPill, WidgetSize,
    WidgetSpec, validate_widget_id, widgets_dir,
};
pub use store::{
    TriggerWidgetActionRequest, build_pair_url, delete_widget, encode_query_component, get_widget,
    list_widgets, render_terminal_qr, resolve_widget_action, upsert_widget,
};
use store::now_ms;

pub use crate::push_delivery::{
    PushDevice, RegisterPushDeviceRequest, deliver_apns_push, deliver_desktop_notification,
    list_push_devices, register_push_device, unregister_push_device,
};
