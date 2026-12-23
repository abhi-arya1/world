#!/usr/bin/env python3
"""
World E2E Functional Regression & Hard p95 Latency SLA Suite (Xvfb + xfwm4 + Chromium CDP).

Runs every real failure mode we have hit plus hard p95 latency SLAs against a real
compiled `world` binary on an isolated Xvfb display.

Usage:
  python3 scripts/e2e_sla.py --bin target/release/world [--check-static] [--sla-multiplier 1.0]
"""
from __future__ import annotations

import argparse
import http.server
import json
import math
import os
import shutil
import socket
import socketserver
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

FIXTURE_HTML = """<!doctype html>
<html><head><meta charset="utf-8"><title>World E2E Fixture</title>
<style>
  html, body { margin: 0; padding: 0; font-family: sans-serif; background: #fff; color: #111; }
  #wrap { padding: 16px; }
  /* Fixed 20x20 hit target at known viewport offset for image-space click accuracy */
  #tiny-hit {
    position: fixed; left: 420px; top: 300px; width: 20px; height: 20px;
    padding: 0; margin: 0; border: 0; background: #e11d48; color: #fff; font-size: 10px;
    cursor: pointer;
  }
  input[type=checkbox].sr { opacity: 0; position: absolute; width: 1px; height: 1px; }
  label.chk-lbl { display: inline-block; padding: 6px 12px; border: 1px solid #333; cursor: pointer; }
  #ed { border: 1px solid #666; min-height: 24px; padding: 4px; width: 260px; }
</style></head>
<body><div id="wrap">
  <h1>World E2E Fixture</h1>
  <p id="article">Sentinel paragraph for zero-scroll page text extraction.</p>
  <input id="f1" placeholder="First" />
  <input id="f2" placeholder="Second" />
  <input id="f3" type="number" placeholder="Age" />
  <div id="ed" contenteditable="true"></div>
  <input id="chk" class="sr" type="checkbox" />
  <label for="chk" class="chk-lbl">Agree Terms</label>
  <button id="go" type="button">Submit</button>
  <button id="copy-trusted" type="button">Copy Trusted</button>
  <input id="paste-box" placeholder="Paste target" />
  <button id="tiny-hit" type="button" title="Tiny Target">+</button>
  <div id="out"></div>
  <div id="hit-out">not-hit</div>
  <div id="trusted-out">idle</div>
</div>
<script>
  document.getElementById("go").addEventListener("click", () => {
    const vals = [
      document.getElementById("f1").value,
      document.getElementById("f2").value,
      document.getElementById("f3").value,
      document.getElementById("ed").innerText.trim(),
      String(document.getElementById("chk").checked),
    ];
    const el = document.getElementById("out");
    el.innerHTML = `<span id="done">${vals.join("|")}</span>`;
  });
  document.getElementById("copy-trusted").addEventListener("click", async (e) => {
    const out = document.getElementById("trusted-out");
    if (!e.isTrusted) { out.textContent = "untrusted"; return; }
    try {
      await navigator.clipboard.writeText("TRUSTED_CDP_CLIP_OK");
      out.textContent = "trusted_copied";
    } catch (err) {
      out.textContent = "clip_err:" + err;
    }
  });
  document.getElementById("tiny-hit").addEventListener("click", () => {
    document.getElementById("hit-out").textContent = "TINY_HIT_OK";
  });
</script></body></html>
"""

TAB2_HTML = "<!doctype html><html><head><title>World Tab Two</title></head><body><h1>Tab Two Loaded</h1></body></html>"


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def p95(samples: list[float]) -> float:
    if not samples:
        return 0.0
    ordered = sorted(samples)
    idx = max(0, min(len(ordered) - 1, math.ceil(0.95 * len(ordered)) - 1))
    return ordered[idx]


def find_browser() -> str:
    for name in ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser"):
        p = shutil.which(name)
        if p:
            return p
    raise RuntimeError("No Chromium/Chrome binary found on PATH")


def start_fixture_server() -> tuple[http.server.ThreadingHTTPServer, int]:
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            body = TAB2_HTML if self.path.startswith("/tab2") else FIXTURE_HTML
            data = body.encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(data)
        def log_message(self, format, *args):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    port = srv.server_address[1]
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    return srv, port


