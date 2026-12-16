#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

CONFIG="${1:-release}"
DEFAULT_VERSION="$(python3 -c 'import json; print(json.load(open("package.json", encoding="utf-8"))["version"])' 2>/dev/null || echo "0.6.0")"
APP_VERSION="${APP_VERSION:-$DEFAULT_VERSION}"
APP_VERSION="${APP_VERSION#v}"
APP_BUILD_NUMBER="${APP_BUILD_NUMBER:-1}"
HOST_TRIPLE="$(rustc -vV | awk '/^host:/ { print $2 }')"
TARGET_TRIPLE="${TARGET_TRIPLE:-$HOST_TRIPLE}"

python3 "$ROOT_DIR/scripts/sync-version.py" "$APP_VERSION"

echo "==> Building sidecar antigravity-view-cli (${CONFIG}, ${TARGET_TRIPLE})..."
bash "$ROOT_DIR/scripts/build-sidecar.sh" "$CONFIG" "$TARGET_TRIPLE"

echo "==> Building Tauri 2 application bundle (${CONFIG}, ${TARGET_TRIPLE})..."
TAURI_ARGS=(tauri build --bundles app)
if [ "$CONFIG" != "release" ]; then
    TAURI_ARGS+=(--debug)
fi
if [ "$TARGET_TRIPLE" = "$HOST_TRIPLE" ]; then
    pnpm "${TAURI_ARGS[@]}"
    TAURI_APP="$ROOT_DIR/src-tauri/target/${CONFIG}/bundle/macos/Antigravity View.app"
else
    pnpm "${TAURI_ARGS[@]}" --target "$TARGET_TRIPLE"
    TAURI_APP="$ROOT_DIR/src-tauri/target/${TARGET_TRIPLE}/${CONFIG}/bundle/macos/Antigravity View.app"
fi

if [ ! -d "$TAURI_APP" ]; then
    echo "ERROR: Built .app bundle not found at $TAURI_APP" >&2
    exit 1
fi

OUT_APP="$ROOT_DIR/build/Antigravity View.app"
mkdir -p "$ROOT_DIR/build"
rm -rf "$OUT_APP"
cp -R "$TAURI_APP" "$OUT_APP"

# Update CFBundleVersion with CI build number when provided
INFO_PLIST="$OUT_APP/Contents/Info.plist"
if [ -f "$INFO_PLIST" ] && [ -x /usr/libexec/PlistBuddy ]; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${APP_BUILD_NUMBER}" "$INFO_PLIST" 2>/dev/null || \
        /usr/libexec/PlistBuddy -c "Add :CFBundleVersion string ${APP_BUILD_NUMBER}" "$INFO_PLIST"
fi

# Ensure ad-hoc signature when no Apple Developer signing identity is configured
if [ -z "${APPLE_SIGNING_IDENTITY:-}" ] && command -v codesign >/dev/null 2>&1; then
    echo "==> Applying ad-hoc codesign to $OUT_APP..."
    codesign --force --deep --sign - "$OUT_APP"
fi

echo "==> Bundle ready: $OUT_APP"
ls -la "$OUT_APP/Contents/MacOS"
