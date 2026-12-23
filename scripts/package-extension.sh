#!/usr/bin/env bash
set -euo pipefail

# Package browser-extension/ into a clean zip ready for Chrome Web Store upload
# or local unpacked installation.
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
EXT_DIR="$ROOT_DIR/browser-extension"
OUT_DIR="${1:-$ROOT_DIR/dist}"

VERSION="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$EXT_DIR/manifest.json")"
mkdir -p "$OUT_DIR"
OUT_ZIP="$OUT_DIR/world-browser-extension-v${VERSION}.zip"
rm -f "$OUT_ZIP"

(
  cd "$EXT_DIR"
  zip -r -q "$OUT_ZIP" . \
    -x "*.DS_Store" "__MACOSX/*" "*.map" ".git/*"
)

echo "Packaged: $OUT_ZIP"
