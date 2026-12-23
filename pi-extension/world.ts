import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";
import { execFile } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

function resolveWorldBin(): string {
  if (process.env.WORLD_BIN) return process.env.WORLD_BIN;
  for (const candidate of [
    join(homedir(), ".world", "bin", "world"),
    join(homedir(), ".local", "bin", "world"),
  ]) {
    if (existsSync(candidate)) return candidate;
  }
  return "world";
}

const WORLD_BIN = resolveWorldBin();

const SHOT_DIR = join(homedir(), "Temp", "world-shots");

// ── Shared TypeBox Schemas (rendered directly into TypeScript by Pi codemode) ──

const RectSchema = Type.Object({
  x: Type.Integer(),
  y: Type.Integer(),
  w: Type.Integer(),
  h: Type.Integer(),
});

const RegionInputSchema = Type.Union([
  RectSchema,
  Type.String({ description: "Crop region as 'x,y,w,h' in logical desktop pixels" }),
]);

const WindowInfoSchema = Type.Object({
  id: Type.Integer(),
  title: Type.String(),
  app: Type.String(),
  bounds: RectSchema,
  active: Type.Optional(Type.Boolean()),
});

const PointerInfoSchema = Type.Object({
  x: Type.Integer(),
  y: Type.Integer(),
  cursor: Type.Optional(Type.String()),
  hid_idle_ms: Type.Optional(Type.Integer()),
});

const ImageFormatSchema = Type.Union([Type.Literal("jpeg"), Type.Literal("png")]);

const ImageBlockSchema = Type.Object({
  type: Type.Literal("image"),
  data: Type.String({ description: "Base64 image bytes — pass directly to image(res.image)" }),
  mimeType: Type.Union([Type.Literal("image/jpeg"), Type.Literal("image/png")]),
});

const StepResultSchema = Type.Object({
  index: Type.Integer(),
  op: Type.String(),
  ok: Type.Boolean(),
  note: Type.Optional(Type.String()),
  error: Type.Optional(Type.String()),
});

const ButtonSchema = Type.Union([
  Type.Literal("left"),
  Type.Literal("middle"),
  Type.Literal("right"),
]);

const StepSchema = Type.Union([
  Type.Object({
    op: Type.Union([
      Type.Literal("click"),
      Type.Literal("double_click"),
      Type.Literal("triple_click"),
      Type.Literal("right_click"),
      Type.Literal("middle_click"),
    ]),
    x: Type.Optional(Type.Integer({ description: "Logical X coordinate (0..screen[0]). Omit when using text or id." })),
    y: Type.Optional(Type.Integer({ description: "Logical Y coordinate (0..screen[1]). Omit when using text or id." })),
    text: Type.Optional(Type.String({ description: "Locate & click accessibility control by label/role substring (macOS AX & Linux AT-SPI2)" })),
    id: Type.Optional(Type.String({ description: "Exact AX/CDP control ID from world.ax() (e.g. 'cdp:3' or 'ax-...')" })),
    selector: Type.Optional(Type.String({ description: "Unique CSS selector in focused CDP Chromium (unified with web_click)" })),
    window: Type.Optional(Type.Integer({ description: "Optional window ID for text/id lookup" })),
    button: Type.Optional(ButtonSchema),
    clicks: Type.Optional(Type.Integer({ minimum: 1, maximum: 3, description: "1=single, 2=double, 3=triple" })),
    count: Type.Optional(Type.Integer({ minimum: 1, maximum: 50, description: "Repeat N times" })),
    gap_ms: Type.Optional(Type.Integer({ minimum: 0 })),
    modifiers: Type.Optional(Type.Array(Type.String({ description: "cmd|ctrl|alt|shift" }))),
  }),
  Type.Object({
    op: Type.Literal("move"),
    x: Type.Integer(),
    y: Type.Integer(),
    instant: Type.Optional(Type.Boolean()),
  }),
  Type.Object({
    op: Type.Literal("drag"),
    x1: Type.Integer(),
    y1: Type.Integer(),
    x2: Type.Integer(),
    y2: Type.Integer(),
    button: Type.Optional(ButtonSchema),
    ms: Type.Optional(Type.Integer({ description: "Glide duration ms (default 240)" })),
    count: Type.Optional(Type.Integer({ minimum: 1, maximum: 20 })),
    gap_ms: Type.Optional(Type.Integer({ minimum: 0 })),
    modifiers: Type.Optional(Type.Array(Type.String())),
  }),
  Type.Object({
    op: Type.Literal("scroll"),
    x: Type.Optional(Type.Integer({ description: "Optional logical X (defaults to pointer or active window center)" })),
    y: Type.Optional(Type.Integer({ description: "Optional logical Y (defaults to pointer or active window center)" })),
    dy: Type.Optional(Type.Integer({ description: "Vertical scroll (+down, -up)" })),
    dx: Type.Optional(Type.Integer({ description: "Horizontal scroll" })),
    modifiers: Type.Optional(Type.Array(Type.String())),
  }),
  Type.Object({
    op: Type.Literal("key"),
    combo: Type.String({ description: "Key or chord: 'enter', 'escape', 'cmd+l', 'cmd+shift+s', 'ctrl+c'" }),
    count: Type.Optional(Type.Integer({ minimum: 1, maximum: 50 })),
    ms: Type.Optional(Type.Integer({ minimum: 10, maximum: 10000, description: "Optional hold duration ms (unified with key_hold)" })),
  }),
  Type.Object({
    op: Type.Literal("key_hold"),
    key: Type.String(),
    ms: Type.Integer({ minimum: 10, maximum: 10000 }),
  }),
  Type.Object({
    op: Type.Literal("type"),
    text: Type.String(),
    enter: Type.Optional(Type.Boolean()),
  }),
  Type.Object({
    op: Type.Literal("paste"),
    text: Type.Union([Type.String(), Type.Array(Type.String(), { minItems: 1, maxItems: 64 })], { description: "String or array of lines to paste via clipboard (preserves prior clipboard)" }),
    enter: Type.Optional(Type.Boolean()),
    gap_ms: Type.Optional(Type.Integer({ description: "Delay between lines in ms when text is an array (default 70)" })),
  }),
  Type.Object({
    op: Type.Literal("fill"),
    selector: Type.Optional(Type.String({ description: "Unique CSS selector in focused CDP Chromium (or omit to paste into focused field)" })),
    text: Type.String({ description: "Text to insert (pass '' with selector to clear)" }),
    enter: Type.Optional(Type.Boolean()),
  }),
  Type.Object({
    op: Type.Literal("paste_lines"),
    lines: Type.Array(Type.String(), { minItems: 1, maxItems: 64 }),
    enter: Type.Optional(Type.Boolean({ description: "Press Enter after each line (default true)" })),
    gap_ms: Type.Optional(Type.Integer({ description: "Delay between lines in ms (default 70)" })),
  }),
  Type.Object({
    op: Type.Literal("open"),
    target: Type.String({ description: "App name, URL, or file path" }),
    wait: Type.Optional(Type.String({ description: "Wait until window title/app contains this substring" })),
    app: Type.Optional(Type.String({ description: "Restrict --wait match to this app name" })),
    timeout_ms: Type.Optional(Type.Integer()),
  }),
  Type.Object({
    op: Type.Literal("focus"),
    target: Type.Optional(Type.Union([Type.String(), Type.Integer()], { description: "Window ID or title/app substring" })),
    id: Type.Optional(Type.Integer()),
    query: Type.Optional(Type.String()),
  }),
  Type.Object({
    op: Type.Literal("web_fill"),
    selector: Type.String({ description: "Unique CSS selector for a text field in focused Chromium (requires CDP)" }),
    text: Type.String({ minLength: 1, description: "Replace the field contents without the clipboard" }),
    enter: Type.Optional(Type.Boolean({ description: "Press Enter after filling (default false)" })),
  }),
  Type.Object({
    op: Type.Literal("web_click"),
    selector: Type.String({ description: "Unique CSS selector for a clickable element in focused Chromium (requires CDP)" }),
  }),
  Type.Object({
    op: Type.Literal("web_wait"),
    selector: Type.String({ description: "Wait for one visible CSS match in Chromium (requires CDP, not page focus)" }),
    timeout_ms: Type.Optional(Type.Integer({ minimum: 0, description: "Readiness timeout in ms (default 12000, clamped to 50–30000)" })),
  }),
  Type.Object({
    op: Type.Literal("press"),
    id: Type.Optional(Type.String({ description: "Exact AX control id from world.ax()" })),
    query: Type.Optional(Type.String({ description: "Case-insensitive AX label/role substring" })),
    window: Type.Optional(Type.Integer({ description: "Optional window ID" })),
  }),
  Type.Object({
    op: Type.Literal("expect"),
    window: Type.Optional(Type.String({ description: "Abort if active window title/app does not contain this substring" })),
    app: Type.Optional(Type.String({ description: "Abort if active app name does not contain this substring" })),
  }),
  Type.Object({
    op: Type.Literal("sleep"),
    ms: Type.Integer({ minimum: 1, maximum: 15000 }),
  }),
  Type.Object({
    op: Type.Literal("settle"),
    max_ms: Type.Optional(Type.Integer({ description: "Wait until pixels stabilize (default 500)" })),
  }),
  Type.Object({
    op: Type.Literal("wait"),
    window: Type.Optional(Type.String({ description: "Wait until a window title/app contains this substring" })),
    app: Type.Optional(Type.String({ description: "Optional app filter when waiting for window" })),
    ax: Type.Optional(Type.String({ description: "Wait until an enabled AX control matches this substring" })),
    selector: Type.Optional(Type.String({ description: "Wait for unique visible CSS selector in CDP Chromium (unified with web_wait)" })),
    ms: Type.Optional(Type.Integer({ minimum: 0, maximum: 15000, description: "Fixed delay in ms (when not waiting for window/ax/selector)" })),
    timeout_ms: Type.Optional(Type.Integer({ description: "Timeout in ms (default 12000)" })),
  }),
]);

