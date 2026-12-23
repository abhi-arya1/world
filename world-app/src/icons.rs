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

/// Native macOS-style disclosure chevron down.
pub static CHEVRON_DOWN: Icon = Icon {
    name: "world-chevron-down",
    view: 24.0,
    body: r#"<path d="M6.5 9.5L12 15l5.5-5.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Native macOS-style disclosure chevron up.
#[allow(dead_code)]
pub static CHEVRON_UP: Icon = Icon {
    name: "world-chevron-up",
    view: 24.0,
    body: r#"<path d="M6.5 14.5L12 9l5.5 5.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Claude brand mark (same SVG as world.abhia.dev landing page).
pub static AGENT_CLAUDE: Icon = Icon {
    name: "world-agent-claude",
    view: 256.0,
    body: r#"<path fill="currentColor" d="m50.228 170.321 50.357-28.257.843-2.463-.843-1.361h-2.462l-8.426-.518-28.775-.778-24.952-1.037-24.175-1.296-6.092-1.297L0 125.796l.583-3.759 5.12-3.434 7.324.648 16.202 1.101 24.304 1.685 17.629 1.037 26.118 2.722h4.148l.583-1.685-1.426-1.037-1.101-1.037-25.147-17.045-27.22-18.017-14.258-10.37-7.713-5.25-3.888-4.925-1.685-10.758 7-7.713 9.397.649 2.398.648 9.527 7.323 20.35 15.75L94.817 91.9l3.889 3.24 1.555-1.102.195-.777-1.75-2.917-14.453-26.118-15.425-26.572-6.87-11.018-1.814-6.61c-.648-2.723-1.102-4.991-1.102-7.778l7.972-10.823L71.42 0 82.05 1.426l4.472 3.888 6.61 15.101 10.694 23.786 16.591 32.34 4.861 9.592 2.592 8.879.973 2.722h1.685v-1.556l1.36-18.211 2.528-22.36 2.463-28.776.843-8.1 4.018-9.722 7.971-5.25 6.222 2.981 5.12 7.324-.713 4.73-3.046 19.768-5.962 30.98-3.889 20.739h2.268l2.593-2.593 10.499-13.934 17.628-22.036 7.778-8.749 9.073-9.657 5.833-4.601h11.018l8.1 12.055-3.628 12.443-11.342 14.388-9.398 12.184-13.48 18.147-8.426 14.518.778 1.166 2.01-.194 30.46-6.481 16.462-2.982 19.637-3.37 8.88 4.148.971 4.213-3.5 8.62-20.998 5.184-24.628 4.926-36.682 8.685-.454.324.519.648 16.526 1.555 7.065.389h17.304l32.21 2.398 8.426 5.574 5.055 6.805-.843 5.184-12.962 6.611-17.498-4.148-40.83-9.721-14-3.5h-1.944v1.167l11.666 11.406 21.387 19.314 26.767 24.887 1.36 6.157-3.434 4.86-3.63-.518-23.526-17.693-9.073-7.972-20.545-17.304h-1.36v1.814l4.73 6.935 25.017 37.59 1.296 11.536-1.814 3.76-6.481 2.268-7.13-1.297-14.647-20.544-15.1-23.138-12.185-20.739-1.49.843-7.194 77.448-3.37 3.953-7.778 2.981-6.48-4.925-3.436-7.972 3.435-15.749 4.148-20.544 3.37-16.333 3.046-20.285 1.815-6.74-.13-.454-1.49.194-15.295 20.999-23.267 31.433-18.406 19.702-4.407 1.75-7.648-3.954.713-7.064 4.277-6.286 25.47-32.405 15.36-20.092 9.917-11.6-.065-1.686h-.583L44.07 198.125l-12.055 1.555-5.185-4.86.648-7.972 2.463-2.593 20.35-13.999-.064.065Z"/>"#,
};

/// Codex brand mark (same SVG as world.abhia.dev landing page).
pub static AGENT_CODEX: Icon = Icon {
    name: "world-agent-codex",
    view: 24.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" clip-rule="evenodd" d="M8.086.457a6.105 6.105 0 013.046-.415c1.333.153 2.521.72 3.564 1.7a.117.117 0 00.107.029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a5.655 5.655 0 01-.18 1.631.167.167 0 00.04.155 5.982 5.982 0 011.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a6.063 6.063 0 01-2.934 1.851.162.162 0 00-.108.102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a.145.145 0 00-.14-.032c-.518.167-1.04.191-1.604.185a5.924 5.924 0 01-2.595-.622 6.058 6.058 0 01-2.146-1.781c-.203-.269-.404-.522-.551-.821a7.74 7.74 0 01-.495-1.283 6.11 6.11 0 01-.017-3.064.166.166 0 00.008-.074.115.115 0 00-.037-.064 5.958 5.958 0 01-1.38-2.202 5.196 5.196 0 01-.333-1.589 6.915 6.915 0 01.188-2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a.129.129 0 00.087-.087A6.016 6.016 0 015.635 2.31C6.315 1.464 7.132.846 8.086.457zm-.804 7.85a.848.848 0 00-1.473.842l1.694 2.965-1.688 2.848a.849.849 0 001.46.864l1.94-3.272a.849.849 0 00.007-.854l-1.94-3.393zm5.446 6.24a.849.849 0 000 1.695h4.848a.849.849 0 000-1.696h-4.848z"/>"#,
};

/// Cursor brand mark (same SVG as world.abhia.dev landing page, centered in 532x532 square viewBox).
pub static AGENT_CURSOR: Icon = Icon {
    name: "world-agent-cursor",
    view: 532.0,
    body: r#"<g transform="translate(32.6, 0)"><path fill="currentColor" d="M457.43,125.94L244.42,2.96c-6.84-3.95-15.28-3.95-22.12,0L9.3,125.94c-5.75,3.32-9.3,9.46-9.3,16.11v247.99c0,6.65,3.55,12.79,9.3,16.11l213.01,122.98c6.84,3.95,15.28,3.95,22.12,0l213.01-122.98c5.75-3.32,9.3-9.46,9.3-16.11v-247.99c0-6.65-3.55-12.79-9.3-16.11h-.01ZM444.05,151.99l-205.63,356.16c-1.39,2.4-5.06,1.42-5.06-1.36v-233.21c0-4.66-2.49-8.97-6.53-11.31L24.87,145.67c-2.4-1.39-1.42-5.06,1.36-5.06h411.26c5.84,0,9.49,6.33,6.57,11.39h-.01Z"/></g>"#,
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
