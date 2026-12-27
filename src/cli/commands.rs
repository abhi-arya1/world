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
    about = "Native pure-Rust computer-use & cross-machine CLI daemon for macOS and Linux.",
    after_help = r#"Examples:
  world status                            Show target host screen, permissions, and Tailscale status
  world -S macbook sh "xcodebuild ..."    Run a shell command on another machine over Tailscale
  world -S macbook fs push a.txt ~/a.txt  Copy files across machines
  world display new --name qa             Create an isolated virtual display (Xvfb / CGVirtualDisplay)
  world -D disp-a1b2 open https://...     Launch an app or URL inside a virtual display
  world -D disp-a1b2 see --ax             Screenshot + interactive native AX controls
  world -D disp-a1b2 do "click 'Submit'" "wait text:'Done' 5s" --then ax
  world display record start disp-a1b2    Record frames + trace.jsonl (+ MP4 on stop)"#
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

    /// Target an isolated virtual display ID (e.g. disp-xxxxxx) for CUA & shell commands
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
    /// Show server status, permissions, screen size, and Tailscale identity
    Status,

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
        /// Draw a cursor overlay at the current pointer position on the screenshot
        #[arg(long)]
        cursor: bool,
        /// Include interactive native AX controls alongside the screenshot
        #[arg(long, num_args = 0..=1, default_missing_value = "full")]
        ax: Option<String>,
        /// Max inline AX controls when --ax is enabled (default 80)
        #[arg(long)]
        ax_limit: Option<usize>,
    },

    /// List open windows, active window, and pointer position
    Windows,

    /// Execute one or more GUI steps ("click 'Sign in'", "fill 'Search' 'hi' --enter", "wait text:'Done' 5s")
    Do {
        /// One or more step DSL strings (or JSON step objects)
        steps: Vec<String>,
        /// What to return after steps finish: ax | see | both | none
        #[arg(long, default_value = "none")]
        then: String,
        /// Coordinate space for raw x y clicks: screen (default), image, or WxH
        #[arg(long, default_value = "screen")]
        coord_space: String,
        /// Parse and print steps as JSON without executing them
        #[arg(long)]
        dry_run: bool,
        /// Max image width when --then includes a screenshot
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// Max AX controls when --then ax|both
        #[arg(long)]
        ax_limit: Option<usize>,
        /// Optional output path for screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Run a shell command on the target machine
    Sh {
        /// Command to run via the target user's shell
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
        /// Working directory on the target machine (supports ~/...)
        #[arg(long)]
        cwd: Option<String>,
        /// Command timeout in ms (default 30000, max 300000)
        #[arg(long, default_value_t = 30_000)]
        timeout_ms: u64,
    },

    /// Read, write, push, or pull files on the target machine
    Fs {
        #[command(subcommand)]
        cmd: Box<cli::fs_cmd::FsCmd>,
    },

    /// Read or set the clipboard on the target machine
    Clipboard {
        /// Optional text to write to the clipboard (reads clipboard when omitted)
        text: Option<String>,
    },

    /// Open a URL, file path, or installed application natively (optional --wait & --see)
    Open {
        /// App name (e.g. "Google Chrome"), URL (https://...), or file path
        target: String,
        /// Wait until a window title/app contains this substring
        #[arg(long)]
        wait: Option<String>,
        /// Optional app filter for --wait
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
        /// Draw cursor overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Focus a window by ID or title/app substring
    Focus {
        /// Window ID (decimal) or title/app substring
        target: String,
        /// Capture a fresh screenshot after focusing
        #[arg(long)]
        see: bool,
        /// Max image width for --see screenshot
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// Draw cursor overlay on --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Inspect or press native accessibility controls (macOS AX / Linux AT-SPI2)
    Ax {
        /// Optional substring filter on control name/role/id
        #[arg(long)]
        query: Option<String>,
        /// Press a specific control by ID
        #[arg(long)]
        press: Option<String>,
        /// Target a specific window ID
        #[arg(long)]
        window: Option<u32>,
        /// Hit-test controls containing point x,y
        #[arg(long)]
        at: Option<String>,
        /// Coordinate space for --at: screen (default), image, or WxH
        #[arg(long)]
        coord_space: Option<String>,
        /// Max controls to return
        #[arg(long)]
        limit: Option<usize>,
        /// Also extract visible text from the window
        #[arg(long)]
        text: bool,
    },

    /// Run a JSON or DSL batch of GUI steps
    Run {
        /// Path to JSON batch file, or '-' for stdin
        #[arg(default_value = "-")]
        input: String,
        /// Inline JSON steps array or RunRequest object
        #[arg(long)]
        steps: Option<String>,
        /// Repeatable compact DSL step (e.g. -s "click 500 300" -s "type hello")
        #[arg(short = 's', long = "step")]
        step: Vec<String>,
        /// Coordinate space: screen (default), image, or WxH
        #[arg(long)]
        coord_space: Option<String>,
        /// Post-batch visual settle budget in ms
        #[arg(long)]
        settle: Option<u64>,
        /// Abort input steps if active window title does not match substring
        #[arg(long)]
        expect_window: Option<String>,
        /// Abort input steps if active app name does not match substring
        #[arg(long)]
        expect_app: Option<String>,
        /// Continue executing remaining steps after an error
        #[arg(long)]
        continue_on_error: bool,
        /// Crop region as x,y,w,h for trailing --see
        #[arg(long)]
        region: Option<String>,
        /// Max image width for trailing --see
        #[arg(long)]
        max_width: Option<u32>,
        /// Image format for trailing --see: jpeg or png
        #[arg(long)]
        format: Option<String>,
        /// Capture a screenshot after steps finish
        #[arg(long)]
        see: bool,
        /// Draw cursor overlay on trailing --see screenshot
        #[arg(long)]
        cursor: bool,
        /// Optional path for trailing --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Include inline AX controls in the response
        #[arg(long, num_args = 0..=1, default_missing_value = "full")]
        ax: Option<String>,
        /// Max inline AX controls
        #[arg(long)]
        ax_limit: Option<usize>,
    },

    /// Click at coordinates (x, y)
    #[command(hide = true)]
    Click {
        x: i32,
        y: i32,
        #[arg(long)]
        right: bool,
        #[arg(long)]
        middle: bool,
        #[arg(long)]
        double: bool,
        #[arg(long)]
        triple: bool,
        #[arg(short = 'n', long, default_value_t = 1)]
        count: u8,
        #[arg(long, default_value_t = 60)]
        gap: u64,
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        #[arg(long, default_value_t = 350)]
        settle: u64,
        #[arg(long)]
        coord_space: Option<String>,
        #[arg(long)]
        see: bool,
        #[arg(long)]
        cursor: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Move the cursor to (x, y)
    #[command(hide = true)]
    Move {
        x: i32,
        y: i32,
        #[arg(long)]
        coord_space: Option<String>,
        #[arg(long)]
        instant: bool,
    },

    /// Drag from (x1, y1) to (x2, y2)
    #[command(hide = true)]
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        #[arg(long)]
        right: bool,
        #[arg(long, default_value_t = 240)]
        ms: u32,
        #[arg(short = 'n', long, default_value_t = 1)]
        count: u8,
        #[arg(long, default_value_t = 120)]
        gap: u64,
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        #[arg(long)]
        coord_space: Option<String>,
        #[arg(long, default_value_t = 350)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(long)]
        cursor: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Scroll at (x, y) or current pointer
    #[command(hide = true)]
    Scroll {
        x: i32,
        y: i32,
        dy: i32,
        #[arg(long, default_value_t = 0)]
        dx: i32,
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        #[arg(long)]
        coord_space: Option<String>,
        #[arg(long, default_value_t = 350)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(long)]
        cursor: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Press a key or shortcut combo (e.g. return, cmd+l, ctrl+c)
    #[command(hide = true)]
    Key {
        combo: String,
        #[arg(short = 'n', long, default_value_t = 1)]
        count: u8,
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(long)]
        cursor: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Type text into the focused window
    #[command(hide = true)]
    Type {
        text: String,
        #[arg(long)]
        enter: bool,
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(long)]
        cursor: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Paste text via the clipboard into the focused window
    #[command(hide = true)]
    Paste {
        text: String,
        #[arg(long)]
        enter: bool,
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
        #[arg(long)]
        cursor: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Manage isolated virtual displays (Xvfb on Linux, CGVirtualDisplay on macOS)
    #[command(name = "display", alias = "displays")]
    Displays {
        #[command(subcommand)]
        cmd: DisplaysCmd,
    },

    /// Manage the local/Tailscale World daemon
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },

    /// Manage saved remote hosts and discover World servers on your tailnet
    #[command(alias = "host")]
    Hosts {
        #[command(subcommand)]
        cmd: Option<HostsCmd>,
    },

    /// Set the default target host (shortcut for world hosts default <LABEL>)
    #[command(hide = true)]
    Use { label: String },

    /// Run fast local diagnostics (binary, daemon, world-tsnet, permissions, agent skills)
    Doctor,

    /// Bootstrap local binary, daemon, macOS permissions, agent skills, and run doctor
    Setup {
        /// Install World's skill for all detected agents without prompting
        #[arg(long)]
        connect_all: bool,
        /// Accept defaults without prompting
        #[arg(short = 'y', long)]
        yes: bool,
        /// Skip macOS permission prompts & System Settings check
        #[arg(long)]
        skip_permissions: bool,
        /// Only check/request macOS Screen Recording & Accessibility permissions
        #[arg(long)]
        permissions: bool,
        /// Also install the login daemon service (macOS LaunchAgent / Linux systemd --user)
        #[arg(long)]
        service: bool,
    },

    /// Manage World's built-in agent SKILL.md
    Skill {
        #[command(subcommand)]
        cmd: Option<skill::SkillCmd>,
    },

    /// Check for or install a new World release from GitHub
    Update {
        /// Check whether an update is available without installing
        #[arg(long)]
        check: bool,
        /// Install a specific release tag (e.g. v0.6.0)
        #[arg(long)]
        version: Option<String>,
        /// Reinstall even if already on the same or newer version
        #[arg(long)]
        force: bool,
        /// Internal background cache refresh
        #[arg(long, hide = true)]
        check_background: bool,
    },
}
