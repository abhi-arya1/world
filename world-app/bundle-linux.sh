#!/usr/bin/env bash
# Package the native Linux World desktop app (Rune GPU host) into a relocatable tarball.
#
# Usage:
#   ./world-app/bundle-linux.sh [--version 0.4.0] [--arch x86_64] [--tarball world-desktop-v0.4.0-linux-x86_64.tar.gz]
#
# Environment:
#   CARGO_TARGET   Optional Rust target triple (defaults to host target).
#   SKIP_BUILD=1   Skip cargo build and use an already-built binary.

set -euo pipefail

ORIG_DIR="$(pwd)"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

VERSION=""
ARCH_SLUG=""
TARBALL=""
TAG=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --tag)     TAG="$2"; shift 2 ;;
    --arch)    ARCH_SLUG="$2"; shift 2 ;;
    --tarball) TARBALL="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,11p' "$0"
      exit 0
      ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

if [ -z "$ARCH_SLUG" ]; then
  case "$(uname -m)" in
    x86_64|amd64)  ARCH_SLUG="x86_64" ;;
    aarch64|arm64) ARCH_SLUG="arm64" ;;
    *) echo "Unsupported arch: $(uname -m)" >&2; exit 1 ;;
  esac
fi

if [ -z "$VERSION" ]; then
  VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$SCRIPT_DIR/Cargo.toml" | head -n 1)"
fi
if [ -z "$TAG" ]; then
  TAG="v${VERSION#v}"
fi

resolve_path() {
  case "$1" in
    /*) printf '%s' "$1" ;;
    *)  printf '%s/%s' "$ORIG_DIR" "$1" ;;
  esac
}

if [ -z "$TARBALL" ]; then
  TARBALL="world-desktop-${TAG}-linux-${ARCH_SLUG}.tar.gz"
fi
TARBALL_ABS="$(resolve_path "$TARBALL")"

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  echo "Building world-app (release${CARGO_TARGET:+, target=$CARGO_TARGET})..."
  if [ -n "${CARGO_TARGET:-}" ]; then
    cargo build --manifest-path "$SCRIPT_DIR/Cargo.toml" --release --locked --target "$CARGO_TARGET"
  else
    cargo build --manifest-path "$SCRIPT_DIR/Cargo.toml" --release --locked
  fi
fi

if [ -n "${CARGO_TARGET:-}" ]; then
  BIN="$SCRIPT_DIR/target/$CARGO_TARGET/release/World"
else
  BIN="$SCRIPT_DIR/target/release/World"
fi

if [ ! -x "$BIN" ]; then
  echo "Error: built binary not found at $BIN" >&2
  exit 1
fi

STAGE_ROOT="$(mktemp -d)"
trap 'rm -rf "$STAGE_ROOT"' EXIT

PKG_NAME="world-desktop-${TAG}-linux-${ARCH_SLUG}"
STAGE="$STAGE_ROOT/$PKG_NAME"
mkdir -p "$STAGE"

cp "$BIN" "$STAGE/world-desktop"
chmod 755 "$STAGE/world-desktop"
cp "$SCRIPT_DIR/assets/AppIcon.png" "$STAGE/world.png"
cp "$REPO_ROOT/LICENSE" "$REPO_ROOT/README.md" "$STAGE/"

cat > "$STAGE/world.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=World
Comment=Native computer-use & virtual display control surface
Exec=world-desktop
Icon=world
Terminal=false
Categories=Utility;Development;
StartupWMClass=World
EOF

mkdir -p "$(dirname "$TARBALL_ABS")"
tar -C "$STAGE_ROOT" -czf "$TARBALL_ABS" "$PKG_NAME"
echo "Packaged $TARBALL_ABS ($(du -h "$TARBALL_ABS" | cut -f1))"
