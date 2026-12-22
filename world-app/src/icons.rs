//! Standardized vector icon set for World.app (unified 24x24 grid, 1.75px round stroke).
//! Every UI icon renders through Rune's vector `icon(&ICON, size)` atlas instead of
//! inconsistent ASCII/Unicode font glyphs.

use rune::Icon;

/// Crisp upward arrow (used in Home, ⌘K, and OS Inspector send orb).
pub static ARROW_UP: Icon = Icon {
    name: "world-arrow-up",
    view: 24.0,
    body: r#"<path d="M12 19V5M5.5 11.5L12 5l6.5 6.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Search magnifier (used in sidebar quick-jump & ⌘K).
pub static SEARCH: Icon = Icon {
    name: "world-search",
    view: 24.0,
    body: r#"<circle cx="11" cy="11" r="6.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M16 16l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
};

/// Home / house mark.
pub static HOME: Icon = Icon {
    name: "world-home",
    view: 24.0,
    body: r#"<path d="M3.5 10.5L12 3.5l8.5 7M5.5 9.5V19a1.5 1.5 0 0 0 1.5 1.5h10a1.5 1.5 0 0 0 1.5-1.5V9.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Space / layered window mark.
pub static SPACE: Icon = Icon {
    name: "world-space",
    view: 24.0,
    body: r#"<rect x="3.5" y="4.5" width="17" height="15" rx="3" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M3.5 9.5h17" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
};

/// Inbox / triage mark.
pub static INBOX: Icon = Icon {
    name: "world-inbox",
    view: 24.0,
    body: r#"<path d="M4 13V6.5A2 2 0 0 1 6 4.5h12a2 2 0 0 1 2 2V13M4 13h4.5l1.5 2.5h4L15.5 13H20M4 13v4.5a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V13" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Pen / canvas studio mark.
pub static STUDIO: Icon = Icon {
    name: "world-studio",
    view: 24.0,
    body: r#"<path d="M12 20h8M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Crosshair / OS-wide inspector mark.
pub static INSPECT: Icon = Icon {
    name: "world-inspect",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="6" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
};

/// Return / enter arrow (used inside keycaps instead of Unicode ↵).
pub static RETURN_KEY: Icon = Icon {
    name: "world-return",
    view: 24.0,
    body: r#"<path d="M19 6v6a3 3 0 0 1-3 3H6M10 11l-4 4 4 4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Command glyph (⌘) as crisp vector so keycaps never wobble on font fallback.
pub static COMMAND: Icon = Icon {
    name: "world-command",
    view: 24.0,
    body: r#"<path d="M9 9V6.5a2.5 2.5 0 1 0-2.5 2.5H9zm0 0v6m0-6h6m0 0V6.5a2.5 2.5 0 1 1 2.5 2.5H15zm0 0v6m0 0h2.5a2.5 2.5 0 1 1-2.5 2.5V15zm0 0H9m0 0v2.5A2.5 2.5 0 1 1 6.5 15H9z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Option glyph (⌥) as crisp vector.
pub static OPTION: Icon = Icon {
    name: "world-option",
    view: 24.0,
    body: r#"<path d="M3.5 6.5h5l6 11h6M14.5 6.5h6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Shift glyph (⇧) as crisp vector.
pub static SHIFT: Icon = Icon {
    name: "world-shift",
    view: 24.0,
    body: r#"<path d="M12 4.5l7.5 8h-4.5v6.5h-6v-6.5H4.5L12 4.5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Checkmark for granted permissions / completed states.
pub static CHECK: Icon = Icon {
    name: "world-check",
    view: 24.0,
    body: r#"<path d="M5 12.5l4.5 4.5L19 7.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Right chevron for interactive list/permission rows.
pub static CHEVRON_RIGHT: Icon = Icon {
    name: "world-chevron-right",
    view: 24.0,
    body: r#"<path d="M9.5 6l6 6-6 6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Pointer / Accessibility mark.
pub static POINTER: Icon = Icon {
    name: "world-pointer",
    view: 24.0,
    body: r#"<path d="M5.5 4l13 7.5-5.5 1.5-2.5 5.5L5.5 4z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Screen / display mark for Screen Recording permission.
pub static SCREEN: Icon = Icon {
    name: "world-screen",
    view: 24.0,
    body: r#"<rect x="3" y="4.5" width="18" height="12" rx="2.2" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M8.5 20h7M12 16.5V20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
};

/// Pick the best standardized vector icon for a Space by its id.
pub fn space_icon(app_id: &str) -> &'static Icon {
    if app_id.contains("triage") || app_id.contains("mail") || app_id.contains("inbox") {
        &INBOX
    } else if app_id.contains("glyph") || app_id.contains("draw") || app_id.contains("studio") {
        &STUDIO
    } else {
        &SPACE
    }
}
