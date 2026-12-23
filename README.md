# World

**Give your AI its own screen.**

Private virtual displays on your Mac and Linux machines, with 1-tap takeover from your desktop or iPhone. 6.6× cheaper than screenshot bots. Works with Claude Code, Pi, Codex, OpenCode, and Cursor.

[**Website**](https://world.abhia.dev) · [**Docs**](https://world.abhia.dev/docs/) · [**Benchmarks**](https://world.abhia.dev/docs/benchmarks/) · [**Releases**](https://github.com/abhi-arya1/world/releases)

## Install

```bash
curl -fsSL https://world.abhia.dev/install.sh | sh
```

Works on **macOS** (Apple Silicon & Intel) and **Linux** (x86_64 & arm64).

## What World does

- **Never steals your mouse** — Every agent gets its own hidden screen on your Mac or Linux computer. Keep coding, browsing, or gaming while it uses real apps in the background.
- **Jump in anytime — even from your iPhone** — Hit a login, 2FA code, or sensitive button? World pings your Mac or iPhone. Tap **Take Over** on the live stream, handle it yourself, and tap **Hand Back**.
- **6.6× cheaper & faster than screenshot bots** — Reads native macOS and Linux accessibility trees and batches multi-step clicks and keystrokes into single calls instead of looping on raw screenshots.
- **Your computers. Any AI. Zero cloud.** — Works with [Claude Code](https://claude.com/product/claude-code), [Codex](https://github.com/openai/codex), [Pi](https://pi.dev), [OpenCode](https://opencode.ai), and [Cursor](https://cursor.com) via plain CLI (`--json`) or [MCP](https://modelcontextprotocol.io). Connects your Mac, Linux, and iPhone privately over your own [Tailscale](https://tailscale.com) network.

## Quick Start

```bash
# 1. Verify setup & connect your installed agents
world setup --connect-all

# 2. Give an agent its own private screen
world display new --name "Browser" --width 1280 --height 800
world -D <display-id> open https://example.com
world -D <display-id> see --ax

# 3. Pause the agent whenever you want to step in
world display takeover <display-id>
world display handback <display-id>
```

## Benchmarks

On 10 public [CUA Driver Bench](https://github.com/trycua/cua/tree/main/libs/cua-driver-bench) desktop tasks (Linux X11, same model and prompts), World passed **10/10** at **$0.060** total cost — **6.6× cheaper** than [`computer-use-linux`](https://github.com/agent-sh/computer-use-linux) ($0.392, 10/10) and **4.1× cheaper** than [`cua-driver`](https://github.com/trycua/cua) ($0.243, 8/10), with zero tool errors.

See the [full benchmark breakdown](https://world.abhia.dev/docs/benchmarks/).

## World docs

Full docs live at **[world.abhia.dev/docs](https://world.abhia.dev/docs/)** (source in `site/src/content/docs/docs/`):

- [Getting Started](https://world.abhia.dev/docs/getting-started/)
- [Isolated Displays](https://world.abhia.dev/docs/displays/)
- [World app](https://world.abhia.dev/docs/world-app/)
- [Connect Your AI](https://world.abhia.dev/docs/agents/)
- [Tailscale & Remote Desktops](https://world.abhia.dev/docs/tailscale/)
- [Customize `~/.world`](https://world.abhia.dev/docs/customization/)
- [Benchmarks](https://world.abhia.dev/docs/benchmarks/)
- [CLI Reference](https://world.abhia.dev/docs/cli-reference/)

## Building from Source

Requires Rust 1.85+ (edition 2024).

```bash
cargo build --release
install -m 755 target/release/world ~/.local/bin/world
```

## Contributing

See [**CONTRIBUTING.md**](CONTRIBUTING.md) for local build & E2E instructions, [**AGENTS.md**](AGENTS.md) if you're pointing a coding agent at this repo, or send quick feedback straight to [**world.abhia.dev/FEEDBACK.md**](https://world.abhia.dev/FEEDBACK.md).

## License

[MIT](LICENSE)
