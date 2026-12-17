#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

DEFAULT_VERSION="$(python3 -c 'import json; print(json.load(open("package.json", encoding="utf-8"))["version"])' 2>/dev/null || echo "0.6.0")"
VERSION="${1:-$DEFAULT_VERSION}"
VERSION="${VERSION#v}"
BUILD_NUMBER="${2:-1}"
OUT_DIR="${3:-$ROOT_DIR/build/release}"
TARGET_TRIPLE="${TARGET_TRIPLE:-$(rustc -vV | awk '/^host:/ { print $2 }')}"
case "$TARGET_TRIPLE" in
    aarch64-*) ARCH="arm64" ;;
    x86_64-*)  ARCH="x86_64" ;;
    *)         ARCH="$(uname -m)" ;;
esac

echo "==> Packaging Antigravity View v${VERSION} (build ${BUILD_NUMBER}, target ${TARGET_TRIPLE}, arch ${ARCH})..."
APP_VERSION="$VERSION" APP_BUILD_NUMBER="$BUILD_NUMBER" TARGET_TRIPLE="$TARGET_TRIPLE" bash "$ROOT_DIR/scripts/bundle-app.sh" release

APP_DIR="$ROOT_DIR/build/Antigravity View.app"
CLI_BIN="$APP_DIR/Contents/MacOS/antigravity-view-cli"

if [ ! -d "$APP_DIR" ]; then
    echo "ERROR: App bundle not found at $APP_DIR" >&2
    exit 1
fi

# Assert embedded CFBundleShortVersionString matches target release version
INFO_PLIST="$APP_DIR/Contents/Info.plist"
if [ -f "$INFO_PLIST" ] && [ -x /usr/libexec/PlistBuddy ]; then
    BUNDLED_VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$INFO_PLIST" 2>/dev/null || true)"
    if [ -n "$BUNDLED_VERSION" ] && [ "$BUNDLED_VERSION" != "$VERSION" ]; then
        echo "ERROR: Bundled CFBundleShortVersionString ($BUNDLED_VERSION) != expected version ($VERSION)" >&2
        exit 1
    fi
fi

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"

ZIP_NAME="AntigravityView-v${VERSION}-macos-${ARCH}.zip"
DMG_NAME="AntigravityView-v${VERSION}-macos-${ARCH}.dmg"
UPDATER_TAR_NAME="AntigravityView-v${VERSION}-macos-${ARCH}.app.tar.gz"
CLI_TAR_NAME="antigravity-view-cli-v${VERSION}-macos-${ARCH}.tar.gz"

echo "==> Creating ZIP archive: ${ZIP_NAME}"
ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$OUT_DIR/$ZIP_NAME"

echo "==> Creating Updater tar.gz archive: ${UPDATER_TAR_NAME}"
COPYFILE_DISABLE=1 tar -C "$(dirname "$APP_DIR")" -czf "$OUT_DIR/$UPDATER_TAR_NAME" "$(basename "$APP_DIR")"

CLEAN_SIGNING_KEY="$(printf '%s' "${TAURI_SIGNING_PRIVATE_KEY:-}" | python3 -c 'import sys; print(sys.stdin.read().strip(), end="")')"
if [ -n "$CLEAN_SIGNING_KEY" ]; then
    echo "==> Signing Updater archive with Tauri minisign: ${UPDATER_TAR_NAME}.sig"
    TAURI_SIGNING_PRIVATE_KEY="$CLEAN_SIGNING_KEY" pnpm tauri signer sign --app-version "$VERSION" "$OUT_DIR/$UPDATER_TAR_NAME"
    if [ ! -s "$OUT_DIR/${UPDATER_TAR_NAME}.sig" ]; then
        echo "ERROR: Expected non-empty signature file at $OUT_DIR/${UPDATER_TAR_NAME}.sig" >&2
        exit 1
    fi
elif [ "${REQUIRE_UPDATER_SIGNING:-false}" = "true" ] || [ "${REQUIRE_UPDATER_SIGNING:-0}" = "1" ]; then
    echo "ERROR: REQUIRE_UPDATER_SIGNING is enabled but TAURI_SIGNING_PRIVATE_KEY is empty" >&2
    exit 1
else
    echo "==> Skipping Tauri updater signing (TAURI_SIGNING_PRIVATE_KEY not set)"
fi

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
    shasum -a 256 "$DMG_NAME" "$ZIP_NAME" "$UPDATER_TAR_NAME" $([ -f "$CLI_TAR_NAME" ] && echo "$CLI_TAR_NAME") > SHA256SUMS.txt
    cp SHA256SUMS.txt "SHA256SUMS-macos-${ARCH}.txt"
)

echo "==> Release artifacts ready in: $OUT_DIR"
ls -lh "$OUT_DIR"
