#!/usr/bin/env bash
# World repository guardrails — fast (<5s), zero external dependencies.
# Turns architectural, mirror, version, and safety invariants into failing CI checks.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

FAIL=0
pass() { printf '  [PASS] %s
' "$1"; }
fail() { printf '  [FAIL] %s
' "$1" >&2; FAIL=1; }

echo "Running World repository guardrails..."

# ---------------------------------------------------------------------------
# 1. File-length cap (800 LOC) with ratcheting allowlist
# ---------------------------------------------------------------------------
MAX_LOC=800
ALLOWLIST="scripts/file-length-allowlist.txt"

if [[ ! -f "$ALLOWLIST" ]]; then
  fail "Missing $ALLOWLIST"
else
  declare -A ALLOWED_LOC=()
  while IFS= read -r line; do
    line="${line%%#*}"
    [[ -z "${line//[[:space:]]/}" ]] && continue
    read -r rel_path cap <<< "$line"
    if [[ -z "${rel_path:-}" || -z "${cap:-}" || ! "$cap" =~ ^[0-9]+$ ]]; then
      fail "Malformed allowlist entry in $ALLOWLIST: '$line'"
      continue
    fi
    ALLOWED_LOC["$rel_path"]="$cap"
  done < "$ALLOWLIST"

  loc_failures=0
  while IFS= read -r -d '' file; do
    rel="${file#./}"
    loc="$(wc -l < "$rel" | tr -d ' ')"
    if [[ -n "${ALLOWED_LOC[$rel]+x}" ]]; then
      cap="${ALLOWED_LOC[$rel]}"
      if (( loc > cap )); then
        fail "Ratchet exceeded: $rel is $loc LOC (ceiling $cap in $ALLOWLIST — split the module instead of raising the cap)"
        loc_failures=1
      fi
    elif (( loc > MAX_LOC )); then
      fail "File-length cap exceeded: $rel is $loc LOC (max $MAX_LOC LOC; split into smaller modules)"
      loc_failures=1
    fi
  done < <(find src world-app/src -name '*.rs' -print0 | sort -z)

  # Ensure allowlist has no stale entries pointing to deleted files
  for rel in "${!ALLOWED_LOC[@]}"; do
    if [[ ! -f "$rel" ]]; then
      fail "Stale entry in $ALLOWLIST: $rel does not exist"
      loc_failures=1
    fi
  done

  if (( loc_failures == 0 )); then
    pass "File-length caps & ratcheting allowlist (src + world-app/src, max ${MAX_LOC} LOC)"
  fi
fi

# ---------------------------------------------------------------------------
# 2. Byte-identical mirror invariants
# ---------------------------------------------------------------------------
mirror_ok=1
if ! diff -q install.sh site/public/install.sh >/dev/null 2>&1; then
  fail "Mirror drift: install.sh and site/public/install.sh differ"
  mirror_ok=0
fi
if ! diff -q skills/world/SKILL.md site/public/SKILL.md >/dev/null 2>&1; then
  fail "Mirror drift: skills/world/SKILL.md and site/public/SKILL.md differ"
  mirror_ok=0
fi
if (( mirror_ok == 1 )); then
  pass "Mirrors byte-identical (install.sh, SKILL.md)"
fi

# ---------------------------------------------------------------------------
# 3. Version sync across CLI, Desktop app, iOS app, Browser extension & Cargo.lock
# ---------------------------------------------------------------------------
cli_ver="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' Cargo.toml)"
app_ver="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' world-app/Cargo.toml)"
ios_ver="$(awk -F'"' '/MARKETING_VERSION:/{print $2; exit}' world-ios/project.yml)"
ext_ver="$(awk -F'"' '/"version"[[:space:]]*:/{print $4; exit}' browser-extension/manifest.json)"
lock_ver="$(awk '/^\[\[package\]\]/{p=0} /^name = "world"$/{p=1} p && /^version =/{gsub(/"/, "", $3); print $3; exit}' Cargo.lock)"

if [[ -z "$cli_ver" || -z "$app_ver" || -z "$ios_ver" || -z "$ext_ver" || -z "$lock_ver" ]]; then
  fail "Could not parse version strings (cli='$cli_ver', world-app='$app_ver', world-ios='$ios_ver', ext='$ext_ver', lock='$lock_ver')"
elif [[ "$cli_ver" != "$app_ver" || "$cli_ver" != "$ios_ver" || "$cli_ver" != "$ext_ver" || "$cli_ver" != "$lock_ver" ]]; then
  fail "Version mismatch: Cargo.toml=$cli_ver, world-app/Cargo.toml=$app_ver, world-ios/project.yml=$ios_ver, browser-extension/manifest.json=$ext_ver, Cargo.lock=$lock_ver"
