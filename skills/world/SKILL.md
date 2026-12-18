---
name: world
description: Control local or Tailscale-connected macOS and Linux computers natively — shell commands (sh), direct file read/write/transfer (write, read, push, pull), and fast batched GUI automation (status, windows, see, open, focus, ax, run). Use whenever a task involves acting on another machine (like the user's MacBook) or interacting with desktop apps.
---

# World — Native Computer Control (v0.5.3)

World gives you the whole computer — shell, filesystem, and GUI — over one fast Tailscale surface.

## Pick the Fastest Tool for Each Step
- **Files, scripts, installs, builds, data, headless automation → `world.write` + `world.sh`**
  - Writing scripts/markdown/JSON? Use `tools.world.write({ host, path, content })` — zero bash-quoting bugs.
  - Generating graphs, charts, decks, PDFs, or driving web APIs? Script it in Python/Node/Playwright via `world.write` + `world.sh`.
  - Moving/organizing files? Always `world.sh` — never drag in Finder.
- **Visual / interactive desktop apps → `world.open` / `world.focus` / `world.run` / `world.see` / `world.ax`**
  - Use GUI when an app is genuinely visual/interactive or the user wants to see it live on screen.
  - Always **batch** deterministic clicks/keys/pastes into ONE `world.run({ expect_window, see: true, steps: [...] })` call.

## In Pi Codemode (`tools.world.*`)
Run `await api("world")` once to see exact TypeScript input & output types.

```js
// 1. Single-call situational awareness (~100ms): screen [W,H], active window, open_apps, hid_idle_ms
const st = await tools.world.status({ host: "macbook" });

// 2. Write a script cleanly (no shell escaping) and execute it
await tools.world.write({
  host: "macbook",
  path: "~/Temp/make_deck.py",
  content: pythonSource,
});
const res = await tools.world.sh({
  host: "macbook",
  command: "~/Temp/venv/bin/python ~/Temp/make_deck.py",
  timeout_ms: 120000,
});

// 3. When using GUI, batch steps with expect_window + see:true and view res.image
const gui = await tools.world.run({
  host: "macbook",
  expect_window: "Desmos",
  yield_human_ms: 300,
  see: true,
  steps: [
    { op: "click", x: 180, y: 240 },
    { op: "paste_lines", lines: ["r = \cos(4\theta)", "r = 1 + 2\cos(\theta)"], enter: true },
    { op: "settle", max_ms: 600 },
  ],
});
if (gui.image) image(gui.image);
```

## Key Rules
1. **Fail loud:** `world.sh`, `world.focus`, and `world.run` throw automatically on failure (set `allow_failure: true` / `continue_on_error: true` only if you explicitly want to handle errors inline).
2. **Coordinates are logical pixels:** Always match `status().screen` (e.g. `1800x1169`), never Retina 2x pixels.
3. **Never `read()` screenshots as text:** Pass `res.image` directly to `image(res.image)`.
4. **Always guard foreground input:** Set `expect_window` or `expect_app` on `world.run()` so clicks/keys never land in the wrong window (like Slack).
5. **CLI parity:** Outside Pi codemode, use `world -S macbook status`, `world -S macbook write ~/path < file`, `world -S macbook read ~/path`, `world -S macbook sh "cmd"`, `world -S macbook run --see -s "click 500 300"`.
