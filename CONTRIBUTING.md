# Contributing to World

World is a minimal, pure-Rust multi-machine daemon and CLI for macOS and Linux.

We optimize for **working software proven by tests, clean diffs, and real end-to-end usage**.

## Development Setup

```bash
# Build & run unit tests
cargo test

# Zero-warning lint check
cargo clippy --all-targets -- -D warnings

# Repository guardrails (800 LOC cap, no env::set_var, tests)
./scripts/guardrails.sh
```

## How We Review PRs

1. **Keep scope tight.** One problem or feature per PR. Don't add background state machines, extra runtimes, or telemetry.
2. **Prove it works.** Run `./scripts/guardrails.sh` and `cargo clippy --all-targets -- -D warnings`, and exercise the change against a real local daemon (or display).
3. **Add tests** for new parsing, routing, or state transitions.
4. **Stay under 800 LOC per file** in `src/` (enforced by `scripts/guardrails.sh`).
5. **Be honest about platform coverage.** Call out macOS-only or Linux-only paths you couldn't test locally.

Read [`AGENTS.md`](AGENTS.md) and [`docs/API_MAP.md`](docs/API_MAP.md) before making structural changes.