// ── Output Schemas ──

const StatusOutputSchema = Type.Object({
  ok: Type.Boolean(),
  version: Type.String(),
  platform: Type.String(),
  hostname: Type.String(),
  screen: Type.Array(Type.Integer(), { description: "[width, height] in logical pixels" }),
  screen_recording: Type.Boolean(),
  accessibility: Type.Boolean(),
  exec_enabled: Type.Boolean(),
  pid: Type.Integer(),
  active: Type.Optional(WindowInfoSchema),
  pointer: Type.Optional(PointerInfoSchema),
  open_apps: Type.Optional(Type.Array(Type.String())),
  tailscale_dns: Type.Optional(Type.String()),
  tailscale_ip: Type.Optional(Type.String()),
  tailscale_mode: Type.Optional(Type.String()),
  caller: Type.Optional(Type.String()),
});

const ShOutputSchema = Type.Object({
  ok: Type.Boolean(),
  exit_code: Type.Integer(),
  stdout: Type.String(),
  stderr: Type.String(),
  timed_out: Type.Boolean(),
  elapsed_ms: Type.Integer(),
});

const WriteOutputSchema = Type.Object({
  ok: Type.Boolean(),
  path: Type.String(),
  size: Type.Integer(),
});

const ReadOutputSchema = Type.Object({
  ok: Type.Boolean(),
  path: Type.String(),
  size: Type.Integer(),
  content: Type.String(),
});

const PullOutputSchema = Type.Object({
  ok: Type.Boolean(),
  remote: Type.String(),
  local: Type.String(),
  size: Type.Integer(),
});

const WindowsOutputSchema = Type.Object({
  ok: Type.Boolean(),
  screen: Type.Array(Type.Integer()),
  active: Type.Optional(WindowInfoSchema),
  pointer: Type.Optional(PointerInfoSchema),
  windows: Type.Array(WindowInfoSchema),
});

const AxControlSchema = Type.Object({
  id: Type.String(),
  role: Type.String(),
  name: Type.String(),
  value: Type.Optional(Type.String()),
  bounds: Type.Optional(RectSchema),
  selector: Type.Optional(Type.String()),
  enabled: Type.Boolean(),
  focused: Type.Boolean(),
});

const SeeOutputSchema = Type.Object({
  ok: Type.Boolean(),
  screen: Type.Array(Type.Integer()),
  width: Type.Integer(),
  height: Type.Integer(),
  scale_x: Type.Number({ description: "Multiply image pixel X by scale_x (+ region.x if cropped) to get logical screen X" }),
  scale_y: Type.Number({ description: "Multiply image pixel Y by scale_y (+ region.y if cropped) to get logical screen Y" }),
  format: Type.Optional(ImageFormatSchema),
  region: Type.Optional(RectSchema),
  active: Type.Optional(WindowInfoSchema),
  pointer: Type.Optional(PointerInfoSchema),
  windows: Type.Optional(Type.Array(WindowInfoSchema)),
  ax: Type.Optional(Type.Array(AxControlSchema)),
  ax_unchanged: Type.Optional(Type.Boolean()),
  ax_note: Type.Optional(Type.String()),
  elapsed_ms: Type.Integer(),
  image_path: Type.String(),
  image: Type.Optional(ImageBlockSchema),
});

const OpenOutputSchema = Type.Object({
  ok: Type.Boolean(),
  note: Type.Optional(Type.String()),
  matched_window: Type.Optional(Type.String()),
  active: Type.Optional(WindowInfoSchema),
  image_path: Type.Optional(Type.String()),
  image: Type.Optional(ImageBlockSchema),
});

const FocusOutputSchema = Type.Object({
  ok: Type.Boolean(),
  screen: Type.Array(Type.Integer()),
  active: Type.Optional(WindowInfoSchema),
  pointer: Type.Optional(PointerInfoSchema),
  image_path: Type.Optional(Type.String()),
  image: Type.Optional(ImageBlockSchema),
});

const ClipboardOutputSchema = Type.Object({
  ok: Type.Boolean(),
  text: Type.String(),
  size: Type.Integer(),
});

const AxOutputSchema = Type.Object({
  ok: Type.Boolean(),
  active: Type.Optional(WindowInfoSchema),
  controls: Type.Array(AxControlSchema),
  pressed: Type.Optional(Type.Boolean()),
  page_text: Type.Optional(Type.String()),
  page_url: Type.Optional(Type.String()),
  page_title: Type.Optional(Type.String()),
  note: Type.Optional(Type.String()),
});

const RunOutputSchema = Type.Object({
  ok: Type.Boolean(),
  error: Type.Optional(Type.String()),
  failed_step: Type.Optional(Type.Integer()),
  steps_done: Type.Integer(),
  results: Type.Array(StepResultSchema),
  elapsed_ms: Type.Integer(),
  settled_ms: Type.Integer(),
  screen: Type.Array(Type.Integer()),
  active: Type.Optional(WindowInfoSchema),
  pointer: Type.Optional(PointerInfoSchema),
  format: Type.Optional(ImageFormatSchema),
  scale_x: Type.Optional(Type.Number()),
  scale_y: Type.Optional(Type.Number()),
  ax: Type.Optional(Type.Array(AxControlSchema)),
  ax_unchanged: Type.Optional(Type.Boolean()),
  ax_note: Type.Optional(Type.String()),
  image_path: Type.Optional(Type.String()),
  image: Type.Optional(ImageBlockSchema),
});

const WorldEventSchema = Type.Object({
  seq: Type.Integer(),
  ts_ms: Type.Integer(),
  kind: Type.String(),
  source: Type.String(),
  data: Type.Any(),
});

