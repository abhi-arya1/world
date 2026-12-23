//! Nested clap subcommand enums (WidgetsCmd, DisplaysCmd, ConfigCmd, AppsCmd, etc.).
use std::path::PathBuf;

use clap::Subcommand;

use crate::cli;
use crate::types::{DEFAULT_BRIDGE_PORT, DEFAULT_PORT};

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
        /// Optional max display lifetime (e.g. "30m", "2h", "900s", or "0" for none)
        #[arg(long)]
        ttl: Option<String>,
        /// Optional idle timeout (e.g. "30m", "900s", or "0" for none; default 30m)
        #[arg(long)]
        idle_ttl: Option<String>,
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
pub(crate) enum ServerCmd {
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
pub(crate) enum ServerTailscaleCmd {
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
pub(crate) enum HostsCmd {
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

