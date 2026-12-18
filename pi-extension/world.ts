/**
 * Thin Pi codemode facade for the pure-Rust `world` CLI (`world.ts`).
 *
 * Exposes `tools.world.{sh, push, pull, see, run, open, focus, windows, ax, status}`
 * with zero duplicate logic — every call delegates to `world --json`.
 *
 * Why this exists:
 * - Zero bash escaping / temp JSON files for `run({ steps: [...] })`
 * - Zero base64 leaks: `see` and `run({ see: true })` return a ready-to-pass `image` block
 *   (`image(r.image)`) plus screen/active/pointer metadata in one call!
 * - Shell-first + GUI-when-needed on any Tailscale host (`host: "macbook"`) or local machine.
 */

import { execFile } from "node:child_process";
import { readFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";

const WORLD_BIN = process.env.WORLD_BIN || path.join(os.homedir(), ".local", "bin", "world");

const namespace = {
  name: "world",
  description:
    "Control local or Tailscale-connected macOS/Linux computers via one unified surface: shell (sh), files (push/pull), and batched GUI (see/run/open/focus/windows/ax). Use sh/push/pull for files, notes, scripts, and data; use GUI only for visual/interactive apps.",
};

type ExecOut = { stdout: string; stderr: string; code: number };

function execWorld(
  args: string[],
  opts: { stdin?: string; timeoutMs?: number; signal?: AbortSignal } = {},
): Promise<ExecOut> {
  return new Promise((resolve, reject) => {
    const child = execFile(
      WORLD_BIN,
      args,
      {
        timeout: opts.timeoutMs ?? 60_000,
        maxBuffer: 32 * 1024 * 1024,
        signal: opts.signal,
      },
      (err, stdout, stderr) => {
        if (err && (err as NodeJS.ErrnoException).code === "ENOENT") {
          reject(new Error(`world binary not found at ${WORLD_BIN}`));
          return;
        }
        const code =
          err && typeof (err as { code?: unknown }).code === "number"
            ? ((err as { code: number }).code)
            : err
              ? 1
              : 0;
        resolve({ stdout: String(stdout ?? ""), stderr: String(stderr ?? ""), code });
      },
    );
    if (opts.stdin !== undefined && child.stdin) {
      child.stdin.write(opts.stdin);
      child.stdin.end();
    }
  });
}

function hostArgs(host?: string): string[] {
  return host && host.trim() ? ["-H", host.trim()] : [];
}

function parseJsonOrThrow(res: ExecOut, label: string): any {
  const txt = res.stdout.trim();
  if (txt) {
    try {
      return JSON.parse(txt);
    } catch {
      // fall through
    }
  }
  const msg = (res.stderr || res.stdout || `${label} exited with code ${res.code}`).trim();
  throw new Error(msg);
}

async function attachImageBlock(parsed: any): Promise<{ structured: any; imgBlock?: { type: "image"; data: string; mimeType: string } }> {
  const imgPath = typeof parsed?.image_path === "string" ? parsed.image_path : undefined;
  if (!imgPath) return { structured: parsed };
  try {
    const buf = await readFile(imgPath);
    const imgBlock = { type: "image" as const, data: buf.toString("base64"), mimeType: "image/jpeg" };
    return {
      structured: { ...parsed, image: imgBlock },
      imgBlock,
    };
  } catch {
    return { structured: parsed };
  }
}

function makeResult(structured: any, imgBlock?: { type: "image"; data: string; mimeType: string }) {
  const textCopy = structured && typeof structured === "object" && "image" in structured
    ? { ...structured, image: "[image block — pass r.image to image()]" }
    : structured;
  const content: any[] = [{ type: "text", text: JSON.stringify(textCopy) }];
  if (imgBlock) content.push(imgBlock);
  return { content, structuredContent: structured, details: undefined };
}

export default function worldExtension(pi: ExtensionAPI) {
  const common = { namespace, exposure: "codemode" as const, outputSchema: Type.Unknown() };
  const hostOpt = Type.Optional(Type.String({ description: "Target host label (e.g. 'macbook'), Tailscale name, or omit for default/local" }));

  pi.registerTool({
    ...common,
    name: "world__sh",
    label: "World shell",
    description:
      "Run a shell command on the target computer (fast, deterministic). Prefer this over GUI for files, moving/copying, creating notes, scripts, git, and checking state.",
    parameters: Type.Object({
      command: Type.String({ description: "Shell command to run on the target machine" }),
      host: hostOpt,
      cwd: Type.Optional(Type.String({ description: "Working directory on target (supports ~/...)" })),
      timeout_ms: Type.Optional(Type.Number({ description: "Timeout in ms (default 30000, max 300000)" })),
    }),
    async execute(_id, args, signal) {
      const cli = [...hostArgs(args.host), "--json", "sh"];
      if (args.cwd) cli.push("--cwd", args.cwd);
      if (args.timeout_ms) cli.push("--timeout-ms", String(Math.round(args.timeout_ms)));
      cli.push(args.command);
      const res = await execWorld(cli, { timeoutMs: (args.timeout_ms ?? 30_000) + 10_000, signal });
      return makeResult(parseJsonOrThrow(res, "world sh"));
    },
  });

  pi.registerTool({
    ...common,
    name: "world__push",
    label: "World push file",
    description: "Copy a local file to the target computer (creates parent directories automatically).",
    parameters: Type.Object({
      local: Type.String({ description: "Local source file path" }),
      remote: Type.String({ description: "Remote destination path (supports ~/...)" }),
      host: hostOpt,
    }),
    async execute(_id, args, signal) {
      const res = await execWorld([...hostArgs(args.host), "--json", "push", args.local, args.remote], { signal });
      return makeResult(parseJsonOrThrow(res, "world push"));
    },
  });

  pi.registerTool({
    ...common,
    name: "world__pull",
    label: "World pull file",
    description: "Copy a file from the target computer to this machine.",
    parameters: Type.Object({
      remote: Type.String({ description: "Remote source path (supports ~/...)" }),
      local: Type.String({ description: "Local destination path" }),
      host: hostOpt,
    }),
    async execute(_id, args, signal) {
      const res = await execWorld([...hostArgs(args.host), "--json", "pull", args.remote, args.local], { signal });
      return makeResult(parseJsonOrThrow(res, "world pull"));
    },
  });

  pi.registerTool({
    ...common,
    name: "world__status",
    label: "World status",
    description: "Check target host connectivity, screen size (logical coords), permissions, and Tailscale status.",
    parameters: Type.Object({ host: hostOpt }),
    async execute(_id, args, signal) {
      const res = await execWorld([...hostArgs(args.host), "--json", "status"], { signal });
      return makeResult(parseJsonOrThrow(res, "world status"));
    },
  });

  pi.registerTool({
    ...common,
    name: "world__windows",
    label: "World windows",
    description: "List visible windows, IDs, bounds, active window, and pointer on the target computer.",
    parameters: Type.Object({ host: hostOpt }),
    async execute(_id, args, signal) {
      const res = await execWorld([...hostArgs(args.host), "--json", "windows"], { signal });
      return makeResult(parseJsonOrThrow(res, "world windows"));
    },
  });

  pi.registerTool({
    ...common,
    name: "world__see",
    label: "World screenshot",
    description:
      "Capture a screenshot + active window + pointer. Returns { screen, width, height, active, pointer, image_path, image }. Pass r.image to image() to view it — never return r.image directly as text.",
    parameters: Type.Object({
      host: hostOpt,
      max_width: Type.Optional(Type.Number({ description: "Max JPEG width (default 1280)" })),
      quality: Type.Optional(Type.Number({ description: "JPEG quality 30..95 (default 78)" })),
      region: Type.Optional(Type.String({ description: "Crop region 'x,y,w,h' in logical desktop coords" })),
      windows: Type.Optional(Type.Boolean({ description: "Include full window list" })),
    }),
    async execute(_id, args, signal) {
      const cli = [...hostArgs(args.host), "--json", "see"];
      if (args.max_width) cli.push("--max-width", String(Math.round(args.max_width)));
      if (args.quality) cli.push("--quality", String(Math.round(args.quality)));
      if (args.region) cli.push("--region", args.region);
      if (args.windows) cli.push("--windows");
      const res = await execWorld(cli, { signal });
      const parsed = parseJsonOrThrow(res, "world see");
      const { structured, imgBlock } = await attachImageBlock(parsed);
      return makeResult(structured, imgBlock);
    },
  });

  pi.registerTool({
    ...common,
    name: "world__open",
    label: "World open",
    description: "Open a URL, file, or application natively on the target computer. Use app to disambiguate --wait.",
    parameters: Type.Object({
      target: Type.String({ description: "URL, app name, or file path" }),
      host: hostOpt,
      wait: Type.Optional(Type.String({ description: "Wait until a window title/app contains this substring" })),
      app: Type.Optional(Type.String({ description: "Restrict wait match to this app name (e.g. 'Chrome')" })),
      timeout_ms: Type.Optional(Type.Number({ description: "Wait timeout in ms (default 6000)" })),
      see: Type.Optional(Type.Boolean({ description: "Capture screenshot after opening (returns r.image)" })),
      settle: Type.Optional(Type.Number({ description: "Visual settle ms before --see (default 450)" })),
      max_width: Type.Optional(Type.Number({ description: "Max JPEG width if see=true (default 1280)" })),
    }),
    async execute(_id, args, signal) {
      const cli = [...hostArgs(args.host), "--json", "open", args.target];
      if (args.wait) cli.push("--wait", args.wait);
      if (args.app) cli.push("--app", args.app);
      if (args.timeout_ms) cli.push("--timeout-ms", String(Math.round(args.timeout_ms)));
      if (args.settle !== undefined) cli.push("--settle", String(Math.round(args.settle)));
      if (args.max_width) cli.push("--max-width", String(Math.round(args.max_width)));
      if (args.see) cli.push("--see");
      const res = await execWorld(cli, { signal });
      const parsed = parseJsonOrThrow(res, "world open");
      const { structured, imgBlock } = await attachImageBlock(parsed);
      return makeResult(structured, imgBlock);
    },
  });

  pi.registerTool({
    ...common,
    name: "world__focus",
    label: "World focus",
    description: "Bring a window forward by decimal window ID or title/app substring.",
    parameters: Type.Object({
      target: Type.String({ description: "Window ID (decimal) or title/app substring" }),
      host: hostOpt,
      see: Type.Optional(Type.Boolean({ description: "Capture screenshot after focusing (returns r.image)" })),
      max_width: Type.Optional(Type.Number({ description: "Max JPEG width if see=true (default 1280)" })),
    }),
    async execute(_id, args, signal) {
      const cli = [...hostArgs(args.host), "--json", "focus", args.target];
      if (args.see) cli.push("--see");
      if (args.max_width) cli.push("--max-width", String(Math.round(args.max_width)));
      const res = await execWorld(cli, { signal });
      const parsed = parseJsonOrThrow(res, "world focus");
      const { structured, imgBlock } = await attachImageBlock(parsed);
      return makeResult(structured, imgBlock);
    },
  });

  pi.registerTool({
    ...common,
    name: "world__ax",
    label: "World AX controls",
    description: "Inspect or press native macOS Accessibility controls (supports background window ID).",
    parameters: Type.Object({
      host: hostOpt,
      query: Type.Optional(Type.String({ description: "Filter controls by name/role substring" })),
      press: Type.Optional(Type.String({ description: "Control ID (ax-...) to press" })),
      window: Type.Optional(Type.Number({ description: "Target window ID (works even in background on macOS)" })),
    }),
    async execute(_id, args, signal) {
      const cli = [...hostArgs(args.host), "--json", "ax"];
      if (args.query) cli.push("-q", args.query);
      if (args.press) cli.push("--press", args.press);
      if (args.window !== undefined) cli.push("--window", String(Math.round(args.window)));
      const res = await execWorld(cli, { signal });
      return makeResult(parseJsonOrThrow(res, "world ax"));
    },
  });

  pi.registerTool({
    ...common,
    name: "world__run",
    label: "World batch run",
    description:
      "Execute a batch of GUI steps in ONE round-trip. Coordinates are logical screen pixels (from screen WxH). Set see:true to get r.image back (call image(r.image) to view). Step ops: click{x,y,button?('left'|'right'|'middle'),clicks?,count?,modifiers?}, move{x,y,instant?}, drag{x1,y1,x2,y2,ms?,count?,button?}, scroll{x,y,dx?,dy?}, key{combo,count?}, key_hold{key,ms}, type{text,enter?}, paste{text,enter?}, paste_lines{lines,enter?,gap_ms?}, open{target,wait?,app?,timeout_ms?}, focus{id?|query?}, press{id?|query?,window?}, expect{window?,app?}, settle{max_ms?}, sleep{ms}, wait{window?,app?,ax?,timeout_ms?}.",
    parameters: Type.Object({
      steps: Type.Array(Type.Record(Type.String(), Type.Unknown()), { minItems: 1, maxItems: 256 }),
      host: hostOpt,
      see: Type.Optional(Type.Boolean({ description: "Capture screenshot after batch (returns r.image)" })),
      settle_ms: Type.Optional(Type.Number({ description: "Visual settle budget after last step in ms (default 300)" })),
      expect_window: Type.Optional(Type.String({ description: "Abort before input if active window title/app does not match" })),
      expect_app: Type.Optional(Type.String({ description: "Abort before input if active app does not match" })),
      yield_human_ms: Type.Optional(Type.Number({ description: "Abort before input if human HID idle < ms" })),
      continue_on_error: Type.Optional(Type.Boolean({ description: "Continue remaining steps if a step fails" })),
      region: Type.Optional(Type.Object({ x: Type.Number(), y: Type.Number(), w: Type.Number(), h: Type.Number() })),
      max_width: Type.Optional(Type.Number({ description: "Max JPEG width if see=true (default 1280)" })),
      quality: Type.Optional(Type.Number({ description: "JPEG quality 30..95 (default 78)" })),
    }),
    async execute(_id, args, signal) {
      const payload = {
        steps: args.steps,
        see: args.see ?? false,
        settle_ms: args.settle_ms ?? 300,
        ...(args.expect_window ? { expect_window: args.expect_window } : {}),
        ...(args.expect_app ? { expect_app: args.expect_app } : {}),
        ...(args.yield_human_ms !== undefined ? { yield_human_ms: args.yield_human_ms } : {}),
        ...(args.continue_on_error ? { continue_on_error: true } : {}),
        ...(args.region ? { region: args.region } : {}),
        ...(args.max_width ? { max_width: Math.round(args.max_width) } : {}),
        ...(args.quality ? { quality: Math.round(args.quality) } : {}),
      };
      const res = await execWorld([...hostArgs(args.host), "--json", "run", "-"], {
        stdin: JSON.stringify(payload),
        timeoutMs: 90_000,
        signal,
      });
      const parsed = parseJsonOrThrow(res, "world run");
      const { structured, imgBlock } = await attachImageBlock(parsed);
      return makeResult(structured, imgBlock);
    },
  });
}
