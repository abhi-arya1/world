# Customization & `~/.world/`

Everything World stores — your settings, Spaces, mods, and scripts — lives in one clean folder: **`~/.world/`** (override with `WORLD_HOME`).

```text
~/.world/
├── config.js           # Programmable keybinds, themes, and custom ⌘K commands
├── settings.json       # Appearance, color theme, and Tailscale preferences
├── apps/               # Your malleable Spaces
├── mods/               # Reversible browser and OS-event mods
└── browser-extension/  # Optional Chrome/Chromium extension
```

## Programmable `~/.world/config.js`

Create or edit your personal config file:

```bash
world config init
world config open
```

Inside `~/.world/config.js`, you can register custom `⌘K` commands, override shortcuts, or set your preferred theme:

```js
const world = require("@world/config");

world.theme("nord", "dark");

world.command("Open GitHub Notifications", () => {
  world.openUrl("https://github.com/notifications");
});
```

Change themes straight from the CLI anytime:

```bash
world config theme nord --mode dark
world config show
```

## Browser Extension & API Capture

Export the unpacked Chrome/Chromium extension whenever you want passive API capture or authenticated browser fetches:

```bash
world export-extension
```

Load `~/.world/browser-extension` in `chrome://extensions` (Developer Mode → Load unpacked). Once loaded:

```bash
# Inspect captured endpoints for a host
world captures --host api.example.com

# Run an authenticated fetch using your browser's session
world browser-fetch https://api.example.com/v1/me
```
