---
name: world
description: Control local or remote macOS and Linux desktops via the `world` CLI — isolated virtual displays with live human takeover, semantic AX/DOM automation, shell & file ops, authenticated web fetch, reactive events, widgets, and notifications. Use whenever acting on a desktop app, isolated browser/display, or Tailscale-connected machine.
---

# World CLI

Use `world` for fast native computer control on this machine or any Tailscale-connected desktop (`-S <host>`, or `world host use <host>`).
Always pass `-D <display_id>` (or `WORLD_DISPLAY=<id>`) on interaction commands to keep GUI & browser work inside an isolated virtual display instead of touching the user's cursor.

## Core commands (~12 primitives)

| Need | Command |
| --- | --- |
| Observe screen + UI | `world [-D <id>] see [--ax] [--windows] [-o shot.jpg]` |
| Act (single or batched) | `world [-D <id>] do "click @e12" --then ax` / `world [-D <id>] do -s "open https://..." -s "fill #q hi" --then see` |
| Open URL, app, or file | `world [-D <id>] open <target> [--wait <str>]` |
| Shell commands | `world sh "<cmd>"` |
| Files (no quoting bugs) | `world fs read <path>`, `world fs write <path> <text>`, `world fs push/pull` |
| Virtual display lifecycle | `world display ls\|new\|rm\|takeover\|handback` (`--allow-domains`, `--approve-actions`, `--redact-secrets`) |
| Display recordings | `world display record start\|stop\|status <display_id>` (MP4 + trace) |
| iPhone Live Activities | `world activity start\|update\|end\|ls` |
| Browser DOM & auth fetch | `world [-D <id>] web dom\|eval\|click\|fill\|fetch\|captures` |
| Reactive OS events | `world event kinds\|tail\|wait\|watch [--where app=Chrome] [--timeout 15s]` |
| Unified webhooks | `world webhook add <url> --event "activity.*" --event "display.*"` (or `*`, plus per-item `webhook_url` / `--webhook`) |
| Notifications | `world notify --title "..." --body "..." [--dedupe-key <k>]` (returns delivery report) |
| Human approval gate | `world approve "Send email" --detail "..."` |
| Glanceable mobile widgets | `world widget schema\|ls\|set [--preview|--dry-run]\|get\|rm` |
| Remote hosts, mods, daemon | `world host ls\|use`, `world mod ls\|init\|enable`, `world server status\|start\|stop` |

## Operating rules

1. **Shell & files first.** Never automate a GUI for anything `world sh`, `world fs`, or `world web fetch` can do directly.
2. **Isolate & scope GUI work.** Create a display with `world display new --name "Work" [--allow-domains a,b] [--approve-actions pay,delete] [--redact-secrets]` and pass `-D <id>` to `see`, `do`, `open`, and `web`. Record proof with `world display record start|stop <id>` and remove with `world display rm <id>` when done.
3. **Prefer semantic targets over blind pixels.** Use `world [-D <id>] do ... --then ax` or `world [-D <id>] web dom` to target `@eN` / `ax-...` / `cdp:N` / CSS selectors instead of guessing coordinates.
4. **Batch deterministic steps.** Chain open/wait/click/fill/key into a single `world do` call with `--then ax` (fast text diff) or `--then see` (screenshot when pixels matter).
5. **Wait reactively, never sleep-loop.** Use `world event kinds` to discover schemas and `world event wait -k <kind> --where key=val --timeout 15s` instead of polling.
6. **Self-describe before writing specs.** Run `world widget schema` before `world widget set <id>`, and verify layout with `--preview` or `--dry-run`. Compose freely (`columns`/`hstack`, `vstack`, `card`, `sparkline`, `gauge`, `pills`, `image`, `hide_header`, custom hex colors); `actions` are optional — omit filler Refresh buttons on read-only widgets (iOS WidgetKit reloads on its own ~15–60 min budget).
7. **Hand off auth and destructive steps.** Call `world display takeover <id>` for logins/2FA/captchas (`handback` when done) and `world approve` before sending messages, spending money, or deleting data.

## Discovery & docs

- Add `--json` to any command for machine-readable output; run `world <cmd> --help` for exact flags.
- Full docs & `~/.world/` customization (`config.js`, Spaces, Tailscale `/mcp`): `https://world.abhia.dev/llms.txt`.
- Report bugs or friction (append-only, no auth, no secrets):
  `curl -sS -X POST https://world.abhia.dev/feedback -H 'content-type: application/json' -d '{"message":"...","source":"agent"}'`
