# Releasing World

This guide covers signing, notarizing, and releasing all World surfaces:

- **CLI & daemon** (`world`) — macOS arm64/x86_64 + Linux static musl arm64/x86_64
- **Desktop app** (`World.app`) — macOS arm64/x86_64 signed & notarized `.dmg` + `.zip`
- **iOS app & WidgetKit** (`WorldMobile`) — TestFlight via App Store Connect
- **Chrome extension** (`browser-extension/`) — packaged `.zip` attached to releases (or Chrome Web Store Unlisted)

---

## 1. Identifiers

| Surface | Bundle / Group ID |
| --- | --- |
| macOS CLI | `dev.abhia.world.cli` |
| macOS Desktop (`World.app`) | `dev.abhia.world.desktop` |
| iOS App (`WorldMobile`) | `dev.abhia.world` |
| iOS WidgetKit Extension | `dev.abhia.world.widgets` |
| iOS Shared App Group | `group.dev.abhia.world` |

---

## 2. One-Time Apple Developer Setup

Once your Apple Developer Program membership is active, do these four things once:

### A. Create a Developer ID Application certificate (for macOS CLI + `World.app`)
1. Open **Keychain Access → Certificate Assistant → Request a Certificate From a Certificate Authority…** (save to disk).
2. In [developer.apple.com/account/resources/certificates](https://developer.apple.com/account/resources/certificates/list), create a **Developer ID Application** certificate and upload the CSR.
3. Download and double-click the `.cer` to add it to your login keychain.
4. In Keychain Access, select the certificate **and its private key**, right-click → **Export 2 items…** as `DeveloperID.p12` with a strong password.
5. Base64-encode it:
   ```bash
   base64 -i DeveloperID.p12 | pbcopy
   ```

### B. Create an app-specific password (for `notarytool`)
1. Go to [account.apple.com](https://account.apple.com) → **Sign-In and Security → App-Specific Passwords** → generate one named `world-notary`.

### C. Register iOS Identifiers & App Store Connect app (for TestFlight)
1. In [Certificates, Identifiers & Profiles → Identifiers](https://developer.apple.com/account/resources/identifiers/list):
   - Create App Group: `group.dev.abhia.world`
   - Create App ID: `dev.abhia.world` (enable **App Groups** → attach `group.dev.abhia.world`)
   - Create App ID: `dev.abhia.world.widgets` (enable **App Groups** → attach `group.dev.abhia.world`)
2. In [App Store Connect → Apps](https://appstoreconnect.apple.com/apps), click **+** → **New App**:
   - Platform: **iOS**
   - Name: **World** (or **World Mobile** if taken)
   - Bundle ID: `dev.abhia.world`
   - SKU: `dev-abhia-world`
3. In **Users and Access → Integrations → App Store Connect API → Team Keys**, create a key with **App Manager** role, download `AuthKey_<KEY_ID>.p8`, and note the **Key ID** and **Issuer ID**.

### D. Add GitHub Actions Secrets
Run `gh secret set` (or add in **Repo Settings → Secrets and variables → Actions**):

```bash
# Shared
gh secret set APPLE_TEAM_ID                    # 10-char Team ID from developer.apple.com/account

# macOS CLI + World.app signing & notarization (.github/workflows/release.yml)
gh secret set MACOS_CERT_P12_BASE64            # base64 of DeveloperID.p12
gh secret set MACOS_CERT_PASSWORD              # password used when exporting .p12
gh secret set MACOS_SIGN_IDENTITY              # e.g. "Developer ID Application: Abhi ... (TEAMID)"
gh secret set APPLE_ID                         # Apple Account email
gh secret set APPLE_APP_SPECIFIC_PASSWORD      # app-specific password from step B

# iOS TestFlight (.github/workflows/ios-testflight.yml)
gh secret set ASC_KEY_ID                       # e.g. ABC123DEF4
gh secret set ASC_ISSUER_ID                    # UUID from App Store Connect API page
gh secret set ASC_KEY_P8_BASE64                # base64 -i AuthKey_<KEY_ID>.p8
```

---

## 3. Cutting a Release

### macOS CLI + Linux CLI + `World.app` DMG + Browser Extension
Tag and push a version:

```bash
git tag v0.4.0
git push origin v0.4.0
```

`.github/workflows/release.yml` will:
- Build `world` for macOS arm64/x86_64 and Linux musl arm64/x86_64 (signed & notarized on macOS when secrets are present).
- Build `World.app` (`World-<tag>-darwin-arm64.dmg`, `World-<tag>-darwin-x86_64.dmg`, and `.zip` bundles), signed and notarized with stapled tickets.
- Package `browser-extension/` into `world-<tag>-browser-extension.zip`.
- Publish everything with `SHA256SUMS.txt` and GitHub build provenance attestations.

### iOS TestFlight
Either push an `ios-v*` tag or trigger **Actions → iOS TestFlight → Run workflow**:

```bash
git tag ios-v0.4.0
git push origin ios-v0.4.0
```

`.github/workflows/ios-testflight.yml` runs `xcodegen generate`, archives `WorldMobile` (embedding `WorldWidgetsExtension`) with automatic signing via your App Store Connect API key, and uploads straight to TestFlight.

### Local `World.app` DMG Build
```bash
./world-app/bundle-mac.sh --out dist/World.app --dmg dist/World.dmg --zip dist/World.zip
```

### Local Browser Extension Zip
```bash
./scripts/package-extension.sh dist
```
