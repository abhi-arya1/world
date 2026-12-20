//! World — pure-Rust, model-native computer-use CLI & daemon.
//!
//! Designed like `rex`: one binary serves locally or over Tailscale (owner-only auth via
//! tailscaled LocalAPI / Tailscale Serve / userspace `world-<device>` node), and models drive
//! any macOS or Linux desktop with clean subcommands and single-round-trip batches.
mod client;
mod config;
mod mcp;
mod platform;
mod server;
mod tailscale;
mod types;
mod update;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use clap::{Parser, Subcommand};
use client::Client;
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tailscale::TailscaleMode;
use types::*;

#[derive(Parser)]
#[command(
    name = "world",
    version,
    about = "Native pure-Rust computer-use CLI and daemon for macOS & Linux",
    after_help = r#"Examples:
  world server start --tailscale          Serve over Tailscale (joins as world-<device> when tailscaled exists, else host Tailscale)
  world server start --tailscale --tailscale-mode host   Use host Tailscale directly (zero extra login)
  world server start --tailscale --tailscale-mode serve  Expose via host `tailscale serve` CLI
  world hosts discover                    List your Tailscale devices & live World servers
  world hosts add macbook my-macbook-pro --default
  world -S macbook see                    Capture screenshot + active window + cursor
  world -S macbook open "https://example.com" --wait Example --see
  world -S macbook run --see --coord-space image -s "click 300 180" -s "paste_enter hello world" -s "settle"
  world mcp                               Start stdio MCP server (inline screenshots for Devin/Claude/Codex)
  world -S macbook run --see <<'EOF'
    [{"op":"click","x":520,"y":238},{"op":"paste","text":"hello world","enter":true},{"op":"settle"}]
  EOF"#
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

    /// Output machine-readable JSON
    #[arg(long, global = true)]
    json: bool,

    /// Request timeout in seconds
    #[arg(long, default_value_t = 30, global = true)]
    timeout: u64,

    /// Do not autostart a missing local server
    #[arg(long, global = true)]
    no_autostart: bool,

    #[command(subcommand)]
    cmd: Command,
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

    /// List visible windows and the active window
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
    Push {
        /// Local source file path
        local: PathBuf,
        /// Destination path on the target machine (supports ~/...)
        remote: String,
    },

    /// Copy a file from the target machine to this machine
    Pull {
        /// Source path on the target machine (supports ~/...)
        remote: String,
        /// Local destination file path (defaults to basename in cwd)
        local: Option<PathBuf>,
    },

    /// Write UTF-8 text (from --content or stdin) directly to a file on the target machine (zero bash escaping)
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
    Read {
        /// Source path on the target machine (supports ~/...)
        remote: String,
    },

    /// Set the default target host (shortcut for `world hosts default <LABEL>`; use `local` to clear)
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
    KeyHold {
        key: String,
        ms: u64,
    },

    /// Type text directly as keystrokes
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
    Clipboard {
        /// Text to set into clipboard (omit to read current clipboard; pass '-' to read stdin)
        #[arg(long)]
        set: Option<String>,
    },

    /// Inspect focused (or --window ID) Accessibility controls, hit-test a point (--at x,y), or press by ID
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

    /// Run a batch of steps in ONE round-trip (from JSON stdin/file, --steps JSON, or repeatable -s/--step DSL)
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
        /// Internal hidden flag for non-blocking background cache refresh
        #[arg(long, hide = true)]
        check_background: bool,
    },

    /// Print the built-in agent skill guide (like `rex __internal skill`)
    Skill,

    /// Manage the World server (start, stop, run, status, logs, install, uninstall)
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },

    /// Manage remote hosts over Tailscale (like `rex hosts`)
    Hosts {
        #[command(subcommand)]
        cmd: Option<HostsCmd>,
    },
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

fn read_auth_key(file: Option<PathBuf>) -> Result<Option<String>> {
    if let Some(p) = file {
        let raw = if p.as_os_str() == "-" {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s
        } else {
            std::fs::read_to_string(&p)
                .with_context(|| format!("failed to read auth key file {}", p.display()))?
        };
        let k = raw.trim().to_string();
        ensure!(!k.is_empty(), "auth key file was empty");
        return Ok(Some(k));
    }
    Ok(std::env::var("WORLD_TS_AUTHKEY").ok().filter(|s| !s.trim().is_empty()))
}

