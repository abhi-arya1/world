---
title: "Isolated Displays"
description: "Give each agent its own private virtual screen with 1-click human takeover."
---

When an AI agent shares your real desktop, it steals your mouse, fights your window focus, and stops you from getting work done.

**Isolated Displays** fix that by giving the agent its own offscreen display:

- **macOS:** creates a real hardware-backed virtual monitor via CoreGraphics (`CGVirtualDisplay`).
- **Linux:** spins up a clean offscreen Xvfb display per agent.

## Watch, take over, hand back

In **World.app → Displays**, every active display shows a live feed:

1. **Agent in control** — the agent sees and clicks on its own screen. A sleek blue agent pointer shows where it is working.
2. **Take Over** — one click pauses all agent input (the server rejects agent clicks with HTTP `423 Locked` while you are in control) and lets you click, scroll, and type right inside the preview. Great for 2FA, logins, or CAPTCHAs.
3. **Hand Back** — returns control to the agent so it picks up right where it left off.
4. **Float** — pops the display into an always-on-top Picture-in-Picture tile so you can keep an eye on it while doing other work.

## CLI commands

```bash
# Create a 1280x800 display
world displays create --name "Work" --width 1280 --height 800

# Open a URL or app inside that display
world displays open disp-abc123 "https://linear.app"

# Take a screenshot
world displays see disp-abc123 --out shot.jpg

# Pause the agent / hand back control
world displays takeover disp-abc123
world displays handback disp-abc123

# Close and clean up
world displays destroy disp-abc123
```
