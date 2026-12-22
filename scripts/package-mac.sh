#!/usr/bin/env bash
# Cross-compile `world` on Linux into a tiny macOS link kit (needs only Apple CLT on Mac).
set -euo pipefail
unset CDPATH
cd "$(dirname "$0")/.."
mkdir -p "$HOME/Temp"
stage=$(mktemp -d "$HOME/Temp/world-mac-kit.XXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/WorldMac"
cp scripts/link.sh "$stage/WorldMac/install.sh"
cp scripts/sign-macos.sh "$stage/WorldMac/sign-macos.sh"
cp scripts/setup-local-cert.sh "$stage/WorldMac/setup-local-cert.sh"
cp scripts/entitlements.plist "$stage/WorldMac/entitlements.plist"
chmod 755 "$stage/WorldMac/install.sh" "$stage/WorldMac/sign-macos.sh" "$stage/WorldMac/setup-local-cert.sh"
ar_tool=$(command -v llvm-ar || command -v llvm-ar-21 || command -v /usr/lib/llvm-21/bin/llvm-ar)
export MACOSX_DEPLOYMENT_TARGET=13.0 CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
for arch in ${WORLD_KIT_ARCHES:-aarch64 x86_64}; do
    target=$arch-apple-darwin
    export WORLD_LINK_KIT="$stage/WorldMac/$arch"
    mkdir "$WORLD_LINK_KIT"
    cp scripts/collect-link.py "$stage/collect-link-$arch"
    chmod +x "$stage/collect-link-$arch"
    CARGO_TARGET_DIR="$PWD/target/mac-kit" cargo rustc --release --target "$target" --bin world -- -C strip=none -C "linker=$stage/collect-link-$arch"
    test -s "$WORLD_LINK_KIT/world.o"
    "$ar_tool" d "$WORLD_LINK_KIT/builtins.a" lib.rmeta lib.rmeta-link 2>/dev/null || true
done
out="${WORLD_KIT_OUTPUT:-$HOME/Temp/WorldMac-v2.tar.gz}"
tar -C "$stage" -czf "$out" WorldMac
sha256sum "$out"
