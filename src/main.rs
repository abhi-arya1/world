//! World — pure-Rust, model-native computer-use CLI & daemon.
//!
//! Designed like `rex`: one binary serves locally or over Tailscale (owner-only auth via
//! tailscaled LocalAPI / Tailscale Serve / userspace `world-<device>` node), and models drive
//! any macOS or Linux desktop with clean subcommands and single-round-trip batches.
mod activities;
mod apps;
mod cli;
mod cli_parse;
mod cli_v05;
mod client;
mod config;
mod events;
mod mcp;
mod mods;
mod platform;
mod sdk;
mod server;
mod skill;
mod tailscale;
mod telemetry;
mod types;
mod ui;
mod update;
mod display_policy;
mod display_record;
mod displays;
mod web_ui;
mod push_delivery;
mod widgets;

use cli_parse::*;
use cli_v05::*;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use clap::{Parser, Subcommand};
use client::Client;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;
use tailscale::TailscaleMode;
use types::*;

#[derive(Parser)]
#[command(
    name = "world",
    version,
    styles = ui::clap_styles(),
    about = "The native computer-use, mod, and tailnet daemon for macOS & Linux.",
    after_help = r#"Examples:
  world display new --name qa             Create an isolated virtual display (Xvfb + WM + Chrome CDP)
  world -D disp-a1b2 open https://play2048.co
  world -D disp-a1b2 see --ax             Screenshot + interactive AX/DOM handles (@e1, @e2, ...)
  world -D disp-a1b2 do "click @e4" "wait text 'Score' 5s" --then ax
  world -D disp-a1b2 web dom --text       Inspect live browser DOM & page text via CDP
  world event wait -k clipboard_changed --where 'text~code' --timeout 30s
  world widget schema                     Print full JSON Schema + small/medium/large size limits
  world notify "Done" "Build green"       Send desktop + mobile push with closed-loop delivery report"#
)]
struct Cli {
    /// Target host label, Tailscale MagicDNS name, 100.x IP, or unix:// socket (-S / -H / --host / --server)
    #[arg(
        short = 'S',
        long = "server",
        short_alias = 'H',
        visible_alias = "host",
        env = "WORLD_SERVER",
        global = true
    )]
    server: Option<String>,

    /// Target an isolated virtual display ID (e.g. disp-xxxxxx) for all CUA & shell commands
    #[arg(short = 'D', long = "display", env = "WORLD_DISPLAY", global = true)]
    display: Option<String>,

    /// Output machine-readable JSON
    #[arg(long, global = true)]
    json: bool,

    /// Set color output: auto, always, or never
    #[arg(long, value_enum, default_value_t = ui::ColorChoice::Auto, global = true)]
    color: ui::ColorChoice,

    /// Request timeout in seconds
    #[arg(long, default_value_t = 30, global = true)]
    timeout: u64,

    /// Do not autostart a missing local server
    #[arg(long, global = true)]
    no_autostart: bool,

    #[command(subcommand)]
    cmd: Box<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Capture the screen (saves JPEG or PNG and prints active window + cursor + scale + path)
    See {
        /// Output image path (defaults to ~/Temp/world-shots/shot-<ts>.<ext>; .png implies PNG format)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Max output image width in pixels (0 = native logical resolution)
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// JPEG quality (30..95)
        #[arg(long, default_value_t = 78)]
        quality: u8,
        /// Image format: jpeg or png (default jpeg; auto-detected from -o *.png)
        #[arg(long)]
        format: Option<String>,
        /// Crop region as x,y,w,h in logical desktop coordinates
        #[arg(long)]
        region: Option<String>,
        /// Include full window list in output
        #[arg(long)]
        windows: bool,
        /// Draw a crosshair overlay at the current pointer position on the screenshot
        #[arg(long)]
        cursor: bool,
        /// Include interactive AX/CDP controls alongside the screenshot (pass --ax or --ax=diff)
        #[arg(long, num_args = 0..=1, default_missing_value = "full")]
        ax: Option<String>,
        /// Max inline AX controls when --ax is enabled (default 80)
        #[arg(long)]
        ax_limit: Option<usize>,
    },

    /// Execute one or more GUI/browser steps ("click @e12", "fill @e3 'hi'", "wait text 'Done' 5s")
    Do {
        /// One or more step DSL strings (or JSON step objects)
        steps: Vec<String>,
        /// What to return after steps finish: ax | diff | see | both | none
        #[arg(long, default_value = "none")]
        then: String,
        /// Coordinate space for raw x y clicks: screen (default) or image
        #[arg(long, default_value = "screen")]
        coord_space: String,
        /// Parse and print steps as JSON without executing them
        #[arg(long)]
        dry_run: bool,
        /// Max image width when --then includes a screenshot
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// Max AX controls when --then ax|diff
        #[arg(long)]
        ax_limit: Option<usize>,
        /// Optional output path for screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Unified file operations (read, write, push, pull)
    Fs {
        #[command(subcommand)]
        cmd: Box<cli::fs_cmd::FsCmd>,
    },

    /// Browser DOM/CDP & authenticated extension commands (dom, eval, click, fill, fetch, captures)
    Web {
        #[command(subcommand)]
        cmd: Box<cli::web_cmd::WebCmd>,
    },

    /// List visible windows and the active window
    #[command(hide = true)]
    Windows,

    /// Run a shell command on the target machine (fast, deterministic; use for files, scripts, git, apps)
    #[command(alias = "exec")]
    Sh {
        /// Shell command string (reads stdin if omitted or '-')
        command: Option<String>,
        /// Working directory on the target machine (defaults to $HOME)
        #[arg(long)]
        cwd: Option<String>,
        /// Command timeout in ms (default 30000, max 300000)
        #[arg(long, default_value_t = 30_000)]
        timeout_ms: u64,
    },

    /// Copy a local file to the target machine
    #[command(hide = true)]
    Push {
        /// Local source file path
        local: PathBuf,
        /// Destination path on the target machine (supports ~/...)
        remote: String,
    },

    /// Copy a file from the target machine to this machine
    #[command(hide = true)]
    Pull {
        /// Source path on the target machine (supports ~/...)
        remote: String,
        /// Local destination file path (defaults to basename in cwd)
        local: Option<PathBuf>,
    },

    /// Write UTF-8 text (from --content or stdin) directly to a file on the target machine (zero bash escaping)
    #[command(hide = true)]
    Write {
        /// Destination path on the target machine (supports ~/...)
        remote: String,
        /// Text content to write (reads stdin if omitted)
        #[arg(long)]
        content: Option<String>,
        /// Optional octal file mode (e.g. 755)
        #[arg(long)]
        mode: Option<String>,
    },

    /// Read a UTF-8 text file directly from the target machine to stdout
    #[command(hide = true)]
    Read {
        /// Source path on the target machine (supports ~/...)
        remote: String,
    },

    /// Set the default target host (shortcut for `world host default <LABEL>`; use `local` to clear)
    #[command(hide = true)]
    Use {
        /// Host label from `world hosts list` (or `local`)
        label: String,
    },

    /// Open a URL, file path, or installed application natively (optional --wait & --see)
    Open {
        /// App name (e.g. "Google Chrome"), URL (https://...), or file path
        target: String,
        /// Wait until a window title/app contains this substring
        #[arg(long)]
        wait: Option<String>,
        /// Optional app filter for --wait (e.g. --app "Google Chrome")
        #[arg(long)]
        app: Option<String>,
        /// Wait timeout in ms (default 12000)
        #[arg(long, default_value_t = 12000)]
        timeout_ms: u64,
        /// Visual settle budget in ms before --see (default 450)
        #[arg(long, default_value_t = 450)]
        settle: u64,
        /// Capture a fresh screenshot after opening/waiting
        #[arg(long)]
        see: bool,
        /// Max image width for --see screenshot
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// Draw cursor crosshair overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Focus a window by ID or title/app substring
    #[command(hide = true)]
    Focus {
        /// Window ID (decimal) or title/app substring
        target: String,
        /// Capture a fresh screenshot after focusing
        #[arg(long)]
        see: bool,
        /// Max image width for --see screenshot
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// Draw cursor crosshair overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Click at logical screen coordinates (x, y)
    #[command(hide = true)]
    Click {
        x: i32,
        y: i32,
        /// Right-click (button 3)
        #[arg(long)]
        right: bool,
        /// Middle-click (button 2)
        #[arg(long)]
        middle: bool,
        /// Double-click
        #[arg(long)]
        double: bool,
        /// Triple-click
        #[arg(long)]
        triple: bool,
        /// Repeat click N times
        #[arg(short = 'n', long, default_value_t = 1)]
        count: u8,
        /// Gap in ms between repeated clicks
        #[arg(long, default_value_t = 60)]
        gap: u64,
        /// Modifier keys to hold (e.g. --mod cmd --mod shift)
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        /// Visual settle budget in ms after acting (default 350)
        #[arg(long, default_value_t = 350)]
        settle: u64,
        /// Coordinate space: screen (default), image (last see image), or WxH (e.g. 1024x768)
        #[arg(long)]
        coord_space: Option<String>,
        /// Capture a fresh screenshot after acting
        #[arg(long)]
        see: bool,
        /// Draw cursor crosshair overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Move the cursor smoothly to (x, y)
    #[command(hide = true)]
    Move {
        x: i32,
        y: i32,
        /// Coordinate space: screen (default), image (last see image), or WxH
        #[arg(long)]
        coord_space: Option<String>,
        /// Warp immediately without eased glide
        #[arg(long)]
        instant: bool,
    },

    /// Drag from (x1, y1) to (x2, y2) with smooth easing
    #[command(hide = true)]
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        /// Right-button drag
        #[arg(long)]
        right: bool,
        /// Drag duration in milliseconds
        #[arg(long, default_value_t = 240)]
        ms: u32,
        /// Repeat the drag N times (great for 3D orbiting / panning)
        #[arg(short = 'n', long, default_value_t = 1)]
        count: u8,
        /// Gap in ms between repeated drags
        #[arg(long, default_value_t = 120)]
        gap: u64,
        /// Modifier keys to hold
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        /// Coordinate space: screen (default), image (last see image), or WxH
        #[arg(long)]
        coord_space: Option<String>,
        /// Visual settle budget in ms after acting
        #[arg(long, default_value_t = 350)]
        settle: u64,
        /// Capture a fresh screenshot after acting
        #[arg(long)]
        see: bool,
        /// Draw cursor crosshair overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Scroll at (x, y) — positive dy scrolls down, negative dy scrolls up
    #[command(hide = true)]
    Scroll {
        x: i32,
        y: i32,
        #[arg(allow_hyphen_values = true, default_value_t = 0)]
        dy: i32,
        #[arg(long, allow_hyphen_values = true, default_value_t = 0)]
        dx: i32,
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        /// Coordinate space: screen (default), image (last see image), or WxH
        #[arg(long)]
        coord_space: Option<String>,
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
        /// Draw cursor crosshair overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Press a key or chord (e.g. cmd+l, cmd+shift+p, enter, escape, ctrl+c)
    #[command(hide = true)]
    Key {
        combo: String,
        /// Repeat count
        #[arg(short = 'n', long, default_value_t = 1)]
        count: u8,
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Hold a single key down for ms milliseconds
    #[command(hide = true)]
    KeyHold {
        key: String,
        ms: u64,
    },

    /// Type text directly as keystrokes
    #[command(hide = true)]
    Type {
        text: String,
        /// Press Enter after typing
        #[arg(long)]
        enter: bool,
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Paste text via native clipboard (saves & restores full macOS pasteboard!)
    #[command(hide = true)]
    Paste {
        text: String,
        /// Press Enter after pasting
        #[arg(long)]
        enter: bool,
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Read or write the target machine's system clipboard (UTF-8 text)
    #[command(hide = true)]
    Clipboard {
        /// Text to set into clipboard (omit to read current clipboard; pass '-' to read stdin)
        #[arg(long)]
        set: Option<String>,
    },

    /// Inspect focused (or --window ID) Accessibility controls, hit-test a point (--at x,y), or press by ID
    #[command(hide = true)]
    Ax {
        /// Filter controls by substring on name, role, or id
        #[arg(short, long)]
        query: Option<String>,
        /// Press a specific control ID natively
        #[arg(long)]
        press: Option<String>,
        /// Optional window ID to inspect/press (works on background windows)
        #[arg(short, long)]
        window: Option<u32>,
        /// Optional point "x,y" to hit-test which control sits underneath
        #[arg(long)]
        at: Option<String>,
        /// Coordinate space for --at: screen (default), image (last see image), or WxH
        #[arg(long)]
        coord_space: Option<String>,
        /// Maximum number of controls to return
        #[arg(long)]
        limit: Option<usize>,
        /// Also extract visible page text (url, title, innerText) on CDP-enabled Chromium windows
        #[arg(long)]
        text: bool,
    },

    /// Run a batch of steps in ONE round-trip (alias for `world do`)
    #[command(hide = true)]
    Run {
        /// Path to JSON array/RunRequest file, or '-' for stdin (ignored when --step or --steps is given)
        #[arg(default_value = "-")]
        input: String,
        /// Inline JSON array of steps (or RunRequest object)
        #[arg(long)]
        steps: Option<String>,
        /// Repeatable compact step shorthand, e.g. -s "click 520 238" -s "paste_enter z=sin(x)" -s "drag 1260 760 1260 360 x3"
        #[arg(short = 's', long = "step")]
        step: Vec<String>,
        /// Coordinate space for pointer steps: screen (default), image (last see image), or WxH (e.g. 1024x768)
        #[arg(long)]
        coord_space: Option<String>,
        /// Override visual settle budget in ms
        #[arg(long)]
        settle: Option<u64>,
        /// Abort before input if active window title/app does not contain this substring
        #[arg(long)]
        expect_window: Option<String>,
        /// Abort before input if active app does not contain this substring
        #[arg(long)]
        expect_app: Option<String>,
        /// Abort before input if user HID idle time < ms (human-first yield)
        #[arg(long)]
        yield_human_ms: Option<u64>,
        /// Continue remaining steps if one step fails
        #[arg(long)]
        continue_on_error: bool,
        /// Crop region for trailing --see screenshot (x,y,w,h)
        #[arg(long)]
        region: Option<String>,
        /// Max image width for trailing --see screenshot
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// Image format for --see screenshot: jpeg or png
        #[arg(long)]
        format: Option<String>,
        /// Capture a fresh screenshot after the batch
        #[arg(long)]
        see: bool,
        /// Draw cursor crosshair overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Include interactive AX/CDP controls in the response (--ax or --ax=diff)
        #[arg(long, num_args = 0..=1, default_missing_value = "full")]
        ax: Option<String>,
        /// Max inline AX controls when --ax is enabled (default 80)
        #[arg(long)]
        ax_limit: Option<usize>,
    },

    /// Start the built-in stdio MCP server (5 default GUI tools + inline screenshots; pass --with-fs to add sh/read/write)
    Mcp {
        /// Also expose world_sh, world_read, and world_write (auto-enabled when -S <remote> is set)
        #[arg(long)]
        with_fs: bool,
    },

    /// Show identity, permissions, and server connection info (like `rex whoami`)
    Status,

    /// Run a fast diagnostic self-test (binary, daemon, OS deps/permissions, agents, push devices)
    Doctor,

    /// Bootstrap World: verify ~/.local/bin symlink, install skills for detected agents, run doctor
    Setup {
        /// Install World's built-in skill for all detected agents without prompting
        #[arg(long)]
        connect_all: bool,
        /// Non-interactive confirmation (equivalent to --connect-all)
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Check for or install the latest release of world (disable auto-check with WORLD_AUTO_UPDATE=0)
    Update {
        /// Only check if a newer version is available without downloading
        #[arg(long)]
        check: bool,
        /// Install a specific release version/tag (e.g. v0.2.5)
        #[arg(long)]
        version: Option<String>,
        /// Reinstall even if already on the latest version
        #[arg(long)]
        force: bool,
        /// Skip updating the desktop app (CLI only)
        #[arg(long)]
        no_app: bool,
        /// Only update the desktop app (skip CLI)
        #[arg(long)]
        app_only: bool,
        /// Internal hidden flag for non-blocking background cache refresh
        #[arg(long, hide = true)]
        check_background: bool,
    },

    /// Show, inspect, install, or remove the built-in agent skill (like `rex skill`)
    Skill {
        #[command(subcommand)]
        cmd: Option<skill::SkillCmd>,
    },

    /// Manage the World server (start, stop, run, status, logs, install, uninstall)
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },

    /// Manage remote hosts over Tailscale (discover, add, default, ls)
    #[command(name = "host", alias = "hosts")]
    Hosts {
        #[command(subcommand)]
        cmd: Option<HostsCmd>,
    },

    /// Stream, inspect, emit, or wait on reactive OS events (kinds, tail, wait, watch, emit)
    #[command(name = "event", alias = "events")]
    Events {
        #[command(subcommand)]
        cmd: Option<EventsCmd>,
    },

    /// Manage reversible personal mods (browser CSS/JS, event handlers, HUD overlays)
    Mod {
        #[command(subcommand)]
        cmd: Option<ModCmd>,
    },

    /// Open the World desktop window
    #[command(hide = true)]
    App {
        /// Print the Surface Host URL instead of launching a window
        #[arg(long)]
        url_only: bool,
    },

    /// Manage live, forkable Spaces (apps) in ~/.world/apps/
    #[command(hide = true)]
    Apps {
        #[command(subcommand)]
        cmd: Option<AppsCmd>,
    },

    /// Manage agent webhooks (receive POSTs on /ask and OS events)
    #[command(hide = true)]
    Webhook {
        #[command(subcommand)]
        cmd: Option<WebhookCmd>,
    },

    /// Request human approval for a sensitive action (blocks until approved or denied in World)
    Approve {
        /// Human-readable description of the action (e.g. "Send email to finance@acme.com")
        action: String,
        /// Optional app ID that owns this action
        #[arg(long)]
        app: Option<String>,
        /// Optional JSON detail object
        #[arg(long, default_value = "{}")]
        detail: String,
        /// Timeout in seconds before returning exit code 2
        #[arg(long, default_value_t = 300)]
        timeout_secs: u64,
        /// Don't wait for a decision; just create the approval card and print its ID
        #[arg(long)]
        no_wait: bool,
    },

    /// List Browser API Captures (alias for `world web captures`)
    #[command(hide = true)]
    Captures {
        /// Maximum number of captures to show
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Print full endpoints JSON for a specific capture ID or host
        #[arg(long)]
        id: Option<String>,
        /// Filter captures by hostname substring (e.g. github.com, linear.app)
        #[arg(long)]
        host: Option<String>,
    },

    /// Execute an authenticated fetch inside Chrome (alias for `world web fetch`)
    #[command(hide = true)]
    BrowserFetch {
        /// Target URL to fetch (with browser cookies & session)
        url: String,
        /// HTTP method (GET, POST, PUT, PATCH, DELETE)
        #[arg(short = 'X', long, default_value = "GET")]
        method: String,
        /// Optional JSON body string
        #[arg(short = 'd', long)]
        body: Option<String>,
        /// Optional extra header as 'Name: Value' (repeatable)
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// Optional tab hostname substring to execute inside (defaults to URL host)
        #[arg(long)]
        host_match: Option<String>,
        /// Timeout in milliseconds (default 15000)
        #[arg(long, default_value_t = 15000)]
        timeout_ms: u64,
    },

    /// Inspect or edit World's unified ~/.world/ configuration (config.js & settings.json)
    Config {
        #[command(subcommand)]
        cmd: Option<ConfigCmd>,
    },

    /// Manage isolated virtual displays (ls, new, rm, takeover, handback) — target with -D <id>
    #[command(name = "display", alias = "displays")]
    Displays {
        #[command(subcommand)]
        cmd: DisplaysCmd,
    },

    /// Manage Live Activities on iPhone Lock Screen & Dynamic Island (start, update, end, ls)
    #[command(name = "activity", alias = "activities")]
    Activity {
        #[command(subcommand)]
        cmd: cli::activity_cmd::ActivityCommand,
    },

    /// Manage declarative iOS/desktop widgets (ls, set, get, rm, schema, action)
    #[command(name = "widget", alias = "widgets")]
    Widgets {
        #[command(subcommand)]
        cmd: WidgetsCmd,
    },

    /// Send a desktop + mobile push notification with closed-loop delivery report (or `notify devices`)
    Notify {
        /// Notification title (or "devices" to list registered mobile push devices)
        title: String,
        /// Notification body text (optional when title is "devices")
        body: Option<String>,
        /// Optional widget ID this notification relates to
        #[arg(long)]
        widget: Option<String>,
        /// Optional target deep link (e.g. "app:triage-deck" or "display:disp-1")
        #[arg(long)]
        target: Option<String>,
        /// Deliver silently without sound
        #[arg(long)]
        silent: bool,
        /// Optional deduplication / APNs collapse key (updates existing notification in place)
        #[arg(long)]
        dedupe_key: Option<String>,
    },

    /// Print a direct pairing URL & QR code to connect World on iOS to this server
    Pair {
        /// Override the server URL encoded in the pairing link (defaults to Tailscale URL or local URL)
        #[arg(long)]
        url: Option<String>,
        /// Override the friendly server display name (defaults to server hostname)
        #[arg(long)]
        name: Option<String>,
        /// Print only the world://pair URL without the terminal QR code
        #[arg(long)]
        no_qr: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum WidgetsCmd {
    /// List all widgets on the server
    #[command(name = "ls", alias = "list")]
    List,
    /// Print the full widget JSON Schema, item kinds, size budgets, and copy-paste examples
    Schema,
    /// Create or update a widget from inline JSON, @file.json, or stdin (optional --preview)
    Set {
        /// Widget slug ID (letters, digits, '-' or '_')
        id: String,
        /// Inline JSON, @path/to/widget.json, or '-' for stdin
        spec: Option<String>,
        /// Legacy: widget JSON payload via --json (prefer positional spec, @file, or stdin)
        #[arg(long = "json", value_name = "JSON", hide = true)]
        widget_json: Option<String>,
        /// Output machine-readable JSON
        #[arg(id = "json", long = "json-output")]
        json_output: bool,
        /// Render an ASCII preview box with size-budget warnings (without saving if --dry-run)
        #[arg(long)]
        preview: bool,
        /// Validate & preview only without saving to the server
        #[arg(long)]
        dry_run: bool,
    },
    /// Fetch a single widget spec by ID
    Get {
        id: String,
    },
    /// Remove a widget by ID
    Rm {
        id: String,
    },
    /// Trigger a widget action (for testing or scripting)
    Action {
        id: String,
        action_id: String,
        #[arg(long)]
        payload: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum DisplaysCmd {
    /// List active virtual agent displays
    #[command(name = "ls", alias = "list")]
    List,
    /// Create a new virtual agent display (Xvfb + WM + Chrome CDP on Linux, CGVirtualDisplay on macOS)
    #[command(name = "new", alias = "create")]
    Create {
        /// Display name
        #[arg(long)]
        name: Option<String>,
        /// Width in pixels (default 1280)
        #[arg(long, default_value_t = 1280)]
        width: u32,
        /// Height in pixels (default 800)
        #[arg(long, default_value_t = 800)]
        height: u32,
        /// Comma-separated domain allowlist (e.g. "github.com,localhost"); empty = unrestricted
        #[arg(long, value_delimiter = ',')]
        allow_domains: Vec<String>,
        /// Comma-separated high-risk action keywords requiring approval
        #[arg(long, value_delimiter = ',')]
        approve_actions: Vec<String>,
        /// Auto-handoff to Human on password/2FA/passkey/CAPTCHA prompts
        #[arg(long)]
        redact_secrets: bool,
    },
    /// Open a URL or command inside a virtual display (prefer `world -D <id> open <target>`)
    #[command(hide = true)]
    Open {
        id: String,
        target: String,
    },
    /// Capture a JPEG frame from a virtual display (prefer `world -D <id> see`)
    #[command(hide = true)]
    See {
        id: String,
        #[arg(long, default_value_t = 1280)]
        max_width: u32,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Send input to a virtual display (prefer `world -D <id> do ...`)
    #[command(hide = true)]
    Input {
        id: String,
        /// Operation: click | double_click | right_click | move | type | key | scroll
        op: String,
        #[arg(long)]
        x: Option<i32>,
        #[arg(long)]
        y: Option<i32>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        key: Option<String>,
        #[arg(long)]
        dy: Option<i32>,
        /// Mark input as human takeover input
        #[arg(long)]
        human: bool,
    },
    /// Human takes over a virtual display (pauses agent input with HTTP 423)
    Takeover { id: String },
    /// Hand control of a virtual display back to the agent
    Handback { id: String },
    /// Record a virtual display trajectory + PR proof MP4 (start, stop, status)
    Record {
        #[command(subcommand)]
        cmd: cli::record_cmd::RecordCommand,
    },
    /// Destroy a virtual display and stop its Xvfb/virtual screen
    #[command(name = "rm", alias = "destroy")]
    Destroy { id: String },
}

#[derive(Subcommand)]
pub(crate) enum ConfigCmd {
    /// Print paths for ~/.world/, config.js, settings.json, apps/, mods/, captures/
    Path,
    /// Show current ~/.world/config.js and ~/.world/settings.json
    Show,
    /// Ensure ~/.world/config.js exists with a clean starter template
    Init,
    /// Set World.app color theme (default, nord, solarized, everforest, dracula, monochrome) and/or appearance (system, dark, light)
    Theme {
        /// Theme name: default | nord | solarized | everforest | dracula | monochrome
        theme: Option<String>,
        /// Appearance mode: system | dark | light
        #[arg(short, long)]
        mode: Option<String>,
    },
    /// Open ~/.world/config.js in the system default editor
    Open,
}

#[derive(Subcommand)]
pub(crate) enum AppsCmd {
    /// List installed apps
    List,
    /// Initialize a new git-backed HTML app
    Init {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    /// Fork an existing app (or git URL) into a new app id
    Fork { from: String, to: String },
    /// Create a git checkpoint commit for an app
    Checkpoint {
        id: String,
        #[arg(short, long, default_value = "checkpoint")]
        message: String,
    },
    /// Undo the last edit or commit in an app
    Undo { id: String },
    /// Show git commit history for an app
    History {
        id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Remove an app
    Remove { id: String },
    /// Print the apps directory path
    Dir,
}

#[derive(Subcommand)]
pub(crate) enum WebhookCmd {
    /// List registered agent webhooks
    List,
    /// Register a webhook URL for asks/events
    Add {
        url: String,
        #[arg(short = 'e', long = "event")]
        events: Vec<String>,
    },
    /// Remove a webhook by ID
    Remove { id: String },
}

#[derive(Subcommand)]
pub(crate) enum EventsCmd {
    /// List all known event kinds, aliases, and example payloads
    Kinds,
    /// Print recent events from the ring buffer (optionally filtered by -k / --where)
    Tail {
        /// Filter by event kinds (repeatable)
        #[arg(short = 'k', long = "kind")]
        kinds: Vec<String>,
        /// Structured payload filter(s): key=val or key~substr (repeatable)
        #[arg(long = "where")]
        where_filters: Vec<String>,
        /// Maximum number of recent events to print (default 20)
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
    /// Stream live OS events as NDJSON (Ctrl+C to stop, or pass --once / --max N)
    Watch {
        /// Filter by event kinds (repeatable, e.g. -k window_focused -k clipboard_changed)
        #[arg(short = 'k', long = "kind")]
        kinds: Vec<String>,
        /// Structured payload filter(s): key=val or key~substr (repeatable)
        #[arg(long = "where")]
        where_filters: Vec<String>,
        /// Replay events strictly newer than this sequence number
        #[arg(long)]
        since: Option<u64>,
        /// Stop after printing at most N events
        #[arg(long)]
        max: Option<usize>,
        /// Return immediately with recent events instead of following live
        #[arg(long)]
        once: bool,
    },
    /// Emit a custom event onto the target machine's event bus
    Emit {
        /// Event kind (e.g. custom_ping, workflow_done)
        kind: String,
        /// Optional JSON object payload
        #[arg(long, default_value = "{}")]
        data: String,
        /// Optional event source label
        #[arg(long)]
        source: Option<String>,
    },
    /// Block until a matching event arrives (e.g. 2FA clipboard code, window focus, approval)
    Wait {
        /// Filter by event kinds (repeatable, e.g. -k clipboard_changed)
        #[arg(short = 'k', long = "kind")]
        kinds: Vec<String>,
        /// Structured payload filter(s): key=val or key~substr (repeatable)
        #[arg(long = "where")]
        where_filters: Vec<String>,
        /// Substring match against serialized event JSON (case-insensitive)
        #[arg(short = 'm', long = "match")]
        contains: Option<String>,
        /// Timeout duration (e.g. 30s, 500ms, 2m; default 120s)
        #[arg(long = "wait-timeout", alias = "timeout-secs", default_value = "120s")]
        wait_timeout: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum ModCmd {
    /// List installed mods in ~/.world/mods
    List,
    /// Scaffold a new mod (browser, event, or hud)
    Init {
        /// Unique mod ID (alphanumeric, '-', '_')
        id: String,
        /// Mod surface: browser, event, or hud
        #[arg(short, long, default_value = "browser")]
        surface: String,
        /// Human-friendly display name
        #[arg(long)]
        name: Option<String>,
        /// URL wildcard pattern(s) for browser mods (repeatable, e.g. --url "*://github.com/*")
        #[arg(long = "url")]
        urls: Vec<String>,
        /// Event kind(s) for event mods (repeatable, e.g. --event window_focused)
        #[arg(long = "event")]
        events: Vec<String>,
        /// Optional app name wildcard filter (e.g. --app "*Chrome*")
        #[arg(long)]
        app: Option<String>,
    },
    /// Enable a mod (hot-reloads automatically)
    Enable { id: String },
    /// Disable a mod cleanly (hard reversibility)
    Disable { id: String },
    /// Remove a mod directory permanently
    Remove { id: String },
    /// Export the unpacked Chrome/Arc/Brave Manifest V3 browser extension
    ExportExtension {
        /// Destination directory (defaults to ~/.world/browser-extension)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Local bridge port (default 47832)
        #[arg(long, default_value_t = DEFAULT_BRIDGE_PORT)]
        port: u16,
    },
    /// Print the local loopback bridge token for the Chrome extension popup
    BridgeToken,
}

#[derive(Subcommand)]
enum ServerCmd {
    /// Run the server in the foreground (Ctrl+C to stop)
    Run {
        /// Also serve over Tailscale (owner-only auth by default)
        #[arg(long)]
        tailscale: bool,
        /// Tailscale mode: auto (world-<device> node if tailscaled exists, else host), node, serve, or host
        #[arg(long, default_value = "auto")]
        tailscale_mode: String,
        /// Tailnet device hostname for node mode (defaults to world-<devicename>)
        #[arg(long)]
        tailscale_hostname: Option<String>,
        /// Optional one-time auth key file for headless enrollment ('-' for stdin)
        #[arg(long)]
        tailscale_auth_key_file: Option<PathBuf>,
        /// Allow any tailnet member permitted by ACLs (default: same Tailscale owner only)
        #[arg(long)]
        tailscale_allow_members: bool,
        /// Disable remote shell & file transfer endpoints (GUI-only mode)
        #[arg(long)]
        no_exec: bool,
        /// Do not trigger macOS permission dialogs on startup (also WORLD_NO_PROMPT=1)
        #[arg(long)]
        no_prompt: bool,
        /// TCP port on Tailscale interface
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// Custom Unix socket path
        #[arg(long)]
        socket: Option<PathBuf>,
        /// X11 DISPLAY (Linux only)
        #[arg(long)]
        display: Option<String>,
    },
    /// Start a detached persistent background server
    Start {
        /// Also serve over Tailscale (owner-only auth by default)
        #[arg(long)]
        tailscale: bool,
        /// Tailscale mode: auto (world-<device> node if tailscaled exists, else host), node, serve, or host
        #[arg(long, default_value = "auto")]
        tailscale_mode: String,
        /// Tailnet device hostname for node mode (defaults to world-<devicename>)
        #[arg(long)]
        tailscale_hostname: Option<String>,
        /// Optional one-time auth key file for headless enrollment ('-' for stdin)
        #[arg(long)]
        tailscale_auth_key_file: Option<PathBuf>,
        /// Allow any tailnet member permitted by ACLs
        #[arg(long)]
        tailscale_allow_members: bool,
        /// Disable remote shell & file transfer endpoints (GUI-only mode)
        #[arg(long)]
        no_exec: bool,
        /// Do not trigger macOS permission dialogs on startup (also WORLD_NO_PROMPT=1)
        #[arg(long)]
        no_prompt: bool,
        /// TCP port on Tailscale interface
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// X11 DISPLAY (Linux only)
        #[arg(long)]
        display: Option<String>,
    },
    /// Stop the detached background server
    Stop,
    /// Show server status (works with -S/-H <host> too)
    Status,
    /// Print recent detached server logs
    Logs {
        #[arg(short = 'n', long, default_value_t = 50)]
        lines: usize,
    },
    /// Install a login service (macOS LaunchAgent / Linux systemd --user)
    Install {
        /// Serve over Tailscale automatically on login (recommended on Mac!)
        #[arg(long, default_value_t = true)]
        tailscale: bool,
        /// Disable Tailscale listener (local Unix socket only)
        #[arg(long)]
        local_only: bool,
        /// Tailscale mode: auto, node, serve, or host
        #[arg(long, default_value = "auto")]
        tailscale_mode: String,
        /// Tailnet device hostname for node mode (defaults to world-<devicename>)
        #[arg(long)]
        tailscale_hostname: Option<String>,
        #[arg(long)]
        tailscale_allow_members: bool,
        /// Disable remote shell & file transfer endpoints (GUI-only mode)
        #[arg(long)]
        no_exec: bool,
        /// Do not trigger macOS permission dialogs on startup (also WORLD_NO_PROMPT=1)
        #[arg(long)]
        no_prompt: bool,
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
    },
    /// Remove the login service
    Uninstall,
    /// Manage the server's Tailscale node (join as world-<device>, stop, rename, logout)
    Tailscale {
        #[command(subcommand)]
        cmd: Option<ServerTailscaleCmd>,
    },
}

#[derive(Subcommand)]
enum ServerTailscaleCmd {
    /// Serve World over your tailnet as a dedicated `world-<device>` node (or host serve if tailscaled is absent)
    On {
        /// Custom tailnet device hostname (defaults to world-<devicename>)
        #[arg(long)]
        hostname: Option<String>,
        /// Optional mode override: auto, node, serve, or host
        #[arg(long, default_value = "auto")]
        mode: String,
        /// Optional one-time Tailscale auth key file ('-' for stdin)
        #[arg(long)]
        auth_key_file: Option<PathBuf>,
        /// Allow any tailnet member permitted by ACLs (default: same Tailscale owner only)
        #[arg(long)]
        allow_members: bool,
        /// Do not trigger macOS permission dialogs on startup
        #[arg(long)]
        no_prompt: bool,
        /// Tailnet TCP port for raw world protocol
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
    },
    /// Stop serving over Tailscale (keep local Unix socket running)
    Off,
    /// Show Tailscale node status and sign-in URL if pending
    Status,
    /// Rename the dedicated `world-<device>` Tailscale node
    Rename { name: String },
    /// Sign out the dedicated `world-<device>` Tailscale node and clear its state
    Logout,
}

#[derive(Subcommand)]
enum HostsCmd {
    /// List configured hosts
    List,
    /// Add or update a host label (e.g. `world hosts add macbook my-macbook-pro`)
    Add {
        label: String,
        endpoint: String,
        /// Make this host the default target when -S is omitted
        #[arg(long)]
        default: bool,
    },
    /// Remove a saved host label
    Remove { label: String },
    /// Set or clear the default host (`world hosts default macbook` or `world hosts default local`)
    Default { label: String },
    /// Check reachability of all configured hosts
    Check,
    /// Discover devices on your Tailscale network and probe for live World servers
    Discover {
        /// Automatically add reachable Tailscale World servers to hosts.json
        #[arg(long)]
        add: bool,
    },
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    if let Some(ref disp) = cli.display {
        if !disp.trim().is_empty() {
            // Propagate to Client::resolve so every CUA / shell / MCP command honors -D/--display uniformly.
            unsafe { std::env::set_var("WORLD_DISPLAY", disp.trim()) };
        }
    }
    ui::set_color(if cli.json { ui::ColorChoice::Never } else { cli.color });
    let timeout = Duration::from_secs(cli.timeout.clamp(1, 120));
    let autostart = !cli.no_autostart;

    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            ui::print_error(&e.into());
            std::process::exit(1);
        }
    };
    if let Err(err) = rt.block_on(run_cli(cli, timeout, autostart)) {
        ui::print_error(&err);
        std::process::exit(1);
    }
}

async fn run_cli(cli: Cli, timeout: Duration, autostart: bool) -> Result<()> {
    // Ultra-fast (< 0.2 ms) cached version notice for interactive CLI commands.
    // Skipped for MCP, foreground server, JSON mode, non-TTY, or WORLD_AUTO_UPDATE=0.
    let skip_update_notice = matches!(
        cli.cmd.as_ref(),
        Command::Mcp { .. }
            | Command::Update { .. }
            | Command::Skill { .. }
            | Command::Server { cmd: ServerCmd::Run { .. } }
    );
    if !skip_update_notice {
        update::maybe_notify_update(cli.json);
    }

    match *cli.cmd {
        Command::Update { check, version, force, no_app, app_only, check_background } => {
            if check_background {
                update::run_background_check();
                return Ok(());
            }
            update::run_update(check, version, force, !no_app, app_only, cli.json)
        }
        Command::Skill { cmd } => skill::handle_skill(cmd, cli.json),
        Command::Doctor => cli::doctor_cmd::handle_doctor(cli.server.as_deref(), cli.json).await,
        Command::Setup { connect_all, yes } => {
            cli::doctor_cmd::handle_setup(connect_all, yes, cli.server.as_deref(), cli.json).await
        }
        Command::Mcp { with_fs } => mcp::run_stdio(cli.server, timeout, autostart, with_fs).await,
        Command::Server { cmd } => handle_server(cmd, cli.server.as_deref(), timeout, cli.json).await,
        Command::Hosts { cmd } => handle_hosts(cmd.unwrap_or(HostsCmd::List), cli.json).await,
        Command::Do { steps, then, coord_space, dry_run, max_width, ax_limit, out } => {
            cli::do_cmd::handle_do(
                cli::do_cmd::DoArgs { steps, then, coord_space, dry_run, max_width, ax_limit, out },
                cli.server.as_deref(),
                timeout,
                autostart,
                cli.json,
            )
            .await
        }
        Command::Fs { cmd } => {
            cli::fs_cmd::handle_fs(*cmd, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Web { cmd } => {
            cli::web_cmd::handle_web(*cmd, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Events { cmd } => {
            handle_events(
                cmd.unwrap_or(EventsCmd::Watch {
                    kinds: vec![],
                    where_filters: vec![],
                    since: None,
                    max: None,
                    once: false,
                }),
                cli.server.as_deref(),
                timeout,
                autostart,
                cli.json,
            )
            .await
        }
        Command::Mod { cmd } => {
            handle_mod(cmd.unwrap_or(ModCmd::List), cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::App { url_only } => {
            handle_app(url_only, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Apps { cmd } => {
            handle_apps(cmd.unwrap_or(AppsCmd::List), cli.json)
        }
        Command::Webhook { cmd } => {
            handle_webhook(cmd.unwrap_or(WebhookCmd::List), cli.json)
        }
        Command::Approve { action, app, detail, timeout_secs, no_wait } => {
            handle_approve(action, app, detail, timeout_secs, no_wait, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Captures { limit, id, host } => {
            handle_captures(limit, id, host, cli.json)
        }
        Command::BrowserFetch { url, method, body, headers, host_match, timeout_ms } => {
            handle_browser_fetch(url, method, body, headers, host_match, timeout_ms, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Config { cmd } => handle_config(cmd, cli.json),
        Command::Activity { cmd } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            cli::activity_cmd::handle_activity(&c, cmd, cli.json).await
        }
        Command::Displays { cmd } => handle_displays(cmd, cli.server.as_deref(), timeout, autostart, cli.json).await,
        Command::Widgets { cmd } => handle_widgets(cmd, cli.server.as_deref(), timeout, autostart, cli.json).await,
        Command::Notify { title, body, widget, target, silent, dedupe_key } => {
            if title == "devices" && body.is_none() {
                cli::notify_cmd::handle_notify_devices(
                    cli.server.as_deref(),
                    timeout,
                    autostart,
                    cli.json,
                )
                .await
            } else {
                let body = body.unwrap_or_default();
                cli::notify_cmd::handle_notify(
                    cli::notify_cmd::NotifyArgs {
                        title,
                        body,
                        widget,
                        target,
                        silent,
                        dedupe_key,
                    },
                    cli.server.as_deref(),
                    timeout,
                    autostart,
                    cli.json,
                )
                .await
            }
        }
        Command::Pair { url, name, no_qr } => {
            handle_pair(url, name, no_qr, cli.server.as_deref(), timeout, autostart, cli.json).await
        }
        Command::Status => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let st = c.status().await?;
            print_status(&c, &st, cli.json)?;
            Ok(())
        }
        Command::See { out, max_width, quality, format, region, windows, cursor, ax, ax_limit } => {
            let region = region.as_deref().map(parse_region).transpose()?;
            let fmt = parse_image_format(format.as_deref(), out.as_ref())?;
            let ax_mode = parse_ax_mode_flag(ax.as_deref())?;
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.see(&SeeRequest { max_width, quality, format: fmt, region, windows, cursor, ax: ax_mode, ax_limit }).await?;
            let path = save_image(&resp.jpeg_b64, resp.format, out)?;
            if cli.json {
                let mut v = serde_json::to_value(&resp)?;
                if let Some(obj) = v.as_object_mut() {
                    obj.remove("jpeg_b64");
                    obj.insert("image_path".into(), serde_json::Value::String(path.display().to_string()));
                }
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let fmt_label = match resp.format {
                    ImageFormatKind::Png => "PNG",
                    ImageFormatKind::Jpeg => "JPEG",
                };
                ui::kv(
                    "image",
                    &format!(
                        "{} {}",
                        ui::cyan(&path.display().to_string()),
                        ui::dim(&format!(
                            "({}x{} {fmt_label} · coords 0..{}×0..{} · {}ms)",
                            resp.width, resp.height, resp.screen.0, resp.screen.1, resp.elapsed_ms
                        ))
                    ),
                );
                ui::kv("active", &fmt_active(&resp.active));
                ui::kv("pointer", &fmt_pointer(&resp.pointer));
                if !resp.windows.is_empty() {
                    ui::kv("windows", &ui::dim(&format!("{}", resp.windows.len())));
                    for w in &resp.windows {
                        let mark = if w.active { ui::bold_cyan("●") } else { ui::dim("·") };
                        let app_s = if w.active { ui::bold(&format!("{:<20}", truncate(&w.app, 20))) } else { ui::cyan(&format!("{:<20}", truncate(&w.app, 20))) };
                        let bounds = ui::dim(&format!("{}x{}@{},{}", w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y));
                        println!("  {mark} {:<8} {app_s} {:<44} {bounds}", ui::dim(&w.id.to_string()), truncate(&w.title, 44));
                    }
                }
            }
            Ok(())
        }
        Command::Windows => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.windows().await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                ui::kv("screen", &format!("{}×{}", resp.screen.0, resp.screen.1));
                ui::kv("active", &fmt_active(&resp.active));
                ui::kv("pointer", &fmt_pointer(&resp.pointer));
                if !resp.windows.is_empty() {
                    println!();
                    println!(
                        "  {} {:<8} {:<20} {:<48} {}",
                        " ",
                        ui::dim("ID"),
                        ui::dim("APP"),
                        ui::dim("TITLE"),
                        ui::dim("BOUNDS")
                    );
                    for w in &resp.windows {
                        let mark = if w.active { ui::bold_cyan("●") } else { ui::dim("·") };
                        let id_s = ui::dim(&format!("{:<8}", w.id));
                        let app_raw = format!("{:<20}", truncate(&w.app, 20));
                        let app_s = if w.active { ui::bold(&app_raw) } else { ui::cyan(&app_raw) };
                        let title_s = format!("{:<48}", truncate(&w.title, 48));
                        let bounds = ui::dim(&format!("{}x{}@{},{}", w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y));
                        println!("  {mark} {id_s} {app_s} {title_s} {bounds}");
                    }
                }
            }
            Ok(())
        }
        Command::Sh { command, cwd, timeout_ms } => {
            let cmd_str = match command {
                Some(s) if s != "-" => s,
                _ => {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                }
            };
            let req_timeout = Duration::from_millis(timeout_ms.clamp(1000, 300_000) + 5000);
            let c = Client::resolve(cli.server.as_deref(), timeout.max(req_timeout), autostart).await?;
            let resp = c.exec(&ExecRequest { command: cmd_str, cwd, timeout_ms, stdin: None }).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                if !resp.stdout.is_empty() {
                    print!("{}", resp.stdout);
                }
                if !resp.stderr.is_empty() {
                    eprint!("{}", resp.stderr);
                }
            }
            if !resp.ok {
                std::process::exit(if resp.exit_code > 0 { resp.exit_code } else { 1 });
            }
            Ok(())
        }
        Command::Push { local, remote } => {
            let bytes = std::fs::read(&local)
                .with_context(|| format!("failed to read local file {}", local.display()))?;
            ensure!(
                bytes.len() <= MAX_TRANSFER_BYTES,
                "local file {} exceeds {} MiB transfer limit",
                local.display(),
                MAX_TRANSFER_BYTES / (1024 * 1024)
            );
            let mode = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::metadata(&local).ok().map(|m| m.permissions().mode() & 0o777)
                }
                #[cfg(not(unix))]
                { None }
            };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path: remote,
                    data_b64: B64.encode(&bytes),
                    mkdirs: true,
                    mode,
                })
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("pushed {} -> {} ({} bytes)", local.display(), resp.path, resp.size);
            }
            Ok(())
        }
        Command::Pull { remote, local } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.fs_read(&FileReadRequest { path: remote.clone() }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let dst = match local {
                Some(p) => p,
                None => {
                    let name = std::path::Path::new(&resp.path)
                        .file_name()
                        .context("cannot infer local filename")?;
                    PathBuf::from(name)
                }
            };
            if let Some(parent) = dst.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::write(&dst, &bytes)?;
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "remote": resp.path,
                        "local": dst.display().to_string(),
                        "size": resp.size,
                    }))?
                );
            } else {
                println!("pulled {} -> {} ({} bytes)", resp.path, dst.display(), resp.size);
            }
            Ok(())
        }
        Command::Write { remote, content, mode } => {
            let text = match content {
                Some(s) => s,
                None => {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                }
            };
            let bytes = text.as_bytes();
            ensure!(
                bytes.len() <= MAX_TRANSFER_BYTES,
                "content exceeds {} MiB transfer limit",
                MAX_TRANSFER_BYTES / (1024 * 1024)
            );
            let parsed_mode = match mode {
                Some(m) => Some(u32::from_str_radix(m.trim_start_matches("0o"), 8).context("invalid octal --mode")?),
                None => None,
            };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .fs_write(&FileWriteRequest {
                    path: remote,
                    data_b64: B64.encode(bytes),
                    mkdirs: true,
                    mode: parsed_mode,
                })
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("wrote {} ({} bytes)", resp.path, resp.size);
            }
            Ok(())
        }
        Command::Read { remote } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.fs_read(&FileReadRequest { path: remote }).await?;
            let bytes = B64.decode(&resp.data_b64).context("invalid base64 from server")?;
            let content = String::from_utf8_lossy(&bytes).into_owned();
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "path": resp.path,
                        "size": resp.size,
                        "content": content,
                    }))?
                );
            } else {
                print!("{content}");
            }
            Ok(())
        }
        Command::Use { label } => handle_hosts(HostsCmd::Default { label }, cli.json).await,
        Command::Open { target, wait, app, timeout_ms, settle, see, max_width, cursor, out } => {
            if see {
                let mut req = default_run_req(
                    vec![Step::Open { target, wait, app, timeout_ms }],
                    settle,
                    true,
                    out.as_ref(),
                );
                req.max_width = max_width;
                req.cursor = cursor;
                let c = Client::resolve(cli.server.as_deref(), timeout.max(req.estimated_timeout()), autostart).await?;
                let resp = c.run(&req).await?;
                return print_run_outcome(&resp, out, cli.json);
            }
            let open_req = OpenRequest { target, wait, app, timeout_ms };
            let c = Client::resolve(cli.server.as_deref(), timeout.max(open_req.estimated_timeout()), autostart).await?;
            let resp = c.open(&open_req).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("{}", resp["note"].as_str().unwrap_or("ok"));
            }
            Ok(())
        }
        Command::Focus { target, see, max_width, cursor, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let (id, query) = match target.trim().parse::<u32>() {
                Ok(id) => (Some(id), None),
                Err(_) => (None, Some(target)),
            };
            if see {
                let mut req = default_run_req(vec![Step::Focus { id, query }], 250, true, out.as_ref());
                req.max_width = max_width;
                req.cursor = cursor;
                let resp = c.run(&req).await?;
                return print_run_outcome(&resp, out, cli.json);
            }
            let resp = c.focus(&FocusRequest { id, query }).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("active: {}", fmt_active(&resp.active));
            }
            Ok(())
        }
        Command::Click { x, y, right, middle, double, triple, count, gap, modifiers, coord_space, settle, see, cursor, out } => {
            let button = if right { 3 } else if middle { 2 } else { 1 };
            let clicks = if triple { 3 } else if double { 2 } else { 1 };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let mut req = default_run_req(
                vec![Step::Click { x: Some(x), y: Some(y), text: None, id: None, window: None, button, clicks, count, gap_ms: gap, modifiers }],
                settle,
                see,
                out.as_ref(),
            );
            req.cursor = cursor;
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Move { x, y, coord_space, instant } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let mut req = default_run_req(vec![Step::Move { x, y, instant }], 0, false, None);
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, None, cli.json)
        }
        Command::Drag { x1, y1, x2, y2, right, ms, count, gap, modifiers, coord_space, settle, see, cursor, out } => {
            let button = if right { 3 } else { 1 };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let mut req = default_run_req(
                vec![Step::Drag { x1, y1, x2, y2, button, ms, count, gap_ms: gap, modifiers }],
                settle,
                see,
                out.as_ref(),
            );
            req.cursor = cursor;
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Scroll { x, y, dy, dx, modifiers, coord_space, settle, see, cursor, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let mut req = default_run_req(
                vec![Step::Scroll { x: Some(x), y: Some(y), dx, dy, modifiers }],
                settle,
                see,
                out.as_ref(),
            );
            req.cursor = cursor;
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Key { combo, count, settle, see, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::Key { combo, count }], settle, see, out.as_ref()))
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::KeyHold { key, ms } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::KeyHold { key, ms }], 0, false, None))
                .await?;
            print_run_outcome(&resp, None, cli.json)
        }
        Command::Type { text, enter, settle, see, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::Type { text, enter }], settle, see, out.as_ref()))
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Paste { text, enter, settle, see, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&default_run_req(vec![Step::Paste { text, enter }], settle, see, out.as_ref()))
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Clipboard { set } => {
            let is_set = set.is_some();
            let text = match set {
                Some(s) if s == "-" => {
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf)?;
                    Some(buf)
                }
                other => other,
            };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.clipboard(&ClipboardRequest { text }).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else if is_set {
                println!("clipboard set ({} bytes)", resp.size);
            } else if resp.text.ends_with('\n') || resp.text.is_empty() {
                print!("{}", resp.text);
            } else {
                println!("{}", resp.text);
            }
            Ok(())
        }
        Command::Ax { query, press, window, at, coord_space, limit, text } => {
            let at = at.as_deref().map(parse_point).transpose()?;
            let (space, cw, ch) = match coord_space.as_deref() {
                Some(cs) => parse_coord_space_flag(cs)?,
                None => (CoordSpace::Screen, None, None),
            };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.ax(&AxRequest { query, press, window, at, coord_space: space, coord_width: cw, coord_height: ch, limit, text }).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("active: {}", fmt_active(&resp.active));
                if let Some(u) = &resp.page_url {
                    println!("url:    {u}");
                }
                if let Some(t) = &resp.page_title {
                    println!("title:  {t}");
                }
                if let Some(note) = &resp.note {
                    println!("note:   {note}");
                }
                if let Some(pressed) = resp.pressed {
                    println!("pressed: {pressed}");
                } else {
                    for ctrl in &resp.controls {
                        let b = ctrl
                            .bounds
                            .map(|r| format!("{}x{}@{},{}", r.w, r.h, r.x, r.y))
                            .unwrap_or_else(|| "-".into());
                        let state = if !ctrl.enabled {
                            " [disabled]"
                        } else if ctrl.focused {
                            " [focused]"
                        } else {
                            ""
                        };
                        let sel = ctrl
                            .selector
                            .as_deref()
                            .map(|s| format!("  sel={s}"))
                            .unwrap_or_default();
                        println!(
                            "  {}  {:<20} {:<40} {}{}{}",
                            ctrl.id,
                            truncate(&ctrl.role, 20),
                            truncate(&ctrl.name, 40),
                            b,
                            state,
                            sel
                        );
                    }
                    if let Some(pt) = &resp.page_text {
                        println!("--- page_text ---\n{pt}");
                    }
                }
            }
            Ok(())
        }
        Command::Run {
            input,
            steps: inline_json,
            step: dsl_steps,
            coord_space,
            settle,
            expect_window,
            expect_app,
            yield_human_ms,
            continue_on_error,
            region,
            max_width,
            format,
            see,
            cursor,
            out,
            ax,
            ax_limit,
        } => {
            let mut req: RunRequest = if !dsl_steps.is_empty() {
                let parsed: Vec<Step> = dsl_steps
                    .iter()
                    .map(|s| parse_step_dsl(s))
                    .collect::<Result<_>>()?;
                default_run_req(parsed, 300, false, out.as_ref())
            } else {
                let raw = if let Some(j) = inline_json {
                    j
                } else if input == "-" {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                } else {
                    std::fs::read_to_string(&input)
                        .with_context(|| format!("failed to read batch file {input:?}"))?
                };
                let trimmed = raw.trim_start();
                if trimmed.starts_with('{') {
                    serde_json::from_str::<RunRequest>(trimmed)
                        .context("invalid RunRequest JSON object")?
                } else if trimmed.starts_with('[') {
                    let steps: Vec<Step> = types::parse_steps_json(trimmed)
                        .context("invalid JSON array of steps")?;
                    default_run_req(steps, 300, false, out.as_ref())
                } else {
                    bail!("input must be a JSON object ({{steps:[...]}}) or JSON array ([...])");
                }
            };
            if let Some(cs) = coord_space.as_deref() {
                let (space, cw, ch) = parse_coord_space_flag(cs)?;
                req.coord_space = space;
                req.coord_width = cw;
                req.coord_height = ch;
            }
            if let Some(s) = settle { req.settle_ms = s; }
            if let Some(w) = expect_window { req.expect_window = Some(w); }
            if let Some(a) = expect_app { req.expect_app = Some(a); }
            if let Some(y) = yield_human_ms { req.yield_human_ms = Some(y); }
            if continue_on_error { req.continue_on_error = true; }
            if let Some(r) = region.as_deref() { req.region = Some(parse_region(r)?); }
            if max_width != 1024 { req.max_width = max_width; }
            if format.is_some() || out.as_ref().is_some_and(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png"))) {
                req.format = parse_image_format(format.as_deref(), out.as_ref())?;
            }
            if see { req.see = true; }
            if cursor { req.cursor = true; }
            let ax_mode = parse_ax_mode_flag(ax.as_deref())?;
            if ax_mode.is_enabled() { req.ax = ax_mode; }
            if ax_limit.is_some() { req.ax_limit = ax_limit; }
            let req_timeout = timeout.max(req.estimated_timeout());
            let c = Client::resolve(cli.server.as_deref(), req_timeout, autostart).await?;
            let resp = c.run(&req).await?;
            print_run_outcome(&resp, out, cli.json)
        }
    }
}

