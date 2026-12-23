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

/// Sidebar toggle (panel left) mark.
pub static SIDEBAR: Icon = Icon {
    name: "world-sidebar",
    view: 24.0,
    body: r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M9.5 4.5v15" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
};

/// Pop-out / open in new window mark.
pub static EXTERNAL_WINDOW: Icon = Icon {
    name: "world-external-window",
    view: 24.0,
    body: r#"<path d="M14 4.5h5.5V10M19.5 4.5l-8 8M17.5 13.5v4a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2h4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Gear / Settings mark.
pub static SETTINGS: Icon = Icon {
    name: "world-settings",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Palette / Themes mark.
pub static PALETTE: Icon = Icon {
    name: "world-palette",
    view: 24.0,
    body: r#"<path d="M12 3a9 9 0 0 0 0 18h1.5a2.5 2.5 0 0 0 0-5H12a2 2 0 0 1-2-2 2 2 0 0 1 2-2h5a4 4 0 0 0 4-4c0-2.76-4.03-5-9-5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/><circle cx="7.5" cy="11.5" r="1" fill="currentColor"/><circle cx="10.5" cy="7.5" r="1" fill="currentColor"/><circle cx="15.5" cy="7.5" r="1" fill="currentColor"/>"#,
};

/// Keyboard / Shortcuts mark.
pub static KEYBOARD: Icon = Icon {
    name: "world-keyboard",
    view: 24.0,
    body: r#"<rect x="2.5" y="5.5" width="19" height="13" rx="2.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M6.5 9.5h.01M10 9.5h.01M13.5 9.5h.01M17 9.5h.01M7.5 14.5h9" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>"#,
};

/// Tailscale 3x3 dot mesh mark — bold, unmistakable silhouette.
pub static TAILSCALE: Icon = Icon {
    name: "world-tailscale",
    view: 24.0,
    body: r#"<circle cx="5.2" cy="5.2" r="2.35" fill="currentColor" opacity="0.32"/><circle cx="12" cy="5.2" r="2.35" fill="currentColor" opacity="0.32"/><circle cx="18.8" cy="5.2" r="2.35" fill="currentColor" opacity="0.32"/><circle cx="5.2" cy="12" r="2.35" fill="currentColor"/><circle cx="12" cy="12" r="2.35" fill="currentColor"/><circle cx="18.8" cy="12" r="2.35" fill="currentColor"/><circle cx="5.2" cy="18.8" r="2.35" fill="currentColor" opacity="0.32"/><circle cx="12" cy="18.8" r="2.35" fill="currentColor"/><circle cx="18.8" cy="18.8" r="2.35" fill="currentColor" opacity="0.32"/>"#,
};

/// Server / Daemon mark.
pub static SERVER: Icon = Icon {
    name: "world-server",
    view: 24.0,
    body: r#"<rect x="3.5" y="4.5" width="17" height="6" rx="1.8" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="3.5" y="13.5" width="17" height="6" rx="1.8" fill="none" stroke="currentColor" stroke-width="1.8"/><circle cx="7" cy="7.5" r="0.9" fill="currentColor"/><circle cx="7" cy="16.5" r="0.9" fill="currentColor"/>"#,
};

/// Sparkles / What's new mark.
pub static SPARKLES: Icon = Icon {
    name: "world-sparkles",
    view: 24.0,
    body: r#"<path d="M12 3l1.6 4.8L18.5 9.5l-4.9 1.7L12 16l-1.6-4.8L5.5 9.5l4.9-1.7L12 3z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/><path d="M19 15l.7 2 2 .7-2 .7-.7 2-.7-2-2-.7 2-.7.7-2z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/>"#,
};

/// Update / download mark.
pub static DOWNLOAD: Icon = Icon {
    name: "world-download",
    view: 24.0,
    body: r#"<path d="M12 4.5v10.5M8 11.5l4 4 4-4M5 19.5h14" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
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
