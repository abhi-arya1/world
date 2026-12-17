//! World — pure-Rust, model-native computer-use CLI & daemon.
//!
//! Designed like `rex`: one binary serves locally or over Tailscale (zero manual pins,
//! automatic node-owner auth via tailscaled LocalAPI), and models drive any desktop with
//! clean subcommands (`world -S macbook see`, `world -S macbook paste "..." --enter`).
mod client;
mod config;
mod platform;
mod server;
mod tailscale;
mod types;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use clap::{Parser, Subcommand};
use client::Client;
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use types::*;

#[derive(Parser)]
#[command(
    name = "world",
    version,
    about = "Native pure-Rust computer-use CLI and daemon for macOS & Linux",
    after_help = r#"Examples:
  world server start --tailscale          Serve this desktop over Tailscale (owner-only)
  world hosts discover                    List your Tailscale devices & check who is running world
  world hosts add macbook abhis-macbook-pro-reducto
  world -S macbook see                    Capture screenshot + active window
  world -S macbook open https://desmos.com/3d
  world -S macbook click 640 420 --see
  world -S macbook paste "z = sin(x)" --enter"#
)]
struct Cli {
    /// Target host label, Tailscale MagicDNS name, 100.x IP, or unix:// socket
    #[arg(short = 'S', long = "server", env = "WORLD_SERVER", global = true)]
    server: Option<String>,

    /// Output machine-readable JSON
    #[arg(long, global = true)]
    json: bool,

    /// Request timeout in seconds
    #[arg(long, default_value_t = 15, global = true)]
    timeout: u64,

    /// Do not autostart a missing local server
    #[arg(long, global = true)]
    no_autostart: bool,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Capture the screen (saves JPEG and prints active window + cursor + path)
    See {
        /// Output JPEG path (defaults to ~/Temp/world-shots/shot-<ts>.jpg)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Max output image width in pixels (0 = native logical resolution)
        #[arg(long, default_value_t = 1280)]
        max_width: u32,
        /// JPEG quality (30..95)
        #[arg(long, default_value_t = 78)]
        quality: u8,
        /// Crop region as x,y,w,h in logical desktop coordinates
        #[arg(long)]
        region: Option<String>,
        /// Include full window list in output
        #[arg(long)]
        windows: bool,
    },

    /// List visible windows and the active window
    Windows,

    /// Open a URL, file path, or installed application natively
    Open {
        /// App name (e.g. "Google Chrome"), URL (https://...), or file path
        target: String,
    },

