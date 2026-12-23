#!/bin/sh
# Standalone installer for world (macOS & Linux).
# Installs the world CLI, world-tsnet helper, and native desktop app
# (World.app on macOS, world-desktop + .desktop launcher on Linux).
#
# Usage:
#   curl -fsSL https://world.abhia.dev/install.sh | sh
#   curl -fsSL https://world.abhia.dev/install.sh | WORLD_VERSION=v0.4.1 sh
#   curl -fsSL https://world.abhia.dev/install.sh | sh -s -- --version v0.4.1
#   curl -fsSL https://world.abhia.dev/install.sh | sh -s -- --no-app
#   curl -fsSL https://world.abhia.dev/install.sh | sh -s -- --bin-dir /usr/local/bin
#   curl -fsSL https://world.abhia.dev/install.sh | sh -s -- --source

set -eu
unset CDPATH

REPO="${WORLD_REPO:-abhi-arya1/world}"
VERSION="${WORLD_VERSION:-latest}"
BIN_DIR="${WORLD_BIN_DIR:-}"
APP_DIR="${WORLD_APP_DIR:-}"
INSTALL_APP=1
if [ "${WORLD_NO_APP:-0}" = "1" ]; then
  INSTALL_APP=0
fi
FORCE_SOURCE=0

usage() {
  cat <<'EOF'
Install world — pure-Rust computer-use CLI, daemon & desktop app for macOS and Linux.

Usage:
  install.sh [--version <tag|latest>] [--bin-dir <dir>] [--app-dir <dir>] [--no-app] [--source]

Options:
  --version <tag>   Install a specific GitHub release tag (e.g. v0.4.1). Default: latest
  --bin-dir <dir>   Destination directory for world binaries (world, world-tsnet, world-desktop).
                    Default: ~/.world/bin
  --app-dir <dir>   Destination directory for the desktop app.
                    Default: /Applications (macOS) or --bin-dir (Linux)
  --no-app          Skip installing the desktop app (CLI only)
  --source          Build from source via cargo instead of downloading release binaries
  --from-source     Alias for --source
  -h, --help        Show this help message

Environment:
  WORLD_VERSION     Same as --version (e.g. WORLD_VERSION=v0.4.1)
  WORLD_BIN_DIR     Same as --bin-dir
  WORLD_APP_DIR     Same as --app-dir
  WORLD_NO_APP      Set to 1 to skip installing the desktop app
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
      INSTALL_APP=0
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

# ── Terminal presentation (auto-disabled when non-TTY or NO_COLOR=1) ─────────

IS_TTY=0
if [ -t 1 ] && [ "${TERM:-dumb}" != "dumb" ]; then
  IS_TTY=1
fi

USE_COLOR=0
if [ "$IS_TTY" -eq 1 ] && [ -z "${NO_COLOR:-}" ]; then
  USE_COLOR=1
fi

if [ "$USE_COLOR" -eq 1 ]; then
  C_RESET="$(printf '\033[0m')"
  C_BOLD="$(printf '\033[1m')"
  C_DIM="$(printf '\033[2m')"
  C_GREEN="$(printf '\033[32m')"
  C_YELLOW="$(printf '\033[33m')"
  C_RED="$(printf '\033[31m')"
  C_ACCENT="$(printf '\033[38;5;75m')"
else
  C_RESET=""
  C_BOLD=""
  C_DIM=""
  C_GREEN=""
  C_YELLOW=""
  C_RED=""
  C_ACCENT=""
fi

pretty_path() {
  case "$1" in
    "$HOME")   printf '~' ;;
    "$HOME"/*) printf '~/%s' "${1#"$HOME"/}" ;;
    *)         printf '%s' "$1" ;;
  esac
}

print_banner() {
  if [ "$IS_TTY" -eq 1 ]; then
    printf '\n'
    printf '  %s╭───╮%s   %sWorld%s\n' "$C_ACCENT" "$C_RESET" "$C_BOLD" "$C_RESET"
    printf '  %s│ ◉ │%s   %sComputer-use CLI, daemon & desktop app%s\n' "$C_ACCENT" "$C_RESET" "$C_DIM" "$C_RESET"
    printf '  %s╰───╯%s\n' "$C_ACCENT" "$C_RESET"
    printf '\n'
  fi
}

step_ok() {
  if [ "$IS_TTY" -eq 1 ]; then
    printf '  %s✓%s %s\n' "$C_GREEN" "$C_RESET" "$1"
  else
    printf '✓ %s\n' "$1"
  fi
}

step_warn() {
  if [ "$IS_TTY" -eq 1 ]; then
    printf '  %s!%s %s\n' "$C_YELLOW" "$C_RESET" "$1"
  else
    printf '! %s\n' "$1"
  fi
}

step_fail() {
  if [ "$IS_TTY" -eq 1 ]; then
    printf '  %s✗%s %s\n' "$C_RED" "$C_RESET" "$1" >&2
  else
    printf '✗ %s\n' "$1" >&2
  fi
}

SPINNER_PID=""
SPINNER_LABEL=""

start_spinner() {
  SPINNER_LABEL="$1"
  if [ "$IS_TTY" -ne 1 ]; then
    return 0
  fi
  (
    i=0
    while :; do
      case "$i" in
        0) ch="⠋" ;;
        1) ch="⠙" ;;
        2) ch="⠹" ;;
        3) ch="⠸" ;;
        4) ch="⠼" ;;
        5) ch="⠴" ;;
        6) ch="⠦" ;;
        7) ch="⠧" ;;
        8) ch="⠇" ;;
        *) ch="⠏" ;;
      esac
      printf '\r\033[K  %s%s%s %s' "$C_ACCENT" "$ch" "$C_RESET" "$SPINNER_LABEL"
      i=$(( (i + 1) % 10 ))
      sleep 0.08 2>/dev/null || sleep 1
    done
  ) &
  SPINNER_PID=$!
}

stop_spinner() {
  if [ -n "$SPINNER_PID" ]; then
    kill "$SPINNER_PID" 2>/dev/null || true
    wait "$SPINNER_PID" 2>/dev/null || true
    SPINNER_PID=""
  fi
  if [ "$IS_TTY" -eq 1 ]; then
    printf '\r\033[K'
  fi
}

# ── Prerequisite & platform detection ────────────────────────────────────────

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || {
    step_fail "Required command '$1' not found"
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
  step_fail "curl or wget is required"
  exit 1
fi

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Darwin) OS_SLUG="darwin" ;;
  Linux)  OS_SLUG="linux" ;;
  *)
    step_fail "Unsupported OS '$OS' (expected macOS or Linux)"
    exit 1
    ;;
esac

case "$ARCH" in
  arm64|aarch64) ARCH_SLUG="arm64" ;;
  x86_64|amd64)  ARCH_SLUG="x86_64" ;;
  *)
    step_fail "Unsupported architecture '$ARCH' (expected arm64 or x86_64)"
    exit 1
    ;;
esac

# Default install directory: ~/.world/bin (keeps all World binaries alongside ~/.world state).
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
  printf '%s' "$HOME/.world/bin"
}

PATH_ADDED_RC=""
ensure_bin_dir_in_shell_rc() {
  dir="$1"
  export_line="export PATH=\"$dir:\$PATH\""
  added=""
  for rc in "$HOME/.zshrc" "$HOME/.bashrc" "$HOME/.profile"; do
    if [ -f "$rc" ]; then
      if ! grep -Fq "$dir" "$rc" 2>/dev/null; then
        printf '\n# Added by World installer\n%s\n' "$export_line" >> "$rc"
        added="$added $rc"
      fi
    fi
  done
  # If none of the standard rc files existed yet, create ~/.zshrc on macOS or ~/.bashrc on Linux
  if [ -z "$added" ] && ! in_path "$dir"; then
    if [ "$OS_SLUG" = "darwin" ]; then
      default_rc="$HOME/.zshrc"
    else
      default_rc="$HOME/.bashrc"
    fi
    if [ ! -f "$default_rc" ] || ! grep -Fq "$dir" "$default_rc" 2>/dev/null; then
      printf '\n# Added by World installer\n%s\n' "$export_line" >> "$default_rc"
      added="$added $default_rc"
    fi
  fi
  PATH_ADDED_RC="$added"
}

if [ -z "$BIN_DIR" ]; then
  BIN_DIR="$(pick_default_bin_dir)"
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/world-install.XXXXXX")"
cleanup() {
  stop_spinner
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

mkdir -p "$BIN_DIR"

print_banner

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

  printf '%s' "$tag"
}

INSTALLED_TSNET=0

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
      tsnet_path="$(find "$extract_dir" -maxdepth 3 -type f -name world-tsnet | head -n 1 || true)"
      if [ -n "$tsnet_path" ] && [ -s "$tsnet_path" ]; then
        install -m 755 "$tsnet_path" "$BIN_DIR/world-tsnet"
        INSTALLED_TSNET=1
      fi
      return 0
    fi
  fi
  return 1
}

DOWNLOADED_TAG=""

install_from_prebuilt() {
  tag="$1"
  label="${tag:-latest}"

  start_spinner "Downloading world ${label} (${OS_SLUG}/${ARCH_SLUG})…"

  # 1. Versioned release asset (works for both explicit WORLD_VERSION=vX.Y.Z and resolved latest)
  if [ -n "$tag" ]; then
    base_url="https://github.com/${REPO}/releases/download/${tag}"
    asset="world-${tag}-${OS_SLUG}-${ARCH_SLUG}.tar.gz"
    archive="$TMP_DIR/$asset"

    if fetch "${base_url}/${asset}" "$archive" 2>/dev/null; then
      if extract_and_install_tarball "$archive" "$TMP_DIR/extract"; then
        DOWNLOADED_TAG="$tag"
        stop_spinner
        step_ok "Downloaded ${tag} (${OS_SLUG}/${ARCH_SLUG})"
        return 0
      fi
    fi
  fi

  # 2. Direct unversioned latest-release asset fallback (zero tag resolution needed)
  if [ "$VERSION" = "latest" ]; then
    latest_asset="world-${OS_SLUG}-${ARCH_SLUG}.tar.gz"
    latest_archive="$TMP_DIR/$latest_asset"
    if fetch "https://github.com/${REPO}/releases/latest/download/${latest_asset}" "$latest_archive" 2>/dev/null; then
      if extract_and_install_tarball "$latest_archive" "$TMP_DIR/extract-latest"; then
        DOWNLOADED_TAG="${tag:-latest}"
        stop_spinner
        step_ok "Downloaded ${DOWNLOADED_TAG} (${OS_SLUG}/${ARCH_SLUG})"
        return 0
      fi
    fi
  fi

  stop_spinner
  return 1
}

install_linux_desktop_entry() {
  bin_path="$1"
  icon_src="$2"
  data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
  apps_dir="$data_home/applications"
  icons_dir="$data_home/icons/hicolor/256x256/apps"
  if mkdir -p "$apps_dir" "$icons_dir" 2>/dev/null; then
    if [ -n "$icon_src" ] && [ -f "$icon_src" ]; then
      cp "$icon_src" "$icons_dir/world.png" 2>/dev/null || true
    fi
    cat > "$apps_dir/world.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=World
Comment=Native computer-use & virtual display control surface
Exec=$bin_path
Icon=world
Terminal=false
Categories=Utility;Development;
StartupWMClass=World
EOF
    chmod 644 "$apps_dir/world.desktop" 2>/dev/null || true
  fi
}

install_from_source() {
  if ! command -v cargo >/dev/null 2>&1; then
    step_fail "No prebuilt binary available for ${OS_SLUG}/${ARCH_SLUG} and 'cargo' is not installed."
    printf '  Install Rust from https://rustup.rs and re-run this script.\n' >&2
    exit 1
  fi

  ref="$1"
  if [ -n "$ref" ] && [ "$ref" != "latest" ]; then
    src_url="https://github.com/${REPO}/archive/refs/tags/${ref}.tar.gz"
    src_label="${ref}"
  else
    src_url="https://github.com/${REPO}/archive/refs/heads/main.tar.gz"
    src_label="main"
  fi

  start_spinner "Building world (${src_label}) from source…"
  fetch "$src_url" "$TMP_DIR/source.tar.gz" 2>/dev/null
  mkdir -p "$TMP_DIR/src"
  tar -xzf "$TMP_DIR/source.tar.gz" --strip-components=1 -C "$TMP_DIR/src"
  if ! (cd "$TMP_DIR/src" && (cargo build --release --locked >"$TMP_DIR/cargo.log" 2>&1 || cargo build --release >"$TMP_DIR/cargo.log" 2>&1)); then
    stop_spinner
    step_fail "Source build failed"
    tail -n 30 "$TMP_DIR/cargo.log" >&2 || true
    exit 1
  fi
  install -m 755 "$TMP_DIR/src/target/release/world" "$BIN_DIR/world"
  if command -v go >/dev/null 2>&1 && [ -f "$TMP_DIR/src/tsnet-helper/go.mod" ]; then
    if (cd "$TMP_DIR/src/tsnet-helper" && CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o "$TMP_DIR/src/target/world-tsnet" . >/dev/null 2>&1); then
      install -m 755 "$TMP_DIR/src/target/world-tsnet" "$BIN_DIR/world-tsnet"
      INSTALLED_TSNET=1
    fi
  fi
  stop_spinner
  step_ok "Built world (${src_label}) from source"

  if [ "$OS_SLUG" = "linux" ] && [ "$INSTALL_APP" -eq 1 ] && [ -f "$TMP_DIR/src/world-app/Cargo.toml" ]; then
    start_spinner "Building world-desktop from source…"
    if (cd "$TMP_DIR/src" && (cargo build --manifest-path world-app/Cargo.toml --release --locked >/dev/null 2>&1 || cargo build --manifest-path world-app/Cargo.toml --release >/dev/null 2>&1)); then
      app_bin_dir="${APP_DIR:-$BIN_DIR}"
      mkdir -p "$app_bin_dir"
      install -m 755 "$TMP_DIR/src/world-app/target/release/World" "$app_bin_dir/world-desktop"
      install_linux_desktop_entry "$app_bin_dir/world-desktop" "$TMP_DIR/src/world-app/assets/AppIcon.png"
      INSTALLED_APP_PATH="$app_bin_dir/world-desktop"
      stop_spinner
      step_ok "Installed world-desktop → $(pretty_path "$INSTALLED_APP_PATH")"
    else
      stop_spinner
      step_warn "Skipped world-desktop source build"
    fi
  fi
}

pick_default_app_dir() {
  if can_write_dir "/Applications"; then
    printf '%s' "/Applications"
  else
    printf '%s' "$HOME/Applications"
  fi
}

install_macos_app() {
  tag="$1"
  if [ "$OS_SLUG" != "darwin" ] || [ "$INSTALL_APP" -eq 0 ]; then
    return 1
  fi

  dest_dir="$APP_DIR"
  if [ -z "$dest_dir" ]; then
    dest_dir="$(pick_default_app_dir)"
  fi

  app_zip="$TMP_DIR/World.app.zip"
  downloaded=0

  start_spinner "Installing World.app…"

  if [ -n "$tag" ]; then
    app_asset="World-${tag}-darwin-${ARCH_SLUG}.zip"
    app_url="https://github.com/${REPO}/releases/download/${tag}/${app_asset}"
    if fetch "$app_url" "$app_zip" 2>/dev/null; then
      downloaded=1
    fi
  fi

  if [ "$downloaded" -eq 0 ] && [ "$VERSION" = "latest" ]; then
    latest_app_url="https://github.com/${REPO}/releases/latest/download/World-darwin-${ARCH_SLUG}.zip"
    if fetch "$latest_app_url" "$app_zip" 2>/dev/null; then
      downloaded=1
    fi
  fi

  if [ "$downloaded" -eq 0 ]; then
    stop_spinner
    step_warn "World.app archive not published for this release (CLI installed)"
    return 1
  fi

  app_extract="$TMP_DIR/app-extract"
  mkdir -p "$app_extract"
  if command -v ditto >/dev/null 2>&1; then
    ditto -xk "$app_zip" "$app_extract"
  elif command -v unzip >/dev/null 2>&1; then
    unzip -q "$app_zip" -d "$app_extract"
  else
    stop_spinner
    step_warn "Neither 'ditto' nor 'unzip' found; skipped World.app"
    return 1
  fi

  extracted_app="$(find "$app_extract" -maxdepth 2 -type d -name "World.app" | head -n 1 || true)"
  if [ -z "$extracted_app" ]; then
    stop_spinner
    step_warn "World.app not found inside archive"
    return 1
  fi

  mkdir -p "$dest_dir"
  dest_app="$dest_dir/World.app"
  rm -rf "$dest_app"
  if command -v ditto >/dev/null 2>&1; then
    ditto "$extracted_app" "$dest_app"
  else
    cp -R "$extracted_app" "$dest_app"
  fi
  xattr -dr com.apple.quarantine "$dest_app" 2>/dev/null || true

  INSTALLED_APP_PATH="$dest_app"
  stop_spinner
  step_ok "Installed World.app → $(pretty_path "$dest_app")"
  return 0
}

install_linux_app() {
  tag="$1"
  if [ "$OS_SLUG" != "linux" ] || [ "$INSTALL_APP" -eq 0 ]; then
    return 1
  fi
  if [ -n "$INSTALLED_APP_PATH" ]; then
    return 0
  fi

  dest_dir="${APP_DIR:-$BIN_DIR}"
  app_tgz="$TMP_DIR/world-desktop.tar.gz"
  downloaded=0

  start_spinner "Installing world-desktop…"

  if [ -n "$tag" ]; then
    app_asset="world-desktop-${tag}-linux-${ARCH_SLUG}.tar.gz"
    app_url="https://github.com/${REPO}/releases/download/${tag}/${app_asset}"
    if fetch "$app_url" "$app_tgz" 2>/dev/null; then
      downloaded=1
    fi
  fi

  if [ "$downloaded" -eq 0 ] && [ "$VERSION" = "latest" ]; then
    latest_app_url="https://github.com/${REPO}/releases/latest/download/world-desktop-linux-${ARCH_SLUG}.tar.gz"
    if fetch "$latest_app_url" "$app_tgz" 2>/dev/null; then
      downloaded=1
    fi
  fi

  if [ "$downloaded" -eq 0 ]; then
    stop_spinner
    step_warn "world-desktop archive not published for this release (CLI installed)"
    return 1
  fi

  app_extract="$TMP_DIR/linux-app-extract"
  mkdir -p "$app_extract"
  tar -xzf "$app_tgz" -C "$app_extract"
  extracted_bin="$(find "$app_extract" -maxdepth 3 -type f -name "world-desktop" | head -n 1 || true)"
  if [ -z "$extracted_bin" ] || [ ! -s "$extracted_bin" ]; then
    stop_spinner
    step_warn "world-desktop binary not found inside archive"
    return 1
  fi

  mkdir -p "$dest_dir"
  install -m 755 "$extracted_bin" "$dest_dir/world-desktop"
  extracted_icon="$(find "$app_extract" -maxdepth 3 -type f -name "world.png" | head -n 1 || true)"
  install_linux_desktop_entry "$dest_dir/world-desktop" "$extracted_icon"

  INSTALLED_APP_PATH="$dest_dir/world-desktop"
  stop_spinner
  step_ok "Installed world-desktop → $(pretty_path "$INSTALLED_APP_PATH")"
  return 0
}

check_linux_display_deps() {
  if [ "$OS_SLUG" != "linux" ]; then
    return 0
  fi
  missing=""
  command -v Xvfb >/dev/null 2>&1 || missing="$missing xvfb"
  if ! command -v xfwm4 >/dev/null 2>&1 && ! command -v openbox >/dev/null 2>&1; then
    missing="$missing xfwm4"
  fi
  if ! command -v xclip >/dev/null 2>&1 && ! command -v xsel >/dev/null 2>&1; then
    missing="$missing xclip"
  fi
  if [ -n "$missing" ]; then
    if command -v apt-get >/dev/null 2>&1; then
      step_warn "Virtual displays need:${missing} (sudo apt-get install -y${missing})"
    elif command -v dnf >/dev/null 2>&1; then
      step_warn "Virtual displays need:${missing} (sudo dnf install -y xorg-x11-server-Xvfb xfwm4 xclip)"
    elif command -v pacman >/dev/null 2>&1; then
      step_warn "Virtual displays need:${missing} (sudo pacman -S xorg-server-xvfb xfwm4 xclip)"
    else
      step_warn "Virtual displays need:${missing}"
    fi
  fi
}

# ── Execute install steps ────────────────────────────────────────────────────

RESOLVED_TAG=""
INSTALLED=0
INSTALLED_APP_PATH=""

if [ "$FORCE_SOURCE" -eq 0 ]; then
  start_spinner "Resolving latest release…"
  RESOLVED_TAG="$(resolve_version)"
  stop_spinner
  if install_from_prebuilt "$RESOLVED_TAG"; then
    INSTALLED=1
  fi
fi

if [ "$INSTALLED" -eq 0 ]; then
  install_from_source "$RESOLVED_TAG"
fi

PRETTY_BIN_DIR="$(pretty_path "$BIN_DIR")"
if [ "$INSTALLED_TSNET" -eq 1 ]; then
  step_ok "Installed CLI & Tailscale helper → ${PRETTY_BIN_DIR}"
else
  step_ok "Installed CLI → ${PRETTY_BIN_DIR}/world"
fi

# Always symlink ~/.local/bin/world -> $BIN_DIR/world so non-login shells & Node spawn("world") find it
LOCAL_BIN_DIR="$HOME/.local/bin"
if [ "$BIN_DIR" != "$LOCAL_BIN_DIR" ]; then
  if mkdir -p "$LOCAL_BIN_DIR" 2>/dev/null; then
    ln -sf "$BIN_DIR/world" "$LOCAL_BIN_DIR/world" 2>/dev/null && step_ok "Linked $(pretty_path "$LOCAL_BIN_DIR/world") → ${PRETTY_BIN_DIR}/world" || true
  fi
fi

if [ "$OS_SLUG" = "darwin" ] && [ "$INSTALL_APP" -eq 1 ]; then
  install_macos_app "$RESOLVED_TAG" || true
elif [ "$OS_SLUG" = "linux" ] && [ "$INSTALL_APP" -eq 1 ]; then
  install_linux_app "$RESOLVED_TAG" || true
fi

PATH_NEEDS_RELOAD=0
case ":${PATH}:" in
  *":${BIN_DIR}:"*) ;;
  *)
    ensure_bin_dir_in_shell_rc "$BIN_DIR"
    PATH_NEEDS_RELOAD=1
    if [ -n "$PATH_ADDED_RC" ]; then
      step_ok "Added ${PRETTY_BIN_DIR} to PATH"
    fi
    ;;
esac

check_linux_display_deps

INSTALLED_VER="$("$BIN_DIR/world" --version 2>/dev/null || echo "world")"

printf '\n'
printf '  %s%s is ready.%s\n' "$C_BOLD" "$INSTALLED_VER" "$C_RESET"
if [ -n "$INSTALLED_APP_PATH" ]; then
  if [ "$OS_SLUG" = "darwin" ]; then
    printf '  %sRun%s %sopen -a World%s %sor%s %sworld --help%s\n' "$C_DIM" "$C_RESET" "$C_BOLD" "$C_RESET" "$C_DIM" "$C_RESET" "$C_BOLD" "$C_RESET"
  else
    printf '  %sRun%s %sworld-desktop%s %sor%s %sworld --help%s\n' "$C_DIM" "$C_RESET" "$C_BOLD" "$C_RESET" "$C_DIM" "$C_RESET" "$C_BOLD" "$C_RESET"
  fi
else
  printf '  %sRun%s %sworld --help%s %sto get started%s\n' "$C_DIM" "$C_RESET" "$C_BOLD" "$C_RESET" "$C_DIM" "$C_RESET"
fi
if [ "$PATH_NEEDS_RELOAD" -eq 1 ]; then
  printf '  %sReload PATH:%s export PATH="%s:$PATH"\n' "$C_DIM" "$C_RESET" "$BIN_DIR"
fi
printf '\n'