const EventsOutputSchema = Type.Object({
  ok: Type.Boolean(),
  events: Type.Optional(Type.Array(WorldEventSchema)),
  event: Type.Optional(WorldEventSchema),
  next_seq: Type.Optional(Type.Integer()),
  count: Type.Optional(Type.Integer()),
});

const ModMatchSchema = Type.Object({
  urls: Type.Optional(Type.Array(Type.String())),
  apps: Type.Optional(Type.Array(Type.String())),
  titles: Type.Optional(Type.Array(Type.String())),
  events: Type.Optional(Type.Array(Type.String())),
});

const ModManifestSchema = Type.Object({
  id: Type.String(),
  name: Type.String(),
  description: Type.Optional(Type.String()),
  enabled: Type.Boolean(),
  surface: Type.Union([Type.Literal("browser"), Type.Literal("event")]),
  match: Type.Optional(ModMatchSchema),
  command: Type.Optional(Type.String()),
  cooldown_ms: Type.Optional(Type.Integer()),
});

const ModEntrySchema = Type.Object({
  path: Type.String(),
  updated_ms: Type.Integer(),
  files: Type.Array(Type.String()),
  manifest: ModManifestSchema,
});

const ModOutputSchema = Type.Object({
  ok: Type.Boolean(),
  mods: Type.Optional(Type.Array(ModEntrySchema)),
  mod: Type.Optional(ModEntrySchema),
  mods_dir: Type.Optional(Type.String()),
  removed: Type.Optional(Type.String()),
  dir: Type.Optional(Type.String()),
  files: Type.Optional(Type.Array(Type.String())),
  bridge_url: Type.Optional(Type.String()),
  token: Type.Optional(Type.String()),
  note: Type.Optional(Type.String()),
});

const GenericJsonOutputSchema = Type.Object({
  ok: Type.Boolean(),
}, { additionalProperties: true });

// ── Helpers ──

function formatRegion(region?: { x: number; y: number; w: number; h: number } | string): string | undefined {
  if (!region) return undefined;
  if (typeof region === "string") return region;
  return `${region.x},${region.y},${region.w},${region.h}`;
}

function parseRegionObj(region?: { x: number; y: number; w: number; h: number } | string) {
  if (!region) return undefined;
  if (typeof region !== "string") return region;
  const parts = region.split(",").map((s) => Number(s.trim()));
  if (parts.length !== 4 || parts.some((n) => !Number.isFinite(n))) {
    throw new Error(`Invalid region string "${region}" — expected "x,y,w,h"`);
  }
  return { x: parts[0], y: parts[1], w: parts[2], h: parts[3] };
}

function expandTilde(p: string): string {
  if (p === "~") return homedir();
  if (p.startsWith("~/")) return join(homedir(), p.slice(2));
  return p;
}

function resolveShotPath(saveAs?: string, format?: "jpeg" | "png"): { path: string; fmt: "jpeg" | "png" } {
  const fmt: "jpeg" | "png" =
    format ?? (saveAs && saveAs.toLowerCase().endsWith(".png") ? "png" : "jpeg");
  if (saveAs) {
    return { path: expandTilde(saveAs), fmt };
  }
  mkdirSync(SHOT_DIR, { recursive: true });
  const ext = fmt === "png" ? "png" : "jpg";
  return {
    path: join(SHOT_DIR, `shot-${Date.now()}-${Math.random().toString(36).slice(2, 6)}.${ext}`),
    fmt,
  };
}

async function execWorld(
  args: string[],
  opts: { host?: string; timeoutSec?: number; stdin?: string; allowNonZeroJson?: boolean } = {},
): Promise<any> {
  const fullArgs: string[] = ["--json"];
  if (opts.host) fullArgs.push("-S", opts.host);
  if (opts.timeoutSec) fullArgs.push("--timeout", String(Math.ceil(opts.timeoutSec)));
  fullArgs.push(...args);

  const timeoutMs = ((opts.timeoutSec ?? 45) + 15) * 1000;
  try {
    const child = execFile(WORLD_BIN, fullArgs, {
      timeout: timeoutMs,
      maxBuffer: 40 * 1024 * 1024,
      env: { ...process.env },
    });
    const out = await new Promise<{ stdout: string; stderr: string; code: number }>((resolve, reject) => {
      let stdout = "";
      let stderr = "";
      child.stdout?.on("data", (d) => (stdout += d));
      child.stderr?.on("data", (d) => (stderr += d));
      child.on("error", reject);
      child.on("close", (code) => resolve({ stdout, stderr, code: code ?? 0 }));
      if (opts.stdin !== undefined) {
        child.stdin?.end(opts.stdin);
      } else {
        child.stdin?.end();
      }
    });

    const trimmed = out.stdout.trim();
    if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
      const parsed = JSON.parse(trimmed);
      if (out.code !== 0 && !opts.allowNonZeroJson) {
        const msg = parsed?.error || out.stderr.trim() || `world exited ${out.code}`;
        const err = new Error(msg) as Error & { details?: unknown };
        err.details = parsed;
        throw err;
      }
      return parsed;
    }
    if (out.code !== 0) {
      throw new Error(out.stderr.trim() || trimmed || `world exited ${out.code}`);
    }
    return { ok: true, raw: trimmed };
  } catch (e: any) {
    throw new Error(e?.message || String(e));
  }
}

function attachImageBlock(data: any): { data: any; content: any[] } {
  const copy = { ...data };
  const imagePath = copy.image_path;
  if (typeof imagePath === "string" && existsSync(imagePath)) {
    const bytes = readFileSync(imagePath);
    const isPng = copy.format === "png" || imagePath.toLowerCase().endsWith(".png");
    const mimeType = isPng ? ("image/png" as const) : ("image/jpeg" as const);
    const imgBlock = {
      type: "image" as const,
      data: bytes.toString("base64"),
      mimeType,
    };
    copy.image = imgBlock;
    return {
      data: copy,
      content: [
        { type: "text", text: JSON.stringify({ ...copy, image: `<image ${bytes.length} bytes — pass res.image to image()>` }) },
        imgBlock,
      ],
    };
  }
  return {
    data: copy,
    content: [{ type: "text", text: JSON.stringify(copy) }],
  };
}

function okResult(data: any, withImage = false) {
  const { data: finalData, content } = withImage
    ? attachImageBlock(data)
    : { data, content: [{ type: "text", text: JSON.stringify(data) }] };
  return {
    content,
    structuredContent: finalData,
    details: finalData,
  };
}

function resolveHostArg(params: { host?: string }): string | undefined {
  return params.host;
}

