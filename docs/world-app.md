# World.app

World.app is a fast native desktop app for macOS and Linux that brings your agents, custom workspaces, and virtual displays together in one calm interface.

## What's inside

### Displays
Watch every running Isolated Display live, create new displays in one click, float any display as a picture-in-picture window, and click **Take Over** / **Hand Back** whenever you want to step in.

### Spaces
Spaces are custom mini-apps and dashboards that you and your agents can build and edit live (like an inbox triage deck, a deploy board, or a review queue).
- Each Space lives in `~/.world/apps/<name>/`.
- Pop any Space out into its own window with **`⌘⇧O`**.
- Toggle the sidebar with **`⌘\`**.

### Command Palette (`⌘K`)
Press **`⌘K`** inside World.app — or **`⌘⇧K`** / **`⌘⇧\`** from anywhere on your computer — to:
- Jump straight to any Space or Display
- Type a quick instruction and send it directly to your agent
- Trigger custom commands you've defined in `~/.world/config.js`

### OS-Wide Inspector (`⌥⇧+Click`)
Hold **`⌥⇧`** and hover over any button, text field, or window on your screen to highlight it, then click to open a clean prompt card. World automatically captures the element's label, role, position, and a screenshot and sends it straight to your agent.

### Settings (`⌘,`)
- **World Server** — Start or stop the background server with live status.
- **Tailscale** — Turn remote access on or off and inspect your Tailscale address.
- **Appearance** — Switch between System, Dark, and Light modes and pick from 6 built-in color themes (Default, Nord, Solarized, Everforest, Dracula, Monochrome).
- **Shortcuts & Scripting** — Open and reload `~/.world/config.js`.
