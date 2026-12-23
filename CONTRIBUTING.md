# Contributing to World

World is built **with agents, for agents** — and we expect most contributions here to be agent-assisted or agent-authored too.

We haven't hand-read every line of this codebase either. Instead of pretending humans typed every character, we optimize for **working software proven by tests and real end-to-end usage**.

## How we review PRs

We care about **behavior, tests, and real usage**:

1. **Prove it works end-to-end.** Run the tests and actually exercise the feature against a local daemon, display, desktop app, or site build. Paste the real command output (and screenshots/clips for UI changes) in your PR.
2. **Add or update tests** for the behavior you touched. If you fixed a bug, add a regression test so it stays fixed.
3. **Be honest about what you tested.** Note your OS/arch and call out anything you couldn't run locally (for example, macOS-only code paths if you developed on Linux).
4. **Keep PRs focused.** One problem or feature per PR. For large architectural changes, open an issue first.

Point your coding agent at [`AGENTS.md`](AGENTS.md) — it has the repo map, invariants, and exact verification commands.

> Just want to drop a quick bug note or feature idea (from you or your agent)? Send it straight to [`world.abhia.dev/FEEDBACK.md`](https://world.abhia.dev/FEEDBACK.md) — no account required.

---

## Repo map

| Path | What it is |
| --- | --- |
| `src/` | Rust CLI, daemon, CUA drivers (macOS/Linux/CDP), Isolated Displays, MCP (`world mcp` + HTTP `/mcp`), Spaces, Widgets, Telemetry |
| `world-app/` | Native desktop app built with [Rune](https://github.com/anomalyco/rune) |
| `world-ios/` | SwiftUI + WidgetKit iOS client (`project.yml` for XcodeGen) |
| `browser-extension/` | Chrome/Chromium extension for zero-click API capture and `browser-fetch` |
| `site/` | Landing page, Cloudflare Nimbus docs, and Cloudflare Worker (`/SKILL.md`, `/FEEDBACK.md`, `/feedback`, `/t`) |
| `scripts/` | E2E SLA suite (`e2e_sla.py`), macOS signing/packaging, extension packaging |

---

## Build & test locally (E2E)

Always set `WORLD_NO_TELEMETRY=1` during local test runs so dev runs don't send telemetry pings.

### 1. Rust CLI & daemon

Requires Rust 1.85+ (edition 2024).

```bash
# Unit tests
WORLD_NO_TELEMETRY=1 cargo test --locked

# Build release binary
cargo build --release
```

**Live local E2E smoke test** (isolated display + CUA + MCP):

```bash
# Start a local daemon in foreground (or `world server start`)
WORLD_NO_TELEMETRY=1 ./target/release/world server run --no-prompt &

# Create an isolated display, navigate, screenshot, and tear down
DID=$(./target/release/world displays create --name "smoke" --width 1280 --height 800 --json | jq -r .id)
./target/release/world displays open "$DID" https://example.com
./target/release/world -D "$DID" see -o /tmp/world-smoke.jpg
./target/release/world displays destroy "$DID"
```

**Full Linux E2E & p95 latency SLA suite** (requires `Xvfb`, `xfwm4`, and Chromium/Chrome):

```bash
WORLD_NO_TELEMETRY=1 python3 scripts/e2e_sla.py --bin target/release/world --check-static
```

### 2. Desktop app (`world-app/`)

```bash
cd world-app
cargo check
cargo run
```

On macOS, build a full `.app` bundle (and optional `.dmg`/`.zip`):

```bash
./world-app/bundle-mac.sh --version dev
```

### 3. iOS app (`world-ios/`, macOS + Xcode)

```bash
brew install xcodegen
cd world-ios
xcodegen generate
xcodebuild -project WorldMobile.xcodeproj \
  -scheme WorldMobile \
  -destination 'platform=iOS Simulator,name=iPhone 16' \
  CODE_SIGNING_ALLOWED=NO build
```

### 4. Docs & site (`site/`)

Requires [Bun](https://bun.sh) (or Node 20+).

```bash
cd site
bun install
bun run dev     # local preview
bun run build   # production Astro + Nimbus + Pagefind build
```

### 5. Browser extension (`browser-extension/`)

- Load `browser-extension/` unpacked in `chrome://extensions` (Developer Mode).
- Run the web-probe test: `node scripts/web-probe.test.mjs`.
