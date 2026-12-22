//! World v0.5 Zero-Chrome App Shell
//!
//! Zero sidebar, zero footer, zero built-in apps.
//! Full-bleed app canvas + refined ⌘K Command Palette + quiet floating activity pill.
//! Also supports total re-skinning via:
//!   - ~/.local/state/world/theme.css   (appended to /sdk/world.css)
//!   - ~/.local/state/world/shell.html  (replaces the entire shell if present)
//! Supports ?app=<id> so each native macOS window in World.app hosts one dedicated app.

pub fn render_surface_host_html() -> String {
    if let Some(custom) = crate::apps::read_custom_shell_html() {
        if !custom.trim().is_empty() {
            return custom;
        }
    }
    let apps = crate::apps::list_apps().unwrap_or_default();
    let activities = crate::apps::list_activities().unwrap_or_default();
    let approvals = crate::apps::list_approvals(true).unwrap_or_default();
    let boot = serde_json::json!({
        "apps": apps,
        "activities": activities,
        "approvals": approvals,
    });
    let boot_json = serde_json::to_string(&boot)
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</", r"<\/");
    SHELL_HTML.replace("__WORLD_BOOT_JSON__", &boot_json)
}

const SHELL_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>World</title>
<link rel="stylesheet" href="/sdk/world.css" />
<style>
  html, body {
    height: 100%;
    overflow: hidden;
    margin: 0;
    background: var(--w-bg);
    color: var(--w-fg);
  }

  /* Full-bleed zero-chrome canvas */
  .canvas {
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--w-bg);
  }
  .canvas-frame {
    width: 100%;
    height: 100%;
    border: 0;
    background: var(--w-bg);
    display: block;
  }

  /* Empty state (shown only when 0 apps exist) */
  .empty {
    margin: auto;
    max-width: 420px;
    padding: 36px 28px;
    text-align: center;
  }
  .empty-mark {
    width: 34px;
    height: 34px;
    margin: 0 auto 14px;
    border-radius: 999px;
    border: 1px solid var(--w-border);
    display: grid;
    place-items: center;
    color: var(--w-fg-2);
    font-size: 16px;
  }
  .empty h1 {
    margin: 0 0 8px;
    font-size: 17px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }
  .empty p {
    margin: 0 0 18px;
    color: var(--w-fg-2);
    font-size: 13px;
    line-height: 1.55;
  }
  .empty-btn {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 7px 14px;
    border-radius: 999px;
    border: 1px solid var(--w-border);
    background: var(--w-bg-elevated);
    color: var(--w-fg);
    font-size: 12.5px;
    font-weight: 500;
    cursor: pointer;
    box-shadow: var(--w-shadow-sm);
    transition: border-color .14s ease, transform .14s ease;
  }
  .empty-btn:hover { border-color: var(--w-border-strong); }
  .empty-btn kbd {
    font-family: var(--w-mono);
    font-size: 10.5px;
    color: var(--w-fg-3);
    padding: 1px 5px;
    border-radius: 4px;
    border: 1px solid var(--w-border);
  }

  /* Quiet floating activity pill (bottom-right, only appears when an agent is working) */
  .act-pill {
    position: fixed;
    right: 16px;
    bottom: 16px;
    z-index: 40;
    display: none;
    align-items: center;
    gap: 9px;
    max-width: 300px;
    padding: 7px 12px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--w-bg-elevated) 86%, transparent);
    backdrop-filter: blur(18px) saturate(160%);
    -webkit-backdrop-filter: blur(18px) saturate(160%);
    border: 1px solid var(--w-border);
    box-shadow: var(--w-shadow-md);
    font-size: 12px;
    color: var(--w-fg);
    cursor: pointer;
  }
  .act-pill.on { display: inline-flex; }
  .act-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--w-accent);
    flex-shrink: 0;
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--w-accent) 20%, transparent);
    animation: w-pulse 1.8s ease-in-out infinite;
  }
  .act-dot.done { background: var(--w-green); animation: none; box-shadow: none; }
  .act-dot.error { background: var(--w-red); animation: none; box-shadow: none; }
  .act-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
  }
  .act-sub {
    color: var(--w-fg-3);
    font-size: 11px;
    flex-shrink: 0;
  }
  @keyframes w-pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.4; }
  }

  /* Zero floating chrome over apps — ⌘K works globally anywhere */

  /* Command Palette (⌘K) — Apple Spotlight / Raycast restraint */
  .pal-back {
    position: fixed;
    inset: 0;
    z-index: 100;
    background: rgba(0, 0, 0, 0.22);
    backdrop-filter: blur(6px);
    -webkit-backdrop-filter: blur(6px);
    display: none;
    align-items: flex-start;
    justify-content: center;
    padding-top: min(14vh, 110px);
  }
  .pal-back.open { display: flex; }

  .pal {
    width: min(560px, calc(100vw - 28px));
    border-radius: 14px;
    background: color-mix(in srgb, var(--w-bg-elevated) 92%, transparent);
    backdrop-filter: blur(28px) saturate(180%);
    -webkit-backdrop-filter: blur(28px) saturate(180%);
    border: 1px solid var(--w-border-strong);
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.26), 0 0 0 0.5px rgba(255, 255, 255, 0.08) inset;
    overflow: hidden;
    animation: pal-in .12s cubic-bezier(.16, 1, .3, 1);
  }
  @keyframes pal-in {
    from { opacity: 0; transform: translateY(-6px) scale(0.985); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }

  .pal-head {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 13px 16px;
    border-bottom: 1px solid var(--w-border);
  }
  .pal-ctx {
    display: none;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 6px;
    background: color-mix(in srgb, var(--w-accent) 12%, transparent);
    color: var(--w-accent);
    font-size: 11.5px;
    font-weight: 500;
    flex-shrink: 0;
  }
  .pal-ctx.on { display: inline-flex; }
  .pal-input {
    width: 100%;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--w-fg);
    font: inherit;
    font-size: 14.5px;
    letter-spacing: -0.01em;
  }
  .pal-input::placeholder { color: var(--w-fg-3); }

  .pal-list {
    max-height: 360px;
    overflow-y: auto;
    padding: 6px;
  }
  .pal-group {
    padding: 8px 10px 4px;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--w-fg-3);
  }
  .pal-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 10px;
    border-radius: 8px;
    font-size: 13px;
    cursor: pointer;
    color: var(--w-fg);
  }
  .pal-row.active, .pal-row:hover {
    background: color-mix(in srgb, var(--w-accent) 12%, transparent);
  }
  .pal-row-left {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
  }
  .pal-row-title {
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pal-row-sub {
    color: var(--w-fg-3);
    font-size: 11.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pal-kbd {
    font-family: var(--w-mono);
    font-size: 10.5px;
    color: var(--w-fg-3);
    flex-shrink: 0;
  }

  .pal-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 7px 14px;
    border-top: 1px solid var(--w-border);
    font-size: 11px;
    color: var(--w-fg-3);
  }
  .pal-foot-hints { display: flex; gap: 12px; }

  /* Approval Gate card (only visible when an agent requests permission) */
  .apr-stack {
    position: fixed;
    right: 16px;
    top: 16px;
    z-index: 115;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 340px;
  }
  .apr-card {
    background: color-mix(in srgb, var(--w-bg-elevated) 92%, transparent);
    backdrop-filter: blur(22px) saturate(180%);
    -webkit-backdrop-filter: blur(22px) saturate(180%);
    border: 1px solid var(--w-border-strong);
    border-radius: 13px;
    box-shadow: var(--w-shadow-md);
    padding: 12px 13px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .apr-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
    text-transform: uppercase;
    color: var(--w-warn);
  }
  .apr-action {
    font-size: 13px;
    font-weight: 500;
    color: var(--w-fg);
    line-height: 1.35;
  }
  .apr-btns {
    display: flex;
    gap: 6px;
    justify-content: flex-end;
  }
  .apr-btn {
    height: 27px;
    padding: 0 11px;
    border-radius: 7px;
    border: 1px solid var(--w-border-strong);
    background: var(--w-bg);
    color: var(--w-fg);
    font: 500 12px/1 var(--w-font);
    cursor: pointer;
  }
  .apr-btn.ok {
    background: var(--w-accent);
    border-color: transparent;
    color: #fff;
  }

  /* Toast */
  .toast {
    position: fixed;
    left: 50%;
    bottom: 22px;
    transform: translateX(-50%) translateY(8px);
    opacity: 0;
    pointer-events: none;
    z-index: 120;
    padding: 7px 14px;
    border-radius: 999px;
    background: var(--w-fg);
    color: var(--w-bg);
    font-size: 12px;
    font-weight: 500;
    box-shadow: var(--w-shadow-md);
    transition: opacity .18s ease, transform .18s ease;
  }
  .toast.on { opacity: 1; transform: translateX(-50%) translateY(0); }
</style>
</head>
<body>
  <main class="canvas" id="canvas"></main>
  <div class="act-pill" id="actPill" title="Active agent work">
    <span class="act-dot" id="actDot"></span>
    <span class="act-text" id="actText"></span>
    <span class="act-sub" id="actSub"></span>
  </div>

  <div class="pal-back" id="palBack">
    <div class="pal" role="dialog" aria-label="Command Palette">
      <div class="pal-head">
        <span class="pal-ctx" id="palCtx"></span>
        <input class="pal-input" id="palInput" placeholder="Switch app, customize this app, or ask an agent…" autocomplete="off" spellcheck="false" />
      </div>
      <div class="pal-list" id="palList"></div>
      <div class="pal-foot">
        <div class="pal-foot-hints">
          <span>↵ Run</span>
          <span>⇧↵ New Window</span>
          <span>esc Close</span>
        </div>
        <span id="palModeHint">⌘K</span>
      </div>
    </div>
  </div>

  <div class="apr-stack" id="aprStack"></div>
  <div class="toast" id="toast"></div>

<script>
(() => {
  const BOOT = __WORLD_BOOT_JSON__;
  const params = new URLSearchParams(location.search);
  const pinnedAppId = params.get('app');
  const isNative = () => !!(window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.worldHost);

  const state = {
    apps: Array.isArray(BOOT.apps) ? BOOT.apps : [],
    activities: Array.isArray(BOOT.activities) ? BOOT.activities : [],
    approvals: Array.isArray(BOOT.approvals) ? BOOT.approvals : [],
    activeId: pinnedAppId || (location.hash ? decodeURIComponent(location.hash.slice(1)) : null),
    palOpen: false,
    palMode: 'default', // 'default' | 'customize'
    palItems: [],
    palIdx: 0,
  };

  const $ = (id) => document.getElementById(id);
  const canvas = $('canvas');
  const palBack = $('palBack');
  const palInput = $('palInput');
  const palList = $('palList');
  const palCtx = $('palCtx');
  const palModeHint = $('palModeHint');
  const actPill = $('actPill');
  const aprStack = $('aprStack');
  const toastEl = $('toast');

  function renderApprovals() {
    const pending = (state.approvals || []).filter((a) => a.status === 'pending');
    if (!pending.length) {
      aprStack.innerHTML = '';
      return;
    }
    aprStack.innerHTML = pending.map((a) => (
      '<div class="apr-card" data-apr="' + esc(a.id) + '">' +
        '<div class="apr-head"><span>Approval Required</span><span>' + esc(a.app || a.caller || 'agent') + '</span></div>' +
        '<div class="apr-action">' + esc(a.action) + '</div>' +
        '<div class="apr-btns">' +
          '<button class="apr-btn" data-act="deny" data-id="' + esc(a.id) + '">Deny</button>' +
          '<button class="apr-btn ok" data-act="approve" data-id="' + esc(a.id) + '">Approve</button>' +
        '</div>' +
      '</div>'
    )).join('');
    aprStack.querySelectorAll('button[data-act]').forEach((btn) => {
      btn.onclick = async () => {
        const id = btn.dataset.id;
        const act = btn.dataset.act;
        btn.disabled = true;
        const r = await api('/approvals/' + encodeURIComponent(id) + '/' + act, { method: 'POST' });
        toast(r.ok ? (act === 'approve' ? 'Approved' : 'Denied') : (r.error || 'Failed'));
        const fresh = await api('/approvals');
        if (Array.isArray(fresh.approvals)) {
          state.approvals = fresh.approvals;
          renderApprovals();
        }
      };
    });
  }

  let toastTimer = null;
  function toast(msg) {
    toastEl.textContent = msg;
    toastEl.classList.add('on');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => toastEl.classList.remove('on'), 2100);
  }

  function nativePost(payload) {
    try {
      if (isNative()) {
        window.webkit.messageHandlers.worldHost.postMessage(payload);
        return true;
      }
    } catch (_) {}
    return false;
  }

  async function api(path, opts) {
    const r = await fetch(path, opts);
    return r.json().catch(() => ({}));
  }

  function esc(s) {
    return String(s || '').replace(/[&<>"']/g, (c) => ({ '&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;' }[c]));
  }

  function activeApp() {
    return state.apps.find((a) => a.id === state.activeId) || null;
  }

  function renderCanvas(forceReload) {
    if (!state.apps.length) {
      state.activeId = null;
      document.title = 'World';
      canvas.innerHTML =
        '<div class="empty">' +
          '<div class="empty-mark">◎</div>' +
          '<h1>Blank Canvas</h1>' +
          '<p>World ships with nothing built in. Press ⌘K to ask an agent to build your first app, or run <code>world apps init</code>.</p>' +
          '<button class="empty-btn" id="emptyCmdk">Open Command Palette <kbd>⌘K</kbd></button>' +
        '</div>';
      const btn = $('emptyCmdk');
      if (btn) btn.onclick = () => openPalette('default');
      return;
    }

    if (!state.activeId || !state.apps.some((a) => a.id === state.activeId)) {
      state.activeId = state.apps[0].id;
    }
    const app = activeApp();
    if (!app) return;
    document.title = app.title || 'World';
    if (!pinnedAppId) {
      history.replaceState(null, '', '#' + encodeURIComponent(app.id));
    }

    const existing = canvas.querySelector('iframe.canvas-frame');
    if (existing && existing.dataset.app === app.id && !forceReload) {
      return;
    }
    const src = '/apps/' + encodeURIComponent(app.id) + '/?t=' + Date.now();
    canvas.innerHTML = '<iframe class="canvas-frame" data-app="' + esc(app.id) + '" src="' + src + '"></iframe>';
  }

  function renderActivityPill() {
    const running = state.activities.filter((a) => a.status === 'running' || !a.status);
    const top = running[0] || state.activities[0];
    if (!top) {
      actPill.classList.remove('on');
      return;
    }
    actPill.classList.add('on');
    $('actDot').className = 'act-dot' + (top.status === 'done' ? ' done' : top.status === 'error' ? ' error' : '');
    $('actText').textContent = top.title || 'Working…';
    const sub = top.detail || (running.length > 1 ? '+' + (running.length - 1) + ' more' : '');
    $('actSub').textContent = sub;
  }

  function openApp(id, inNewWindow) {
    if (!id) return;
    if (isNative() && (inNewWindow || (pinnedAppId && pinnedAppId !== id))) {
      nativePost({ action: 'openApp', id, newWindow: !!inNewWindow });
      return;
    }
    if (inNewWindow && !isNative()) {
      window.open('/?app=' + encodeURIComponent(id), '_blank');
      return;
    }
    state.activeId = id;
    renderCanvas(false);
  }

  function reloadTheme() {
    document.querySelectorAll('link[rel="stylesheet"]').forEach((el) => {
      const href = el.getAttribute('href') || '';
      if (href.startsWith('/sdk/world.css') || href.startsWith('/sdk/theme.css')) {
        el.setAttribute('href', href.split('?')[0] + '?t=' + Date.now());
      }
    });
  }

  async function refreshAll() {
    const [aRes, actRes] = await Promise.all([api('/apps'), api('/activities')]);
    if (Array.isArray(aRes.apps)) state.apps = aRes.apps;
    if (Array.isArray(actRes.activities)) state.activities = actRes.activities;
    renderCanvas(false);
    renderActivityPill();
    if (state.palOpen) renderPalette();
    if (isNative()) {
      nativePost({ action: 'syncApps', apps: state.apps });
    }
  }

  // --- Command Palette ---
  function openPalette(mode) {
    state.palOpen = true;
    state.palMode = mode || 'default';
    palBack.classList.add('open');
    palInput.value = '';
    const app = activeApp();
    if (state.palMode === 'customize' && app) {
      palCtx.textContent = 'Customize ' + app.title;
      palCtx.classList.add('on');
      palInput.placeholder = 'Describe the change… (e.g. "tighter spacing, mono timestamps")';
      palModeHint.textContent = '↵ Send to agent';
    } else {
      palCtx.classList.remove('on');
      palInput.placeholder = 'Switch app, customize, or ask an agent…';
      palModeHint.textContent = '⌘K';
    }
    palInput.focus();
    renderPalette();
  }

  function closePalette() {
    state.palOpen = false;
    state.palMode = 'default';
    palBack.classList.remove('open');
  }

  function buildPaletteItems(rawQ) {
    const q = (rawQ || '').trim();
    const ql = q.toLowerCase();
    const app = activeApp();
    const items = [];

    if (state.palMode === 'customize' && app) {
      if (q) {
        items.push({
          group: 'Customize',
          title: 'Edit "' + app.title + '": ' + q,
          sub: 'Sends prompt + app path to agent, hot-reloads on save',
          kbd: '↵',
          run: () => sendCustomizeAsk(app, q),
        });
      }
      items.push({
        group: 'Quick Tweaks',
        title: 'Make it denser & more compact',
        sub: 'Tighter typography and padding',
        run: () => sendCustomizeAsk(app, 'Make the layout denser and more compact with tighter spacing'),
      });
      items.push({
        group: 'Quick Tweaks',
        title: 'Give this app its own custom design system',
        sub: 'Opt out of world.css (unstyled: true) and craft bespoke styling',
        run: () => sendCustomizeAsk(app, 'Set unstyled: true in manifest.json and give this app its own bespoke design system'),
      });
      items.push({
        group: 'Quick Tweaks',
        title: 'Back to all commands',
        kbd: 'esc',
        run: () => openPalette('default'),
      });
      return items;
    }

    // Apps
    const matchingApps = state.apps.filter((a) =>
      !ql || (a.title || '').toLowerCase().includes(ql) || a.id.toLowerCase().includes(ql)
    );
    matchingApps.forEach((a) => {
      items.push({
        group: 'Apps',
        title: a.title || a.id,
        sub: a.id === state.activeId ? 'Current window' : (a.description || a.id),
        kbd: a.shortcut ? a.shortcut.toUpperCase() : (a.id === state.activeId ? '●' : '↵'),
        appId: a.id,
        run: (newWin) => openApp(a.id, newWin),
      });
    });

    // Current app actions
    if (app) {
      const actions = [
        {
          title: 'Customize "' + app.title + '"…',
          sub: 'Prompt an agent to edit this app in place',
          kbd: 'E',
          run: () => openPalette('customize'),
          keepOpen: true,
        },
        {
          title: 'Undo last edit to "' + app.title + '"',
          sub: 'git revert to previous checkpoint',
          kbd: 'git',
          run: async () => {
            const r = await api('/apps/' + encodeURIComponent(app.id) + '/undo', { method: 'POST' });
            toast(r.ok ? 'Undid last edit' : (r.error || 'Nothing to undo'));
            if (r.ok) renderCanvas(true);
          },
        },
        {
          title: 'Fork "' + app.title + '"',
          sub: 'Clone into a new app you can customize freely',
          kbd: 'git',
          run: async () => {
            const newId = app.id + '-fork-' + Math.random().toString(36).slice(2, 5);
            const r = await api('/apps/fork', {
              method: 'POST',
              headers: { 'content-type': 'application/json' },
              body: JSON.stringify({ from: app.id, id: newId, title: app.title + ' (Fork)' }),
            });
            if (r.ok) {
              toast('Forked to ' + newId);
              await refreshAll();
              openApp(newId, isNative());
            } else {
              toast(r.error || 'Fork failed');
            }
          },
        },
        {
          title: 'Open "' + app.title + '" folder',
          sub: 'Reveal plain HTML & manifest.json on disk',
          kbd: 'Finder',
          run: async () => {
            const r = await api('/apps/' + encodeURIComponent(app.id) + '/reveal', { method: 'POST' });
            toast(r.ok ? 'Opened ' + (r.path || 'folder') : (r.error || 'Reveal failed'));
          },
        },
        {
          title: 'Reload "' + app.title + '"',
          sub: 'Refresh current app view',
          kbd: '⌘R',
          run: () => renderCanvas(true),
        },
      ];
      actions.forEach((act) => {
        if (!ql || act.title.toLowerCase().includes(ql) || act.sub.toLowerCase().includes(ql)) {
          items.push({ group: 'This App', ...act });
        }
      });
    }

    // Global taste & World actions
    const globals = [
      {
        title: 'Customize global theme.css…',
        sub: 'Skin every World app from one CSS file',
        kbd: 'CSS',
        run: () => sendAsk('Edit ~/.local/state/world/theme.css to customize the global World theme: ' + (q || 'ask me what vibe I want'), { kind: 'theme' }),
      },
      {
        title: 'Build a new app…',
        sub: 'Ask an agent to scaffold & build a fresh app',
        kbd: '+',
        run: () => sendAsk(q ? ('Build a new World app: ' + q) : 'Help me design and build a new World app', { kind: 'new_app' }),
      },
    ];
    globals.forEach((g) => {
      if (!ql || g.title.toLowerCase().includes(ql) || g.sub.toLowerCase().includes(ql)) {
        items.push({ group: 'World', ...g });
      }
    });

    // Freeform ask at top when user types something that isn't just an app name
    if (q) {
      items.unshift({
        group: app ? ('Ask Agent (' + app.title + ')') : 'Ask Agent',
        title: q,
        sub: app ? ('Context: ' + app.id) : 'General World request',
        kbd: '↵',
        run: () => sendAsk(q, { app: app ? app.id : null }),
      });
    }

    return items;
  }

  async function sendCustomizeAsk(app, prompt) {
    await sendAsk(
      'Customize World app "' + app.id + '" (' + app.title + '): ' + prompt,
      { app: app.id, kind: 'customize' }
    );
  }

  async function sendAsk(prompt, context) {
    const r = await api('/ask', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        app: (context && context.app) || state.activeId || null,
        prompt,
        context: context || {},
      }),
    });
    toast(r.ok ? 'Sent to agent' : (r.error || 'Failed to send'));
  }

  function renderPalette() {
    state.palItems = buildPaletteItems(palInput.value);
    if (state.palIdx >= state.palItems.length) state.palIdx = 0;
    let html = '';
    let lastGroup = null;
    state.palItems.forEach((it, i) => {
      if (it.group !== lastGroup) {
        html += '<div class="pal-group">' + esc(it.group) + '</div>';
        lastGroup = it.group;
      }
      html += '<div class="pal-row' + (i === state.palIdx ? ' active' : '') + '" data-i="' + i + '">' +
        '<div class="pal-row-left">' +
          '<span class="pal-row-title">' + esc(it.title) + '</span>' +
          (it.sub ? '<span class="pal-row-sub">' + esc(it.sub) + '</span>' : '') +
        '</div>' +
        (it.kbd ? '<span class="pal-kbd">' + esc(it.kbd) + '</span>' : '') +
      '</div>';
    });
    palList.innerHTML = html;
    palList.querySelectorAll('.pal-row').forEach((el) => {
      el.onclick = (e) => runPaletteItem(Number(el.dataset.i), e.shiftKey);
      el.onmouseenter = () => { state.palIdx = Number(el.dataset.i); updateActiveRow(); };
    });
  }

  function updateActiveRow() {
    palList.querySelectorAll('.pal-row').forEach((el) => {
      el.classList.toggle('active', Number(el.dataset.i) === state.palIdx);
    });
    const cur = palList.querySelector('.pal-row.active');
    if (cur) cur.scrollIntoView({ block: 'nearest' });
  }

  function runPaletteItem(idx, shiftKey) {
    const it = state.palItems[idx];
    if (!it) return;
    if (!it.keepOpen) closePalette();
    it.run(!!shiftKey);
  }

  palInput.addEventListener('input', () => { state.palIdx = 0; renderPalette(); });
  palInput.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') { e.preventDefault(); closePalette(); }
    else if (e.key === 'ArrowDown') { e.preventDefault(); state.palIdx = Math.min(state.palItems.length - 1, state.palIdx + 1); updateActiveRow(); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); state.palIdx = Math.max(0, state.palIdx - 1); updateActiveRow(); }
    else if (e.key === 'Enter') { e.preventDefault(); runPaletteItem(state.palIdx, e.shiftKey); }
  });
  palBack.addEventListener('click', (e) => { if (e.target === palBack) closePalette(); });
  if (params.get('pal') === '1') setTimeout(() => openPalette('default'), 80);
  actPill.onclick = () => openPalette('default');

  // Keyboard shortcuts
  window.addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      state.palOpen ? closePalette() : openPalette('default');
    } else if (e.key === 'Escape' && state.palOpen) {
      e.preventDefault();
      closePalette();
    }
  });

  // Expose host hooks for native World.app
  window.__worldShell = {
    openPalette: (mode) => openPalette(mode || 'default'),
    openApp: (id) => openApp(id, false),
    reload: () => renderCanvas(true),
    refresh: () => refreshAll(),
  };

  // Messages from embedded app iframes
  window.addEventListener('message', (e) => {
    const d = e.data;
    if (!d || typeof d !== 'object') return;
    if (d.type === 'world:cmdk') openPalette('default');
    else if (d.type === 'world:toast' && d.text) toast(d.text);
    else if (d.type === 'world:openApp' && d.id) openApp(d.id, !!d.newWindow);
    else if (d.type === 'world:copy' && d.text && navigator.clipboard) {
      navigator.clipboard.writeText(d.text).catch(() => {});
    }
  });

  // Live SSE stream for hot-reload, theme.css reload, activities, and state
  function connectSSE() {
    try {
      const es = new EventSource('/events/stream');
      es.onmessage = (ev) => {
        let msg;
        try { msg = JSON.parse(ev.data); } catch (_) { return; }
        if (!msg || !msg.kind) return;
        const p = msg.payload || {};
        if (msg.kind === 'apps_changed' || msg.kind === 'app_removed') {
          refreshAll();
        } else if (msg.kind === 'app_reloaded') {
          if (!p.app || p.app === state.activeId) renderCanvas(true);
        } else if (msg.kind === 'theme_changed') {
          reloadTheme();
          const fr = canvas.querySelector('iframe.canvas-frame');
          if (fr && fr.contentWindow) {
            fr.contentWindow.postMessage({ type: 'world:event', event: msg }, '*');
          }
        } else if (msg.kind === 'shell_changed') {
          location.reload();
        } else if (msg.kind === 'activity_changed') {
          api('/activities').then((r) => {
            if (Array.isArray(r.activities)) {
              state.activities = r.activities;
              renderActivityPill();
            }
          });
        } else if (msg.kind === 'approval_requested' || msg.kind === 'approval_decided') {
          api('/approvals').then((r) => {
            if (Array.isArray(r.approvals)) {
              state.approvals = r.approvals;
              renderApprovals();
            }
          });
        } else if (msg.kind === 'state_changed') {
          const fr = canvas.querySelector('iframe.canvas-frame');
          if (fr && fr.contentWindow) {
            fr.contentWindow.postMessage({ type: 'world:event', event: msg }, '*');
          }
        }
      };
      es.onerror = () => { es.close(); setTimeout(connectSSE, 2000); };
    } catch (_) {}
  }

  // Initial paint from SSR boot JSON (zero flash)
  renderCanvas(false);
  renderActivityPill();
  renderApprovals();
  connectSSE();
})();
</script>
</body>
</html>
"##;
