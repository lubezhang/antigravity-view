#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

PROFILE="${1:-release}"
HOST_TRIPLE="$(rustc -vV | awk '/^host:/ { print $2 }')"
TARGET_TRIPLE="${2:-$HOST_TRIPLE}"

BIN_DIR="$ROOT_DIR/src-tauri/binaries"
mkdir -p "$BIN_DIR"

CARGO_ARGS=(build --manifest-path "$ROOT_DIR/src-tauri/Cargo.toml" -p antigravity-cli)
if [ "$PROFILE" = "release" ]; then
    CARGO_ARGS+=(--release)
fi

if [ "$TARGET_TRIPLE" = "$HOST_TRIPLE" ]; then
    echo "==> Building antigravity-view-cli (${PROFILE}, host=${TARGET_TRIPLE})..."
    cargo "${CARGO_ARGS[@]}"
    SRC_BIN="$ROOT_DIR/src-tauri/target/${PROFILE}/antigravity-view-cli"
else
    echo "==> Building antigravity-view-cli (${PROFILE}, target=${TARGET_TRIPLE})..."
    cargo "${CARGO_ARGS[@]}" --target "$TARGET_TRIPLE"
    SRC_BIN="$ROOT_DIR/src-tauri/target/${TARGET_TRIPLE}/${PROFILE}/antigravity-view-cli"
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