fn print_status(client: &Client, st: &StatusResponse, json_mode: bool) -> Result<()> {
    if json_mode {
        println!("{}", serde_json::to_string_pretty(st)?);
        return Ok(());
    }
    // Apple HIG-inspired status: one crisp header, 3–4 scannable facts, one clear action only if needed.
    // Full telemetry (pointer, pid, open_apps, unix path) stays in --json for agents and scripts.
    let dot = if st.tailscale_auth_url.is_some() {
        ui::yellow("◐")
    } else {
        ui::green("●")
    };
    let clean_host = st.hostname.strip_suffix(".local").unwrap_or(&st.hostname);
    let subtitle = format!("{} · v{} · {}×{}", st.platform, st.version, st.screen.0, st.screen.1);
    ui::header(&dot, clean_host, &subtitle);

    if let Some(dns) = &st.tailscale_dns {
        let url_disp = st.tailscale_url.as_deref().unwrap_or(dns);
        ui::kv("Tailscale", &format!("{}  {}", ui::bold_cyan(url_disp), ui::dim(st.tailscale_ip.as_deref().unwrap_or(""))));
    } else if let Some(auth_url) = &st.tailscale_auth_url {
        ui::kv("Tailscale", &ui::yellow("Waiting for approval"));
        ui::kv("Approve", &ui::bold_cyan(auth_url));
    } else {
        ui::kv("Tailscale", &ui::dim("Off  (local only)"));
    }

    let perms_str = if st.screen_recording && st.accessibility {
        format!("{} All granted", ui::green("✓"))
    } else {
        format!(
            "{}   {}",
            ui::flag("Screen", st.screen_recording),
            ui::flag("Accessibility", st.accessibility),
        )
    };
    ui::kv("Access", &perms_str);

    if let Some(w) = &st.active {
        if !w.app.is_empty() {
            let active_disp = if w.title.is_empty() || w.title == w.app {
                w.app.clone()
            } else {
                format!("{}  {}", w.app, ui::dim(&w.title))
            };
            ui::kv("Active", &active_disp);
        }
    }

    if !client.display_endpoint().starts_with("unix://") {
        ui::kv("Target", &ui::dim(&client.display_endpoint()));
    }

    // Single contextual next step — never two competing hints
    if let Some(auth_url) = &st.tailscale_auth_url {
        println!();
        ui::next_step(
            &format!("Open {} to approve this device on your tailnet", ui::bold_cyan(auth_url)),
            "",
        );
    } else if st.platform == "macos" && (!st.screen_recording || !st.accessibility) {
        println!();
        ui::next_step(
            &format!("Open {} to grant Screen & Accessibility in one click", ui::bold("World.app")),
            "",
        );
    }
    Ok(())
}

