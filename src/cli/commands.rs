//! Top-level clap Cli and Command definitions.
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::{cli, skill, ui};
use super::subcommands::*;

const TOP_HELP_TEMPLATE: &str = r#"{about-with-newline}
Usage: {usage}

Shell & Files:
  sh          Run a shell command on the target machine
  fs          Read, write, push, or pull files & directories (-r)
  cp          Copy files or directories across machines (world cp -r ./dist mac:~/dist)
  clipboard   Read or set the clipboard on the target machine

Screen & Native Apps:
  see         Capture a screenshot (and interactive UI controls with --ax)
  windows     List open windows, active window, and pointer position
  do          Execute GUI steps ("click 'Sign in'", "fill 'Search' 'hi' --enter")
  open        Open a URL, file path, or installed application natively
  focus       Focus a window by ID or title/app substring
  ax          Inspect or press native UI controls (accessibility tree)
  run         Run a JSON or DSL batch of GUI steps

Offscreen Displays:
  display     Create, control, and record offscreen displays that never steal your cursor

Machines & Setup:
  status      Show target host status, permissions, screen size, and Tailscale identity
  hosts       Manage saved remote hosts and discover World servers on Tailscale
  server      Manage the local or Tailscale background server
  setup       Set up local daemon, macOS permissions, agent skills, and run checks
  doctor      Run fast local diagnostics (binary, server, permissions, agent skills)
  skill       Manage World's built-in agent SKILL.md
  update      Check for or install a new World release from GitHub
  completion  Generate shell completion scripts (bash, zsh, fish, elvish, powershell)

Options:
{options}
{after-help}"#;

#[derive(Parser)]
#[command(
    name = "world",
    version,
    styles = ui::clap_styles(),
    help_template = TOP_HELP_TEMPLATE,
    about = "Give your AI agents access to your Mac and Linux computers — shell, files, native apps, and offscreen displays.",
    after_help = r#"Examples:
  world status                            Check local or remote host status and permissions
  world -S mac sh "xcodebuild ..."        Run a shell command on another machine over Tailscale
  world cp -r ./dist mac:~/dist           Copy files or directories across machines
  world display new --name qa             Create an offscreen display that won't steal your mouse
  world -D disp-a1b2 open https://...     Launch an app or URL inside an offscreen display
  world -D disp-a1b2 see --ax             Screenshot + interactive UI controls
  world -D disp-a1b2 do "click 'Submit'" "wait text:'Done' 5s" --then ax
  world display record start disp-a1b2    Record frames + trace.jsonl (+ MP4 on stop)

