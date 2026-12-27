# World — Design & Architecture Standards

World is a headless-first, pure-Rust CLI and daemon for macOS and Linux.

## 1. CLI Ergonomics

- **Compact, explicit command surface:** `status`, `doctor`, `setup`, `sh`, `fs`, `clipboard`, `windows`, `see`, `open`, `focus`, `ax`, `do`, `run`, `display`, `hosts`, `server`, `skill`, `update`.
- **Canonical targeting:** `-S/--host <name|ip|url>` for remote Tailscale machines, `-D/--display <id>` (or `WORLD_DISPLAY`) for isolated virtual displays.
- **`--json` is output-only everywhere.** Structured inputs use flags or stdin.
- **Single duration grammar:** `--timeout <duration>` accepts `500ms`, `30s`, `5m`.
- **Zero-JPEG default on action chains:** `world do ... --then ax` skips JPEG capture unless `--then see` is requested, keeping latency and token cost low.
- **No silent auto-start:** If the daemon isn't running, commands fail fast with `world server start` rather than spawning background daemons behind your back.

## 2. Explicit State Only

- **No hidden server caches:** No server-side `last_view` coordinate cache or `last_ax_hash` diff state. Every `/see` and `/ax` call is stateless and deterministic.
- **Explicit display lifecycle:** Displays live until `world display rm <id>` or daemon shutdown — no background TTL reaper killing active sessions.
- **Explicit control handoff:** Display control has two explicit states (`agent` | `human`), toggled only via `world display takeover` / `handback`. While `human`, agent actions deterministically return HTTP `423 Locked`.
- **Explicit recording state machine:** `DisplayRecorder` uses a single validated `RecordingState` enum (`Recording -> Finalizing -> Stopped | Failed`).

## 3. Transport & Boundaries

- **Local transport:** Unix domain socket at `~/.world/world.sock` (mode `0600`). No localhost TCP bridge.
- **Remote transport:** Owner-only Tailscale HTTPS via `world-tsnet` (or host `tailscaled`), authenticated by `Tailscale-User-Login`.
- **Module size cap:** Every Rust file in `src/` stays `<= 800` LOC, enforced by `./scripts/guardrails.sh`.
- **Zero unsafe env mutation:** No `std::env::set_var` or `remove_var` anywhere in `src/`.
- **Zero compiler/clippy warnings:** `cargo clippy --all-targets -- -D warnings` must pass cleanly.
