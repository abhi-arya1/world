# Releasing World

World ships a single pure-Rust CLI/daemon binary (`world`) bundled with the optional Go Tailscale helper (`world-tsnet`) for:

- `darwin-arm64` (Apple Silicon macOS)
- `darwin-x86_64` (Intel macOS)
- `linux-x86_64` (static musl)
- `linux-arm64` (static musl)

## Release Checklist

1. Add a plain-English `## vX.Y.Z` section to `site/src/content/docs/docs/changelog.mdx` (at least 2 bullet items).
2. Run the dry-run release check:
   ```bash
   ./scripts/cut-release.sh X.Y.Z --dry-run
   ```
3. Cut and push the release tag:
   ```bash
   ./scripts/cut-release.sh X.Y.Z
   ```
4. GitHub Actions (`.github/workflows/release.yml`) will:
   - Run `./scripts/guardrails.sh` and verify `Cargo.toml` matches the tag.
   - Build Linux static musl (`x86_64`, `arm64`) tarballs (`world` + `world-tsnet`) and macOS (`arm64`, `x86_64`) tarballs packaging a headless `World.app` bundle (`dev.abhia.world`) with `world` + `world-tsnet` inside.
   - Sign & notarize `World.app` when Developer ID secrets are configured.
   - Publish `SHA256SUMS.txt`, build provenance attestations, and the GitHub Release.
   - Verify `https://world.abhia.dev/install.sh`, `/SKILL.md`, and release checksums.
5. Update any remote machines on your tailnet:
   ```bash
   world -S <host> sh 'world update && world server restart'
   ```

## Optional macOS Signing Secrets

Configure these GitHub Actions secrets to enable Developer ID signing and notarization on macOS CLI releases:
- `MACOS_CERT_P12_BASE64`, `MACOS_CERT_PASSWORD`, `MACOS_SIGN_IDENTITY`
- `ASC_KEY_ID`, `ASC_ISSUER_ID`, `ASC_KEY_P8_BASE64` (or `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_SPECIFIC_PASSWORD`)
