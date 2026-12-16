# Antigravity View

[![CI](https://github.com/lubezhang/antigravity-view/actions/workflows/ci.yml/badge.svg)](https://github.com/lubezhang/antigravity-view/actions/workflows/ci.yml)
[![Release](https://github.com/lubezhang/antigravity-view/actions/workflows/release.yml/badge.svg)](https://github.com/lubezhang/antigravity-view/actions/workflows/release.yml)
[![Latest Release](https://img.shields.io/github/v/release/lubezhang/antigravity-view)](https://github.com/lubezhang/antigravity-view/releases/latest)

A lightweight desktop multi-account manager, local token usage analyzer, Gemini endpoint speed tester, and CLI/MCP automation toolkit for **Antigravity** (Desktop, IDE, and `agy` CLI). Built on **Tauri 2**, **Rust**, and **React 19 + TypeScript**, preserving 100% byte-level compatibility with `~/.antigravity_view`.

## Quick Facts

| Property | Value |
| :--- | :--- |
| **Platform** | macOS 14.0+ (Apple Silicon / Intel) & Windows 10/11 (x64) |
| **Tech Stack** | Tauri 2, Rust Cargo Workspace (Tokio, Rusqlite, Hyper/Rustls), React 19, TypeScript, Tailwind CSS v4 |
| **App Bundle** | `/Applications/Antigravity View.app` (`identifier`: `com.antigravity.view`) |
| **Embedded CLI** | `/Applications/Antigravity View.app/Contents/MacOS/antigravity-view-cli` (Tauri Sidecar) |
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

> **Prerequisite for CLI & MCP:** `Antigravity View.app` must be running because `antigravity-view-cli` communicates with the app over its local automation WebSocket server (`ws://127.0.0.1:19528`). All CLI commands support `--json` for machine-readable output and exit with code `1` on error.

---

## Installation

### Option 1: One-Line Terminal Install (Recommended — No Gatekeeper Prompt)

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

- **macOS**: Download the latest `.dmg` or `.zip` from [GitHub Releases](https://github.com/lubezhang/antigravity-view/releases/latest) and drag **Antigravity View.app** into `/Applications`. If macOS Gatekeeper prompts on first launch, run:
  ```bash
  xattr -dr com.apple.quarantine "/Applications/Antigravity View.app"
  ```
- **Windows (10/11 x64)**: Download `AntigravityView-v<version>-windows-x64-setup.exe` (NSIS installer) or `AntigravityView-v<version>-windows-x64.msi` from [GitHub Releases](https://github.com/lubezhang/antigravity-view/releases/latest). If SmartScreen prompts on an unsigned CI build, click **More info → Run anyway**.

---

## CLI Reference

Binary: `antigravity-view-cli` (bundled inside `/Applications/Antigravity View.app/Contents/MacOS/antigravity-view-cli`). Pass `--json` to any command for structured output.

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
- **Live Quota Tracking & Projection**: 5-hour and weekly quota windows (Gemini, Claude / 3P, Carbon) with non-destructive local reset projection, weekly gating detection, Desktop CDP 90s capsule sync, and background refresh.
- **Smart Auto-Switch & Safety**: Threshold-based auto-switching with anti-pingpong guards, 200-event switch audit history, batch delete with pause/resume, and a recoverable Recycle Bin.
- **Multi-Source Import & RT Extractor**: Import via OAuth, Refresh Token/JSON, deep links, or read-only migration from `~/.cockpit_tools`; inspect/export Refresh Tokens via batch selection or Command Palette (`⌘K`).

### Real-Time Token Usage Analytics & Paid-Pool Runway Estimation
- **Zero-Lock Local Scanning**: Read-only incremental scanning of `~/.gemini/antigravity` and `~/.gemini/antigravity-cli` with 128-bit `message_id` deduplication and exact vs. estimated token separation.
- **Usage Breakdown**: Defaults to **Today** with range filters (`Today`, `7d`, `30d`, `90d`, `365d`, `All`), session type filters (`Main` / `Subagent` / `Other`), cache toggle, KPI overview, Canvas daily trends, paginated call audit table, 365-day heatmap, and cross-filterable model/workspace breakdowns.
- **Paid Account Pool Runway Estimator**: Weights paid tiers (`PLUS 0.5×`, `PRO 1×`, `ULTRA 5X`, `ULTRA 20X`), runs 30-day event-driven EDF simulation across Gemini shared pool & Claude/3P bottlenecks, self-calibrates capacity from local SQLite quota history, and deducts unreported post-refresh local spend.
- **14-Day Coverage Forecast & Rehydrate Hook**: 14-day Pro coverage forecast modal and one-click management for the post-compaction context rehydrate hook.

### Gemini Speed Test & Security
- **Gemini Endpoint Speed Test**: Benchmarks DNS/TCP/TLS/TTFB latency, HTTP/2 reuse, large-context uploads (150KB/500KB/1.5MB), 4×300KB concurrency burst, 512KB downlink, and 10–180s idle keep-alive probing with system proxy detection and local history.
- **Encrypted 2FA Vault**: Local AES-256-GCM encrypted TOTP vault with subkey derivation, `otpauth://` URI parsing, live 1s countdown rings, and crisp QR export.
- **Native Desktop UX**: Dynamic dual-line menu bar quota tray icon + `330×440` frosted popover, Command Palette (`⌘K`), keyboard shortcuts, Dark/Light mode, local WebSocket automation server, and optional HTTP report server.

---

## Development & Build from Source

**Requirements:** Node.js 22+, pnpm 10+, Rust 1.92+ toolchain, Xcode Command Line Tools (macOS) or Visual Studio C++ Build Tools + WebView2 (Windows).

| Task | macOS Command | Windows (PowerShell) Command |
| :--- | :--- | :--- |
| Install frontend dependencies | `pnpm install` | `pnpm install` |
| Run Rust workspace tests | `cargo test --manifest-path src-tauri/Cargo.toml --workspace --lib --bins` | `cargo test --manifest-path src-tauri/Cargo.toml --workspace --lib --bins` |
| Run frontend typecheck & build | `pnpm build` | `pnpm build` |
| Build sidecar CLI (debug) | `./scripts/build-sidecar.sh debug` | `pwsh -File scripts/build-sidecar.ps1 -Profile debug` |
| Dev mode with Vite HMR | `pnpm tauri dev` | `pnpm tauri dev` |
| Build release desktop bundle | `pnpm build:macos` → `build/Antigravity View.app` | `pnpm build:windows` → `build/windows/*.exe, *.msi` |
| Package release artifacts | `pnpm package:macos` → `.dmg`, `.zip`, CLI `.tar.gz`, `SHA256SUMS.txt` | `pnpm package:windows` → `-setup.exe`, `.msi`, CLI `.zip`, `SHA256SUMS.txt` |

> **GitHub Actions Automated Builds:**
> - **CI (`ci.yml`)**: Runs macOS + Windows tests & Clippy on PRs, and builds & uploads Windows `.exe` / `.msi` installers as workflow artifacts.
> - **Build Desktop Apps (`build-apps.yml`)**: Manual `workflow_dispatch` to build Windows, macOS, or both installers on any branch.
> - **Release (`release.yml`)**: Builds macOS + Windows release artifacts in parallel on pushes to `main` and publishes a combined GitHub Release with merged `SHA256SUMS.txt`.

### Repository Layout

```text
src/                              # React 19 + TypeScript + Tailwind CSS v4 frontend (Main Window + Tray Popover)
├── components/                   # Unified toolbar, Command Palette, Design System & custom SVG icons
├── features/                     # Accounts (7 modals), Token Usage & Runway, Speed Test, 2FA Vault, Settings, Tray Popover
├── lib/                          # Typed Tauri IPC client, formatters, synchronous RFC 6238 TOTP engine
├── stores/                       # Zustand reactive state store + Tauri event bridge
└── types/                        # Exact Rust-aligned IPC DTO types
src-tauri/                        # Tauri 2 Rust host + Cargo Workspace
├── src/                          # Tauri shell, 72 IPC commands, 16 events, dynamic dual-line tray renderer
├── resources/                    # Bundled Desktop CDP scripts/zh-CN dictionaries & post-compact rehydrate hook
└── crates/
    ├── antigravity-core/         # Pure domain models, AES-256-GCM/SafeStorage crypto, Protobuf, 6 SQLite stores, 7 engines
    ├── antigravity-services/     # OAuth, switch coordinator, 3-channel quota, CDP, token scanner, speedtest, proxy, wakeup, WS/HTTP
    └── antigravity-cli/          # Standalone CLI & stdio JSON-RPC 2.0 MCP server (bundled as Tauri sidecar)
scripts/
├── build-sidecar.sh              # Builds antigravity-view-cli sidecar binary (macOS / Unix)
├── build-sidecar.ps1             # Builds antigravity-view-cli.exe sidecar binary (Windows PowerShell)
├── sync-version.py               # Synchronizes SemVer across package.json, tauri.conf.json, and Cargo.toml
├── bundle-app.sh                 # Builds Tauri 2 macOS .app bundle with embedded CLI & ad-hoc signing
├── bundle-windows.ps1            # Builds Tauri 2 Windows NSIS (.exe) & MSI (.msi) bundles with embedded CLI
├── package-release.sh            # macOS release packager (.dmg, .zip, CLI .tar.gz, SHA256SUMS.txt)
├── package-release.ps1           # Windows release packager (-setup.exe, .msi, CLI .zip, SHA256SUMS.txt)
├── release-version.py            # Semantic versioning, multi-platform Release Notes & CHANGELOG.md automation
└── install.sh                    # One-line macOS installer (SHA-256 verification & quarantine cleanup)
```

---

## License

TBD
