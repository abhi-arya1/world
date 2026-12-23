---
title: "CLI Reference"
description: "Complete list of World CLI commands."
---

## Displays

| Command | What it does |
| --- | --- |
| `world displays list` | List active isolated displays |
| `world displays create --name <name>` | Create a new isolated display |
| `world displays open <id> <url-or-cmd>` | Open a URL or app inside a display |
| `world displays see <id> --out <path>` | Capture a screenshot of the display |
| `world displays input <id> <op> ...` | Send click, move, type, key, or scroll |
| `world displays takeover <id>` | Pause agent input and take control |
| `world displays handback <id>` | Hand control back to the agent |
| `world displays destroy <id>` | Close and remove a display |

## Desktop & Browser

| Command | What it does |
| --- | --- |
| `world status` | Check server, screen size, and permissions |
| `world see [--out path]` | Capture the screen with the agent pointer |
| `world windows` | List open windows and bounds |
| `world click <x> <y>` | Click at screen coordinates |
| `world type <text>` | Type text |
| `world key <combo>` | Press a key or shortcut |
| `world run` | Execute a batched JSON action plan |

## Server, Hosts & Config

| Command | What it does |
| --- | --- |
| `world server run [--tailscale]` | Start the local daemon |
| `world hosts list` | List saved remote machines |
| `world config show` | Print resolved `~/.world/config.js` |
| `world update` | Update World to the latest release |
