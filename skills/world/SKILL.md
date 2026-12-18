---
name: world
description: Control local or Tailscale-connected macOS and Linux computers natively — shell commands (sh), direct file read/write/transfer (write, read, push, pull), and fast batched GUI automation (status, windows, see, open, focus, ax, run). Use whenever a task involves acting on another machine or interacting with desktop apps.
---

# World — Native Computer Control (v0.5.3)

World gives you the whole computer — shell, filesystem, and GUI — over one fast surface.

## Pick the Fastest Tool for Each Step
- **Files, scripts, installs, builds, data, headless automation → `world.write` + `world.sh`**
  - Writing scripts/configs/text? Use `tools.world.write({ host, path, content })` — zero bash-quoting bugs.
  - Moving/organizing files, processing data, or generating artifacts? Script it via `world.write` + `world.sh`.
- **Visual / interactive desktop apps → `world.open` / `world.focus` / `world.run` / `world.see` / `world.ax`**
  - Use GUI when an app is genuinely visual/interactive or the user wants to see/inspect it live on screen.
  - Always **batch** deterministic clicks/keys/pastes into ONE `world.run({ expect_window, see: true, steps: [...] })` call.

## In Pi Codemode (`tools.world.*`)
Run `await api("world")` once to see exact TypeScript input & output types.

```js
// 1. Single-call situational awareness (~100ms): screen [W,H], active window, open_apps, hid_idle_ms
const st = await tools.world.status({ host: "local" });

// 2. Write a file cleanly (no shell escaping) and execute via shell
await tools.world.write({ host: "local", path: "~/Temp/job.py", content: source });
const res = await tools.world.sh({ host: "local", command: "python3 ~/Temp/job.py" });

// 3. When using GUI, batch steps with expect_window + see:true and view res.image
const gui = await tools.world.run({
  host: "local",
  expect_window: "Browser",
  yield_human_ms: 300,
  see: true,
  steps: [
    { op: "click", x: 400, y: 300 },
    { op: "paste", text: "example input" },
    { op: "key", keys: "Return" },
    { op: "settle", max_ms: 500 },
  ],
});
if (gui.image) image(gui.image);
```

## Key Rules
1. **Fail loud:** `world.sh`, `world.focus`, and `world.run` throw automatically on failure (set `allow_failure: true` / `continue_on_error: true` only to handle errors inline).
2. **Coordinates are logical pixels:** Always match `status().screen`, never HiDPI 2x pixels.
3. **Never `read()` screenshots as text:** Pass `res.image` directly to `image(res.image)`.
4. **Always guard foreground input:** Set `expect_window` or `expect_app` on `world.run()` so clicks/keys never land in an unintended window.
5. **CLI parity:** Outside Pi codemode, use `world status`, `world write`, `world read`, `world sh`, `world run`.