const WORLD_INSTRUCTIONS = `Control & customize local or Tailscale-connected macOS/Linux machines natively via one unified surface (v0.3.1).

ALL 16 TOOLS (call as tools.world.<name>(args) or tools.world__<name>(args); inspect signatures via api("world__<name>")):
- status({ host? }) — screen [W,H], active window, open_apps, pointer, accessibility, exec_enabled (~50ms).
- sh({ command, cwd?, timeout_ms?, check?, host? }) — shell command (inherits DISPLAY & AT-SPI2 a11y env). Returns { ok, exit_code, stdout, stderr, timed_out } WITHOUT throwing by default (set check:true to throw on nonzero).
- write({ path, content, mode?, host? }) / read({ path, host? }) — direct UTF-8 file I/O (zero escaping).
- push({ local, remote, host? }) / pull({ remote, local?, host? }) — binary file transfer up to 20 MiB.
- clipboard({ set?, host? }) — read (omit set) or write (set: "text") the system clipboard (instant GUI read-back after Ctrl/Cmd+C!).
- windows({ host? }) — list all visible windows with IDs, app, title, bounds.
- see({ max_width?, quality?, format?: "jpeg"|"png", save_as?, region?, cursor?, windows?, host? }) — screenshot (default 1024px) + scale_x/scale_y + active + pointer + res.image (pass cursor:true to draw a crosshair at the pointer; save_as writes on the local caller machine; use world.push for remote hosts).
- open({ target, wait?: string|boolean, app?, timeout_ms?, see?, cursor?, save_as?, format?, max_width?, host? }) — open URL/file/app (URL wait:true waits smartly for browser; fast-fails if launcher errors).
- focus({ target|id, see?, cursor?, max_width?, host? }) — raise & verify frontmost window.
- ax({ query?, press?, window?, at?: [x,y], coord_space?: "image"|"screen", limit?, text?, host? }) — macOS AX, Linux AT-SPI2, & Chromium CDP DOM/ARIA controls (with unique CSS 'selector' hints), text: true for instant page innerText, hit-test via at:[x,y], or press by ID ('ax-...' or 'cdp:N').
- run({ steps, coord_space?: "image"|"screen", coord_width?, coord_height?, expect_window?, expect_app?, yield_human_ms?, settle_ms?, see?, cursor?, format?, save_as?, region?, max_width?, continue_on_error?, host? }) — batched GUI steps (pass coord_space:"image" to use coordinates directly from the last screenshot; click/double_click/right_click; on CDP Chromium: web_fill, web_click, web_wait using unique CSS selectors from world.ax()).
- events({ action: "watch"|"emit", kinds?, since?, max?, once?, timeout_sec?, kind?, data?, source?, host? }) — watch live OS/app/window/clipboard/idle/mod events or emit a custom event onto the World event bus.
- mod({ action: "list"|"init"|"enable"|"disable"|"remove"|"export_extension"|"bridge_token", id?, surface?, name?, matches?, events?, app?, out_dir?, port?, host? }) — manage reversible personal OS/browser mods in ~/.world/mods/, export the MV3 Chrome/Arc extension to ~/.world/browser-extension/, or fetch the loopback bridge token.
- Unified ~/.world/ root: config.js (World.app keybinds, theme, custom ⌘K commands via require("@world/config")), settings.json, apps/ (Spaces), state/, mods/, captures/. Use \`world config path|show|init|theme|open\` via sh() or edit ~/.world/config.js directly.

OPERATING RULES (SPEED & RELIABILITY):
1. Start with ONE tools.world.status() call to get screen [W,H], active window, open_apps, accessibility.
2. Files, scripts, builds, data → tools.world.write + tools.world.sh (or tools.write for local scripts — avoid embedding huge Python/HTML scripts with '$' inside JS template literals to prevent syntax errors; prefer tools.write or String.raw/array join).
3. Run independent web/shell/file checks in parallel (Promise.all). Do NOT add redundant bash sleep calls after world.run({ see: true }) — World waits for pixel change + settle automatically.
4. Prefer world.ax() or { op: "click", text: "..." } over blind pixel guessing when accessibility controls exist; when clicking visually off a screenshot, pass coord_space: "image" to world.run() / world.ax() so World auto-maps image pixels (including cropped region offsets) to logical desktop coords with zero math.
5. Batch multi-step GUI sequences in ONE tools.world.run({ expect_window, see: true, steps: [...] }) call. Pass res.image to image(res.image) only when you actually need to look at it (older screenshots are auto-pruned in batches to keep context fast).`;

// Cache-friendly batch image pruning: only prune when total image blocks across the transcript
// exceed PRUNE_TRIGGER, then drop images older than the newest KEEP_RECENT. Because the watermark
// only jumps every ~(PRUNE_TRIGGER - KEEP_RECENT) images, KV prompt cache stays hot between prunes.
const IMAGE_PRUNE_TRIGGER = 9;
const IMAGE_KEEP_RECENT = 4;

