import { describe, expect, test, beforeEach, afterEach } from "bun:test";
import worker from "./worker";

// Minimal in-memory D1 mock supporting rate_limits and push_secrets tables used by worker.ts
function createMockD1() {
  const rateLimits = new Map<string, number>();
  const pushSecrets = new Map<string, { secret_hash: string; updated_at: number }>();

  const makeStmt = (sql: string, binds: unknown[] = []) => ({
    bind(...args: unknown[]) {
      return makeStmt(sql, args);
    },
    async first<T = Record<string, unknown>>(): Promise<T | null> {
      if (sql.includes("FROM rate_limits")) {
        const [key, win] = binds as [string, number];
        const count = rateLimits.get(`${key}:${win}`);
        return count !== undefined ? ({ count } as unknown as T) : null;
      }
      if (sql.includes("FROM push_secrets")) {
        const [tokenHash] = binds as [string];
        const row = pushSecrets.get(tokenHash);
        return row ? ({ secret_hash: row.secret_hash } as unknown as T) : null;
      }
      return null;
    },
    async run() {
      if (sql.includes("INSERT INTO rate_limits")) {
        const [key, win] = binds as [string, number];
        const k = `${key}:${win}`;
        rateLimits.set(k, (rateLimits.get(k) ?? 0) + 1);
      } else if (sql.includes("INSERT INTO push_secrets")) {
        const [tokenHash, secretHash, updatedAt] = binds as [string, string, number];
        pushSecrets.set(tokenHash, { secret_hash: secretHash, updated_at: updatedAt });
      }
      return { success: true };
    },
  });

  return {
    prepare(sql: string) {
      return makeStmt(sql);
    },
  };
}

// Generate a throwaway P-256 PKCS#8 PEM key at test time so APNs JWT signing runs for real
async function createTestP256Pem(): Promise<string> {
  const kp = await crypto.subtle.generateKey(
    { name: "ECDSA", namedCurve: "P-256" },
    true,
    ["sign", "verify"],
  );
  const pkcs8 = new Uint8Array(await crypto.subtle.exportKey("pkcs8", kp.privateKey));
  let bin = "";
  for (let i = 0; i < pkcs8.length; i++) bin += String.fromCharCode(pkcs8[i]);
  const b64 = btoa(bin);
  return `-----BEGIN PRIVATE KEY-----\n${b64}\n-----END PRIVATE KEY-----`;
}

const VALID_TOKEN = "a".repeat(64);
const VALID_TOKEN_2 = "b".repeat(64);
const SECRET_1 = "test-push-secret-0123456789abcdef";
const SECRET_2 = "rotated-push-secret-fedcba9876543210";

let origFetch: typeof globalThis.fetch;
let capturedFetches: Array<{ url: string; headers: Record<string, string>; body: Record<string, unknown> }> = [];
let mockApnsStatus = 200;
let mockApnsBody: Record<string, unknown> = {};

beforeEach(() => {
  origFetch = globalThis.fetch;
  capturedFetches = [];
  mockApnsStatus = 200;
  mockApnsBody = {};
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input.toString();
    const headers = (init?.headers ?? {}) as Record<string, string>;
    const body = init?.body ? JSON.parse(String(init.body)) : {};
    capturedFetches.push({ url, headers, body });
    return new Response(JSON.stringify(mockApnsBody), {
      status: mockApnsStatus,
      headers: { "content-type": "application/json", "apns-id": "mock-apns-id-1" },
    });
  }) as typeof globalThis.fetch;
});

afterEach(() => {
  globalThis.fetch = origFetch;
});

async function makeEnv() {
  return {
    ASSETS: { fetch: async () => new Response("asset", { status: 200 }) },
    WORLD_DB: createMockD1(),
    APNS_KEY_ID: "TESTKEY123",
    APNS_TEAM_ID: "TEAM123456",
    APNS_PRIVATE_KEY: await createTestP256Pem(),
    APNS_BUNDLE_ID: "dev.abhia.world",
  } as any;
}

const mockCtx = {
  waitUntil(_p: Promise<unknown>) {},
  passThroughOnException() {},
} as any;

