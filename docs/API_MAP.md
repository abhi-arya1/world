# World Architecture & API Map

Living map of World's five layers, primary HTTP/IPC contracts, and trust boundaries.
Keep this file updated whenever routes, CLI verbs, or subsystem boundaries change.

## Five-Layer Architecture

```text
1. Agent Surfaces      CLI (world) · MCP Server (stdio & /mcp) · Pi Extension (pi-extension/world.ts)
                           │  Canonical targeting: --host <name|ip>  -D <display_id>  --json
                           ▼
2. Transport & Auth    Local: ~/.world/bridge.sock (Unix) or 127.0.0.1:47831 (HTTP)
                       Remote: Tailscale (world-tsnet) HTTPS / :47831 + Tailscale-User-Login WhoIs
                       Headers: X-World-Display, X-World-Caller, X-World-Token (bridge)
                           │
                           ▼
3. Daemon Router       src/server/ (mod.rs, displays_routes.rs, comms.rs, web_routes.rs, run_engine.rs)
                       Serializes mutating input via exec_lock; enforces HTTP 423 Locked on human takeover.
                           │
                           ▼
4. Platform Backends   src/platform/macos.rs (CGVirtualDisplay, AXUIElement, CGEvent)
                       src/platform/linux.rs + linux_atspi.rs (Xvfb, xfwm4, X11/EWMH + query_tree, AT-SPI)
                       src/platform/cdp.rs (zero-crate Chrome DevTools Protocol DOM/ARIA/eval)
                           │
                           ▼
5. Companion Surfaces  world-app/ (Native Rune desktop host, tray, Inspector HUD, Ask Anything)
                       world-ios/ (SwiftUI + WidgetKit + APNs push via world.abhia.dev/push)
                       browser-extension/ (Chrome MV3 bridge, captures, browser_fetch)
```

## 1. Agent Surfaces

| Surface | Entrypoint | Core Contract |
|---|---|---|
| **CLI** | `src/main.rs`, `src/cli/`, `src/cli_parse.rs`, `src/cli_v05.rs` | ~14-command core (`see`, `do`, `open`, `sh`, `fs`, `display`, `web`, `event`, `notify`, `widget`, `approve`, `host`, `server`, `status`) + hidden back-compat aliases. |
| **MCP Server** | `src/mcp.rs` | Stdio (`world mcp`) and opt-in Streamable HTTP (`/mcp`, owner-only). Tools mirror the CLI with `display` routing on every call. |
| **Pi Extension** | `pi-extension/world.ts` | Thin TypeScript wrapper resolving `~/.world/bin/world` (with `~/.local/bin` symlink fallback). |
| **Agent Skill** | `skills/world/SKILL.md` (mirrored to `site/public/SKILL.md`) | Concise onboarding instructions for external coding agents. |

## 2. Transport & Identity

| Channel | Implementation | Trust Boundary |
|---|---|---|
| **Local Unix Socket** | `~/.world/bridge.sock` (`src/server/mod.rs`, `world-app/src/daemon.rs`) | Local OS user file permissions; preferred by `World.app`. |
| **Local HTTP** | `127.0.0.1:47831` (daemon), `127.0.0.1:47832` (local bridge) | Loopback only; bridge routes require `X-World-Token`. |
| **Tailscale Serve / tsnet** | `src/tailscale.rs`, `tsnet-helper/` | Dedicated tailnet node (`world-<host>`); owner-only by default via `Tailscale-User-Login`. |
| **Cloudflare Worker** | `site/worker.ts` (`world.abhia.dev`) | Stateless APNs relay (`POST /push`), anonymous opt-out telemetry (`/t`), append-only feedback (`/feedback`). |

## 3. Daemon HTTP Route Map (`src/server/`)

