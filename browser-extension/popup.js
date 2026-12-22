const statusDot = document.getElementById("statusDot");
const statusText = document.getElementById("statusText");
const tabHost = document.getElementById("tabHost");
const listEl = document.getElementById("list");
const feedbackEl = document.getElementById("feedback");
const intentForm = document.getElementById("intentForm");
const intentInput = document.getElementById("intentInput");
const intentBtn = document.getElementById("intentBtn");
const captureBtn = document.getElementById("captureBtn");
const reloadBtn = document.getElementById("reloadBtn");
const openWorldBtn = document.getElementById("openWorldBtn");

function renderCaptureBtn(cap) {
  if (!captureBtn) return;
  if (cap?.paused) {
    captureBtn.textContent = "APIs: Paused";
    captureBtn.style.color = "var(--text-tertiary)";
  } else {
    captureBtn.textContent = "● APIs: Auto";
    captureBtn.style.color = "var(--live)";
  }
}

let feedbackTimer = null;
let showOtherSites = false;

function showFeedback(msg) {
  feedbackEl.textContent = msg;
  feedbackEl.classList.add("show");
  clearTimeout(feedbackTimer);
  feedbackTimer = setTimeout(() => feedbackEl.classList.remove("show"), 2200);
}

function hostOf(url) {
  try {
    return new URL(url).hostname;
  } catch {
    return "";
  }
}

function updateSubmitState() {
  intentBtn.classList.toggle("ready", intentInput.value.trim().length > 0);
}

async function openWorld() {
  const cfg = await fetch(chrome.runtime.getURL("config.json"))
    .then((r) => (r.ok ? r.json() : {}))
    .catch(() => ({}));

  let url = "http://127.0.0.1:47832/";
  if (cfg.dashboardUrl) {
    url = cfg.dashboardUrl;
  } else if (cfg.relayUrl) {
    url = cfg.relayUrl.replace(/\/$/, "") + "/";
  } else if (cfg.bridgeUrl && cfg.bridgeToken) {
    url = cfg.bridgeUrl.replace(/\/$/, "") + "/?token=" + encodeURIComponent(cfg.bridgeToken);
  }
  chrome.tabs.create({ url });
}

function renderModRow(m, showActiveTag) {
  const row = document.createElement("div");
  row.className = "mod-row";

  const meta = document.createElement("div");
  meta.className = "mod-meta";

  const name = document.createElement("div");
  name.className = "mod-name";
  name.textContent = m.name || m.id;

  const sub = document.createElement("div");
  sub.className = "mod-sub";
  const pattern = (m.urls || []).join(", ") || "All sites";
  if (showActiveTag && m.matchesTab) {
    const activeTag = document.createElement("span");
    activeTag.className = "mod-active-tag";
    activeTag.textContent = "Active";
    sub.appendChild(activeTag);
    sub.appendChild(document.createTextNode(" · " + pattern));
  } else {
    sub.textContent = pattern;
  }

  meta.appendChild(name);
  meta.appendChild(sub);

  const sw = document.createElement("button");
  sw.type = "button";
  sw.role = "switch";
  sw.setAttribute("aria-checked", String(Boolean(m.enabled)));
  sw.className = "switch" + (m.enabled ? " on" : "");
  sw.title = m.enabled ? "Disable" : "Enable";
  sw.onclick = async () => {
    await chrome.runtime.sendMessage({ type: "WORLD_TOGGLE_MOD", modId: m.id });
    showFeedback((m.enabled ? "Disabled " : "Enabled ") + (m.name || m.id));
    await render();
  };

  row.appendChild(meta);
  row.appendChild(sw);
  return row;
}

async function render() {
  const st = await chrome.runtime.sendMessage({ type: "WORLD_GET_STATE" });
  renderCaptureBtn(st?.capture);
  const mods = st?.mods || [];
  const d = st?.diagnostics || {};
  const activeTab = st?.activeTab || null;
  const host = activeTab?.url ? hostOf(activeTab.url) : "";

  tabHost.textContent = host;

  const daemonOk = Boolean(d.lastSyncAt && !d.lastError);
  const relayOk = Boolean(d.relayConnected);
  if (daemonOk && relayOk) {
    statusDot.className = "status-dot live";
    statusText.textContent = "Live";
  } else if (daemonOk || relayOk) {
    statusDot.className = "status-dot warn";
    statusText.textContent = daemonOk ? "Local" : "Relay";
  } else {
    statusDot.className = "status-dot";
    statusText.textContent = "Offline";
  }

  listEl.innerHTML = "";
  const matching = mods.filter((m) => Boolean(m.matchesTab));
  const others = mods.filter((m) => !m.matchesTab);

  if (matching.length > 0) {
    for (const m of matching) {
      listEl.appendChild(renderModRow(m, true));
    }
  } else {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = host ? "No mods for " + host : "No mods for this page";
    listEl.appendChild(empty);
  }

  if (others.length > 0) {
    const toggle = document.createElement("button");
    toggle.type = "button";
    toggle.className = "other-toggle";
    toggle.textContent = (showOtherSites ? "Hide " : "Other sites (") + others.length + (showOtherSites ? " other" : ")");
    toggle.onclick = () => {
      showOtherSites = !showOtherSites;
      render();
    };
    listEl.appendChild(toggle);

    if (showOtherSites) {
      const wrap = document.createElement("div");
      wrap.className = "other-list";
      for (const m of others) {
        wrap.appendChild(renderModRow(m, false));
      }
      listEl.appendChild(wrap);
    }
  }
}

intentInput.addEventListener("input", updateSubmitState);

intentForm.onsubmit = async (e) => {
  e.preventDefault();
  const prompt = intentInput.value.trim();
  if (!prompt) return;
  intentBtn.disabled = true;
  const res = await chrome.runtime.sendMessage({ type: "WORLD_ASK_PI", prompt });
  intentBtn.disabled = false;
  intentInput.value = "";
  updateSubmitState();
  showFeedback(res?.ok ? "Intent sent" : "Intent queued locally");
};

captureBtn.onclick = async () => {
  const res = await chrome.runtime.sendMessage({ type: "WORLD_CAPTURE_TOGGLE" });
  if (res?.ok) {
    renderCaptureBtn({ recording: res.recording, paused: res.paused });
    showFeedback(res.paused ? "Auto API capture paused" : "Auto API capture active");
  }
};

reloadBtn.onclick = async () => {
  const res = await chrome.runtime.sendMessage({ type: "WORLD_SYNC" });
  showFeedback(res?.ok ? "Reloaded " + res.count + " mod" + (res.count === 1 ? "" : "s") : "Daemon unreachable");
  await render();
};

openWorldBtn.onclick = openWorld;

updateSubmitState();
render();
