# World — Security Model & Trust Boundaries

This document defines World's explicit threat model so humans and agents never weaken a boundary or guess the wrong tradeoff.

## 1. Intentional Capabilities (By Design)

World is a personal computer-use daemon for **your own machines**:

- **Owner-only Tailscale remote execution:** When `--tailscale` is enabled, World joins your tailnet as `world-<host>` via `world-tsnet` and authorizes requests strictly via `Tailscale-User-Login` (Tailscale WhoIs). Only the machine owner may execute commands, view displays, or use opt-in Streamable HTTP `/mcp` (off by default unless `mcp_http_enabled` is explicitly set).
- **Local Unix socket (`~/.world/bridge.sock`, mode `0600`):** Authenticated by OS user file permissions. Preferred transport for the local `world` CLI and `World.app`.

## 2. Hard Security Boundaries (Never Weaken)

### Localhost Bridge (`127.0.0.1:47832`)
- **Mandatory token auth:** Every route on `127.0.0.1:47832` requires the `0600` local `x-world-token` (query-token fallback is restricted strictly to browser-opened UI/SSE routes: `/`, `/ui`, `/app`, `/events/stream`, `/sdk/*`).
- **DNS-rebinding & CSRF defense:** Strict loopback `Host` header check (`127.0.0.1`, `localhost`, `[::1]`) and strict `Origin` / CORS allowlist. Unauthenticated requests return `401`; bad `Host` or `Origin` returns `403`.

### Non-Self-Approvable Approvals
- `POST /approvals/:id/approve` and `/deny` are **human-surface only** (native `World.app`, paired iOS device over Tailscale, or local TTY with bridge token). An untrusted agent session requesting an approval must never be able to resolve its own approval gate.

### `--no-exec` Enforcement
- When the daemon runs with `--no-exec`, shell execution (`/exec`), filesystem writes, `POST /displays/:id/open` command launches, and widget action shell dispatches are all hard-blocked — no bypass path through displays or widgets.

### Human Display Takeover (`HTTP 423 Locked`)
- When a display is in `control=human` state (explicit takeover or automatic secret/2FA handoff), every agent input, open, or automation route targeting that display returns `HTTP 423 Locked` until the human explicitly hands back control.

### Webhook SSRF Protection
- Outbound webhooks (`src/apps.rs`) validate URLs at registration **and** re-resolve DNS immediately before dispatch, blocking loopback, RFC1918 private ranges, link-local, cloud metadata (`169.254.169.254`), and IPv6 ULA/link-local addresses.

### Chrome Extension Bridge (`browser-extension/`)
- `content.js` <-> page messaging is gated by a per-tab cryptographic nonce so arbitrary webpages cannot forge extension commands. Sensitive capabilities (`clipboard`, `pi_agent_request`) are blocked from webpage origin.

### Self-Updater Integrity (`src/update.rs`)
- `world update` downloads `SHA256SUMS` from the GitHub Release and verifies the SHA-256 digest of the release archive before replacing any binary (explicit opt-out requires `WORLD_ALLOW_UNVERIFIED_UPDATE=1`).

### APNs Push Relay (`site/worker.ts` & `src/push_delivery.rs`)
- `POST https://world.abhia.dev/push` is stateless (never stores tokens or messages in D1) and enforces: 4 KB max payload, 240/hr per-token limit, 300/hr hashed per-IP limit, 20/hr per-IP bad-token breaker (`429 ip_temporarily_blocked`), and sanitized `apns-collapse-id`.
- Local delivery (`src/push_delivery.rs`) passes JSON payloads to `curl` via stdin (`@-`, never argv), persists `push-devices.json` with mode `0600`, and prunes HTTP `410` stale tokens automatically.

### v0.5.0 Daemon-Enforced Scoped Displays (Breaking the Lethal Trifecta)
- Scoped display policies are enforced **in the daemon**, never via prompt instructions:
  - `--allow-domains`: blocks navigation and `web` operations outside the allowlist with `403 policy_blocked`.
  - `--approve-actions`: requires human approval before destructive/sensitive actions (e.g. `payment`, `delete`, `send`, `download`).
  - `--redact-secrets`: masks password/OTP/token fields and auto-transitions the display to `human` control (`423 Locked`) on credential/2FA prompts.

## 3. Telemetry & Secret Hygiene

- Telemetry (`world.abhia.dev/t`, opt-out via `WORLD_NO_TELEMETRY=1`) sends anonymous event names only — **never** IPs, window titles, URLs, prompts, file paths, or screenshots.
- Never log raw tokens, cookies, API keys, or APNs private keys. `./scripts/guardrails.sh` scans tracked files for raw secrets on every commit and CI run.
