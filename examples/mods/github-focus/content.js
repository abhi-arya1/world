// World Mod: github-focus — sleek review bar, lockfile/noise filter, markdown ref copy, Pin to World Space, & keyboard shortcuts
// Shortcuts: Alt+C copy MD ref, Alt+P pin to World Space, Alt+N toggle noisy diffs, Alt+W toggle whitespace (?w=1)
(() => {
  const BAR_ID = "world-gh-bar";
  const NOISE_RE = /(package-lock\.json|pnpm-lock\.yaml|yarn\.lock|Cargo\.lock|poetry\.lock|go\.sum|\.snap$|\.min\.js$|\.map$|dist\/|generated\/)/i;

  function parseGitHubContext() {
    const parts = location.pathname.split("/").filter(Boolean);
    const repo = parts.length >= 2 ? parts[0] + "/" + parts[1] : "github";
    const isPR = parts[2] === "pull" && !!parts[3];
    const isIssue = parts[2] === "issues" && !!parts[3];
    const num = isPR || isIssue ? "#" + parts[3] : "";
    const titleEl = document.querySelector(".js-issue-title, .markdown-title, h1");
    const pageTitle = (titleEl ? titleEl.textContent : document.title || "").trim().replace(/\s+/g, " ");
    return { repo, isPR, isIssue, num, label: num ? repo + num : repo, pageTitle, url: location.href };
  }

  function tagNoiseDiffFiles() {
    let hidden = 0;
    const files = document.querySelectorAll(".file.js-file");
    for (const f of files) {
      const header = f.querySelector(".file-info a, [data-path]");
      const path = (header && (header.getAttribute("data-path") || header.getAttribute("title") || header.textContent)) || "";
      if (NOISE_RE.test(path)) {
        f.setAttribute("data-world-noise", "1");
        hidden++;
      }
    }
    return hidden;
  }

  function emit(kind, data) {
    window.postMessage({ __worldMod: true, type: "emit", kind, data }, "*");
  }

  function showToast(bar, msg) {
    let t = bar.querySelector(".wgh-toast");
    if (!t) {
      t = document.createElement("span");
      t.className = "wgh-toast";
      bar.appendChild(t);
    }
    t.textContent = msg;
    clearTimeout(bar._toastTimer);
    bar._toastTimer = setTimeout(() => { if (t.parentNode) t.remove(); }, 2200);
  }

  function buildBar() {
    const existing = document.getElementById(BAR_ID);
    if (existing) existing.remove();

    const ctx = parseGitHubContext();
    const noiseCount = tagNoiseDiffFiles();

    const bar = document.createElement("div");
    bar.id = BAR_ID;

    const dot = document.createElement("span");
    dot.className = "wgh-dot";
    dot.title = "World Mod Active (github-focus)";
    dot.style.cursor = "pointer";
    dot.addEventListener("click", () => bar.classList.toggle("collapsed"));

    const ref = document.createElement("span");
    ref.className = "wgh-ref wgh-hideable";
    ref.textContent = ctx.label;
    ref.title = ctx.pageTitle;

    const copyBtn = document.createElement("button");
    copyBtn.className = "wgh-hideable";
    copyBtn.textContent = "Copy Ref";
    copyBtn.title = "Copy Markdown link (Alt+C)";
    copyBtn.addEventListener("click", () => {
      const md = "[" + ctx.label + (ctx.pageTitle ? " — " + ctx.pageTitle : "") + "](" + ctx.url + ")";
      navigator.clipboard.writeText(md).then(() => showToast(bar, "Copied MD")).catch(() => showToast(bar, "Copy failed"));
    });

    const pinBtn = document.createElement("button");
    pinBtn.className = "wgh-hideable wgh-primary";
    pinBtn.textContent = "Pin to Space";
    pinBtn.title = "Pin this GitHub page to World Space (Alt+P)";
    pinBtn.addEventListener("click", () => {
      emit("browser_pin_to_space", {
        title: ctx.label + (ctx.pageTitle ? " · " + ctx.pageTitle.slice(0, 72) : ""),
        url: ctx.url,
        kind: ctx.isPR ? "pr" : "pin",
        source: "GitHub",
      });
      showToast(bar, "Pinned ✓");
    });

    bar.append(dot, ref, copyBtn, pinBtn);

    if (ctx.isPR) {
      const wsBtn = document.createElement("button");
      wsBtn.className = "wgh-hideable";
      const hasW = new URL(location.href).searchParams.get("w") === "1";
      wsBtn.textContent = hasW ? "Diff: No-WS ✓" : "Hide WS";
      wsBtn.title = "Toggle ?w=1 whitespace-free diff (Alt+W)";
      wsBtn.addEventListener("click", () => {
        const u = new URL(location.href);
        if (u.searchParams.get("w") === "1") u.searchParams.delete("w");
        else u.searchParams.set("w", "1");
        location.href = u.toString();
      });
      bar.appendChild(wsBtn);

      if (noiseCount > 0) {
        const noiseBtn = document.createElement("button");
        noiseBtn.className = "wgh-hideable";
        const updateLabel = () => {
          const on = document.documentElement.classList.contains("world-gh-clean-diff");
          noiseBtn.textContent = on ? "Show Lockfiles (" + noiseCount + ")" : "Hide Noise (" + noiseCount + ")";
        };
        updateLabel();
        noiseBtn.addEventListener("click", () => {
          document.documentElement.classList.toggle("world-gh-clean-diff");
          updateLabel();
        });
        bar.appendChild(noiseBtn);
      }

      const piBtn = document.createElement("button");
      piBtn.className = "wgh-hideable";
      piBtn.textContent = "Review w/ Pi";
      piBtn.title = "Ask Pi to review this PR";
      piBtn.addEventListener("click", () => {
        emit("pi_agent_request", {
          prompt: "Review GitHub PR " + ctx.label + " (" + ctx.url + "): summarize changes, risks, and failing checks.",
          context: "github-focus",
          ref_id: ctx.label,
        });
        showToast(bar, "Sent to Pi ✦");
      });
      bar.appendChild(piBtn);
    }

    document.documentElement.appendChild(bar);
  }

  // Keyboard shortcuts
  if (!window.__worldGhKeysBound) {
    window.__worldGhKeysBound = true;
    window.addEventListener("keydown", (e) => {
      if (!e.altKey || e.metaKey || e.ctrlKey) return;
      const bar = document.getElementById(BAR_ID);
      if (!bar) return;
      const k = e.key.toLowerCase();
      if (k === "c") {
        e.preventDefault();
        const btn = Array.from(bar.querySelectorAll("button")).find((b) => b.textContent === "Copy Ref");
        if (btn) btn.click();
      } else if (k === "p") {
        e.preventDefault();
        const btn = Array.from(bar.querySelectorAll("button")).find((b) => b.textContent === "Pin to Space");
        if (btn) btn.click();
      } else if (k === "n") {
        e.preventDefault();
        document.documentElement.classList.toggle("world-gh-clean-diff");
        showToast(bar, document.documentElement.classList.contains("world-gh-clean-diff") ? "Noise hidden" : "Noise shown");
      } else if (k === "w") {
        e.preventDefault();
        const u = new URL(location.href);
        if (u.searchParams.get("w") === "1") u.searchParams.delete("w");
        else u.searchParams.set("w", "1");
        location.href = u.toString();
      }
    });

    // Re-sync bar on GitHub Turbo SPA navigation
    document.addEventListener("turbo:load", () => setTimeout(buildBar, 120));
    window.addEventListener("popstate", () => setTimeout(buildBar, 120));
  }

  buildBar();
})();
