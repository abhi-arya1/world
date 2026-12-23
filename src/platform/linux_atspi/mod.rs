//! Pure-Rust Linux AT-SPI2 accessibility inspector & action driver via zbus over D-Bus.
//!
//! Discovers the per-display accessibility bus via X11 root property `AT_SPI_BUS` (with fallback to
//! `org.a11y.Bus.GetAddress` on the session bus), matches the target X11 window by PID/title/bounds,
//! walks the accessibility tree (BFS, bounded for latency), returns interactive `ControlInfo` items
//! with deterministic IDs and logical desktop bounds, and performs native `Action.DoAction` presses.

mod actions;
mod dbus;
mod tree;

pub use actions::{check_available, extract_window_text, fill_control, list_controls, press_control};
#[allow(unused_imports)]
pub use dbus::resolve_atspi_bus_address;

#[cfg(test)]
use crate::types::Rect;
#[cfg(test)]
use tree::{
    STATE_ENABLED, STATE_FOCUSED, STATE_SENSITIVE, STATE_SHOWING, STATE_VISIBLE, control_id_hash,
    has_state, is_clickable_priority_role, is_interactive_role, is_text_only_role,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atspi_state_bit_constants_match_spec() {
        // Guard against off-by-one regressions against AtspiStateType:
        // 7=EDITABLE, 8=ENABLED, 11=FOCUSABLE, 12=FOCUSED, 24=SENSITIVE, 25=SHOWING, 29=VERTICAL, 30=VISIBLE.
        assert_eq!(STATE_ENABLED, 8);
        assert_eq!(STATE_FOCUSED, 12);
        assert_eq!(STATE_SENSITIVE, 24);
        assert_eq!(STATE_SHOWING, 25);
        assert_eq!(STATE_VISIBLE, 30);
        let visible_not_showing = [1u32 << 30];
        assert!(has_state(&visible_not_showing, STATE_VISIBLE));
        assert!(!has_state(&visible_not_showing, STATE_SHOWING));
        let vertical_only = [1u32 << 29];
        assert!(!has_state(&vertical_only, STATE_VISIBLE));

        // Scroll-stable IDs: named controls keep identical IDs across scroll/move; unnamed use bounds.
        let r1 = Some(Rect { x: 100, y: 927, w: 400, h: 40 });
        let r2 = Some(Rect { x: 100, y: 420, w: 400, h: 40 });
        assert_eq!(
            control_id_hash("entry", "Conflict ID", r1, 0),
            control_id_hash("entry", "Conflict ID", r2, 0),
        );
        assert_ne!(
            control_id_hash("list item", "", r1, 0),
            control_id_hash("list item", "", r2, 0),
        );
    }

    #[test]
    fn recognizes_gtk_and_electron_atspi_interactive_roles() {
        for role in [
            "button",
            "push button",
            "entry",
            "textbox",
            "check box",
            "checkbox",
            "combo box",
            "spin button",
            "date editor",
            "switch",
        ] {
            assert!(is_interactive_role(role), "expected interactive: {role}");
            assert!(is_clickable_priority_role(role), "expected clickable priority: {role}");
            assert!(!is_text_only_role(role), "expected non-text-only: {role}");
        }
        for role in ["static", "label", "paragraph", "document web", "heading", "tool bar"] {
            assert!(is_interactive_role(role), "expected interactive: {role}");
            assert!(is_text_only_role(role), "expected text-only: {role}");
        }
    }
}
