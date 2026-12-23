# World — Product Spec

> **One-sentence rule:** If a developer cannot explain World to a friend in one breath after 5 seconds, the copy failed.

## Positioning

- **Category:** Private screens & phone control for your AI agents.
- **Headline:** Give your AI its own screen. *(Homepage charm: "Give your agent ~~a~~ your computer.")*
- **Word-of-mouth:** *"It gives Claude Code its own hidden screen on my computer, and when it needs me to log in or approve something, it pings my iPhone and I just tap in and take over."*

## The Private Always-On Agent Desktop

World turns your existing hardware — a MacBook at your desk, a 24/7 Mac Mini, or a home Linux box — into a **private, always-on agent desktop** connected over your own Tailscale tailnet.

- Agents run unattended in background virtual displays (`CGVirtualDisplay` on macOS, `Xvfb` + `xfwm4` + Chrome CDP on Linux) using real apps and real sessions.
- You keep your mouse, keyboard, and foreground screen completely untouched.
- World stays silent while work succeeds and **only bubbles up to your iPhone or desktop** when human input is genuinely needed (2FA, login, passkey, approval gate, or completion).

## The Three Pillars

1. **Never steals your mouse:** Every agent gets an isolated screen on your Mac or Linux box while you keep working.
2. **Jump in anytime — even from your iPhone:** Hit a login, 2FA code, or sensitive button? World pings your phone or Mac. Tap **Take Over**, handle it on the live 8 FPS stream, and tap **Hand Back** (`display_handback` resumes the agent immediately).
3. **Your computers. Any AI. Zero cloud.** Works with Claude Code, Codex, Pi, OpenCode, and Cursor via CLI or MCP. Runs privately on your own hardware — no cloud VM rental, no third-party screen relay.

## Proof Points

- **6.6x cheaper & faster than screenshot bots:** Passed **10/10** on CUA Driver Bench at **$0.060** total cost and **0 tool errors** (vs. $0.392 for `computer-use-linux` and $0.243 / 8-of-10 for `cua-driver`), driven by AX/DOM-first targeting, zero-JPEG `--then ax` diffs, and batched `world do` execution.
- **Zero-trust human handoff:** Passwords, passkeys, 2FA, and destructive confirmations stay with the human — never pasted into chat or readable by the model during takeover.

## Killer Use Case: `verify`

The highest-leverage daily workflow for coding agents is **end-to-end verification and UI latency optimization** (`skills/verify/SKILL.md`):

1. Agent spins up an isolated display (`world display new`) and starts recording (`world display record start`).
2. Agent opens the local dev server or app, drives real flows with `world -D <id> do ... --then ax`, and asserts real DOM/AX state and render latency (never hallucinating *"looks fixed"*).
3. Agent stops recording and attaches the MP4 proof video + `trace.jsonl` directly to the PR.

## Target User

- **For:** Daily users of Claude Code, Pi, Codex, OpenCode, or Cursor running background agents across a MacBook, home Linux/Mac Mini box, and iPhone.
- **Not for (yet):** Non-technical consumers wanting a ChatGPT wrapper, or enterprise RPA teams buying 500-seat Windows licenses.

## Product Discipline Rule

1. **No headline dilution:** Every feature must clearly strengthen one of three jobs — (a) faster, more reliable agent screens, (b) effortless human takeover & approvals, or (c) private always-on operation on your own hardware. Everything else lives under Docs / Power Features, never the hero.
2. **No Tech Credit prompt hacks:** Never ship fragile prompt workarounds to compensate for missing daemon capabilities or weak models. Fix the underlying primitive (AX/CDP targeting, daemon-enforced policies, reactive events) so World improves automatically as models get stronger.
3. **Kill jargon in user-facing copy:** Never lead with *"malleable OS layer"*, *"unified CUA runtime"*, or *"tailnet daemon"*. Lead with private screens, 1-tap takeover, and real proof.
