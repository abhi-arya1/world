# World — Design & Architecture Standards

World is a headless-first, pure-Rust CLI + daemon with native macOS/Linux desktop (`world-app`, Rune) and iOS (`world-ios`, SwiftUI + WidgetKit + Liquid Glass) companions.

## 1. CLI & MCP Ergonomics

- **Compact ~14-noun surface:** `see`, `do`, `open`, `sh`, `fs`, `display`, `web`, `event`, `notify`, `widget`, `approve`, `activity`, `host`, `server` (plus `doctor`, `setup`, `status`). Legacy commands remain hidden aliases for back-compat; top-level `--help` stays crisp.
- **Canonical targeting:** `-S/--host <name|ip>` for remote Tailscale machines, `-D/--display <id>` (or `WORLD_DISPLAY`) for isolated displays on every interaction command.
- **`--json` is output-only everywhere:** Never overload `--json` for structured input; use `--spec <file|->` or stdin for input specs.
- **Single duration grammar:** `--timeout <duration>` accepts `500ms`, `30s`, `5m` consistently.
- **Zero-JPEG default on action chains:** `world do ... --then ax` (and `--then diff`) skips JPEG capture unless `--then see` is explicitly requested, cutting latency and token cost.
- **Compact, self-describing schemas:** Flatten bounds to `[x,y,w,h]`, omit default booleans (`enabled:true`, `focused:false`), and expose live schemas (`world widget schema`, `world event kinds`) so agents never guess formats.
- **Thin MCP parity:** `world mcp` mirrors the CLI primitives and exposes `world://skill` and `world://skill/verify` as MCP resources so any agent gets exact usage on connect.

## 2. Desktop (`world-app`) & iOS (`world-ios`) UI Discipline

- **Zero UI fluff:** Keep the minimal floating pill, clean home capsule, and native Liquid Glass chrome intact. Do not add decorative chips, badges, helper banners, or extra rows without explicit user approval.
- **Mandatory before/after screenshots:** Every visual or layout change in `world-app/`, `world-ios/`, `site/`, or `browser-extension/` requires real before/after screenshots verified by a human before merge.
- **Platform-native feel:**
  - Desktop (`world-app/`, Rune): crisp macOS/Linux HIG spacing, floating PiP display viewer with instant **Take Over** / **Hand Back**, native tray, zero Electron bloat.
  - iOS (`world-ios/`, SwiftUI): native Liquid Glass toolbars, instant 8 FPS display stream, App Group-cached WidgetKit cards (no blocking network calls in `suggestedEntities`), and Live Activities for bubble-up progress & Lock Screen approvals.
- **Honest feedback:** Surfaces report real delivery/failure states (never silent fallbacks or fake `ok: true` when a downstream write or push failed).

## 3. Modular Code Architecture

- **Five clean layers** (see `docs/API_MAP.md`): Agent Surfaces -> Transport & Auth -> Daemon Router -> Platform Backends -> Companion Surfaces.
- **Strict file-length cap:** All new `src/**/*.rs` files MUST stay under **800 LOC**. Legacy files listed in `scripts/file-length-allowlist.txt` may only ratchet *down* as responsibilities are extracted into focused modules.
- **Thin entrypoints:** Route files (`src/server/*_routes.rs`) and CLI handlers (`src/cli/*_cmd.rs`) validate inputs, parse flags, and delegate to domain modules. No `.unwrap()` in non-test `src/cli/`.
- **Single home directory:** All runtime state, sockets, tokens, and configs live strictly under `~/.world/` (overridable via `WORLD_HOME`). Never scatter files across `~/.config` or `~/.local/share`.
- **Mechanical guardrails over prose:** Enforce LOC caps, mirror parity (`install.sh`, `SKILL.md`), version lockstep (`Cargo.toml`, `world-app/Cargo.toml`, `world-ios/project.yml`), and secret scanning via `./scripts/guardrails.sh`.
