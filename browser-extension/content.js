// World Browser Mods — Content Script (v0.1.2)
// Runs in Chrome's ISOLATED world — completely immune to page script-src CSP and Trusted Types.
(() => {
  if (window.__worldModContentLoaded) return;
  window.__worldModContentLoaded = true;

  const STYLE_PREFIX = "world-mod-style-";

  function applyCssMods(mods) {
    const activeIds = new Set(mods.map((m) => STYLE_PREFIX + m.id));
    document.querySelectorAll('style[data-world-mod="1"]').forEach((el) => {
      if (!activeIds.has(el.id)) el.remove();
    });
    for (const mod of mods) {
      const id = STYLE_PREFIX + mod.id;
      let el = document.getElementById(id);
      if (!mod.css) {
        el?.remove();
        continue;
      }
      if (!el) {
        el = document.createElement("style");
        el.id = id;
        el.dataset.worldMod = "1";
        (document.head || document.documentElement).appendChild(el);
      }
      if (el.textContent !== mod.css) el.textContent = mod.css;
    }
  }

  function mountDeclarativeWidget(modId, name, js) {
    const m = /^\/\/\s*@world-widget\s+(\{[\s\S]*?\})\s*$/m.exec(js || "");
    if (!m) return false;
    let cfg;
    try {
      cfg = JSON.parse(m[1]);
    } catch (_) {
      return false;
    }
    const elId = "world-widget-" + modId;
    let pill = document.getElementById(elId);
    if (pill) pill.remove();

    pill = document.createElement("div");
    pill.id = elId;
    pill.className = cfg.className || "world-gh-pill";
    // Inline fallback styling so the pill is visible even on sites with strict style-src CSP
    pill.style.cssText =
      "position:fixed;right:18px;bottom:18px;z-index:2147483647;display:flex;gap:8px;align-items:center;" +
      "padding:8px 12px;border-radius:999px;background:rgba(15,23,42,0.95);color:#e2e8f0;" +
      "border:1px solid rgba(56,189,248,0.55);box-shadow:0 12px 32px rgba(0,0,0,0.45);" +
      "font:600 12px/1 -apple-system,BlinkMacSystemFont,system-ui,sans-serif;backdrop-filter:blur(12px);";

    const label = document.createElement("span");
    label.textContent = cfg.label || ("⚡ " + (name || modId));
    pill.appendChild(label);

    for (const btnCfg of cfg.buttons || []) {
      const b = document.createElement("button");
      b.type = "button";
      b.textContent = btnCfg.label;
      b.style.cssText =
        "background:rgba(56,189,248,0.18);color:#e0f2fe;border:1px solid rgba(56,189,248,0.4);" +
        "border-radius:999px;padding:5px 10px;cursor:pointer;font:600 11px/1 -apple-system,sans-serif;";
      b.addEventListener("click", async () => {
        const orig = btnCfg.label;
        const cleanTitle = document.title.replace(/\s*[·\-|]\s*(GitHub|X|Twitter).*$/, "").trim();
        const md = "[" + cleanTitle + "](" + location.href + ")";
        if (btnCfg.action === "copy_md") {
          try { await navigator.clipboard.writeText(md); } catch (_) {}
          chrome.runtime.sendMessage({ type: "WORLD_PAGE_BRIDGE", op: "clipboard", text: md });
          b.textContent = "Copied!";
        } else if (btnCfg.action === "emit") {
          chrome.runtime.sendMessage({
            type: "WORLD_PAGE_BRIDGE",
            op: "emit",
            kind: btnCfg.kind || "browser_action",
            data: { title: document.title, url: location.href, mod_id: modId },
          });
          b.textContent = btnCfg.doneLabel || "Sent!";
        } else if (btnCfg.action === "pin_hud") {
          chrome.runtime.sendMessage({
            type: "WORLD_PAGE_BRIDGE",
            op: "emit",
            kind: "github_pinned",
            data: { title: cleanTitle, url: location.href, md },
          });
          b.textContent = "Pinned!";
        }
        setTimeout(() => { b.textContent = orig; }, 1200);
      });
      pill.appendChild(b);
    }
    (document.body || document.documentElement).appendChild(pill);
    return true;
  }

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg?.type === "WORLD_PING") {
      sendResponse({ ok: true });
      return;
    }
    if (msg?.type === "WORLD_APPLY_MODS") {
      applyCssMods(msg.mods || []);
      sendResponse({ ok: true });
      return;
    }
    if (msg?.type === "WORLD_RUN_MOD_FALLBACK") {
      const mounted = mountDeclarativeWidget(msg.modId, msg.name, msg.js);
      sendResponse({ ok: true, mounted });
      return;
    }
  });

  // Per-tab random nonce for authenticated World mod bridge messages.
  // Arbitrary web pages cannot forge this nonce, preventing untrusted sites from
  // emitting daemon events or writing to the OS clipboard via postMessage.
  let activeModNonce = null;

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg?.type === "WORLD_SET_MOD_NONCE" && typeof msg.nonce === "string" && msg.nonce.length >= 16) {
      activeModNonce = msg.nonce;
      sendResponse({ ok: true });
      return;
    }
  });

  window.addEventListener("message", (ev) => {
    if (ev.source !== window || !ev.data?.__worldModBridge) return;
    if (!activeModNonce || ev.data.nonce !== activeModNonce) return;
    // Never allow page-originated messages to trigger OS clipboard writes or pi_agent_request.
    if (ev.data.op !== "emit") return;
    const kind = typeof ev.data.kind === "string" ? ev.data.kind : "browser_action";
    if (kind === "pi_agent_request") return;
    chrome.runtime.sendMessage({
      type: "WORLD_PAGE_BRIDGE",
      op: "emit",
      kind,
      data: ev.data.data && typeof ev.data.data === "object" ? ev.data.data : {},
    });
  });

  // ── ⌥+Click (Option+Click) Cursor-to-Agent on any webpage ──
  let worldHoverBox = null;
  let worldPop = null;

  function shortSel(el) {
    if (!el || el.nodeType !== 1) return "";
    if (el.id) return "#" + el.id;
    const tag = el.tagName.toLowerCase();
    const cls = typeof el.className === "string"
      ? el.className.trim().split(/\s+/).filter(Boolean).slice(0, 2).map((c) => "." + c).join("")
      : "";
    return tag + cls;
  }

  function closeWorldPop() {
    if (worldPop) { worldPop.remove(); worldPop = null; }
    if (worldHoverBox) worldHoverBox.style.display = "none";
  }

  function openWorldPop(el, x, y) {
    closeWorldPop();
    const r = el.getBoundingClientRect();
    if (!worldHoverBox) {
      worldHoverBox = document.createElement("div");
      worldHoverBox.style.cssText =
        "position:fixed;pointer-events:none;z-index:2147483645;border:1.5px solid #007aff;background:rgba(0,122,255,0.1);border-radius:6px;";
      document.documentElement.appendChild(worldHoverBox);
    }
    worldHoverBox.style.left = r.left + "px";
    worldHoverBox.style.top = r.top + "px";
    worldHoverBox.style.width = r.width + "px";
    worldHoverBox.style.height = r.height + "px";
    worldHoverBox.style.display = "block";

    const pop = document.createElement("div");
    pop.id = "__world_ext_pop";
    const w = 330;
    const left = Math.max(12, Math.min(window.innerWidth - w - 12, x - w / 2));
    const top = Math.max(12, Math.min(window.innerHeight - 120, y + 14));
    pop.style.cssText =
      "position:fixed;z-index:2147483647;left:" + left + "px;top:" + top + "px;width:" + w + "px;" +
      "background:#18191d;color:#f2f3f5;border:1px solid rgba(255,255,255,0.16);border-radius:12px;" +
      "box-shadow:0 18px 48px rgba(0,0,0,0.45);padding:10px;font:13px/1.35 -apple-system,BlinkMacSystemFont,system-ui,sans-serif;";

    const head = document.createElement("div");
    head.style.cssText = "display:flex;justify-content:space-between;font-size:11px;color:#989da8;margin-bottom:7px;";
    const code = document.createElement("code");
    code.textContent = shortSel(el) || el.tagName.toLowerCase();
    code.style.cssText = "font-family:ui-monospace,monospace;background:rgba(255,255,255,0.08);padding:1px 6px;border-radius:5px;max-width:220px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;";
    const escHint = document.createElement("span");
    escHint.textContent = "World · esc";
    head.appendChild(code);
    head.appendChild(escHint);

    const form = document.createElement("form");
    form.style.cssText = "display:flex;gap:6px;";
    const input = document.createElement("input");
    input.type = "text";
    input.placeholder = "Mod this element or ask agent…";
    input.style.cssText = "flex:1;min-width:0;height:30px;padding:0 9px;border-radius:7px;border:1px solid rgba(255,255,255,0.15);background:#111214;color:#f2f3f5;font:inherit;outline:none;";
    const btn = document.createElement("button");
    btn.type = "submit";
    btn.textContent = "Ask";
    btn.style.cssText = "height:30px;padding:0 11px;border:0;border-radius:7px;background:#007aff;color:#fff;font:500 12px/1 inherit;cursor:pointer;";
    form.appendChild(input);
    form.appendChild(btn);
    pop.appendChild(head);
    pop.appendChild(form);
    document.documentElement.appendChild(pop);
    worldPop = pop;
    input.focus();

    form.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const prompt = input.value.trim();
      if (!prompt) return;
      btn.disabled = true;
      btn.textContent = "…";
      await chrome.runtime.sendMessage({
        type: "WORLD_ASK_PI",
        prompt,
        kind: "browser_inspect_element",
        context: {
          element: {
            tag: el.tagName.toLowerCase(),
            selector: shortSel(el),
            text: (el.innerText || "").trim().slice(0, 180),
            outerHTML: (el.outerHTML || "").slice(0, 320),
          },
        },
      }).catch(() => {});
      closeWorldPop();
    });

    input.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") { ev.preventDefault(); closeWorldPop(); }
    });
  }

  document.addEventListener("click", (e) => {
    if (worldPop && !(e.target && e.target.closest && e.target.closest("#__world_ext_pop"))) {
      closeWorldPop();
      if (!e.altKey || !e.shiftKey) return;
    }
    // ⌥+⇧+Click on external web pages (so normal Option+Click browser behaviors like link download stay intact)
    if (!(e.altKey && e.shiftKey)) return;
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (!el || (el.closest && el.closest("#__world_ext_pop"))) return;
    e.preventDefault();
    e.stopPropagation();
    openWorldPop(el, e.clientX, e.clientY);
  }, true);

  // Notify service worker that this tab is ready (triggers applyModsToTab directly for THIS tab)
  chrome.runtime.sendMessage({ type: "WORLD_TAB_READY" }).catch(() => {});
})();
