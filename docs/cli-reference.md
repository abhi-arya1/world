# CLI Reference

Every command supports `--json` for structured output and `-S <host>` (or `WORLD_SERVER=<host>`) to target a remote machine.

## Core Commands

| Command | Description |
| --- | --- |
| `world status` | Screen geometry, active window, open apps, permissions, and Tailscale state |
| `world see [-o path] [--cursor] [--ax[=diff]]` | Capture a screenshot with optional cursor marker and UI tree |
| `world windows` | List visible windows with IDs, app names, titles, and bounds |
| `world open <url\|file\|app> [--wait <str>] [--see]` | Open natively and optionally wait for its window + screenshot |
| `world focus <id\|query> [--see]` | Bring a window to the front and verify focus |
| `world ax [-q <str>] [--at x,y] [--press <id>]` | Search accessibility controls, hit-test a point, or press by ID |
| `world run [-s <step>...] [--coord-space image] [--see]` | Execute batched GUI steps with focus guards and automatic settle |
| `world displays list\|create\|open\|see\|input\|takeover\|handback\|destroy` | Manage Isolated Displays and Live Takeover |

## Shell, Files & Clipboard

| Command | Description |
| --- | --- |
| `world sh <cmd>` | Run a shell command on the target machine |
| `world read <remote> / write <remote>` | Direct UTF-8 file I/O with zero shell escaping |
| `world push <local> <remote> / pull <remote> [local]` | Binary file transfer up to 20 MiB |
| `world clipboard [--set <text>]` | Read or write the system clipboard |

## Spaces, Config & Automation

| Command | Description |
| --- | --- |
| `world apps list\|init\|checkpoint\|fork\|undo` | Manage custom Spaces in `~/.world/apps/` |
| `world config path\|show\|init\|theme\|open` | Inspect or edit `~/.world/` and `~/.world/config.js` |
| `world mod list\|add\|toggle\|remove` | Manage reversible browser and OS-event mods |
| `world events tail\|emit\|wait` | Stream or wait on live OS and app events |
| `world captures` / `world browser-fetch` | Query passive browser API captures and run authenticated fetches |

## Server, Hosts & Agents

| Command | Description |
| --- | --- |
| `world server start\|run\|stop\|status\|install\|uninstall` | Manage the local or Tailscale daemon |
| `world hosts discover\|add\|list\|default\|check` | Discover and manage saved target machines |
| `world mcp [--with-fs]` | Run the built-in stdio MCP server |
| `world skill` | Print the built-in agent skill prompt |
| `world update` | Update `world` to the latest release |

## Batched Actions (`world run`)

Send multiple steps in a single round trip using `-s` or JSON on stdin:

```bash
world run --see --coord-space image \
  -s "click 300 180" \
  -s "paste_enter hello world" \
  -s "press Submit"
```

### Chromium CSS selectors (optional)

If Chromium is launched with `--remote-debugging-port=<port>`, you can use CSS selectors directly inside `world run` JSON steps:

```bash
world run --settle 0 - <<'JSON'
[
  {"op":"fill","selector":"input[name=q]","text":"example","enter":true},
  {"op":"wait","selector":"#results","timeout_ms":8000},
  {"op":"click","selector":"#results li:first-child a"}
]
JSON
```

- Selectors must uniquely match an element in the top-level document (ambiguous selectors fail instead of guessing).
- `world ax --text` extracts page text directly from a debugging-enabled Chromium tab.
