#!/usr/bin/env bash
# Build the universal macOS DMG and name it the way the website expects.
#
#   scripts/release-mac.sh            # build → dist/MacCleanup-<version>-universal.dmg
#   scripts/release-mac.sh --publish  # …and upload it as GitHub release v<version> (needs `gh auth login`)
#
# The website's Docker build downloads
#   releases/download/v<version>/MacCleanup-<version>-universal.dmg
# (see MAC_URL in the Dockerfile), so the release tag and file name must match.
# Until that file exists, the site keeps serving the previous DMG.
#
# Not signed or notarized yet (Phase 15): macOS will ask first-time users to
# right-click → Open.
set -euo pipefail

[ "$(uname -s)" = Darwin ] || { echo "Run this on a Mac: DMGs can only be built on macOS." >&2; exit 1; }
cd "$(dirname "$0")/.."

VERSION=$(node -p "require('./src-tauri/tauri.conf.json').version")
PRODUCT=$(node -p "require('./src-tauri/tauri.conf.json').productName")
OUT="dist/MacCleanup-${VERSION}-universal.dmg"
echo "Building ${PRODUCT} ${VERSION} (universal)…"

rustup target add aarch64-apple-darwin x86_64-apple-darwin
npm ci
npm run tauri build -- --target universal-apple-darwin --bundles dmg

BUILT="src-tauri/target/universal-apple-darwin/release/bundle/dmg/${PRODUCT}_${VERSION}_universal.dmg"
[ -f "$BUILT" ] || { echo "Expected DMG not found: $BUILT" >&2; exit 1; }
mkdir -p dist
cp "$BUILT" "$OUT"

echo
echo "✓ $OUT"
shasum -a 256 "$OUT"
echo
echo "Check it: open \"$OUT\" → drag to Applications → the new amber MacBot icon and the 3.0 UI should appear."

if [ "${1:-}" = "--publish" ]; then
  gh release create "v${VERSION}" "$OUT" \
    --repo jangirpiyush008-hash/cleanup \
    --title "Mac Cleaner ${VERSION}" \
    --notes "Mac Cleaner ${VERSION}. Universal build (Apple Silicon and Intel), macOS 12 or later. Not notarized yet: right-click the app and choose Open the first time."
  echo "✓ Published v${VERSION}. Redeploy the website so its Docker build picks the DMG up."
else
  echo "To publish: scripts/release-mac.sh --publish   (or upload $OUT to a GitHub release tagged v${VERSION})"
fi
