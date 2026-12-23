// Cloudflare Worker for world.abhia.dev:
// - Case-insensitive /SKILL.md and /FEEDBACK.md
// - Append-only POST /feedback backed by unified 'world' D1 (no read routes)
// - Append-only POST /t for anonymized feature telemetry (no IP stored, strict allowlist)

interface Env {
  ASSETS: Fetcher;
  WORLD_DB: D1Database;
}

const MIN_CHARS = 5;
const MAX_CHARS = 2000;
const MAX_BODY_BYTES = 16 * 1024;
const MAX_PER_HOUR = 5;
const MAX_PER_DAY = 20;
const TELEMETRY_MAX_BYTES = 1024;
const TELEMETRY_MAX_PER_HOUR = 120;

const ALLOWED_CATEGORIES = new Set(["bug", "feature", "docs", "ux", "general"]);
const ALLOWED_EVENTS = new Set([
  "install",
  "daemon_start",
  "app_open",
  "display_create",
  "display_takeover",
  "space_create",
  "mcp_call",
  "mcp_http_call",
  "tailscale_enable",
  "pair_ios",
  "widget_upsert",
  "notify_send",
  "cli_cmd",
]);

const SPAM_PATTERNS = [
  /\b(viagra|cialis|casino|crypto\s+giveaway|forex\s+signals|seo\s+services|buy\s+followers)\b/i,
  /https?:\/\/.*https?:\/\/.*https?:\/\//i,
];

function json(data: unknown, status = 200, extraHeaders: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
      "access-control-allow-origin": "*",
      "access-control-allow-methods": "POST, OPTIONS",
      "access-control-allow-headers": "content-type",
      ...extraHeaders,
    },
  });
}

async function sha256Hex(input: string): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(input));
  return Array.from(new Uint8Array(buf))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

function cleanStr(val: unknown, maxLen: number): string | null {
  if (typeof val !== "string") return null;
  const s = val.replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F]/g, "").trim();
  if (!s) return null;
  return s.length > maxLen ? s.slice(0, maxLen) : s;
}

async function checkAndIncrementLimit(
  db: D1Database,
  key: string,
  windowSeconds: number,
  maxAllowed: number,
): Promise<{ ok: boolean; retryAfter: number }> {
  const nowSec = Math.floor(Date.now() / 1000);
  const windowStart = Math.floor(nowSec / windowSeconds) * windowSeconds;
  const row = await db
    .prepare(
      `INSERT INTO rate_limits (key, window_start, count) VALUES (?, ?, 1)
       ON CONFLICT(key, window_start) DO UPDATE SET count = count + 1
       RETURNING count`,
    )
    .bind(key, windowStart)
    .first<{ count: number }>();

  const count = row?.count ?? 1;
  if (count > maxAllowed) {
    return { ok: false, retryAfter: windowStart + windowSeconds - nowSec };
  }
  return { ok: true, retryAfter: 0 };
}

