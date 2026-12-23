interface D1PreparedStatement {
  bind(...values: unknown[]): D1PreparedStatement;
  first<T = Record<string, unknown>>(colName?: string): Promise<T | null>;
  run(): Promise<{ success: boolean }>;
}

interface D1Database {
  prepare(query: string): D1PreparedStatement;
}

interface Env {
  ASSETS: {
    fetch(request: Request): Promise<Response>;
  };
  FEEDBACK_DB: D1Database;
}

const MAX_MESSAGE_CHARS = 2000;
const MIN_MESSAGE_CHARS = 5;
const MAX_BODY_BYTES = 8192;
const MAX_FIELD_CHARS = 120;
const MAX_CONTEXT_CHARS = 500;
const MAX_LINKS = 3;

const RATE_LIMIT_HOUR_MAX = 5;
const RATE_LIMIT_DAY_MAX = 20;
const ALLOWED_CATEGORIES = new Set(["bug", "feature", "ux", "docs", "agent", "other"]);

const CORS_HEADERS: Record<string, string> = {
  "access-control-allow-origin": "*",
  "access-control-allow-methods": "POST, OPTIONS",
  "access-control-allow-headers": "content-type",
  "cache-control": "no-store",
};

function jsonResponse(body: unknown, status: number, extraHeaders?: Record<string, string>): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      ...CORS_HEADERS,
      ...(extraHeaders ?? {}),
    },
  });
}

async function sha256Hex(input: string): Promise<string> {
  const bytes = new TextEncoder().encode(input);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

function cleanText(value: unknown, maxLen: number): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F]/g, "").trim();
  if (!trimmed) return null;
  return trimmed.slice(0, maxLen);
}

