# Agent Integrations

World works with any AI coding assistant or custom script through MCP, the CLI, or the built-in agent skill.

## MCP (Devin, Claude Code, Codex, Cursor, Windsurf)

World includes a built-in stdio MCP server:

```bash
world mcp
```

By default it exposes 5 focused tools (`world_see`, `world_run`, `world_ax`, `world_windows`, `world_clipboard`) so your model's tool list stays lean. Screenshots are returned inline with image-space coordinates so the model can click directly without doing coordinate math.

### Optional flags
- `--with-fs` — also expose `world_sh`, `world_read`, and `world_write`
- `-S <host>` — point the MCP server at a remote Mac or Linux machine over Tailscale

### Example MCP config

```json
{
  "mcpServers": {
    "world": {
      "command": "world",
      "args": ["mcp"]
    }
  }
}
```

## Built-in Agent Skill

Print a ready-to-use system prompt or skill guide for any agent:

```bash
world skill
```

Or load [`skills/world/SKILL.md`](../skills/world/SKILL.md) directly.

## Pi Coding Agent

Drop [`pi-extension/world.ts`](../pi-extension/world.ts) into `~/.pi/agent/extensions/` to expose typed `tools.world.*` tools with automatic cache-friendly screenshot pruning.

## Using World from Shell Scripts

Every command supports `--json` for clean, machine-readable output:

```bash
world status --json
world windows --json
world displays list --json
```