fn parse_point(raw: &str) -> Result<(i32, i32)> {
    let nums: Vec<i32> = raw
        .split(',')
        .map(|s| s.trim().parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("expected point as x,y (got {raw:?})"))?;
    ensure!(nums.len() == 2, "expected 2 integers x,y");
    Ok((nums[0], nums[1]))
}

/// Parse --coord-space flag: "screen" | "image" | "WxH" (e.g. "1024x768").
fn parse_coord_space_flag(raw: &str) -> Result<(CoordSpace, Option<u32>, Option<u32>)> {
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "screen" | "logical" => Ok((CoordSpace::Screen, None, None)),
        "image" | "img" => Ok((CoordSpace::Image, None, None)),
        other => {
            if let Some((w, h)) = other.split_once('x') {
                let cw: u32 = w.trim().parse().with_context(|| format!("invalid coord-space width in {raw:?}"))?;
                let ch: u32 = h.trim().parse().with_context(|| format!("invalid coord-space height in {raw:?}"))?;
                ensure!(cw > 0 && ch > 0, "coord-space dimensions must be > 0");
                return Ok((CoordSpace::Image, Some(cw), Some(ch)));
            }
            bail!("invalid --coord-space {raw:?}; expected 'screen', 'image', or 'WxH' (e.g. '1024x768')")
        }
    }
}

fn parse_image_format(fmt: Option<&str>, out: Option<&PathBuf>) -> Result<ImageFormatKind> {
    if let Some(f) = fmt {
        return match f.trim().to_ascii_lowercase().as_str() {
            "jpeg" | "jpg" => Ok(ImageFormatKind::Jpeg),
            "png" => Ok(ImageFormatKind::Png),
            other => bail!("unsupported image format {other:?}; expected 'jpeg' or 'png'"),
        };
    }
    if let Some(p) = out {
        if p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            return Ok(ImageFormatKind::Png);
        }
    }
    Ok(ImageFormatKind::Jpeg)
}

fn parse_region(raw: &str) -> Result<Rect> {
    let nums: Vec<i32> = raw
        .split(',')
        .map(|s| s.trim().parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("expected region as x,y,w,h (got {raw:?})"))?;
    ensure!(nums.len() == 4, "expected 4 integers x,y,w,h");
    let r = Rect { x: nums[0], y: nums[1], w: nums[2], h: nums[3] };
    ensure!(r.is_valid(), "region width and height must be positive");
    Ok(r)
}

