//! Top-level clap Cli and Command definitions.
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::{cli, skill, ui};
use super::subcommands::*;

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
pub(crate) struct Cli {
    /// Target host label, Tailscale MagicDNS name, 100.x IP, or unix:// socket (-S / -H / --host / --server)
    #[arg(
        short = 'S',
        long = "server",
        short_alias = 'H',
        visible_alias = "host",
        env = "WORLD_SERVER",
        global = true
    )]
    pub(crate) server: Option<String>,

    /// Target an isolated virtual display ID (e.g. disp-xxxxxx) for all CUA & shell commands
    #[arg(short = 'D', long = "display", env = "WORLD_DISPLAY", global = true)]
    pub(crate) display: Option<String>,

    /// Output machine-readable JSON
    #[arg(long, global = true)]
    pub(crate) json: bool,

    /// Set color output: auto, always, or never
    #[arg(long, value_enum, default_value_t = ui::ColorChoice::Auto, global = true)]
    pub(crate) color: ui::ColorChoice,

    /// Request timeout in seconds
    #[arg(long, default_value_t = 30, global = true)]
    pub(crate) timeout: u64,

    /// Do not autostart a missing local server
    #[arg(long, global = true)]
    pub(crate) no_autostart: bool,

    #[command(subcommand)]
    pub(crate) cmd: Box<Command>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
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
        /// Optional per-notification webhook URL fired when this notification is created
        #[arg(long)]
        webhook: Option<String>,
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

