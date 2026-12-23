---
title: "Connect Your AI"
description: "Use World with Claude Code, Codex, Pi, Cursor, or any CLI/MCP agent."
---

World works with any AI agent that can run terminal commands or talk to a local HTTP API.

## Using the CLI directly

Most coding agents ([Claude Code](https://claude.com/product/claude-code), [Codex](https://github.com/openai/codex), [Pi](https://pi.dev), [Cursor](https://cursor.com)) can call `world` directly in bash with `--json` for structured output, or connect via [MCP](https://modelcontextprotocol.io) (`world mcp`):

```bash
world status --json
world see --out screen.jpg --json
world click 640 400 --json
world type "hello world" --json
world displays create --name "Browser" --json
```

## Why agents work faster with World

Instead of guessing from raw screenshots alone, World gives agents:

- **Native accessibility trees** — exact button labels, roles, and bounds on macOS and Linux.
- **One-shot batched actions** — `world run` executes multiple clicks, keystrokes, and waits in a single round trip.
- **Built-in browser fetch** — call authenticated APIs through your browser session when clicking through a UI is unnecessary.

## Remote machines

Pass `-S <host>` (or set `WORLD_SERVER`) to let an agent running on another machine or cloud VM control any Mac or Linux desktop over [Tailscale](https://tailscale.com):

```bash
world -S my-mac status
world -S my-mac displays create --name "Safari"
```
