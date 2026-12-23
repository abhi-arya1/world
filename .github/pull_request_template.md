## Summary

- What changed and why:
- User-facing or contract impact:

## Design Decisions & Tradeoffs (Decision Ledger)

List every non-obvious design choice, assumption, or scope tradeoff (or write `None`):
- 

## Blast Radius

- [ ] Core CLI / MCP (`src/cli/`, `src/main.rs`, `src/mcp.rs`)
- [ ] Daemon / Transport / Auth (`src/server/`, `src/tailscale.rs`, `src/update.rs`)
- [ ] Platform backends / Displays (`src/platform/`, `src/displays.rs`)
- [ ] Companion apps (`world-app/`, `world-ios/`, `browser-extension/`)
- [ ] Docs / CI / Governance (`site/`, `docs/`, `.github/`, `scripts/`)

## Visual / UI Proof (MANDATORY for UI changes)

> **Anything that touches UI requires screenshots — no visual change is accepted without before/after screenshots, and do not add UI fluff.**

- [ ] N/A (no UI/visual files touched)
- [ ] Before/after screenshots attached below (required for any change in `world-app/`, `world-ios/`, `site/`, or `browser-extension/`)

| Before | After |
|---|---|
| <!-- attach screenshot --> | <!-- attach screenshot --> |

## Verification (Proof of Work)

Paste the exact commands run and pass/fail summary:

- [ ] `./scripts/guardrails.sh` (exit 0)
- [ ] `WORLD_NO_TELEMETRY=1 cargo test --locked` (0 failures, 0 warnings)
- [ ] `(cd world-app && cargo check)` (if `world-app/` touched)
- [ ] `(cd site && bun run build)` (if `site/` touched)
- [ ] Live E2E exercised on changed path (describe command / result below)

```text
# Paste brief verification output here
```

## Security & Trust Boundary Checklist

- [ ] External inputs (HTTP payloads, headers, URLs, CLI args) validated at the boundary
- [ ] No silent fallbacks, swallowed errors, or new `.unwrap()` in `src/cli/`
- [ ] All I/O, subprocesses, and network calls have explicit timeouts and payload bounds
- [ ] Least privilege preserved (`--no-exec`, Tailscale owner-only auth, display `423 Locked` on human takeover, bridge token auth)
- [ ] No raw secrets/tokens logged to stdout, stderr, telemetry, or traces
- [ ] `docs/API_MAP.md` updated if routes, CLI verbs, or subsystem boundaries changed
- [ ] Human owner review requested if touching auth, CI, signing, updater, `AGENTS.md`, or `scripts/guardrails.sh`
