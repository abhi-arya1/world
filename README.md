# World

Pure-Rust, model-native computer-use CLI & daemon for macOS and Linux.

One binary (`world`), Rex-style Tailscale setup, rich single-round-trip UI batching, zero Python/TypeScript/extension glue.

## Quick start

### On your Mac or Linux machine to control
```bash
world server start --tailscale     # Auto: joins as world-<device>.*.ts.net if tailscaled exists, else host Tailscale
world server install               # Optional: auto-start at login (macOS LaunchAgent / Linux systemd --user)
world server status                # Check permissions, screen size, and Tailscale status
```

Tailscale modes (`--tailscale-mode`):
- `auto` *(default)*: spawns a dedicated userspace `world-<devicename>` node when `tailscaled` is available, or falls back seamlessly to the host's existing Tailscale daemon (zero extra login on Mac App Store Tailscale).
- `node`: always join as a dedicated userspace Tailscale device (`world-<devicename>.*.ts.net`, override with `--tailscale-hostname`).
- `serve`: expose via the host's existing `tailscale serve` CLI (Rex `tailnet-serve` style, verifies `Tailscale-User-Login`).
- `host`: bind strictly to the host's `100.x` Tailscale IP and verify every caller via LocalAPI/CLI `WhoIs` (owner-only by default).

### From your agent machine
```bash
world hosts discover               # List your Tailscale devices & live World servers
world hosts add macbook abhis-macbook-pro-reducto --default

world see                          # Screenshot + active window + cursor
world open https://www.desmos.com/3d --wait Desmos --see
world run --see -s "click 520 238" -s "paste_enter z = sin(x)" -s "drag 1260 760 1260 360 350 x3"
world ax -q "Reload"               # macOS Accessibility controls (supports --window ID too)
world skill                        # Print the built-in agent skill guide
```

Override target anytime with `-S <host>` / `-H <host>` or `WORLD_SERVER=...`.
