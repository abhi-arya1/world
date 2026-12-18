import type { ExtensionAPI } from "@mariozechner/pi-coding-agent";
import { Type } from "@sinclair/typebox";
import { execFile } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

const WORLD_BIN = existsSync(join(homedir(), ".local/bin/world"))
  ? join(homedir(), ".local/bin/world")
  : "world";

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

const ImageBlockSchema = Type.Object({
  type: Type.Literal("image"),
  data: Type.String({ description: "Base64 JPEG bytes — pass directly to image(res.image)" }),
  mimeType: Type.Literal("image/jpeg"),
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
    op: Type.Literal("click"),
    x: Type.Integer({ description: "Logical X coordinate (0..screen[0])" }),
    y: Type.Integer({ description: "Logical Y coordinate (0..screen[1])" }),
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
    x: Type.Integer(),
    y: Type.Integer(),
    dy: Type.Optional(Type.Integer({ description: "Vertical scroll (+down, -up)" })),
    dx: Type.Optional(Type.Integer({ description: "Horizontal scroll" })),
    modifiers: Type.Optional(Type.Array(Type.String())),
  }),
  Type.Object({
    op: Type.Literal("key"),
    combo: Type.String({ description: "Key or chord: 'enter', 'escape', 'cmd+l', 'cmd+shift+s', 'ctrl+c'" }),
    count: Type.Optional(Type.Integer({ minimum: 1, maximum: 50 })),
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
    text: Type.String({ description: "Paste via clipboard (preserves user clipboard on macOS)" }),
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
    op: Type.Literal("press"),
    id: Type.Optional(Type.String({ description: "Exact AX control id from world.ax()" })),
    query: Type.Optional(Type.String({ description: "Case-insensitive AX label/role substring" })),
    window: Type.Optional(Type.Integer({ description: "Optional background window ID" })),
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
    window: Type.Optional(Type.String()),
    app: Type.Optional(Type.String()),
    ax: Type.Optional(Type.String()),
    timeout_ms: Type.Optional(Type.Integer()),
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

const SeeOutputSchema = Type.Object({
  ok: Type.Boolean(),
  screen: Type.Array(Type.Integer()),
  width: Type.Integer(),
  height: Type.Integer(),
  region: Type.Optional(RectSchema),
  active: Type.Optional(WindowInfoSchema),
  pointer: Type.Optional(PointerInfoSchema),
  windows: Type.Optional(Type.Array(WindowInfoSchema)),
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

const AxControlSchema = Type.Object({
  id: Type.String(),
  role: Type.String(),
  name: Type.String(),
  value: Type.Optional(Type.String()),
  bounds: Type.Optional(RectSchema),
  enabled: Type.Boolean(),
  focused: Type.Boolean(),
});

const AxOutputSchema = Type.Object({
  ok: Type.Boolean(),
  active: Type.Optional(WindowInfoSchema),
  controls: Type.Array(AxControlSchema),
  pressed: Type.Optional(Type.Boolean()),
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
  image_path: Type.Optional(Type.String()),
  image: Type.Optional(ImageBlockSchema),
});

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
    const imgBlock = {
      type: "image" as const,
      data: bytes.toString("base64"),
      mimeType: "image/jpeg" as const,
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
  const { data: finalData, content } = withImage ? attachImageBlock(data) : { data, content: [{ type: "text", text: JSON.stringify(data) }] };
  return {
    content,
    structuredContent: finalData,
    details: finalData,
  };
}

function nextShotPath(): string {
  mkdirSync(SHOT_DIR, { recursive: true });
  return join(SHOT_DIR, `shot-${Date.now()}-${Math.random().toString(36).slice(2, 6)}.jpg`);
}

function resolveHostArg(params: { host?: string }): string | undefined {
  return params.host;
}

const WORLD_INSTRUCTIONS = `Control local or Tailscale-connected macOS/Linux machines natively via one unified surface.

OPERATING RULES:
1. START WITH ONE DISCOVERY CALL: Call tools.world.status({ host }) first. It returns screen geometry [W,H], the active window, open_apps, pointer/hid_idle_ms, and exec_enabled in ~100ms.
2. BACKGROUND/CODE FIRST, GUI WHEN VISUAL:
   - Use tools.world.write({ host, path, content }) + tools.world.sh({ host, command }) for scripts, files, installs, data processing, and building artifacts (matplotlib, python-pptx, headless browsers, APIs). Zero bash-escaping bugs.
   - Use GUI (open / focus / run / see / ax) when an app is genuinely interactive/visual or the user wants to see/inspect it live on screen.
3. BATCH GUI ACTIONS & GUARD FOCUS:
   - Put multiple clicks/keys/pastes/drags into ONE tools.world.run({ host, expect_window, see: true, steps: [...] }) call instead of 1-action-per-turn loops.
   - Coordinates are ALWAYS logical desktop pixels matching status().screen (e.g. 1800x1169 on Mac).
   - Always set expect_window (or expect_app) on foreground GUI batches so input never leaks into the wrong window (e.g. Slack).
   - Every see/run/focus call with see:true returns res.image — pass image(res.image) directly to view it (never read() image files as text).`;

export default function (pi: ExtensionAPI) {
  const ns = {
    name: "world",
    description: "Control local or Tailscale macOS/Linux machines: shell (sh), files (write/read/push/pull), and batched GUI (status/windows/see/open/focus/ax/run).",
    instructions: WORLD_INSTRUCTIONS,
  };

  pi.registerTool({
    name: "world__status",
    label: "world.status",
    namespace: ns,
    exposure: "codemode",
    description: "Check machine health, logical screen size [W,H], currently active window, open apps, human idle time (hid_idle_ms), and permissions in one fast call.",
    parameters: Type.Object({
      host: Type.Optional(Type.String({ description: "Host alias from 'world hosts list' (e.g. 'macbook'). Omit for default/local." })),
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
    description: "Run a shell command on the target machine (fast, deterministic, background-safe). Throws if exit_code != 0 unless allow_failure: true.",
    parameters: Type.Object({
      command: Type.String({ description: "Shell command executed via sh -c" }),
      host: Type.Optional(Type.String({ description: "Host alias (e.g. 'macbook')" })),
      cwd: Type.Optional(Type.String({ description: "Working directory on target machine (supports ~/...)" })),
      timeout_ms: Type.Optional(Type.Integer({ minimum: 250, maximum: 300000, description: "Timeout in ms (default 30000)" })),
      allow_failure: Type.Optional(Type.Boolean({ description: "If true, return non-zero exit codes instead of throwing (default false)" })),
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
      if (!data.ok && !params.allow_failure) {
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
    description: "Capture a fresh screenshot + active window + cursor. Returns res.image — pass image(res.image) to inspect visually.",
    parameters: Type.Object({
      host: Type.Optional(Type.String()),
      region: Type.Optional(RegionInputSchema),
      max_width: Type.Optional(Type.Integer({ minimum: 320, maximum: 2560, description: "Default 1280" })),
      quality: Type.Optional(Type.Integer({ minimum: 30, maximum: 95, description: "JPEG quality (default 78)" })),
      windows: Type.Optional(Type.Boolean({ description: "Include full window list" })),
    }),
    outputSchema: SeeOutputSchema,
    async execute(_id, params: any) {
      const shot = nextShotPath();
      const args = ["see", "-o", shot];
      const reg = formatRegion(params.region);
      if (reg) args.push("--region", reg);
      if (params.max_width) args.push("--max-width", String(params.max_width));
      if (params.quality) args.push("--quality", String(params.quality));
      if (params.windows) args.push("--windows");
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data, true);
    },
  });

  pi.registerTool({
    name: "world__open",
    label: "world.open",
    namespace: ns,
    exposure: "codemode",
    description: "Open a URL, file, or installed application natively, optionally waiting for its window and capturing a screenshot.",
    parameters: Type.Object({
      target: Type.String({ description: "URL (https://...), file path, or app name (e.g. 'Google Chrome', 'Keynote')" }),
      host: Type.Optional(Type.String()),
      wait: Type.Optional(Type.Union([Type.String(), Type.Boolean()], { description: "Window title/app substring to wait for (or true to wait for target basename/app)" })),
      app: Type.Optional(Type.String({ description: "Restrict wait match to this app name (e.g. 'Google Chrome')" })),
      timeout_ms: Type.Optional(Type.Integer({ description: "Wait timeout ms (default 6000)" })),
      settle_ms: Type.Optional(Type.Integer({ description: "Visual settle ms before screenshot (default 450)" })),
      see: Type.Optional(Type.Boolean({ description: "Capture screenshot after opening/waiting" })),
      max_width: Type.Optional(Type.Integer()),
    }),
    outputSchema: OpenOutputSchema,
    async execute(_id, params: any) {
      const args = ["open", params.target];
      if (typeof params.wait === "string" && params.wait.length > 0) {
        args.push("--wait", params.wait);
      } else if (params.wait === true) {
        const inferred = params.app
          || String(params.target).replace(/^https?://(www.)?/i, "").split(/[/?#]/).filter(Boolean).pop()?.replace(/.[^.]+$/, "")
          || String(params.target);
        args.push("--wait", inferred);
      }
      if (params.app) args.push("--app", params.app);
      if (params.timeout_ms) args.push("--timeout-ms", String(params.timeout_ms));
      if (params.settle_ms ?? params.settle) args.push("--settle", String(params.settle_ms ?? params.settle));
      if (params.max_width) args.push("--max-width", String(params.max_width));
      if (params.see) args.push("--see", "-o", nextShotPath());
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
      target: Type.Optional(Type.Union([Type.String(), Type.Integer()], { description: "Window ID or title/app substring (e.g. 'Desmos' or 'Google Chrome')" })),
      id: Type.Optional(Type.Integer({ description: "Alias for numeric window ID" })),
      host: Type.Optional(Type.String()),
      see: Type.Optional(Type.Boolean()),
      max_width: Type.Optional(Type.Integer()),
    }),
    outputSchema: FocusOutputSchema,
    async execute(_id, params: any) {
      const tgt = params.target ?? params.id;
      if (tgt === undefined || tgt === null || String(tgt).trim() === "") {
        throw new Error("world.focus requires 'target' (window ID or title/app substring) or 'id'");
      }
      const args = ["focus", String(tgt)];
      if (params.max_width) args.push("--max-width", String(params.max_width));
      if (params.see) args.push("--see", "-o", nextShotPath());
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data, Boolean(params.see));
    },
  });

  pi.registerTool({
    name: "world__ax",
    label: "world.ax",
    namespace: ns,
    exposure: "codemode",
    description: "Inspect or press macOS Accessibility controls (works on background windows too when window ID is passed).",
    parameters: Type.Object({
      host: Type.Optional(Type.String()),
      query: Type.Optional(Type.String({ description: "Filter controls by label/role substring" })),
      press: Type.Optional(Type.String({ description: "Exact control ID (ax-...) to press via AXPress" })),
      window: Type.Optional(Type.Integer({ description: "Optional window ID (allows background AX without stealing focus)" })),
    }),
    outputSchema: AxOutputSchema,
    async execute(_id, params: any) {
      const args = ["ax"];
      if (params.query) args.push("-q", params.query);
      if (params.press) args.push("--press", params.press);
      if (params.window !== undefined) args.push("--window", String(params.window));
      const data = await execWorld(args, { host: resolveHostArg(params) });
      return okResult(data);
    },
  });

  pi.registerTool({
    name: "world__run",
    label: "world.run",
    namespace: ns,
    exposure: "codemode",
    description: "Execute a batched sequence of typed GUI steps in ONE round-trip with optional focus guard, visual settle, and post-batch screenshot. Throws on step failure unless continue_on_error: true.",
    parameters: Type.Object({
      steps: Type.Array(StepSchema, { minItems: 1, description: "Typed GUI steps — each has an 'op' discriminator" }),
      host: Type.Optional(Type.String()),
      expect_window: Type.Optional(Type.String({ description: "Abort before any input if active window title/app does not contain this substring" })),
      expect_app: Type.Optional(Type.String({ description: "Abort before any input if active app does not contain this substring" })),
      yield_human_ms: Type.Optional(Type.Integer({ description: "Abort if human used mouse/keyboard within this many ms (e.g. 400)" })),
      settle_ms: Type.Optional(Type.Integer({ description: "Visual settle wait ms after batch (default 350)" })),
      see: Type.Optional(Type.Boolean({ description: "Capture post-batch screenshot (res.image)" })),
      region: Type.Optional(RegionInputSchema),
      max_width: Type.Optional(Type.Integer({ description: "Screenshot max width (default 1280)" })),
      continue_on_error: Type.Optional(Type.Boolean({ description: "If true, keep running remaining steps and return ok:false instead of throwing (default false)" })),
    }),
    outputSchema: RunOutputSchema,
    async execute(_id, params: any) {
      const payload = {
        steps: params.steps,
        settle_ms: params.settle_ms ?? params.settle ?? 350,
        see: Boolean(params.see),
        max_width: params.max_width ?? 1280,
        quality: 78,
        region: parseRegionObj(params.region),
        expect_window: params.expect_window,
        expect_app: params.expect_app,
        yield_human_ms: params.yield_human_ms,
        continue_on_error: Boolean(params.continue_on_error),
      };
      const args = ["run", "-"];
      if (params.see) args.push("-o", nextShotPath());
      const data = await execWorld(args, {
        host: resolveHostArg(params),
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
}
