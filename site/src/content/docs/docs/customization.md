---
title: "Customize ~/.world"
description: "Everything World stores lives in ~/.world, with a live config.js for shortcuts and commands."
---

Everything World needs lives in a single folder: `~/.world/`.

```text
~/.world/
├── config.js       # Custom keybinds, theme, and palette commands
├── settings.json   # Appearance, theme preset, Tailscale toggle
├── hosts.json      # Saved remote machines
└── apps/           # Custom spaces
```

## Edit your config

Run `world config open` or edit `~/.world/config.js` directly:

```js
export default {
  theme: "obsidian",
  keybinds: {
    palette: "cmd+k",
    inspect: "alt+shift+click",
  },
  commands: [
    {
      id: "new-browser",
      title: "Open Agent Browser",
      run: "world displays create --name Browser",
    },
  ],
};
```

Useful commands:

```bash
world config path
world config show
world config init
world config theme dracula
```
