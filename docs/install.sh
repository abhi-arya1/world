#!/bin/sh
# Standalone installer for world (macOS & Linux).
#
# Usage:
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --version v0.1.0
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --bin-dir /usr/local/bin
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --source

set -eu
unset CDPATH

REPO="${WORLD_REPO:-abhi-arya1/world}"
VERSION="${WORLD_VERSION:-latest}"
BIN_DIR="${WORLD_BIN_DIR:-$HOME/.local/bin}"
FORCE_SOURCE=0

usage() {
  cat <<'EOF'
Install world — pure-Rust computer-use CLI & daemon for macOS and Linux.

Usage:
  install.sh [--version <tag|latest>] [--bin-dir <dir>] [--source]

Options:
  --version <tag>   Install a specific GitHub release tag (e.g. v0.1.0). Default: latest
  --bin-dir <dir>   Destination directory for the world binary. Default: ~/.local/bin
  --source          Build from source via cargo instead of downloading a release binary
  -h, --help        Show this help message
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || { echo "Error: --version requires an argument" >&2; exit 1; }
      VERSION="$2"
      shift 2
      ;;
    --bin-dir)
      [ "$#" -ge 2 ] || { echo "Error: --bin-dir requires an argument" >&2; exit 1; }
      BIN_DIR="$2"
      shift 2
      ;;
    --source)
      FORCE_SOURCE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "Error: required command '$1' not found" >&2
    exit 1
  }
}

need_cmd uname
need_cmd tar
need_cmd mktemp
need_cmd install

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL "$1" -o "$2"; }
  fetch_stdout() { curl -fsSL "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -qO "$2" "$1"; }
  fetch_stdout() { wget -qO- "$1"; }
else
  echo "Error: curl or wget is required" >&2
  exit 1
fi

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Darwin) OS_SLUG="darwin" ;;
  Linux)  OS_SLUG="linux" ;;
  *)
    echo "Error: unsupported OS '$OS' (expected macOS or Linux)" >&2
    exit 1
    ;;
esac

case "$ARCH" in
  arm64|aarch64) ARCH_SLUG="arm64" ;;
  x86_64|amd64)  ARCH_SLUG="x86_64" ;;
  *)
    echo "Error: unsupported architecture '$ARCH' (expected arm64 or x86_64)" >&2
    exit 1
    ;;
esac

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/world-install.XXXXXX")"
cleanup() { rm -rf "$TMP_DIR"; }
trap cleanup EXIT INT TERM

mkdir -p "$BIN_DIR"

resolve_version() {
  if [ "$VERSION" != "latest" ]; then
    printf '%s' "$VERSION"
    return 0
  fi
  tag="$(fetch_stdout "https://api.github.com/repos/${REPO}/releases/latest" 2>/dev/null     | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p'     | head -n 1 || true)"
  printf '%s' "$tag"
}

install_from_prebuilt() {
  tag="$1"
  [ -n "$tag" ] || return 1

  base_url="https://github.com/${REPO}/releases/download/${tag}"
  asset="world-${tag}-${OS_SLUG}-${ARCH_SLUG}.tar.gz"
  archive="$TMP_DIR/$asset"

  echo "Downloading world ${tag} (${OS_SLUG}/${ARCH_SLUG})..."
  if fetch "${base_url}/${asset}" "$archive" 2>/dev/null; then
    mkdir -p "$TMP_DIR/extract"
    tar -xzf "$archive" -C "$TMP_DIR/extract"
    bin_path="$(find "$TMP_DIR/extract" -maxdepth 3 -type f -name world | head -n 1 || true)"
    if [ -n "$bin_path" ] && [ -s "$bin_path" ]; then
      install -m 755 "$bin_path" "$BIN_DIR/world"
      return 0
    fi
  fi

  # macOS fallback: if a release ships a link kit (WorldMac-*.tar.gz), link locally with Apple CLT
  if [ "$OS_SLUG" = "darwin" ]; then
    kit_asset="world-${tag}-darwin-kit.tar.gz"
    kit_archive="$TMP_DIR/$kit_asset"
    if fetch "${base_url}/${kit_asset}" "$kit_archive" 2>/dev/null; then
      echo "Linking native macOS binary with Apple Command Line Tools..."
      mkdir -p "$TMP_DIR/kit"
      tar -xzf "$kit_archive" -C "$TMP_DIR/kit"
      kit_script="$(find "$TMP_DIR/kit" -maxdepth 3 -type f -name install.sh | head -n 1 || true)"
      if [ -n "$kit_script" ]; then
        WORLD_BIN_DIR="$BIN_DIR" sh "$kit_script"
        return 0
      fi
    fi
  fi

  return 1
}

install_from_source() {
  if ! command -v cargo >/dev/null 2>&1; then
    echo "Error: no prebuilt binary available for ${OS_SLUG}/${ARCH_SLUG} and 'cargo' is not installed." >&2
    echo "Install Rust from https://rustup.rs and re-run this script." >&2
    exit 1
  fi

  ref="$1"
  if [ -n "$ref" ] && [ "$ref" != "latest" ]; then
    src_url="https://github.com/${REPO}/archive/refs/tags/${ref}.tar.gz"
    echo "Building world ${ref} from source via cargo..."
  else
    src_url="https://github.com/${REPO}/archive/refs/heads/main.tar.gz"
    echo "Building world (main) from source via cargo..."
  fi

  fetch "$src_url" "$TMP_DIR/source.tar.gz"
  mkdir -p "$TMP_DIR/src"
  tar -xzf "$TMP_DIR/source.tar.gz" --strip-components=1 -C "$TMP_DIR/src"
  (cd "$TMP_DIR/src" && cargo build --release --locked 2>/dev/null || cargo build --release)
  install -m 755 "$TMP_DIR/src/target/release/world" "$BIN_DIR/world"
}

RESOLVED_TAG=""
INSTALLED=0

if [ "$FORCE_SOURCE" -eq 0 ]; then
  RESOLVED_TAG="$(resolve_version)"
  if [ -n "$RESOLVED_TAG" ] && install_from_prebuilt "$RESOLVED_TAG"; then
    INSTALLED=1
  fi
fi

if [ "$INSTALLED" -eq 0 ]; then
  if [ "$FORCE_SOURCE" -eq 0 ]; then
    echo "Prebuilt binary not found for ${OS_SLUG}/${ARCH_SLUG}; falling back to source build..."
  fi
  install_from_source "$RESOLVED_TAG"
fi

INSTALLED_VER="$("$BIN_DIR/world" --version 2>/dev/null || echo "world")"
echo ""
echo "Installed ${INSTALLED_VER} -> ${BIN_DIR}/world"

case ":${PATH}:" in
  *":${BIN_DIR}:"*) ;;
  *)
    echo ""
    echo "Add ${BIN_DIR} to your PATH:"
    if [ "$OS_SLUG" = "darwin" ]; then
      echo "  echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc && source ~/.zshrc"
    else
      echo "  echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.bashrc && source ~/.bashrc"
    fi
    ;;
esac

echo ""
echo "Next steps:"
echo "  On the machine to control:   world server start --tailscale"
echo "  Auto-start at login:         world server install"
echo "  From your agent machine:     world hosts discover"
