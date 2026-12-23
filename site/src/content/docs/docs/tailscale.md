---
title: "Tailscale & Remote Desktops"
description: "Control any Mac or Linux desktop from another machine or cloud agent over your private Tailnet."
---

World has [Tailscale](https://tailscale.com) built in (via `tsnet`) so you never have to open ports, set up SSH tunnels, or send traffic through a third-party cloud.

## Turn it on

1. Open **World app → Settings** and toggle **Tailscale** on (or run `world server run --tailscale`).
2. World joins your Tailnet as its own private node using HTTPS.
3. On any other machine in your Tailnet, register it once:

```bash
world hosts add workbox https://world-workbox.tailXXXX.ts.net
world -S workbox status
```

All traffic stays end-to-end encrypted inside your own Tailnet. No third-party servers ever see your screen or keystrokes.
