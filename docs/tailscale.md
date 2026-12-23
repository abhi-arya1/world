# Multi-Machine & Tailscale

Control your Mac from a Linux server — or your Linux workstation from your Mac — without opening public ports or managing API keys.

## How it works

World binds strictly to your Tailscale network and verifies every incoming request using Tailscale identity. By default, **only your own Tailscale account** can control your machines.

## Setup

### 1. On the target machine

```bash
world server start --tailscale
```

Or flip the **Tailscale** toggle on inside **World.app → Settings**.

### 2. From your workstation or agent

```bash
# Discover World servers on your tailnet
world hosts discover

# Save a short alias and set it as default
world hosts add macbook my-macbook-pro --default

# Verify connectivity
world status
```

You can target any saved machine on demand with `-S <host>`:

```bash
world -S macbook see --cursor
world -S macbook displays list
```

## Tailscale Modes

Most users never need to change the default (`--tailscale-mode auto`), which picks the cleanest option automatically:

| Mode | Behavior |
| --- | --- |
| `auto` *(default)* | Uses a dedicated `world-<device>` node when available, otherwise attaches to the host's existing Tailscale connection with zero extra login. |
| `node` | Always joins as its own `world-<device>.*.ts.net` node (customize with `--tailscale-hostname`). |
| `serve` | Exposes World through `tailscale serve` and verifies `Tailscale-User-Login`. |
| `host` | Binds strictly to the host's `100.x` Tailscale IP and verifies callers via Tailscale `WhoIs`. |