function detectSpam(message: string): string | null {
  const links = message.match(/https?:\/\//gi);
  if (links && links.length > MAX_LINKS) {
    return "too_many_links";
  }
  if (/(.)\1{14,}/.test(message)) {
    return "repeated_characters";
  }
  const lower = message.toLowerCase();
  const spamPhrases = [
    "buy viagra",
    "casino bonus",
    "crypto giveaway",
    "whatsapp me at",
    "seo backlinks",
    "guaranteed followers",
  ];
  if (spamPhrases.some((p) => lower.includes(p))) {
    return "spam_content";
  }
  return null;
}

async function handleFeedbackPost(request: Request, env: Env): Promise<Response> {
  const contentLength = Number(request.headers.get("content-length") || "0");
  if (Number.isFinite(contentLength) && contentLength > MAX_BODY_BYTES) {
    return jsonResponse({ ok: false, error: "payload_too_large", max_bytes: MAX_BODY_BYTES }, 413);
  }

  let rawBody: string;
  try {
    rawBody = await request.text();
  } catch {
    return jsonResponse({ ok: false, error: "invalid_body" }, 400);
  }

  if (new TextEncoder().encode(rawBody).byteLength > MAX_BODY_BYTES) {
    return jsonResponse({ ok: false, error: "payload_too_large", max_bytes: MAX_BODY_BYTES }, 413);
  }

  const contentType = (request.headers.get("content-type") || "").toLowerCase();
  let messageRaw = "";
  let category: string | null = null;
  let source: string | null = null;
  let version: string | null = null;
  let os: string | null = null;
  let context: string | null = null;
  let honeypot = "";

  if (contentType.includes("application/json") || rawBody.trim().startsWith("{")) {
    let parsed: Record<string, unknown>;
    try {
      const val = JSON.parse(rawBody);
      if (!val || typeof val !== "object" || Array.isArray(val)) {
        return jsonResponse({ ok: false, error: "invalid_json" }, 400);
      }
      parsed = val as Record<string, unknown>;
    } catch {
      return jsonResponse({ ok: false, error: "invalid_json" }, 400);
    }

    // Honeypot fields — silently accept without storing to frustrate naive bots.
    honeypot = String(parsed.website ?? parsed.url ?? parsed.hp ?? "").trim();
    messageRaw = typeof parsed.message === "string"
      ? parsed.message
      : typeof parsed.feedback === "string"
        ? parsed.feedback
        : "";
    const cat = cleanText(parsed.category, 32)?.toLowerCase() ?? null;
    category = cat && ALLOWED_CATEGORIES.has(cat) ? cat : "other";
    source = cleanText(parsed.source, MAX_FIELD_CHARS);
    version = cleanText(parsed.version, MAX_FIELD_CHARS);
    os = cleanText(parsed.os, MAX_FIELD_CHARS);
    context = cleanText(parsed.context, MAX_CONTEXT_CHARS);
  } else {
    messageRaw = rawBody;
    category = "other";
  }

  if (honeypot.length > 0) {
    return jsonResponse({ ok: true, id: "fb_accepted" }, 201);
  }

  const cleaned = messageRaw.replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F]/g, "").trim();
  if (cleaned.length < MIN_MESSAGE_CHARS) {
    return jsonResponse(
      { ok: false, error: "message_too_short", min_chars: MIN_MESSAGE_CHARS },
      400,
    );
  }
  if (cleaned.length > MAX_MESSAGE_CHARS) {
    return jsonResponse(
      { ok: false, error: "message_too_long", max_chars: MAX_MESSAGE_CHARS, length: cleaned.length },
      400,
    );
  }

  const spamReason = detectSpam(cleaned);
  if (spamReason) {
    return jsonResponse({ ok: false, error: "rejected_spam", reason: spamReason }, 422);
  }

  const clientIp =
    request.headers.get("cf-connecting-ip") ||
    request.headers.get("x-forwarded-for")?.split(",")[0]?.trim() ||
    "unknown";
  const ipHash = (await sha256Hex(`world-fb-ip-v1:${clientIp}`)).slice(0, 32);
  const msgHash = (await sha256Hex(cleaned.toLowerCase().replace(/\s+/g, " "))).slice(0, 32);

  const nowSec = Math.floor(Date.now() / 1000);
  const hourWindow = Math.floor(nowSec / 3600) * 3600;
  const dayCutoffIso = new Date((nowSec - 86400) * 1000).toISOString();
  const dedupCutoffIso = new Date((nowSec - 3600) * 1000).toISOString();

  // Hourly per-IP rate limit (atomic increment in D1)
  const hourRow = await env.FEEDBACK_DB.prepare(
    `INSERT INTO rate_limits (ip_hash, window_start, count)
     VALUES (?, ?, 1)
     ON CONFLICT(ip_hash, window_start) DO UPDATE SET count = count + 1
     RETURNING count`,
  )
    .bind(ipHash, hourWindow)
    .first<{ count: number }>();

  if ((hourRow?.count ?? 0) > RATE_LIMIT_HOUR_MAX) {
    const retryAfter = hourWindow + 3600 - nowSec;
    return jsonResponse(
      { ok: false, error: "rate_limited", limit: `${RATE_LIMIT_HOUR_MAX}/hour`, retry_after_seconds: retryAfter },
      429,
      { "retry-after": String(Math.max(60, retryAfter)) },
    );
  }

  // Daily per-IP cap
  const dayRow = await env.FEEDBACK_DB.prepare(
    `SELECT COUNT(*) AS cnt FROM feedback WHERE ip_hash = ? AND created_at >= ?`,
  )
    .bind(ipHash, dayCutoffIso)
    .first<{ cnt: number }>();

  if ((dayRow?.cnt ?? 0) >= RATE_LIMIT_DAY_MAX) {
    return jsonResponse(
      { ok: false, error: "rate_limited", limit: `${RATE_LIMIT_DAY_MAX}/day`, retry_after_seconds: 3600 },
      429,
      { "retry-after": "3600" },
    );
  }

  // Duplicate suppression (same normalized message within 1 hour)
  const dupRow = await env.FEEDBACK_DB.prepare(
    `SELECT id FROM feedback WHERE msg_hash = ? AND created_at >= ? LIMIT 1`,
  )
    .bind(msgHash, dedupCutoffIso)
    .first<{ id: string }>();

  if (dupRow) {
    return jsonResponse({ ok: false, error: "duplicate_submission" }, 409);
  }

  const id = `fb_${crypto.randomUUID().replace(/-/g, "").slice(0, 16)}`;
  const createdAt = new Date().toISOString();
  const country = cleanText(request.headers.get("cf-ipcountry"), 8);
  const userAgent = cleanText(request.headers.get("user-agent"), 160);

  await env.FEEDBACK_DB.prepare(
    `INSERT INTO feedback (id, created_at, message, category, source, version, os, context, ip_hash, country, user_agent, msg_hash)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  )
    .bind(id, createdAt, cleaned, category, source, version, os, context, ipHash, country, userAgent, msgHash)
    .run();

  // Opportunistic cleanup of old rate-limit buckets (> 48h old)
  if (Math.random() < 0.05) {
    await env.FEEDBACK_DB.prepare(`DELETE FROM rate_limits WHERE window_start < ?`)
      .bind(hourWindow - 172800)
      .run()
      .catch(() => {});
  }

  return jsonResponse({ ok: true, id, received_at: createdAt }, 201);
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const lowerPath = url.pathname.toLowerCase();

    if (lowerPath === "/skill.md") {
      const assetUrl = new URL("/SKILL.md", url.origin);
      const res = await env.ASSETS.fetch(new Request(assetUrl, request));
      const headers = new Headers(res.headers);
      headers.set("content-type", "text/markdown; charset=utf-8");
      headers.set("cache-control", "public, max-age=300");
      return new Response(res.body, {
        status: res.status,
        statusText: res.statusText,
        headers,
      });
    }

    if (lowerPath === "/feedback.md") {
      const assetUrl = new URL("/FEEDBACK.md", url.origin);
      const res = await env.ASSETS.fetch(new Request(assetUrl, request));
      const headers = new Headers(res.headers);
      headers.set("content-type", "text/markdown; charset=utf-8");
      headers.set("cache-control", "public, max-age=300");
      return new Response(res.body, {
        status: res.status,
        statusText: res.statusText,
        headers,
      });
    }

    if (lowerPath === "/feedback" || lowerPath === "/feedback/") {
      if (request.method === "OPTIONS") {
        return new Response(null, { status: 204, headers: CORS_HEADERS });
      }
      if (request.method === "POST") {
        return handleFeedbackPost(request, env);
      }
      if (request.method === "GET" || request.method === "HEAD") {
        // Append-only: never expose submitted feedback. Serve usage docs instead.
        const assetUrl = new URL("/FEEDBACK.md", url.origin);
        const res = await env.ASSETS.fetch(new Request(assetUrl, request));
        const headers = new Headers(res.headers);
        headers.set("content-type", "text/markdown; charset=utf-8");
        headers.set("cache-control", "public, max-age=300");
        return new Response(res.body, {
          status: res.status,
          statusText: res.statusText,
          headers,
        });
      }
      return jsonResponse({ ok: false, error: "method_not_allowed", allowed: ["POST", "GET"] }, 405, {
        allow: "POST, GET, OPTIONS",
      });
    }

    return env.ASSETS.fetch(request);
  },
};