describe("world-site push relay & Live Activities", () => {
  test("POST /push/register binds push_secret and prevents unauthorized takeover", async () => {
    const env = await makeEnv();

    // First bind succeeds
    const res1 = await worker.fetch(
      new Request("https://world.abhia.dev/push/register", {
        method: "POST",
        headers: { "content-type": "application/json", "cf-connecting-ip": "1.2.3.4" },
        body: JSON.stringify({ token: VALID_TOKEN, push_secret: SECRET_1 }),
      }),
      env,
      mockCtx,
    );
    expect(res1.status).toBe(200);
    expect(await res1.json()).toEqual({ ok: true, bound: true });

    // Re-bind without current secret is rejected with 401
    const res2 = await worker.fetch(
      new Request("https://world.abhia.dev/push/register", {
        method: "POST",
        headers: { "content-type": "application/json", "cf-connecting-ip": "1.2.3.4" },
        body: JSON.stringify({ token: VALID_TOKEN, push_secret: SECRET_2 }),
      }),
      env,
      mockCtx,
    );
    expect(res2.status).toBe(401);
    expect((await res2.json()).error).toBe("secret_already_bound");

    // Re-bind WITH current secret in x-world-push-secret rotates cleanly
    const res3 = await worker.fetch(
      new Request("https://world.abhia.dev/push/register", {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "cf-connecting-ip": "1.2.3.4",
          "x-world-push-secret": SECRET_1,
        },
        body: JSON.stringify({ token: VALID_TOKEN, push_secret: SECRET_2 }),
      }),
      env,
      mockCtx,
    );
    expect(res3.status).toBe(200);
  });

  test("POST /push rejects missing/wrong push_secret once token is bound", async () => {
    const env = await makeEnv();

    await worker.fetch(
      new Request("https://world.abhia.dev/push/register", {
        method: "POST",
        headers: { "content-type": "application/json", "cf-connecting-ip": "1.2.3.5" },
        body: JSON.stringify({ token: VALID_TOKEN, push_secret: SECRET_1 }),
      }),
      env,
      mockCtx,
    );

    // Missing secret -> 401
    const badRes = await worker.fetch(
      new Request("https://world.abhia.dev/push", {
        method: "POST",
        headers: { "content-type": "application/json", "cf-connecting-ip": "1.2.3.5" },
        body: JSON.stringify({ token: VALID_TOKEN, title: "Hi", body: "World" }),
      }),
      env,
      mockCtx,
    );
    expect(badRes.status).toBe(401);
    expect(capturedFetches.length).toBe(0);

    // Valid secret -> 200 and APNs alert call
    const okRes = await worker.fetch(
      new Request("https://world.abhia.dev/push", {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "cf-connecting-ip": "1.2.3.5",
          "x-world-push-secret": SECRET_1,
        },
        body: JSON.stringify({ token: VALID_TOKEN, title: "Hi", body: "World", sandbox: true }),
      }),
      env,
      mockCtx,
    );
    expect(okRes.status).toBe(200);
    expect(capturedFetches.length).toBe(1);
    expect(capturedFetches[0].url).toBe(`https://api.sandbox.push.apple.com/3/device/${VALID_TOKEN}`);
    expect(capturedFetches[0].headers["apns-push-type"]).toBe("alert");
    expect(capturedFetches[0].headers["apns-topic"]).toBe("dev.abhia.world");
  });

  test("POST /push liveactivity push-to-start formats APNs headers and aps payload correctly", async () => {
    const env = await makeEnv();

    const res = await worker.fetch(
      new Request("https://world.abhia.dev/push", {
        method: "POST",
        headers: { "content-type": "application/json", "cf-connecting-ip": "1.2.3.6" },
        body: JSON.stringify({
          push_type: "liveactivity",
          token: VALID_TOKEN_2,
          sandbox: false,
          event: "start",
          attributes_type: "WorldActivityAttributes",
          attributes: { activity_id: "act-42", title: "Deploy v0.5.0" },
          content_state: {
            status: "Waiting for approval",
            progress: 0.65,
            needs_human: true,
            approval_id: "appr-9",
          },
          title: "Deploy v0.5.0",
          body: "Needs your approval",
        }),
      }),
      env,
      mockCtx,
    );

    expect(res.status).toBe(200);
    expect(capturedFetches.length).toBe(1);
    const req = capturedFetches[0];
    expect(req.url).toBe(`https://api.push.apple.com/3/device/${VALID_TOKEN_2}`);
    expect(req.headers["apns-push-type"]).toBe("liveactivity");
    expect(req.headers["apns-topic"]).toBe("dev.abhia.world.push-type.liveactivity");
    const aps = req.body.aps as Record<string, unknown>;
    expect(aps.event).toBe("start");
    expect(aps["attributes-type"]).toBe("WorldActivityAttributes");
    expect(aps.attributes).toEqual({ activity_id: "act-42", title: "Deploy v0.5.0" });
    expect(aps["content-state"]).toEqual({
      status: "Waiting for approval",
      progress: 0.65,
      needs_human: true,
      approval_id: "appr-9",
    });
    expect(aps.alert).toEqual({ title: "Deploy v0.5.0", body: "Needs your approval" });
    expect(typeof aps.timestamp).toBe("number");
  });

  test("POST /push returns 410 prune:true on APNs BadDeviceToken", async () => {
    const env = await makeEnv();
    mockApnsStatus = 400;
    mockApnsBody = { reason: "BadDeviceToken" };

    const res = await worker.fetch(
      new Request("https://world.abhia.dev/push", {
        method: "POST",
        headers: { "content-type": "application/json", "cf-connecting-ip": "1.2.3.7" },
        body: JSON.stringify({ token: VALID_TOKEN_2, title: "Ping", body: "Test" }),
      }),
      env,
      mockCtx,
    );
    expect(res.status).toBe(410);
    expect(await res.json()).toEqual({ ok: false, error: "BadDeviceToken", prune: true });
  });

  test("POST /push liveactivity end sets short dismissal-date (ts + 5)", async () => {
    const env = await makeEnv();
    const res = await worker.fetch(
      new Request("https://world.abhia.dev/push", {
        method: "POST",
        headers: { "content-type": "application/json", "cf-connecting-ip": "1.2.3.8" },
        body: JSON.stringify({
          push_type: "liveactivity",
          token: VALID_TOKEN_2,
          sandbox: false,
          event: "end",
          content_state: { status: "Done", progress: 1.0, needs_human: false },
        }),
      }),
      env,
      mockCtx,
    );
    expect(res.status).toBe(200);
    const aps = capturedFetches[0].body.aps as Record<string, number>;
    expect(aps.event).toBe("end");
    expect(aps["dismissal-date"]).toBe(aps.timestamp + 5);
  });
});
