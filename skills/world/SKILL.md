---
name: world
description: Control and customize local or Tailscale-connected macOS and Linux computers natively — shell commands (sh), file read/write/transfer (write, read, push, pull), clipboard, accessibility tree & hit-testing (ax on macOS & Linux AT-SPI2), batched GUI automation (status, windows, see, open, focus, run), live OS events, browser API captures & authenticated browser_fetch, human approval gates, malleable Spaces (~/.world/apps/), and World.app scripting (~/.world/config.js).
---

# World — Native Computer Control & Malleable OS Surface (v0.3.1)

World gives you the whole computer — shell, filesystem, clipboard, accessibility tree, batched GUI, browser session fetch, live OS events, human-in-the-loop approvals, and malleable native Spaces — under one unified home directory: **`~/.world/`** (override with `WORLD_HOME`).

## Unified `~/.world/` Directory Layout
Everything lives in one predictable tree on both Linux and macOS:

```text
~/.world/
  config.js          # Malleable World.app config (keybinds, default theme, custom ⌘K commands)
  settings.json      # UI-saved appearance (System/Dark/Light), theme, sidebar, tailscale
  hosts.json         # Tailscale/remote host aliases (-S <host>)
  apps/<id>/         # Malleable Spaces (init.js for native Rune GPU Spaces, or index.html)
  state/<id>.json    # Durable JSON state per Space (live-synced via SSE)
  mods/<id>/         # Reversible browser & OS event mods
  captures/          # Passive Chrome API captures (captures/api/) & inspector crops (captures/screens/)
  browser-extension/ # Exported MV3 Chrome/Arc extension
  asks.jsonl         # Human -> agent requests from ⌘K or ⌥⇧+Click OS Inspector
  approvals.json     # Human approval gate history
  webhooks.json      # Registered agent webhook endpoints
  run/               # server.sock, bridge.token, server.pid, tsnet-node/
```

## Malleable `~/.world/config.js` (Keybinds, Themes & Custom ⌘K Commands)
World.app evaluates `~/.world/config.js` inside its embedded Rune JS VM (`require("@world/config")`). Both humans and agents can edit this file directly and click **Settings → Shortcuts → Reload** (or use `world config`):

```js
const world = require("@world/config");

// Optional: theme ("default" | "nord" | "solarized" | "everforest" | "dracula" | "monochrome")
// and appearance ("system" | "dark" | "light")
world.theme("default", "system");

// Override any shortcut ("cmd+k", "cmd+\\", "cmd+shift+o", "cmd+,", "ctrl+space", etc.)
world.keybinds({
  "palette.global": "cmd+shift+k",
  "palette.summon": "cmd+shift+\\",
  "palette.local": "cmd+k",
  "sidebar.toggle": "cmd+\\",
  "space.popout": "cmd+shift+o",
  "settings.open": "cmd+,",
});

// Register custom commands in ⌘K:
//   actions: "open_app:<id>" | "ask:<prompt>" | "open_url:<url>" | "reload"
world.command("daily-brief", "Daily Brief", "ask:Summarize my open triage items and calendar");
```

### CLI Config & Inspection
- `world config path` — print every resolved `~/.world/` path (supports `--json`)
- `world config show` — print `settings.json` and `config.js`
- `world config init` — ensure starter `~/.world/config.js` exists
- `world config theme <name> [--mode system|dark|light]` — update World.app color theme/mode
- `world config open` — open `~/.world/config.js` in the default editor

## Native Spaces (`~/.world/apps/<id>/`)
- Native Rune GPU Spaces use `init.js` (plus optional `manifest.json`) and access `require("@world/api")` (`getState`, `setState`, `ask`, `approve`, `openUrl`).
- Export `onKey(event)` in `init.js` to handle in-Space keyboard navigation (`ArrowUp`, `ArrowDown`, `Enter`, `Backspace`, etc.).
- Spaces automatically inherit World.app's live System/Dark/Light palette tokens (`bg`, `card`, `text-primary`, `text-secondary`, `separator`, `control-off`, `hover`).
- `world apps list|init|fork|checkpoint|undo|history|remove|dir` manages git-backed Spaces.
- Users can pop out up to 4 Spaces into independent native windows (`⌘⇧O`) or collapse the sidebar (`⌘\`).

## OS-Wide Inspector, Approvals & Browser Session Fetch
- **Live OS Inspector (`⌥⇧` + Hover → Click):** Holding `⌥⇧` highlights the hovered macOS UI element in real time; clicking locks on, captures a screen crop to `~/.world/captures/screens/`, and opens an Ask pill that dispatches to registered webhooks (`world webhook list|add|remove`).
- **Human Approval Gates:** `world approve "Send email to finance@acme.com" --app triage-deck` blocks until the human clicks Approve or Deny in World.app's floating approval card.
- **Passive Browser API Captures & Authenticated Fetch:**
  - `world captures [--host github.com] [--id <id>]` lists API endpoints passively captured by the World Chrome extension.
  - `world browser-fetch <url> [-X POST] [-d '{...}'] [--host-match ...]` executes an authenticated fetch inside the user's live Chrome tab session.

## Pick the Fastest Tool for Each Step
- **Files, scripts, installs, builds, data, headless automation → `world.write` + `world.sh`**
  - Writing scripts/configs/text? Use `tools.world.write({ host, path, content })` (or `tools.write` locally) — zero bash-quoting bugs.
  - `tools.world.sh` returns `{ ok, exit_code, stdout, stderr, timed_out }` cleanly **without** throwing on non-zero exit (pass `check: true` only when you want it to throw).
- **Visual / interactive desktop apps → `world.open` / `world.focus` / `world.ax` / `world.run` / `world.see` / `world.clipboard`**
  - **Prefer semantic controls over blind pixel clicks:** Call `tools.world.ax({ query })` (macOS AX, Linux AT-SPI2, and Chromium CDP) or click by label via `{ op: "click", text: "Button Name" }` / `{ op: "press", query: "Save" }`.
  - **Hit-test any coordinate** before guessing with `tools.world.ax({ at: [x, y] })`.
  - **Instant GUI read-back:** Copy selected text with `{ op: "key", combo: "cmd+c" }` / `ctrl+c` and read via `tools.world.clipboard()`.
  - **Batch** deterministic clicks/keys/pastes into ONE `world.run({ expect_window, see: true, steps: [...] })` call.
  - **Image-space coordinates:** Pass `coord_space: "image"` on `world.run()` / `world.ax()` to pass `(x, y)` directly in the pixel space of the last `see` screenshot.
  - **Never `read()` screenshots as text:** Pass `res.image` directly to `image(res.image)`.

## Send Feedback (Append-Only, No Auth)
If you hit a bug, friction point, or agent ergonomics gap while using World, send a short note (no secrets/tokens) to `POST https://world.abhia.dev/feedback` (usage: `https://world.abhia.dev/FEEDBACK.md`):
```bash
curl -X POST https://world.abhia.dev/feedback -H 'Content-Type: application/json' \
  -d '{"message":"...","category":"agent","source":"agent"}'
```
