#!/usr/bin/env bash
# Build and bundle World.app (Rune GPU host) for macOS.
#
# Usage:
#   ./world-app/bundle-mac.sh                     # build + install to /Applications/World.app
#   ./world-app/bundle-mac.sh --out dist/World.app --version 0.4.0 --dmg dist/World-v0.4.0-darwin-arm64.dmg
#
# Environment:
#   CODESIGN_IDENTITY          Explicit codesign identity (default: auto-detect Developer ID -> World Local Dev -> ad-hoc)
#   WORLD_NOTARIZE=1           Notarize & staple the .app (and .dmg if built) when Developer ID + notary creds are present
#   CARGO_TARGET               Optional cargo --target (e.g. aarch64-apple-darwin or x86_64-apple-darwin)
#   WORLD_APP_BIN              Optional pre-built World binary path (skips cargo build)
set -euo pipefail

ORIG_DIR="$(pwd)"
APP_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_DIR="$(cd "$APP_DIR/.." && pwd)"

OUT_APP="/Applications/World.app"
DMG_OUT=""
ZIP_OUT=""
VERSION=""
BUNDLE_ID="dev.abhia.world.desktop"
NO_BUILD=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out) OUT_APP="$2"; shift 2 ;;
    --dmg) DMG_OUT="$2"; shift 2 ;;
    --zip) ZIP_OUT="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --bundle-id) BUNDLE_ID="$2"; shift 2 ;;
    --no-build) NO_BUILD=1; shift ;;
    -h|--help)
      sed -n '2,15p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

if [ -z "$VERSION" ]; then
  VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$APP_DIR/Cargo.toml" | head -n1)"
  VERSION="${VERSION#v}"
fi
SHORT_VERSION="${VERSION#v}"
BUILD_NUMBER="${GITHUB_RUN_NUMBER:-1}"

BIN="${WORLD_APP_BIN:-}"
if [ -z "$BIN" ]; then
  if [ "$NO_BUILD" = "0" ]; then
    echo "Building World (Rune) release binary..."
    (cd "$APP_DIR" && if [ -n "${CARGO_TARGET:-}" ]; then rustup target add "$CARGO_TARGET" >/dev/null 2>&1 || true; cargo build --release --locked --target "$CARGO_TARGET"; else cargo build --release --locked; fi)
    if [ -n "${CARGO_TARGET:-}" ]; then
      BIN="$APP_DIR/target/$CARGO_TARGET/release/World"
    else
      BIN="$APP_DIR/target/release/World"
    fi
  else
    BIN="$APP_DIR/target/release/World"
  fi
fi

if [ ! -f "$BIN" ]; then
  echo "Error: World binary not found at $BIN" >&2
  exit 1
fi

echo "Bundling $OUT_APP (v$SHORT_VERSION, build $BUILD_NUMBER)..."
mkdir -p "$(dirname "$OUT_APP")"
rm -rf "$OUT_APP"
mkdir -p "$OUT_APP/Contents/MacOS" "$OUT_APP/Contents/Resources"
cp "$BIN" "$OUT_APP/Contents/MacOS/World"
chmod 755 "$OUT_APP/Contents/MacOS/World"

# Optional target cleanup for disk-constrained environments (off by default so rust-cache can persist target/)
if [ "${WORLD_CLEAN_TARGET:-0}" = "1" ] && [ -d "$APP_DIR/target" ]; then
  rm -rf "$APP_DIR/target"
fi

# Generate AppIcon.icns from assets/AppIcon.png using sips + iconutil (macOS)
ICON_PNG="$APP_DIR/assets/AppIcon.png"
if [ -f "$ICON_PNG" ] && command -v iconutil >/dev/null 2>&1 && command -v sips >/dev/null 2>&1; then
  ICONSET="$(mktemp -d)/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$ICON_PNG" --out "$ICONSET/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z "$sz2" "$sz2" "$ICON_PNG" --out "$ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$OUT_APP/Contents/Resources/AppIcon.icns"
  rm -rf "$(dirname "$ICONSET")"
fi

cat > "$OUT_APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>World</string>
    <key>CFBundleIdentifier</key>
    <string>$BUNDLE_ID</string>
    <key>CFBundleName</key>
    <string>World</string>
    <key>CFBundleDisplayName</key>
    <string>World</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleVersion</key>
    <string>$BUILD_NUMBER</string>
    <key>CFBundleShortVersionString</key>
    <string>$SHORT_VERSION</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
    <key>NSAccessibilityUsageDescription</key>
    <string>World uses Accessibility to let agents inspect and interact with native windows on your behalf.</string>
    <key>NSScreenCaptureUsageDescription</key>
    <string>World uses Screen Recording to stream isolated displays and show visual previews.</string>
</dict>
</plist>
EOF

# Sign with scripts/sign-macos.sh (Developer ID -> World Local Dev -> ad-hoc).
# If we're also creating a DMG and WORLD_NOTARIZE=1, defer notarization until after DMG creation
# or notarize the app directly if no DMG is requested.
APP_NOTARIZE="${WORLD_NOTARIZE:-0}"
if [ -n "$DMG_OUT" ]; then
  APP_NOTARIZE="0"
fi
WORLD_NOTARIZE="$APP_NOTARIZE" "$REPO_DIR/scripts/sign-macos.sh" "$OUT_APP" "$BUNDLE_ID"

if [ -n "$ZIP_OUT" ]; then
  mkdir -p "$(dirname "$ZIP_OUT")"
  rm -f "$ZIP_OUT"
  ditto -c -k --keepParent "$OUT_APP" "$ZIP_OUT"
  echo "Packaged ZIP: $ZIP_OUT"
fi

if [ -n "$DMG_OUT" ]; then
  mkdir -p "$(dirname "$DMG_OUT")"
  rm -f "$DMG_OUT"
  DMG_STAGE="$(mktemp -d)"
  trap 'rm -rf "$DMG_STAGE"' EXIT
  cp -R "$OUT_APP" "$DMG_STAGE/World.app"
  ln -s /Applications "$DMG_STAGE/Applications"
  hdiutil create -volname "World" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG_OUT" >/dev/null
  echo "Packaged DMG: $DMG_OUT"

  # Sign & notarize the DMG when Developer ID identity is available
  IDENTITY="${CODESIGN_IDENTITY:-}"
  if [ -z "$IDENTITY" ]; then
    IDENTITY="$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n1 || true)"
  fi
  if [[ "$IDENTITY" == Developer\ ID\ Application:* ]]; then
    codesign --force --timestamp --sign "$IDENTITY" "$DMG_OUT"
    if [ "${WORLD_NOTARIZE:-0}" = "1" ]; then
      if [ -n "${APPLE_NOTARY_PROFILE:-}" ]; then
        xcrun notarytool submit "$DMG_OUT" --keychain-profile "$APPLE_NOTARY_PROFILE" --wait
      elif [ -n "${ASC_KEY_PATH:-}" ] && [ -n "${ASC_KEY_ID:-}" ] && [ -n "${ASC_ISSUER_ID:-}" ]; then
        xcrun notarytool submit "$DMG_OUT" \
          --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" --wait
      elif [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ]; then
        xcrun notarytool submit "$DMG_OUT" \
          --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_SPECIFIC_PASSWORD" --wait
      else
        echo "WORLD_NOTARIZE=1 set, but no notary credentials found" >&2
        exit 1
      fi
      xcrun stapler staple "$DMG_OUT"
      echo "Notarized & stapled DMG: $DMG_OUT"
    fi
  fi
fi

echo "Done: $OUT_APP"
