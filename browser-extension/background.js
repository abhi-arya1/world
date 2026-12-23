// World Browser Extension (v0.3.1) — Always-On API Capture, Authenticated Fetch Bridge & Page Mods
// Talks directly to the local World daemon on 127.0.0.1:47832 (zero tokens required on loopback).

const DEFAULT_CONFIG = {
  bridgeUrl: "http://127.0.0.1:47832",
  relayUrl: "",
  dashboardUrl: "http://127.0.0.1:47832/",
  bridgeToken: "",
};

let runtimeConfig = { ...DEFAULT_CONFIG };
let cachedVersion = 0;
let cachedMods = [];
let disabledModIds = new Set();
let lastDiagnostics = {
  userScriptsAvailable: false,
  lastSyncAt: null,
  lastError: null,
  relayConnected: false,
  relayIdentity: null,
  lastApplied: [],
};

async function loadConfig() {
  try {
    const resp = await fetch(chrome.runtime.getURL("config.json"));
    if (resp.ok) {
      const cfg = await resp.json();
      runtimeConfig = { ...DEFAULT_CONFIG, ...cfg };
    }
  } catch (_) {}
  try {
    const stored = await chrome.storage.local.get(["worldToken", "disabledMods", "relayUrl"]);
    if (!runtimeConfig.bridgeToken && stored.worldToken) {
      runtimeConfig.bridgeToken = stored.worldToken;
    }
    if (stored.relayUrl) {
      runtimeConfig.relayUrl = stored.relayUrl;
    }
    if (Array.isArray(stored.disabledMods)) {
      disabledModIds = new Set(stored.disabledMods);
    }
  } catch (_) {}
  return runtimeConfig;
}

async function bridgeFetch(path, opts = {}) {
  if (!runtimeConfig.bridgeToken) await loadConfig();
  const headers = {
    "content-type": "application/json",
    ...(runtimeConfig.bridgeToken ? { "x-world-token": runtimeConfig.bridgeToken } : {}),
    ...(opts.headers || {}),
  };
  const r = await fetch(runtimeConfig.bridgeUrl + path, { ...opts, headers });
  if (!r.ok) throw new Error("daemon HTTP " + r.status);
  return r.json();
}

async function relayFetch(path, opts = {}) {
  if (!runtimeConfig.relayUrl) await loadConfig();
  const headers = {
    "content-type": "application/json",
    ...(opts.headers || {}),
  };
  const r = await fetch(runtimeConfig.relayUrl + path, { ...opts, headers });
  if (!r.ok) throw new Error("relay HTTP " + r.status);
  return r.json();
}

async function checkRelayHealth() {
  try {
    const h = await bridgeFetch("/me");
    lastDiagnostics.relayConnected = Boolean(h?.ok);
    lastDiagnostics.relayIdentity = h?.caller || null;
  } catch (_) {
    try {
      const h = await relayFetch("/me");
      lastDiagnostics.relayConnected = Boolean(h?.ok);
      lastDiagnostics.relayIdentity = h?.caller || null;
    } catch (_) {
      lastDiagnostics.relayConnected = false;
    }
  }
}

// ── Browser API Capture (always-on passive XHR/fetch recorder, auto-flushed to World) ──
const passiveCaptures = new Map(); // pageHost -> { host, title, page_url, dirty, map: Map<key, endpoint> }
const tabMeta = new Map(); // tabId -> { host, title, url }
let capturePaused = false;
let flushTimer = null;

function isStaticAsset(url) {
  return /\.(png|jpe?g|gif|webp|svg|ico|woff2?|ttf|eot|css|js|map)(\?|$)/i.test(url);
}

function isIgnoredHost(host) {
  if (!host) return true;
  if (host === "127.0.0.1" || host === "localhost" || host.endsWith(".local")) return true;
  if (host.startsWith("world-") && host.endsWith(".ts.net")) return true;
  return false;
}

function isTelemetryHost(host) {
  return /(google-analytics|googletagmanager|doubleclick|sentry\.io|segment\.io|segment\.com|mixpanel|amplitude|datadoghq|fullstory|hotjar|posthog|intercom|facebook\.net|connect\.facebook|analytics\.|telemetry\.)/i.test(host);
}

function updateTabMeta(tab) {
  if (!tab?.id || !tab?.url) return;
  try {
    const u = new URL(tab.url);
    if (u.protocol !== "http:" && u.protocol !== "https:") return;
    tabMeta.set(tab.id, { host: u.hostname, title: tab.title || u.hostname, url: tab.url });
  } catch {}
}

