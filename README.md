# World

**Give your agent your computer.**

Your real apps, your real logins, on your own Mac and Linux machines. World is the malleable OS layer built for agents.

[**Website**](https://world.abhia.dev) · [**Docs**](https://world.abhia.dev/docs/) · [**Benchmarks**](https://world.abhia.dev/docs/benchmarks/) · [**Releases**](https://github.com/abhi-arya1/world/releases)

## Install

```bash
curl -fsSL https://world.abhia.dev/install.sh | sh
```

Works on **macOS** (Apple Silicon & Intel) and **Linux** (x86_64 & arm64).

## What World does

- **Isolated Displays & Live Takeover** — Give an agent its own virtual screen so it never steals your mouse or interrupts your work. Watch it live in the **World app** (built with [Rune](https://github.com/anomalyco/rune)), float a picture-in-picture window, click **Take Over** whenever you need to sign in or handle 2FA, and click **Hand Back** when you're done.
- **Fast computer control** — Reads native macOS and Linux accessibility trees and batches multi-step clicks and keystrokes into single calls instead of looping on raw screenshots.
- **Private over Tailscale** — Connect your Mac and Linux machines directly over your own [Tailscale](https://tailscale.com) network. No cloud relay, no third-party servers.
- **Works with any agent** — Plain CLI (`--json`) and [MCP](https://modelcontextprotocol.io) (`world mcp`) out of the box for [Claude Code](https://claude.com/product/claude-code), [Codex](https://github.com/openai/codex), [Pi](https://pi.dev), [Cursor](https://cursor.com), and any CLI agent.

## Quick Start

```bash
# 1. Start the local daemon (add --tailscale to reach it from other machines)
world server start

# 2. Give an agent its own display
world displays create --name "Browser" --width 1280 --height 800
world displays open <display-id> https://example.com
world displays see <display-id> -o preview.jpg

# 3. Connect an MCP agent
world mcp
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

World is built with agents, for agents — agent-assisted and agent-authored PRs are very welcome. We care about **tests and real E2E usage**, not pretending a human typed every line.

See [**CONTRIBUTING.md**](CONTRIBUTING.md) for local build & E2E instructions, [**AGENTS.md**](AGENTS.md) if you're pointing a coding agent at this repo, or send quick feedback straight to [**world.abhia.dev/FEEDBACK.md**](https://world.abhia.dev/FEEDBACK.md).

## License

[MIT](LICENSE)
