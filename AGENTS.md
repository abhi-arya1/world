# AGENTS.md

Repo guide for coding agents working on **World**.

## Philosophy & North Star

- **North Star**: World is *the Pi / Claude Code of computer use* — a headless-first, pure-Rust CLI + daemon giving agents isolated virtual displays, low-latency streaming, closed-loop mobile/desktop notifications, and Tailscale-authenticated remote control across macOS and Linux.
- We optimize for **tests, real E2E verification, and clean diffs**. Don't guess whether something compiles or works — build it, run the tests, and exercise the changed path locally.
- Keep PRs/commits focused and warning-free (`cargo test --locked` and `world-app` `cargo check` should pass with zero warnings).
- Telemetry is automatically disabled under `cargo test` (`cfg!(test)`) and `CI=1`; only set `WORLD_NO_TELEMETRY=1` in automated synthetic suites (e.g. `e2e_sla.py`), not during normal dogfooding or interactive usage.
- See `docs/API_MAP.md` for the living five-layer architecture and HTTP route map.

## Engineering Craft & Code Audit Mandate

Every change in this repo — human or agent — must satisfy these standards:

1. **Clear boundaries, small units**: Keep entrypoints thin (wiring/routing only), separate transport from domain logic, and give each file one clear responsibility. New `src/**/*.rs` files must stay under **800 LOC**; legacy files in `scripts/file-length-allowlist.txt` may only ratchet *down*.
2. **Explicit contracts & validated inputs**: Validate all external inputs (HTTP bodies, headers, URLs, CLI flags, env vars) at the trust boundary. No silent fallbacks or swallowed errors — fail loudly with actionable messages. Never use `.unwrap()` in `src/cli/`.
3. **Bounded I/O & least privilege**: Every subprocess, HTTP call, and read/write must have explicit timeouts and size bounds. Preserve `--no-exec`, Tailscale owner-only auth, bridge token auth, and `HTTP 423 Locked` on human display takeover.
4. **Mandatory UI screenshots & zero UI fluff**: **Anything that touches UI requires screenshots — no visual change is accepted without before/after screenshots, and do not add UI fluff.** This applies to every visual or layout change in `world-app/`, `world-ios/`, `site/`, and `browser-extension/`.
5. **Decision Ledger & Evidence**: Disclose every non-obvious design decision, tradeoff, or assumption in your final report / PR — never leave silent intent drift. Back claims with raw command output, diffs, or screenshots, never prose alone.
6. **Shift left & prove empirically**: Whenever a mistake or rule is discovered, shift it up the deterministic stack (types/architecture → `scripts/guardrails.sh` with fix instructions → E2E/property tests) instead of adding prose to `AGENTS.md`. Prove every claim empirically with real command output or screenshots, never prose alone.
7. **Skeptical self-audit before finishing**: Verify Scope (strictly owned files, no drive-by edits), Contracts (schemas/types/mirrors in sync), Trust boundaries (auth/SSRF/injection/no raw secrets in logs or traces), Failure modes (timeouts/cleanup), and Verification (real command output, never assumed).

## Repo layout

- `src/` — Rust CLI + daemon (`world`).
  - `src/cli/` — Modular core CLI handlers (`do_cmd.rs`, `fs_cmd.rs`, `web_cmd.rs`, `notify_cmd.rs`).
  - `src/server/` — HTTP/Unix/Tailscale Serve daemon (`mod.rs`, `displays_routes.rs`, `comms.rs`, `web_routes.rs`, `run_engine.rs`).
  - `src/displays.rs` — Isolated Displays (`CGVirtualDisplay` on macOS, `Xvfb` + `xfwm4` + Chrome CDP on Linux) + `DisplayDriver`.
  - `src/mcp.rs` — MCP server (both stdio `world mcp` and Streamable HTTP `/mcp`).
  - `src/platform/` — OS drivers (`macos.rs`, `linux.rs`, `linux_atspi.rs`, `cdp.rs`).
  - `src/telemetry.rs` — Anonymous opt-out telemetry (`world.abhia.dev/t`).
  - `src/config.rs` — All local state lives under `~/.world/` (override with `WORLD_HOME`).
- `world-app/` — Native Rune desktop app (separate Cargo workspace).
- `world-ios/` — SwiftUI + WidgetKit iOS client (`project.yml`, bundle ID `dev.abhia.world`).
- `browser-extension/` — Chrome MV3 extension.
- `site/` — Astro + Cloudflare Nimbus docs + `worker.ts` (`world.abhia.dev`).
- `docs/API_MAP.md` — Living five-layer architecture and route map.

## Verification commands (Pre-PR Gate)

```bash
# 1. Fast repository guardrails (<5s — LOC caps, mirrors, versions, syntax)
./scripts/guardrails.sh

# 2. Core Rust tests (must pass, 0 warnings; telemetry auto-disabled in cfg!(test))
cargo test --locked

# 3. Desktop app check (must pass, 0 warnings)
(cd world-app && cargo check)

# 4. Linux full E2E SLA suite (when Xvfb + Chromium available)
WORLD_NO_TELEMETRY=1 python3 scripts/e2e_sla.py --bin target/release/world --check-static

# 5. Docs & Worker site build
(cd site && bun run build)
```

## Invariants to preserve

1. **Mirrors are byte-identical**: `install.sh === site/public/install.sh` and `skills/world/SKILL.md === site/public/SKILL.md`.
2. **All runtime files live in `~/.world/`**: never scatter config/state across `~/.config/world` or `~/.local/share/world`.
3. **Version lockstep**: `Cargo.toml`, `world-app/Cargo.toml`, and `world-ios/project.yml` (`MARKETING_VERSION`) must match.
4. **Telemetry privacy**: never send IPs, window titles, URLs, prompts, file paths, or screenshots to `/t`. Any new event must be added to the allowlist in `site/worker.ts` and documented in `site/src/content/docs/docs/telemetry.mdx`.
5. **Tailscale auth**: `/mcp` and Serve routes must stay owner-only by default via `Tailscale-User-Login` (and `/mcp` off by default unless `mcp_http_enabled` is enabled).
6. **Docs links**: when referencing repo files in `site/src/content/docs/docs/`, link directly to `https://github.com/abhi-arya1/world/blob/main/<path>`.
7. **Blast-radius ownership**: `.github/CODEOWNERS` guards CI, signing, updater, transport, and guardrail scripts — never weaken gates to make a PR green.
