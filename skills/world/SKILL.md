---
name: world
description: Control local or Tailscale-connected macOS/Linux computers via shell (sh), files (push/pull), and batched native GUI (see/run/open/focus/windows/ax).
---

# World — Unified Computer Control (Shell + Files + Native GUI)

**Rule #1 — Shell first, GUI only for actual UI.**
Never use Finder, text editors, or GUI copy-paste for file moves, creating markdown notes, reading downloads, running scripts, or checking system state. Use `world sh` (50ms, 100% deterministic) for files/data/automation, and reserve GUI (`see` / `run` / `ax`) strictly for visual/interactive apps (Desmos, browsers, Figma, Keynote, verifying visual output).

## In Pi Codemode (PREFERRED — zero bash escaping, zero temp files)
Use `tools.world.*` directly (pass `host: "macbook"` or omit for default host):
- `await tools.world.sh({ host: "macbook", command: "ls -lt ~/Downloads | head" })`
- `await tools.world.push({ host: "macbook", local: "...", remote: "~/..." })`
- `await tools.world.pull({ host: "macbook", remote: "~/...", local: "..." })`
- `const r = await tools.world.see({ host: "macbook" }); image(r.image); return { screen: r.screen, active: r.active };`
- `const r = await tools.world.open({ host: "macbook", target: "https://www.desmos.com/calculator", wait: "Desmos", app: "Chrome", see: true }); image(r.image);`
- `const r = await tools.world.run({ host: "macbook", see: true, expect_window: "Desmos", steps: [ ... ] }); image(r.image);`
- `await tools.world.windows({ host: "macbook" })` / `await tools.world.ax({ host: "macbook", query: "..." })`

**CRITICAL for viewing screenshots in codemode:**
Always call `image(r.image)` in the **same script** that took the screenshot, and return only the small metadata fields (never `return r` directly when `r.image` is present).

## Via CLI (`world -H <host> ...`)
- **Shell & Files:**
  - `world -H macbook sh "cp ~/Downloads/desmos-graph.png ~/Documents/ObsVault/ && ls -la ~/Documents/ObsVault/"`
  - `world -H macbook push ./local.txt ~/Desktop/remote.txt`
  - `world -H macbook pull ~/Downloads/desmos-graph.png ~/Temp/graph.png`
  - `world use macbook` — set default host so `-H macbook` can be omitted
- **GUI & Batching:**
  - `world -H macbook status` / `windows` / `see [-o PATH] [--region x,y,w,h]`
  - `world -H macbook open "https://www.desmos.com/calculator" --wait Desmos --app Chrome --see`
  - `world -H macbook ax [-q QUERY] [--press ax-ID] [--window WID]`
  - `world -H macbook run --see -s "click 420 240" -s "paste_enter y = sin(x)" -s "settle 600"`
  - Or stdin JSON: `world -H macbook run --see <<'JSON' ... JSON`

## Coordinates & Batching Rules
1. **Coordinates are ALWAYS logical screen pixels** (`screen: [W, H]`, e.g. `1800x1169` on Mac), even when the JPEG is scaled to `1280`px wide. Map visual positions proportionally to `0..screen[0]`, `0..screen[1]`.
2. **Batch deterministic UI sequences into ONE `run` call** (e.g. click Share → settle → click Export Image → settle → click Download PNG in one batch, NOT 3 turns).
3. **Use `settle` instead of long `sleep`s** — `{ op: "settle", max_ms: 800 }` exits early as soon as pixels stop changing (~250ms).
4. **Step ops reference (for `tools.world.run` & JSON `world run`):**
   - `{ op: "click", x, y, button?: "left"|"right"|"middle", clicks?: 1|2|3, count?, modifiers? }`
   - `{ op: "drag", x1, y1, x2, y2, ms?, count?, button? }` / `{ op: "move", x, y, instant? }` / `{ op: "scroll", x, y, dx?, dy? }`
   - `{ op: "key", combo: "cmd+n", count? }` / `{ op: "key_hold", key, ms }`
   - `{ op: "paste", text, enter? }` / `{ op: "paste_lines", lines: [...], enter?, gap_ms? }` / `{ op: "type", text, enter? }`
   - `{ op: "open", target, wait?, app?, timeout_ms? }` / `{ op: "focus", id?|query? }` / `{ op: "press", id?|query?, window? }`
   - `{ op: "expect", window?, app? }` / `{ op: "settle", max_ms? }` / `{ op: "sleep", ms }` / `{ op: "wait", window?, app?, ax?, timeout_ms? }`
