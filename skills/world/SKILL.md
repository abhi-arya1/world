---
name: world
description: Control macOS and Linux desktops natively via the pure-Rust `world` CLI (screenshots, window management, Accessibility controls, and high-speed single-round-trip UI batches over Tailscale or local Unix socket). Use whenever asked to interact with GUI apps, browsers, spreadsheets, 3D tools, or remote Mac/Linux desktops.
---

# World — Native Computer-Use CLI

Drive local or Tailscale-connected macOS/Linux desktops directly via the `world` CLI (installed at `~/.local/bin/world`).
You can also run `world skill` at any time to print the live schema from the installed binary.

## 1. Pick a target (`-S` or `-H`, or default host)
```bash
world hosts list                 # Saved host aliases (e.g. macbook)
world hosts check                # Ping all hosts, show screen WxH & permissions
world hosts discover             # Scan your Tailscale tailnet for live World servers
world -S macbook status          # Detailed status (-H macbook / --host macbook also works)
```

## 2. Core mental model: Minimize LLM turns by batching!
Every round-trip between you and the desktop costs a few hundred milliseconds on the wire, whereas a model turn costs seconds.
**Rule of thumb:** Inspect once (`see` / `windows` / `ax`), then send **one** `world run --see` batch containing every deterministic step you already know (click -> paste_lines -> drags -> clicks -> settle), and verify the trailing screenshot!

### Coordinate system
- All `(x, y)` coordinates are **logical desktop pixels** matching `screen: WxH` reported by `status`/`see`/`windows` (e.g. `1800x1169` on MacBook Pro, `1280x800` on headless Xvfb).
- `see` scales the saved JPEG to `--max-width 1280` by default for fast visual reading, **but clicks/drags ALWAYS use logical `screen` coordinates**, NOT scaled JPEG coordinates! Multiply JPEG pixel coords by `(screen_w / image_w)` if you measure on a resized JPEG — or pass `--max-width 0` if you want 1:1 native pixels.

## 3. Essential Commands
| Goal | Command |
|---|---|
| Screenshot + active window + cursor | `world -S macbook see [-o ~/Temp/shot.jpg] [--region x,y,w,h] [--windows]` |
| List visible windows & bounds | `world -S macbook windows` |
| Open app, URL, or file + wait + see | `world -S macbook open "https://www.desmos.com/3d" --wait Desmos --see` |
| Focus a window by ID or title/app | `world -S macbook focus Chrome --see` |
| Inspect macOS AX controls (incl. background!) | `world -S macbook ax -q "Save" [--window <id>]` |
| Press macOS AX button natively | `world -S macbook ax --press <ax-id> [--window <id>]` |
| Single click / double / repeat | `world -S macbook click 520 238 [--double|--right|-n 3] --see` |
| Smooth drag (or multi-swipe orbit) | `world -S macbook drag 1260 760 1260 360 --ms 350 -n 3 --see` |
| Scroll (dy > 0 down, dy < 0 up) | `world -S macbook scroll 900 500 5 --see` |
| Key / chord (`cmd+l`, `cmd+shift+p`, `enter`) | `world -S macbook key cmd+l --see` |
| Paste via native clipboard (preserves user clipboard!) | `world -S macbook paste "z = sin(x)" --enter --see` |
| Type raw keystrokes | `world -S macbook type "hello" --enter --see` |

## 4. High-Speed Batching (`world run`)

### Option A: Compact `-s/--step` flags (fastest to write, zero JSON escaping)
```bash
world -S macbook run --see -o ~/Temp/step.jpg --expect-window Desmos \
  -s "click 520 238" \
  -s "paste_enter z = sin(sqrt(x^2+y^2))" \
  -s "paste_enter x^2 + y^2 + z^2 = 4" \
  -s "drag 1260 760 1260 360 350 x3" \
  -s "settle 600"
```
Compact `-s` ops: `click X Y [right|middle|double|triple|xN]`, `move X Y [instant]`, `drag X1 Y1 X2 Y2 [MS] [xN]`, `scroll X Y DY [DX]`, `key COMBO [xN]`, `key_hold KEY MS`, `type TEXT`, `type_enter TEXT`, `paste TEXT`, `paste_enter TEXT`, `open TARGET`, `focus ID_OR_QUERY`, `press ID_OR_QUERY`, `expect WINDOW`, `sleep MS`, `settle [MAX_MS]`, `wait WINDOW`, `wait_ax QUERY`.