async function handleFeedbackPost(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const contentLength = Number(request.headers.get("content-length") || "0");
  if (contentLength > MAX_BODY_BYTES) {
    return json({ error: "payload_too_large", max_bytes: MAX_BODY_BYTES }, 413);
  }

  const rawBody = await request.text();
  if (new TextEncoder().encode(rawBody).length > MAX_BODY_BYTES) {
    return json({ error: "payload_too_large", max_bytes: MAX_BODY_BYTES }, 413);
  }

  const contentType = (request.headers.get("content-type") || "").toLowerCase();
  let message = "";
  let category = "general";
  let source = "unknown";
  let version: string | null = null;
  let os: string | null = null;
  let context: string | null = null;
  let honeypot = "";

  if (contentType.includes("application/json")) {
    let parsed: Record<string, unknown>;
    try {
      const val = JSON.parse(rawBody);
      if (!val || typeof val !== "object" || Array.isArray(val)) {
        return json({ error: "invalid_json", detail: "Body must be a JSON object." }, 400);
      }
      parsed = val as Record<string, unknown>;
    } catch {
      return json({ error: "invalid_json", detail: "Malformed JSON body." }, 400);
    }

    if (typeof parsed.website === "string" && parsed.website.trim().length > 0) {
      honeypot = parsed.website.trim();
    }
    if (typeof parsed.email_confirm === "string" && parsed.email_confirm.trim().length > 0) {
      honeypot = parsed.email_confirm.trim();
    }

    message = cleanStr(parsed.message ?? parsed.feedback ?? parsed.text, MAX_CHARS + 1) ?? "";
    const cat = cleanStr(parsed.category, 32)?.toLowerCase();
    if (cat && ALLOWED_CATEGORIES.has(cat)) category = cat;
    source = cleanStr(parsed.source, 64) ?? "unknown";
    version = cleanStr(parsed.version, 32);
    os = cleanStr(parsed.os, 64);
    context = cleanStr(parsed.context, 240);
  } else if (contentType.includes("text/plain") || !contentType) {
    message = cleanStr(rawBody, MAX_CHARS + 1) ?? "";
    source = "text";
  } else {
    return json({ error: "unsupported_media_type", detail: "Use application/json or text/plain." }, 415);
  }

  if (honeypot) {
    return json({ ok: true, id: "fb_accepted" }, 201);
  }
  if (message.length < MIN_CHARS) {
    return json({ error: "message_too_short", min_chars: MIN_CHARS }, 400);
  }
  if (message.length > MAX_CHARS) {
    return json({ error: "message_too_long", max_chars: MAX_CHARS, received: message.length }, 400);
  }
  if (/(.)\1{24,}/.test(message) || SPAM_PATTERNS.some((re) => re.test(message))) {
    return json({ error: "rejected_spam" }, 400);
  }

  const clientIp =
    request.headers.get("cf-connecting-ip") ||
    request.headers.get("x-forwarded-for")?.split(",")[0]?.trim() ||
    "unknown";
  const ipHash = (await sha256Hex(`world-fb-v1:${clientIp}`)).slice(0, 32);
  const msgHash = (await sha256Hex(message.toLowerCase().replace(/\s+/g, " "))).slice(0, 32);

  const hourCheck = await checkAndIncrementLimit(env.WORLD_DB, `fb:h:${ipHash}`, 3600, MAX_PER_HOUR);
  if (!hourCheck.ok) {
    return json(
      { error: "rate_limited", limit: `${MAX_PER_HOUR} per hour`, retry_after_seconds: hourCheck.retryAfter },
      429,
      { "retry-after": String(hourCheck.retryAfter) },
    );
  }
  const dayCheck = await checkAndIncrementLimit(env.WORLD_DB, `fb:d:${ipHash}`, 86400, MAX_PER_DAY);
  if (!dayCheck.ok) {
    return json(
      { error: "rate_limited", limit: `${MAX_PER_DAY} per day`, retry_after_seconds: dayCheck.retryAfter },
      429,
      { "retry-after": String(dayCheck.retryAfter) },
    );
  }

  const dup = await env.WORLD_DB.prepare(
    `SELECT id FROM feedback WHERE ip_hash = ? AND msg_hash = ? AND created_at > datetime('now', '-1 hour') LIMIT 1`,
  )
    .bind(ipHash, msgHash)
    .first<{ id: string }>();
  if (dup) {
    return json({ error: "duplicate_submission", detail: "Same feedback already received recently." }, 409);
  }

  const id = `fb_${crypto.randomUUID().replace(/-/g, "").slice(0, 16)}`;
  const createdAt = new Date().toISOString();
  const country = cleanStr(request.headers.get("cf-ipcountry"), 8);
  const userAgent = cleanStr(request.headers.get("user-agent"), 160);

  await env.WORLD_DB.prepare(
    `INSERT INTO feedback (id, created_at, message, category, source, version, os, context, ip_hash, country, user_agent, msg_hash)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  )
    .bind(id, createdAt, message, category, source, version, os, context, ipHash, country, userAgent, msgHash)
    .run();

  ctx.waitUntil(
    env.WORLD_DB.prepare(`DELETE FROM rate_limits WHERE window_start < ?`)
      .bind(Math.floor(Date.now() / 1000) - 2 * 86400)
      .run()
      .catch(() => {}),
  );

  return json({ ok: true, id, received_at: createdAt }, 201);
}

async function handleTelemetryPost(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const contentLength = Number(request.headers.get("content-length") || "0");
  if (contentLength > TELEMETRY_MAX_BYTES) {
    return new Response(null, { status: 413 });
  }

  const rawBody = await request.text();
  if (new TextEncoder().encode(rawBody).length > TELEMETRY_MAX_BYTES) {
    return new Response(null, { status: 413 });
  }

  let parsed: Record<string, unknown>;
  try {
    const val = JSON.parse(rawBody);
    if (!val || typeof val !== "object" || Array.isArray(val)) {
      return new Response(null, { status: 400 });
    }
    parsed = val as Record<string, unknown>;
  } catch {
    return new Response(null, { status: 400 });
  }

  const event = cleanStr(parsed.event, 48);
  const installId = cleanStr(parsed.install_id, 64);
  if (!event || !ALLOWED_EVENTS.has(event) || !installId || !/^[a-zA-Z0-9_-]{8,64}$/.test(installId)) {
    return new Response(null, { status: 400 });
  }

  // Rate limit by hashed IP (never persisted in telemetry table)
  const clientIp =
    request.headers.get("cf-connecting-ip") ||
    request.headers.get("x-forwarded-for")?.split(",")[0]?.trim() ||
    "unknown";
  const ipHash = (await sha256Hex(`world-t-v1:${clientIp}`)).slice(0, 24);
  const hourCheck = await checkAndIncrementLimit(env.WORLD_DB, `t:h:${ipHash}`, 3600, TELEMETRY_MAX_PER_HOUR);
  if (!hourCheck.ok) {
    return new Response(null, { status: 429 });
  }

  const version = cleanStr(parsed.version, 32);
  const os = cleanStr(parsed.os, 32);
  const arch = cleanStr(parsed.arch, 32);
  // Strict sanitized metadata (small scalar key/value object only, <= 240 chars)
  let meta: string | null = null;
  if (parsed.meta && typeof parsed.meta === "object" && !Array.isArray(parsed.meta)) {
    const safe: Record<string, string | number | boolean> = {};
    let keys = 0;
    for (const [k, v] of Object.entries(parsed.meta as Record<string, unknown>)) {
      if (keys >= 6) break;
      if (!/^[a-z0-9_]{1,24}$/.test(k)) continue;
      if (typeof v === "string") {
        const cleaned = cleanStr(v, 48);
        if (cleaned !== null) {
          safe[k] = cleaned;
          keys++;
        }
      } else if (typeof v === "number" && Number.isFinite(v)) {
        safe[k] = v;
        keys++;
      } else if (typeof v === "boolean") {
        safe[k] = v;
        keys++;
      }
    }
    if (keys > 0) {
      const serialized = JSON.stringify(safe);
      if (serialized.length <= 240) meta = serialized;
    }
  }

  const createdAt = new Date().toISOString();
  const country = cleanStr(request.headers.get("cf-ipcountry"), 8);

  ctx.waitUntil(
    env.WORLD_DB.prepare(
      `INSERT INTO telemetry (created_at, install_id, event, version, os, arch, meta, country)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    )
      .bind(createdAt, installId, event, version, os, arch, meta, country)
      .run()
      .catch(() => {}),
  );

  return new Response(null, {
    status: 204,
    headers: { "cache-control": "no-store" },
  });
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const url = new URL(request.url);
    const lowerPath = url.pathname.toLowerCase();

    if (lowerPath === "/skill.md") {
      url.pathname = "/SKILL.md";
      const res = await env.ASSETS.fetch(new Request(url.toString(), request));
      const headers = new Headers(res.headers);
      headers.set("content-type", "text/markdown; charset=utf-8");
      headers.set("cache-control", "public, max-age=300");
      return new Response(res.body, { status: res.status, headers });
    }

    if (lowerPath === "/feedback.md") {
      url.pathname = "/FEEDBACK.md";
      const res = await env.ASSETS.fetch(new Request(url.toString(), request));
      const headers = new Headers(res.headers);
      headers.set("content-type", "text/markdown; charset=utf-8");
      headers.set("cache-control", "public, max-age=300");
      return new Response(res.body, { status: res.status, headers });
    }

    if (lowerPath === "/feedback" || lowerPath === "/feedback/") {
      if (request.method === "OPTIONS") {
        return new Response(null, {
          status: 204,
          headers: {
            "access-control-allow-origin": "*",
            "access-control-allow-methods": "POST, OPTIONS",
            "access-control-allow-headers": "content-type",
            "access-control-max-age": "86400",
          },
        });
      }
      if (request.method === "POST") {
        return handleFeedbackPost(request, env, ctx);
      }
      if (request.method === "GET" || request.method === "HEAD") {
        url.pathname = "/FEEDBACK.md";
        const res = await env.ASSETS.fetch(new Request(url.toString(), request));
        const headers = new Headers(res.headers);
        headers.set("content-type", "text/markdown; charset=utf-8");
        headers.set("cache-control", "public, max-age=300");
        return new Response(request.method === "HEAD" ? null : res.body, { status: res.status, headers });
      }
      return json({ error: "method_not_allowed", allowed: ["POST"] }, 405, { allow: "POST, OPTIONS" });
    }

    if (lowerPath === "/t" || lowerPath === "/t/") {
      if (request.method === "POST") {
        return handleTelemetryPost(request, env, ctx);
      }
      if (request.method === "GET" || request.method === "HEAD") {
        return Response.redirect("https://world.abhia.dev/docs/telemetry/", 302);
      }
      return new Response(null, { status: 405, headers: { allow: "POST" } });
    }

    return env.ASSETS.fetch(request);
  },
};
