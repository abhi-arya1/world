# World for iOS

Native SwiftUI + WidgetKit client for World. Pairs directly with one or more Mac/Linux World servers (no cloud backend, no discovery).

## Features

- **Direct Pairing** — run `world pair` on any Mac or Linux machine, scan the QR code (or tap the `world://pair?...` link / paste the URL), and pick one default Home computer.
- **Displays** — live feed from `/displays/:id/frame` with one-tap **Take Over** / **Hand Back** and touch/keyboard input forwarding to `/displays/:id/input`.
- **Spaces** — browse and open Spaces served from `/apps` on the active computer.
- **Widgets** — shared declarative SwiftUI renderer (`Shared/WidgetCardView.swift`) used identically in-app and in the iOS 17+ WidgetKit extension, with interactive AppIntent buttons posting to `POST /widgets/:id/action` and App Group snapshot caching so offline computers show their last known state with an Offline badge.

## Build & Run (Xcode / TestFlight)

1. Install [XcodeGen](https://github.com/yonaskolb/XcodeGen) on macOS:

```bash
brew install xcodegen
```

2. Generate the Xcode project:

```bash
cd world-ios
xcodegen generate
open WorldMobile.xcodeproj
```

3. In Xcode:
   - Select your Apple Developer Team under **Signing & Capabilities** for both `WorldMobile` and `WorldWidgetsExtension`.
   - Ensure the App Group `group.dev.world.mobile` is enabled on both targets (or update `SharedStore.appGroupID` + both `.entitlements` files if you use a custom bundle prefix).
   - Pick your iPhone and press **Run** (`⌘R`), or **Product → Archive** to upload to TestFlight.

## Creating a Widget from Your Computer

```bash
world widgets set deploys --json '{
  "title": "Deploys",
  "subtitle": "prod",
  "icon": "bolt.fill",
  "accent": "green",
  "items": [
    { "kind": "stat", "label": "Healthy", "value": "4/4", "delta": "100%", "tone": "ok" },
    { "kind": "status", "label": "Worker", "state": "Live", "tone": "ok" },
    { "kind": "progress", "label": "Rollout", "value": 0.85 }
  ],
  "actions": [
    { "id": "redeploy", "label": "Redeploy", "icon": "arrow.clockwise", "style": "primary", "ask": "Redeploy prod worker" }
  ]
}'
```

Then run `world pair` on your computer and scan the QR code from the iOS app.
