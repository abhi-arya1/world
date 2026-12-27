# World — Security Model & Trust Boundaries

This document defines World's explicit threat model so humans and agents never weaken a boundary.

## 1. Intentional Capabilities (By Design)

World is a personal computer-use and remote-execution daemon for **your own machines**:

- **Local Unix socket (`~/.world/world.sock`, mode `0600`):** Authenticated by OS user file permissions. Only processes running as your user can connect.
- **Owner-only Tailscale remote access:** When Tailscale mode is enabled (`world server tailscale on`), World joins your tailnet as `world-<host>` via `world-tsnet` and authorizes requests strictly via Tailscale WhoIs (`Tailscale-User-Login`). Only the machine owner may execute commands, read/write files, or control displays.
- **No localhost TCP bridge:** World does not listen on `127.0.0.1` by default, eliminating browser-based CSRF and DNS-rebinding attack surfaces against local daemons.

## 2. Hard Security Boundaries

- **`--no-exec` mode:** Starting the daemon with `world server run --no-exec` disables `POST /exec` entirely.
- **Human takeover lock (`423 Locked`):** Calling `world display takeover <id>` immediately blocks all agent input and actions on that display with HTTP `423 Locked` until `world display handback <id>`.
- **Verified self-updates:** `world update` downloads official release tarballs from GitHub Releases and verifies SHA-256 checksums against `SHA256SUMS.txt` before atomically replacing `world` and `world-tsnet`.
- **No telemetry or phone-home:** World sends zero analytics, crash reports, or usage telemetry. Network traffic occurs only when you explicitly enable Tailscale or run `world update`.
- **Secret hygiene:** Never log auth keys, cookies, or environment secrets to stdout, stderr, or recording `trace.jsonl` files.

## 3. Reporting Vulnerabilities

If you find a security issue, please report it privately via GitHub Security Advisories at https://github.com/abhi-arya1/world/security/advisories/new rather than opening a public issue.
