#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

HOST_TRIPLE="$(rustc -vV | awk '/^host:/ { print $2 }')"
SIDECAR_BIN="$ROOT_DIR/src-tauri/binaries/antigravity-view-cli-${HOST_TRIPLE}"

# 1. Ensure sidecar binary exists (Tauri build script validates externalBin even in dev mode)
if [ ! -x "$SIDECAR_BIN" ]; then
    echo "==> Sidecar not found for ${HOST_TRIPLE}, building debug sidecar..."
    bash "$ROOT_DIR/scripts/build-sidecar.sh" debug "$HOST_TRIPLE"
fi

# 2. Stop locally bundled build/Antigravity View.app if running so tray icon doesn't duplicate
if pgrep -f "build/Antigravity View.app/Contents/MacOS/antigravity-view" >/dev/null 2>&1; then
    echo "==> Stopping locally bundled build/Antigravity View.app..."
    pkill -f "build/Antigravity View.app/Contents/MacOS/antigravity-view" 2>/dev/null || true
    sleep 0.3
fi

# 3. Pick a free Vite port (default 1420; auto-increment if occupied by another Tauri project)
DEV_PORT="${TAURI_DEV_PORT:-1420}"
while lsof -nP -iTCP:"$DEV_PORT" -sTCP:LISTEN >/dev/null 2>&1; do
    DEV_PORT=$((DEV_PORT + 1))
done
export TAURI_DEV_PORT="$DEV_PORT"

# 4. Launch Tauri 2 dev mode (Vite HMR for main + tray-popover, auto-reload on Rust edits)
echo "==> Starting Antigravity View in hot-reload dev mode (http://localhost:${DEV_PORT})..."
echo "    • Frontend (src/): instant Vite HMR in both main window & tray popover"
echo "    • Backend (src-tauri/src/): automatic incremental rebuild & restart"
exec pnpm tauri dev --config "{\"build\":{\"devUrl\":\"http://localhost:${DEV_PORT}\"}}" "$@"
