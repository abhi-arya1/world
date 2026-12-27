# World — Product Spec

> **One-sentence rule:** If a developer cannot explain World to a friend in one breath after 5 seconds, the copy failed.

## Positioning

- **Category:** Minimal multi-machine computer-use daemon and CLI for macOS & Linux.
- **Headline:** Give your agents your machines.
- **Word-of-mouth:** *"One tiny Rust binary on my Linux box and my Mac — agents run builds, transfer files, and drive isolated virtual displays across machines over Tailscale."*

## What World Is (v0.6.0)

World is a focused, single-binary daemon + CLI built for agents and developers who work across multiple machines:

1. **Shell & file transport across machines** — `world -S <host> sh`, `world -S <host> fs read|write|push|pull`, and `world -S <host> clipboard` over Unix socket locally or owner-only Tailscale remotely.
2. **Native desktop control** — `see`, `windows`, `open`, `focus`, `ax`, `do`, and `run` backed by CoreGraphics + AXUIElement on macOS and X11 + AT-SPI on Linux.
3. **Isolated virtual displays** — `world display new` gives an agent its own offscreen display (`CGVirtualDisplay` on macOS, `Xvfb` + `xfwm4` on Linux) so it never steals your mouse or focus, with explicit `takeover`/`handback` (`423 Locked` while a human is in control) and `display record` for MP4 + `trace.jsonl` proof.
4. **Tailscale mesh with zero port forwarding** — `world server tailscale on` joins your tailnet as `world-<host>` via `world-tsnet`; `world hosts discover` finds your other machines automatically.

## Explicit Non-Goals (Out of Scope)

World stays sharp by saying no to everything that belongs in a separate product:

- No desktop GUI app, iOS companion app, or browser extension.
- No widgets, apps/Spaces runtime, mods, webhooks, push relay, or telemetry.
- No Chrome CDP injection or implicit browser-session state.
- No MCP server or harness-specific plugins — agents invoke `world --json` directly via bash.
- No implicit state machines (no auto-reaping TTL timers, no hidden diff caches, no silent daemon auto-starts).

## Engineering Ethos

- **Explicit over clever.** Every side effect is an explicit command.
- **CLI-first, JSON-clean.** Every subcommand supports `--json` for agents and crisp text for humans.
- **Small blast radius.** Single Rust binary (`world`) + optional Go Tailscale helper (`world-tsnet`).
