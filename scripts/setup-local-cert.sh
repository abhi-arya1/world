#!/usr/bin/env bash
# Create and trust a local macOS Code Signing certificate ("World Local Dev")
# in the login keychain so macOS TCC (Accessibility + Screen Recording) grants
# stay pinned across rebuilds without an Apple Developer account.
#
# Personal-use only: valid on Macs where you run this script.
set -euo pipefail

CERT_NAME="${WORLD_LOCAL_CERT_NAME:-World Local Dev}"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

[ "$(uname -s)" = "Darwin" ] || { echo "macOS only" >&2; exit 1; }

if security find-identity -v -p codesigning "$KEYCHAIN" 2>/dev/null | grep -Fq "\"$CERT_NAME\""; then
  echo "Code signing identity already exists & is trusted: $CERT_NAME"
  exit 0
fi

# If a previous broken/untrusted cert with the same CN exists, trust or replace it cleanly
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if security find-certificate -c "$CERT_NAME" -p "$KEYCHAIN" > "$TMP/existing.pem" 2>/dev/null && [ -s "$TMP/existing.pem" ]; then
  echo "Found existing '$CERT_NAME' cert in login keychain — ensuring root codeSign trust..."
  security add-trusted-cert -r trustRoot -p codeSign -k "$KEYCHAIN" "$TMP/existing.pem" || true
  if security find-identity -v -p codesigning "$KEYCHAIN" 2>/dev/null | grep -Fq "\"$CERT_NAME\""; then
    echo "Trusted existing identity: $CERT_NAME"
    exit 0
  fi
fi

cat > "$TMP/cert.cfg" <<CERTCFG
[ req ]
default_bits       = 2048
distinguished_name = req_dn
x509_extensions    = codesign_ext
prompt             = no

[ req_dn ]
CN = $CERT_NAME
O  = World Personal

[ codesign_ext ]
basicConstraints = critical, CA:false
keyUsage         = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
subjectKeyIdentifier = hash
CERTCFG

echo "Generating 10-year self-signed Code Signing cert: $CERT_NAME..."
openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
  -config "$TMP/cert.cfg" \
  -keyout "$TMP/key.pem" \
  -out "$TMP/cert.pem" 2>/dev/null

# macOS Keychain prefers legacy PKCS12 PBE when importing from OpenSSL 3
if openssl pkcs12 -help 2>&1 | grep -q -- '-legacy'; then
  openssl pkcs12 -export -legacy -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
    -passout pass:world-local -out "$TMP/cert.p12"
else
  openssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
    -passout pass:world-local -out "$TMP/cert.p12"
fi

echo "Importing into login keychain..."
security import "$TMP/cert.p12" -k "$KEYCHAIN" -P world-local \
  -T /usr/bin/codesign -T /usr/bin/security >/dev/null

# Explicitly pass -r trustRoot so self-signed cert is accepted by codesign & AMFI
echo "Marking '$CERT_NAME' trusted for Code Signing (macOS may prompt for password/Touch ID once)..."
security add-trusted-cert -r trustRoot -p codeSign -k "$KEYCHAIN" "$TMP/cert.pem"

echo "Installed & trusted: $CERT_NAME"
security find-identity -v -p codesigning "$KEYCHAIN" | grep -F "\"$CERT_NAME\"" || true
