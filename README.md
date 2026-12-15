# Antigravity View

[![CI](https://github.com/lubezhang/antigravity-view/actions/workflows/ci.yml/badge.svg)](https://github.com/lubezhang/antigravity-view/actions/workflows/ci.yml)
[![Release](https://github.com/lubezhang/antigravity-view/actions/workflows/release.yml/badge.svg)](https://github.com/lubezhang/antigravity-view/actions/workflows/release.yml)
[![Latest Release](https://img.shields.io/github/v/release/lubezhang/antigravity-view)](https://github.com/lubezhang/antigravity-view/releases/latest)

A native macOS multi-account manager and CLI/MCP toolkit for **Antigravity** (Desktop, IDE, and `agy` CLI), built with **Swift 6** and **SwiftUI** with zero third-party package dependencies.

Antigravity View combines unified multi-account quota monitoring, smart account switching, real-time local token usage analytics, paid-pool runway estimation, Gemini endpoint speed testing, and an encrypted local 2FA vault in a lightweight native macOS app.

---

## Features

### Multi-Account Management & Smart Switching
- **Unified Client Support**: Manage accounts across Antigravity Desktop, Antigravity IDE, and `agy` CLI from one workspace.
- **Flexible Account Views**: Switch between Grid, List, and Compact views with search, subscription tier filters (`ULTRA`, `PRO`, `PLUS`, `FREE`), and sorting (tier, quota, creation time, last switched).
- **Live Quota Tracking & Projection**: Tracks 5-hour and weekly quota windows (Gemini, Claude / 3P, Carbon) with non-destructive local reset projection, weekly gating detection, and automatic background refresh.
- **Smart Auto-Switch & History**: Threshold-based account switching with anti-pingpong guards, switch audit history (last 200 events), batch delete with pause/resume, and a recoverable Recycle Bin.
- **Multi-Source Import & RT Extractor**: Import via OAuth, Refresh Token/JSON, deep links, or read-only local migration (`~/.cockpit_tools`), plus batch Refresh Token inspection/export via batch selection or Command Palette (`⌘K`).

### Real-Time Token Usage Analytics & Paid-Pool Runway Estimation
- **Zero-Lock Local Scanning**: Read-only incremental scanning of local Antigravity conversation databases (`~/.gemini/antigravity` and `~/.gemini/antigravity-cli`) with strict 128-bit `message_id` deduplication and exact vs. estimated token separation.
- **Rich Visual Breakdown**: Defaults to **Today** view with time-range filters (`Today`, `7d`, `30d`, `90d`, `365d`, `All`), session type filtering (`Main` / `Subagent` / `Other`), cache toggle, KPI overview, daily trend chart, paginated call detail table with per-conversation audit, 365-day activity heatmap, and model/workspace breakdowns.
- **Paid Account Pool Runway Estimator**:
  - Automatically **excludes free accounts** and unavailable accounts while weighting paid tiers (`PLUS 0.5×`, `PRO 1×`, `ULTRA 5X`, `ULTRA 20X`).
  - Computes real-time burn rates across switchable windows (`Auto`, `15m`, `1h`, `Today`, `24h`, `7d`) with 30-second incremental background updates.
  - Runs event-driven simulation up to 30 days accounting for multi-account rotation and automatic 5h/weekly quota resets, separating **Gemini shared pool** and **Claude / 3P pool** bottlenecks.
  - Self-calibrates per-account capacity against local SQLite quota history aligned to the exact observed time span, and deducts unreported post-refresh local spend on the active account.
- **14-Day Coverage Forecast & Rehydrate Hook**: Includes a 14-day Pro coverage forecast sheet and one-click management for the post-compaction context rehydrate hook.

### Gemini Speed Test & Security
- **Gemini Endpoint Speed Test**: Benchmarks latency and throughput across Gemini endpoints with system proxy detection, idle keep-alive probing, and local history persistence.
- **Encrypted 2FA Vault**: Local AES-256-GCM encrypted TOTP vault with 30-day key rotation, `otpauth://` URI parsing, live 6-digit code generation, and CoreImage QR export.
- **Native macOS Experience**: Menu bar status item, global Command Palette (`⌘K`), keyboard shortcuts, Dark/Light mode adaptive UI, local WebSocket automation server, and optional HTTP report server.

---

## Requirements

- **macOS 14.0** (Sonoma) or later
- **Swift 6.0** toolchain (Xcode 16+ or Swift 6 CLI tools)

---

## Quick Start

### 1. Build & Run in Development Mode (Hot Reload)

```bash
# Watch Sources/ & Package.swift, incrementally rebuild, and auto-restart Dev app
./scripts/dev-watch.sh

# Or build and launch once without watching
./scripts/dev-watch.sh --once
```

Optional flags for `dev-watch.sh`:
- `--no-activate`: Do not steal editor focus on reload
- `--data-dir <path>`: Run with an isolated data directory (`ANTIGRAVITY_VIEW_DATA_DIR`)

### 2. Build Release `.app` Bundle

```bash
./scripts/bundle-app.sh release
```

This builds both `AntigravityView` and `antigravity-view-cli`, bundles SwiftPM resources and app icons, ad-hoc signs the bundle, and outputs:

```text
build/Antigravity View.app
```

### 3. Run Unit Tests

```bash
swift test
```

---

## CLI & MCP Usage

`antigravity-view-cli` communicates with the running app over the local automation WebSocket server and also exposes an MCP stdio server for AI agents:

```bash
# Check connectivity to Antigravity View.app
antigravity-view-cli doctor --json

# List managed accounts
antigravity-view-cli account list antigravity --json

# Refresh quota for a specific account
antigravity-view-cli account quota antigravity <account_id> --refresh --json

# Switch account (and optionally launch client)
antigravity-view-cli account switch antigravity <account_id> --launch --json

# Start stdio MCP server
antigravity-view-cli mcp
```

---

## Architecture

```text
Sources/
├── AntigravityCore/       # Pure domain models, crypto, SQLite stores, quota projection, calibration & runway engines
├── AntigravityServices/   # OAuth, quota refresh scheduler, process/CDP control, token scanner, proxy, WS & HTTP servers
├── AntigravityView/       # Native macOS SwiftUI app, menu bar controller, command palette, analytics & speed test UI
└── AntigravityCLI/        # Standalone CLI & stdio MCP server
Tests/
├── AntigravityCoreTests/
└── AntigravityServicesTests/
scripts/
├── dev-watch.sh           # Fast incremental debug build & auto-reload launcher
├── bundle-app.sh          # Standalone macOS .app packager & ad-hoc signer (version-aware)
├── package-release.sh     # Release packager (.dmg, .zip, CLI .tar.gz, SHA256SUMS.txt)
├── release-version.py     # Semantic versioning, Release Notes & CHANGELOG.md automation
└── build-icon.sh          # AppIcon.icns generator
```

### Automated CI/CD & Releases
- **Pull Requests (`ci.yml`)**: Automatically builds and runs `swift test` on `macos-15`.
- **Pushes to `main` (`release.yml`)**: Automatically runs `swift test`, computes the next semantic version (`vX.Y.Z`) from Conventional Commits (`feat!:` / `BREAKING CHANGE` → major, `feat:` → minor, otherwise patch), packages `.dmg`, `.zip`, CLI `.tar.gz`, and `SHA256SUMS.txt`, updates `CHANGELOG.md`, tags the commit, and publishes a GitHub Release with structured release notes.
- **Manual Dispatch**: You can also trigger `Release` manually from the GitHub Actions tab with a custom bump strategy (`auto` / `patch` / `minor` / `major`) or explicit version override.

### Data & Privacy
- All account credentials, tokens, and 2FA secrets are stored locally under `~/.antigravity_view` (overridable via `ANTIGRAVITY_VIEW_DATA_DIR`) with `0600` file permissions and AES-256-GCM encryption.
- Token usage scanning is strictly read-only against local Antigravity conversation databases.

---

## License

TBD