/// Parse compact `-s/--step` shorthand into a wire `Step` for ultra-low-token CLI batching.
///
/// Supported forms:
/// - `click X Y [right|middle|double|triple|xN]`
/// - `move X Y [instant]`
/// - `drag X1 Y1 X2 Y2 [MS] [xN]`
/// - `scroll X Y DY [DX]`
/// - `key COMBO [xN]`
/// - `key_hold KEY MS`
/// - `type TEXT` / `type_enter TEXT`
/// - `paste TEXT` / `paste_enter TEXT`
/// - `open TARGET`
/// - `focus ID_OR_QUERY`
/// - `press ID_OR_QUERY`
/// - `expect WINDOW`
/// - `sleep MS`
/// - `settle [MAX_MS]`
/// - `wait WINDOW [TIMEOUT_MS]` / `wait_ax QUERY [TIMEOUT_MS]`
fn parse_step_dsl(raw: &str) -> Result<Step> {
    let s = raw.trim();
    ensure!(!s.is_empty(), "empty --step");
    if s.starts_with('{') {
        return serde_json::from_str(s).with_context(|| format!("invalid JSON --step: {s}"));
    }
    let (op, rest) = match s.split_once(char::is_whitespace) {
        Some((a, b)) => (a.to_ascii_lowercase(), b.trim()),
        None => (s.to_ascii_lowercase(), ""),
    };
    let toks: Vec<&str> = rest.split_whitespace().collect();
    match op.as_str() {
        "click" => {
            ensure!(toks.len() >= 2, "click expects: click X Y [right|middle|double|triple|xN]");
            let x: i32 = toks[0].parse()?;
            let y: i32 = toks[1].parse()?;
            let mut button = 1u8;
            let mut clicks = 1u8;
            let mut count = 1u8;
            let mut modifiers = Vec::new();
            for &t in &toks[2..] {
                let lc = t.to_ascii_lowercase();
                if lc == "right" { button = 3; }
                else if lc == "middle" { button = 2; }
                else if lc == "double" { clicks = 2; }
                else if lc == "triple" { clicks = 3; }
                else if let Some(n) = lc.strip_prefix('x').and_then(|v| v.parse::<u8>().ok()) { count = n; }
                else { modifiers.push(t.to_string()); }
            }
            Ok(Step::Click { x: Some(x), y: Some(y), text: None, id: None, window: None, button, clicks, count, gap_ms: 60, modifiers })
        }
        "move" => {
            ensure!(toks.len() >= 2, "move expects: move X Y [instant]");
            let x: i32 = toks[0].parse()?;
            let y: i32 = toks[1].parse()?;
            let instant = toks.get(2).is_some_and(|t| t.eq_ignore_ascii_case("instant"));
            Ok(Step::Move { x, y, instant })
        }
        "drag" => {
            ensure!(toks.len() >= 4, "drag expects: drag X1 Y1 X2 Y2 [MS] [xN]");
            let x1: i32 = toks[0].parse()?;
            let y1: i32 = toks[1].parse()?;
            let x2: i32 = toks[2].parse()?;
            let y2: i32 = toks[3].parse()?;
            let mut button = 1u8;
            let mut ms = 240u32;
            let mut count = 1u8;
            let mut modifiers = Vec::new();
            for &t in &toks[4..] {
                let lc = t.to_ascii_lowercase();
                if lc == "right" { button = 3; }
                else if let Some(n) = lc.strip_prefix('x').and_then(|v| v.parse::<u8>().ok()) { count = n; }
                else if let Ok(v) = lc.trim_end_matches("ms").parse::<u32>() { ms = v; }
                else { modifiers.push(t.to_string()); }
            }
            Ok(Step::Drag { x1, y1, x2, y2, button, ms, count, gap_ms: 120, modifiers })
        }
        "scroll" => {
            ensure!(toks.len() >= 3, "scroll expects: scroll X Y DY [DX]");
            let x: i32 = toks[0].parse()?;
            let y: i32 = toks[1].parse()?;
            let dy: i32 = toks[2].parse()?;
            let dx: i32 = toks.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
            Ok(Step::Scroll { x: Some(x), y: Some(y), dx, dy, modifiers: Vec::new() })
        }
        "key" => {
            ensure!(!toks.is_empty(), "key expects: key COMBO [xN]");
            let combo = toks[0].to_string();
            let count = toks.get(1)
                .and_then(|t| t.trim_start_matches('x').parse::<u8>().ok())
                .unwrap_or(1);
            Ok(Step::Key { combo, count })
        }
        "key_hold" => {
            ensure!(toks.len() >= 2, "key_hold expects: key_hold KEY MS");
            Ok(Step::KeyHold { key: toks[0].to_string(), ms: toks[1].parse()? })
        }
        "type" => Ok(Step::Type { text: rest.to_string(), enter: false }),
        "type_enter" => Ok(Step::Type { text: rest.to_string(), enter: true }),
        "paste" => Ok(Step::Paste { text: rest.to_string(), enter: false }),
        "paste_enter" => Ok(Step::Paste { text: rest.to_string(), enter: true }),
        "open" => {
            ensure!(!rest.is_empty(), "open expects: open TARGET");
            Ok(Step::Open { target: rest.to_string(), wait: None, app: None, timeout_ms: 12_000 })
        }
        "focus" => {
            ensure!(!rest.is_empty(), "focus expects: focus ID_OR_QUERY");
            match rest.parse::<u32>() {
                Ok(id) => Ok(Step::Focus { id: Some(id), query: None }),
                Err(_) => Ok(Step::Focus { id: None, query: Some(rest.to_string()) }),
            }
        }
        "press" => {
            ensure!(!rest.is_empty(), "press expects: press ID_OR_QUERY");
            if rest.starts_with("ax-") || rest.starts_with("cdp:") {
                Ok(Step::Press { id: Some(rest.to_string()), query: None, window: None })
            } else {
                Ok(Step::Press { id: None, query: Some(rest.to_string()), window: None })
            }
        }
        "expect" => {
            ensure!(!rest.is_empty(), "expect expects: expect WINDOW_SUBSTR");
            Ok(Step::Expect { window: Some(rest.to_string()), app: None })
        }
        "sleep" => {
            let ms: u64 = toks.first().context("sleep expects MS")?.trim_end_matches("ms").parse()?;
            Ok(Step::Sleep { ms })
        }
        "settle" => {
            let max_ms = toks.first().and_then(|t| t.trim_end_matches("ms").parse::<u64>().ok()).unwrap_or(600);
            Ok(Step::Settle { max_ms })
        }
        "wait" => {
            ensure!(!rest.is_empty(), "wait expects: wait WINDOW [TIMEOUT_MS]");
            let (needle, timeout_ms) = split_trailing_timeout(rest, 12_000);
            Ok(Step::Wait { window: Some(needle), app: None, ax: None, ms: None, timeout_ms })
        }
        "wait_ax" => {
            ensure!(!rest.is_empty(), "wait_ax expects: wait_ax QUERY [TIMEOUT_MS]");
            let (needle, timeout_ms) = split_trailing_timeout(rest, 12_000);
            Ok(Step::Wait { window: None, app: None, ax: Some(needle), ms: None, timeout_ms })
        }
        other => bail!("unknown --step op {other:?} (supported: click, move, drag, scroll, key, key_hold, type, type_enter, paste, paste_enter, open, focus, press, expect, sleep, settle, wait, wait_ax)"),
    }
}

