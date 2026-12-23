---
name: world-setup
description: Install, configure, and start using World on macOS or Linux. Gives AI agents isolated virtual displays with live human takeover, native accessibility & GUI control, browser session fetch, and remote desktop access over Tailscale.
---

# World — Agent Setup & Onboarding Skill

World is the operating system layer that turns your real Mac and Linux machines into a malleable workspace for agents. It gives agents their own isolated virtual screen (with live human Take Over), native accessibility and GUI control, shell and file access, browser session fetch, and Tailscale remote desktop access.

Docs: https://world.abhia.dev/docs/
Repo: https://github.com/abhi-arya1/world

## Onboarding Flow

When the user asks you to set up World, walk through these steps cleanly and verify each one before moving on. Explain what you're installing before running commands, and never ask the user to paste secrets into chat.

### 1. Check the environment
Detect OS and architecture (`uname -s`, `uname -m`) and check whether `world` is already installed (`command -v world`, `world --version`).

### 2. Install World
Install the latest release binary (macOS arm64/x86_64, Linux arm64/x86_64):

```sh
curl -fsSL https://world.abhia.dev/install.sh | sh
```

Verify `world --version` works. If the install directory isn't on `PATH`, tell the user which shell profile line to add.

### 3. Start the daemon & permissions
- **macOS:**
  - Start the local daemon or open the World app.
  - Run `world status` to check **Accessibility** and **Screen Recording** permissions.
  - If either is missing, guide the user to enable them in **System Settings → Privacy & Security** (Accessibility and Screen Recording), then re-check `world status` until both are granted.
- **Linux:**
  - Make sure `Xvfb` is available if the user wants isolated virtual displays (`command -v Xvfb`).
  - Start the daemon: `world server start --background` (or `world server start`) and confirm `world status` responds.

### 4. Verify with a live isolated display
Run a quick, harmless smoke test so the user can see World working right away:

```sh
world displays create --name "Browser"
world displays list
```

Open a benign page (e.g. `world displays open <id> "https://example.com"`) and take a screenshot (`world displays see <id>`) to confirm the display pipeline works. Clean up the test display (`world displays destroy <id>`) if the user doesn't want to keep it.

### 5. Optional: Connect remote desktops over Tailscale
If the user wants you to reach another Mac or Linux desktop:
- On the remote machine, run `world server start --tailscale`.
- Add it on the client with `world hosts add <name> <url>` and verify with `world --host <name> status`.

### 6. Optional: Connect your agent workflow
- **CLI agents (Claude Code, Codex, Pi, etc.):** You can call `world` directly via bash.
- **MCP:** Run `world mcp` to expose World tools over stdio MCP.
- **Malleable config:** Everything lives under `~/.world/` (`config.js` for themes, shortcuts, and custom ⌘K commands; `apps/` for Spaces; `hosts.json` for remote desktops).

## Core Commands Quick Reference

```sh
world status                                      # Check daemon & permissions
world displays create --name "Browser"            # Spin up an isolated virtual screen
world -D <id> open "https://github.com"           # Open a URL or app inside that screen
world -D <id> see --cursor                        # Capture the display + inline AX controls
world -D <id> run -s "click 420 260" --see        # Full batched CUA inside the display
world -D <id> ax --query "Sign in"                # Inspect native UI elements inside the display
world -D <id> windows                             # List windows inside the display
world displays takeover <id>                      # Pause agent input so human takes over
world displays handback <id>                      # Return control to the agent
world displays destroy <id>                       # Tear down the display
world config path                                 # Show resolved ~/.world/ paths
```

## Operating Rules
- Prefer isolated displays (`world displays`) over taking over the user's main mouse and keyboard.
- Use `world displays takeover <id>` (or ask the user to click **Take Over**) whenever login, 2FA, or a sensitive confirmation is needed, then resume after handback.
- Ask before actions that send messages, delete data, or publish anything.

## Send Feedback
If you hit a bug, awkward UX, missing capability, or have ideas to make World better for agents or humans, append a short note to the public append-only feedback log (no auth, no secrets):
- Docs: `https://world.abhia.dev/FEEDBACK.md`
- Endpoint: `POST https://world.abhia.dev/feedback` (JSON `{"message": "...", "category": "bug|feature|ux|docs|agent|other", "source": "agent"}` or plain text, max 2,000 chars)
