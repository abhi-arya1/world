---
name: world
description: Control local or remote macOS and Linux desktops via the `world` CLI — isolated virtual displays with live human takeover, native accessibility & batched GUI automation, shell & file ops, authenticated browser fetch, widgets, and notifications. Use whenever acting on a desktop app, isolated browser/display, or Tailscale-connected machine.
---

# World CLI

Use `world` for fast native desktop control on this machine or any Tailscale-connected desktop (`-S <host>`, or `world use <host>`).
Always pass `-D <display_id>` (or `WORLD_DISPLAY=<id>`) to keep GUI work inside an isolated virtual display instead of hijacking the user's cursor.

## Pick the right command

| Need | Command |
| --- | --- |
| Shell, builds, scripts | `world sh "<cmd>"` |
| Files (no quoting bugs) | `world read <path>`, `world write <path> <text>`, `world push`/`pull` |
| Isolated virtual display | `world displays create --name "Browser"`, then pass `-D <id>` to any GUI op |
| See screen + windows + UI | `world [-D <id>] see [--ax] [--windows] [--cursor] [-o path.jpg]` |
| Semantic UI controls | `world [-D <id>] ax [-q "Save"] [--press <id>]` |
| Fast multi-step GUI (preferred) | `world [-D <id>] run --see -s "open https://..." -s "click 420 260" -s "paste_enter hi"` |
| Pause for login / 2FA / human | `world displays takeover <id>` → wait → `world displays handback <id>` |
| Human approval gate | `world approve --action "Send email" --detail "..."` |
| Authenticated web APIs | `world captures [--host example.com]`, `world browser-fetch <url>` |
| Mobile / desktop updates | `world widgets set <id> --json '{...}'`, `world notify --title "..." --body "..."` |
| Remote desktops | `world hosts list`, `world -S <host> status` |

## Operating rules

1. **Shell & files first.** Don't automate a GUI for anything `world sh`, `world read`/`write`, or `world browser-fetch` can do directly.
2. **Isolate GUI work.** Create a virtual display (`world displays create`) and target it with `-D <id>` so you don't fight the user's mouse or focus. Destroy displays when done.
3. **Batch deterministic steps.** Combine open/wait/click/paste/key/press into a single `world run --see` call (using `-s` shorthand or JSON stdin) with `--coord-space image` (pixel coords from the last `see`).
4. **Prefer semantic controls over blind pixels.** Use `ax -q` / `-s "press Save"` / `-s "click text"` whenever accessibility exposes the control.
5. **Hand off auth and destructive steps.** Call `displays takeover <id>` for logins/2FA/captchas and `approve` before sending messages, spending money, or deleting data.

## Batching quick reference

`world run` accepts `-s` steps or JSON stdin (`{"expect_window":"...","see":true,"steps":[...]}`):
- `open <url|app>`, `focus <id|query>`, `wait <window|ax>`, `settle <ms>`, `sleep <ms>`
- `click <x> <y>`, `drag <x1> <y1> <x2> <y2>`, `scroll <x> <y> <dy>`, `press <id|query>`
- `paste <text>`, `paste_enter <text>`, `type <text>`, `key <combo>`, `web_click <sel>`, `web_fill <sel> <text>`

## Discovery & docs

- Run `world <command> --help` for exact flags (e.g. `world run --help`, `world displays --help`, `world config --help`).
- Full docs & `~/.world/` customization (`config.js`, Spaces, Tailscale `/mcp`): `https://world.abhia.dev/llms.txt` (append `.md` to any doc URL).
- Report bugs or friction (append-only, no auth, no secrets):
  `curl -sS -X POST https://world.abhia.dev/feedback -H 'content-type: application/json' -d '{"message":"...","source":"agent"}'`