chrome.tabs.query({}, (tabs) => {
  for (const t of tabs || []) updateTabMeta(t);
});
chrome.tabs.onRemoved.addListener((tabId) => {
  tabMeta.delete(tabId);
  flushCaptures();
});

async function flushCaptures(onlyHost = null) {
  if (passiveCaptures.size === 0) return;
  for (const [host, bucket] of passiveCaptures.entries()) {
    if (onlyHost && host !== onlyHost) continue;
    if (!bucket.dirty || bucket.map.size === 0) continue;
    const endpoints = Array.from(bucket.map.values());
    bucket.dirty = false;
    bucket.map.clear();
    try {
      await bridgeFetch("/captures", {
        method: "POST",
        body: JSON.stringify({
          host: bucket.host,
          title: bucket.title,
          page_url: bucket.page_url,
          merge: true,
          endpoints,
        }),
      });
    } catch (_) {
      // Re-queue if local daemon is temporarily restarting
      for (const ep of endpoints) {
        bucket.map.set(ep.method + " " + ep.host + ep.path, ep);
      }
      bucket.dirty = true;
    }
  }
}

function scheduleFlush() {
  if (flushTimer) return;
  flushTimer = setTimeout(() => {
    flushTimer = null;
    flushCaptures();
  }, 5000);
}

// Track request bodies (for GraphQL operationName + top-level JSON keys, redacted)
const pendingReqMeta = new Map(); // requestId -> { op, req_keys, req_sample, ts }

function redactObj(val, depth = 0) {
  if (depth > 3 || val === null || val === undefined) return val;
  if (typeof val === "string") return val.length > 140 ? val.slice(0, 140) + "…" : val;
  if (Array.isArray(val)) return val.slice(0, 4).map((x) => redactObj(x, depth + 1));
  if (typeof val === "object") {
    const out = {};
    for (const [k, v] of Object.entries(val).slice(0, 16)) {
      if (/(password|secret|token|cookie|authorization|apikey|api_key|csrf|credit|ssn)/i.test(k)) {
        out[k] = "[redacted]";
      } else {
        out[k] = redactObj(v, depth + 1);
      }
    }
    return out;
  }
  return val;
}

if (chrome.webRequest && chrome.webRequest.onBeforeRequest) {
  chrome.webRequest.onBeforeRequest.addListener(
    (details) => {
      if (capturePaused || details.tabId < 0) return;
      if (details.type !== "xmlhttprequest" && details.type !== "fetch") return;
      if (!details.requestBody) return;
      let op = null;
      let req_keys = [];
      let req_sample = null;
      try {
        if (details.requestBody.raw && details.requestBody.raw.length > 0) {
          const bytes = details.requestBody.raw[0].bytes;
          if (bytes && bytes.byteLength > 0 && bytes.byteLength < 256 * 1024) {
            const text = new TextDecoder("utf-8").decode(bytes);
            if (text.trim().startsWith("{") || text.trim().startsWith("[")) {
              const parsed = JSON.parse(text);
              const obj = Array.isArray(parsed) ? parsed[0] : parsed;
              if (obj && typeof obj === "object") {
                if (typeof obj.operationName === "string" && obj.operationName.trim()) {
                  op = obj.operationName.trim().slice(0, 80);
                } else if (typeof obj.query === "string") {
                  const m = obj.query.match(/\b(?:query|mutation|subscription)\s+([A-Za-z0-9_]+)/);
                  if (m) op = m[1].slice(0, 80);
                }
                req_keys = Object.keys(obj).slice(0, 20);
                if (obj.variables && typeof obj.variables === "object") {
                  for (const vk of Object.keys(obj.variables).slice(0, 12)) {
                    req_keys.push("variables." + vk);
                  }
                }
                const sampleObj = { ...obj };
                if (typeof sampleObj.query === "string" && sampleObj.query.length > 260) {
                  sampleObj.query = sampleObj.query.slice(0, 260) + "…";
                }
                req_sample = JSON.stringify(redactObj(sampleObj)).slice(0, 800);
              }
            }
          }
        } else if (details.requestBody.formData) {
          req_keys = Object.keys(details.requestBody.formData).slice(0, 20);
        }
      } catch (_) {}
      if (op || req_keys.length > 0 || req_sample) {
        pendingReqMeta.set(details.requestId, { op, req_keys, req_sample, ts: Date.now() });
        if (pendingReqMeta.size > 400) {
          const cutoff = Date.now() - 30000;
          for (const [rid, m] of pendingReqMeta.entries()) {
            if (m.ts < cutoff) pendingReqMeta.delete(rid);
          }
        }
      }
    },
    { urls: ["<all_urls>"] },
    ["requestBody"]
  );
}