else
  pass "Version sync ($cli_ver across Cargo.toml, Cargo.lock, world-app, world-ios, browser-extension)"
fi

# ---------------------------------------------------------------------------
# 3b. Plain-English changelog invariant for current version
# ---------------------------------------------------------------------------
CHANGELOG="site/src/content/docs/docs/changelog.mdx"
if [[ ! -f "$CHANGELOG" ]]; then
  fail "Missing $CHANGELOG"
elif [[ -n "$cli_ver" ]]; then
  section="$(awk -v ver="## v${cli_ver}" '
    $0 == ver { found = 1; next }
    found && /^## v/ { exit }
    found { print }
  ' "$CHANGELOG")"
  if [[ -z "$section" ]]; then
    fail "Changelog missing '## v${cli_ver}' heading in $CHANGELOG"
  else
    bullets="$(printf '%s\n' "$section" | grep -cE '^[[:space:]]*-[[:space:]]+' || true)"
    placeholders="$(printf '%s\n' "$section" | grep -E '\b(TODO|TBD)\b' || true)"
    if (( bullets < 2 )); then
      fail "Changelog section '## v${cli_ver}' in $CHANGELOG needs at least 2 bullet items (found $bullets)"
    elif [[ -n "$placeholders" ]]; then
      fail "Changelog section '## v${cli_ver}' in $CHANGELOG contains TODO/TBD placeholders:"$'\n'"$placeholders"
    else
      pass "Changelog has '## v${cli_ver}' section ($bullets bullets, no TODO/TBD)"
    fi
  fi
fi

# ---------------------------------------------------------------------------
# 4. No .unwrap() in non-test code in modular src/cli/ files
# ---------------------------------------------------------------------------
if [[ -d src/cli ]]; then
  unwrap_hits=""
  while IFS= read -r -d '' cli_file; do
    hits="$(awk '
      /^#\[cfg\(test\)\]/ { in_test = 1 }
      !in_test && /\.unwrap\(\)/ { printf "%s:%d:%s\n", FILENAME, NR, $0 }
    ' "$cli_file")"
    if [[ -n "$hits" ]]; then
      unwrap_hits+="$hits"$'\n'
    fi
  done < <(find src/cli -name '*.rs' -print0 | sort -z)
  if [[ -n "$unwrap_hits" ]]; then
    fail "Disallowed .unwrap() in non-test src/cli/ (return anyhow::Result instead):"$'\n'"$unwrap_hits"
  else
    pass "No .unwrap() in non-test src/cli/"
  fi
fi

# ---------------------------------------------------------------------------
# 5. Shell syntax check on release/install scripts
# ---------------------------------------------------------------------------
shell_ok=1
for sh_file in install.sh scripts/guardrails.sh scripts/cut-release.sh world-app/bundle-mac.sh; do
  if [[ -f "$sh_file" ]]; then
    if ! bash -n "$sh_file" 2>/dev/null; then
      fail "Shell syntax error in $sh_file"
      shell_ok=0
    fi
  fi
done
if (( shell_ok == 1 )); then
  pass "Shell syntax valid (install.sh, scripts/guardrails.sh, scripts/cut-release.sh, world-app/bundle-mac.sh)"
fi

