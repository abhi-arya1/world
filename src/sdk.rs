//! World App SDK: `/sdk/world.css` (Apple HIG / anti-slop design system)
//! and `/sdk/world.js` (`window.world` reactive state, ask, activity, and OS bridge).
//!
//! Every app in `apps/<id>/index.html` gets these injected automatically by the daemon,
//! so any agent writing 30 lines of plain HTML gets a native-grade, light/dark adaptive app
//! with real-time shared state and zero boilerplate.

pub const WORLD_CSS: &str = r#"/* World Design System — Apple HIG / Anti-Slop Tokens (adaptive light + dark) */
:root {
  color-scheme: light dark;
  --w-bg: #ffffff;
  --w-bg-elevated: #f5f5f7;
  --w-bg-hover: rgba(0, 0, 0, 0.045);
  --w-bg-active: rgba(0, 0, 0, 0.08);
  --w-fg: #1d1d1f;
  --w-fg-2: #6e6e73;
  --w-fg-3: #86868b;
  --w-border: rgba(0, 0, 0, 0.09);
  --w-border-strong: rgba(0, 0, 0, 0.16);
  --w-accent: #007aff;
  --w-accent-fg: #ffffff;
  --w-accent-soft: rgba(0, 122, 255, 0.12);
  --w-ok: #34c759;
  --w-warn: #ff9500;
  --w-err: #ff3b30;
  --w-radius-sm: 6px;
  --w-radius: 10px;
  --w-radius-lg: 14px;
  --w-shadow: 0 1px 2px rgba(0, 0, 0, 0.05);
  --w-font: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Inter", system-ui, sans-serif;
  --w-mono: "SF Mono", ui-monospace, Menlo, Consolas, monospace;
}

@media (prefers-color-scheme: dark) {
  :root {
    --w-bg: #161618;
    --w-bg-elevated: #1f1f22;
    --w-bg-hover: rgba(255, 255, 255, 0.055);
    --w-bg-active: rgba(255, 255, 255, 0.1);
    --w-fg: #f5f5f7;
    --w-fg-2: #a1a1a6;
    --w-fg-3: #6e6e73;
    --w-border: rgba(255, 255, 255, 0.09);
    --w-border-strong: rgba(255, 255, 255, 0.16);
    --w-accent: #0a84ff;
    --w-accent-soft: rgba(10, 132, 255, 0.18);
    --w-ok: #30d158;
    --w-warn: #ff9f0a;
    --w-err: #ff453a;
    --w-shadow: 0 1px 2px rgba(0, 0, 0, 0.35);
  }
}

*, *::before, *::after { box-sizing: border-box; }
html, body {
  margin: 0;
  padding: 0;
  height: 100%;
  background: var(--w-bg);
  color: var(--w-fg);
  font-family: var(--w-font);
  font-size: 13.5px;
  line-height: 1.48;
  -webkit-font-smoothing: antialiased;
  text-rendering: optimizeLegibility;
}

.w-page {
  max-width: 920px;
  margin: 0 auto;
  padding: 28px 32px 48px;
}
.w-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 22px;
}
.w-title {
  margin: 0;
  font-size: 21px;
  font-weight: 600;
  letter-spacing: -0.02em;
  line-height: 1.25;
}
.w-subtitle {
  margin: 4px 0 0;
  font-size: 13px;
  color: var(--w-fg-2);
}
.w-label {
  font-size: 11px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--w-fg-3);
  margin-bottom: 8px;
}

.w-stack { display: flex; flex-direction: column; gap: 14px; }
.w-row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.w-spacer { flex: 1; }
.w-grid { display: grid; gap: 12px; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); }

.w-card {
  background: var(--w-bg-elevated);
  border: 1px solid var(--w-border);
  border-radius: var(--w-radius);
  padding: 16px 18px;
}

