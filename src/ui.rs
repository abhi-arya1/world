//! Terminal styling and human-friendly output formatting (inspired by `rex`).
//!
//! Automatically enables ANSI color on TTYs, respects `NO_COLOR`, `CLICOLOR_FORCE`,
//! `FORCE_COLOR`, and `--color auto|always|never`. Never emits ANSI in `--json` mode
//! or piped stdout so agent scripts always stay clean.
use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

const MODE_AUTO: u8 = 0;
const MODE_ALWAYS: u8 = 1;
const MODE_NEVER: u8 = 2;

static COLOR_MODE: AtomicU8 = AtomicU8::new(MODE_AUTO);
static QUIET_MODE: AtomicBool = AtomicBool::new(false);

pub fn set_quiet(quiet: bool) {
    QUIET_MODE.store(quiet, Ordering::Relaxed);
}

pub fn is_quiet() -> bool {
    QUIET_MODE.load(Ordering::Relaxed)
}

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
pub fn bold_cyan(s: &str) -> String { paint("1;36", s) }
pub fn bold_green(s: &str) -> String { paint("1;32", s) }
pub fn bold_red(s: &str) -> String { paint("1;31", s) }

/// Print a cleanly aligned `  key    value` row (Apple HIG: generous whitespace, muted labels, high-contrast values).
pub fn kv(key: &str, value: &str) {
    let padded = format!("  {key:<11}");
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

pub fn dot_off(label: &str) -> String {
    format!("{} {}", dim("○"), dim(label))
}

pub fn dot_err(label: &str) -> String {
    format!("{} {}", red("●"), bold_red(label))
}

/// Classify an error into a stable machine-readable code and semantic exit code:
/// - `2`: usage / invalid arguments
/// - `3`: host unreachable / connection / timeout
/// - `4`: permission / auth denied
/// - `5`: not found
/// - `1`: general runtime error
pub fn classify_error(err: &anyhow::Error) -> (&'static str, i32) {
    let msg = format!("{err:#}").to_ascii_lowercase();
    if msg.starts_with("invalid ")
        || msg.contains(": invalid ")
        || msg.starts_with("expected ")
        || msg.contains(": expected ")
        || msg.starts_with("unsupported ")
        || msg.contains(": unsupported ")
        || msg.contains("pass -r")
        || msg.contains("cannot copy between two remote")
    {
        return ("invalid_argument", 2);
    }
    if msg.contains("timed out") || msg.contains("deadline has elapsed") {
        return ("timeout", 3);
    }
    if msg.contains("failed to connect")
        || msg.contains("connection refused")
        || msg.contains("cannot resolve")
        || msg.contains("not reachable")
        || msg.contains("broken pipe")
        || msg.contains("server unavailable")
        || msg.contains("no route to host")
        || msg.contains("host is down")
    {
        return ("unreachable", 3);
    }
    if msg.contains("http 403")
        || msg.contains("http 401")
        || msg.contains("permission required")
        || msg.contains("permission not granted")
        || msg.contains("permission denied")
        || msg.contains("is not the node owner")
        || msg.contains("--no-exec")
    {
        return ("permission_denied", 4);
    }
    if msg.contains("http 404") || msg.contains("not found") || msg.contains("no such file") {
        return ("not_found", 5);
    }
    ("error", 1)
}

/// Print a top-level error (JSON to stdout when `--json`, styled human line to stderr otherwise)
/// and return the semantic exit code.
pub fn report_error(err: &anyhow::Error, json_mode: bool) -> i32 {
    let (code, exit_code) = classify_error(err);
    if json_mode {
        let payload = serde_json::json!({
            "ok": false,
            "code": code,
            "exit_code": exit_code,
            "error": format!("{err:#}"),
        });
        println!("{payload}");
    } else {
        eprintln!("{} {err:#}", paint_err("1;31", "Error:"));
    }
    exit_code
}

/// Print a concise section heading.
pub fn heading(title: &str) {
    if !is_quiet() {
        println!("{}", bold(title));
    }
}

/// Print a one-line success confirmation with a green checkmark (suppressed in `-q` mode).
pub fn ok_line(msg: &str) {
    if !is_quiet() {
        println!("{} {msg}", green("✓"));
    }
}

/// Print a hint line with muted prefix (suppressed in `-q` mode).
pub fn hint_line(msg: &str) {
    if !is_quiet() {
        println!("{} {}", dim("hint:"), msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_error_maps_semantic_exit_codes() {
        assert_eq!(classify_error(&anyhow::anyhow!("request timed out")), ("timeout", 3));
        assert_eq!(classify_error(&anyhow::anyhow!("failed to connect to 100.64.0.2")), ("unreachable", 3));
        assert_eq!(classify_error(&anyhow::anyhow!("HTTP 403: Screen Recording permission required")), ("permission_denied", 4));
        assert_eq!(classify_error(&anyhow::anyhow!("HTTP 404: display not found")), ("not_found", 5));
        assert_eq!(classify_error(&anyhow::anyhow!("invalid --timeout")), ("invalid_argument", 2));
        assert_eq!(classify_error(&anyhow::anyhow!("unexpected boom")), ("error", 1));
    }
}