if (chrome.webRequest && chrome.webRequest.onCompleted) {
  chrome.webRequest.onCompleted.addListener(
    (details) => {
      const reqMeta = pendingReqMeta.get(details.requestId) || null;
      pendingReqMeta.delete(details.requestId);

      if (capturePaused || details.tabId < 0) return;
      if (details.type !== "xmlhttprequest" && details.type !== "fetch") return;
      if (isStaticAsset(details.url)) return;
      let u;
      try { u = new URL(details.url); } catch { return; }
      if (isIgnoredHost(u.hostname) || isTelemetryHost(u.hostname)) return;

      const meta = tabMeta.get(details.tabId);
      let pageHost = meta?.host || "";
      if (!pageHost && details.initiator) {
        try { pageHost = new URL(details.initiator).hostname; } catch {}
      }
      if (!pageHost) pageHost = u.hostname;
      if (isIgnoredHost(pageHost)) return;

      let bucket = passiveCaptures.get(pageHost);
      if (!bucket) {
        bucket = {
          host: pageHost,
          title: meta?.title || pageHost,
          page_url: meta?.url || ("https://" + pageHost + "/"),
          dirty: false,
          map: new Map(),
        };
        passiveCaptures.set(pageHost, bucket);
      } else if (meta) {
        bucket.title = meta.title || bucket.title;
        bucket.page_url = meta.url || bucket.page_url;
      }

      const method = (details.method || "GET").toUpperCase();
      const queryOp = u.searchParams.get("op") || u.searchParams.get("operationName") || u.searchParams.get("action") || null;
      const op = reqMeta?.op || (queryOp ? queryOp.slice(0, 80) : null);
      const key = method + " " + u.host + u.pathname + (op ? "::" + op : "");
      const ctHeader = (details.responseHeaders || []).find((h) => h.name.toLowerCase() === "content-type");
      const existing = bucket.map.get(key);
      if (existing) {
        existing.count += 1;
        existing.status = details.statusCode || existing.status;
        existing.last_seen_ms = Date.now();
        if (reqMeta?.req_sample) existing.req_sample = reqMeta.req_sample;
        if (reqMeta?.req_keys?.length) {
          existing.req_keys = Array.from(new Set([...(existing.req_keys || []), ...reqMeta.req_keys])).slice(0, 32);
        }
      } else {
        bucket.map.set(key, {
          method,
          host: u.host,
          path: u.pathname,
          op,
          url: details.url.slice(0, 320),
          status: details.statusCode || 0,
          content_type: ctHeader ? ctHeader.value.split(";")[0].trim() : null,
          req_keys: reqMeta?.req_keys || [],
          req_sample: reqMeta?.req_sample || null,
          res_sample: null,
          count: 1,
          last_seen_ms: Date.now(),
        });
      }
      bucket.dirty = true;
      scheduleFlush();
    },
    { urls: ["<all_urls>"] },
    ["responseHeaders"]
  );
}

// ── Authenticated Browser-Context Fetch Worker (daemon -> Chrome tab MAIN world) ──
let jobLoopRunning = false;

