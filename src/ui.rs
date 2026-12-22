//! Terminal styling and human-friendly output formatting (inspired by `rex`).
//!
//! Automatically enables ANSI color on TTYs, respects `NO_COLOR`, `CLICOLOR_FORCE`,
//! `FORCE_COLOR`, and `--color auto|always|never`. Never emits ANSI in `--json` mode
//! or piped stdout so agent scripts always stay clean.
use std::io::IsTerminal;
use std::sync::atomic::{AtomicU8, Ordering};

const MODE_AUTO: u8 = 0;
const MODE_ALWAYS: u8 = 1;
const MODE_NEVER: u8 = 2;

static COLOR_MODE: AtomicU8 = AtomicU8::new(MODE_AUTO);

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

pub fn set_color(choice: ColorChoice) {
    let val = match choice {
        ColorChoice::Auto => MODE_AUTO,
        ColorChoice::Always => MODE_ALWAYS,
        ColorChoice::Never => MODE_NEVER,
    };
    COLOR_MODE.store(val, Ordering::Relaxed);
}

pub fn use_color_stdout() -> bool {
    match COLOR_MODE.load(Ordering::Relaxed) {
        MODE_ALWAYS => true,
        MODE_NEVER => false,
        _ => {
            if std::env::var_os("NO_COLOR").is_some() {
                return false;
            }
            if env_truthy("CLICOLOR_FORCE") || env_truthy("FORCE_COLOR") {
                return true;
            }
            std::io::stdout().is_terminal()
        }
    }
}

pub fn use_color_stderr() -> bool {
    match COLOR_MODE.load(Ordering::Relaxed) {
        MODE_ALWAYS => true,
        MODE_NEVER => false,
        _ => {
            if std::env::var_os("NO_COLOR").is_some() {
                return false;
            }
            if env_truthy("CLICOLOR_FORCE") || env_truthy("FORCE_COLOR") {
                return true;
            }
            std::io::stderr().is_terminal()
        }
    }
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
        .unwrap_or(false)
}

/// Clap v4 help stylesheet matching `rex`: bold section headings, cyan literals/subcommands,
/// subtle placeholder styling, crisp red errors.
pub fn clap_styles() -> clap::builder::Styles {
    use clap::builder::styling::{AnsiColor, Effects, Styles};
    Styles::styled()
        .header(AnsiColor::White.on_default() | Effects::BOLD)
        .usage(AnsiColor::White.on_default() | Effects::BOLD)
        .literal(AnsiColor::Cyan.on_default())
        .placeholder(AnsiColor::BrightBlack.on_default())
        .valid(AnsiColor::Green.on_default())
        .invalid(AnsiColor::Red.on_default() | Effects::BOLD)
        .error(AnsiColor::Red.on_default() | Effects::BOLD)
}

pub fn paint(code: &str, text: &str) -> String {
    if use_color_stdout() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn paint_err(code: &str, text: &str) -> String {
    if use_color_stderr() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn bold(s: &str) -> String { paint("1", s) }
pub fn dim(s: &str) -> String { paint("2", s) }
pub fn cyan(s: &str) -> String { paint("36", s) }
pub fn green(s: &str) -> String { paint("32", s) }
pub fn yellow(s: &str) -> String { paint("33", s) }
pub fn red(s: &str) -> String { paint("31", s) }
pub fn magenta(s: &str) -> String { paint("35", s) }
pub fn bold_cyan(s: &str) -> String { paint("1;36", s) }
pub fn bold_green(s: &str) -> String { paint("1;32", s) }
pub fn bold_red(s: &str) -> String { paint("1;31", s) }

/// Print a cleanly aligned `  key    value` row (Apple HIG: generous whitespace, muted labels, high-contrast values).
pub fn kv(key: &str, value: &str) {
    let padded = format!("  {key:<11}");
    println!("{} {value}", dim(&padded));
}

/// Print an indented sub-row under a key.
#[allow(dead_code)]
pub fn sub_kv(key: &str, value: &str) {
    let padded = format!("    {key:<9}");
    println!("{} {value}", dim(&padded));
}

/// Print a crisp one-line header with status dot and primary identity.
pub fn header(dot: &str, title: &str, subtitle: &str) {
    if subtitle.is_empty() {
        println!("{dot} {}", bold(title));
    } else {
        println!("{dot} {}  {}", bold(title), dim(subtitle));
    }
}

/// Print a quiet next-step callout (single clear action, never a wall of flags).
pub fn next_step(action: &str, detail: &str) {
    if detail.is_empty() {
        println!("  {} {action}", cyan("→"));
    } else {
        println!("  {} {action}  {}", cyan("→"), dim(detail));
    }
}

/// Format a boolean permission pill cleanly: green `✓` or yellow `○`.
#[allow(dead_code)]
pub fn flag(name: &str, enabled: bool) -> String {
    if enabled {
        format!("{} {}", green("✓"), name)
    } else {
        format!("{} {}", yellow("○"), dim(name))
    }
}

/// Format a crisp status badge like `● running` or `○ off`.
pub fn dot_ok(label: &str) -> String {
    format!("{} {}", green("●"), bold_green(label))
}

#[allow(dead_code)]
pub fn dot_warn(label: &str) -> String {
    format!("{} {}", yellow("◐"), yellow(label))
}

pub fn dot_off(label: &str) -> String {
    format!("{} {}", dim("○"), dim(label))
}

pub fn dot_err(label: &str) -> String {
    format!("{} {}", red("●"), bold_red(label))
}

/// Print a crisp top-level error to stderr matching `rex`.
pub fn print_error(err: &anyhow::Error) {
    eprintln!("{} {err:#}", paint_err("1;31", "Error:"));
}

/// Print a concise section heading.
#[allow(dead_code)]
pub fn heading(title: &str) {
    println!("{}", bold(title));
}

/// Print a one-line success confirmation with a green checkmark.
pub fn ok_line(msg: &str) {
    println!("{} {msg}", green("✓"));
}

/// Print a hint line with muted prefix.
pub fn hint_line(msg: &str) {
    println!("{} {}", dim("hint:"), msg);
}
