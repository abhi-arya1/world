# world

Pure-Rust, model-native computer-use CLI and daemon for macOS and Linux.

One binary (`world`) gives AI agents and scripts the entire computer — shell, direct file I/O, clipboard, native accessibility trees (macOS AX & Linux AT-SPI2), and fast batched GUI automation — locally or over Tailscale with zero extra runtime dependencies.

**Site:** [abhi-arya1.github.io/world](https://abhi-arya1.github.io/world)

## Install

```bash
curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh
```

Installs `world` straight onto your `PATH` (first writable directory on `PATH`, e.g. `/opt/homebrew/bin`, `/usr/local/bin`, or `~/.local/bin`) using prebuilt GitHub Release binaries (macOS Apple Silicon / Intel, Linux x86_64 / arm64), with automatic fallback to `cargo build --release` when no prebuilt asset matches.

Options:
```bash
curl -fsSL https://abhi-arya1.github.io/world/install.sh | WORLD_VERSION=v0.3.0 sh
curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --bin-dir /usr/local/bin
curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --source
```

## Quick Start

### 1. On the machine you want to control (macOS or Linux)

```bash
world server start --tailscale     # Serve over Tailscale (owner-only auth)
world server install               # Optional: auto-start at login (LaunchAgent / systemd --user)
world server status                # Check permissions, screen size, and Tailscale status
```

On macOS, `world server start` and `world server install` automatically trigger the native **Screen Recording** and **Accessibility** permission prompts when needed (disable with `--no-prompt` or `WORLD_NO_PROMPT=1`).

### 2. From your agent or workstation

```bash
world hosts discover               # List Tailscale devices & probe live World servers
world hosts add macbook my-macbook-pro --default

world status                       # Screen size, active window, open apps, cursor (~50ms)
world see --cursor                 # Screenshot (JPEG/PNG) + cursor crosshair + scale + active window
world windows                      # List visible windows with IDs and bounds
world ax -q "Save"                 # Inspect macOS AX / Linux AT-SPI2 controls
world open https://example.com --wait Example --see
world run --see --coord-space image -s "click 300 180" -s "paste_enter hello world" -s "press Submit"
world mcp                          # Built-in stdio MCP server (inline screenshots for Devin/Claude/Codex)
```

Target any host on demand with `-S <host>` / `-H <host>` or `WORLD_SERVER=<host>`.

## Capabilities

- **Unified surface** — mix shell (`sh`), clean file I/O (`write`, `read`, `push`, `pull`), clipboard (`clipboard`), accessibility (`ax`), and GUI (`open`, `focus`, `run`, `see`) over the same endpoint.
- **Single-round-trip GUI batching + image-space coords** — send multi-step JSON or `-s` DSL sequences to `world run` with `--coord-space image` (click directly in the last screenshot's pixels with zero math), `expect_window` / `expect_app` focus guards, human-activity yield (`--yield-human-ms`), optional `--cursor` overlay, and automatic two-phase pixel-change + quiet settle.
- **Built-in stdio MCP server (`world mcp`)** — connect Devin, Claude Code, Codex, Cursor, or any MCP client directly to `world` with inline screenshot returns and image-space coordinates by default.
- **Zero-dependency Linux X11** — pure-Rust `x11rb` handles screen capture, XTest input, EWMH window control, AND full `CLIPBOARD` read/write (no `xclip`/`xsel` required).
- **Native accessibility on both OSes** — macOS Accessibility (AXUIElement) and pure-Rust Linux AT-SPI2 over D-Bus, supporting semantic queries, point hit-testing (`--at x,y`), and native press / click-by-label without pixel guessing.
- **Tailscale-native security** — binds strictly to your tailnet and verifies every caller via `tailscaled` LocalAPI / CLI `WhoIs` (owner-only by default). No API keys to rotate and no public ports exposed.

### Tailscale modes (`--tailscale-mode`)

| Mode | Behavior |
| --- | --- |
| `auto` *(default)* | Joins as a dedicated userspace `world-<device>` node when `tailscaled` is available, otherwise uses the host's existing Tailscale daemon (zero extra login on Mac App Store Tailscale). |
| `node` | Always join as a dedicated userspace `world-<device>.*.ts.net` device (override with `--tailscale-hostname`). |
| `serve` | Expose through the host's `tailscale serve` CLI and verify `Tailscale-User-Login`. |
| `host` | Bind strictly to the host's `100.x` Tailscale IP and verify callers via `WhoIs`. |

## Command Reference

| Command | Purpose |
| --- | --- |
| `world status` | Screen geometry, active window, open apps, cursor, permissions, Tailscale state |
| `world see [-o path] [--format png] [--cursor] [--ax[=diff]]` | Capture screenshot + active window + cursor + optional inline AX controls |
| `world windows` | List visible windows with IDs, app, title, and bounds |
| `world open <url\|file\|app> [--wait <str>] [--see]` | Open natively and optionally wait for its window + screenshot |
| `world focus <id\|query> [--see]` | Raise and verify the frontmost window |
| `world ax [-q <str>] [--at x,y] [--press <id>]` | Query accessibility controls, hit-test a point, or press by ID |
| `world run [-s <step>...] [--coord-space image] [--see] [--cursor]` | Execute batched GUI steps (JSON stdin or `-s` DSL) with guards & settle |
| `world mcp [--with-fs]` | Built-in stdio MCP server (5 tight GUI tools by default; `--with-fs` adds `sh`/`read`/`write`) |
| `world sh <cmd>` | Run a shell command on the target machine (inherits display & a11y env) |
| `world write <remote> / read <remote>` | Direct UTF-8 file read/write with zero shell escaping |
| `world push <local> <remote> / pull <remote> [local]` | Binary file transfer up to 20 MiB |
| `world clipboard [--set <text>]` | Read or write the target machine's system clipboard |
| `world hosts discover\|add\|list\|default\|check` | Manage saved target hosts |
| `world server start\|run\|stop\|status\|install\|uninstall` | Run or manage the local/Tailscale daemon |
| `world config path\|show\|init\|theme\|open` | Inspect or edit unified `~/.world/` & `~/.world/config.js` |
| `world apps list\|init\|checkpoint\|fork\|undo` | Manage malleable native Spaces under `~/.world/apps/` |
| `world mod list\|add\|toggle\|remove` | Manage browser & OS-event mods under `~/.world/mods/` |
| `world events tail\|emit\|wait` | Stream or wait on live OS & app events |
| `world captures` / `world browser-fetch` | Query passive browser API captures & run authenticated fetches |
| `world skill` | Print the built-in agent skill prompt |

All commands accept `--json` for structured output.

### Chromium actions in a batch

If the focused Chromium browser was launched with an explicit local
`--remote-debugging-port=<port>`, you can use CSS selectors in JSON steps.
Use a dedicated test profile and keep the debugging port private. World does
not start a browser or enable debugging for you.

For example, on a page with a search form:

```sh
world run --settle 0 - <<'JSON'
[
  {"op":"fill","selector":"input[name=q]","text":"example","enter":true},
  {"op":"wait","selector":"#results","timeout_ms":8000},
  {"op":"click","selector":"#results li:first-child a"}
]
JSON
```

- `web_fill` selects the contents of a text/number/date/time input, textarea,
  or `contenteditable` element and inserts text (or clears when `text: ""`) without
  using the OS clipboard. `enter` defaults to false.
- `world ax` on a CDP-enabled Chromium tab also returns unique CSS `selector`
  hints on controls and supports `--text` (`text: true`) for instant page text extraction.
- `web_click` scrolls the element into view and clicks its center using CDP.
- `web_wait` checks visibility, not network idle. It does not require page
  focus and retries transient execution-context loss during navigation.
  `timeout_ms` defaults to 12000 and is clamped to 50–30000. Wait for a
  selector unique to the destination, not one shared by both pages.

Each step expects a unique match in the top-level document. Click and fill
wait up to two seconds for page focus and readiness, never replaying input.
Ambiguous selectors fail rather than choosing the first match. There is no desktop input fallback.
Keep visual settling enabled if you need a screenshot of the result.

## Unified `~/.world/` & Malleable `config.js`

All World state, Spaces, mods, and configuration live under `~/.world/` (override with `WORLD_HOME`):

- `~/.world/config.js` — programmable user config (themes, keybinds, custom `⌘K` commands) via `require("@world/config")`
- `~/.world/apps/` — malleable native Spaces (Rune GPU UI + `@world/api` JS runtime)
- `~/.world/mods/` — reversible browser & OS-event mods
- `~/.world/settings.json` — appearance, color theme, Tailscale & sidebar state
- `~/.world/browser-extension/` — unpacked Chrome/Chromium extension (`world export-extension`)

## World.app (Native GPU Desktop Host)

`world-app/` is a native pure-Rust GPU desktop app built on [Rune](https://github.com/anomalyco/rune) featuring:
- **Malleable Spaces** with live reload, multi-window pop-outs (`⌘⇧O`), collapsible sidebar (`⌘\`), and full light/dark theming
- **Command Palette (`⌘K` / global `⌘⇧K` & `⌘⇧\`)** with instant Space switching, direct agent dispatch, and custom commands from `~/.world/config.js`
- **Live OS-Wide Inspector (`⌥⇧+Hover` → Click)** to target any UI element on screen and send structured AX + screenshot context to an agent
- **Built-in Settings (`⌘,`)** for World Server, Tailscale, VS Code-style Color Themes, and `~/.world/config.js` scripting

## Agent Integrations

- **MCP (Devin, Claude Code, Codex, Cursor, Windsurf):** run `world mcp` (5 tight default tools: `world_see`, `world_run`, `world_ax`, `world_windows`, `world_clipboard`; pass `--with-fs` or `-S <remote>` to also expose `world_sh`/`world_read`/`world_write`). Screenshots return inline with compact JSON metadata, optional `ax: true | "diff"`, and image-space coordinates by default.
- **Built-in skill:** run `world skill` or load [`skills/world/SKILL.md`](skills/world/SKILL.md).
- **Pi coding agent:** drop [`pi-extension/world.ts`](pi-extension/world.ts) into `~/.pi/agent/extensions/` to expose typed `tools.world.*` codemode tools with automatic cache-friendly screenshot pruning.

## Building from Source

```bash
cargo build --release
install -m 755 target/release/world ~/.local/bin/world
```

Requirements: Rust 1.85+ (edition 2024). On Linux, X11 desktop control works out of the box (no C libraries required — uses pure-Rust `x11rb` and `zbus`). On macOS 13+, links against system Apple frameworks via Xcode Command Line Tools.

## License

MIT
