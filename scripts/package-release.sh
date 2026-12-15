#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${1:-0.5.2}"
VERSION="${VERSION#v}"
BUILD_NUMBER="${2:-1}"
OUT_DIR="${3:-$ROOT_DIR/build/release}"
ARCH="$(uname -m)"

echo "==> Packaging Antigravity View v${VERSION} (build ${BUILD_NUMBER}, arch ${ARCH})..."
APP_VERSION="$VERSION" APP_BUILD_NUMBER="$BUILD_NUMBER" bash "$ROOT_DIR/scripts/bundle-app.sh" release

APP_DIR="$ROOT_DIR/build/Antigravity View.app"
CLI_BIN="$APP_DIR/Contents/MacOS/antigravity-view-cli"

if [ ! -d "$APP_DIR" ]; then
    echo "ERROR: App bundle not found at $APP_DIR" >&2
    exit 1
fi

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"

ZIP_NAME="AntigravityView-v${VERSION}-macos-${ARCH}.zip"
DMG_NAME="AntigravityView-v${VERSION}-macos-${ARCH}.dmg"
CLI_TAR_NAME="antigravity-view-cli-v${VERSION}-macos-${ARCH}.tar.gz"

echo "==> Creating ZIP archive: ${ZIP_NAME}"
ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$OUT_DIR/$ZIP_NAME"

echo "==> Creating DMG image: ${DMG_NAME}"
DMG_STAGING="$(mktemp -d "${TMPDIR:-/tmp}/antigravity-view-dmg.XXXXXX")"
trap 'rm -rf "$DMG_STAGING"' EXIT
cp -R "$APP_DIR" "$DMG_STAGING/"
ln -s /Applications "$DMG_STAGING/Applications"
hdiutil create \
    -volname "Antigravity View ${VERSION}" \
    -srcfolder "$DMG_STAGING" \
    -ov \
    -format UDZO \
    "$OUT_DIR/$DMG_NAME"

if [ -f "$CLI_BIN" ]; then
    echo "==> Creating CLI archive: ${CLI_TAR_NAME}"
    tar -C "$(dirname "$CLI_BIN")" -czf "$OUT_DIR/$CLI_TAR_NAME" "$(basename "$CLI_BIN")"
fi

echo "==> Generating SHA256SUMS.txt"
(
    cd "$OUT_DIR"
    shasum -a 256 "$DMG_NAME" "$ZIP_NAME" $([ -f "$CLI_TAR_NAME" ] && echo "$CLI_TAR_NAME") > SHA256SUMS.txt
)

echo "==> Release artifacts ready in: $OUT_DIR"
ls -lh "$OUT_DIR"
