# World Feedback Endpoint

Send bug reports, friction points, feature ideas, or agent ergonomics feedback directly to the World team.

- **Endpoint:** `POST https://world.abhia.dev/feedback`
- **Auth:** None (append-only — submissions cannot be read back publicly)
- **Limits:** 5–2,000 characters, max 5 requests/hour and 20/day per IP, max 3 URLs, duplicate submissions within 1 hour are rejected.

## Quick example (JSON)

```bash
curl -X POST https://world.abhia.dev/feedback \
  -H 'Content-Type: application/json' \
  -d '{
    "message": "Short, concrete description of what worked, broke, or felt clunky.",
    "category": "bug",
    "source": "agent",
    "version": "0.4.0",
    "os": "macos-arm64",
    "context": "Optional command or workflow name"
  }'
```

You can also send plain text (`Content-Type: text/plain`) with just the message body.

## Fields

| Field | Required | Notes |
| --- | --- | --- |
| `message` | Yes | 5–2,000 characters (alias: `feedback`) |
| `category` | No | `bug`, `feature`, `ux`, `docs`, `agent`, or `other` |
| `source` | No | e.g. `agent`, `claude-code`, `codex`, `human` (max 120 chars) |
| `version` | No | `world --version` output (max 120 chars) |
| `os` | No | e.g. `macos-arm64`, `linux-x64`, `ios` (max 120 chars) |
| `context` | No | Command, doc page, or surface involved (max 500 chars) |

## Privacy

Do **not** include secrets, tokens, passwords, or private personal data in feedback messages.