async function runBrowserFetchJob(job) {
  try {
    const targetUrl = new URL(job.url);
    const desiredHost = (job.host_match || targetUrl.hostname).toLowerCase();
    const tabs = await chrome.tabs.query({});
    const matchTab =
      tabs.find((t) => t.url && t.url.toLowerCase().includes(desiredHost)) ||
      tabs.find((t) => t.active && t.url && (t.url.startsWith("https://") || t.url.startsWith("http://")));
    if (!matchTab || !matchTab.id) {
      return { ok: false, error: "No open Chrome tab matching host: " + desiredHost };
    }
    const results = await chrome.scripting.executeScript({
      target: { tabId: matchTab.id },
      world: "MAIN",
      args: [job],
      func: async (j) => {
        try {
          const opts = {
            method: j.method || "GET",
            credentials: "include",
            headers: j.headers || {},
          };
          if (j.body !== undefined && j.body !== null && opts.method !== "GET" && opts.method !== "HEAD") {
            opts.body = j.body;
            if (!opts.headers["content-type"] && !opts.headers["Content-Type"]) {
              opts.headers["content-type"] = "application/json";
            }
          }
          const resp = await fetch(j.url, opts);
          const ct = resp.headers.get("content-type") || "";
          const raw = await resp.text();
          const truncated = raw.length > 180000;
          const text = truncated ? raw.slice(0, 180000) : raw;
          let json = null;
          if (ct.includes("json") && !truncated) {
            try { json = JSON.parse(text); } catch (_) {}
          }
          return {
            ok: resp.ok,
            status: resp.status,
            content_type: ct,
            truncated,
            json,
            body: json ? undefined : text,
          };
        } catch (err) {
          return { ok: false, error: String(err) };
        }
      },
    });
    const out = results?.[0]?.result || { ok: false, error: "empty script result" };
    return { ...out, tab_url: matchTab.url };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

async function startBrowserFetchLoop() {
  if (jobLoopRunning) return;
  jobLoopRunning = true;
  let backoffMs = 2500;
  while (jobLoopRunning) {
    try {
      const resp = await bridgeFetch("/browser/jobs/next");
      backoffMs = 2500;
      if (resp && resp.job && resp.job.id) {
        const result = await runBrowserFetchJob(resp.job);
        await bridgeFetch("/browser/jobs/" + encodeURIComponent(resp.job.id) + "/reply", {
          method: "POST",
          body: JSON.stringify(result),
        }).catch(() => {});
      }
    } catch (_) {
      const waitMs = backoffMs;
      backoffMs = Math.min(backoffMs * 2, 30000);
      await new Promise((r) => setTimeout(r, waitMs));
    }
  }
}

function emitDiag(kind, data) {
  bridgeFetch("/bridge/emit", {
    method: "POST",
    body: JSON.stringify({ kind, source: "browser-ext", data }),
  }).catch(() => {});
}

const GLOB_REGEX_CACHE = new Map();
const GLOB_REGEX_CACHE_MAX = 256;

function globMatch(pattern, text) {
  const key = String(pattern || "").toLowerCase();
  let re = GLOB_REGEX_CACHE.get(key);
  if (!re) {
    const escaped = key
      .replace(/[.+^$()|[\]\\]/g, "\\$&")
      .replace(/\*/g, ".*")
      .replace(/\?/g, ".");
    re = new RegExp("^" + escaped + "$");
    if (GLOB_REGEX_CACHE.size >= GLOB_REGEX_CACHE_MAX) {
      const oldest = GLOB_REGEX_CACHE.keys().next().value;
      if (oldest !== undefined) GLOB_REGEX_CACHE.delete(oldest);
    }
    GLOB_REGEX_CACHE.set(key, re);
  }
  return re.test((text || "").toLowerCase());
}

function matchingModsForUrl(url, includeDisabled = false) {
  if (!url || (!url.startsWith("http://") && !url.startsWith("https://"))) return [];
  return cachedMods.filter((m) => {
    if (!includeDisabled && disabledModIds.has(m.id)) return false;
    return !m.urls || m.urls.length === 0 || m.urls.some((p) => globMatch(p, url));
  });
}

async function checkUserScriptsAvailable() {
  try {
    if (!chrome.userScripts) {
      lastDiagnostics.userScriptsAvailable = false;
      return false;
    }
    if (chrome.userScripts.getScripts) await chrome.userScripts.getScripts();
    if (chrome.userScripts.configureWorld) await chrome.userScripts.configureWorld({ messaging: true });
    lastDiagnostics.userScriptsAvailable = true;
    return true;
  } catch (_) {
    lastDiagnostics.userScriptsAvailable = false;
    return false;
  }
}

async function ensureContentScript(tabId) {
  try {
    const pong = await chrome.tabs.sendMessage(tabId, { type: "WORLD_PING" });
    if (pong?.ok) return true;
  } catch (_) {}
  try {
    await chrome.scripting.executeScript({ target: { tabId }, files: ["content.js"] });
    return true;
  } catch (e) {
    lastDiagnostics.lastError = "content inject failed: " + String(e);
    return false;
  }
}

async function applyModsToTab(tabId, url) {
  const mods = matchingModsForUrl(url, false);
  if (mods.length === 0) return;

  const diagEntry = { tabId, url, mods: [], mode: [], errors: [] };

  for (const mod of mods) {
    if (mod.css) {
      try {
        await chrome.scripting.insertCSS({ target: { tabId }, css: mod.css, origin: "USER" });
      } catch (e) {
        diagEntry.errors.push("insertCSS(" + mod.id + "): " + String(e));
      }
    }
  }

  const csReady = await ensureContentScript(tabId);
  if (csReady) {
    try {
      await chrome.tabs.sendMessage(tabId, {
        type: "WORLD_APPLY_MODS",
        version: cachedVersion,
        mods: mods.map((m) => ({ id: m.id, name: m.name, css: m.css || "" })),
      });
    } catch (e) {
      diagEntry.errors.push("sendMessage: " + String(e));
    }
  }

  const canUserScripts = await checkUserScriptsAvailable();
  // Generate a per-tab random nonce and share it with the isolated content script
  // so only World-injected userScripts can bridge events back to the extension.
  let modNonce = "";
  if (mods.some((m) => Boolean(m.js))) {
    const bytes = new Uint8Array(16);
    crypto.getRandomValues(bytes);
    modNonce = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    if (csReady) {
      try {
        await chrome.tabs.sendMessage(tabId, { type: "WORLD_SET_MOD_NONCE", nonce: modNonce });
      } catch (_) {}
    }
  }
  for (const mod of mods) {
    diagEntry.mods.push(mod.id);
    if (!mod.js) continue;
    let injected = false;
    if (canUserScripts && chrome.userScripts && typeof chrome.userScripts.execute === "function") {
      try {
        const noncePreamble = modNonce
          ? "const __WORLD_MOD_NONCE__ = " + JSON.stringify(modNonce) + ";\n"
          : "";
        await chrome.userScripts.execute({
          target: { tabId },
          world: "USER_SCRIPT",
          js: [{ code: noncePreamble + mod.js }],
        });
        injected = true;
        diagEntry.mode.push(mod.id + ":userScripts");
      } catch (e) {
        diagEntry.errors.push("userScripts(" + mod.id + "): " + String(e));
      }
    }
    if (!injected && csReady) {
      try {
        const res = await chrome.tabs.sendMessage(tabId, {
          type: "WORLD_RUN_MOD_FALLBACK",
          modId: mod.id,
          name: mod.name,
          js: mod.js,
        });
        diagEntry.mode.push(mod.id + ":widget(" + (res?.mounted ? "ok" : "noop") + ")");
      } catch (e) {
        diagEntry.errors.push("fallback(" + mod.id + "): " + String(e));
      }
    }
  }

  lastDiagnostics.lastApplied = [diagEntry, ...lastDiagnostics.lastApplied.slice(0, 7)];
  emitDiag("browser_mod_applied", diagEntry);
}

async function syncMods(forceReapply = false) {
  await loadConfig();
  try {
    const data = await bridgeFetch("/bridge/mods/browser");
    const changed = data.version !== cachedVersion || data.mods.length !== cachedMods.length;
    cachedVersion = data.version || 0;
    cachedMods = data.mods || [];
    lastDiagnostics.lastSyncAt = Date.now();
    lastDiagnostics.lastError = null;
    await Promise.all([checkUserScriptsAvailable(), checkRelayHealth()]);
    if (changed || forceReapply) {
      const tabs = await chrome.tabs.query({});
      for (const t of tabs) {
        if (t.id && t.url) await applyModsToTab(t.id, t.url);
      }
    }
    return { ok: true, count: cachedMods.length, version: cachedVersion };
  } catch (err) {
    lastDiagnostics.lastError = String(err);
    await checkRelayHealth();
    return { ok: false, error: String(err) };
  }
}

chrome.tabs.onUpdated.addListener((tabId, info, tab) => {
  if (tab?.url) updateTabMeta(tab);
  if (info.status === "complete" && tab.url) applyModsToTab(tabId, tab.url);
});
chrome.runtime.onInstalled.addListener(() => syncMods(true));
chrome.runtime.onStartup.addListener(() => syncMods(true));

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  (async () => {
    await loadConfig();
    if (msg.type === "WORLD_SYNC") {
      sendResponse(await syncMods(true));
      return;
    }
    if (msg.type === "WORLD_TOGGLE_MOD") {
      const id = msg.modId;
      if (disabledModIds.has(id)) disabledModIds.delete(id);
      else disabledModIds.add(id);
      await chrome.storage.local.set({ disabledMods: Array.from(disabledModIds) });
      const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
      if (tabs[0]?.id) {
        if (disabledModIds.has(id)) {
          chrome.tabs.reload(tabs[0].id);
        } else if (tabs[0].url) {
          await applyModsToTab(tabs[0].id, tabs[0].url);
        }
      }
      sendResponse({ ok: true, disabled: disabledModIds.has(id) });
      return;
    }
    if (msg.type === "WORLD_ASK_PI") {
      const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
      const active = tabs[0] || {};
      const ctx = Object.assign(
        {
          kind: msg.kind || "browser_intent",
          tab_title: active.title || "",
          tab_url: active.url || "",
          tab_id: active.id || 0,
        },
        msg.context || {}
      );
      let ok = false;
      try {
        const res = await bridgeFetch("/ask", {
          method: "POST",
          body: JSON.stringify({ app: "browser", prompt: msg.prompt, context: ctx }),
        });
        ok = Boolean(res?.ok);
      } catch (_) {
        try {
          const res = await relayFetch("/ask", {
            method: "POST",
            body: JSON.stringify({ app: "browser", prompt: msg.prompt, context: ctx }),
          });
          ok = Boolean(res?.ok);
        } catch (_) {}
      }
      sendResponse({ ok, tabUrl: active.url });
      return;
    }
    if (msg.type === "WORLD_CAPTURE_TOGGLE") {
      capturePaused = !capturePaused;
      if (capturePaused) await flushCaptures();
      sendResponse({ ok: true, recording: !capturePaused, paused: capturePaused });
      return;
    }
    if (msg.type === "WORLD_PIN_TAB") {
      const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
      const active = tabs[0] || {};
      emitDiag("browser_pin_to_space", {
        title: active.title || active.url || "Browser Page",
        url: active.url || "",
      });
      sendResponse({ ok: true });
      return;
    }
    if (msg.type === "WORLD_TAB_READY" && sender.tab?.id && sender.tab?.url) {
      if (cachedMods.length === 0) await syncMods(false);
      await applyModsToTab(sender.tab.id, sender.tab.url);
      sendResponse({ ok: true });
      return;
    }
    if (msg.type === "WORLD_PAGE_BRIDGE") {
      if (msg.op === "emit") {
        const kind = typeof msg.kind === "string" && msg.kind.trim() ? msg.kind.trim() : "browser_action";
        if (kind === "pi_agent_request") {
          sendResponse({ ok: false, error: "pi_agent_request over page bridge is disabled" });
          return;
        }
        const evData = { ...(msg.data || {}), tab_url: sender.tab?.url };
        await bridgeFetch("/bridge/emit", {
          method: "POST",
          body: JSON.stringify({ kind, source: "browser-ext", data: evData }),
        });
      } else if (msg.op === "clipboard") {
        await bridgeFetch("/bridge/clipboard", {
          method: "POST",
          body: JSON.stringify({ text: String(msg.text || "") }),
        });
      }
      sendResponse({ ok: true });
      return;
    }
    if (msg.type === "WORLD_GET_STATE") {
      await Promise.all([checkUserScriptsAvailable(), checkRelayHealth()]);
      const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
      const activeTab = tabs[0] || null;
      const matching = activeTab?.url ? matchingModsForUrl(activeTab.url, true).map((m) => m.id) : [];
      let activeHost = "";
      try { if (activeTab?.url) activeHost = new URL(activeTab.url).hostname; } catch {}
      const pendingCount = activeHost && passiveCaptures.has(activeHost) ? passiveCaptures.get(activeHost).map.size : 0;
      sendResponse({
        version: cachedVersion,
        mods: cachedMods.map((m) => ({
          id: m.id,
          name: m.name,
          urls: m.urls || [],
          enabled: !disabledModIds.has(m.id),
          matchesTab: matching.includes(m.id),
        })),
        activeTab: activeTab ? { title: activeTab.title || "", url: activeTab.url || "" } : null,
        capture: { recording: !capturePaused, paused: capturePaused, count: pendingCount, auto: true },
        tailnetNode: runtimeConfig.tailnetNode,
        diagnostics: lastDiagnostics,
      });
      return;
    }
  })().catch((e) => sendResponse({ ok: false, error: String(e) }));
  return true;
});

chrome.alarms.create("world-mod-sync", { periodInMinutes: 1 });
chrome.alarms.onAlarm.addListener((a) => {
  if (a.name === "world-mod-sync") {
    syncMods(false);
    flushCaptures();
    startBrowserFetchLoop();
  }
});
syncMods(true);
startBrowserFetchLoop();
