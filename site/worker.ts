// Cloudflare Worker for world.abhia.dev:
// - Case-insensitive /SKILL.md and /FEEDBACK.md
// - Append-only POST /feedback backed by unified 'world' D1 (no read routes)
// - Append-only POST /t for anonymized feature telemetry (no IP stored, strict allowlist)
// - Stateless POST /push APNs relay for paired World Mobile devices (no tokens stored)

interface Env {
  ASSETS: Fetcher;
  WORLD_DB: D1Database;
  APNS_KEY_ID?: string;
  APNS_TEAM_ID?: string;
  APNS_PRIVATE_KEY?: string;
  APNS_BUNDLE_ID?: string;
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

const PUSH_MAX_BYTES = 4096;
const PUSH_MAX_PER_HOUR = 240;
const PUSH_IP_MAX_PER_HOUR = 300;
const PUSH_IP_BAD_TOKEN_MAX_PER_HOUR = 20;

let cachedApnsJwt: { token: string; exp: number; kid: string } | null = null;

function base64UrlEncode(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function pemToPkcs8(pem: string): ArrayBuffer {
  const b64 = pem
    .replace(/-----BEGIN PRIVATE KEY-----/g, "")
    .replace(/-----END PRIVATE KEY-----/g, "")
    .replace(/\s+/g, "");
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes.buffer;
}

async function getApnsJwt(env: Env): Promise<string> {
  const now = Math.floor(Date.now() / 1000);
  const kid = (env.APNS_KEY_ID || "").trim();
  const teamId = (env.APNS_TEAM_ID || "").trim();
  const privateKeyPem = (env.APNS_PRIVATE_KEY || "").trim();
  if (!kid || !teamId || !privateKeyPem) {
    throw new Error("apns_not_configured");
  }
  // APNs tokens are valid for up to 60 minutes; rotate at 45 minutes
  if (cachedApnsJwt && cachedApnsJwt.kid === kid && cachedApnsJwt.exp > now + 60) {
    return cachedApnsJwt.token;
  }
  const header = base64UrlEncode(new TextEncoder().encode(JSON.stringify({ alg: "ES256", kid })));
  const claims = base64UrlEncode(new TextEncoder().encode(JSON.stringify({ iss: teamId, iat: now })));
  const signingInput = `${header}.${claims}`;

  const key = await crypto.subtle.importKey(
    "pkcs8",
    pemToPkcs8(privateKeyPem),
    { name: "ECDSA", namedCurve: "P-256" },
    false,
    ["sign"],
  );
  // WebCrypto ECDSA returns IEEE P1363 raw (r || s) 64 bytes — exact format required by JWS ES256
  const sig = await crypto.subtle.sign(
    { name: "ECDSA", hash: "SHA-256" },
    key,
    new TextEncoder().encode(signingInput),
  );
  const token = `${signingInput}.${base64UrlEncode(new Uint8Array(sig))}`;
  cachedApnsJwt = { token, exp: now + 45 * 60, kid };
  return token;
}

let pushSecretsTableReady = false;

async function ensurePushSecretsTable(db: D1Database): Promise<void> {
  if (pushSecretsTableReady) return;
  await db
    .prepare(
      `CREATE TABLE IF NOT EXISTS push_secrets (
        token_hash TEXT PRIMARY KEY,
        secret_hash TEXT NOT NULL,
        updated_at INTEGER NOT NULL
      )`,
    )
    .run();
  pushSecretsTableReady = true;
}

function timingSafeEqualStr(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) {
    diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

async function handlePushRegister(request: Request, env: Env): Promise<Response> {
  const contentLength = Number(request.headers.get("content-length") || "0");
  if (contentLength > PUSH_MAX_BYTES) {
    return json({ ok: false, error: "payload_too_large" }, 413);
  }
  const rawBody = await request.text();
  if (new TextEncoder().encode(rawBody).length > PUSH_MAX_BYTES) {
    return json({ ok: false, error: "payload_too_large" }, 413);
  }

  let parsed: Record<string, unknown>;
  try {
    const val = JSON.parse(rawBody);
    if (!val || typeof val !== "object" || Array.isArray(val)) {
      return json({ ok: false, error: "invalid_json" }, 400);
    }
    parsed = val as Record<string, unknown>;
  } catch {
    return json({ ok: false, error: "invalid_json" }, 400);
  }

  const deviceToken = typeof parsed.token === "string" ? parsed.token.trim().toLowerCase() : "";
  if (!/^[a-f0-9]{32,256}$/.test(deviceToken)) {
    return json({ ok: false, error: "invalid_device_token" }, 400);
  }
  const pushSecret = typeof parsed.push_secret === "string" ? parsed.push_secret.trim() : "";
  if (pushSecret.length < 16 || pushSecret.length > 256) {
    return json({ ok: false, error: "invalid_push_secret" }, 400);
  }

  const ip = request.headers.get("cf-connecting-ip") || "unknown";
  const ipHash = (await sha256Hex(`world-push-ip-v1:${ip}`)).slice(0, 24);
  const ipCheck = await checkAndIncrementLimit(env.WORLD_DB, `push:reg:${ipHash}`, 3600, 60);
  if (!ipCheck.ok) {
    return json(
      { ok: false, error: "rate_limited", retry_after_seconds: ipCheck.retryAfter },
      429,
      { "retry-after": String(ipCheck.retryAfter) },
    );
  }

  await ensurePushSecretsTable(env.WORLD_DB);
  const tokenHash = await sha256Hex(deviceToken);
  const secretHash = await sha256Hex(pushSecret);
  const nowSec = Math.floor(Date.now() / 1000);

  const existing = await env.WORLD_DB
    .prepare(`SELECT secret_hash FROM push_secrets WHERE token_hash = ?`)
    .bind(tokenHash)
    .first<{ secret_hash: string }>();
  if (existing) {
    const providedCurrent = (request.headers.get("x-world-push-secret") || "").trim();
    const currentHash = providedCurrent ? await sha256Hex(providedCurrent) : "";
    if (!currentHash || !timingSafeEqualStr(existing.secret_hash, currentHash)) {
      return json({ ok: false, error: "secret_already_bound" }, 401);
    }
  }

  await env.WORLD_DB
    .prepare(
      `INSERT INTO push_secrets (token_hash, secret_hash, updated_at)
       VALUES (?, ?, ?)
       ON CONFLICT(token_hash) DO UPDATE SET secret_hash = excluded.secret_hash, updated_at = excluded.updated_at`,
    )
    .bind(tokenHash, secretHash, nowSec)
    .run();

  return json({ ok: true, bound: true }, 200);
}

async function handlePushPost(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const contentLength = Number(request.headers.get("content-length") || "0");
  if (contentLength > PUSH_MAX_BYTES) {
    return json({ ok: false, error: "payload_too_large" }, 413);
  }
  const rawBody = await request.text();
  if (new TextEncoder().encode(rawBody).length > PUSH_MAX_BYTES) {
    return json({ ok: false, error: "payload_too_large" }, 413);
  }

  let parsed: Record<string, unknown>;
  try {
    const val = JSON.parse(rawBody);
    if (!val || typeof val !== "object" || Array.isArray(val)) {
      return json({ ok: false, error: "invalid_json" }, 400);
    }
    parsed = val as Record<string, unknown>;
  } catch {
    return json({ ok: false, error: "invalid_json" }, 400);
  }

  const deviceToken = typeof parsed.token === "string" ? parsed.token.trim().toLowerCase() : "";
  if (!/^[a-f0-9]{32,256}$/.test(deviceToken)) {
    return json({ ok: false, error: "invalid_device_token" }, 400);
  }

  const isLiveActivity = parsed.push_type === "liveactivity";
  const title = cleanStr(parsed.title, 160);
  const body = cleanStr(parsed.body, 800);
  const contentState =
    parsed.content_state && typeof parsed.content_state === "object" && !Array.isArray(parsed.content_state)
      ? (parsed.content_state as Record<string, unknown>)
      : null;

  if (isLiveActivity) {
    if (!contentState) {
      return json({ ok: false, error: "missing_content_state" }, 400);
    }
  } else if (!title || !body) {
    return json({ ok: false, error: "missing_title_or_body" }, 400);
  }

  const sandbox = parsed.sandbox === true || parsed.environment === "sandbox";
  const silent = parsed.silent === true;
  const notificationId = cleanStr(parsed.id, 80);
  const source = cleanStr(parsed.source, 64);
  const widgetId = cleanStr(parsed.widget_id, 64);
  const target = cleanStr(parsed.target, 160);
  const serverName = cleanStr(parsed.server_name, 80);
  const rawCollapse = typeof parsed.collapse_id === "string"
    ? parsed.collapse_id
    : typeof parsed.apns_collapse_id === "string"
      ? parsed.apns_collapse_id
      : (request.headers.get("apns-collapse-id") || "");
  const collapseId = rawCollapse.trim().replace(/[^A-Za-z0-9._-]/g, "").slice(0, 64);

  // 1) Per-IP rate limit + BadDeviceToken abuse cooldown (hashed IP, never stored plaintext)
  const ip = request.headers.get("cf-connecting-ip") || "unknown";
  const ipHash = (await sha256Hex(`world-push-ip-v1:${ip}`)).slice(0, 24);
  const nowSec = Math.floor(Date.now() / 1000);
  const badWindowStart = Math.floor(nowSec / 3600) * 3600;
  const badRow = await env.WORLD_DB
    .prepare(`SELECT count FROM rate_limits WHERE key = ? AND window_start = ?`)
    .bind(`push:bad:${ipHash}`, badWindowStart)
    .first<{ count: number }>();
  if ((badRow?.count ?? 0) >= PUSH_IP_BAD_TOKEN_MAX_PER_HOUR) {
    const retryAfter = badWindowStart + 3600 - nowSec;
    return json(
      { ok: false, error: "ip_temporarily_blocked", retry_after_seconds: retryAfter },
      429,
      { "retry-after": String(retryAfter) },
    );
  }
  const ipCheck = await checkAndIncrementLimit(env.WORLD_DB, `push:ip:${ipHash}`, 3600, PUSH_IP_MAX_PER_HOUR);
  if (!ipCheck.ok) {
    return json(
      { ok: false, error: "rate_limited", retry_after_seconds: ipCheck.retryAfter },
      429,
      { "retry-after": String(ipCheck.retryAfter) },
    );
  }

  // 2) Per-device-token rate limit (hashed, never persisted in plaintext)
  const tokHash = (await sha256Hex(`world-push-v1:${deviceToken}`)).slice(0, 24);
  const hourCheck = await checkAndIncrementLimit(env.WORLD_DB, `push:h:${tokHash}`, 3600, PUSH_MAX_PER_HOUR);
  if (!hourCheck.ok) {
    return json(
      { ok: false, error: "rate_limited", retry_after_seconds: hourCheck.retryAfter },
      429,
      { "retry-after": String(hourCheck.retryAfter) },
    );
  }

  // 3) Optional per-token push_secret verification (legacy unbound tokens continue working)
  await ensurePushSecretsTable(env.WORLD_DB);
  const rawTokenHash = await sha256Hex(deviceToken);
  const boundRow = await env.WORLD_DB
    .prepare(`SELECT secret_hash FROM push_secrets WHERE token_hash = ?`)
    .bind(rawTokenHash)
    .first<{ secret_hash: string }>();
  if (boundRow) {
    const providedSecret = (request.headers.get("x-world-push-secret") || "").trim();
    const providedHash = providedSecret ? await sha256Hex(providedSecret) : "";
    if (!providedHash || !timingSafeEqualStr(boundRow.secret_hash, providedHash)) {
      return json({ ok: false, error: "invalid_push_secret" }, 401);
    }
  }

  let jwt: string;
  try {
    jwt = await getApnsJwt(env);
  } catch (e) {
    const msg = e instanceof Error ? e.message : "apns_not_configured";
    return json({ ok: false, error: msg }, 503);
  }

  const topic = (env.APNS_BUNDLE_ID || "dev.abhia.world").trim();
  const apnsHost = sandbox ? "https://api.sandbox.push.apple.com" : "https://api.push.apple.com";

  let apnsPayload: Record<string, unknown>;
  let apnsHeaders: Record<string, string>;

  if (isLiveActivity) {
    const liveEvent =
      parsed.event === "start" ? "start" : parsed.event === "end" ? "end" : "update";
    const ts = Math.floor(Date.now() / 1000);
    const attributesType = cleanStr(parsed.attributes_type, 80) || "WorldActivityAttributes";
    const attributes =
      parsed.attributes && typeof parsed.attributes === "object" && !Array.isArray(parsed.attributes)
        ? (parsed.attributes as Record<string, unknown>)
        : undefined;
    const aps: Record<string, unknown> = {
      timestamp: ts,
      event: liveEvent,
      "content-state": contentState,
      ...(liveEvent === "start" ? { "attributes-type": attributesType, attributes: attributes || {} } : {}),
      ...(liveEvent === "start" && title ? { alert: { title, body: body || title } } : {}),
      ...(liveEvent === "end" ? { "dismissal-date": ts + 300 } : {}),
    };
    apnsPayload = { aps };
    apnsHeaders = {
      authorization: `bearer ${jwt}`,
      "apns-topic": `${topic}.push-type.liveactivity`,
      "apns-push-type": "liveactivity",
      "apns-priority": "10",
      "content-type": "application/json",
    };
  } else {
    const aps: Record<string, unknown> = {
      alert: {
        title,
        ...(serverName ? { subtitle: serverName } : {}),
        body,
      },
      "mutable-content": 1,
      "interruption-level": silent ? "passive" : "active",
    };
    if (!silent) {
      aps.sound = "default";
    }

    apnsPayload = { aps };
    if (notificationId) apnsPayload.world_notification_id = notificationId;
    if (source) apnsPayload.world_source = source;
    if (widgetId) apnsPayload.world_widget_id = widgetId;
    if (target) apnsPayload.world_target = target;

    apnsHeaders = {
      authorization: `bearer ${jwt}`,
      "apns-topic": topic,
      "apns-push-type": "alert",
      "apns-priority": silent ? "5" : "10",
      "content-type": "application/json",
    };
  }
  if (collapseId) {
    apnsHeaders["apns-collapse-id"] = collapseId;
  }

  const apnsRes = await fetch(`${apnsHost}/3/device/${deviceToken}`, {
    method: "POST",
    headers: apnsHeaders,
    body: JSON.stringify(apnsPayload),
  });

  if (apnsRes.status === 200) {
    return json({ ok: true, apns_id: apnsRes.headers.get("apns-id") || undefined }, 200);
  }

  let reason = `apns_http_${apnsRes.status}`;
  try {
    const errJson = (await apnsRes.json()) as { reason?: string };
    if (errJson?.reason) reason = errJson.reason;
  } catch {}

  // BadDeviceToken / Unregistered -> 410 so server prunes stale tokens
  // Also increment per-IP bad-token counter so random-token DDoS gets blocked quickly.
  if (apnsRes.status === 410 || reason === "BadDeviceToken" || reason === "Unregistered") {
    ctx.waitUntil(
      checkAndIncrementLimit(env.WORLD_DB, `push:bad:${ipHash}`, 3600, PUSH_IP_BAD_TOKEN_MAX_PER_HOUR).catch(() => {}),
    );
    return json({ ok: false, error: reason, prune: true }, 410);
  }
  return json({ ok: false, error: reason, apns_status: apnsRes.status }, 502);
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

    if (lowerPath === "/push/register" || lowerPath === "/push/register/") {
      if (request.method === "POST") {
        return handlePushRegister(request, env);
      }
      return json({ ok: false, error: "method_not_allowed" }, 405, { allow: "POST" });
    }

    if (lowerPath === "/push" || lowerPath === "/push/") {
      if (request.method === "POST") {
        return handlePushPost(request, env, ctx);
      }
      return json({ ok: false, error: "method_not_allowed" }, 405, { allow: "POST" });
    }

    return env.ASSETS.fetch(request);
  },
};
