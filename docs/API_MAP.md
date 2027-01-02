# World API & Module Map (v0.6.5)

## Layers

1. **CLI (`src/cli/`, `src/cli_parse/`, `src/server_cmd.rs`)** — Clap command tree, DSL step parser, human/JSON formatting.
2. **Client (`src/client.rs`)** — HTTP/1.1 over local Unix socket (`~/.world/run/server.sock`) or Tailscale TCP (`tailnet://<host>:47831`). Explicit `-D/--display` propagated via `X-World-Display` header.
3. **Server (`src/server/`)** — Local Unix socket + optional Tailscale listener (`TailscaleMode::Node | Serve | Host`). Zero background polling loops.
4. **Virtual Displays (`src/displays/`, `src/display_record.rs`)** — `Xvfb` (Linux) and `CGVirtualDisplay` (macOS), scoped `DesktopDriver`, explicit `DisplayControl::{Agent, Human}` (423 Locked when Human), and frame+`trace.jsonl`+MP4 recording (`RecordingState`).
5. **Platform (`src/platform/`)** — Pure-Rust macOS (CoreGraphics/AXUIElement/AppKit) and Linux (`x11rb`/XTest/AT-SPI2) drivers.

## Daemon HTTP Routes

| Route | Purpose |
| --- | --- |
| `GET /status` | Hostname, version, platform, screen size, permissions (`screen_recording`, `accessibility`, `full_disk_access`), `tcc_identity`, Tailscale state |
| `POST /permissions/prompt` | Local-Unix-only macOS TCC permission prompt trigger (used by `world setup` / `world permissions`) |
| `GET /windows` | Window list, active window, pointer |
| `POST /see` | Screenshot (JPEG/PNG) + optional inline native AX controls |
| `GET/POST /clipboard` | Read or write clipboard |
| `POST /focus` | Focus window by ID or title/app substring |
| `POST /open` | Launch app, URL, or file (with optional window wait) |
| `POST /ax` | Query, hit-test, extract text, or press native AX controls |
| `POST /run` | Execute batched OS-native GUI steps |
| `POST /exec` | Run shell command with bounded 4 MiB stdout/stderr capture (scoped to display on Linux when `X-World-Display` is set) |
| `POST /exec/stream` | Stream live shell stdout/stderr/exit events as `application/x-ndjson` |
| `GET/PUT /fs/raw` | Stream raw binary files directly to/from disk (arbitrary size, atomic write, O(64 KiB) RAM) |
| `GET/PUT /fs/tar` | Stream directories as TAR archives with strict path-traversal rejection (used by `fs push/pull -r` and `world cp -r`) |
| `POST /fs/read`, `POST /fs/write` | Legacy JSON/base64 file read/write (20 MiB cap) |
| `GET/POST /displays` | List (HTML index for browsers, JSON for CLI) or create virtual displays |
| `GET/DELETE /displays/:id` | Inspect (JSON) / open live browser viewer (HTML) or destroy a virtual display |
| `GET /displays/:id/stream` | Live MJPEG stream (`multipart/x-mixed-replace`) for the browser viewer |
| `GET /displays/:id/frame`, `frame.json` | Capture JPEG frame from a virtual display |
| `GET /displays/:id/windows` | List windows inside a virtual display |
| `POST /displays/:id/open`, `input` | Launch target or send direct input to a virtual display |
| `POST /displays/:id/takeover`, `handback` | Toggle explicit `Human` / `Agent` control lock |
| `GET /displays/:id/record`, `POST /displays/:id/record/{start,stop}` | Manage trajectory recording |
