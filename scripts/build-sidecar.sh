#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

PROFILE="${1:-release}"
TARGET_TRIPLE="${2:-$(rustc -vV | awk '/^host:/ { print $2 }')}"

BIN_DIR="$ROOT_DIR/src-tauri/binaries"
mkdir -p "$BIN_DIR"

if [ "$PROFILE" = "release" ]; then
    echo "==> Building antigravity-view-cli (release, target=${TARGET_TRIPLE})..."
    cargo build --manifest-path "$ROOT_DIR/src-tauri/Cargo.toml" --release -p antigravity-cli --target "$TARGET_TRIPLE"
    SRC_BIN="$ROOT_DIR/src-tauri/target/${TARGET_TRIPLE}/release/antigravity-view-cli"
else
    echo "==> Building antigravity-view-cli (debug, target=${TARGET_TRIPLE})..."
    cargo build --manifest-path "$ROOT_DIR/src-tauri/Cargo.toml" -p antigravity-cli --target "$TARGET_TRIPLE"
    SRC_BIN="$ROOT_DIR/src-tauri/target/${TARGET_TRIPLE}/debug/antigravity-view-cli"
fi

EXT=""
case "$TARGET_TRIPLE" in
    *windows*) EXT=".exe" ;;
esac

DEST_BIN="$BIN_DIR/antigravity-view-cli-${TARGET_TRIPLE}${EXT}"
cp "${SRC_BIN}${EXT}" "$DEST_BIN"
if [ -z "$EXT" ]; then
    chmod +x "$DEST_BIN"
fi
echo "==> Sidecar CLI staged: $DEST_BIN"