fn split_trailing_timeout(rest: &str, default_ms: u64) -> (String, u64) {
    let trimmed = rest.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(char::is_whitespace) {
        if let Ok(ms) = tail.trim_end_matches("ms").parse::<u64>() {
            if !head.trim().is_empty() {
                return (head.trim().to_string(), ms.clamp(100, 60_000));
            }
        }
    }
    (trimmed.to_string(), default_ms)
}

fn expand_tilde_local(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    p
}

fn save_image(b64: &str, format: ImageFormatKind, out: Option<PathBuf>) -> Result<PathBuf> {
    let bytes = B64.decode(b64).context("invalid base64 image from server")?;
    let path = match out {
        Some(p) => expand_tilde_local(p),
        None => {
            let dir = config::default_screenshots_dir();
            std::fs::create_dir_all(&dir)?;
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            dir.join(format!("shot-{ts}.{}", format.ext()))
        }
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&path, bytes)?;
    Ok(path)
}

fn fmt_active(w: &Option<WindowInfo>) -> String {
    match w {
        Some(w) => format!("{} ({}) id={} {}x{}@{},{}", w.title, w.app, w.id, w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y),
        None => "none".to_string(),
    }
}

fn fmt_pointer(p: &Option<PointerInfo>) -> String {
    match p {
        Some(p) => {
            let cur = p.cursor.as_deref().map(|c| format!(" cursor={c}")).unwrap_or_default();
            format!("({},{}){cur}", p.x, p.y)
        }
        None => "unknown".to_string(),
    }
}

fn print_run_outcome(resp: &RunResponse, out: Option<PathBuf>, json_mode: bool) -> Result<()> {
    let fmt = resp.format.unwrap_or(ImageFormatKind::Jpeg);
    let saved_path = match &resp.jpeg_b64 {
        Some(b64) => Some(save_image(b64, fmt, out)?),
        None => None,
    };
    if json_mode {
        let mut val = serde_json::to_value(resp)?;
        if let Some(obj) = val.as_object_mut() {
            obj.remove("jpeg_b64");
            if let Some(p) = &saved_path {
                obj.insert("image_path".into(), serde_json::Value::String(p.display().to_string()));
            }
        }
        println!("{}", serde_json::to_string_pretty(&val)?);
    } else {
        let status = if resp.ok { "ok" } else { "error" };
        println!(
            "{status} steps={}/{} {}ms (settle {}ms) screen={}x{}",
            resp.steps_done,
            resp.results.len(),
            resp.elapsed_ms,
            resp.settled_ms,
            resp.screen.0,
            resp.screen.1,
        );
        println!("active:  {}", fmt_active(&resp.active));
        println!("pointer: {}", fmt_pointer(&resp.pointer));
        for r in &resp.results {
            if let Some(err) = &r.error {
                println!("  step {} [{}] FAIL: {}", r.index, r.op, err);
            } else if let Some(note) = &r.note {
                println!("  step {} [{}]: {}", r.index, r.op, note);
            }
        }
        if let Some(p) = &saved_path {
            let sz = resp.image_size.map(|(w, h)| format!(" ({w}x{h})")).unwrap_or_default();
            println!("image:   {}{sz}", p.display());
        }
    }
    if !resp.ok {
        std::process::exit(1);
    }
    Ok(())
}