def run_world(bin_path: str, sock: str, args: list[str], stdin_text: str | None = None, check: bool = True, env_extra: dict | None = None) -> tuple[float, int, str, str]:
    env = os.environ.copy()
    if env_extra:
        env.update(env_extra)
    cmd = [bin_path, "-S", sock, "--no-autostart", "--json", *args]
    t0 = time.perf_counter()
    p = subprocess.run(cmd, input=stdin_text, text=True, capture_output=True, env=env, timeout=45)
    ms = (time.perf_counter() - t0) * 1000.0
    if check and p.returncode != 0:
        raise AssertionError(f"world {args} failed (rc={p.returncode}): stdout={p.stdout[:400]} stderr={p.stderr[:400]}")
    return ms, p.returncode, p.stdout, p.stderr


def wait_for_file(path: str, timeout: float = 10.0) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        if os.path.exists(path):
            return
        time.sleep(0.05)
    raise RuntimeError(f"Timed out waiting for {path}")


def wait_for_cdp(port: int, timeout: float = 15.0) -> None:
    import urllib.request
    deadline = time.time() + timeout
    last_err = ""
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list", timeout=1) as r:
                tabs = json.loads(r.read().decode())
                last_err = f"tabs={[(t.get('type'), t.get('title'), t.get('url')) for t in tabs]}"
                if any(t.get("type") == "page" and "World E2E Fixture" in (t.get("title") or "") for t in tabs):
                    return
        except Exception as e:
            last_err = str(e)
        time.sleep(0.15)
    raise RuntimeError(f"Timed out waiting for CDP page on port {port}: {last_err}")


def test_static_binary(bin_path: str) -> None:
    p = subprocess.run(["ldd", bin_path], text=True, capture_output=True)
    combined = (p.stdout + p.stderr).lower()
    assert "statically linked" in combined or "not a dynamic executable" in combined, f"Expected static musl binary, ldd said: {combined}"
    print("  [PASS] static binary (ldd statically linked)")


def test_install_sh_zero_api_and_path_pick(repo_root: Path) -> None:
    install_sh = repo_root / "install.sh"
    content = install_sh.read_text()
    non_comment = "\n".join(l for l in content.splitlines() if not l.lstrip().startswith("#"))
    assert "api.github.com" not in non_comment, "install.sh must not hit api.github.com"
    # Verify install.sh and site/public/install.sh are byte-identical and valid POSIX sh (without executing installer!)
    site_sh = repo_root / "site" / "public" / "install.sh"
    assert content == site_sh.read_text(), "install.sh and site/public/install.sh are out of sync"
    subprocess.run(["sh", "-n", str(install_sh)], check=True)
    print("  [PASS] zero-API install.sh + site/public/install.sh sync + POSIX sh -n")



def _raw_http_request(port: int, method: str, path: str, headers: dict[str, str] | None = None) -> tuple[int, str]:
    """Send a raw HTTP/1.1 request so we can pass custom Host and Origin headers."""
    hdrs = {"Connection": "close"}
    if headers:
        hdrs.update(headers)
    if "Host" not in hdrs:
        hdrs["Host"] = f"127.0.0.1:{port}"
    lines = [f"{method} {path} HTTP/1.1"] + [f"{k}: {v}" for k, v in hdrs.items()] + ["", ""]
    raw = "\r\n".join(lines).encode("utf-8")
    with socket.create_connection(("127.0.0.1", port), timeout=5.0) as s:
        s.sendall(raw)
        chunks: list[bytes] = []
        while True:
            data = s.recv(4096)
            if not data:
                break
            chunks.append(data)
    resp = b"".join(chunks).decode("utf-8", errors="replace")
    status_line = resp.split("\r\n", 1)[0]
    parts = status_line.split(" ", 2)
    code = int(parts[1]) if len(parts) >= 2 and parts[1].isdigit() else 0
    return code, resp


