#!/bin/sh
# Standalone installer for world (macOS & Linux).
# On macOS: installs the signed headless World.app bundle into /Applications/World.app
# (or ~/Applications/World.app if /Applications isn't writable) and symlinks ~/.world/bin/world.
# On Linux: installs world and world-tsnet into ~/.world/bin.
#
# Usage:
#   curl -fsSL https://world.abhia.dev/install.sh | sh
#   curl -fsSL https://world.abhia.dev/install.sh | WORLD_VERSION=v0.6.4 sh
#   curl -fsSL https://world.abhia.dev/install.sh | sh -s -- --version v0.6.4
#   curl -fsSL https://world.abhia.dev/install.sh | sh -s -- --bin-dir /usr/local/bin
#   curl -fsSL https://world.abhia.dev/install.sh | sh -s -- --source

set -eu
unset CDPATH

REPO="${WORLD_REPO:-abhi-arya1/world}"
VERSION="${WORLD_VERSION:-latest}"
BIN_DIR="${WORLD_BIN_DIR:-}"
APP_DIR="${WORLD_APP_DIR:-}"
FORCE_SOURCE=0

usage() {
  cat <<'EOF'
Install world — minimal multi-machine computer-use CLI & daemon for macOS and Linux.

Usage:
  install.sh [--version <tag|latest>] [--bin-dir <dir>] [--app-dir <dir>] [--source]

Options:
  --version <tag>   Install a specific GitHub release tag (e.g. v0.6.4). Default: latest
  --bin-dir <dir>   Destination directory for CLI links/binaries. Default: ~/.world/bin
  --app-dir <dir>   macOS directory for World.app. Default: /Applications (fallback ~/Applications)
  --source          Build from source via cargo instead of downloading release binaries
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
    --app-dir)
      [ "$#" -ge 2 ] || { echo "Error: --app-dir requires an argument" >&2; exit 1; }
      APP_DIR="$2"
      shift 2
      ;;
    --no-app)
      # Accepted as a no-op for backward compatibility with older scripts
      shift
      ;;
    --source|--from-source)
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
  HTTP_CLIENT="curl"
  fetch() { curl -fsSL "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
  HTTP_CLIENT="wget"
  fetch() { wget -qO "$2" "$1"; }
else
  echo "Error: curl or wget is required" >&2
  exit 1
fi

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Darwin) OS_SLUG="darwin" ;;
  Linux)  OS_SLUG="linux" ;;
  *) echo "Error: unsupported OS '$OS' (expected macOS or Linux)" >&2; exit 1 ;;
esac

case "$ARCH" in
  arm64|aarch64) ARCH_SLUG="arm64" ;;
  x86_64|amd64)  ARCH_SLUG="x86_64" ;;
  *) echo "Error: unsupported architecture '$ARCH' (expected arm64 or x86_64)" >&2; exit 1 ;;
esac

if [ -z "$BIN_DIR" ]; then
  BIN_DIR="$HOME/.world/bin"
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/world-install.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM
mkdir -p "$BIN_DIR"

in_path() {
  case ":${PATH:-}:" in
    *":$1:"*) return 0 ;;
    *) return 1 ;;
  esac
}

ensure_bin_dir_in_shell_rc() {
  dir="$1"
  export_line="export PATH=\"$dir:\$PATH\""
  for rc in "$HOME/.zshrc" "$HOME/.bashrc" "$HOME/.profile"; do
    if [ -f "$rc" ] && ! grep -Fq "$dir" "$rc" 2>/dev/null; then
      printf '\n# Added by World installer\n%s\n' "$export_line" >> "$rc"
    fi
  done
}

resolve_version() {
  if [ "$VERSION" != "latest" ]; then
    case "$VERSION" in
      v*) printf '%s' "$VERSION" ;;
      [0-9]*) printf 'v%s' "$VERSION" ;;
      *) printf '%s' "$VERSION" ;;
    esac
    return 0
  fi
  latest_url="https://github.com/${REPO}/releases/latest"
  tag=""
  if [ "$HTTP_CLIENT" = "curl" ]; then
    final_url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$latest_url" 2>/dev/null || true)"
    case "$final_url" in
      */releases/tag/*) tag="${final_url##*/releases/tag/}" ;;
    esac
  fi
  printf '%s' "$tag"
}

choose_macos_app_dir() {
  if [ -n "$APP_DIR" ]; then
    mkdir -p "$APP_DIR"
    printf '%s' "$APP_DIR"
    return 0
  fi
  if [ -d "/Applications" ] && [ -w "/Applications" ]; then
    printf '/Applications'
    return 0
  fi
  mkdir -p "$HOME/Applications"
  printf '%s' "$HOME/Applications"
}

install_macos_app_bundle() {
  src_app="$1"
  dest_parent="$(choose_macos_app_dir)"
  dest_app="$dest_parent/World.app"
  staged="$dest_parent/.World.app.new.$$"
  backup="$dest_parent/.World.app.old.$$"
  rm -rf "$staged" "$backup"

  if command -v xattr >/dev/null 2>&1; then
    xattr -dr com.apple.quarantine "$src_app" 2>/dev/null || true
  fi

  if command -v ditto >/dev/null 2>&1; then
    ditto "$src_app" "$staged"
  else
    cp -R "$src_app" "$staged"
  fi

  if [ -e "$dest_app" ]; then
    mv "$dest_app" "$backup"
  fi
  if ! mv "$staged" "$dest_app"; then
    [ -e "$backup" ] && mv "$backup" "$dest_app" || true
    rm -rf "$staged"
    return 1
  fi
  rm -rf "$backup"

  ln -sf "$dest_app/Contents/MacOS/world" "$BIN_DIR/world"
  if [ -f "$dest_app/Contents/MacOS/world-tsnet" ]; then
    ln -sf "$dest_app/Contents/MacOS/world-tsnet" "$BIN_DIR/world-tsnet"
  fi
  INSTALLED_TARGET="$dest_app (linked at $BIN_DIR/world)"
  return 0
}

