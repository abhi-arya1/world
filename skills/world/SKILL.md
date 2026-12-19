---
name: world
description: Control local or Tailscale-connected macOS and Linux computers natively — shell commands (sh), direct file read/write/transfer (write, read, push, pull), system clipboard (clipboard), accessibility tree & hit-testing (ax on macOS & Linux AT-SPI2), and fast batched GUI automation (status, windows, see, open, focus, run). Use whenever a task involves acting on another machine or interacting with desktop apps.
---

# World — Native Computer Control (v0.2.0)

World gives you the whole computer — shell, filesystem, clipboard, accessibility tree, and batched GUI — over one fast surface across macOS and Linux.

## Pick the Fastest Tool for Each Step
- **Files, scripts, installs, builds, data, headless automation → `world.write` + `world.sh`**
  - Writing scripts/configs/text? Use `tools.world.write({ host, path, content })` (or `tools.write` locally) — zero bash-quoting bugs; avoid embedding large Python/HTML strings containing `$` inside JS template literals.
  - `tools.world.sh` returns `{ ok, exit_code, stdout, stderr, timed_out }` cleanly **without** throwing on non-zero exit (so sibling `Promise.all` calls are never cancelled; pass `check: true` only when you want it to throw).
- **Visual / interactive desktop apps → `world.open` / `world.focus` / `world.ax` / `world.run` / `world.see` / `world.clipboard`**
  - **Prefer semantic controls over blind pixel clicks:** Call `tools.world.ax({ query })` (works on **both** macOS AX and Linux AT-SPI2!) or click by label directly via `{ op: "click", text: "Button Name" }` / `{ op: "press", query: "Save" }`.
  - **Hit-test any coordinate** before guessing with `tools.world.ax({ at: [x, y] })`.
  - **Instant GUI read-back:** Copy selected text/cells/URLs with `{ op: "key", combo: "ctrl+c" }` (or `cmd+c` on Mac) and read exact text via `tools.world.clipboard()`.
  - **Batch** deterministic clicks/keys/pastes into ONE `world.run({ expect_window, see: true, steps: [...] })` call. Two-phase pixel-change + quiet settle runs automatically before `see: true` captures the frame (no manual `sleep` needed).
  - **Prefer `paste` over `type` for structured text/URLs/math:** `{ op: "paste", text: "..." }` inserts strings atomically without triggering auto-pairing/auto-closing editor traps (e.g., math boxes, IDEs). Use `type` only when you specifically need keystroke events.
  - **Image-space coordinates (zero mental scaling):** Pass `coord_space: "image"` on `world.run()` / `world.ax()` (or `--coord-space image` on CLI) to pass `(x, y)` directly in the pixel space of the last `see` screenshot — World automatically maps both downscale factors and cropped `region` offsets back to logical desktop coordinates. Pass `cursor: true` (`--cursor`) on `see` / `run` to draw a high-contrast crosshair at the current pointer.
  - **Screenshots & PNG export:** `world.see({ format: "png", save_as: "~/Temp/out.png", max_width: 0 })` saves a lossless full-res PNG on the **local caller machine** in one call (use `world.push` if you also need that file on a remote host).

## Chromium forms and navigation

For an active Chromium window with an explicit local `--remote-debugging-port`,
use unique top-level CSS selectors in `world.run` JSON steps:

```js
await tools.world.run({ settle_ms: 0, ax: "diff", steps: [
  { op: "fill", selector: "input[name=q]", text: "pathlib", enter: true },
  { op: "wait", selector: "#results", timeout_ms: 8000 },
  { op: "click", selector: "#results li:first-child a" },
] });
```

- `world.ax()` on a CDP-enabled Chromium tab automatically includes a unique CSS `selector` field on controls (directly usable in `web_fill`/`web_click`/`web_wait`), and `world.ax({ text: true })` extracts visible page `innerText`, URL, and title in ~5 ms with zero scrolling.
- `web_fill` replaces text in inputs (including `number`/`date`/`time`), textareas, and `contenteditable` editors without using the clipboard (pass `text: ""` to clear). `enter` defaults to false.
- `web_click` scrolls to center and clicks the matching element (including styled `<label>`-backed checkboxes). Both input steps wait up to two seconds for focus and readiness; neither retries dispatched input.
- `web_wait` waits for visibility without requiring page focus. It tolerates navigation context loss; `timeout_ms` defaults to 12000 (clamped to 50–30000). Wait for a selector unique to the destination.
- Ambiguous matches fail. If a control has no `selector` and only a `cdp:N` ID, use `{ op: "press", id: "cdp:N" }`.

## In Pi Codemode (`tools.world.*`)
Inspect any tool's exact signature via `await api("world__run")` or `await describeNamespace("world")`.

```js
// 1. Single-call orientation (~50ms): screen [W,H], active window, open_apps, accessibility
const st = await tools.world.status();

// 2. Write a file cleanly (no shell escaping) and execute via shell (non-throwing by default)
await tools.world.write({ path: "~/Temp/job.py", content: source });
const res = await tools.world.sh({ command: "python3 ~/Temp/job.py" });

// 3. Semantic GUI batch with focus guard + automatic post-action settle + PNG screenshot
const gui = await tools.world.run({
  expect_window: "Browser",
  see: true,
  steps: [
    { op: "click", text: "Search" },
    { op: "paste", text: "query", enter: true },
    { op: "scroll", dy: 5 },
  ],
});
if (gui.image) image(gui.image);

// 4. Read exact GUI text via clipboard (no OCR needed)
const clip = await tools.world.clipboard();
```

## Key Rules
1. **Coordinates:** Default is logical desktop pixels (`status().screen`). Pass `coord_space: "image"` to click directly in the last `see` screenshot's pixel space without multiplying by `scale_x`/`scale_y`.
2. **Never `read()` screenshots as text:** Pass `res.image` directly to `image(res.image)`.
3. **Always guard foreground input:** Set `expect_window` or `expect_app` on `world.run()` so clicks/keys never land in an unintended window.
4. **URLs with `open`:** `world.open({ target: "https://...", wait: true, see: true })` waits smartly for the browser window without matching the raw URL string against the page title.
