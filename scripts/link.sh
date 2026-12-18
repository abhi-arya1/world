#!/bin/sh
# Link the native macOS `world` binary using Apple Command Line Tools and install to ~/.local/bin/world.
set -eu
unset CDPATH
cd "$(dirname "$0")"
[ "$(uname -s)" = "Darwin" ] || { echo 'Requires macOS 13+' >&2; exit 1; }
cpu="$(uname -m)"
case "$cpu" in
  arm64) src=aarch64 ;;
  x86_64) src=x86_64 ;;
  *) echo "Unsupported arch: $cpu" >&2; exit 1 ;;
esac
xcode-select -p >/dev/null || { echo 'Run: xcode-select --install' >&2; exit 1; }

# Validate every line in frameworks (POSIX sh compatible — no bashisms!)
set --
while IFS= read -r line || [ -n "$line" ]; do
    [ -z "$line" ] && continue
    case "$line" in
        "-framework "*)
            fw="${line#-framework }"
            case "$fw" in
                ""|*[!A-Za-z0-9]*)
                    echo "Bad framework: $line" >&2
                    exit 1
                    ;;
                *)
                    set -- "$@" -framework "$fw"
                    ;;
            esac
            ;;
        *)
            echo "Bad framework: $line" >&2
            exit 1
            ;;
    esac
done < "$src/frameworks"

xcrun --sdk macosx clang -arch "$cpu" -mmacosx-version-min=13.0 -Wl,-dead_strip \
    "$src/world.o" "$src/builtins.a" "$@" -lobjc -o world

BIN_DIR="${WORLD_BIN_DIR:-$HOME/.local/bin}"
mkdir -p "$BIN_DIR"
install -m 755 world "$BIN_DIR/world"
echo "Installed: $("$BIN_DIR/world" --version) -> $BIN_DIR/world"
if ! command -v world >/dev/null 2>&1; then
    echo ""
    echo "Tip: add ~/.local/bin to your PATH so you can run 'world' directly:"
    echo '  echo '''export PATH="$HOME/.local/bin:$PATH"''' >> ~/.zshrc && source ~/.zshrc'
fi
echo ""
echo "Next steps (pick one):"
echo "  Run now in terminal:      ~/.local/bin/world server run --tailscale"
echo "  Or run in background:     ~/.local/bin/world server start --tailscale"
echo "  Or auto-start at login:   ~/.local/bin/world server install"