fn default_run_req(steps: Vec<Step>, settle_ms: u64, see: bool, out: Option<&PathBuf>) -> RunRequest {
    let format = parse_image_format(None, out).unwrap_or(ImageFormatKind::Jpeg);
    RunRequest {
        steps,
        settle_ms,
        see,
        max_width: 1024,
        quality: 78,
        format,
        region: None,
        cursor: false,
        coord_space: CoordSpace::Screen,
        coord_width: None,
        coord_height: None,
        expect_window: None,
        expect_app: None,
        yield_human_ms: None,
        continue_on_error: false,
        ax: AxMode::None,
        ax_limit: None,
    }
}

fn parse_ax_mode_flag(raw: Option<&str>) -> Result<AxMode> {
    match raw {
        None => Ok(AxMode::None),
        Some(s) => match s.trim().to_ascii_lowercase().as_str() {
            "" | "true" | "full" | "on" | "1" => Ok(AxMode::Full),
            "false" | "none" | "off" | "0" => Ok(AxMode::None),
            "diff" | "delta" | "changes" => Ok(AxMode::Diff),
            other => bail!("invalid --ax mode {other:?}; expected full/true, none/false, or diff"),
        },
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let timeout = Duration::from_secs(cli.timeout.clamp(1, 120));
    let autostart = !cli.no_autostart;

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(run_cli(cli, timeout, autostart))
}

async fn run_cli(cli: Cli, timeout: Duration, autostart: bool) -> Result<()> {
    // Ultra-fast (< 0.2 ms) cached version notice for interactive CLI commands.
    // Skipped for MCP, foreground server, JSON mode, non-TTY, or WORLD_AUTO_UPDATE=0.
    let skip_update_notice = matches!(
        &cli.cmd,
        Command::Mcp { .. }
            | Command::Update { .. }
            | Command::Server { cmd: ServerCmd::Run { .. } }
    );
    if !skip_update_notice {
        update::maybe_notify_update(cli.json);
    }

    match cli.cmd {
        Command::Update { check, version, force, check_background } => {
            if check_background {
                update::run_background_check();
                return Ok(());
            }
            update::run_update(check, version, force, cli.json)
        }
        Command::Skill => {
            print!("{}", SKILL_GUIDE);
            Ok(())
        }
        Command::Mcp { with_fs } => mcp::run_stdio(cli.server, timeout, autostart, with_fs).await,
        Command::Server { cmd } => handle_server(cmd, cli.server.as_deref(), timeout, cli.json).await,
        Command::Hosts { cmd } => handle_hosts(cmd.unwrap_or(HostsCmd::List), cli.json).await,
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
                println!(
                    "image:   {} ({}x{} {fmt_label} | logical coords: 0..{} x 0..{}, {}ms)",
                    path.display(), resp.width, resp.height, resp.screen.0, resp.screen.1, resp.elapsed_ms
                );
                println!("active:  {}", fmt_active(&resp.active));
                println!("pointer: {}", fmt_pointer(&resp.pointer));
                if !resp.windows.is_empty() {
                    println!("windows ({}):", resp.windows.len());
                    for w in &resp.windows {
                        let mark = if w.active { "*" } else { " " };
                        println!(
                            "  {mark} {:<8} {:<20} {:<44} {}x{}@{},{}",
                            w.id,
                            truncate(&w.app, 20),
                            truncate(&w.title, 44),
                            w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y
                        );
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
                println!("screen:  {}x{}", resp.screen.0, resp.screen.1);
                println!("active:  {}", fmt_active(&resp.active));
                println!("pointer: {}", fmt_pointer(&resp.pointer));
                for w in &resp.windows {
                    let mark = if w.active { "*" } else { " " };
                    println!(
                        "  {mark} {:<8} {:<20} {:<48} {}x{}@{},{}",
                        w.id,
                        truncate(&w.app, 20),
                        truncate(&w.title, 48),
                        w.bounds.w, w.bounds.h, w.bounds.x, w.bounds.y
                    );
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
    println!("endpoint:    {}", client.display_endpoint());
    println!("host:        {} ({}, v{}, pid {})", st.hostname, st.platform, st.version, st.pid);
    println!("screen:      {}x{}", st.screen.0, st.screen.1);
    println!("active:      {}", fmt_active(&st.active));
    if let Some(p) = &st.pointer {
        let idle = p.hid_idle_ms.map(|ms| format!(" idle={}ms", ms)).unwrap_or_default();
        println!("pointer:     ({},{}){idle}", p.x, p.y);
    }
    if !st.open_apps.is_empty() {
        println!("open_apps:   {}", st.open_apps.join(", "));
    }
    println!("permissions: screen_recording={} accessibility={} exec={}", st.screen_recording, st.accessibility, st.exec_enabled);
    if let Some(dns) = &st.tailscale_dns {
        let ip = st.tailscale_ip.as_deref().unwrap_or("-");
        let mode = st.tailscale_mode.as_deref().unwrap_or("tailnet");
        let auth = st.auth_mode.as_deref().unwrap_or("owner");
        println!("tailscale:   running · {} ({}, mode={}, auth={})", dns, ip, mode, auth);
        if let Some(url) = &st.tailscale_url {
            println!("  url:       {url}");
        }
    } else if let Some(auth_url) = &st.tailscale_auth_url {
        let mode = st.tailscale_mode.as_deref().unwrap_or("node");
        println!("tailscale:   sign-in needed ({mode}) -> {auth_url}");
    } else {
        println!("tailscale:   off (local Unix socket only)");
    }
    if let Some(caller) = &st.caller {
        println!("you:         {caller}");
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
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                println!("started world server (unix://{})", sock.display());
                print_status(&cli, &st, false)?;
                if st.platform == "macos" && (!st.screen_recording || !st.accessibility) && !no_prompt {
                    println!("hint:        macOS permission prompts triggered — approve in System Settings -> Privacy & Security, then re-run `world server start` if needed.");
                }
            }
            Ok(())
        }
        ServerCmd::Stop => {
            let stopped = server::stop_background()?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "stopped": stopped }));
            } else if stopped {
                println!("stopped local world server");
            } else {
                println!("no detached local world server was running");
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
                println!("{msg}");
            }
            Ok(())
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
                println!("No hosts saved yet.");
                println!("Discover your Tailscale devices with:  world hosts discover");
                println!("Or add one directly:                   world hosts add macbook <tailscale-name>");
                return Ok(());
            }
            for (name, h) in &cfg.hosts {
                let mark = if cfg.default.as_deref() == Some(name.as_str()) { "*" } else { " " };
                let extra = h.os.as_deref().map(|o| format!("  [{o}]")).unwrap_or_default();
                println!("{mark} {:<16} {}{}", name, h.endpoint, extra);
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
                println!("added host {label} -> {norm}");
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
                println!("removed host {label}");
            } else {
                println!("host {label} not found");
            }
            Ok(())
        }
        HostsCmd::Default { label } => {
            let mut cfg = config::load_hosts()?;
            if label == "local" || label == "none" || label == "-" {
                cfg.default = None;
                config::save_hosts(&cfg)?;
                println!("default target reset to local");
                return Ok(());
            }
            ensure!(cfg.hosts.contains_key(&label), "unknown host {label:?} (add it with 'world hosts add')");
            cfg.default = Some(label.clone());
            config::save_hosts(&cfg)?;
            println!("default host set to {label}");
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
                            "  ok    {:<16} {:<32} {} {}x{} (ax={} sr={})",
                            name, h.endpoint, st.platform, st.screen.0, st.screen.1, st.accessibility, st.screen_recording
                        ),
                        Err(e) => println!("  down  {:<16} {:<32} {}", name, h.endpoint, truncate(&e, 60)),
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
                println!("this device: {} ({})", me.dns_name, me.ip);
                println!("tailnet peers (same owner):");
                for (p, st) in &results {
                    let net = if p.online { "online " } else { "offline" };
                    let w = match st {
                        Some(s) => format!("WORLD v{} {}x{}", s.version, s.screen.0, s.screen.1),
                        None => "-".to_string(),
                    };
                    println!(
                        "  {}  {:<28} {:<15} {:<8} {}",
                        net,
                        truncate(&p.short_name, 28),
                        p.ip,
                        p.os,
                        w
                    );
                }
            }
            Ok(())
        }
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

