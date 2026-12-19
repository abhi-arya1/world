#!/bin/sh
# Standalone installer for world (macOS & Linux).
#
# Usage:
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | WORLD_VERSION=v0.2.4 sh
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --version v0.2.4
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --bin-dir /usr/local/bin
#   curl -fsSL https://abhi-arya1.github.io/world/install.sh | sh -s -- --source

set -eu
unset CDPATH

REPO="${WORLD_REPO:-abhi-arya1/world}"
VERSION="${WORLD_VERSION:-latest}"
BIN_DIR="${WORLD_BIN_DIR:-}"
FORCE_SOURCE=0

usage() {
  cat <<'EOF'
Install world — pure-Rust computer-use CLI & daemon for macOS and Linux.

Usage:
  install.sh [--version <tag|latest>] [--bin-dir <dir>] [--source]

Options:
  --version <tag>   Install a specific GitHub release tag (e.g. v0.2.4). Default: latest
  --bin-dir <dir>   Destination directory for the world binary.
                    Default: first writable PATH dir (/opt/homebrew/bin, /usr/local/bin, ~/.local/bin)
  --source          Build from source via cargo instead of downloading a release binary
  -h, --help        Show this help message

Environment:
  WORLD_VERSION     Same as --version (e.g. WORLD_VERSION=v0.2.4)
  WORLD_BIN_DIR     Same as --bin-dir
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
  HTTP_CLIENT="curl"
  fetch() { curl -fsSL "$1" -o "$2"; }
  fetch_stdout() { curl -fsSL "$1"; }
elif command -v wget >/dev/null 2>&1; then
  HTTP_CLIENT="wget"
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

# Choose a default install directory already on PATH that we can write without sudo.
# Priority:
#   1. Existing 'world' binary directory (in-place upgrade if writable)
#   2. /opt/homebrew/bin (Apple Silicon macOS — on PATH, user-writable)
#   3. /usr/local/bin (Intel macOS, root/Docker/cloud VMs, or user-writable Linux)
#   4. ~/.local/bin (XDG user bin — if already on PATH, or final fallback)
in_path() {
  case ":${PATH:-}:" in
    *":$1:"*) return 0 ;;
    *) return 1 ;;
  esac
}

can_write_dir() {
  [ -d "$1" ] && [ -w "$1" ]
}

pick_default_bin_dir() {
  existing="$(command -v world 2>/dev/null || true)"
  if [ -n "$existing" ]; then
    existing_dir="$(dirname "$existing")"
    if can_write_dir "$existing_dir"; then
      printf '%s' "$existing_dir"
      return 0
    fi
  fi

  for candidate in /opt/homebrew/bin /usr/local/bin "$HOME/.local/bin" "$HOME/bin"; do
    if in_path "$candidate" && can_write_dir "$candidate"; then
      printf '%s' "$candidate"
      return 0
    fi
  done

  # Scan remaining PATH entries for any existing user-writable directory (e.g. ~/.cargo/bin, custom PATH)
  old_ifs="$IFS"
  IFS=:
  for dir in ${PATH:-}; do
    case "$dir" in
      ""|"."|".."|/bin|/sbin|/usr/bin|/usr/sbin|/System/*) continue ;;
    esac
    if can_write_dir "$dir"; then
      IFS="$old_ifs"
      printf '%s' "$dir"
      return 0
    fi
  done
  IFS="$old_ifs"

  # If /usr/local/bin is in PATH and we are root, we can create it if missing
  if [ "$(id -u)" -eq 0 ] && in_path /usr/local/bin; then
    printf '%s' "/usr/local/bin"
    return 0
  fi

  printf '%s' "$HOME/.local/bin"
}

if [ -z "$BIN_DIR" ]; then
  BIN_DIR="$(pick_default_bin_dir)"
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/world-install.XXXXXX")"
cleanup() { rm -rf "$TMP_DIR"; }
trap cleanup EXIT INT TERM

mkdir -p "$BIN_DIR"

# Resolve latest release tag WITHOUT hitting api.github.com (which rate-limits shared cloud/CI NAT IPs).
# GitHub's web redirect /releases/latest -> /releases/tag/vX.Y.Z is unthrottled.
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
  else
    loc="$(wget --spider --max-redirect=0 "$latest_url" 2>&1 | sed -n 's/^[Ll]ocation: *//p' | head -n 1 | tr -d '\r' || true)"
    case "$loc" in
      */releases/tag/*) tag="${loc##*/releases/tag/}" ;;
    esac
  fi

  # Never call api.github.com (strictly rate-limited on shared cloud/CI NATs);
  # if the redirect ever returns empty, install_from_prebuilt falls back to /releases/latest/download/.

  printf '%s' "$tag"
}

extract_and_install_tarball() {
  archive="$1"
  extract_dir="$2"
  mkdir -p "$extract_dir"
  tar -xzf "$archive" -C "$extract_dir"
  bin_path="$(find "$extract_dir" -maxdepth 3 -type f -name world | head -n 1 || true)"
  if [ -n "$bin_path" ] && [ -s "$bin_path" ]; then
    chmod 755 "$bin_path"
    if "$bin_path" --version >/dev/null 2>&1; then
      install -m 755 "$bin_path" "$BIN_DIR/world"
      return 0
    fi
    echo "Warning: downloaded prebuilt binary cannot execute on this host; will try fallback..." >&2
  fi
  return 1
}

install_from_prebuilt() {
  tag="$1"

  # 1. Versioned release asset (works for both explicit WORLD_VERSION=vX.Y.Z and resolved latest)
  if [ -n "$tag" ]; then
    base_url="https://github.com/${REPO}/releases/download/${tag}"
    asset="world-${tag}-${OS_SLUG}-${ARCH_SLUG}.tar.gz"
    archive="$TMP_DIR/$asset"

    echo "Downloading world ${tag} (${OS_SLUG}/${ARCH_SLUG})..."
    if fetch "${base_url}/${asset}" "$archive" 2>/dev/null; then
      if extract_and_install_tarball "$archive" "$TMP_DIR/extract"; then
        return 0
      fi
    fi

    # macOS fallback: link kit if shipped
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
  fi

  # 2. Direct unversioned latest-release asset fallback (zero tag resolution needed)
  if [ "$VERSION" = "latest" ]; then
    latest_asset="world-${OS_SLUG}-${ARCH_SLUG}.tar.gz"
    latest_archive="$TMP_DIR/$latest_asset"
    echo "Downloading latest world (${OS_SLUG}/${ARCH_SLUG})..."
    if fetch "https://github.com/${REPO}/releases/latest/download/${latest_asset}" "$latest_archive" 2>/dev/null; then
      if extract_and_install_tarball "$latest_archive" "$TMP_DIR/extract-latest"; then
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
  if install_from_prebuilt "$RESOLVED_TAG"; then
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
      printf "  echo 'export PATH=\"%s:\$PATH\"' >> ~/.zshrc && source ~/.zshrc\n" "$BIN_DIR"
    else
      printf "  echo 'export PATH=\"%s:\$PATH\"' >> ~/.bashrc && source ~/.bashrc\n" "$BIN_DIR"
    fi
    ;;
esac

echo ""
echo "Next steps:"
echo "  On the machine to control:   world server start --tailscale"
echo "  Auto-start at login:         world server install"
echo "  From your agent machine:     world hosts discover"