### Option B: Full JSON `RunRequest` (stdin, `--steps JSON`, or file)
```bash
world -S macbook run --see -o ~/Temp/batch.jpg <<'EOF'
{
  "expect_window": "Desmos",
  "yield_human_ms": 250,
  "settle_ms": 450,
  "steps": [
    {"op": "click", "x": 520, "y": 238},
    {"op": "paste_lines", "lines": ["z = sin(x)", "x^2 + y^2 + z^2 = 4", "z = 0.5*cos(x) - 1.5"], "enter": true, "gap_ms": 80},
    {"op": "drag", "x1": 1260, "y1": 760, "x2": 1260, "y2": 360, "ms": 350, "count": 3, "gap_ms": 120},
    {"op": "press", "query": "Settings"},
    {"op": "settle", "max_ms": 600}
  ]
}
EOF
```

### Full JSON `Step` reference (16 ops)
- `{"op":"click","x":100,"y":200,"button":1,"clicks":1,"count":1,"gap_ms":60,"modifiers":[]}`
- `{"op":"move","x":100,"y":200,"instant":false}`
- `{"op":"drag","x1":100,"y1":200,"x2":300,"y2":400,"button":1,"ms":240,"count":1,"gap_ms":120,"modifiers":[]}`
- `{"op":"scroll","x":100,"y":200,"dx":0,"dy":5,"modifiers":[]}`
- `{"op":"key","combo":"cmd+shift+p","count":1}`
- `{"op":"key_hold","key":"space","ms":400}`
- `{"op":"type","text":"hello","enter":false}`
- `{"op":"paste","text":"exact unicode / math","enter":true}`
- `{"op":"paste_lines","lines":["row1","row2"],"enter":true,"gap_ms":70}`
- `{"op":"open","target":"https://example.com","wait":"Example","timeout_ms":5000}`
- `{"op":"focus","id":81742}` or `{"op":"focus","query":"Chrome"}`
- `{"op":"press","id":"ax-..."}` or `{"op":"press","query":"Reload","window":81742}` (presses macOS AX control directly without a separate `world ax` round-trip!)
- `{"op":"expect","window":"Desmos","app":"Chrome"}` (mid-batch focus guard)
- `{"op":"sleep","ms":200}`
- `{"op":"settle","max_ms":600}` (pixel-change early exit — returns immediately once animation stops)
- `{"op":"wait","window":"Desmos","timeout_ms":5000}` or `{"op":"wait","ax":"Save","timeout_ms":5000}`

### Safety & Coexistence Options on `RunRequest` / `world run`
- `--expect-window <substr>` / `--expect-app <substr>`: fail closed with `focus_changed` before injecting input if a popup or the user shifted focus.
- `--yield-human-ms <ms>`: abort cleanly with `human_yielded` if the user moved the mouse / pressed a key within `<ms>` or is holding a mouse button.
- `--continue-on-error`: keep running remaining steps even if one step fails.
- `--region x,y,w,h`: crop the trailing `--see` screenshot to inspect small UI details crisply.

## 5. Server & Tailscale Setup (Rex-style)
```bash
world server start --tailscale                           # Auto: joins as world-<device>.*.ts.net if tailscaled exists, else uses host Tailscale
world server start --tailscale --tailscale-mode node     # Dedicated userspace node named world-<devicename>.*.ts.net
world server start --tailscale --tailscale-mode serve    # Expose via host `tailscale serve` CLI (no extra login)
world server start --tailscale --tailscale-mode host     # Direct 100.x TCP + LocalAPI/CLI WhoIs (zero extra login, great for Mac App Store Tailscale)
world server install                                     # Auto-start at login (macOS LaunchAgent / Linux systemd --user)
```

## 6. Practical Tips
- **Prefer `paste` / `paste_lines` over `type`** for URLs, LaTeX, code, or anything with symbols — it is instant, immune to keyboard layout/autocomplete quirks, and snapshots/restores the user's full macOS pasteboard (text, images, RTF, file URLs).
- **Handle native macOS sheets/dialogs** (e.g. "Reload site?", Save sheets) via `world -S macbook ax -q "Reload"` or a `{"op":"press","query":"Reload"}` step — never blind-click modals when AX can press them cleanly.
- **Read the saved JPEG via `tools.read({ path })`** after `--see` to visually verify your work.