const SKILL_GUIDE: &str = r#"# World CLI — Fast Native Desktop Control

Use `world` directly via shell (`-S <host>` or `-H <host>`, e.g. `-S macbook`).
Always batch multiple deterministic UI actions into ONE `world run --see` call so you take minimal LLM turns.

## Core Commands
- `world hosts list` / `world hosts check` / `world hosts discover`
- `world -S macbook status` — check screen size, active window, open apps, permissions, Tailscale mode
- `world -S macbook see [-o PATH] [--region x,y,w,h] [--cursor] [--windows]` — capture JPEG/PNG + scale + active window + cursor
- `world -S macbook windows` — list visible windows + IDs + bounds
- `world -S macbook open TARGET [--wait SUBSTR] [--see]` — open app, URL, or file natively (fast-fails on bad launcher; browser fallback on Linux)
- `world -S macbook focus ID_OR_QUERY [--see]` — bring window forward
- `world -S macbook ax [-q QUERY] [--at x,y] [--coord-space image] [--press ID] [--window WID]` — inspect/press macOS AX & Linux AT-SPI2 controls
- `world -S macbook clipboard [--set TEXT]` — pure-Rust system clipboard read/write (macOS & Linux X11, zero xclip/xsel needed)
- `world mcp` — start built-in stdio MCP server (inline screenshots + image-space coords by default)
- Single actions (all accept `--see [-o PATH] [--cursor]`, `--coord-space image|screen|WxH`, `--settle MS`): `click X Y`, `drag X1 Y1 X2 Y2 [--ms N] [-n COUNT]`, `scroll X Y DY`, `key COMBO [-n N]`, `paste TEXT [--enter]`, `type TEXT [--enter]`

