# World — Agent & Contributor Instructions

## Architecture (v0.6.0)

`world` is a single pure-Rust binary (plus optional `world-tsnet` helper) providing CLI-only local and Tailscale cross-machine control: shell, files, clipboard, native GUI/AX, and isolated virtual displays with trajectory recording.

- **No implicit state machines.** Every stateful lifecycle (`TailscaleState`, `RecordingState`, `DisplayControl`) must be an explicit enum with validated transitions. Do not reintroduce hidden server-global `last_view` / `last_ax_hash` state, background TTL reapers, or heuristic auto-handoffs.
- **Keep modules focused and under 800 LOC.**
- **CLI-only.** Every feature is exposed via `world ...` subcommands with `--json` output and clean HTTP/1.1 daemon routes over `~/.world/run/server.sock` (0600) or Tailscale.

## Verification

Before committing:

```bash
cargo test
cargo clippy --all-targets
./scripts/guardrails.sh
```
