# World

**Give your AI agents a real computer — and stay in control.**

World is a fast, local desktop app and CLI for macOS and Linux. It lets AI agents see the screen, click, type, run commands, and work inside their own private virtual displays while you keep using yours — locally or across your own machines over Tailscale.

[**Website**](https://abhi-arya1.github.io/world) · [**Docs**](docs/README.md) · [**Quick Start**](docs/getting-started.md) · [**Releases**](https://github.com/abhi-arya1/world/releases)

---

## Why World

### Isolated Displays & Live Takeover
Give an agent its own virtual screen so it never steals your mouse or interrupts your work. Watch what it's doing live inside **World.app**, pop it out into a floating picture-in-picture window, click **Take Over** whenever you need to sign in or step in, and click **Hand Back** when you're done.

### Fast Computer Control in One Tool
Instead of juggling separate scripts for screenshots, clicks, files, and shell commands, World puts everything behind one fast interface. Agents can inspect real UI buttons, run multi-step actions in a single round trip, and read or write files without escaping headaches.

### World.app & Custom Workspaces
World comes with a fast native desktop app where your agents can build custom tools and workspaces (**Spaces**). Press **`⌘K`** to jump anywhere or ask an agent to do something, or hold **`⌥⇧`** and click any button on your screen to point an agent right at it.

### Private by Default, Yours to Customize
Everything stays on your own machines — no cloud relay, no third-party servers, and no API keys to rotate. Connect your Mac and Linux machines over Tailscale so only your own account can reach them. Customize themes, shortcuts, and custom commands in a single file: `~/.world/config.js`.

---

## Install

```bash
curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh
```

Works on **macOS** (Apple Silicon & Intel) and **Linux** (x86_64 & arm64).

---

## Quick Start

### 1. Start World on the machine you want to control

```bash
world server start --tailscale
```

On macOS, World will prompt you to grant **Screen Recording** and **Accessibility** permissions. On Linux, it works out of the box.

### 2. Give an agent its own display

```bash
world displays create --name "Browser" --width 1280 --height 800
world displays open <display-id> https://example.com
world displays see <display-id> -o preview.jpg
```

Open **World.app → Displays** to watch it live, float it as a picture-in-picture window, or take over directly.

### 3. Connect your AI agent

```bash
world mcp
```

Works out of the box with **Devin**, **Claude Code**, **Codex**, **Cursor**, **Windsurf**, and **Pi**. See the [Agent Integrations guide](docs/agents.md) for copy-paste configs.

---

## Documentation

| Guide | What it covers |
| --- | --- |
| [**Getting Started**](docs/getting-started.md) | Installation, macOS/Linux permissions, and running your first commands |
| [**Isolated Displays**](docs/displays.md) | Creating virtual screens, live picture-in-picture, and Take Over / Hand Back |
| [**World.app**](docs/world-app.md) | Spaces, `⌘K` Command Palette, `⌥⇧+Click` Inspector, and Settings |
| [**Agent Integrations**](docs/agents.md) | Connecting Devin, Claude Code, Codex, Cursor, Pi, and MCP |
| [**Multi-Machine & Tailscale**](docs/tailscale.md) | Controlling your Mac or Linux machines securely over Tailscale |
| [**Customization & `~/.world/`**](docs/customization.md) | Themes, shortcuts, `~/.world/config.js`, and browser extensions |
| [**CLI Reference**](docs/cli-reference.md) | Complete command list, batched actions, and browser automation |

---

## Building from Source

Requires Rust 1.85+ (edition 2024).

```bash
cargo build --release
install -m 755 target/release/world ~/.local/bin/world
```

## License

MIT
