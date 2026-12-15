#!/usr/bin/env bash
set -euo pipefail

REPO="${ANTIGRAVITY_VIEW_REPO:-lubezhang/antigravity-view}"
APP_NAME="Antigravity View.app"
PROCESS_NAME="AntigravityView"
CLI_NAME="antigravity-view-cli"
INSTALL_DIR="/Applications"
VERSION=""
NO_LAUNCH=0
LINK_CLI=0

usage() {
    cat <<EOF
Antigravity View Installer for macOS (14.0+)

Downloads a GitHub Release archive via curl (avoiding macOS browser quarantine),
verifies its SHA-256 checksum, installs "${APP_NAME}" into ${INSTALL_DIR},
and strips any com.apple.quarantine attribute.

Usage:
  curl -fsSL https://raw.githubusercontent.com/${REPO}/main/scripts/install.sh | bash
  curl -fsSL https://raw.githubusercontent.com/${REPO}/main/scripts/install.sh | bash -s -- [options]

Options:
  --version <ver>   Install a specific release tag (e.g. v0.6.0 or 0.6.0); default: latest
  --dir <path>      Target Applications directory (default: /Applications)
  --link-cli        Symlink ${CLI_NAME} into /opt/homebrew/bin, /usr/local/bin, or ~/.local/bin
  --no-launch       Do not open ${APP_NAME} after installation
  -h, --help        Show this help message
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version)
            if [ $# -lt 2 ]; then
                echo "ERROR: --version requires an argument." >&2
                exit 1
            fi
            VERSION="$2"
            shift 2
            ;;
        --dir)
            if [ $# -lt 2 ]; then
                echo "ERROR: --dir requires an argument." >&2
                exit 1
            fi
            INSTALL_DIR="$2"
            shift 2
            ;;
        --link-cli)
            LINK_CLI=1
            shift
            ;;
        --no-launch)
            NO_LAUNCH=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "ERROR: Unknown option: $1" >&2
            echo "Run with --help to see available options." >&2
            exit 1
            ;;
    esac
done

if [ "$(uname -s)" != "Darwin" ]; then
    echo "ERROR: Antigravity View only supports macOS (14.0+)." >&2
    exit 1
fi

MACOS_VER="$(sw_vers -productVersion)"
MACOS_MAJOR="${MACOS_VER%%.*}"
if [ "$MACOS_MAJOR" -lt 14 ] 2>/dev/null; then
    echo "ERROR: macOS 14.0 (Sonoma) or later is required (detected ${MACOS_VER})." >&2
    exit 1
fi

ARCH="$(uname -m)"

resolve_tag() {
    if [ -n "$VERSION" ]; then
        echo "v${VERSION#v}"
        return 0
    fi

    local effective_url
    effective_url="$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest")"
    case "$effective_url" in
        */releases/tag/*)
            echo "${effective_url##*/}"
            return 0
            ;;
        *)
            echo "ERROR: Failed to resolve latest release tag from ${effective_url}" >&2
            return 1
            ;;
    esac
}

TAG="$(resolve_tag)"
ZIP_NAME="AntigravityView-${TAG}-macos-${ARCH}.zip"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
ZIP_URL="${BASE_URL}/${ZIP_NAME}"
SHA_URL="${BASE_URL}/SHA256SUMS.txt"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/antigravity-view-install.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "==> Installing Antigravity View ${TAG} (${ARCH})..."
echo "==> Downloading ${ZIP_NAME}..."
if ! curl -fL --progress-bar "$ZIP_URL" -o "$TMP_DIR/$ZIP_NAME"; then
    echo "" >&2
    echo "ERROR: Could not download ${ZIP_URL}" >&2
    if [ "$ARCH" != "arm64" ]; then
        echo "Note: Prebuilt releases currently target Apple Silicon (arm64). On ${ARCH}, build from source with:" >&2
        echo "  git clone https://github.com/${REPO}.git && cd antigravity-view && ./scripts/bundle-app.sh release" >&2
    fi
    exit 1
fi

