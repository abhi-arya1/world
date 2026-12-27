---
name: verify
description: End-to-end UI verification and visual proof using an isolated World virtual display. Use after implementing any frontend, desktop, or web change to assert real AX/visual state and record an MP4 + trace.jsonl proof.
---

# World Verify — Isolated E2E Verification

Never claim *"looks fixed"* from static builds alone. Verify UI changes inside an isolated World virtual display without touching the user's mouse or foreground windows.

## Workflow

### 1. Create an isolated display (and optionally record proof)
```bash
DISP=$(world display new --name "verify" --json | jq -r '.id')
world display record start "$DISP" --out ~/Temp/verify.mp4
```
*(If `ffmpeg` is unavailable, recording still captures keyframes and `trace.jsonl`.)*

### 2. Open the target URL or app inside `$DISP`
```bash
world -D "$DISP" open "http://127.0.0.1:3000" --wait "Dashboard"
world -D "$DISP" see --ax --json
```

### 3. Drive flows with `--then ax` (zero-JPEG default)
```bash
world -D "$DISP" do \
  -s "click @e12" \
  -s "key enter" \
  --then ax --json
```

### 4. Capture visual proof when pixels matter
```bash
world -D "$DISP" see -o ~/Temp/verify-after.jpg
```

### 5. Stop recording and destroy the display
```bash
world display record stop "$DISP" --json
world display rm "$DISP"
```

## Hard Rules
- **Always pass `-D "$DISP"`** — never hijack the user's main screen.
- **Always run `world display rm "$DISP"`** on exit (even on failure).
