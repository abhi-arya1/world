#!/usr/bin/env bash
# Sign a macOS binary or .app bundle with stable identity resolution:
#   1. Explicit $CODESIGN_IDENTITY (e.g. "Developer ID Application: Name (TEAMID)")
#   2. Auto-detected "Developer ID Application:" cert in keychain
#   3. Local Keychain "World Local Dev" cert (created by scripts/setup-local-cert.sh)
#   4. Fallback: ad-hoc (-) with stable identifier
#
# IMPORTANT: Only attach entitlements + Hardened Runtime for real Apple Developer ID
# certs. Attaching entitlements to self-signed or ad-hoc binaries causes AMFI SIGKILL
# ("quit unexpectedly") on macOS Sequoia/Tahoe.
set -euo pipefail

TARGET="${1:?Usage: sign-macos.sh <binary-or-app> [identifier]}"
IDENTIFIER="${2:-}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ENTITLEMENTS="${WORLD_ENTITLEMENTS:-$SCRIPT_DIR/entitlements.plist}"

[ "$(uname -s)" = "Darwin" ] || { echo "sign-macos.sh: macOS only" >&2; exit 1; }

resolve_identity() {
  if [ -n "${CODESIGN_IDENTITY:-}" ]; then
    echo "$CODESIGN_IDENTITY"
    return
  fi
  local dev_id
  dev_id="$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n1 || true)"
  if [ -n "$dev_id" ]; then
    echo "$dev_id"
    return
  fi
  local local_name="${WORLD_LOCAL_CERT_NAME:-World Local Dev}"
  if security find-identity -v -p codesigning 2>/dev/null | grep -Fq "\"$local_name\""; then
    echo "$local_name"
    return
  fi
  echo "-"
}

# Strip macOS quarantine / provenance xattrs before signing (prevents taskgated SIGKILL)
xattr -dr com.apple.quarantine "$TARGET" 2>/dev/null || true
xattr -dr com.apple.provenance "$TARGET" 2>/dev/null || true

IDENTITY="$(resolve_identity)"
COMMON_ARGS=(--force --sign "$IDENTITY")

# Developer ID gets Hardened Runtime + timestamps + entitlements.
# Local self-signed / ad-hoc MUST NOT embed entitlements (AMFI kills self-signed binaries with entitlements).
if [[ "$IDENTITY" == Developer\ ID\ Application:* ]]; then
  COMMON_ARGS+=(--options runtime --timestamp)
  if [ -f "$ENTITLEMENTS" ]; then
    COMMON_ARGS+=(--entitlements "$ENTITLEMENTS")
  fi
fi

if [ -d "$TARGET" ] && [[ "$TARGET" == *.app ]]; then
  # Sign auxiliary helpers inside Contents/MacOS inside-out before sealing the bundle
  # (Apple recommends inside-out signing over --deep for Hardened Runtime & notarization).
  MAIN_EXEC="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$TARGET/Contents/Info.plist" 2>/dev/null || echo world)"
  if [ -d "$TARGET/Contents/MacOS" ]; then
    for bin in "$TARGET/Contents/MacOS"/*; do
      [ -f "$bin" ] || continue
      base="$(basename "$bin")"
      if [ "$base" = "$MAIN_EXEC" ]; then
        continue
      fi
      codesign "${COMMON_ARGS[@]}" --identifier "${IDENTIFIER:-dev.abhia.world}.${base}" "$bin"
    done
  fi
  ARGS=("${COMMON_ARGS[@]}")
  if [ -n "$IDENTIFIER" ]; then
    ARGS+=(--identifier "$IDENTIFIER")
  fi
  codesign "${ARGS[@]}" "$TARGET"
else
  ARGS=("${COMMON_ARGS[@]}")
  if [ -n "$IDENTIFIER" ]; then
    ARGS+=(--identifier "$IDENTIFIER")
  fi
  codesign "${ARGS[@]}" "$TARGET"
fi
codesign --verify --verbose=1 "$TARGET" 2>&1 | head -n 3 || true

if [ "$IDENTITY" = "-" ]; then
  echo "Signed (ad-hoc): $TARGET"
else
  echo "Signed ($IDENTITY): $TARGET"
fi

# Optional notarization when Developer ID + credentials are present
if [[ "$IDENTITY" == Developer\ ID\ Application:* ]] && [ "${WORLD_NOTARIZE:-0}" = "1" ]; then
  TMP_ZIP="$(mktemp -d)/notarize.zip"
  trap 'rm -rf "$(dirname "$TMP_ZIP")"' EXIT
  ditto -c -k --keepParent "$TARGET" "$TMP_ZIP"
  if [ -n "${APPLE_NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$TMP_ZIP" --keychain-profile "$APPLE_NOTARY_PROFILE" --wait
  elif [ -n "${ASC_KEY_PATH:-}" ] && [ -n "${ASC_KEY_ID:-}" ] && [ -n "${ASC_ISSUER_ID:-}" ]; then
    xcrun notarytool submit "$TMP_ZIP" \
      --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" --wait
  elif [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ]; then
    xcrun notarytool submit "$TMP_ZIP" \
      --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_SPECIFIC_PASSWORD" --wait
  else
    echo "WORLD_NOTARIZE=1 set, but no notary credentials found" >&2
    exit 1
  fi
  if [ -d "$TARGET" ]; then
    xcrun stapler staple "$TARGET"
  fi
  echo "Notarized: $TARGET"
fi
