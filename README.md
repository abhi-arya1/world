# World

Pure-Rust, model-native computer-use CLI & daemon for macOS and Linux.

One binary (`world`), Rex-style Tailscale setup, zero Python/TypeScript/extension glue.

## Quick start

### On your Mac (or any machine to control)
```bash
world server start --tailscale     # Start background server over Tailscale (same-owner auth only)
world server install               # Optional: auto-start at login (macOS LaunchAgent / Linux systemd)
world server status                # Check permissions, screen size, and Tailscale status
```

### From your agent machine (Linux or another Mac)
```bash
world hosts discover               # List your Tailscale devices & live World servers
world hosts add macbook abhis-macbook-pro-reducto --default

world see                          # Screenshot + active window + cursor
world windows                      # List windows
world open https://www.desmos.com/3d
world focus Chrome
world click 640 420 --see
world paste "z = sin(sqrt(x^2 + y^2))" --enter --see
world drag 900 500 900 320 --ms 250 --see
world key cmd+l
world ax --query "Reload"
```

Override target anytime with `-S <host|magicdns|100.x|local>` or `WORLD_SERVER=...`.