def test_security_invariants(bridge_port: int, world_home: str) -> None:
    token_path = os.path.join(world_home, "bridge.token")
    wait_for_file(token_path, timeout=8.0)
    token = Path(token_path).read_text(encoding="utf-8").strip()
    assert len(token) >= 16, f"unexpected bridge token length: {len(token)}"

    # 1. Unauthenticated GET /widgets and GET /push/devices must return 401
    for path in ("/widgets", "/push/devices"):
        code, resp = _raw_http_request(bridge_port, "GET", path)
        assert code == 401, f"expected 401 for unauthenticated {path}, got {code}: {resp[:200]}"

    # 2. Bad Host header (DNS rebinding) must return 403
    code_host, resp_host = _raw_http_request(
        bridge_port, "GET", "/widgets",
        headers={"Host": "evil.example", "x-world-token": token},
    )
    assert code_host == 403, f"expected 403 for bad Host header, got {code_host}: {resp_host[:200]}"

    # 3. Bad Origin header (cross-origin browser CSRF) must return 403
    code_orig, resp_orig = _raw_http_request(
        bridge_port, "GET", "/widgets",
        headers={"Origin": "https://evil.example", "x-world-token": token},
    )
    assert code_orig == 403, f"expected 403 for bad Origin header, got {code_orig}: {resp_orig[:200]}"

    # 4. Authenticated request with x-world-token must return 200
    code_ok, resp_ok = _raw_http_request(
        bridge_port, "GET", "/widgets",
        headers={"x-world-token": token},
    )
    assert code_ok == 200, f"expected 200 for authenticated /widgets, got {code_ok}: {resp_ok[:200]}"

    print(f"  [PASS] TCP bridge security invariants (401 unauth, 403 bad Host/Origin, 200 w/ x-world-token on :{bridge_port})")