# ---------------------------------------------------------------------------
# 5b. Browser extension JS syntax check (when node is available)
# ---------------------------------------------------------------------------
if command -v node >/dev/null 2>&1 && [[ -d browser-extension ]]; then
  js_ok=1
  js_count=0
  for js_file in browser-extension/*.js; do
    [[ -f "$js_file" ]] || continue
    js_count=$((js_count + 1))
    if ! node --check "$js_file" 2>/dev/null; then
      fail "JavaScript syntax error in $js_file"
      js_ok=0
    fi
  done
  if (( js_ok == 1 && js_count > 0 )); then
    pass "Browser extension JS syntax valid ($js_count files)"
  fi
fi

# ---------------------------------------------------------------------------
# 6. No scattered config/state paths outside ~/.world/ (except migration note)
# ---------------------------------------------------------------------------
scatter_hits="$(grep -rnE '\.(config|local/share)/world' src/ | grep -v 'src/config.rs:' || true)"
if [[ -n "$scatter_hits" ]]; then
  fail "Runtime state must live under ~/.world/ only:"$'\n'"$scatter_hits"
else
  pass "Runtime state contained under ~/.world/"
fi

# ---------------------------------------------------------------------------
# 7. Anti-bloat cap on AGENTS.md & SKILL.md (unhobbled harness rule)
# ---------------------------------------------------------------------------
agents_loc="$(wc -l < AGENTS.md | tr -d ' ')"
if (( agents_loc > 150 )); then
  fail "AGENTS.md is $agents_loc LOC (max 150 — keep rules in guardrails/tests, not prose walls)"
else
  pass "AGENTS.md concise ($agents_loc/150 LOC — unhobbled harness)"
fi

# ---------------------------------------------------------------------------
# 8. No raw secret/token literals in tracked source or docs
# ---------------------------------------------------------------------------
secret_hits="$(grep -rnE --exclude-dir=target --exclude-dir=node_modules --exclude-dir=dist '(sk-ant-[A-Za-z0-9_-]{20,}|ghp_[A-Za-z0-9]{20,}|tskey-[a-z]+-[A-Za-z0-9]{10,}|-----BEGIN (EC |RSA |OPENSSH )?PRIVATE KEY-----[[:space:]]*[A-Za-z0-9+/=]{16,})' src/ world-app/ world-ios/ browser-extension/ site/ scripts/ 2>/dev/null || true)"
if [[ -n "$secret_hits" ]]; then
  fail "Potential raw secret/private key literal in repo:"$'
'"$secret_hits"
else
  pass "No raw secret or private key literals in tracked sources"
fi

# ---------------------------------------------------------------------------
# 9. Architecture import boundaries (shift-left: prevent layer inversion)
# ---------------------------------------------------------------------------
boundary_hits=""
if [[ -d src/cli ]]; then
  cli_srv="$(grep -rnE 'crate::server|super::server' src/cli/ 2>/dev/null || true)"
  if [[ -n "$cli_srv" ]]; then
    boundary_hits+="src/cli/ must not import crate::server (use Client HTTP/Unix IPC instead):"$'\n'"$cli_srv"$'\n'
  fi
fi
if [[ -d src/platform ]]; then
  plat_srv="$(grep -rnE 'crate::(server|cli)\b' src/platform/ 2>/dev/null || true)"
  if [[ -n "$plat_srv" ]]; then
    boundary_hits+="src/platform/ must not import crate::server or crate::cli (keep OS drivers pure):"$'\n'"$plat_srv"$'\n'
  fi
fi
if [[ -n "$boundary_hits" ]]; then
  fail "Architecture boundary violation:"$'\n'"$boundary_hits"
else
  pass "Architecture import boundaries clean (cli ↛ server, platform ↛ server/cli)"
fi

# ---------------------------------------------------------------------------
# 10. Push/activity curl invocations must pass JSON via stdin (@-), never argv
# ---------------------------------------------------------------------------
argv_push_hits=""
for f in src/push_delivery.rs src/activities.rs; do
  if [[ -f "$f" ]]; then
    h="$(grep -nE '"-d"|"--data"|"--data-raw"' "$f" || true)"
    if [[ -n "$h" ]]; then
      argv_push_hits+="$f:$h"$'\n'
    fi
  fi
done
if [[ -n "$argv_push_hits" ]]; then
  fail "Push curl must use --data-binary @- on stdin (never pass JSON/tokens in argv):"$'\n'"$argv_push_hits"
else
  pass "Push & Live Activity curl calls use stdin (@-), never argv"
fi

# ---------------------------------------------------------------------------
# 11. Performance & idle-resource hygiene invariants (shift-left)
# ---------------------------------------------------------------------------
perf_hits=""
if [[ -f browser-extension/background.js ]]; then
  submin_alarms="$(grep -nE 'periodInMinutes[[:space:]]*:[[:space:]]*(0?\.[0-9]+|0([[:space:]]*[,}]))' browser-extension/background.js || true)"
  if [[ -n "$submin_alarms" ]]; then
    perf_hits+="browser-extension/background.js must not use sub-minute chrome.alarms (use >= 1 min; MV3 clamps/thrashes otherwise):"$'\n'"$submin_alarms"$'\n'
  fi
fi
if [[ -f src/mods.rs ]]; then
  mods_sub="$(grep -nE 'bus\.subscribe\(' src/mods.rs || true)"
  if [[ -n "$mods_sub" ]]; then
    perf_hits+="src/mods.rs must use bus.subscribe_internal() instead of bus.subscribe() (avoid keeping the 120ms OS event watcher awake at 0 external listeners):"$'\n'"$mods_sub"$'\n'
  fi
fi
if [[ -n "$perf_hits" ]]; then
  fail "Performance & idle-resource hygiene violation:"$'\n'"$perf_hits"
else
  pass "Performance & idle-resource hygiene clean (no sub-minute alarms, mods uses subscribe_internal)"
fi

if (( FAIL != 0 )); then
  echo "Guardrails FAILED." >&2
  exit 1
fi

echo "All guardrails passed."
