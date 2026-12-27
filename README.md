# world

Native pure-Rust computer-use & cross-machine CLI daemon for macOS and Linux.

One binary serves locally over a `0600` Unix socket and optionally over Tailscale (owner-only auth via `tailscaled` LocalAPI, Tailscale Serve, or a dedicated `world-<device>` userspace node).

## What it does

- **Cross-machine shell & files** — `world -S macbook sh "xcodebuild ..."`, `world -S macbook fs push/pull/read/write`, `world -S macbook clipboard`
- **Native desktop GUI & accessibility** — CoreGraphics/AXUIElement on macOS, X11 (`x11rb`)/AT-SPI2 on Linux: `see`, `windows`, `open`, `focus`, `ax`, `do`, `run`
- **Isolated virtual displays** — `Xvfb` on Linux and `CGVirtualDisplay` on macOS (`world display new`), scoped via `-D <id>`, with explicit `takeover` / `handback` (HTTP 423 lock) and `world display record` (frames + `trace.jsonl` + MP4)
- **Zero-config Tailscale discovery** — `world hosts discover --add`, `world server tailscale on`

## Quick start

```bash
# Build & install locally
cargo build --release
mkdir -p ~/.world/bin && cp target/release/world ~/.world/bin/world

# Start daemon (local Unix socket, or with --tailscale for cross-machine use)
world server start --tailscale
world status

# Discover other machines on your tailnet
world hosts discover --add
world -S macbook sh "uname -a"

# Spin up an isolated virtual display and record an agent run
world display new --name qa
world display record start <disp-id>
world -D <disp-id> open https://example.com
world -D <disp-id> see --ax
world -D <disp-id> do "click 'More information'" --then see
world display record stop <disp-id>
world display rm <disp-id>
```

## CLI surface

Global flags: `-S/--server <host>`, `-D/--display <id>`, `--json`, `--timeout <secs>`, `--no-autostart`.

| Group | Commands |
| --- | --- |
| **Daemon** | `world server start \| stop \| run \| status \| logs \| install \| uninstall \| tailscale` |
| **Hosts** | `world hosts ls \| add \| rm \| default \| check \| discover [--add]` |
| **Shell & Files** | `world sh <cmd>`, `world fs read \| write \| push \| pull`, `world clipboard [text]` |
| **Desktop / GUI** | `world status`, `world see`, `world windows`, `world open`, `world focus`, `world ax`, `world do`, `world run` |
| **Virtual displays** | `world display ls \| new \| rm \| open \| frame \| input \| takeover \| handback \| record` |
| **Maintenance** | `world doctor`, `world setup`, `world skill`, `world update` |

## License

MIT
