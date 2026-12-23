//! World v0.5 Zero-Chrome App Shell
//!
//! Zero sidebar, zero footer, zero built-in apps.
//! Full-bleed app canvas + refined ⌘K Command Palette + quiet floating activity pill.
//! Also supports total re-skinning via:
//!   - ~/.world/theme.css   (appended to /sdk/world.css)
//!   - ~/.world/shell.html  (replaces the entire shell if present)
//! Supports ?app=<id> so each native macOS window in World.app hosts one dedicated app.

mod script;
mod style;

pub fn render_surface_host_html() -> String {
    if let Some(custom) = crate::apps::read_custom_shell_html() {
        if !custom.trim().is_empty() {
            return custom;
        }
    }
    let apps = crate::apps::list_apps().unwrap_or_default();
    let activities = crate::apps::list_activities().unwrap_or_default();
    let approvals = crate::apps::list_approvals(true).unwrap_or_default();
    let boot = serde_json::json!({
        "apps": apps,
        "activities": activities,
        "approvals": approvals,
    });
    let boot_json = serde_json::to_string(&boot)
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</", r"<\/");
    let js = script::SHELL_JS.replace("__WORLD_BOOT_JSON__", &boot_json);
    format!(
        "{head}<style>\n{css}</style>\n</head>\n{body}<script>\n{js}</script>\n</body>\n</html>\n",
        head = SHELL_HEAD,
        css = style::SHELL_CSS,
        body = SHELL_BODY,
        js = js,
    )
}

const SHELL_HEAD: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>World</title>
<link rel="stylesheet" href="/sdk/world.css" />
"##;

const SHELL_BODY: &str = r##"<body>
  <main class="canvas" id="canvas"></main>
  <div class="act-pill" id="actPill" title="Active agent work">
    <span class="act-dot" id="actDot"></span>
    <span class="act-text" id="actText"></span>
    <span class="act-sub" id="actSub"></span>
  </div>

  <div class="pal-back" id="palBack">
    <div class="pal" role="dialog" aria-label="Command Palette">
      <div class="pal-head">
        <span class="pal-ctx" id="palCtx"></span>
        <input class="pal-input" id="palInput" placeholder="Switch app, customize this app, or ask an agent…" autocomplete="off" spellcheck="false" />
      </div>
      <div class="pal-list" id="palList"></div>
      <div class="pal-foot">
        <div class="pal-foot-hints">
          <span>↵ Run</span>
          <span>⇧↵ New Window</span>
          <span>esc Close</span>
        </div>
        <span id="palModeHint">⌘K</span>
      </div>
    </div>
  </div>

  <div class="apr-stack" id="aprStack"></div>
  <div class="toast" id="toast"></div>

"##;