## High-Speed Batching (PREFERRED)
Use `-s/--step` shorthand OR JSON stdin (`world -S macbook run --see <<'EOF'`).
Pass `--coord-space image` (or `"coord_space": "image"` in JSON) to click directly in the pixel space of the last `see` image — zero mental scaling!

### Compact `-s` shorthand (zero JSON quoting overhead)
```bash
world -S macbook run --see -o ~/Temp/step.jpg \
  -s "open https://example.com" \
  -s "wait Example" \
  -s "settle 600" \
  -s "click 520 238" \
  -s "paste_enter search query" \
  -s "press Submit"
```

### Full JSON `RunRequest` (stdin or `--steps`)
```json
{
  "expect_window": "Browser",
  "yield_human_ms": 250,
  "settle_ms": 450,
  "see": true,
  "steps": [
    {"op": "click", "x": 520, "y": 238},
    {"op": "paste_lines", "lines": ["Line 1", "Line 2"], "enter": true, "gap_ms": 80},
    {"op": "drag", "x1": 400, "y1": 400, "x2": 700, "y2": 400, "ms": 250},
    {"op": "press", "query": "Save"},
    {"op": "settle", "max_ms": 600}
  ]
}
```
Available JSON `op`s: `click` (`x,y,button,clicks,count,gap_ms,modifiers`), `move` (`x,y,instant`), `drag` (`x1,y1,x2,y2,button,ms,count,gap_ms,modifiers`), `scroll` (`x,y,dx,dy,modifiers`), `key` (`combo,count`), `key_hold` (`key,ms`), `type` (`text,enter`), `paste` (`text,enter`), `paste_lines` (`lines,enter,gap_ms`), `open` (`target,wait,timeout_ms`), `focus` (`id|query`), `press` (`id|query,window`), `web_fill` (`selector,text,enter`), `web_click` (`selector`), `web_wait` (`selector,timeout_ms`), `expect` (`window,app`), `sleep` (`ms`), `settle` (`max_ms`), `wait` (`window|ax,timeout_ms`).
"#;

#[cfg(test)]
mod tests {
    use super::*;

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
