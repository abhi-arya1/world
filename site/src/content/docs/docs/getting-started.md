---
title: "Getting Started"
description: "Install World on macOS or Linux and open your first isolated display."
---

## 1. Install World

```bash
curl -fsSL https://world.abhia.dev/install.sh | sh
```

On macOS, this installs the `world` CLI and the World app. On Linux, it installs the `world` CLI and sets up the background daemon.

## 2. Grant permissions (macOS)

Open the **World app** and enable **Accessibility** and **Screen Recording** when prompted. World uses these so your agent can see screens and click buttons on your behalf.

## 3. Open your first isolated display

```bash
world displays create --name "Browser"
world displays open <id> "https://github.com"
world displays see <id> --out frame.jpg
```

Open **Displays** in the **World app** to watch the screen live. Hit **Take Over** to pause the agent and type or click directly inside the display, then **Hand Back** when you are ready for it to continue.

## 4. Connect your agent

World speaks plain CLI and MCP, so any agent that can run shell commands or MCP tools can use it right away. See [Connect Your AI](/docs/agents/).
