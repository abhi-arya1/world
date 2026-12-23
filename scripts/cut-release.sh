#!/usr/bin/env bash
# World release cutter — bumps versions in lockstep, enforces plain-English changelog,
# runs local preflight checks, and tags/pushes (or prints hybrid Mac upload commands).
#
# Usage:
#   ./scripts/cut-release.sh <version> [--dry-run] [--hybrid-mac]
#
# Example:
#   ./scripts/cut-release.sh 0.5.0 --dry-run --hybrid-mac
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

usage() {
  cat <<'EOF'
Usage: ./scripts/cut-release.sh <version> [--dry-run] [--hybrid-mac]

Arguments:
  <version>      Semver without leading 'v' (e.g. 0.5.0 or 0.5.0-rc.1)
  --dry-run      Validate & show exact bump/git/tag commands without mutating files or git
  --hybrid-mac   Print local Mac World.app build, codesign verification, and gh release upload commands
EOF
}

VERSION=""
DRY_RUN=0
HYBRID_MAC=0

for arg in "$@"; do
  case "$arg" in
    --dry-run)    DRY_RUN=1 ;;
    --hybrid-mac) HYBRID_MAC=1 ;;
    -h|--help)    usage; exit 0 ;;
    -*)           echo "ERROR: Unknown flag '$arg'" >&2; usage >&2; exit 2 ;;
    *)
      if [[ -z "$VERSION" ]]; then
        VERSION="${arg#v}"
      else
        echo "ERROR: Unexpected extra argument '$arg'" >&2
        usage >&2
        exit 2
      fi
      ;;
  esac
done

if [[ -z "$VERSION" ]]; then
  echo "ERROR: Missing <version> argument." >&2
  usage >&2
  exit 2
fi

if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "ERROR: Invalid semver '$VERSION' (expected X.Y.Z or X.Y.Z-prerelease)." >&2
  exit 2
fi

TAG="v${VERSION}"
CHANGELOG="site/src/content/docs/docs/changelog.mdx"

echo "==> Preparing World release ${TAG} (dry_run=${DRY_RUN}, hybrid_mac=${HYBRID_MAC})"

# 1. Require clean git working tree (unless --dry-run)
if [[ -n "$(git status --porcelain)" ]]; then
  if (( DRY_RUN == 1 )); then
    echo "  [WARN] Working tree has uncommitted changes (continuing because --dry-run)."
  else
    echo "ERROR: Git working tree is not clean. Commit or stash changes before cutting ${TAG}." >&2
    git status --short >&2
    exit 1
  fi
fi

# 2. Check tag does not already exist
if git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null 2>&1; then
  echo "ERROR: Git tag '${TAG}' already exists locally." >&2
  exit 1
fi

# 3. Verify plain-English changelog section exists for ## v<version>
if [[ ! -f "$CHANGELOG" ]]; then
  echo "ERROR: Missing $CHANGELOG" >&2
  exit 1
fi
changelog_section="$(awk -v ver="## ${TAG}" '
  $0 == ver { found = 1; next }
  found && /^## v/ { exit }
  found { print }
' "$CHANGELOG")"
if [[ -z "$changelog_section" ]]; then
  cat >&2 <<EOF
ERROR: Missing '## ${TAG}' section in ${CHANGELOG}.
Add a plain-English release notes section before cutting ${TAG}, for example:

## ${TAG}

Short one-line summary of what changed.

- **Headline improvement:** Plain-English description (no jargon).
- **Another improvement:** Plain-English description.
EOF
  exit 1
fi
bullet_count="$(printf '%s\n' "$changelog_section" | grep -cE '^[[:space:]]*-[[:space:]]+' || true)"
if (( bullet_count < 2 )); then
  echo "ERROR: Section '## ${TAG}' in ${CHANGELOG} must have at least 2 bullet items (found ${bullet_count})." >&2
  exit 1
fi
if printf '%s\n' "$changelog_section" | grep -qE '\b(TODO|TBD)\b'; then
  echo "ERROR: Section '## ${TAG}' in ${CHANGELOG} contains TODO/TBD placeholders." >&2
  exit 1
fi
echo "  [OK] Changelog '## ${TAG}' verified (${bullet_count} bullets)"

# 4. Bump versions in lockstep
if (( DRY_RUN == 1 )); then
  echo "  [DRY-RUN] Would bump version to ${VERSION} in:"
  echo "    - Cargo.toml"
  echo "    - world-app/Cargo.toml"
  echo "    - world-ios/project.yml (MARKETING_VERSION)"
  echo "    - browser-extension/manifest.json"
  echo "    - Cargo.lock (via cargo update --workspace --offline)"
else
  python3 - "$VERSION" <<'PY'
