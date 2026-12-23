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
  done < <(find src -name '*.rs' -print0 | sort -z)

  # Ensure allowlist has no stale entries pointing to deleted files
  for rel in "${!ALLOWED_LOC[@]}"; do
    if [[ ! -f "$rel" ]]; then
      fail "Stale entry in $ALLOWLIST: $rel does not exist"
      loc_failures=1
    fi
  done

  if (( loc_failures == 0 )); then
    pass "File-length caps & ratcheting allowlist (max ${MAX_LOC} LOC)"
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
# 3. Version sync across CLI/daemon, Desktop app, and iOS app
# ---------------------------------------------------------------------------
cli_ver="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' Cargo.toml)"
app_ver="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' world-app/Cargo.toml)"
ios_ver="$(awk -F'"' '/MARKETING_VERSION:/{print $2; exit}' world-ios/project.yml)"

if [[ -z "$cli_ver" || -z "$app_ver" || -z "$ios_ver" ]]; then
  fail "Could not parse version strings (cli='$cli_ver', world-app='$app_ver', world-ios='$ios_ver')"
elif [[ "$cli_ver" != "$app_ver" || "$cli_ver" != "$ios_ver" ]]; then
  fail "Version mismatch: Cargo.toml=$cli_ver, world-app/Cargo.toml=$app_ver, world-ios/project.yml=$ios_ver"
else
  pass "Version sync ($cli_ver across Cargo.toml, world-app, world-ios)"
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
for sh_file in install.sh scripts/guardrails.sh world-app/bundle-mac.sh; do
  if [[ -f "$sh_file" ]]; then
    if ! bash -n "$sh_file" 2>/dev/null; then
      fail "Shell syntax error in $sh_file"
      shell_ok=0
    fi
  fi
done
if (( shell_ok == 1 )); then
  pass "Shell syntax valid (install.sh, scripts/guardrails.sh, world-app/bundle-mac.sh)"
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

if (( FAIL != 0 )); then
  echo "Guardrails FAILED." >&2
  exit 1
fi

echo "All guardrails passed."