    /// Focus a window by ID or title/app substring
    Focus {
        /// Window ID (decimal) or title/app substring
        target: String,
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
        /// Modifier keys to hold (e.g. --mod cmd --mod shift)
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        /// Visual settle budget in ms after acting (default 350)
        #[arg(long, default_value_t = 350)]
        settle: u64,
        /// Capture a fresh screenshot after acting
        #[arg(long)]
        see: bool,
        /// Optional path for --see screenshot
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Move the cursor smoothly to (x, y)
    Move {
        x: i32,
        y: i32,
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
        /// Modifier keys to hold
        #[arg(long = "mod")]
        modifiers: Vec<String>,
        /// Visual settle budget in ms after acting
        #[arg(long, default_value_t = 350)]
        settle: u64,
        /// Capture a fresh screenshot after acting
        #[arg(long)]
        see: bool,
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
        #[arg(long, default_value_t = 250)]
        settle: u64,
        #[arg(long)]
        see: bool,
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

    /// Paste text via native clipboard (NSPasteboard Cmd+V on macOS, X11 CLIPBOARD Ctrl+V on Linux)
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

    /// Inspect focused window Accessibility controls or press a control by ID
    Ax {
        /// Filter controls by substring on name, role, or id
        #[arg(short, long)]
        query: Option<String>,
        /// Press a specific control ID natively (AXPress)
        #[arg(long)]
        press: Option<String>,
    },

    /// Run a JSON batch of steps in one round-trip (file path or '-' for stdin)
    Run {
        /// Path to JSON array of steps (or RunRequest), or '-' for stdin
        #[arg(default_value = "-")]
        input: String,
        /// Override visual settle budget in ms
        #[arg(long)]
        settle: Option<u64>,
        /// Capture a fresh screenshot after the batch
        #[arg(long)]
        see: bool,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Show identity, permissions, and server connection info (like `rex whoami`)
    Status,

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
        /// Also serve over Tailscale (owner-only auth via tailscaled LocalAPI)
        #[arg(long)]
        tailscale: bool,
        /// Allow any tailnet member permitted by ACLs (default: same Tailscale owner only)
        #[arg(long)]
        tailscale_allow_members: bool,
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
        /// Also serve over Tailscale (owner-only auth via tailscaled LocalAPI)
        #[arg(long)]
        tailscale: bool,
        /// Allow any tailnet member permitted by ACLs
        #[arg(long)]
        tailscale_allow_members: bool,
        /// TCP port on Tailscale interface
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// X11 DISPLAY (Linux only)
        #[arg(long)]
        display: Option<String>,
    },
    /// Stop the detached background server
    Stop,
    /// Show server status (works with -S <host> too)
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
        #[arg(long)]
        tailscale_allow_members: bool,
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
    /// Add or update a host label (e.g. `world hosts add macbook abhis-macbook-pro-reducto`)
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

fn save_jpeg(b64: &str, out: Option<PathBuf>) -> Result<PathBuf> {
    let bytes = B64.decode(b64).context("invalid base64 JPEG from server")?;
    let path = match out {
        Some(p) => p,
        None => {
            let dir = config::default_screenshots_dir();
            std::fs::create_dir_all(&dir)?;
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            dir.join(format!("shot-{ts}.jpg"))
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
    let saved_path = match &resp.jpeg_b64 {
        Some(b64) => Some(save_jpeg(b64, out)?),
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

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let timeout = Duration::from_secs(cli.timeout.clamp(1, 120));
    let autostart = !cli.no_autostart;

    match cli.cmd {
        Command::Server { cmd } => handle_server(cmd, cli.server.as_deref(), timeout, cli.json).await,
        Command::Hosts { cmd } => handle_hosts(cmd.unwrap_or(HostsCmd::List), cli.json).await,
        Command::Status => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let st = c.status().await?;
            print_status(&c, &st, cli.json)?;
            Ok(())
        }
        Command::See { out, max_width, quality, region, windows } => {
            let region = region.as_deref().map(parse_region).transpose()?;
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.see(&SeeRequest { max_width, quality, region, windows }).await?;
            let path = save_jpeg(&resp.jpeg_b64, out)?;
            if cli.json {
                let mut v = serde_json::to_value(&resp)?;
                if let Some(obj) = v.as_object_mut() {
                    obj.remove("jpeg_b64");
                    obj.insert("image_path".into(), serde_json::Value::String(path.display().to_string()));
                }
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!(
                    "image:   {} ({}x{} from {}x{}, {}ms)",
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
        Command::Open { target } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.open(&target).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("{}", resp["note"].as_str().unwrap_or("ok"));
            }
            Ok(())
        }
        Command::Focus { target } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let req = match target.trim().parse::<u32>() {
                Ok(id) => FocusRequest { id: Some(id), query: None },
                Err(_) => FocusRequest { id: None, query: Some(target) },
            };
            let resp = c.focus(&req).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("active: {}", fmt_active(&resp.active));
            }
            Ok(())
        }
        Command::Click { x, y, right, middle, double, triple, modifiers, settle, see, out } => {
            let button = if right { 3 } else if middle { 2 } else { 1 };
            let clicks = if triple { 3 } else if double { 2 } else { 1 };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::Click { x, y, button, clicks, modifiers }],
                    settle_ms: settle,
                    see,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Move { x, y, instant } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::Move { x, y, instant }],
                    settle_ms: 0,
                    see: false,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, None, cli.json)
        }
        Command::Drag { x1, y1, x2, y2, right, ms, modifiers, settle, see, out } => {
            let button = if right { 3 } else { 1 };
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::Drag { x1, y1, x2, y2, button, ms, modifiers }],
                    settle_ms: settle,
                    see,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Scroll { x, y, dy, dx, modifiers, settle, see, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::Scroll { x, y, dx, dy, modifiers }],
                    settle_ms: settle,
                    see,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Key { combo, count, settle, see, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::Key { combo, count }],
                    settle_ms: settle,
                    see,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::KeyHold { key, ms } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::KeyHold { key, ms }],
                    settle_ms: 0,
                    see: false,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, None, cli.json)
        }
        Command::Type { text, enter, settle, see, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::Type { text, enter }],
                    settle_ms: settle,
                    see,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Paste { text, enter, settle, see, out } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c
                .run(&RunRequest {
                    steps: vec![Step::Paste { text, enter }],
                    settle_ms: settle,
                    see,
                    max_width: 1280,
                    quality: 78,
                })
                .await?;
            print_run_outcome(&resp, out, cli.json)
        }
        Command::Ax { query, press } => {
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
            let resp = c.ax(&AxRequest { query, press }).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("active: {}", fmt_active(&resp.active));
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
                        println!(
                            "  {}  {:<20} {:<40} {}{}",
                            ctrl.id,
                            truncate(&ctrl.role, 20),
                            truncate(&ctrl.name, 40),
                            b,
                            state
                        );
                    }
                }
            }
            Ok(())
        }
        Command::Run { input, settle, see, out } => {
            let raw = if input == "-" {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s)?;
                s
            } else {
                std::fs::read_to_string(&input)
                    .with_context(|| format!("failed to read batch file {input:?}"))?
            };
            let mut req: RunRequest = if let Ok(r) = serde_json::from_str::<RunRequest>(&raw) {
                r
            } else {
                let steps: Vec<Step> = serde_json::from_str(&raw)
                    .context("input must be a JSON array of steps or a RunRequest object")?;
                RunRequest { steps, settle_ms: 300, see: false, max_width: 1280, quality: 78 }
            };
            if let Some(s) = settle {
                req.settle_ms = s;
            }
            if see {
                req.see = true;
            }
            let c = Client::resolve(cli.server.as_deref(), timeout, autostart).await?;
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
    println!("permissions: screen_recording={} accessibility={}", st.screen_recording, st.accessibility);
    if let Some(dns) = &st.tailscale_dns {
        let ip = st.tailscale_ip.as_deref().unwrap_or("-");
        let mode = st.auth_mode.as_deref().unwrap_or("owner");
        println!("tailscale:   running · {} ({}, auth={})", dns, ip, mode);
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
        ServerCmd::Run { tailscale, tailscale_allow_members, port, socket, display } => {
            server::run_foreground(server::ServeOptions {
                socket,
                tailscale,
                port,
                allow_members: tailscale_allow_members,
                display,
            })
            .await
        }
        ServerCmd::Start { tailscale, tailscale_allow_members, port, display } => {
            let sock = server::start_background(tailscale, port, tailscale_allow_members, display).await?;
            let cli = Client::local();
            let st = cli.status().await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                println!("started world server (unix://{})", sock.display());
                print_status(&cli, &st, false)?;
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
        ServerCmd::Install { tailscale, local_only, tailscale_allow_members, port } => {
            let use_ts = tailscale && !local_only;
            let msg = server::install_service(use_ts, port, tailscale_allow_members)?;
            if json_mode {
                println!("{}", serde_json::json!({ "ok": true, "message": msg, "tailscale": use_ts }));
            } else {
                println!("{msg}");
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
            // If endpoint is a Tailscale name or IP, enrich with MagicDNS + OS metadata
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

            // Probe online owned peers in parallel with short 1.5s timeout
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
    fn step_json_roundtrip() {
        let raw = r#"[
            {"op":"open","target":"https://desmos.com/3d"},
            {"op":"wait","window":"Desmos","timeout_ms":4000},
            {"op":"paste","text":"z = sin(x)","enter":true},
            {"op":"click","x":500,"y":400},
            {"op":"drag","x1":500,"y1":400,"x2":600,"y2":300,"ms":200}
        ]"#;
        let steps: Vec<Step> = serde_json::from_str(raw).unwrap();
        assert_eq!(steps.len(), 5);
    }
}