import pathlib, re, sys

ver = sys.argv[1]

def sub_once(path: str, pattern: str, repl: str) -> None:
    p = pathlib.Path(path)
    src = p.read_text(encoding="utf-8")
    out, n = re.subn(pattern, repl, src, count=1, flags=re.MULTILINE)
    if n != 1:
        raise SystemExit(f"Failed to update version in {path} (matches={n})")
    p.write_text(out, encoding="utf-8")

sub_once("Cargo.toml", r'^versions*=s*"[^"]+"', f'version = "{ver}"')
sub_once("world-app/Cargo.toml", r'^versions*=s*"[^"]+"', f'version = "{ver}"')
sub_once("world-ios/project.yml", r'^(s*MARKETING_VERSION:s*)"[^"]+"', rf'\1"{ver}"')
sub_once("browser-extension/manifest.json", r'^(s*"version"s*:s*)"[^"]+"', rf'\1"{ver}"')
PY
  cargo update --workspace --offline >/dev/null 2>&1 || cargo metadata --format-version 1 >/dev/null
  echo "  [OK] Bumped versions to ${VERSION} across Cargo.toml, Cargo.lock, world-app, world-ios, browser-extension"
fi

# 5. Local preflight checks
echo "==> Running local preflight checks..."
WORLD_NO_TELEMETRY=1 ./scripts/guardrails.sh

if command -v rustup >/dev/null 2>&1 && rustup target list --installed | grep -qx "aarch64-apple-darwin"; then
  echo "==> Checking macOS arm64 cross-compile..."
  WORLD_NO_TELEMETRY=1 cargo check --locked --target aarch64-apple-darwin
else
  echo "  [SKIP] aarch64-apple-darwin target not installed locally"
fi

echo "==> Running cargo test --locked..."
WORLD_NO_TELEMETRY=1 cargo test --locked

if command -v bun >/dev/null 2>&1 && [[ -d site ]]; then
  echo "==> Building site (Astro + docs)..."
  (cd site && bun run build)
else
  echo "  [SKIP] bun not available locally"
fi

# 6. Commit, tag, and push (or print exact commands in --dry-run)
if (( DRY_RUN == 1 )); then
  echo ""
  echo "==> Dry run complete. To execute the release:"
  echo "  ./scripts/cut-release.sh ${VERSION}$( (( HYBRID_MAC == 1 )) && echo ' --hybrid-mac' || true )"
  echo ""
  echo "Or manually:"
  echo "  git add Cargo.toml Cargo.lock world-app/Cargo.toml world-ios/project.yml browser-extension/manifest.json"
  echo "  git commit -m \"chore(release): cut ${TAG}\""
  echo "  git tag -a \"${TAG}\" -m \"World ${TAG}\""
  echo "  git push origin main \"${TAG}\""
else
  git add Cargo.toml Cargo.lock world-app/Cargo.toml world-ios/project.yml browser-extension/manifest.json
  if ! git diff --cached --quiet; then
    git commit -m "chore(release): cut ${TAG}"
  fi
  git tag -a "${TAG}" -m "World ${TAG}"
  echo ""
  echo "==> Created commit and annotated tag ${TAG}."
  echo "    Pushing to origin..."
  git push origin HEAD "${TAG}"
fi

if (( HYBRID_MAC == 1 )); then
  cat <<EOF

==> Hybrid macOS World.app instructions (run on your local Mac):
  # 1. Trigger CI without waiting for GitHub's macOS desktop runner (optional if already tagged):
  gh workflow run release.yml -f tag=${TAG} -f skip_mac_app=true -f draft=true

  # 2. Build, sign, notarize & package World.app locally on Apple Silicon:
  git fetch origin && git checkout ${TAG}
  CARGO_TARGET=aarch64-apple-darwin ./world-app/bundle-mac.sh \
    --out dist-app-arm64/World.app \
    --version ${VERSION} \
    --dmg World-${TAG}-darwin-arm64.dmg \
    --zip World-${TAG}-darwin-arm64.zip

  # 3. Verify signature & Gatekeeper assessment:
  codesign --verify --deep --strict --verbose=2 dist-app-arm64/World.app
  spctl --assess --type execute --verbose dist-app-arm64/World.app

  # 4. Upload to GitHub Release & publish:
  cp World-${TAG}-darwin-arm64.dmg World-darwin-arm64.dmg
  cp World-${TAG}-darwin-arm64.zip World-darwin-arm64.zip
  gh release upload ${TAG} \
    World-${TAG}-darwin-arm64.dmg World-darwin-arm64.dmg \
    World-${TAG}-darwin-arm64.zip World-darwin-arm64.zip \
    --clobber
  gh release edit ${TAG} --draft=false
EOF
fi
