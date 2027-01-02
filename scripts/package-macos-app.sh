#!/usr/bin/env bash
# Assemble a headless macOS World.app bundle wrapping the native `world` and
# optional `world-tsnet` binaries so macOS TCC (Accessibility, Screen Recording,
# Full Disk Access) attributes all permissions to a single permanent app identity
# ("World", bundle ID dev.abhia.world) visible in /Applications/World.app.
#
# Usage:
#   ./scripts/package-macos-app.sh <world-bin> <out-app-dir> [world-tsnet-bin] [version]
set -euo pipefail

WORLD_BIN="${1:?Usage: package-macos-app.sh <world-bin> <out-app-dir> [world-tsnet-bin] [version]}"
OUT_APP="${2:?Usage: package-macos-app.sh <world-bin> <out-app-dir> [world-tsnet-bin] [version]}"
TSNET_BIN="${3:-}"
VERSION="${4:-}"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

[ -f "$WORLD_BIN" ] || { echo "ERROR: world binary not found: $WORLD_BIN" >&2; exit 1; }

if [ -z "$VERSION" ]; then
  VERSION="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' "$REPO_ROOT/Cargo.toml" 2>/dev/null || echo "0.0.0")"
fi
VERSION="${VERSION#v}"

rm -rf "$OUT_APP"
mkdir -p "$OUT_APP/Contents/MacOS" "$OUT_APP/Contents/Resources"

cp "$WORLD_BIN" "$OUT_APP/Contents/MacOS/world"
chmod 755 "$OUT_APP/Contents/MacOS/world"

if [ -n "$TSNET_BIN" ] && [ -f "$TSNET_BIN" ]; then
  cp "$TSNET_BIN" "$OUT_APP/Contents/MacOS/world-tsnet"
  chmod 755 "$OUT_APP/Contents/MacOS/world-tsnet"
fi

# Generate AppIcon.icns from site/public/icon.png when running on macOS with sips + iconutil
ICON_SRC="$REPO_ROOT/site/public/icon.png"
if [ "$(uname -s)" = "Darwin" ] && [ -f "$ICON_SRC" ] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  TMP_ICONSET="$(mktemp -d)/AppIcon.iconset"
  mkdir -p "$TMP_ICONSET"
  trap 'rm -rf "$(dirname "$TMP_ICONSET")"' EXIT
  for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$ICON_SRC" --out "$TMP_ICONSET/icon_${sz}x${sz}.png" >/dev/null 2>&1 || true
    sz2=$((sz * 2))
    if [ "$sz2" -le 512 ]; then
      sips -z "$sz2" "$sz2" "$ICON_SRC" --out "$TMP_ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null 2>&1 || true
    else
      cp "$ICON_SRC" "$TMP_ICONSET/icon_${sz}x${sz}@2x.png" 2>/dev/null || true
    fi
  done
  iconutil -c icns "$TMP_ICONSET" -o "$OUT_APP/Contents/Resources/AppIcon.icns" 2>/dev/null || true
fi

ICON_KEY=""
if [ -f "$OUT_APP/Contents/Resources/AppIcon.icns" ]; then
  ICON_KEY="    <key>CFBundleIconFile</key>
    <string>AppIcon</string>"
fi

cat > "$OUT_APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>world</string>
    <key>CFBundleIdentifier</key>
    <string>dev.abhia.world</string>
    <key>CFBundleName</key>
    <string>World</string>
    <key>CFBundleDisplayName</key>
    <string>World</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
${ICON_KEY}
    <key>NSAccessibilityUsageDescription</key>
    <string>World uses Accessibility to inspect windows and perform clicks and typing on your behalf.</string>
    <key>NSScreenCaptureUsageDescription</key>
    <string>World uses Screen Recording to capture screenshots and stream virtual displays.</string>
    <key>NSAppleEventsUsageDescription</key>
    <string>World uses Automation to control apps when requested by you or your agents.</string>
</dict>
</plist>
PLIST

echo "Packaged macOS bundle: $OUT_APP (v$VERSION, CFBundleIdentifier=dev.abhia.world)"