.w-btn {
  appearance: none;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  height: 30px;
  padding: 0 12px;
  border-radius: var(--w-radius-sm);
  border: 1px solid var(--w-border-strong);
  background: var(--w-bg-elevated);
  color: var(--w-fg);
  font: inherit;
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  transition: background 120ms ease, border-color 120ms ease;
}
.w-btn:hover { background: var(--w-bg-hover); }
.w-btn:active { background: var(--w-bg-active); }
.w-btn-primary {
  background: var(--w-accent);
  border-color: transparent;
  color: var(--w-accent-fg);
}
.w-btn-primary:hover { filter: brightness(1.06); background: var(--w-accent); }
.w-btn-ghost {
  background: transparent;
  border-color: transparent;
  color: var(--w-fg-2);
}
.w-btn-ghost:hover { background: var(--w-bg-hover); color: var(--w-fg); }

.w-input, .w-textarea, .w-select {
  width: 100%;
  background: var(--w-bg);
  color: var(--w-fg);
  border: 1px solid var(--w-border-strong);
  border-radius: var(--w-radius-sm);
  padding: 7px 10px;
  font: inherit;
  font-size: 13px;
  outline: none;
}
.w-input:focus, .w-textarea:focus, .w-select:focus {
  border-color: var(--w-accent);
  box-shadow: 0 0 0 3px var(--w-accent-soft);
}
.w-textarea { min-height: 78px; resize: vertical; }

.w-list {
  display: flex;
  flex-direction: column;
  border: 1px solid var(--w-border);
  border-radius: var(--w-radius);
  overflow: hidden;
  background: var(--w-bg-elevated);
}
.w-list-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 11px 14px;
  border-bottom: 1px solid var(--w-border);
}
.w-list-item:last-child { border-bottom: none; }
.w-list-item.is-clickable { cursor: pointer; }
.w-list-item.is-clickable:hover { background: var(--w-bg-hover); }

.w-badge {
  display: inline-flex;
  align-items: center;
  height: 20px;
  padding: 0 7px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 500;
  background: var(--w-bg-hover);
  color: var(--w-fg-2);
}
.w-badge-ok { background: rgba(52, 199, 89, 0.14); color: var(--w-ok); }
.w-badge-warn { background: rgba(255, 149, 0, 0.15); color: var(--w-warn); }
.w-badge-err { background: rgba(255, 59, 48, 0.15); color: var(--w-err); }

.w-code, pre.w-code {
  font-family: var(--w-mono);
  font-size: 12px;
  line-height: 1.5;
  background: var(--w-bg);
  border: 1px solid var(--w-border);
  border-radius: var(--w-radius-sm);
  padding: 10px 12px;
  overflow: auto;
  margin: 0;
}
code {
  font-family: var(--w-mono);
  font-size: 0.92em;
  background: var(--w-bg-hover);
  padding: 1px 5px;
  border-radius: 4px;
}

.w-divider { height: 1px; background: var(--w-border); border: 0; margin: 16px 0; }
.w-muted { color: var(--w-fg-2); }
"#;

