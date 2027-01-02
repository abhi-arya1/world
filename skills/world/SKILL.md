---
name: world
description: Control local or Tailscale-connected macOS & Linux machines via the world CLI — shell, files, clipboard, native GUI/AX, and isolated virtual displays.
---

# World CLI

`world` is a single-binary pure-Rust daemon + CLI for controlling local and Tailscale-connected macOS & Linux machines.

## Targeting a machine or virtual display

- Local machine: omit `-S`
- Remote machine over Tailscale: `world -S <host> ...` (or `world hosts discover --add`)
- Isolated virtual display: `world -D <disp-id> ...` (combines with `-S <host>`)
- Machine-readable output: pass `--json`

## Core commands

### Status & hosts
- `world status` — platform, screen dimensions, permissions, Tailscale identity
- `world hosts ls | add | rm | default | check | discover --add`

### Shell, files & clipboard
- `world sh "<command>" [--cwd <dir>] [--cmd-timeout 30s]`
- `world fs read <remote>`
- `world fs write <remote> --content "<text>"` (or pipe stdin)
- `world fs push [-r] <local> <remote>` / `world fs pull [-r] <remote> [local]`
- `world cp [-r] <src> <dst>` (scp-style: `world cp -r ./dist mac:~/dist`)
- `world clipboard` / `world clipboard "<text>"`

### Native GUI & accessibility
- `world windows` — list windows, active window, pointer
- `world see [--out path] [--ax] [--cursor] [--region x,y,w,h]` — screenshot + optional native AX controls
- `world ax [--query <text>] [--press <id>] [--at x,y] [--text]`
- `world open "<app|url|path>" [--wait <substr>] [--see]`
- `world focus "<id|title|app>" [--see]`
- `world do "<step1>" "<step2>" ... [--then ax|see|both|none]`
  - Step DSL: `click X Y`, `click "Sign in"`, `press ax-123`, `fill "Search" "query" --enter`, `type "hello" --enter`, `paste "text" --enter`, `key cmd+l`, `drag x1 y1 x2 y2`, `scroll x y dy`, `open TARGET`, `focus QUERY`, `expect WINDOW`, `sleep 500ms`, `wait text:'Done' 5s`, `wait window:'App' 5s`, `wait settle 2s`

### Isolated virtual displays & trajectory recording
- `world display new [--name <name>] [--width 1280] [--height 800]`
- `world display ls` / `world display rm <id>`
- `world display open <id> <target>` / `world display frame <id> [-o path]`
- `world display takeover <id>` (pauses agent mutations & prints the live `https://<host>.ts.net/displays/<id>` viewer URL) / `world display handback <id>`
- `world display record start <id> [--fps 6] [--out path.mp4]`
- `world display record status <id>` / `world display record stop <id>`

### Daemon & maintenance
- `world server start [--tailscale] | stop | restart | status | logs | install | uninstall`
- `world server tailscale on | off | status | rename <name> | logout`
- `world doctor` / `world permissions` / `world setup --connect-all` / `world update [--check]` / `world completion zsh|bash|fish`
