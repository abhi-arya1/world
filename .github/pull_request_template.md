## Summary

- What changed and why:
- CLI / HTTP contract impact:

## Blast Radius

- [ ] CLI & parsing (`src/cli/`, `src/cli_parse/`, `src/main.rs`)
- [ ] Daemon / Transport / Auth (`src/server/`, `src/tailscale/`, `src/update/`)
- [ ] Platform backends / Virtual displays (`src/platform/`, `src/displays/`)
- [ ] Site / Docs / CI (`site/`, `docs/`, `.github/`, `scripts/`)

## Verification

- [ ] `./scripts/guardrails.sh` (exit 0)
- [ ] `cargo clippy --all-targets -- -D warnings` (0 warnings)
- [ ] `cargo test --locked` (0 failures)
- [ ] `(cd site && bun run build)` (if `site/` touched)

## Security & Simplicity Checklist

- [ ] No implicit background state machines or silent auto-starts
- [ ] No `std::env::set_var` / `remove_var`
- [ ] Least privilege preserved (`--no-exec`, Tailscale owner-only auth, `423 Locked` on human takeover)
- [ ] `docs/API_MAP.md` updated if routes or CLI verbs changed