### Core Computer Use (`src/server/mod.rs`, `src/server/run_engine.rs`)
- `GET /status`, `GET /health`, `GET /me` — Daemon status, permissions, identity.
- `GET /windows` — Window list (display-scoped via `X-World-Display`).
- `POST /see` — Screenshot + optional AX tree (`--ax`).
- `POST /ax` — Accessibility tree query and element press (`ax:<id>`, `cdp:<id>`).
- `POST /run` — Batched action engine (`world do` DSL: click, type, key, scroll, drag, wait, web_click, web_fill, settle) with `--then ax|diff|see|none`.
- `POST /open`, `POST /focus`, `POST /clipboard` — App/URL launch, window focus, clipboard read/write (gated by `exec_lock` and display takeover 423).
- `POST /exec`, `POST /fs/read`, `POST /fs/write` — Shell execution and filesystem I/O (disabled under `--no-exec`).

### Virtual Displays (`src/server/displays_routes.rs`, `src/displays.rs`)
- `GET /displays`, `POST /displays`, `DELETE /displays/<id>` — Lifecycle of isolated displays (`CGVirtualDisplay` on macOS, `Xvfb` + `xfwm4` + managed Chrome CDP on Linux).
- `GET /displays/<id>/frame`, `/frame.rgba`, `/frame.json` — Low-latency (~8 FPS RGBA) live display streaming.
- `POST /displays/<id>/open`, `POST /displays/<id>/input` — Launch URL/app or send input inside a display (returns `423 Locked` when `control=human`).
- `POST /displays/<id>/takeover`, `POST /displays/<id>/handback` — Human-in-the-loop control handoff.

### Web & Browser Automation (`src/server/web_routes.rs`, `src/platform/cdp.rs`)
- `POST /web/dom`, `POST /web/eval`, `POST /web/click`, `POST /web/fill` — Direct CDP DOM/ARIA inspection and interaction on a display's managed Chrome.
- `POST /browser/fetch`, `GET /browser/jobs/next`, `POST /browser/jobs/<id>/reply` — Authenticated browser-extension fetch queue.

### Comms, Widgets & Push (`src/server/comms.rs`, `src/widgets.rs`)
- `GET /widgets`, `GET /widgets/schema`, `GET|PUT|DELETE /widgets/<id>`, `POST /widgets/<id>/action` — Structured widget CRUD, JSON schema, validation, and action dispatch.
- `GET /notifications`, `POST /notifications` — Closed-loop notifications with `dedupe_key`, desktop delivery (`osascript`/`notify-send`), and APNs fanout report.
- `GET|POST /push/devices`, `DELETE /push/devices/<token>` — iOS APNs device token registry (prunes HTTP 410 stale tokens).
- `GET|POST /webhooks`, `DELETE /webhooks/<id>` — Outbound event webhooks.

### Events, Apps, Approvals & Mods (`src/server/mod.rs`, `src/events.rs`, `src/apps.rs`, `src/mods.rs`)
- `GET /events/stream`, `POST /events/poll`, `POST /events/emit` — Reactive event bus (28 canonical kinds, `--where` filters).
- `GET|POST /apps`, `POST /apps/init|fork|remove`, `POST /ask`, `GET /asks`, `POST /asks/<id>/reply` — Spaces / Ask Anything orchestration.
- `GET|POST /approvals`, `POST /approvals/<id>/decide` — Human approval gates.
- `GET|POST /mods`, `POST /mods/init|toggle|remove` — Reversible browser/event/HUD mods.
- `GET|POST /captures`, `GET /captures/<host>` — Passive API capture store.

## 4. Key Architectural Invariants

1. **Single runtime home**: All state, sockets, tokens, and binaries live under `~/.world/` (overridable via `WORLD_HOME`).
2. **Human takeover supremacy**: Any mutating action targeting a display with `control=human` MUST fail with `HTTP 423 Locked`.
3. **Owner-only remote access**: Tailscale Serve and `/mcp` stay owner-only by default via `Tailscale-User-Login`; `/mcp` is off unless `mcp_http_enabled` is explicitly enabled.
4. **Byte-identical mirrors**: `install.sh === site/public/install.sh` and `skills/world/SKILL.md === site/public/SKILL.md`.
5. **Ratcheting modularity**: `src/**/*.rs` files are capped at 800 LOC (legacy files tracked in `scripts/file-length-allowlist.txt` may only shrink).
6. **Version lockstep**: `Cargo.toml`, `world-app/Cargo.toml`, and `world-ios/project.yml` (`MARKETING_VERSION`) stay synchronized.