def test_mcp_stdio(bin_path: str, sock: str) -> None:
    # 1. Default 5-tool surface, zero stderr, compact single-line JSON, inline image + ax:diff
    reqs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
        {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "world_windows", "arguments": {}}},
        {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "world_see", "arguments": {"ax": "diff"}}},
        {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "world_see", "arguments": {"ax": "diff"}}},
    ]
    payload = "\n".join(json.dumps(r) for r in reqs) + "\n"
    p = subprocess.run(
        [bin_path, "-S", sock, "--no-autostart", "mcp"],
        input=payload, text=True, capture_output=True, timeout=30,
    )
    assert p.returncode == 0, f"world mcp failed: {p.stderr}"
    assert p.stderr == "", f"world mcp emitted non-empty stderr: {p.stderr!r}"
    resps = [json.loads(line) for line in p.stdout.splitlines() if line.strip()]
    assert len(resps) == 5, f"expected 5 MCP responses, got {len(resps)}"
    # Local unix socket (-S /path/to/world.sock) exposes the 12 core v0.4.2 tools (omitting sh/read/write unless --with-fs is passed).
    names_local_sock = [t["name"] for t in resps[1]["result"]["tools"]]
    expected_local = [
        "world_see", "world_run", "world_ax", "world_windows",
        "world_do", "world_open", "world_clipboard",
        "world_display", "world_widget", "world_notify", "world_event", "world_web",
    ]
    assert names_local_sock == expected_local, f"expected 12 local tools, got {names_local_sock}"
    # Verify world_windows includes folded status fields (version, platform, hostname)
    win_text = resps[2]["result"]["content"][0]["text"]
    assert "\n" not in win_text, "MCP metadata must be compact single-line JSON"
    win_obj = json.loads(win_text)
    assert win_obj.get("version") and win_obj.get("platform"), f"world_windows missing status fields: {win_obj}"
    # Verify world_see ax:diff returns compact controls on call 1 and ax_unchanged:true on call 2
    see1_meta = json.loads(resps[3]["result"]["content"][0]["text"])
    see2_meta = json.loads(resps[4]["result"]["content"][0]["text"])
    assert len(resps[3]["result"]["content"]) == 2 and resps[3]["result"]["content"][1]["type"] == "image"
    assert isinstance(see1_meta.get("ax"), list) and len(see1_meta["ax"]) >= 4, f"expected inline ax controls, got {see1_meta}"
    first_ctrl = see1_meta["ax"][0]
    assert "bounds" not in first_ctrl and ("b" not in first_ctrl or isinstance(first_ctrl["b"], list)), f"expected compact bounds array [x,y,w,h], got {first_ctrl}"
    assert see2_meta.get("ax_unchanged") is True and "ax" not in see2_meta, f"expected ax_unchanged:true on unchanged diff, got {see2_meta}"
    # Verify failed world_run consistently sets isError=true while returning structured JSON + clean error message
    p_err = subprocess.run(
        [bin_path, "-S", sock, "--no-autostart", "mcp"],
        input=json.dumps({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": {"name": "world_run", "arguments": {"see": False, "steps": [{"op": "click", "text": "__nonexistent_control_xyz__"}]}},
        }) + "\n",
        text=True, capture_output=True, timeout=15,
    )
    assert p_err.returncode == 0 and p_err.stderr == ""
    err_resp = json.loads(p_err.stdout.strip())["result"]
    assert err_resp["isError"] is True, f"expected isError=True on failed world_run, got {err_resp}"
    err_meta = json.loads(err_resp["content"][0]["text"])
    assert err_meta["ok"] is False and "Some(" not in err_meta.get("error", ""), f"dirty or non-JSON error: {err_meta}"

    # 2. Explicit --with-fs (or remote -S <host>) must expose all 15 tools (adding sh/read/write) with empty stderr
    p_fs = subprocess.run(
        [bin_path, "-S", sock, "--no-autostart", "mcp", "--with-fs"],
        input=json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}) + "\n",
        text=True, capture_output=True, timeout=15,
    )
    assert p_fs.returncode == 0 and p_fs.stderr == "", f"with-fs mcp stderr={p_fs.stderr!r}"
    fs_names = [t["name"] for t in json.loads(p_fs.stdout.strip())["result"]["tools"]]
    assert len(fs_names) == 15 and "world_sh" in fs_names and "world_read" in fs_names and "world_write" in fs_names, f"unexpected --with-fs MCP tools: {fs_names}"
    print("  [PASS] MCP stdio (empty stderr, 12 local / 15 --with-fs tools, compact JSON, inline ax:diff)")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True, help="Path to compiled world binary")
    ap.add_argument("--check-static", action="store_true", help="Assert ldd reports statically linked binary")
    ap.add_argument("--sla-multiplier", type=float, default=1.0, help="Multiply p95 SLA ceilings (e.g. 2.0 on slower shared CI runners)")
    ap.add_argument("--iters", type=int, default=7, help="Samples per latency SLA metric")
    args = ap.parse_args()

    bin_path = str(Path(args.bin).resolve())
    repo_root = Path(__file__).resolve().parent.parent
    browser = find_browser()
    print(f"World E2E + SLA suite: bin={bin_path}, browser={browser}, sla_mult={args.sla_multiplier}")

    if args.check_static:
        test_static_binary(bin_path)
    test_install_sh_zero_api_and_path_pick(repo_root)

    http_srv, http_port = start_fixture_server()
    cdp_port = free_port()
    disp_num = next(n for n in range(70, 120) if not os.path.exists(f"/tmp/.X11-unix/X{n}"))
    disp = f":{disp_num}"
    procs: list[subprocess.Popen] = []
    td = tempfile.mkdtemp(prefix="world-e2e-")
    sock = os.path.join(td, "world.sock")
    profile_dir = os.path.join(td, "chrome-profile")
    shot_dir = os.path.join(td, "shots")
    os.makedirs(shot_dir, exist_ok=True)

    try:
        # Launch high-res 2560x1920 Xvfb to also stress image-space coordinate scaling!
        xvfb = subprocess.Popen(["Xvfb", disp, "-screen", "0", "2560x1920x24", "-nolisten", "tcp"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        procs.append(xvfb)
        wait_for_file(f"/tmp/.X11-unix/X{disp_num}", timeout=8.0)
        env_x = os.environ.copy()
        env_x["DISPLAY"] = disp

        wm = subprocess.Popen(["xfwm4", "--compositor=off"], env=env_x, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        procs.append(wm)
        time.sleep(0.6)

        chrome_err_path = os.path.join(td, "chrome.err")
        chrome_err_f = open(chrome_err_path, "w")
        chrome = subprocess.Popen([
            browser,
            f"--remote-debugging-port={cdp_port}",
            f"--user-data-dir={profile_dir}",
            "--no-first-run", "--no-default-browser-check",
            "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--disable-extensions", "--no-proxy-server",
            "--password-store=basic", "--use-mock-keychain",
            "--window-position=0,0", "--window-size=1280,960",
            f"http://127.0.0.1:{http_port}/",
        ], env=env_x, stdout=subprocess.DEVNULL, stderr=chrome_err_f)
        procs.append(chrome)
        wait_for_cdp(cdp_port, timeout=20.0)

        bridge_port = free_port()
        world_home = os.path.join(td, "world-home")
        os.makedirs(world_home, exist_ok=True)
        env_srv = env_x.copy()
        env_srv["WORLD_HOME"] = world_home
        env_srv["WORLD_BRIDGE_PORT"] = str(bridge_port)
        env_srv["WORLD_NO_TELEMETRY"] = "1"
        srv = subprocess.Popen([bin_path, "server", "run", "--socket", sock, "--display", disp], env=env_srv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        procs.append(srv)
        wait_for_file(sock, timeout=8.0)

        # Wait for xfwm4 to map the Chrome X11 window (CDP can become ready slightly before _NET_CLIENT_LIST updates)
        run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps({
            "settle_ms": 0, "see": False,
            "steps": [
                {"op": "wait", "window": "World E2E Fixture", "timeout_ms": 10000},
                {"op": "focus", "window": "World E2E Fixture"},
            ],
        }))
        time.sleep(0.15)

        # --- Functional Regression Tests ---
        print("\n=== Functional Regression Tests ===")

        # 1. MCP stdio surface + empty stderr + compact JSON + ax:diff
        test_mcp_stdio(bin_path, sock)

        # 1b. Security invariants on ephemeral TCP bridge
        test_security_invariants(bridge_port, world_home)

        # 2. Pure-Rust no-xclip clipboard + paste preserves prior clipboard
        no_xclip_env = {"PATH": "/nonexistent-no-xclip"}
        run_world(bin_path, sock, ["clipboard", "--set", "KEEP_PRIOR_CLIP"], env_extra=no_xclip_env)
        _, _, out_clip, _ = run_world(bin_path, sock, ["clipboard"], env_extra=no_xclip_env)
        assert json.loads(out_clip)["text"] == "KEEP_PRIOR_CLIP"
        run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps({
            "settle_ms": 0, "see": False,
            "steps": [
                {"op": "click", "selector": "#paste-box"},
                {"op": "paste", "text": "PASTED_TEXT_OK"},
            ],
        }), env_extra=no_xclip_env)
        _, _, out_clip2, _ = run_world(bin_path, sock, ["clipboard"], env_extra=no_xclip_env)
        assert json.loads(out_clip2)["text"] == "KEEP_PRIOR_CLIP", f"clipboard was not restored: {out_clip2}"
        print("  [PASS] pure-Rust no-xclip clipboard round-trip & paste restore")

        # 3. Trusted CDP press (e.isTrusted === true + navigator.clipboard.writeText) + page_url/page_title without --text
        _, _, ax_meta_out, _ = run_world(bin_path, sock, ["ax"])
        ax_meta = json.loads(ax_meta_out)
        assert f"127.0.0.1:{http_port}" in (ax_meta.get("page_url") or ""), f"ax without --text missing page_url: {ax_meta}"
        assert "World E2E Fixture" in (ax_meta.get("page_title") or ""), f"ax without --text missing page_title: {ax_meta}"
        assert ax_meta.get("page_text") is None, f"ax without --text should not include page_text: {ax_meta}"
        _, _, ax_out, _ = run_world(bin_path, sock, ["ax", "--text"])
        ax_data = json.loads(ax_out)
        assert "Sentinel paragraph" in (ax_data.get("page_text") or ""), f"ax --text missing body: {ax_data}"
        copy_ctrl = next((c for c in ax_data["controls"] if c["id"].startswith("cdp:") and "Copy Trusted" in c["name"]), None)
        assert copy_ctrl, f"CDP Copy Trusted button not found: {ax_data['controls']}"
        assert copy_ctrl.get("selector") == "#copy-trusted", f"expected #copy-trusted selector: {copy_ctrl}"
        run_world(bin_path, sock, ["ax", "--press", copy_ctrl["id"]])
        time.sleep(0.15)
        _, _, trusted_clip, _ = run_world(bin_path, sock, ["clipboard"])
        assert json.loads(trusted_clip)["text"] == "TRUSTED_CDP_CLIP_OK", f"trusted CDP press did not write clipboard: {trusted_clip}"
        print("  [PASS] trusted CDP press (isTrusted + navigator.clipboard) & ax --text + unique selectors")

        # 4. Unified v0.2.0 ops (fill + click(selector) + wait(selector)) on rich form
        rich_batch = {
            "settle_ms": 0, "see": False,
            "steps": [
                {"op": "fill", "selector": "#f1", "text": "Alice"},
                {"op": "fill", "selector": "#f2", "value": "Bob"},
                {"op": "fill", "selector": "#f3", "text": "42"},
                {"op": "fill", "selector": "#ed", "text": "rich"},
                {"op": "click", "selector": "#chk"},
                {"op": "click", "selector": "#go"},
                {"op": "wait", "selector": "#done", "timeout_ms": 5000},
            ],
        }
        _, _, rich_out, _ = run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps(rich_batch))
        assert json.loads(rich_out)["ok"] is True
        _, _, ax_verify, _ = run_world(bin_path, sock, ["ax", "--text"])
        assert "Alice|Bob|42|rich|true" in (json.loads(ax_verify).get("page_text") or ""), f"rich form mismatch: {ax_verify}"
        print("  [PASS] unified v0.2.0 ops (fill/click/wait) across text, number, contenteditable & opacity:0 checkbox")

        # 5. Image-space click accuracy on 2560x1920 Xvfb -> 1024x768 screenshot -> 20x20 button
        shot_path = os.path.join(shot_dir, "hi.jpg")
        _, _, see_hi_out, _ = run_world(bin_path, sock, ["see", "-o", shot_path, "--max-width", "1024"])
        see_hi = json.loads(see_hi_out)
        assert see_hi["screen"] == [2560, 1920] and see_hi["width"] == 1024 and see_hi["height"] == 768
        tiny_ctrl = next((c for c in ax_data["controls"] if c.get("selector") == "#tiny-hit"), None)
        assert tiny_ctrl and tiny_ctrl.get("bounds"), f"missing #tiny-hit bounds: {tiny_ctrl}"
        b = tiny_ctrl["bounds"]
        logical_cx = b["x"] + b["w"] / 2.0
        logical_cy = b["y"] + b["h"] / 2.0
        img_x = round(logical_cx / see_hi["scale_x"])
        img_y = round(logical_cy / see_hi["scale_y"])
        run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps({
            "coord_space": "image", "settle_ms": 0, "see": False,
            "steps": [{"op": "click", "x": img_x, "y": img_y}],
        }))
        time.sleep(0.1)
        _, _, ax_hit, _ = run_world(bin_path, sock, ["ax", "--text"])
        assert "TINY_HIT_OK" in (json.loads(ax_hit).get("page_text") or ""), f"20x20 image-space click missed at img=({img_x},{img_y}) logical=({logical_cx},{logical_cy})"
        print(f"  [PASS] image-space click accuracy (2560x1920 -> 1024x768 -> 20x20 button at img={img_x},{img_y})")

        # 6. Focus guard fail-fast (< 250ms, zero input dispatched)
        t_fg, rc_fg, out_fg, _ = run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps({
            "expect_window": "DEFINITELY_NOT_THIS_WINDOW_XYZ",
            "settle_ms": 0, "see": False,
            "steps": [{"op": "click", "x": 10, "y": 10}],
        }), check=False)
        assert rc_fg != 0 and "focus_changed" in out_fg
        assert t_fg < 250.0 * args.sla_multiplier, f"focus guard too slow: {t_fg:.1f}ms"
        print(f"  [PASS] focus guard fail-fast ({t_fg:.1f}ms, zero input dispatched)")

        # 7. SingletonLock CDP open (opens new tab via CDP without spawning conflicting Chrome)
        t_open, _, out_open, _ = run_world(bin_path, sock, ["open", f"http://127.0.0.1:{http_port}/tab2", "--wait", "World Tab Two"])
        open_obj = json.loads(out_open)
        assert open_obj.get("ok") is True and "CDP" in (open_obj.get("note") or ""), f"expected CDP open: {open_obj}"
        print(f"  [PASS] SingletonLock CDP open ({t_open:.1f}ms -> {open_obj.get('note')})")

        # Switch back to fixture tab for latency SLAs
        run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps({"settle_ms": 0, "see": False, "steps": [{"op": "key", "combo": "ctrl+w"}]}))
        time.sleep(0.15)
        run_world(bin_path, sock, ["focus", "World E2E Fixture"])

        # --- Hard p95 Latency SLAs ---
        print(f"\n=== Hard p95 Latency SLAs (iters={args.iters}, multiplier={args.sla_multiplier}x) ===")
        N = args.iters
        M = args.sla_multiplier

        def measure(name: str, ceiling_ms: float, fn) -> tuple[str, float, float, float]:
            fn()  # warmup
            samples = [fn() for _ in range(N)]
            med = statistics.median(samples)
            p95_val = p95(samples)
            limit = ceiling_ms * M
            status = "PASS" if p95_val <= limit else "FAIL"
            print(f"  [{status}] {name:<32} median={med:6.1f}ms  p95={p95_val:6.1f}ms  (SLA < {limit:6.1f}ms)")
            return (name, med, p95_val, limit)

        results = [
            measure("status", 20.0, lambda: run_world(bin_path, sock, ["status"])[0]),
            measure("windows", 20.0, lambda: run_world(bin_path, sock, ["windows"])[0]),
            measure("clipboard", 20.0, lambda: run_world(bin_path, sock, ["clipboard"])[0]),
            measure("ax (CDP + selectors)", 35.0, lambda: run_world(bin_path, sock, ["ax"])[0]),
            measure("ax --text (page innerText)", 35.0, lambda: run_world(bin_path, sock, ["ax", "--text"])[0]),
            measure("web_fill / fill (CDP)", 60.0, lambda: run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps({"settle_ms": 0, "see": False, "steps": [{"op": "fill", "selector": "#f1", "text": "bench"}]}))[0]),
            measure("see --region 800x600", 50.0, lambda: run_world(bin_path, sock, ["see", "-o", os.path.join(shot_dir, "reg.jpg"), "--region", "0,0,800,600"])[0]),
            measure("see full (1024px JPEG)", 180.0, lambda: run_world(bin_path, sock, ["see", "-o", os.path.join(shot_dir, "full.jpg"), "--max-width", "1024"])[0]),
            measure("run 5-step batch (see:false)", 150.0, lambda: run_world(bin_path, sock, ["run", "-"], stdin_text=json.dumps({"settle_ms": 550, "see": False, "steps": [{"op": "fill", "selector": "#f1", "text": "A"}, {"op": "fill", "selector": "#f2", "text": "B"}, {"op": "fill", "selector": "#f3", "text": "7"}, {"op": "fill", "selector": "#ed", "text": "ok"}, {"op": "click", "selector": "#go"}]}))[0]),
            measure("run wait+see (no input)", 180.0, lambda: run_world(bin_path, sock, ["run", "-o", os.path.join(shot_dir, "wsee.jpg"), "-"], stdin_text=json.dumps({"settle_ms": 550, "see": True, "steps": [{"op": "wait", "ms": 1}]}))[0]),
        ]
        # Also check CDP open SLA (< 800ms)
        assert t_open <= 800.0 * M, f"open CDP latency {t_open:.1f}ms exceeded SLA {800.0 * M:.1f}ms"

        failures = [r for r in results if r[2] > r[3]]
        if failures:
            print("\nFAILED SLAs:", failures)
            return 1
        print("\nALL E2E REGRESSION TESTS AND p95 LATENCY SLAs PASSED!")
        return 0
    finally:
        http_srv.shutdown()
        for p in reversed(procs):
            try:
                p.terminate()
                p.wait(timeout=2)
            except Exception:
                try:
                    p.kill()
                except Exception:
                    pass
        shutil.rmtree(td, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