echo "==> Verifying SHA-256 checksum..."
if curl -fsSL "$SHA_URL" -o "$TMP_DIR/SHA256SUMS.txt"; then
    EXPECTED_SHA="$(awk -v name="$ZIP_NAME" '$2 == name { print $1; exit }' "$TMP_DIR/SHA256SUMS.txt")"
    if [ -n "$EXPECTED_SHA" ]; then
        ACTUAL_SHA="$(shasum -a 256 "$TMP_DIR/$ZIP_NAME" | awk '{ print $1 }')"
        if [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
            echo "ERROR: SHA-256 mismatch for ${ZIP_NAME}!" >&2
            echo "  Expected: ${EXPECTED_SHA}" >&2
            echo "  Actual:   ${ACTUAL_SHA}" >&2
            exit 1
        fi
        echo "    SHA-256 OK (${ACTUAL_SHA})"
    else
        echo "    Warning: ${ZIP_NAME} not listed in SHA256SUMS.txt, skipping checksum check."
    fi
else
    echo "    Warning: SHA256SUMS.txt not found for ${TAG}, skipping checksum check."
fi

echo "==> Extracting ${APP_NAME}..."
mkdir -p "$TMP_DIR/extract"
ditto -x -k "$TMP_DIR/$ZIP_NAME" "$TMP_DIR/extract"

SRC_APP="$TMP_DIR/extract/$APP_NAME"
if [ ! -d "$SRC_APP" ]; then
    echo "ERROR: Extracted archive does not contain ${APP_NAME}." >&2
    exit 1
fi

xattr -dr com.apple.quarantine "$SRC_APP" 2>/dev/null || true

if pgrep -x "$PROCESS_NAME" >/dev/null 2>&1; then
    echo "==> Quitting running ${APP_NAME}..."
    osascript -e 'tell application "Antigravity View" to quit' >/dev/null 2>&1 || true
    for _ in 1 2 3 4 5 6; do
        if ! pgrep -x "$PROCESS_NAME" >/dev/null 2>&1; then
            break
        fi
        sleep 0.5
    done
    if pgrep -x "$PROCESS_NAME" >/dev/null 2>&1; then
        pkill -x "$PROCESS_NAME" >/dev/null 2>&1 || true
        sleep 0.5
    fi
fi

DEST_APP="${INSTALL_DIR%/}/${APP_NAME}"
echo "==> Installing to ${DEST_APP}..."

run_install_cmd() {
    if [ -d "$INSTALL_DIR" ] && [ -w "$INSTALL_DIR" ]; then
        "$@"
    elif [ ! -d "$INSTALL_DIR" ] && mkdir -p "$INSTALL_DIR" 2>/dev/null; then
        "$@"
    else
        sudo "$@"
    fi
}

if [ ! -d "$INSTALL_DIR" ]; then
    run_install_cmd mkdir -p "$INSTALL_DIR"
fi
run_install_cmd rm -rf "$DEST_APP"
run_install_cmd mv "$SRC_APP" "$DEST_APP"
run_install_cmd xattr -dr com.apple.quarantine "$DEST_APP" 2>/dev/null || true

if [ "$LINK_CLI" -eq 1 ]; then
    CLI_SRC="${DEST_APP}/Contents/MacOS/${CLI_NAME}"
    if [ -x "$CLI_SRC" ]; then
        LINK_DIR=""
        if [ -d "/opt/homebrew/bin" ] && [ -w "/opt/homebrew/bin" ]; then
            LINK_DIR="/opt/homebrew/bin"
        elif [ -d "/usr/local/bin" ] && [ -w "/usr/local/bin" ]; then
            LINK_DIR="/usr/local/bin"
        else
            LINK_DIR="$HOME/.local/bin"
            mkdir -p "$LINK_DIR"
        fi
        ln -sf "$CLI_SRC" "${LINK_DIR}/${CLI_NAME}"
        echo "==> Linked CLI: ${LINK_DIR}/${CLI_NAME}"
        case ":$PATH:" in
            *":${LINK_DIR}:"*) ;;
            *)
                echo "    Note: Add ${LINK_DIR} to your PATH to run '${CLI_NAME}' directly."
                ;;
        esac
    fi
fi

echo "==> Successfully installed Antigravity View ${TAG} to ${DEST_APP}!"

if [ "$NO_LAUNCH" -eq 0 ]; then
    echo "==> Launching ${APP_NAME}..."
    open "$DEST_APP"
fi