Exit codes:
  0  ok    1  error    2  usage/args    3  unreachable/timeout    4  permission denied    5  not found"#
)]
pub(crate) struct Cli {
    /// Target host label, Tailscale DNS name, 100.x IP, or unix:// socket
    #[arg(
        short = 'S',
        long = "server",
        short_alias = 'H',
        visible_alias = "host",
        env = "WORLD_SERVER",
        global = true
    )]
    pub(crate) server: Option<String>,

    /// Target an offscreen display ID (e.g. disp-a1b2c3)
    #[arg(short = 'D', long = "display", env = "WORLD_DISPLAY", global = true)]
    pub(crate) display: Option<String>,

    /// Output machine-readable JSON (including errors)
    #[arg(long, global = true)]
    pub(crate) json: bool,

    /// Suppress non-essential status lines
    #[arg(short = 'q', long, global = true)]
    pub(crate) quiet: bool,

    /// Enable verbose diagnostic logging on stderr
    #[arg(short = 'v', long, global = true)]
    pub(crate) verbose: bool,

    /// Set color output: auto, always, or never
    #[arg(long, value_enum, default_value_t = ui::ColorChoice::Auto, global = true)]
    pub(crate) color: ui::ColorChoice,

    /// Request timeout (e.g. 500ms, 30s, 2m, or plain seconds)
    #[arg(long, default_value = "30s", global = true)]
    pub(crate) timeout: String,

    /// Do not autostart a missing local server
    #[arg(long, global = true)]
    pub(crate) no_autostart: bool,

    #[command(subcommand)]
    pub(crate) cmd: Box<Command>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    // ── Core (Shell, Files, Clipboard) ────────────────────────────────────────
    /// Run a shell command on the target machine
    Sh {
        /// Command to run via the target user's shell
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
        /// Working directory on the target machine (supports ~/...)
        #[arg(long)]
        cwd: Option<String>,
        /// Command timeout (e.g. 30s, 5m, 1000ms)
        #[arg(long = "cmd-timeout")]
        cmd_timeout: Option<String>,
        /// Command timeout in ms (default 30000, max 300000)
        #[arg(long, default_value_t = 30_000, hide = true)]
        timeout_ms: u64,
    },

    /// Read, write, push, or pull files & directories on the target machine
    Fs {
        #[command(subcommand)]
        cmd: Box<cli::fs_cmd::FsCmd>,
    },

    /// Copy files or directories between local and remote machines (scp-style: world cp -r ./dist mac:~/dist)
    Cp {
        /// Source path (prefix remote with ':' or '<host>:', e.g. mac:~/out.log)
        src: String,
        /// Destination path (prefix remote with ':' or '<host>:', e.g. mac:~/dist)
        dst: String,
        /// Recursively copy directories (streaming tar)
        #[arg(short = 'r', long = "recursive")]
        recursive: bool,
    },

    /// Read or set the clipboard on the target machine
    Clipboard {
        /// Text to write to the clipboard (omit to read, or pass '-' for stdin)
        text: Option<String>,
    },

    // ── Native Apps & Screen ──────────────────────────────────────────────────
    /// Capture a screenshot (and optionally interactive UI controls with --ax)
    See {
        /// Output image path (defaults to ~/Temp/world-shots/shot-<ts>.<ext>; .png implies PNG)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Max output image width in pixels (0 = native resolution)
        #[arg(long, default_value_t = 1024)]
        max_width: u32,
        /// JPEG quality (30..95)
        #[arg(long, default_value_t = 78)]
        quality: u8,
        /// Image format: jpeg or png (default jpeg; auto-detected from -o *.png)
        #[arg(long)]
        format: Option<String>,
        /// Crop region as x,y,w,h in desktop coordinates
        #[arg(long)]
        region: Option<String>,
        /// Include full window list in output
        #[arg(long)]
        windows: bool,
        /// Draw a cursor overlay at the current pointer position
        #[arg(long)]
        cursor: bool,
        /// Include interactive UI controls alongside the screenshot
        #[arg(long, num_args = 0..=1, default_missing_value = "full")]
        ax: Option<String>,
        /// Max inline UI controls when --ax is enabled (default 80)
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
        /// Max UI controls when --then ax|both
        #[arg(long)]
        ax_limit: Option<usize>,
        /// Optional output path for screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Open a URL, file path, or installed application natively
    Open {
        /// App name (e.g. "Safari"), URL (https://...), or file path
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

    /// Inspect or press native UI controls (accessibility tree)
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
        /// Include inline UI controls in the response
        #[arg(long, num_args = 0..=1, default_missing_value = "full")]
        ax: Option<String>,
        /// Max inline UI controls
        #[arg(long)]
        ax_limit: Option<usize>,
    },

    // ── Offscreen Displays ────────────────────────────────────────────────────
    /// Create, control, and record offscreen displays that never steal your cursor
    #[command(name = "display", alias = "displays")]
    Displays {
        #[command(subcommand)]
        cmd: DisplaysCmd,
    },

    // ── Machines, Server & Setup ──────────────────────────────────────────────
    /// Show target host status, permissions, screen size, and Tailscale identity
    Status,

    /// Manage saved remote hosts and discover World servers on Tailscale
    #[command(alias = "host")]
    Hosts {
        #[command(subcommand)]
        cmd: Option<HostsCmd>,
    },

    /// Manage the local or Tailscale background server
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },

    /// Set up local daemon, macOS permissions, agent skills, and run checks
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
        /// Only check/request macOS permissions (Accessibility, Screen Recording, Full Disk Access)
        #[arg(long)]
        permissions: bool,
        /// Also install the login daemon service (macOS LaunchAgent / Linux systemd --user)
        #[arg(long)]
        service: bool,
    },

    /// Check and guide macOS permissions (shortcut for `world setup --permissions`)
    #[command(alias = "perms")]
    Permissions {
        /// Accept defaults without prompting
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Run fast local diagnostics (binary, server, permissions, agent skills)
    Doctor,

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
        /// Install a specific release tag (e.g. v0.6.2)
        #[arg(long)]
        version: Option<String>,
        /// Reinstall even if already on the same or newer version
        #[arg(long)]
        force: bool,
        /// Internal background cache refresh
        #[arg(long, hide = true)]
        check_background: bool,
    },

    /// Generate shell completion scripts (bash, zsh, fish, elvish, powershell)
    Completion {
        /// Shell to generate completions for
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },

    // ── Hidden backward-compatibility aliases ─────────────────────────────────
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

    /// Set the default target host (shortcut for world hosts default <LABEL>)
    #[command(hide = true)]
    Use { label: String },
}
