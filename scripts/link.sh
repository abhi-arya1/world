#!/bin/sh
# Link the native macOS `world` binary using Apple Command Line Tools and install into
# the canonical PATH directory (/opt/homebrew/bin on Apple Silicon, /usr/local/bin, or ~/.local/bin).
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

if [ -x "./sign-macos.sh" ]; then
    ./sign-macos.sh ./world "dev.abhi.world.cli"
else
    codesign --force --sign - --identifier "dev.abhi.world.cli" ./world
fi

# Pick canonical install dir matching root install.sh:
#   1. Explicit WORLD_BIN_DIR
#   2. /opt/homebrew/bin (Apple Silicon default — where original world lives)
#   3. /usr/local/bin (if writable)
#   4. ~/.local/bin (fallback)
if [ -n "${WORLD_BIN_DIR:-}" ]; then
    BIN_DIR="$WORLD_BIN_DIR"
elif [ -d /opt/homebrew/bin ] && [ -w /opt/homebrew/bin ]; then
    BIN_DIR="/opt/homebrew/bin"
elif [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
    BIN_DIR="/usr/local/bin"
else
    BIN_DIR="$HOME/.local/bin"
fi

mkdir -p "$BIN_DIR"
# Atomic replace so we never corrupt or re-sign an executing binary in place
install -m 755 world "$BIN_DIR/world.new"
mv -f "$BIN_DIR/world.new" "$BIN_DIR/world"
echo "Installed: $("$BIN_DIR/world" --version) -> $BIN_DIR/world"
if ! command -v world >/dev/null 2>&1; then
    echo ""
    echo "Tip: add $BIN_DIR to your PATH so you can run 'world' directly:"
    printf '  export PATH="%s:$PATH"\n' "$BIN_DIR"
fi