async fn handle_server(cmd: ServerCmd, server_arg: Option<&str>, timeout: Duration, json_mode: bool) -> Result<()> {
    match cmd {
        ServerCmd::Run {
            tailscale,
            tailscale_mode,
            tailscale_hostname,
            tailscale_auth_key_file,
            tailscale_allow_members,
            no_exec,
            no_prompt,
            port,
            socket,
            display,
        } => {
            let mode = TailscaleMode::parse(&tailscale_mode)?;
            let auth_key = read_auth_key(tailscale_auth_key_file)?;
            server::run_foreground(server::ServeOptions {
                socket,
                tailscale,
                tailscale_mode: mode,
                tailscale_hostname,
                tailscale_auth_key: auth_key,
                port,
                allow_members: tailscale_allow_members,
                no_exec,
                no_prompt,
                display,
            })
            .await
        }
        ServerCmd::Start {
            tailscale,
            tailscale_mode,
            tailscale_hostname,
            tailscale_auth_key_file,
            tailscale_allow_members,
            no_exec,
            no_prompt,
            port,
            display,
        } => {
            let mode = TailscaleMode::parse(&tailscale_mode)?;
            let auth_key = read_auth_key(tailscale_auth_key_file)?;
            let sock = server::start_background(server::ServeOptions {
                socket: None,
                tailscale,
                tailscale_mode: mode,
                tailscale_hostname,
                tailscale_auth_key: auth_key,
                port,
                allow_members: tailscale_allow_members,
                no_exec,
                no_prompt,
                display,
            })
            .await?;
            let cli = Client::local();
            let st = cli.status().await?;
            let _ = sock;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                print_status(&cli, &st, false)?;
            }
            Ok(())
        }
        ServerCmd::Stop => {
            let stopped = server::stop_background()?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "stopped": stopped }));
            } else if stopped {
                ui::ok_line("stopped local world server");
            } else {
                println!("{}", ui::dim("no detached local world server was running"));
            }
            Ok(())
        }
        ServerCmd::Status => {
            let c = Client::resolve(server_arg, timeout, false).await?;
            let st = c.status().await?;
            print_status(&c, &st, json_mode)
        }
        ServerCmd::Logs { lines } => {
            let path = config::default_log_path();
            if !path.is_file() {
                println!("no log file at {}", path.display());
                return Ok(());
            }
            let raw = std::fs::read_to_string(&path)?;
            let all: Vec<&str> = raw.lines().collect();
            let start = all.len().saturating_sub(lines);
            for line in &all[start..] {
                println!("{line}");
            }
            Ok(())
        }
        ServerCmd::Install {
            tailscale,
            local_only,
            tailscale_mode,
            tailscale_hostname,
            tailscale_allow_members,
            no_exec,
            no_prompt,
            port,
        } => {
            let use_ts = tailscale && !local_only;
            let mode = TailscaleMode::parse(&tailscale_mode)?;
            let msg = server::install_service(
                use_ts,
                mode,
                tailscale_hostname.as_deref(),
                port,
                tailscale_allow_members,
                no_exec,
                no_prompt,
            )?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "message": msg, "tailscale": use_ts }));
            } else {
                println!("{msg}");
                #[cfg(target_os = "macos")]
                if !no_prompt {
                    let cli = Client::local();
                    for _ in 0..20 {
                        if let Ok(st) = cli.status().await {
                            if !st.screen_recording || !st.accessibility {
                                println!("permissions: screen_recording={} accessibility={}", st.screen_recording, st.accessibility);
                                println!("hint:        macOS permission prompts triggered for the LaunchAgent — approve in System Settings -> Privacy & Security.");
                            }
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
            Ok(())
        }
        ServerCmd::Uninstall => {
            let msg = server::uninstall_service()?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "message": msg }));
            } else {
                ui::ok_line(&msg);
            }
            Ok(())
        }
        ServerCmd::Tailscale { cmd } => {
            let sub = cmd.unwrap_or(ServerTailscaleCmd::Status);
            match sub {
                ServerTailscaleCmd::Status => {
                    let c = Client::resolve(server_arg, timeout, false).await?;
                    let st = c.status().await?;
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "ok": true,
                                "dns": st.tailscale_dns,
                                "ip": st.tailscale_ip,
                                "mode": st.tailscale_mode,
                                "url": st.tailscale_url,
                                "auth_url": st.tailscale_auth_url,
                                "auth_mode": st.auth_mode,
                            }))?
                        );
                    } else if let Some(dns) = &st.tailscale_dns {
                        ui::header(&ui::green("●"), dns, st.tailscale_ip.as_deref().unwrap_or(""));
                        if let Some(url) = &st.tailscale_url {
                            ui::kv("Dashboard", &ui::cyan(url));
                        }
                        if let Some(mode) = &st.tailscale_mode {
                            ui::kv("Mode", &ui::dim(mode));
                        }
                    } else if let Some(auth_url) = &st.tailscale_auth_url {
                        ui::header(&ui::yellow("◐"), "Tailscale sign-in required", "");
                        ui::kv("Approve", &ui::bold_cyan(auth_url));
                        println!();
                        ui::next_step("Open the link above once — World connects automatically", "");
                    } else {
                        ui::header(&ui::dim("○"), "Tailscale off", "local only");
                        println!();
                        ui::next_step(&format!("Run {}", ui::cyan("world server tailscale on")), "");
                    }
                    Ok(())
                }
                ServerTailscaleCmd::On { hostname, mode, auth_key_file, allow_members, no_prompt, port } => {
                    let parsed_mode = TailscaleMode::parse(&mode)?;
                    let auth_key = read_auth_key(auth_key_file)?;
                    let _sock = server::start_background(server::ServeOptions {
                        socket: None,
                        tailscale: true,
                        tailscale_mode: parsed_mode,
                        tailscale_hostname: hostname,
                        tailscale_auth_key: auth_key,
                        port,
                        allow_members,
                        no_exec: false,
                        no_prompt,
                        display: None,
                    })
                    .await?;
                    let cli = Client::local();
                    let st = cli.status().await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else if let Some(auth_url) = &st.tailscale_auth_url {
                        // Interactive approval flow: show the link front and center, wait up to 90s on a TTY so approval feels seamless!
                        ui::header(&ui::yellow("◐"), "Approve this device on Tailscale", "");
                        ui::kv("Link", &ui::bold_cyan(auth_url));
                        println!();
                        if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                            use std::io::Write;
                            print!("  {} Waiting for approval… ", ui::dim("→"));
                            let _ = std::io::stdout().flush();
                            let mut approved = None;
                            for _ in 0..90 {
                                tokio::time::sleep(Duration::from_secs(1)).await;
                                if let Ok(next) = cli.status().await {
                                    if next.tailscale_dns.is_some() {
                                        approved = Some(next);
                                        break;
                                    }
                                }
                            }
                            if let Some(done) = approved {
                                println!("{}", ui::green("connected"));
                                println!();
                                print_status(&cli, &done, false)?;
                            } else {
                                println!("{}", ui::dim("still pending (continues in background)"));
                                ui::next_step(&format!("Check later with {}", ui::cyan("world status")), "");
                            }
                        } else {
                            ui::next_step("Open the link above once — World connects automatically", "");
                        }
                    } else {
                        print_status(&cli, &st, false)?;
                    }
                    Ok(())
                }
                ServerTailscaleCmd::Off => {
                    let _sock = server::start_background(server::ServeOptions {
                        socket: None,
                        tailscale: false,
                        tailscale_mode: TailscaleMode::Host,
                        tailscale_hostname: None,
                        tailscale_auth_key: None,
                        port: DEFAULT_PORT,
                        allow_members: false,
                        no_exec: false,
                        no_prompt: true,
                        display: None,
                    })
                    .await?;
                    if json_mode {
                        println!("{}", serde_json::json!({ "ok": true, "tailscale": false }));
                    } else {
                        ui::ok_line("tailscale disabled (local Unix socket still running)");
                    }
                    Ok(())
                }
                ServerTailscaleCmd::Rename { name } => {
                    let clean = tailscale::rename_managed_node(&config::state_dir(), &name).await?;
                    if json_mode {
                        println!("{}", serde_json::json!({ "ok": true, "hostname": clean }));
                    } else {
                        ui::ok_line(&format!("renamed Tailscale node to {}", ui::bold_cyan(&clean)));
                    }
                    Ok(())
                }
                ServerTailscaleCmd::Logout => {
                    tailscale::logout_managed_node(&config::state_dir()).await?;
                    let _ = server::start_background(server::ServeOptions {
                        socket: None,
                        tailscale: false,
                        tailscale_mode: TailscaleMode::Host,
                        tailscale_hostname: None,
                        tailscale_auth_key: None,
                        port: DEFAULT_PORT,
                        allow_members: false,
                        no_exec: false,
                        no_prompt: true,
                        display: None,
                    })
                    .await;
                    if json_mode {
                        println!("{}", serde_json::json!({ "ok": true, "logged_out": true }));
                    } else {
                        ui::ok_line("logged out managed world-<device> node and cleared tsnet state");
                    }
                    Ok(())
                }
            }
        }
    }
}

