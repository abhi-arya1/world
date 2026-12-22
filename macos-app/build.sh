#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
SRC_DIR="$SCRIPT_DIR/Sources/WorldApp"
OUT_APP="${1:-/Applications/World.app}"
MACOS_DIR="$OUT_APP/Contents/MacOS"
RES_DIR="$OUT_APP/Contents/Resources"

mkdir -p "$MACOS_DIR" "$RES_DIR"

ICON_TMP="$(mktemp -d)"
trap 'rm -rf "$ICON_TMP"' EXIT
ICONSET="$ICON_TMP/AppIcon.iconset"
mkdir -p "$ICONSET"

swift - "$ICONSET" <<'SWIFT'
import AppKit
import CoreGraphics

let outDir = CommandLine.arguments[1]
let sizes: [(String, Int)] = [
    ("icon_16x16.png", 16), ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32), ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128), ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256), ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512), ("icon_512x512@2x.png", 1024),
]

for (name, px) in sizes {
    let s = CGFloat(px)
    let img = NSImage(size: NSSize(width: s, height: s))
    img.lockFocus()
    let rect = NSRect(x: s * 0.08, y: s * 0.08, width: s * 0.84, height: s * 0.84)
    let path = NSBezierPath(roundedRect: rect, xRadius: s * 0.22, yRadius: s * 0.22)
    let grad = NSGradient(colors: [
        NSColor(calibratedRed: 0.08, green: 0.14, blue: 0.32, alpha: 1),
        NSColor(calibratedRed: 0.15, green: 0.32, blue: 0.68, alpha: 1),
        NSColor(calibratedRed: 0.22, green: 0.48, blue: 0.88, alpha: 1),
    ])!
    grad.draw(in: path, angle: -45)
    NSColor(calibratedRed: 0.55, green: 0.78, blue: 1.0, alpha: 0.35).setStroke()
    path.lineWidth = max(1, s * 0.018)
    path.stroke()

    let cx = s * 0.5, cy = s * 0.5, gr = s * 0.285
    let lw = max(1.4, s * 0.038)
    let globeClip = NSBezierPath(ovalIn: NSRect(x: cx - gr, y: cy - gr, width: gr * 2, height: gr * 2))
    NSGraphicsContext.saveGraphicsState()
    globeClip.addClip()

    NSColor(calibratedWhite: 0.96, alpha: 0.85).setStroke()
    for lat in [-0.46, 0.46] as [CGFloat] {
        let ly = cy + lat * gr
        let arc = NSBezierPath()
        arc.lineWidth = lw * 0.85
        arc.move(to: NSPoint(x: cx - gr * 1.05, y: ly))
        arc.curve(to: NSPoint(x: cx + gr * 1.05, y: ly),
                  controlPoint1: NSPoint(x: cx - gr * 0.35, y: ly - lat * gr * 0.22),
                  controlPoint2: NSPoint(x: cx + gr * 0.35, y: ly - lat * gr * 0.22))
        arc.stroke()
    }
    NSColor.white.setStroke()
    let eq = NSBezierPath()
    eq.lineWidth = lw
    eq.move(to: NSPoint(x: cx - gr * 1.05, y: cy))
    eq.line(to: NSPoint(x: cx + gr * 1.05, y: cy))
    eq.stroke()

    let rx = gr * 0.48
    let mer = NSBezierPath(ovalIn: NSRect(x: cx - rx, y: cy - gr, width: rx * 2, height: gr * 2))
    mer.lineWidth = lw
    mer.stroke()
    NSGraphicsContext.restoreGraphicsState()

    NSColor.white.setStroke()
    globeClip.lineWidth = lw
    globeClip.stroke()

    img.unlockFocus()
    if let tiff = img.tiffRepresentation,
       let rep = NSBitmapImageRep(data: tiff),
       let png = rep.representation(using: .png, properties: [:]) {
        try? png.write(to: URL(fileURLWithPath: "\(outDir)/\(name)"))
    }
}
SWIFT

iconutil -c icns "$ICONSET" -o "$RES_DIR/AppIcon.icns"

cat > "$OUT_APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>World</string>
  <key>CFBundleDisplayName</key>
  <string>World</string>
  <key>CFBundleIdentifier</key>
  <string>dev.abhi.world.app</string>
  <key>CFBundleVersion</key>
  <string>0.6.0</string>
  <key>CFBundleShortVersionString</key>
  <string>0.6.0</string>
  <key>CFBundleExecutable</key>
  <string>World</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsLocalNetworking</key>
    <true/>
    <key>NSAllowsArbitraryLoads</key>
    <true/>
  </dict>
</dict>
</plist>
PLIST

echo "Compiling World.app v0.5 (thin WKWebView + DaemonHost)..."
swiftc -O -parse-as-library \
  -target arm64-apple-macosx14.0 \
  -framework SwiftUI \
  -framework AppKit \
  -framework Combine \
  -framework WebKit \
  -framework ApplicationServices \
  -framework CoreGraphics \
  "$SRC_DIR/WorldDaemonHost.swift" \
  "$SRC_DIR/WorldShellView.swift" \
  "$SRC_DIR/GlobalInspector.swift" \
  "$SRC_DIR/WorldAppMain.swift" \
  -o "$MACOS_DIR/World"

SIGN_SCRIPT="$SCRIPT_DIR/../scripts/sign-macos.sh"
if [ -x "$SIGN_SCRIPT" ]; then
  "$SIGN_SCRIPT" "$OUT_APP" "dev.abhi.world.app"
else
  codesign --force --deep --sign - --identifier "dev.abhi.world.app" "$OUT_APP"
fi
echo "Built $OUT_APP"
ls -lh "$MACOS_DIR/World" "$RES_DIR/AppIcon.icns"