pub const WORLD_JS: &str = r#"/* World App SDK — window.world (works identically on Linux, macOS WKWebView, and Tailscale HTTPS) */
(function () {
  if (window.world && window.world.__v === 2) return;

  const appId = window.__WORLD_APP_ID__ || '';
  const listeners = new Set();
  const eventListeners = new Set();
  let lastState = null;

  function apiHeaders() {
    const h = { 'Content-Type': 'application/json' };
    try {
      const tok = window.__WORLD_TOKEN__ || (window.parent && window.parent.__WORLD_TOKEN__);
      if (tok) h['X-World-Token'] = tok;
    } catch (_) {}
    return h;
  }

  async function api(path, opts) {
    const o = Object.assign({ headers: apiHeaders() }, opts || {});
    if (o.body && typeof o.body !== 'string') o.body = JSON.stringify(o.body);
    const res = await fetch(path, o);
    if (!res.ok) {
      const text = await res.text().catch(() => res.statusText);
      throw new Error(text || ('HTTP ' + res.status));
    }
    const ct = res.headers.get('content-type') || '';
    return ct.includes('application/json') ? res.json() : res.text();
  }

  function notifyState(st) {
    lastState = st;
    listeners.forEach((fn) => {
      try { fn(st); } catch (e) { console.error('[world.state]', e); }
    });
  }

  // Listen for live state pushes from the World host shell (via postMessage or direct call)
  window.addEventListener('message', (ev) => {
    const msg = ev.data;
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 'world:state' && (!msg.app || msg.app === appId)) {
      notifyState(msg.state);
    } else if (msg.type === 'world:event') {
      eventListeners.forEach((fn) => {
        try { fn(msg.event); } catch (e) { console.error('[world.onEvent]', e); }
      });
    }
  });

  // Also support standalone tab mode (when opened directly at /apps/<id>/ without parent shell)
  if (window.parent === window && typeof EventSource !== 'undefined') {
    try {
      const tok = window.__WORLD_TOKEN__ ? ('?token=' + encodeURIComponent(window.__WORLD_TOKEN__)) : '';
      const es = new EventSource('/events/stream' + tok);
      es.onmessage = (e) => {
        try {
          const ev = JSON.parse(e.data);
          if (ev.kind === 'state_changed' && ev.data && ev.data.app === appId) {
            notifyState(ev.data.state);
          } else if (ev.kind === 'app_reloaded' && ev.data && ev.data.app === appId) {
            location.reload();
          }
          eventListeners.forEach((fn) => { try { fn(ev); } catch (_) {} });
        } catch (_) {}
      };
    } catch (_) {}
  }

  function postToHost(payload) {
    try {
      if (window.parent && window.parent !== window) {
        window.parent.postMessage(payload, '*');
      }
      if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.world) {
        window.webkit.messageHandlers.world.postMessage(payload);
      }
    } catch (_) {}
  }

  const world = {
    __v: 2,
    appId,

    state: {
      async get() {
        if (!appId) return {};
        const data = await api('/state/' + encodeURIComponent(appId));
        lastState = data.state || {};
        return lastState;
      },
      async set(nextState) {
        if (!appId) return nextState;
        const data = await api('/state/' + encodeURIComponent(appId), {
          method: 'PUT',
          body: nextState,
        });
        notifyState(data.state);
        return data.state;
      },
      async patch(partial) {
        if (!appId) return partial;
        const data = await api('/state/' + encodeURIComponent(appId), {
          method: 'PATCH',
          body: partial,
        });
        notifyState(data.state);
        return data.state;
      },
      onChange(fn) {
        listeners.add(fn);
        if (lastState !== null) {
          try { fn(lastState); } catch (_) {}
        }
        return () => listeners.delete(fn);
      },
    },

    replay: {
      snapshot(windowMs) {
        return getReplaySnapshot(windowMs);
      },
      record(kind, detail) {
        pushReplay(kind, detail);
      },
    },

    async ask(prompt, context) {
      const ctx = Object.assign({}, context || {});
      if (!ctx.replay) {
        ctx.replay = getReplaySnapshot();
      }
      const data = await api('/ask', {
        method: 'POST',
        body: {
          app: appId || undefined,
          prompt: String(prompt || ''),
          context: ctx,
        },
      });
      postToHost({ type: 'world:toast', text: 'Sent to agent' });
      return data.ask || data;
    },

    async approve(action, detail) {
      return api('/approvals', {
        method: 'POST',
        body: {
          app: appId || undefined,
          action: String(action || ''),
          detail: detail || {},
        },
      });
    },

    async emit(kind, data) {
      return api('/events/emit', {
        method: 'POST',
        body: { kind, source: appId ? ('app:' + appId) : 'app', data: data || {} },
      });
    },

    onEvent(fn) {
      eventListeners.add(fn);
      return () => eventListeners.delete(fn);
    },

    activity: {
      async set(id, payload) {
        return api('/activities', {
          method: 'POST',
          body: Object.assign({ id, app: appId || undefined }, payload || {}),
        });
      },
      async clear(id) {
        return api('/activities/' + encodeURIComponent(id), { method: 'DELETE' });
      },
    },

    async copy(text) {
      const s = String(text || '');
      try {
        if (navigator.clipboard && navigator.clipboard.writeText) {
          await navigator.clipboard.writeText(s);
          world.toast('Copied');
          return true;
        }
      } catch (_) {}
      postToHost({ type: 'world:copy', text: s });
      world.toast('Copied');
      return true;
    },

    toast(text) {
      postToHost({ type: 'world:toast', text: String(text || '') });
    },

    // Forward ⌘K / Ctrl+K from inside iframe up to the World shell Command Bar
    openCommandBar() {
      postToHost({ type: 'world:cmdk' });
    },

    // Ask the host shell (or native World.app) to open/focus another app
    openApp(id, opts) {
      postToHost({ type: 'world:openApp', id: String(id || ''), newWindow: !!(opts && opts.newWindow) });
    },

    // Hot-reload /sdk/world.css or /sdk/theme.css without losing app state
    reloadTheme() {
      document.querySelectorAll('link[rel="stylesheet"]').forEach((el) => {
        const href = el.getAttribute('href') || '';
        if (href.startsWith('/sdk/world.css') || href.startsWith('/sdk/theme.css')) {
          const base = href.split('?')[0];
          el.setAttribute('href', base + '?t=' + Date.now());
        }
      });
    },
  };

  world.onEvent((ev) => {
    if (ev && ev.kind === 'theme_changed') {
      world.reloadTheme();
    }
  });

  window.addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      world.openCommandBar();
    }
  });


  // ── Auto-Replay ring buffer (last 60s of clicks, inputs, console, errors, fetches) ──
  const REPLAY_MAX = 80;
  const REPLAY_TTL_MS = 60000;
  const replayRing = [];

  function shortSelector(el) {
    if (!el || el.nodeType !== 1) return '';
    if (el.id) return '#' + el.id;
    const tag = el.tagName.toLowerCase();
    const cls = typeof el.className === 'string'
      ? el.className.trim().split(/\s+/).filter(Boolean).slice(0, 2).map((c) => '.' + c).join('')
      : '';
    return tag + cls;
  }

  function cssPath(el) {
    const parts = [];
    let cur = el;
    for (let i = 0; i < 4 && cur && cur.nodeType === 1 && cur !== document.body; i++) {
      let p = shortSelector(cur);
      if (!cur.id && cur.parentElement) {
        const sibs = Array.from(cur.parentElement.children).filter((c) => c.tagName === cur.tagName);
        if (sibs.length > 1) p += ':nth-of-type(' + (sibs.indexOf(cur) + 1) + ')';
      }
      parts.unshift(p);
      if (cur.id) break;
      cur = cur.parentElement;
    }
    return parts.join(' > ') || 'body';
  }

  function pushReplay(kind, detail) {
    const now = Date.now();
    replayRing.push(Object.assign({ t: now, kind }, detail || {}));
    while (replayRing.length > REPLAY_MAX) replayRing.shift();
  }

  function getReplaySnapshot(windowMs) {
    const cutoff = Date.now() - (windowMs || REPLAY_TTL_MS);
    return replayRing.filter((e) => e.t >= cutoff);
  }

  document.addEventListener('click', (e) => {
    if (e.altKey) return;
    const el = e.target && e.target.nodeType === 1 ? e.target : null;
    if (!el || (el.closest && el.closest('#__world_inspect_pop'))) return;
    pushReplay('click', {
      sel: shortSelector(el),
      text: (el.innerText || el.getAttribute('aria-label') || '').trim().slice(0, 60),
    });
  }, true);

  document.addEventListener('change', (e) => {
    const el = e.target && e.target.nodeType === 1 ? e.target : null;
    if (!el || (el.closest && el.closest('#__world_inspect_pop'))) return;
    const isSecret = el.type === 'password';
    pushReplay('input', {
      sel: shortSelector(el),
      value: isSecret ? '[redacted]' : String(el.value || '').slice(0, 60),
    });
  }, true);

  window.addEventListener('error', (e) => {
    pushReplay('error', { msg: String(e.message || 'error').slice(0, 140), line: e.lineno || 0 });
  });
  window.addEventListener('unhandledrejection', (e) => {
    pushReplay('rejection', { msg: String((e.reason && e.reason.message) || e.reason || 'rejection').slice(0, 140) });
  });

  ['warn', 'error'].forEach((lvl) => {
    const orig = console[lvl];
    if (typeof orig === 'function') {
      console[lvl] = function () {
        try {
          const msg = Array.from(arguments).map((a) => (typeof a === 'string' ? a : JSON.stringify(a))).join(' ').slice(0, 140);
          pushReplay('console.' + lvl, { msg });
        } catch (_) {}
        return orig.apply(this, arguments);
      };
    }
  });

  if (typeof window.fetch === 'function') {
    const origFetch = window.fetch.bind(window);
    window.fetch = function (input, init) {
      const url = typeof input === 'string' ? input : (input && input.url) || '';
      const method = (init && init.method) || (input && input.method) || 'GET';
      const skip = url.includes('/events/stream');
      const t0 = Date.now();
      return origFetch(input, init).then(
        (res) => {
          if (!skip) pushReplay('fetch', { method, url: url.slice(0, 120), status: res.status, ms: Date.now() - t0 });
          return res;
        },
        (err) => {
          if (!skip) pushReplay('fetch_err', { method, url: url.slice(0, 120), msg: String(err).slice(0, 80) });
          throw err;
        }
      );
    };
  }

  // ── ⌥+Click (Option+Click) Cursor-to-Agent Inspector ──
  let inspectHoverEl = null;
  let inspectBox = null;
  let inspectPop = null;

  function ensureInspectBox() {
    if (inspectBox) return inspectBox;
    inspectBox = document.createElement('div');
    inspectBox.id = '__world_inspect_box';
    inspectBox.style.cssText =
      'position:fixed;pointer-events:none;z-index:2147483645;border:1.5px solid var(--w-accent,#007aff);' +
      'background:color-mix(in srgb,var(--w-accent,#007aff) 10%,transparent);border-radius:6px;display:none;transition:all 60ms ease;';
    document.documentElement.appendChild(inspectBox);
    return inspectBox;
  }

  function hideInspectHover() {
    if (inspectBox) inspectBox.style.display = 'none';
    inspectHoverEl = null;
  }

  function closeInspectPop() {
    if (inspectPop) { inspectPop.remove(); inspectPop = null; }
    hideInspectHover();
  }

  function describeElement(el) {
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    return {
      tag: el.tagName.toLowerCase(),
      selector: cssPath(el),
      short: shortSelector(el),
      text: (el.innerText || el.getAttribute('aria-label') || '').trim().slice(0, 160),
      rect: { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) },
      styles: {
        display: cs.display,
        color: cs.color,
        bg: cs.backgroundColor,
        fontSize: cs.fontSize,
        padding: cs.padding,
      },
      outerHTML: (el.outerHTML || '').slice(0, 320),
    };
  }

  function openInspectPrompt(el, clientX, clientY) {
    closeInspectPop();
    const info = describeElement(el);
    const box = ensureInspectBox();
    const r = el.getBoundingClientRect();
    box.style.left = r.left + 'px';
    box.style.top = r.top + 'px';
    box.style.width = r.width + 'px';
    box.style.height = r.height + 'px';
    box.style.display = 'block';

    const pop = document.createElement('div');
    pop.id = '__world_inspect_pop';
    const w = 340;
    const left = Math.max(12, Math.min(window.innerWidth - w - 12, clientX - w / 2));
    const top = Math.max(12, Math.min(window.innerHeight - 132, clientY + 14));
    pop.style.cssText =
      'position:fixed;z-index:2147483647;left:' + left + 'px;top:' + top + 'px;width:' + w + 'px;' +
      'background:var(--w-bg-elevated,#fff);color:var(--w-fg,#1d1d1f);border:1px solid var(--w-border-strong,rgba(0,0,0,.16));' +
      'border-radius:12px;box-shadow:0 18px 48px rgba(0,0,0,.22);padding:10px;font:13px/1.35 var(--w-font,-apple-system,system-ui,sans-serif);' +
      'backdrop-filter:blur(20px);-webkit-backdrop-filter:blur(20px);';

    const head = document.createElement('div');
    head.style.cssText = 'display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:7px;font-size:11px;color:var(--w-fg-2,#6e6e73);';
    const badge = document.createElement('code');
    badge.textContent = info.short || info.tag;
    badge.style.cssText = 'font-family:var(--w-mono,ui-monospace,monospace);font-size:11px;padding:1px 6px;border-radius:5px;background:var(--w-bg-hover,rgba(0,0,0,.06));max-width:210px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;';
    const meta = document.createElement('span');
    meta.textContent = getReplaySnapshot().length + ' trace events · esc';
    head.appendChild(badge);
    head.appendChild(meta);

    const form = document.createElement('form');
    form.style.cssText = 'display:flex;gap:6px;';
    const input = document.createElement('input');
    input.type = 'text';
    input.placeholder = 'Ask agent to edit or explain this…';
    input.style.cssText =
      'flex:1;min-width:0;height:30px;padding:0 9px;border-radius:7px;border:1px solid var(--w-border-strong,rgba(0,0,0,.15));' +
      'background:var(--w-bg,#fff);color:var(--w-fg,#1d1d1f);font:inherit;outline:none;';
    const btn = document.createElement('button');
    btn.type = 'submit';
    btn.textContent = 'Ask';
    btn.style.cssText =
      'height:30px;padding:0 11px;border:0;border-radius:7px;background:var(--w-accent,#007aff);color:#fff;font:500 12px/1 inherit;cursor:pointer;';

    form.appendChild(input);
    form.appendChild(btn);
    pop.appendChild(head);
    pop.appendChild(form);
    document.documentElement.appendChild(pop);
    inspectPop = pop;
    input.focus();

    form.addEventListener('submit', async (ev) => {
      ev.preventDefault();
      const prompt = input.value.trim();
      if (!prompt) return;
      btn.disabled = true;
      btn.textContent = '…';
      try {
        await world.ask(prompt, {
          kind: 'inspect_element',
          element: info,
          url: location.href,
          replay: getReplaySnapshot(),
        });
        closeInspectPop();
      } catch (err) {
        world.toast('Ask failed: ' + err.message);
        btn.disabled = false;
        btn.textContent = 'Ask';
      }
    });

    input.addEventListener('keydown', (ev) => {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        closeInspectPop();
      }
    });
  }

  document.addEventListener('mousemove', (e) => {
    if (!e.altKey || inspectPop) {
      if (!inspectPop) hideInspectHover();
      return;
    }
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (!el || el === inspectBox || (el.closest && el.closest('#__world_inspect_pop'))) return;
    inspectHoverEl = el;
    const box = ensureInspectBox();
    const r = el.getBoundingClientRect();
    box.style.left = r.left + 'px';
    box.style.top = r.top + 'px';
    box.style.width = r.width + 'px';
    box.style.height = r.height + 'px';
    box.style.display = 'block';
  }, true);

  window.addEventListener('keyup', (e) => {
    if (e.key === 'Alt' && !inspectPop) hideInspectHover();
  });

  document.addEventListener('click', (e) => {
    if (inspectPop && !(e.target && e.target.closest && e.target.closest('#__world_inspect_pop'))) {
      closeInspectPop();
      if (!e.altKey) return;
    }
    if (!e.altKey) return;
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (!el || (el.closest && el.closest('#__world_inspect_pop'))) return;
    e.preventDefault();
    e.stopPropagation();
    openInspectPrompt(el, e.clientX, e.clientY);
  }, true);

  window.world = world;
})();
"#;
