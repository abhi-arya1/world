#!/usr/bin/env bash
# World release cutter — bumps Cargo.toml/Cargo.lock, validates changelog, runs guardrails, tags & pushes.
# Usage: ./scripts/cut-release.sh <version> [--dry-run]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION=""
DRY_RUN=0
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=1 ;;
    -h|--help) echo "Usage: ./scripts/cut-release.sh <version> [--dry-run]"; exit 0 ;;
    *) VERSION="${arg#v}" ;;
  esac
done

[[ -n "$VERSION" ]] || { echo "ERROR: Missing <version>" >&2; exit 2; }
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || { echo "ERROR: Invalid semver '$VERSION'" >&2; exit 2; }

TAG="v${VERSION}"
CHANGELOG="site/src/content/docs/docs/changelog.mdx"

if (( DRY_RUN == 0 )) && [[ -n "$(git status --porcelain)" ]]; then
  echo "ERROR: Working tree is not clean." >&2
  exit 1
fi
if git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null 2>&1; then
  echo "ERROR: Tag '${TAG}' already exists." >&2
  exit 1
fi

changelog_section="$(awk -v ver="## ${TAG}" '
  $0 == ver { found = 1; next }
  found && /^## v/ { exit }
  found { print }
' "$CHANGELOG")"
[[ -n "$changelog_section" ]] || { echo "ERROR: Missing '## ${TAG}' in $CHANGELOG" >&2; exit 1; }

if (( DRY_RUN == 0 )); then
  python3 - "$VERSION" <<'PY'
import pathlib, re, sys
p = pathlib.Path("Cargo.toml")
out, n = re.subn(r'^version\s*=\s*"[^"]+"', f'version = "{sys.argv[1]}"', p.read_text(), count=1, flags=re.M)
assert n == 1
p.write_text(out)
PY
  cargo update --workspace --offline >/dev/null 2>&1 || cargo metadata --format-version 1 >/dev/null
fi

./scripts/guardrails.sh
cargo clippy --locked --all-targets -- -D warnings
if command -v bun >/dev/null 2>&1 && [[ -d site ]]; then
  (cd site && bun run build)
fi

if (( DRY_RUN == 1 )); then
  echo "Dry run OK for ${TAG}."
else
  git add Cargo.toml Cargo.lock
  if ! git diff --cached --quiet; then
    git commit -m "chore(release): cut ${TAG}"
  fi
  git tag -a "${TAG}" -m "World ${TAG}"
  git push origin HEAD "${TAG}"
fi