export default function (pi: ExtensionAPI) {
  let prunedBeforeMsgIdx = -1;

  pi.on("context", (event) => {
    const msgs = event.messages as any[];
    if (!Array.isArray(msgs) || msgs.length === 0) return;

    // Collect indices of messages carrying image blocks
    const imgMsgIndices: number[] = [];
    for (let i = 0; i < msgs.length; i++) {
      const content = msgs[i]?.content;
      if (Array.isArray(content) && content.some((b: any) => b?.type === "image")) {
        imgMsgIndices.push(i);
      }
    }

    // Count how many images are still live (at or after our current watermark)
    const liveIndices = imgMsgIndices.filter((idx) => idx >= prunedBeforeMsgIdx);
    if (liveIndices.length >= IMAGE_PRUNE_TRIGGER) {
      const cutPos = liveIndices.length - IMAGE_KEEP_RECENT;
      prunedBeforeMsgIdx = liveIndices[cutPos];
    }

    if (prunedBeforeMsgIdx <= 0) return;

    // Replace image blocks strictly before prunedBeforeMsgIdx with tiny text placeholders
    let changed = false;
    const next = msgs.map((m, i) => {
      if (i >= prunedBeforeMsgIdx) return m;
      const content = m?.content;
      if (!Array.isArray(content) || !content.some((b: any) => b?.type === "image")) return m;
      changed = true;
      const newContent = content.map((b: any) =>
        b?.type === "image"
          ? { type: "text", text: "[earlier screenshot omitted to keep context fast]" }
          : b,
      );
      return { ...m, content: newContent };
    });

    if (changed) {
      return { messages: next };
    }
  });

  const ns = {
    name: "world",
    description: "Control & customize local or Tailscale macOS/Linux machines: shell (sh), files (write/read/push/pull), clipboard, accessibility (ax), batched GUI (status/windows/see/open/focus/run), live OS events, reversible browser/event/HUD mods, and contextual HUD overlays.",
    instructions: WORLD_INSTRUCTIONS,
  };

  pi.registerTool({
    name: "world__status",
    label: "world.status",
    namespace: ns,
    exposure: "codemode",
    description: "Check machine health, logical screen size [W,H], active window, open apps, pointer/hid_idle_ms, and permissions in one fast call.",
    parameters: Type.Object({
      host: Type.Optional(Type.String({ description: "Host alias from 'world hosts list' (e.g. 'macbook'). Omit for local." })),
    }),
    outputSchema: StatusOutputSchema,
    async execute(_id, params: any) {
      const data = await execWorld(["status"], { host: resolveHostArg(params) });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__sh",
    label: "world.sh",
    namespace: ns,
    exposure: "codemode",
    description: "Run a shell command on the target machine. Returns { ok, exit_code, stdout, stderr, timed_out } without throwing on non-zero exit by default (set check: true to throw on non-zero).",
    parameters: Type.Object({
      command: Type.String({ description: "Shell command executed via sh -c" }),
      host: Type.Optional(Type.String({ description: "Host alias (e.g. 'macbook')" })),
      cwd: Type.Optional(Type.String({ description: "Working directory on target machine (supports ~/...)" })),
      timeout_ms: Type.Optional(Type.Integer({ minimum: 250, maximum: 300000, description: "Timeout in ms (default 30000)" })),
      check: Type.Optional(Type.Boolean({ description: "If true, throw an error on non-zero exit code (default false)" })),
    }),
    outputSchema: ShOutputSchema,
    async execute(_id, params: any) {
      const args = ["sh"];
      if (params.cwd) args.push("--cwd", params.cwd);
      const tms = params.timeout_ms ?? 30000;
      args.push("--timeout-ms", String(tms), "-");
      const data = await execWorld(args, {
        host: resolveHostArg(params),
        timeoutSec: Math.ceil(tms / 1000) + 10,
        stdin: params.command,
        allowNonZeroJson: true,
      });
      if (!data.ok && params.check) {
        const snippet = (data.stderr || data.stdout || "").trim().slice(0, 800);
        throw new Error(`world.sh failed (exit ${data.exit_code}${data.timed_out ? ", timed out" : ""}): ${snippet}`);
      }
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__write",
    label: "world.write",
    namespace: ns,
    exposure: "codemode",
    description: "Write UTF-8 text (scripts, markdown, JSON, HTML) directly to a file on the target machine with zero shell escaping. Auto-creates parent directories.",
    parameters: Type.Object({
      path: Type.String({ description: "Destination path on target machine (supports ~/...)" }),
      content: Type.String({ description: "Exact UTF-8 file content" }),
      host: Type.Optional(Type.String()),
      mode: Type.Optional(Type.String({ description: "Optional octal permissions, e.g. '755'" })),
    }),
    outputSchema: WriteOutputSchema,
    async execute(_id, params: any) {
      const args = ["write", params.path];
      if (params.mode) args.push("--mode", params.mode);
      const data = await execWorld(args, {
        host: resolveHostArg(params),
        stdin: params.content,
      });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__read",
    label: "world.read",
    namespace: ns,
    exposure: "codemode",
    description: "Read a UTF-8 text file directly from the target machine.",
    parameters: Type.Object({
      path: Type.String({ description: "Source path on target machine (supports ~/...)" }),
      host: Type.Optional(Type.String()),
    }),
    outputSchema: ReadOutputSchema,
    async execute(_id, params: any) {
      const data = await execWorld(["read", params.path], { host: resolveHostArg(params) });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__push",
    label: "world.push",
    namespace: ns,
    exposure: "codemode",
    description: "Copy a local binary/file from this machine to the target machine (up to 20 MiB).",
    parameters: Type.Object({
      local: Type.String({ description: "Local source file path" }),
      remote: Type.String({ description: "Destination path on target machine (supports ~/...)" }),
      host: Type.Optional(Type.String()),
    }),
    outputSchema: WriteOutputSchema,
    async execute(_id, params: any) {
      const data = await execWorld(["push", params.local, params.remote], { host: resolveHostArg(params) });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__pull",
    label: "world.pull",
    namespace: ns,
    exposure: "codemode",
    description: "Copy a file from the target machine to this machine (up to 20 MiB).",
    parameters: Type.Object({
      remote: Type.String({ description: "Source path on target machine (supports ~/...)" }),
      local: Type.Optional(Type.String({ description: "Local destination path (defaults to ~/Temp/world-pulls/<basename>)" })),
      host: Type.Optional(Type.String()),
    }),
    outputSchema: PullOutputSchema,
    async execute(_id, params: any) {
      const args = ["pull", params.remote];
      if (params.local) {
        args.push(params.local);
      } else {
        const pullDir = join(homedir(), "Temp", "world-pulls");
        mkdirSync(pullDir, { recursive: true });
        const base = params.remote.split("/").filter(Boolean).pop() || `file-${Date.now()}`;
        args.push(join(pullDir, base));
      }
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__clipboard",
    label: "world.clipboard",
    namespace: ns,
    exposure: "codemode",
    description: "Read or write the target machine's system clipboard (UTF-8 text). Omit 'set' to read (great after Ctrl/Cmd+C); pass 'set' to write.",
    parameters: Type.Object({
      set: Type.Optional(Type.String({ description: "If provided, writes this text to the clipboard; omit to read current clipboard" })),
      host: Type.Optional(Type.String()),
    }),
    outputSchema: ClipboardOutputSchema,
    async execute(_id, params: any) {
      const args = ["clipboard"];
      let stdin: string | undefined;
      if (params.set !== undefined) {
        args.push("--set", "-");
        stdin = String(params.set);
      }
      const data = await execWorld(args, { host: resolveHostArg(params), stdin });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__windows",
    label: "world.windows",
    namespace: ns,
    exposure: "codemode",
    description: "List all visible windows with IDs, app names, titles, and logical bounds, plus the active window and cursor.",
    parameters: Type.Object({
      host: Type.Optional(Type.String()),
    }),
    outputSchema: WindowsOutputSchema,
    async execute(_id, params: any) {
      const data = await execWorld(["windows"], { host: resolveHostArg(params) });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__see",
    label: "world.see",
    namespace: ns,
    exposure: "codemode",
    description: "Capture a fresh screenshot (JPEG or PNG, optional save_as path) + scale_x/scale_y + active window + cursor. Pass res.image to image(res.image).",
    parameters: Type.Object({
      host: Type.Optional(Type.String()),
      region: Type.Optional(RegionInputSchema),
      max_width: Type.Optional(Type.Integer({ minimum: 0, maximum: 3840, description: "Default 1024 (0 = native logical resolution)" })),
      quality: Type.Optional(Type.Integer({ minimum: 30, maximum: 95, description: "JPEG quality (default 78)" })),
      format: Type.Optional(ImageFormatSchema),
      save_as: Type.Optional(Type.String({ description: "Save screenshot on the local caller machine at this path (supports ~/...; .png auto-selects PNG). Use world.push to copy to a remote host." })),
      cursor: Type.Optional(Type.Boolean({ description: "Draw a high-contrast crosshair overlay at the current cursor position" })),
      windows: Type.Optional(Type.Boolean({ description: "Include full window list" })),
      ax: Type.Optional(Type.Union([Type.Boolean(), Type.Literal("diff")], { description: "Also return interactive AX/CDP controls in one call (true or 'diff' to omit unchanged)" })),
      ax_limit: Type.Optional(Type.Integer({ minimum: 1, maximum: 500, description: "Max inline AX controls when ax is set (default 80)" })),
    }),
    outputSchema: SeeOutputSchema,
    async execute(_id, params: any) {
      const { path: shot, fmt } = resolveShotPath(params.save_as, params.format);
      const args = ["see", "-o", shot, "--format", fmt];
      const reg = formatRegion(params.region);
      if (reg) args.push("--region", reg);
      if (params.max_width !== undefined) args.push("--max-width", String(params.max_width));
      if (params.quality) args.push("--quality", String(params.quality));
      if (params.cursor) args.push("--cursor");
      if (params.windows) args.push("--windows");
      if (params.ax === true) args.push("--ax=full");
      else if (params.ax === "diff") args.push("--ax=diff");
      if (params.ax_limit !== undefined) args.push("--ax-limit", String(params.ax_limit));
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data, true);
    },
  });

  pi.registerTool({
    name: "world__open",
    label: "world.open",
    namespace: ns,
    exposure: "codemode",
    description: "Open a URL, file, or installed application natively, optionally waiting for its window (URL-smart when wait: true) and capturing a screenshot.",
    parameters: Type.Object({
      target: Type.String({ description: "URL (https://...), file path, or app name (e.g. 'Google Chrome', 'Keynote')" }),
      host: Type.Optional(Type.String()),
      wait: Type.Optional(Type.Union([Type.String(), Type.Boolean()], { description: "Window title/app substring to wait for, or true (smart browser wait for URLs)" })),
      app: Type.Optional(Type.String({ description: "Restrict wait match to this app name (e.g. 'Google Chrome')" })),
      timeout_ms: Type.Optional(Type.Integer({ description: "Wait timeout ms (default 12000)" })),
      settle_ms: Type.Optional(Type.Integer({ description: "Visual settle ms before screenshot (default 450)" })),
      see: Type.Optional(Type.Boolean({ description: "Capture screenshot after opening/waiting" })),
      cursor: Type.Optional(Type.Boolean({ description: "Draw cursor crosshair overlay on screenshot" })),
      format: Type.Optional(ImageFormatSchema),
      save_as: Type.Optional(Type.String({ description: "Optional local caller path to save screenshot when see: true" })),
      max_width: Type.Optional(Type.Integer()),
    }),
    outputSchema: OpenOutputSchema,
    async execute(_id, params: any) {
      const args = ["open", params.target];
      if (typeof params.wait === "string" && params.wait.length > 0) {
        args.push("--wait", params.wait);
      } else if (params.wait === true) {
        const tgt = String(params.target).trim();
        if (/^https?:\/\//i.test(tgt)) {
          args.push("--wait", "__url__");
        } else {
          const seg = tgt.split(/[/?#]/).filter(Boolean).pop() || tgt;
          const inferred = params.app || seg.replace(/\.[^.]+$/, "") || tgt;
          args.push("--wait", inferred);
        }
      }
      if (params.app) args.push("--app", params.app);
      if (params.timeout_ms) args.push("--timeout-ms", String(params.timeout_ms));
      if (params.settle_ms ?? params.settle) args.push("--settle", String(params.settle_ms ?? params.settle));
      if (params.max_width !== undefined) args.push("--max-width", String(params.max_width));
      if (params.see) {
        const { path: shot } = resolveShotPath(params.save_as, params.format);
        args.push("--see", "-o", shot);
        if (params.cursor) args.push("--cursor");
      }
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data, Boolean(params.see));
    },
  });

  pi.registerTool({
    name: "world__focus",
    label: "world.focus",
    namespace: ns,
    exposure: "codemode",
    description: "Bring a window to the front by numeric ID or title/app substring. Verifies the window actually became frontmost and throws if focus failed.",
    parameters: Type.Object({
      target: Type.Optional(Type.Union([Type.String(), Type.Integer()], { description: "Window ID or title/app substring (e.g. 'Chrome' or 'Terminal')" })),
      id: Type.Optional(Type.Integer({ description: "Alias for numeric window ID" })),
      host: Type.Optional(Type.String()),
      see: Type.Optional(Type.Boolean()),
      cursor: Type.Optional(Type.Boolean({ description: "Draw cursor crosshair overlay on screenshot" })),
      max_width: Type.Optional(Type.Integer()),
    }),
    outputSchema: FocusOutputSchema,
    async execute(_id, params: any) {
      const tgt = params.target ?? params.id;
      if (tgt === undefined || tgt === null || String(tgt).trim() === "") {
        throw new Error("world.focus requires 'target' (window ID or title/app substring) or 'id'");
      }
      const args = ["focus", String(tgt)];
      if (params.max_width !== undefined) args.push("--max-width", String(params.max_width));
      if (params.see) {
        const { path: shot } = resolveShotPath();
        args.push("--see", "-o", shot);
        if (params.cursor) args.push("--cursor");
      }
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data, Boolean(params.see));
    },
  });

  pi.registerTool({
    name: "world__ax",
    label: "world.ax",
    namespace: ns,
    exposure: "codemode",
    description: "Inspect accessibility controls (macOS AX, Linux AT-SPI2, and Chromium CDP DOM/ARIA with CSS selector hints), extract page text (text: true), hit-test via at: [x, y], or press by ID (ax-... or cdp:N).",
    parameters: Type.Object({
      host: Type.Optional(Type.String()),
      query: Type.Optional(Type.String({ description: "Filter controls by label/role substring" })),
      press: Type.Optional(Type.String({ description: "Exact control ID (ax-... or cdp:N) to press natively" })),
      window: Type.Optional(Type.Integer({ description: "Optional window ID (inspect/press without stealing focus)" })),
      at: Type.Optional(Type.Array(Type.Integer(), { minItems: 2, maxItems: 2, description: "[x, y] point to hit-test which control sits underneath" })),
      coord_space: Type.Optional(Type.Union([Type.Literal("screen"), Type.Literal("image")], { description: "Coordinate space for 'at': 'screen' (default logical) or 'image' (last see screenshot pixels)" })),
      limit: Type.Optional(Type.Integer({ minimum: 1, maximum: 500, description: "Optional max number of controls to return" })),
      text: Type.Optional(Type.Boolean({ description: "When true on CDP Chromium, also return page_url, page_title, and page_text (innerText)" })),
    }),
    outputSchema: AxOutputSchema,
    async execute(_id, params: any) {
      const args = ["ax"];
      if (params.query) args.push("-q", params.query);
      if (params.press) args.push("--press", params.press);
      if (params.window !== undefined) args.push("--window", String(params.window));
      if (Array.isArray(params.at) && params.at.length === 2) {
        args.push("--at", `${params.at[0]},${params.at[1]}`);
      }
      if (params.coord_space) args.push("--coord-space", String(params.coord_space));
      if (params.limit !== undefined) args.push("--limit", String(params.limit));
      if (params.text) args.push("--text");
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__run",
    label: "world.run",
    namespace: ns,
    exposure: "codemode",
    description: "Execute a batched sequence of typed GUI steps in ONE round-trip with optional focus guard, automatic post-action settle, and screenshot (JPEG/PNG). Click supports x/y OR text/id; scroll supports optional x/y.",
    parameters: Type.Object({
      steps: Type.Array(StepSchema, { minItems: 1, description: "Typed GUI steps — each has an 'op' discriminator" }),
      host: Type.Optional(Type.String()),
      coord_space: Type.Optional(Type.Union([Type.Literal("screen"), Type.Literal("image")], { description: "Coordinate space for x/y steps: 'screen' (default logical) or 'image' (auto-scaled from last see image, incl. cropped region offset)" })),
      coord_width: Type.Optional(Type.Integer({ minimum: 1, description: "Optional explicit source image width (implies coord_space: 'image')" })),
      coord_height: Type.Optional(Type.Integer({ minimum: 1, description: "Optional explicit source image height (implies coord_space: 'image')" })),
      expect_window: Type.Optional(Type.String({ description: "Abort before any input if active window title/app does not contain this substring" })),
      expect_app: Type.Optional(Type.String({ description: "Abort before any input if active app does not contain this substring" })),
      yield_human_ms: Type.Optional(Type.Integer({ description: "Abort if human used mouse/keyboard within this many ms (e.g. 400)" })),
      settle_ms: Type.Optional(Type.Integer({ description: "Visual settle wait ms after batch (default 550; two-phase pixel-change + quiet)" })),
      see: Type.Optional(Type.Boolean({ description: "Capture post-batch screenshot (res.image) after visual settle" })),
      ax: Type.Optional(Type.Union([Type.Boolean(), Type.Literal("diff")], { description: "Return interactive AX/CDP controls after batch (true or 'diff' to omit unchanged)" })),
      ax_limit: Type.Optional(Type.Integer({ minimum: 1, maximum: 500, description: "Max inline AX controls when ax is set (default 80)" })),
      cursor: Type.Optional(Type.Boolean({ description: "Draw cursor crosshair overlay on post-batch screenshot" })),
      format: Type.Optional(ImageFormatSchema),
      save_as: Type.Optional(Type.String({ description: "Optional local caller path to save screenshot when see: true" })),
      region: Type.Optional(RegionInputSchema),
      max_width: Type.Optional(Type.Integer({ description: "Screenshot max width (default 1024; 0 = native)" })),
      continue_on_error: Type.Optional(Type.Boolean({ description: "If true, keep running remaining steps and return ok:false instead of throwing (default false)" })),
    }),
    outputSchema: RunOutputSchema,
    async execute(_id, params: any) {
      const shotInfo = params.see ? resolveShotPath(params.save_as, params.format) : null;
      const payload = {
        steps: params.steps,
        settle_ms: params.settle_ms ?? params.settle ?? 550,
        see: Boolean(params.see),
        max_width: params.max_width ?? 1024,
        quality: 78,
        format: shotInfo ? shotInfo.fmt : (params.format ?? "jpeg"),
        region: parseRegionObj(params.region),
        cursor: Boolean(params.cursor),
        coord_space: params.coord_space ?? "screen",
        coord_width: params.coord_width,
        coord_height: params.coord_height,
        expect_window: params.expect_window,
        expect_app: params.expect_app,
        yield_human_ms: params.yield_human_ms,
        continue_on_error: Boolean(params.continue_on_error),
        ax: params.ax ?? false,
        ax_limit: params.ax_limit,
      };
      const args = ["run", "-"];
      if (shotInfo) args.push("-o", shotInfo.path);
      let estMs = 20_000 + Math.min(payload.settle_ms ?? 550, 5_000);
      for (const s of Array.isArray(params.steps) ? params.steps : []) {
        if (!s || typeof s !== "object") continue;
        if (s.op === "sleep") estMs += Math.min(Number(s.ms) || 0, 15_000);
        else if (s.op === "wait") estMs += Math.min(Number(s.ms ?? s.timeout_ms) || 12_000, 30_000);
        else if (s.op === "web_wait") estMs += Math.min(Number(s.timeout_ms) || 12_000, 30_000);
        else if (s.op === "open" && s.wait) estMs += Math.min(Number(s.timeout_ms) || 12_000, 30_000);
        else estMs += 1_500;
      }
      const timeoutSec = Math.min(180, Math.max(45, Math.ceil(estMs / 1000)));
      const data = await execWorld(args, {
        host: resolveHostArg(params),
        timeoutSec,
        stdin: JSON.stringify(payload),
        allowNonZeroJson: true,
      });
      if (!data.ok && !params.continue_on_error) {
        const activeDesc = data.active ? ` (active: ${data.active.app} — "${data.active.title}")` : "";
        const err = new Error(`world.run failed: ${data.error || "step failed"}${activeDesc}`) as Error & { details?: unknown };
        err.details = data;
        throw err;
      }
      return okResult(data, Boolean(params.see));
    },
  });

  pi.registerTool({
    name: "world__events",
    label: "world.events",
    namespace: ns,
    exposure: "codemode",
    description:
      "Watch live OS events (window_focused, title_changed, app_launched, app_closed, clipboard_changed, idle_changed, mod_triggered, hud_action, browser_action) or emit a custom event onto the World event bus.",
    parameters: Type.Object({
      action: Type.Union([Type.Literal("watch"), Type.Literal("emit")], {
        description: "'watch' returns buffered/new events (defaults to once:true so it never hangs); 'emit' pushes a custom event.",
      }),
      host: Type.Optional(Type.String({ description: "Optional remote host alias (e.g. 'mbp')" })),
      kinds: Type.Optional(
        Type.Array(Type.String(), { description: "Event kind filters for action:'watch' (e.g. ['window_focused','clipboard_changed'])" }),
      ),
      since: Type.Optional(Type.Integer({ minimum: 0, description: "Only return events with seq > since (default 0)" })),
      max: Type.Optional(Type.Integer({ minimum: 1, maximum: 256, description: "Max events to return before exiting watch (default 20)" })),
      once: Type.Optional(Type.Boolean({ description: "When true (default for tool calls), return buffered events immediately instead of blocking for live events" })),
      timeout_sec: Type.Optional(Type.Integer({ minimum: 1, maximum: 60, description: "Timeout seconds when once:false waiting for live events (default 15)" })),
      kind: Type.Optional(Type.String({ description: "Event kind to emit when action:'emit' (e.g. 'deploy_done')" })),
      data: Type.Optional(Type.Any({ description: "Arbitrary JSON payload for action:'emit'" })),
      source: Type.Optional(Type.String({ description: "Optional event source label for action:'emit' (default 'pi')" })),
    }),
    outputSchema: EventsOutputSchema,
    async execute(_id, params: any) {
      const host = resolveHostArg(params);
      if (params.action === "emit") {
        if (!params.kind || !String(params.kind).trim()) {
          throw new Error("world.events action:'emit' requires 'kind'");
        }
        const args = ["events", "emit", String(params.kind), "--source", String(params.source ?? "pi")];
        if (params.data !== undefined) {
          args.push("--data", typeof params.data === "string" ? params.data : JSON.stringify(params.data));
        }
        const data = await execWorld(args, { host });
        return okResult(data);
      }

      // action === "watch": parse NDJSON lines from world events watch
      const once = params.once ?? true;
      const maxEvents = params.max ?? 20;
      const args = ["events", "watch", "--max", String(maxEvents)];
      if (params.since !== undefined) args.push("--since", String(params.since));
      if (once) args.push("--once");
      if (Array.isArray(params.kinds)) {
        for (const k of params.kinds) {
          if (k && String(k).trim()) args.push("-k", String(k).trim());
        }
      }
      const timeoutSec = params.timeout_sec ?? 15;
      const rawOut = await new Promise<{ stdout: string; stderr: string; code: number }>((resolve, reject) => {
        const fullArgs: string[] = [];
        if (host) fullArgs.push("-S", host);
        fullArgs.push("--timeout", String(timeoutSec), ...args);
        const child = execFile(WORLD_BIN, fullArgs, {
          timeout: (timeoutSec + 5) * 1000,
          maxBuffer: 10 * 1024 * 1024,
          env: { ...process.env },
        });
        let stdout = "";
        let stderr = "";
        child.stdout?.on("data", (d) => (stdout += d));
        child.stderr?.on("data", (d) => (stderr += d));
        child.on("error", reject);
        child.on("close", (code) => resolve({ stdout, stderr, code: code ?? 0 }));
        child.stdin?.end();
      });
      if (rawOut.code !== 0) {
        throw new Error(rawOut.stderr.trim() || rawOut.stdout.trim() || `world events watch exited ${rawOut.code}`);
      }
      const events = rawOut.stdout
        .split(/\r?\n/)
        .map((l) => l.trim())
        .filter(Boolean)
        .map((l) => JSON.parse(l));
      const next_seq = events.length > 0 ? events[events.length - 1].seq : (params.since ?? 0);
      return okResult({ ok: true, events, count: events.length, next_seq });
    },
  });

  pi.registerTool({
    name: "world__mod",
    label: "world.mod",
    namespace: ns,
    exposure: "codemode",
    description:
      "Manage reversible personal OS and browser mods in ~/.world/mods/ (list, init, enable, disable, remove), export the Chrome/Arc MV3 browser extension, or read the loopback bridge token.",
    parameters: Type.Object({
      action: Type.Union([
        Type.Literal("list"),
        Type.Literal("init"),
        Type.Literal("enable"),
        Type.Literal("disable"),
        Type.Literal("remove"),
        Type.Literal("export_extension"),
        Type.Literal("bridge_token"),
      ]),
      host: Type.Optional(Type.String({ description: "Optional remote host alias (for list/init/enable/disable/remove)" })),
      id: Type.Optional(Type.String({ description: "Mod slug (e.g. 'github-clean', 'clip-audit') for init/enable/disable/remove" })),
      surface: Type.Optional(
        Type.Union([Type.Literal("browser"), Type.Literal("event")], {
          description: "Mod surface for action:'init' (default 'browser')",
        }),
      ),
      name: Type.Optional(Type.String({ description: "Human-readable name for action:'init'" })),
      matches: Type.Optional(Type.Array(Type.String(), { description: "URL glob patterns for browser mods (e.g. ['*://github.com/*'])" })),
      events: Type.Optional(Type.Array(Type.String(), { description: "Event kinds for event mods (e.g. ['clipboard_changed'])" })),
      app: Type.Optional(Type.String({ description: "Optional app glob filter for event/hud mods (e.g. '*Chrome*')" })),
      out_dir: Type.Optional(Type.String({ description: "Output directory for action:'export_extension' (defaults to ~/.world/browser-extension)" })),
      port: Type.Optional(Type.Integer({ minimum: 1024, maximum: 65535, description: "Bridge port for action:'export_extension' (default 47832)" })),
    }),
    outputSchema: ModOutputSchema,
    async execute(_id, params: any) {
      const host = resolveHostArg(params);
      switch (params.action) {
        case "list": {
          const data = await execWorld(["mod", "list"], { host });
          return okResult(data);
        }
        case "init": {
          if (!params.id) throw new Error("world.mod action:'init' requires 'id'");
          const args = ["mod", "init", String(params.id), "--surface", String(params.surface ?? "browser")];
          if (params.name) args.push("--name", String(params.name));
          if (Array.isArray(params.matches)) {
            for (const m of params.matches) args.push("--url", String(m));
          }
          if (Array.isArray(params.events)) {
            for (const ev of params.events) args.push("--event", String(ev));
          }
          if (params.app) args.push("--app", String(params.app));
          const data = await execWorld(args, { host });
          return okResult(data);
        }
        case "enable":
        case "disable":
        case "remove": {
          if (!params.id) throw new Error(`world.mod action:'${params.action}' requires 'id'`);
          const data = await execWorld(["mod", params.action, String(params.id)], { host });
          return okResult(data);
        }
        case "export_extension": {
          const args = ["mod", "export-extension"];
          if (params.out_dir) args.push("--out", expandTilde(String(params.out_dir)));
          if (params.port !== undefined) args.push("--port", String(params.port));
          const data = await execWorld(args);
          return okResult(data);
        }
        case "bridge_token": {
          const data = await execWorld(["mod", "bridge-token"]);
          return okResult(data);
        }
        default:
          throw new Error(`Unknown world.mod action: ${String(params.action)}`);
      }
    },
  });

  pi.registerTool({
    name: "world__apps",
    label: "world.apps",
    namespace: ns,
    exposure: "codemode",
    description:
      "Manage personal World apps (list, init, fork, checkpoint, undo, history, remove).",
    parameters: Type.Object({
      action: Type.Union([
        Type.Literal("list"),
        Type.Literal("init"),
        Type.Literal("fork"),
        Type.Literal("checkpoint"),
        Type.Literal("undo"),
        Type.Literal("history"),
        Type.Literal("remove"),
      ]),
      host: Type.Optional(Type.String({ description: "Optional remote host alias (e.g. 'mbp')" })),
      id: Type.Optional(Type.String({ description: "App id" })),
      title: Type.Optional(Type.String({ description: "App title (for init)" })),
      description: Type.Optional(Type.String({ description: "App description (for init)" })),
      new_id: Type.Optional(Type.String({ description: "Target app id (for fork)" })),
      message: Type.Optional(Type.String({ description: "Checkpoint commit message" })),
    }),
    outputSchema: GenericJsonOutputSchema,
    async execute(_id, params: any) {
      const host = resolveHostArg(params);
      switch (params.action) {
        case "list":
          return okResult(await execWorld(["apps", "list"], { host }));
        case "init": {
          if (!params.id) throw new Error("world.apps init requires id");
          const args = ["apps", "init", String(params.id)];
          if (params.title) args.push("--title", String(params.title));
          if (params.description) args.push("--description", String(params.description));
          return okResult(await execWorld(args, { host }));
        }
        case "fork": {
          if (!params.id || !params.new_id) throw new Error("world.apps fork requires id and new_id");
          return okResult(await execWorld(["apps", "fork", String(params.id), String(params.new_id)], { host }));
        }
        case "checkpoint": {
          if (!params.id) throw new Error("world.apps checkpoint requires id");
          const args = ["apps", "checkpoint", String(params.id)];
          if (params.message) args.push("-m", String(params.message));
          return okResult(await execWorld(args, { host }));
        }
        case "undo":
        case "history":
        case "remove": {
          if (!params.id) throw new Error(`world.apps ${params.action} requires id`);
          return okResult(await execWorld(["apps", params.action, String(params.id)], { host }));
        }
        default:
          throw new Error(`Unknown world.apps action: ${String(params.action)}`);
      }
    },
  });

  pi.registerTool({
    name: "world__captures",
    label: "world.captures",
    namespace: ns,
    exposure: "codemode",
    description:
      "Read passively captured browser API endpoints (including GraphQL operation names and request body keys) from the World Chrome extension.",
    parameters: Type.Object({
      host: Type.Optional(Type.String({ description: "Optional remote host alias (e.g. 'mbp')" })),
      filter_host: Type.Optional(Type.String({ description: "Filter by captured domain/host substring (e.g. 'app.ashbyhq.com')" })),
      id: Type.Optional(Type.String({ description: "Exact capture id or hostname to fetch full details" })),
      limit: Type.Optional(Type.Integer({ minimum: 1, maximum: 200, description: "Max captures to return (default 20)" })),
    }),
    outputSchema: GenericJsonOutputSchema,
    async execute(_id, params: any) {
      const host = resolveHostArg(params);
      const args = ["captures"];
      if (params.filter_host) args.push("--host", String(params.filter_host));
      if (params.id) args.push("--id", String(params.id));
      if (params.limit !== undefined) args.push("--limit", String(params.limit));
      return okResult(await execWorld(args, { host }));
    },
  });

  pi.registerTool({
    name: "world__approve",
    label: "world.approve",
    namespace: ns,
    exposure: "codemode",
    description:
      "Request an inline human Approval Gate card in World and block until approved or denied (or return immediately with no_wait:true).",
    parameters: Type.Object({
      action: Type.String({ description: "Short description of the action requiring approval" }),
      host: Type.Optional(Type.String({ description: "Optional remote host alias (e.g. 'mbp')" })),
      app: Type.Optional(Type.String({ description: "Associated app id (default 'agent')" })),
      detail: Type.Optional(Type.String({ description: "Additional details shown on the approval card" })),
      no_wait: Type.Optional(Type.Boolean({ description: "Return immediately after creating the approval" })),
      timeout_secs: Type.Optional(Type.Integer({ minimum: 5, maximum: 3600, description: "Wait timeout in seconds (default 300)" })),
    }),
    outputSchema: GenericJsonOutputSchema,
    async execute(_id, params: any) {
      const host = resolveHostArg(params);
      const args = ["approve", String(params.action)];
      if (params.app) args.push("--app", String(params.app));
      if (params.detail) args.push("--detail", String(params.detail));
      if (params.no_wait) args.push("--no-wait");
      const timeoutSec = params.timeout_secs ?? 300;
      args.push("--timeout-secs", String(timeoutSec));
      return okResult(await execWorld(args, { host, timeoutSec: params.no_wait ? 30 : timeoutSec + 10 }));
    },
  });

  pi.registerTool({
    name: "world__browser_fetch",
    label: "world.browser_fetch",
    namespace: ns,
    exposure: "codemode",
    description:
      "Execute an authenticated fetch() inside the user's live Chrome tab session via the World Chrome extension (reuses cookies/CSRF/session without needing raw credentials).",
    parameters: Type.Object({
      url: Type.String({ description: "Target URL to fetch inside the browser tab" }),
      host: Type.Optional(Type.String({ description: "Optional remote host alias (e.g. 'mbp')" })),
      method: Type.Optional(Type.String({ description: "HTTP method (default GET)" })),
      body: Type.Optional(Type.String({ description: "Optional request body string (e.g. JSON/GraphQL payload)" })),
      headers: Type.Optional(Type.Record(Type.String(), Type.String(), { description: "Optional request headers" })),
      host_match: Type.Optional(Type.String({ description: "Optional tab host substring to run inside (defaults to URL host)" })),
      timeout_ms: Type.Optional(Type.Integer({ minimum: 1000, maximum: 60000, description: "Timeout in ms (default 15000)" })),
    }),
    outputSchema: GenericJsonOutputSchema,
    async execute(_id, params: any) {
      const host = resolveHostArg(params);
      const args = ["browser-fetch", String(params.url)];
      if (params.method) args.push("-X", String(params.method));
      if (params.body !== undefined) args.push("-d", String(params.body));
      if (params.headers && typeof params.headers === "object") {
        for (const [k, v] of Object.entries(params.headers)) {
          args.push("-H", `${k}: ${v}`);
        }
      }
      if (params.host_match) args.push("--host-match", String(params.host_match));
      const timeoutMs = params.timeout_ms ?? 15000;
      args.push("--timeout-ms", String(timeoutMs));
      return okResult(await execWorld(args, { host, timeoutSec: Math.ceil(timeoutMs / 1000) + 10 }));
    },
  });
}
