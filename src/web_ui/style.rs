pub(super) const SHELL_CSS: &str = r##"  html, body {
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
"##;
