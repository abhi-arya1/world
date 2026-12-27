//! Nested clap subcommand enums (DisplaysCmd, ServerCmd, HostsCmd).
use std::path::PathBuf;

use clap::Subcommand;

use crate::cli;
use crate::types::DEFAULT_PORT;

#[derive(Subcommand)]
pub(crate) enum DisplaysCmd {
    /// List active virtual agent displays
    #[command(name = "ls", alias = "list")]
    List,
    /// Create a new isolated virtual display (Xvfb on Linux, CGVirtualDisplay on macOS)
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
    },
    /// Open a URL or command inside a virtual display
    Open {
        id: String,
        target: String,
    },
    /// Capture a JPEG frame from a virtual display
    Frame {
        id: String,
        #[arg(long, default_value_t = 1280)]
        max_width: u32,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Send raw input directly to a virtual display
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
    /// Human takes over a virtual display (pauses agent mutations with HTTP 423)
    Takeover { id: String },
    /// Hand control of a virtual display back to the agent
    Handback { id: String },
    /// Record a virtual display trajectory + PR proof MP4 (start, stop, status)
    Record {
        #[command(subcommand)]
        cmd: cli::record_cmd::RecordCommand,
    },
    /// Destroy a virtual display and stop its Xvfb / virtual screen
    #[command(name = "rm", alias = "destroy")]
    Destroy { id: String },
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
        /// Serve over Tailscale automatically on login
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
        /// Do not trigger macOS permission dialogs on startup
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
    /// Serve World over your tailnet as a dedicated world-<device> node (or host serve if tailscaled is absent)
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
    /// Rename the dedicated world-<device> Tailscale node
    Rename { name: String },
    /// Sign out the dedicated world-<device> Tailscale node and clear its state
    Logout,
}

#[derive(Subcommand)]
pub(crate) enum HostsCmd {
    /// List configured hosts
    #[command(alias = "ls")]
    List,
    /// Add or update a host label (e.g. world hosts add macbook my-macbook-pro)
    Add {
        label: String,
        endpoint: String,
        /// Make this host the default target when -S is omitted
        #[arg(long)]
        default: bool,
    },
    /// Remove a saved host label
    #[command(alias = "rm")]
    Remove { label: String },
    /// Set or clear the default host (world hosts default macbook or world hosts default local)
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
