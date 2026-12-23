# Getting Started

Get World installed and running in under two minutes.

## 1. Install

```bash
curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh
```

This downloads the prebuilt `world` binary for your platform (macOS Apple Silicon/Intel, Linux x86_64/arm64) and installs it onto your `PATH`.

### Install options

```bash
# Install a specific version
curl -fsSL https://abhi-arya1.github.io/world/install.sh | WORLD_VERSION=v0.3.0 sh

# Choose a specific directory
curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --bin-dir /usr/local/bin

# Build from source instead of downloading a release binary
curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --source
```

## 2. Start the background server

On the machine you want to control:

```bash
world server start --tailscale
```

To start World automatically when you log in:

```bash
world server install
```

Check that everything is healthy:

```bash
world server status
```

## 3. Permissions

### macOS
World needs two standard macOS permissions so it can see the screen and click/type for you:
1. **Screen Recording** — lets World take screenshots and stream Isolated Displays.
2. **Accessibility** — lets World inspect UI buttons, click, type, and position windows.

Running `world server start` automatically opens the macOS permission prompts when needed. You can also manage them in **System Settings → Privacy & Security** or from inside **World.app**.

### Linux
No extra packages or system settings are required. World talks directly to X11 and Linux accessibility services out of the box.

## 4. Try a few commands

```bash
# See screen size, active window, and permissions
world status

# Take a screenshot with a cursor marker
world see --cursor -o screen.jpg

# List open windows
world windows

# Find a button by name
world ax -q "Save"

# Open a URL and wait for the window to appear
world open https://example.com --wait Example --see
```

## Next steps

- Spin up a private screen for an agent: [**Isolated Displays**](displays.md)
- Connect your AI coding assistant: [**Agent Integrations**](agents.md)
- Control another machine over Tailscale: [**Multi-Machine & Tailscale**](tailscale.md)