async fn handle_hosts(cmd: HostsCmd, json_mode: bool) -> Result<()> {
    match cmd {
        HostsCmd::List => {
            let cfg = config::load_hosts()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&cfg)?);
                return Ok(());
            }
            if cfg.hosts.is_empty() {
                println!("{}", ui::dim("No hosts saved yet."));
                ui::hint_line(&format!("discover Tailscale devices: {}", ui::cyan("world hosts discover")));
                ui::hint_line(&format!("or add one directly:        {}", ui::cyan("world hosts add mbp <tailscale-name>")));
                return Ok(());
            }
            println!("  {} {:<16} {:<36} {}", " ", ui::dim("LABEL"), ui::dim("ENDPOINT"), ui::dim("OS"));
            for (name, h) in &cfg.hosts {
                let is_def = cfg.default.as_deref() == Some(name.as_str());
                let mark = if is_def { ui::bold_cyan("★") } else { ui::dim("·") };
                let lbl_raw = format!("{:<16}", name);
                let lbl = if is_def { ui::bold_cyan(&lbl_raw) } else { ui::cyan(&lbl_raw) };
                let ep = format!("{:<36}", h.endpoint);
                let os = ui::dim(h.os.as_deref().unwrap_or("-"));
                println!("  {mark} {lbl} {ep} {os}");
            }
            Ok(())
        }
        HostsCmd::Add { label, endpoint, default } => {
            ensure!(config::valid_label(&label), "invalid host label {label:?}");
            let mut norm = config::normalize_endpoint(&endpoint)?;
            let mut os = None;
            let mut ts_dns = None;
            if let Some(target) = norm.strip_prefix("tailnet://") {
                let host = target.split(':').next().unwrap_or(target);
                if let Ok((_, Some(peer))) = tailscale::resolve_peer(host).await {
                    os = Some(peer.os);
                    ts_dns = Some(peer.dns_name.clone());
                    if !peer.short_name.is_empty() && !target.contains(':') {
                        norm = format!("tailnet://{}", peer.short_name);
                    }
                }
            }
            let mut cfg = config::load_hosts()?;
            cfg.hosts.insert(
                label.clone(),
                config::HostEntry { endpoint: norm.clone(), os, tailscale_dns: ts_dns },
            );
            if default {
                cfg.default = Some(label.clone());
            }
            config::save_hosts(&cfg)?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "label": label, "endpoint": norm }));
            } else {
                ui::ok_line(&format!("added host {} → {}", ui::bold_cyan(&label), ui::cyan(&norm)));
            }
            Ok(())
        }
        HostsCmd::Remove { label } => {
            let mut cfg = config::load_hosts()?;
            let removed = cfg.hosts.remove(&label).is_some();
            if cfg.default.as_deref() == Some(label.as_str()) {
                cfg.default = None;
            }
            config::save_hosts(&cfg)?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "removed": removed }));
            } else if removed {
                ui::ok_line(&format!("removed host {}", ui::cyan(&label)));
            } else {
                println!("{}", ui::dim(&format!("host {label} not found")));
            }
            Ok(())
        }
        HostsCmd::Default { label } => {
            let mut cfg = config::load_hosts()?;
            if label == "local" || label == "none" || label == "-" {
                cfg.default = None;
                config::save_hosts(&cfg)?;
                ui::ok_line("default target reset to local");
                return Ok(());
            }
            ensure!(cfg.hosts.contains_key(&label), "unknown host {label:?} (add it with 'world hosts add')");
            cfg.default = Some(label.clone());
            config::save_hosts(&cfg)?;
            ui::ok_line(&format!("default host set to {}", ui::bold_cyan(&label)));
            Ok(())
        }
        HostsCmd::Check => {
            let cfg = config::load_hosts()?;
            let mut rows = Vec::new();
            for (name, h) in &cfg.hosts {
                let res = match Client::resolve(Some(&h.endpoint), Duration::from_secs(3), false).await {
                    Ok(c) => match c.status().await {
                        Ok(st) => Ok(st),
                        Err(e) => Err(format!("{e:#}")),
                    },
                    Err(e) => Err(format!("{e:#}")),
                };
                if json_mode {
                    rows.push(serde_json::json!({
                        "label": name,
                        "endpoint": h.endpoint,
                        "reachable": res.is_ok(),
                        "status": res.as_ref().ok(),
                        "error": res.as_ref().err(),
                    }));
                } else {
                    match res {
                        Ok(st) => println!(
                            "  {}  {:<16} {:<32} {} {} {}",
                            ui::dot_ok("ok  "),
                            ui::cyan(name),
                            ui::dim(&h.endpoint),
                            ui::dim(&format!("{} {}×{}", st.platform, st.screen.0, st.screen.1)),
                            ui::flag("ax", st.accessibility),
                            ui::flag("sr", st.screen_recording),
                        ),
                        Err(e) => println!(
                            "  {}  {:<16} {:<32} {}",
                            ui::dot_err("down"),
                            ui::cyan(name),
                            ui::dim(&h.endpoint),
                            ui::red(&truncate(&e, 60))
                        ),
                    }
                }
            }
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            }
            Ok(())
        }
        HostsCmd::Discover { add } => {
            let (me, peers) = tailscale::status(true).await?;
            let owned: Vec<_> = peers.into_iter().filter(|p| p.user_id == me.user_id).collect();
            let mut cfg = config::load_hosts()?;
            let mut results = Vec::new();

            let mut futs = Vec::new();
            for p in owned {
                futs.push(tokio::spawn(async move {
                    let world_st = if p.online {
                        match Client::resolve(Some(&p.ip.to_string()), Duration::from_millis(1500), false).await {
                            Ok(c) => c.status().await.ok(),
                            Err(_) => None,
                        }
                    } else {
                        None
                    };
                    (p, world_st)
                }));
            }
            for f in futs {
                if let Ok((p, st)) = f.await {
                    if add && st.is_some() && !p.short_name.is_empty() {
                        cfg.hosts.entry(p.short_name.clone()).or_insert(config::HostEntry {
                            endpoint: format!("tailnet://{}", p.short_name),
                            os: Some(p.os.clone()),
                            tailscale_dns: Some(p.dns_name.clone()),
                        });
                    }
                    results.push((p, st));
                }
            }
            if add {
                config::save_hosts(&cfg)?;
            }
            if json_mode {
                let out: Vec<_> = results
                    .iter()
                    .map(|(p, st)| serde_json::json!({ "peer": p, "world": st }))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                ui::kv("this device", &format!("{} {}", ui::bold_cyan(&me.dns_name), ui::dim(&format!("({})", me.ip))));
                println!();
                println!(
                    "  {:<9} {:<28} {:<15} {:<8} {}",
                    ui::dim("STATUS"),
                    ui::dim("DEVICE"),
                    ui::dim("IP"),
                    ui::dim("OS"),
                    ui::dim("WORLD")
                );
                for (p, st) in &results {
                    let net = if p.online { ui::dot_ok("online ") } else { ui::dot_off("offline") };
                    let name_raw = format!("{:<28}", truncate(&p.short_name, 28));
                    let name_s = if p.short_name.starts_with("world-") || st.is_some() {
                        ui::bold_cyan(&name_raw)
                    } else if p.online {
                        name_raw
                    } else {
                        ui::dim(&name_raw)
                    };
                    let w = match st {
                        Some(s) => ui::bold_green(&format!("world v{} {}×{}", s.version, s.screen.0, s.screen.1)),
                        None => ui::dim("—"),
                    };
                    println!(
                        "  {net}  {name_s} {:<15} {:<8} {w}",
                        ui::dim(&p.ip.to_string()),
                        ui::dim(&p.os),
                    );
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_set_json_input_and_json_output_are_independent() {
        let payload = r#"{"title":"Agent Status"}"#;
        for (options, output, input) in [
            (vec!["widgets", "set", "agent-status"], false, None),
            (vec!["--json", "widgets", "set", "agent-status"], true, None),
            (vec!["widgets", "set", "agent-status", "--json", payload], false, Some(payload)),
            (vec!["--json", "widgets", "set", "agent-status", "--json", payload], true, Some(payload)),
            (vec!["widgets", "set", "agent-status", "--json-output", "--json", payload], true, Some(payload)),
        ] {
            let cli = Cli::try_parse_from(std::iter::once("world").chain(options)).unwrap();
            assert_eq!(cli.json, output);
            let Command::Widgets { cmd: WidgetsCmd::Set { widget_json, json_output, .. } } = *cli.cmd else {
                panic!("expected widgets set");
            };
            assert_eq!(widget_json.as_deref(), input);
            assert_eq!(json_output, output);
        }
    }

    #[test]
    fn parse_region_ok_and_err() {
        assert_eq!(parse_region("10,20,300,400").unwrap(), Rect { x: 10, y: 20, w: 300, h: 400 });
        assert!(parse_region("10,20,0,100").is_err());
        assert!(parse_region("bad").is_err());
    }

    #[test]
    fn step_json_roundtrip_all_ops() {
        let raw = r#"{
            "expect_window": "Editor",
            "yield_human_ms": 200,
            "settle_ms": 400,
            "see": true,
            "steps": [
                {"op":"open","target":"https://example.com","wait":"Example"},
                {"op":"paste_lines","lines":["alpha","beta"]},
                {"op":"click","x":500,"y":400,"button":"right","count":3,"gap_ms":40},
                {"op":"drag","x1":500,"y1":400,"x2":600,"y2":300,"ms":200,"count":2},
                {"op":"press","query":"Done"},
                {"op":"expect","window":"Editor"},
                {"op":"settle","max_ms":500},
                {"op":"wait","ax":"Save","timeout_ms":3000}
            ]
        }"#;
        let req: RunRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.steps.len(), 8);
        assert_eq!(req.expect_window.as_deref(), Some("Editor"));
        assert_eq!(req.yield_human_ms, Some(200));
    }

    #[test]
    fn forgiving_externally_tagged_steps_parse() {
        // Agents sometimes guess {click: {x, y}} instead of {op: "click", x, y} — accept both!
        let raw = r#"[
            {"click": {"x": 450, "y": 240, "button": "right"}},
            {"paste": {"text": "hello world", "enter": true}},
            {"focus": {"target": "Browser"}},
            {"key": {"combo": "cmd+l"}},
            {"sleep": {"ms": 100}}
        ]"#;
        let steps: Vec<Step> = types::parse_steps_json(raw).unwrap();
        assert_eq!(steps.len(), 5);
        match &steps[0] {
            Step::Click { x: Some(450), y: Some(240), button: 3, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        match &steps[2] {
            Step::Focus { query: Some(t), .. } if t == "Browser" => {}
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn browser_steps() {
        assert!(matches!(parse_step_dsl("press cdp:12").unwrap(),
            Step::Press { id: Some(id), query: None, .. } if id == "cdp:12"));
        let steps: Vec<Step> = serde_json::from_str(r##"[
            {"op":"web_fill","selector":"#field","text":"hi"},
            {"op":"web_click","selector":"#go"},
            {"op":"web_wait","selector":".result"},
            {"op":"web_wait","selector":".other","timeout_ms":700}
        ]"##).unwrap();
        assert!(matches!(&steps[0], Step::WebFill { enter: false, .. }));
        assert!(matches!(&steps[1], Step::WebClick { .. }));
        assert!(matches!(&steps[2], Step::WebWait { timeout_ms: 12_000, .. }));
        assert!(matches!(&steps[3], Step::WebWait { timeout_ms: 700, .. }));
    }

    #[test]
    fn parse_step_dsl_works() {
        match parse_step_dsl("click 520 238 double x2").unwrap() {
            Step::Click { x: Some(520), y: Some(238), clicks: 2, count: 2, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("drag 1260 760 1260 360 350 x3").unwrap() {
            Step::Drag { x1: 1260, y1: 760, x2: 1260, y2: 360, ms: 350, count: 3, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("paste_enter z = sin(x) + cos(y)").unwrap() {
            Step::Paste { text, enter: true } if text == "z = sin(x) + cos(y)" => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("press Settings").unwrap() {
            Step::Press { id: None, query: Some(q), .. } if q == "Settings" => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_step_dsl("press ax-abc123").unwrap() {
            Step::Press { id: Some(id), query: None, .. } if id == "ax-abc123" => {}
            other => panic!("unexpected {other:?}"),
        }
        assert!(parse_step_dsl("bogus 1 2").is_err());
    }

    #[test]
    fn v06_click_by_text_scroll_optional_and_png_format() {
        let raw = r#"[
            {"op": "click", "text": "Submit"},
            {"op": "scroll", "dy": 5}
        ]"#;
        let steps = types::parse_steps_json(raw).unwrap();
        assert_eq!(steps.len(), 2);
        match &steps[0] {
            Step::Click { x: None, y: None, text: Some(t), .. } if t == "Submit" => {}
            other => panic!("unexpected {other:?}"),
        }
        match &steps[1] {
            Step::Scroll { x: None, y: None, dy: 5, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(parse_image_format(None, Some(&PathBuf::from("/tmp/x.png"))).unwrap(), ImageFormatKind::Png);
        assert_eq!(parse_image_format(Some("png"), None).unwrap(), ImageFormatKind::Png);
        assert_eq!(parse_image_format(None, None).unwrap(), ImageFormatKind::Jpeg);
        assert_eq!(parse_point("120,340").unwrap(), (120, 340));
        assert_eq!(parse_coord_space_flag("image").unwrap(), (CoordSpace::Image, None, None));
        assert_eq!(parse_coord_space_flag("screen").unwrap(), (CoordSpace::Screen, None, None));
        assert_eq!(parse_coord_space_flag("1024x768").unwrap(), (CoordSpace::Image, Some(1024), Some(768)));
        assert!(parse_coord_space_flag("0x768").is_err());
        assert!(parse_coord_space_flag("bogus").is_err());
    }
}
