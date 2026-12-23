---
name: verify
description: End-to-end UI verification, visual regression proof, and UI latency optimization using an isolated World virtual display. Use after implementing any frontend, desktop, or web change to assert real DOM/AX state, measure latency, and attach an MP4 proof recording + trace.jsonl to the PR.
---

# World Verify — Real E2E Verification & UI Latency Proof

Never claim *"looks fixed"* from code inspection or static builds alone. Verify every UI or full-stack change in a real browser/app inside an isolated World virtual display — without touching the user's mouse.

## Workflow

### 1. Spin up an isolated display (and start recording for PR proof)
```bash
DISP=$(world display new --name "verify-pr" --json | jq -r '.id')
world display record start "$DISP" --out ~/Temp/verify-pr.mp4
```
*(If `ffmpeg` is unavailable, recording still captures keyframes + `trace.jsonl`.)*

### 2. Open the target app or local dev server inside `$DISP`
```bash
world -D "$DISP" open "http://127.0.0.1:3000" --wait "Dashboard"
world -D "$DISP" see --ax --json
```

### 3. Drive real user flows with `--then ax` (zero-JPEG default)
Batch deterministic actions and inspect semantic AX/DOM state rather than guessing coordinates:
```bash
world -D "$DISP" do \
  -s "click @e12" \
  -s "fill #search 'world'" \
  -s "key enter" \
  --then ax --json
```
Use `world -D "$DISP" web dom --json` or `world -D "$DISP" web eval "<js>"` to assert exact DOM text, counts, network status, or zero console errors.

### 4. Measure UI latency & responsiveness
Capture real interaction timing via `elapsed_ms` / `settled_ms` from `world -D "$DISP" do ... --json` or `performance.now()` via `web eval`:
```bash
world -D "$DISP" web eval "(() => {
  const nav = performance.getEntriesByType('navigation')[0];
  return { dclMs: Math.round(nav.domContentLoadedEventEnd), loadMs: Math.round(nav.loadEventEnd) };
})()"
```
Compare before/after timings when optimizing render, hydration, or interaction latency.

### 5. Capture visual proof when pixels matter
Use `--then see` or `world -D "$DISP" see -o ~/Temp/verify-after.jpg` for layout, styling, or responsive checks (mandatory for any UI change per `AGENTS.md`).

### 6. Stop recording, inspect evidence, and clean up
```bash
world display record stop "$DISP" --json
world display rm "$DISP"
```
Attach `~/Temp/verify-pr.mp4` (and `trace.jsonl` or before/after screenshots) to the PR / final report.

## Hard Rules
- **Always pass `-D "$DISP"`** — never hijack the user's main screen.
- **Assert real state, never guess:** verify concrete AX labels, DOM text, HTTP status, or measured ms.
- **Always destroy `$DISP`** on exit (even on failure) so no orphan Xvfb/Chrome processes linger.