extract_and_install_tarball() {
  archive="$1"
  extract_dir="$2"
  mkdir -p "$extract_dir"
  tar -xzf "$archive" -C "$extract_dir"

  if [ "$OS_SLUG" = "darwin" ]; then
    app_path="$(find "$extract_dir" -maxdepth 3 -type d -name World.app | head -n 1 || true)"
    if [ -n "$app_path" ] && [ -f "$app_path/Contents/MacOS/world" ]; then
      install_macos_app_bundle "$app_path"
      return 0
    fi
  fi

  bin_path="$(find "$extract_dir" -type f -name world | head -n 1)"
  [ -n "$bin_path" ] || return 1
  install -m 755 "$bin_path" "$BIN_DIR/world"
  tsnet_path="$(find "$extract_dir" -type f -name world-tsnet | head -n 1 || true)"
  if [ -n "$tsnet_path" ]; then
    install -m 755 "$tsnet_path" "$BIN_DIR/world-tsnet"
  fi
  INSTALLED_TARGET="$BIN_DIR/world"
  return 0
}

INSTALLED_TARGET="$BIN_DIR/world"

install_from_release() {
  tag="$(resolve_version)"
  if [ -n "$tag" ]; then
    asset="world-${tag}-${OS_SLUG}-${ARCH_SLUG}.tar.gz"
    url="https://github.com/${REPO}/releases/download/${tag}/${asset}"
    if fetch "$url" "$TMP_DIR/$asset" 2>/dev/null; then
      if extract_and_install_tarball "$TMP_DIR/$asset" "$TMP_DIR/extract"; then
        echo "Installed world ${tag} (${OS_SLUG}/${ARCH_SLUG}) -> $INSTALLED_TARGET"
        return 0
      fi
    fi
  fi
  if [ "$VERSION" = "latest" ]; then
    asset="world-${OS_SLUG}-${ARCH_SLUG}.tar.gz"
    url="https://github.com/${REPO}/releases/latest/download/${asset}"
    if fetch "$url" "$TMP_DIR/$asset" 2>/dev/null; then
      if extract_and_install_tarball "$TMP_DIR/$asset" "$TMP_DIR/extract-latest"; then
        echo "Installed world (${OS_SLUG}/${ARCH_SLUG}) -> $INSTALLED_TARGET"
        return 0
      fi
    fi
  fi
  return 1
}

install_from_source() {
  command -v cargo >/dev/null 2>&1 || {
    echo "Error: no prebuilt release found and 'cargo' is not installed." >&2
    exit 1
  }
  ref="$(resolve_version)"
  if [ -n "$ref" ] && [ "$ref" != "latest" ]; then
    src_url="https://github.com/${REPO}/archive/refs/tags/${ref}.tar.gz"
  else
    src_url="https://github.com/${REPO}/archive/refs/heads/main.tar.gz"
  fi
  echo "Building world from source..."
  fetch "$src_url" "$TMP_DIR/source.tar.gz"
  mkdir -p "$TMP_DIR/src"
  tar -xzf "$TMP_DIR/source.tar.gz" --strip-components=1 -C "$TMP_DIR/src"
  (cd "$TMP_DIR/src" && cargo build --release --locked)
  tsnet_built=""
  if command -v go >/dev/null 2>&1 && [ -f "$TMP_DIR/src/tsnet-helper/go.mod" ]; then
    if (cd "$TMP_DIR/src/tsnet-helper" && CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o "$TMP_DIR/world-tsnet" .); then
      tsnet_built="$TMP_DIR/world-tsnet"
    fi
  fi
  if [ "$OS_SLUG" = "darwin" ] && [ -f "$TMP_DIR/src/scripts/package-macos-app.sh" ]; then
    chmod +x "$TMP_DIR/src/scripts/package-macos-app.sh" "$TMP_DIR/src/scripts/sign-macos.sh"
    "$TMP_DIR/src/scripts/package-macos-app.sh" "$TMP_DIR/src/target/release/world" "$TMP_DIR/World.app" "$tsnet_built"
    "$TMP_DIR/src/scripts/sign-macos.sh" "$TMP_DIR/World.app" "dev.abhia.world"
    install_macos_app_bundle "$TMP_DIR/World.app"
  else
    install -m 755 "$TMP_DIR/src/target/release/world" "$BIN_DIR/world"
    if [ -n "$tsnet_built" ]; then
      install -m 755 "$tsnet_built" "$BIN_DIR/world-tsnet"
    fi
    INSTALLED_TARGET="$BIN_DIR/world"
  fi
  echo "Built world from source -> $INSTALLED_TARGET"
}

if [ "$FORCE_SOURCE" -eq 1 ]; then
  install_from_source
elif ! install_from_release; then
  install_from_source
fi

ensure_bin_dir_in_shell_rc "$BIN_DIR"
if ! in_path "$BIN_DIR"; then
  echo "Add $BIN_DIR to your PATH (or restart your shell), then run:"
else
  echo "Next steps:"
fi
echo "  world setup          # install LaunchAgent, grant macOS permissions, link agent skills"
echo "  world doctor         # verify health"
