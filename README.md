# Antigravity View

[![CI](https://github.com/lubezhang/antigravity-view/actions/workflows/ci.yml/badge.svg)](https://github.com/lubezhang/antigravity-view/actions/workflows/ci.yml)
[![Release](https://github.com/lubezhang/antigravity-view/actions/workflows/release.yml/badge.svg)](https://github.com/lubezhang/antigravity-view/actions/workflows/release.yml)
[![Latest Release](https://img.shields.io/github/v/release/lubezhang/antigravity-view)](https://github.com/lubezhang/antigravity-view/releases/latest)

A native macOS multi-account manager, local token usage analyzer, and CLI/MCP automation toolkit for **Antigravity** (Desktop, IDE, and `agy` CLI). Built with **Swift 6** and **SwiftUI** with zero third-party package dependencies.

## Quick Facts

| Property | Value |
| :--- | :--- |
| **Platform** | macOS 14.0+ (Sonoma or later); prebuilt CI releases target Apple Silicon (`arm64`) |
| **Tech Stack** | Swift 6.0, SwiftUI, SwiftPM (zero external dependencies) |
| **App Bundle** | `/Applications/Antigravity View.app` (`CFBundleIdentifier`: `com.antigravity.view`) |
| **Embedded CLI** | `/Applications/Antigravity View.app/Contents/MacOS/antigravity-view-cli` |
| **MCP Server** | Stdio JSON-RPC 2.0 via `antigravity-view-cli mcp` (connects to running app) |
| **Data Directory** | `~/.antigravity_view` (override via `ANTIGRAVITY_VIEW_DATA_DIR`, `0600`, AES-256-GCM) |
| **Signing Status** | Ad-hoc signed (not Apple-notarized); use `scripts/install.sh` or `xattr` to avoid Gatekeeper blocks |
| **Deep Link Scheme** | `antigravity-view://` |

---

## For AI Agents

If you are an AI agent installing, operating, or integrating with Antigravity View on macOS:

1. **Install app + link CLI (no Gatekeeper prompt):**
   ```bash
   curl -fsSL https://raw.githubusercontent.com/lubezhang/antigravity-view/main/scripts/install.sh | bash -s -- --link-cli
   ```
2. **Verify the running app and automation bridge:**
   ```bash
   antigravity-view-cli doctor --json
   ```
3. **Print built-in agent skill summary:**
   ```bash
   antigravity-view-cli skill
   ```
4. **Fix browser-downloaded Gatekeeper block (`"Antigravity View.app" Not Opened`):**
   ```bash
   xattr -dr com.apple.quarantine "/Applications/Antigravity View.app"
   ```
5. **Connect via MCP** using the stdio server configuration in [MCP Server Integration](#mcp-server-integration).

> **Prerequisite for CLI & MCP:** `Antigravity View.app` must be running because `antigravity-view-cli` communicates with the app over its local automation WebSocket server. All CLI commands support `--json` for machine-readable output and exit with code `1` on error.

---

## Installation

### Option 1: One-Line Terminal Install (Recommended — No Gatekeeper Prompt)

Downloading via `curl` avoids macOS browser quarantine, verifies `SHA256SUMS.txt`, safely stops any running instance, and installs **Antigravity View.app** into `/Applications`:

```bash
curl -fsSL https://raw.githubusercontent.com/lubezhang/antigravity-view/main/scripts/install.sh | bash
```

Optional flags (pass after `bash -s --`):

| Flag | Description |
| :--- | :--- |
| `--link-cli` | Symlink `antigravity-view-cli` into `/opt/homebrew/bin`, `/usr/local/bin`, or `~/.local/bin` |
| `--version <ver>` | Install a specific release tag (e.g. `v0.6.0` or `0.6.0`); defaults to latest |
| `--dir <path>` | Custom target directory (default: `/Applications`) |
| `--no-launch` | Do not launch the app after installation |

### Option 2: Manual Download (GitHub Releases)

1. Download the latest `.dmg` or `.zip` from [GitHub Releases](https://github.com/lubezhang/antigravity-view/releases/latest) and drag **Antigravity View.app** into `/Applications`.
2. Because CI builds are ad-hoc signed (no paid Apple Developer notarization), macOS Gatekeeper may show `"Antigravity View.app" Not Opened` on first launch. Allow it using either method:
   - **Terminal (fastest):**
     ```bash
     xattr -dr com.apple.quarantine "/Applications/Antigravity View.app"
     ```
   - **System Settings (GUI):** Click **Done** on the alert → open **System Settings → Privacy & Security** → scroll to **Security** → click **Open Anyway** and confirm.

---

## CLI Reference

Binary: `antigravity-view-cli` (embedded inside `/Applications/Antigravity View.app/Contents/MacOS/antigravity-view-cli`). Pass `--json` to any command for structured output.

| Command | Description |
| :--- | :--- |
| `antigravity-view-cli doctor --json` | Verify connectivity to the running `Antigravity View.app` |
| `antigravity-view-cli account platforms --json` | List supported client platforms |
| `antigravity-view-cli account list <platform> --json` | List accounts for `<platform>` (`antigravity`, `antigravity_ide`, or `cli`; default: `antigravity`) |
| `antigravity-view-cli account quota <platform> <account_id> [--refresh] --json` | Read cached quota (or force live refresh with `--refresh`) |
| `antigravity-view-cli account switch <platform> <account_id> [--launch] --json` | Switch active account (add `--launch` to start/relaunch the client) |
| `antigravity-view-cli t3code instances --json` | List detected T3 Code instances |
| `antigravity-view-cli t3code providers --json` | List T3 Code providers |
| `antigravity-view-cli t3code switch <driver> <account_id> --json` | Switch a T3 Code provider account |
| `antigravity-view-cli mcp` | Start the stdio JSON-RPC 2.0 MCP server |
| `antigravity-view-cli skill` | Print concise CLI & MCP instructions for AI agents |

---

## MCP Server Integration

Register `antigravity-view-cli mcp` in any MCP-compatible client (Antigravity, Claude Desktop, Cursor, Codex, etc.):

```json
{
  "mcpServers": {
    "antigravity-view": {
      "command": "/Applications/Antigravity View.app/Contents/MacOS/antigravity-view-cli",
      "args": ["mcp"]
    }
  }
}
```

### Exposed MCP Tools

| Tool Name | Key Arguments | Description |
| :--- | :--- | :--- |
| `check_connection` | *(none)* | Check health and connectivity to `Antigravity View.app` |
| `list_platforms` | *(none)* | List available client platforms |
| `list_accounts` | `platform?` (`antigravity` \| `antigravity_ide` \| `cli`) | List managed accounts for a platform |
| `get_account_quota` | `accountId`, `platform?` | Get cached quota status for an account |
| `refresh_account_quota` | `accountId`, `platform?` | Trigger live quota refresh for an account |
| `switch_account` | `accountId`, `platform?`, `launchAfterSwitch?` | Switch active account and optionally launch client |
| `list_t3code_instances` | *(none)* | List detected T3 Code instances |
| `list_t3code_providers` | `t3InstanceId?`, `driver?` | List providers for T3 Code instances |
| `switch_t3code_provider_account` | `accountId`, `driver?`, `providerInstanceId?`, `t3InstanceId?` | Switch provider account in T3 Code |

---

## Features

### Multi-Account Management & Smart Switching
- **Unified Client Support**: Manage accounts across Antigravity Desktop, Antigravity IDE, and `agy` CLI from one workspace.
- **Flexible Views & Filters**: Grid, List, and Compact layouts with search, subscription tier filters (`ULTRA`, `PRO`, `PLUS`, `FREE`), and sorting (tier, quota, creation time, last switched).
- **Live Quota Tracking & Projection**: 5-hour and weekly quota windows (Gemini, Claude / 3P, Carbon) with non-destructive local reset projection, weekly gating detection, and background refresh.
- **Smart Auto-Switch & Safety**: Threshold-based auto-switching with anti-pingpong guards, 200-event switch audit history, batch delete with pause/resume, and a recoverable Recycle Bin.
- **Multi-Source Import & RT Extractor**: Import via OAuth, Refresh Token/JSON, deep links, or read-only migration from `~/.cockpit_tools`; inspect/export Refresh Tokens via batch selection or Command Palette (`⌘K`).

### Real-Time Token Usage Analytics & Paid-Pool Runway Estimation
- **Zero-Lock Local Scanning**: Read-only incremental scanning of `~/.gemini/antigravity` and `~/.gemini/antigravity-cli` with 128-bit `message_id` deduplication and exact vs. estimated token separation.
- **Usage Breakdown**: Defaults to **Today** with range filters (`Today`, `7d`, `30d`, `90d`, `365d`, `All`), session type filters (`Main` / `Subagent` / `Other`), cache toggle, KPI overview, daily trends, paginated call audit table, 365-day heatmap, and model/workspace breakdowns.
- **Paid Account Pool Runway Estimator**:
  - Excludes free and unavailable accounts; weights paid tiers (`PLUS 0.5×`, `PRO 1×`, `ULTRA 5X`, `ULTRA 20X`).
  - Switchable burn-rate windows (`Auto`, `15m`, `1h`, `Today`, `24h`, `7d`) with 30-second incremental updates.
  - Event-driven simulation up to 30 days accounting for rotation and 5h/weekly resets across **Gemini shared pool** and **Claude / 3P pool** bottlenecks.
  - Self-calibrates per-account capacity against local SQLite quota history and deducts unreported post-refresh local spend.
- **14-Day Coverage Forecast & Rehydrate Hook**: 14-day Pro coverage forecast sheet and one-click management for the post-compaction context rehydrate hook.

### Gemini Speed Test & Security
- **Gemini Endpoint Speed Test**: Benchmarks latency and throughput across Gemini endpoints with system proxy detection, idle keep-alive probing, and local history.
- **Encrypted 2FA Vault**: Local AES-256-GCM encrypted TOTP vault with 30-day key rotation, `otpauth://` URI parsing, live 6-digit codes, and CoreImage QR export.
- **Native macOS UX**: Menu bar status item, Command Palette (`⌘K`), keyboard shortcuts, Dark/Light mode, local WebSocket automation server, and optional HTTP report server.

---

## Development & Build from Source

**Requirements:** macOS 14.0+, Swift 6.0 toolchain (Xcode 16+ or Swift 6 CLI tools).

| Task | Command |
| :--- | :--- |
| Run unit tests | `swift test` |
| Dev mode with hot reload | `./scripts/dev-watch.sh` (`--once`, `--no-activate`, `--data-dir <path>`) |
| Build release `.app` bundle | `./scripts/bundle-app.sh release` → outputs `build/Antigravity View.app` |
| Package release artifacts | `./scripts/package-release.sh <version> <build_number>` → outputs `.dmg`, `.zip`, CLI `.tar.gz`, `SHA256SUMS.txt` |

### Repository Layout

```text
Sources/
├── AntigravityCore/       # Pure domain models, crypto, SQLite stores, quota projection, calibration & runway engines
├── AntigravityServices/   # OAuth, quota refresh scheduler, process/CDP control, token scanner, proxy, WS & HTTP servers
├── AntigravityView/       # Native macOS SwiftUI app, menu bar controller, command palette, analytics & speed test UI
└── AntigravityCLI/        # Standalone CLI & stdio MCP server (AntigravityCLIMain, AutomationWsClient, StdioMcpServer)
Tests/
├── AntigravityCoreTests/
└── AntigravityServicesTests/
scripts/
├── install.sh             # One-line macOS installer (SHA-256 verification & quarantine cleanup)
├── dev-watch.sh           # Fast incremental debug build & auto-reload launcher
├── bundle-app.sh          # Standalone macOS .app packager & ad-hoc signer (version-aware)
├── package-release.sh     # Release packager (.dmg, .zip, CLI .tar.gz, SHA256SUMS.txt)
├── release-version.py     # Semantic versioning, Release Notes & CHANGELOG.md automation
└── build-icon.sh          # AppIcon.icns generator
```

### Environment Variables & Local Paths

| Variable / Path | Purpose |
| :--- | :--- |
| `ANTIGRAVITY_VIEW_DATA_DIR` | Override default data directory (`~/.antigravity_view`) |
| `ANTIGRAVITY_VIEW_TEST_DATA_DIR` | Higher-priority data directory override for isolated test runs |
| `ANTIGRAVITY_VIEW_DEV_RELOAD=1` | Enable dev-reload mode (set automatically by `scripts/dev-watch.sh`) |
| `ANTIGRAVITY_VIEW_DEV_NO_ACTIVATE=1` | Prevent dev app from stealing focus on launch |
| `~/.antigravity_view` | Encrypted credentials, tokens, 2FA vault, SQLite stores (`0600`) |
| `~/.gemini/antigravity` & `~/.gemini/antigravity-cli` | Read-only local Antigravity conversation DBs scanned for token usage |

### Automated CI/CD & Releases
- **Pull Requests (`.github/workflows/ci.yml`)**: Builds and runs `swift test` on `macos-15`.
- **Pushes to `main` (`.github/workflows/release.yml`)**: Runs `swift test`, computes next SemVer tag (`vX.Y.Z`) from Conventional Commits (`feat!:` / `BREAKING CHANGE` → major, `feat:` → minor, otherwise patch), packages `.dmg`, `.zip`, CLI `.tar.gz`, and `SHA256SUMS.txt`, updates `CHANGELOG.md`, tags the commit, and publishes a GitHub Release.
- **Manual Dispatch**: Trigger `Release` from GitHub Actions with `bump` (`auto` / `patch` / `minor` / `major`) or `custom_version`.

---

## Troubleshooting

| Symptom | Cause | Fix |
| :--- | :--- | :--- |
| `"Antigravity View.app" Not Opened` / malware warning | Browser-downloaded app has `com.apple.quarantine` and CI builds are ad-hoc signed | Run `xattr -dr com.apple.quarantine "/Applications/Antigravity View.app"`, or allow via **System Settings → Privacy & Security → Open Anyway**, or reinstall via `scripts/install.sh` |
| `antigravity-view-cli doctor` fails to connect | `Antigravity View.app` is not running | Launch `/Applications/Antigravity View.app` first, then retry |
| `install.sh` 404 on Intel Mac (`x86_64`) | Prebuilt GitHub Releases target Apple Silicon (`arm64`) | Build from source with `./scripts/bundle-app.sh release` |

---

## License

TBD
