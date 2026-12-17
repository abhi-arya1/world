#!/bin/bash
# Link the native macOS `world` binary using Apple Command Line Tools and install to ~/.local/bin/world.
set -euo pipefail
unset CDPATH
cd "$(dirname "$0")"
[[ $(uname -s) == Darwin ]] || { echo 'Requires macOS 13+' >&2; exit 1; }
cpu=$(uname -m)
case "$cpu" in
  arm64) src=aarch64;;
  x86_64) src=x86_64;;
  *) echo "Unsupported arch: $cpu" >&2; exit 1;;
esac
xcode-select -p >/dev/null || { echo 'Run: xcode-select --install' >&2; exit 1; }

frameworks=()
while IFS= read -r line || [[ -n $line ]]; do
    [[ $line =~ ^-framework ([A-Za-z0-9]+)$ ]] || { echo "Bad framework: $line" >&2; exit 1; }
    frameworks+=(-framework "${BASH_REMATCH[1]}")
done < "$src/frameworks"

xcrun --sdk macosx clang -arch "$cpu" -mmacosx-version-min=13.0 -Wl,-dead_strip \
    "$src/world.o" "$src/builtins.a" "${frameworks[@]}" -lobjc -o world

mkdir -p "$HOME/.local/bin"
install -m 755 world "$HOME/.local/bin/world"
echo "Installed: $(~/.local/bin/world --version) -> $HOME/.local/bin/world"
echo ""
echo "Next steps (pick one):"
echo "  Run now in terminal:      ~/.local/bin/world server run --tailscale"
echo "  Or run in background:     ~/.local/bin/world server start --tailscale"
echo "  Or auto-start at login:   ~/.local/bin/world server install"
