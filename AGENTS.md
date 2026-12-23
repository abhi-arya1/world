# AGENTS.md

Repo guide for coding agents working on **World**.

## Philosophy

- We optimize for **tests, real E2E verification, and clean diffs**. Don't guess whether something compiles or works — build it, run the tests, and exercise the changed path locally.
- Keep PRs/commits focused and warning-free (`cargo test --locked` and `world-app` `cargo check` should pass with zero warnings).
- Always pass `WORLD_NO_TELEMETRY=1` when running tests or local dev commands.

## Repo layout

- `src/` — Rust CLI + daemon (`world`).
  - `src/server/` — HTTP/Unix/Tailscale Serve daemon, `/displays`, `/apps`, `/widgets`, `/notifications`, `/mcp`.
  - `src/displays.rs` — Isolated Displays (`CGVirtualDisplay` on macOS, `Xvfb` on Linux) + `DisplayDriver`.
  - `src/mcp.rs` — MCP server (both stdio `world mcp` and Streamable HTTP `/mcp`).
  - `src/platform/` — OS drivers (`macos.rs`, `linux.rs`, `cdp.rs`).
  - `src/telemetry.rs` — Anonymous opt-out telemetry (`world.abhia.dev/t`).
  - `src/config.rs` — All local state lives under `~/.world/` (override with `WORLD_HOME`).
- `world-app/` — Native Rune desktop app (separate Cargo workspace).
- `world-ios/` — SwiftUI + WidgetKit iOS client (`project.yml`, bundle ID `dev.abhia.world`).
- `browser-extension/` — Chrome MV3 extension.
- `site/` — Astro + Cloudflare Nimbus docs + `worker.ts` (`world.abhia.dev`).

## Verification commands

```bash
# Core Rust tests (must pass, 0 warnings)
WORLD_NO_TELEMETRY=1 cargo test --locked

# Desktop app check (must pass, 0 warnings)
(cd world-app && cargo check)

# Linux full E2E SLA suite (when Xvfb + Chromium available)
WORLD_NO_TELEMETRY=1 python3 scripts/e2e_sla.py --bin target/release/world --check-static

# Docs & Worker site build
(cd site && bun run build)

# Shell script syntax
bash -n install.sh world-app/bundle-mac.sh
```

## Invariants to preserve

1. **`install.sh` is mirrored**: `install.sh` and `site/public/install.sh` must stay byte-identical.
2. **All runtime files live in `~/.world/`**: never scatter config/state across `~/.config/world` or `~/.local/share/world`.
3. **Telemetry privacy**: never send IPs, window titles, URLs, prompts, file paths, or screenshots to `/t`. Any new event must be added to the allowlist in `site/worker.ts` and documented in `site/src/content/docs/docs/telemetry.mdx`.
4. **Tailscale auth**: `/mcp` and Serve routes must stay owner-only by default via `Tailscale-User-Login` (and `/mcp` off by default unless `mcp_http_enabled` is enabled).
5. **Docs links**: when referencing repo files in `site/src/content/docs/docs/`, link directly to `https://github.com/abhi-arya1/world/blob/main/<path>`.
