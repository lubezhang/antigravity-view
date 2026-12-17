# Changelog

All notable changes to **Antigravity View** are documented in this file.
Versions and release notes are automatically maintained by GitHub Actions on pushes to `main`.







## [v0.9.3](https://github.com/lubezhang/antigravity-view/releases/tag/v0.9.3) - 2026-12-17

### Documentation, CI & Chores

- **release**: enforce updater signing gate and trim private key whitespace ([`cfc98bf`](https://github.com/lubezhang/antigravity-view/commit/cfc98bff8f4dab0e4648ca50a2d37bac84adb889))

**Full Changelog**: [v0.9.2...v0.9.3](https://github.com/lubezhang/antigravity-view/compare/v0.9.2...v0.9.3)

## [v0.9.2](https://github.com/lubezhang/antigravity-view/releases/tag/v0.9.2) - 2026-12-17

### Bug Fixes

- **updater**: configure signing pubkey and classify release JSON errors ([`d2f32e0`](https://github.com/lubezhang/antigravity-view/commit/d2f32e0e43d1060981854f429ed079514e8d4df8))

**Full Changelog**: [v0.9.1...v0.9.2](https://github.com/lubezhang/antigravity-view/compare/v0.9.1...v0.9.2)

## [v0.9.1](https://github.com/lubezhang/antigravity-view/releases/tag/v0.9.1) - 2026-12-17

### Documentation, CI & Chores

- **readme**: document auto-updater, hot-reload dev scripts, and release flow ([`516049f`](https://github.com/lubezhang/antigravity-view/commit/516049f47a4869cdc443f10ef597d2d711cfa258))
- **release**: restore automatic trigger on push to main ([`83fc4d8`](https://github.com/lubezhang/antigravity-view/commit/83fc4d85f116ea5a338db199594fae072b0a0c1a))

**Full Changelog**: [v0.9.0...v0.9.1](https://github.com/lubezhang/antigravity-view/compare/v0.9.0...v0.9.1)

## [v0.8.0](https://github.com/lubezhang/antigravity-view/releases/tag/v0.8.0) - 2026-12-17

### Features

- **ui,dev**: dual-ring menu bar icon, 2FA & account UI polish, and Tauri hot-reload workflow ([`1665f9e`](https://github.com/lubezhang/antigravity-view/commit/1665f9e8df53ae36b7c41af8d07d8c6fa1c479b5))

### Bug Fixes

- **tray**: improve macOS menu bar clarity with native AppKit rendering and remove popover recommendation ([`005209d`](https://github.com/lubezhang/antigravity-view/commit/005209d6d5389d0934c65816a8f259caf8389b3a))

**Full Changelog**: [v0.7.0...v0.8.0](https://github.com/lubezhang/antigravity-view/compare/v0.7.0...v0.8.0)

## [v0.7.0](https://github.com/lubezhang/antigravity-view/releases/tag/v0.7.0) - 2026-12-16

### Features

- **build**: add macOS and Windows build scripts and GitHub Actions workflows ([`b358d7c`](https://github.com/lubezhang/antigravity-view/commit/b358d7c75856ac259a107fff2dc60d27b6c187c7))
- **ui**: redesign Liquid Glass UI, Dashboard Orbit Map, GlassSelect, and QA fixes ([`23cc865`](https://github.com/lubezhang/antigravity-view/commit/23cc86546115f56390891913e5386e9b003e96c0))
- **ui**: make all pages full-width responsive and stretch quota blocks smoothly ([`5f25c0d`](https://github.com/lubezhang/antigravity-view/commit/5f25c0d691fff31d4ff69b63bf6e4e760bd7716d))
- **ui**: complete React 19 frontend pages, modals, settings, 2FA vault, and tray popover ([`a368e3f`](https://github.com/lubezhang/antigravity-view/commit/a368e3f6cb92418b3aecd6fb7ff895d455f6a160))
- **tauri,ui**: implement Tauri 2 host shell, 72 IPC commands, dynamic tray, and frontend design system ([`51d42d9`](https://github.com/lubezhang/antigravity-view/commit/51d42d9f839e2e0f839ca44e9dbc7b9371182684))
- **services**: migrate CDP manager, wakeup scheduler/transports, WS/HTTP servers, and ecosystem integrators ([`50b31e7`](https://github.com/lubezhang/antigravity-view/commit/50b31e7e8203374766a7912386b5dc77c49ef2d0))
- **services**: migrate client switching, Gemini speedtest, and 3-channel quota scheduler ([`a2692cd`](https://github.com/lubezhang/antigravity-view/commit/a2692cdea15f31328e12622417704e2ecfcb0615))
- **services,cli**: migrate antigravity-cli/MCP, auth, backup, proxy, token_usage, and powertools sync ([`5c7cd99`](https://github.com/lubezhang/antigravity-view/commit/5c7cd992b5d6909af0380ca222bbac88f0c6ffaf))
- **core**: migrate AntigravityCore to Rust with 61 unit tests and zero warnings ([`47f8eb2`](https://github.com/lubezhang/antigravity-view/commit/47f8eb2b9097ed812f38a1c79f249eba0f65e308))

### Bug Fixes

- **windows,ci**: fix Windows tests, clear warnings, and optimize GitHub Actions builds ([`adaea9d`](https://github.com/lubezhang/antigravity-view/commit/adaea9dcb4edc2fd9d5c301af8c8f2c17dcbc02c))
- **windows**: use Position::TrayCenter and fix Windows test path & warnings ([`03fc2e6`](https://github.com/lubezhang/antigravity-view/commit/03fc2e600118c0439b7cd4dc6d36147679f0d0e5))
- **quota**: refresh subscription tier on every quota fetch ([`5b0c243`](https://github.com/lubezhang/antigravity-view/commit/5b0c24369bbebe82847e530601bb03fbcd682e61))

### Documentation, CI & Chores

- **design**: remove legacy mockups and update UI design spec ([`2e1deff`](https://github.com/lubezhang/antigravity-view/commit/2e1deff49298be787a6457277ad8557ebc0aa68a))
- **design**: add Liquid Glass UI mockups and organize design assets ([`ecfc512`](https://github.com/lubezhang/antigravity-view/commit/ecfc512696a534cf7749f2ac7ab9815fc032caf6))
- scaffold Tauri 2 workspace, React/Vite frontend, icons, and resources ([`fdef8a3`](https://github.com/lubezhang/antigravity-view/commit/fdef8a3adf13f8edf1fac0971a8b4722f8d22243))
- add Tauri 2 full migration design document ([`a96ef87`](https://github.com/lubezhang/antigravity-view/commit/a96ef87a3405483002bb6e818d170c62fa4c20b4))

### Other Changes

- Merge branch 'feat/tauri2-migration' ([`1ec7a37`](https://github.com/lubezhang/antigravity-view/commit/1ec7a37776009d0d7932a5429b3dea82307975e5))
- Merge remote-tracking branch 'origin/main' ([`4433442`](https://github.com/lubezhang/antigravity-view/commit/4433442ac1f6b7b4a1abf93f46e68364b9f4c67d))

**Full Changelog**: [v0.6.0...v0.7.0](https://github.com/lubezhang/antigravity-view/compare/v0.6.0...v0.7.0)

## [v0.6.0](https://github.com/lubezhang/antigravity-view/releases/tag/v0.6.0) - 2026-12-15

### Features

- **release**: add curl installer, AI-friendly README, and set version baseline to 0.6.0 ([`3ba7584`](https://github.com/lubezhang/antigravity-view/commit/3ba7584273bd21823c8ff445c5597a152e3cc6d0))
- **ui**: enforce minimum window size and full-width responsive layouts ([`a310197`](https://github.com/lubezhang/antigravity-view/commit/a310197f0da10be6ef5197b7824866f18b2d9bc2))

**Full Changelog**: [v0.5.2...v0.6.0](https://github.com/lubezhang/antigravity-view/compare/v0.5.2...v0.6.0)

## [v0.5.2](https://github.com/lubezhang/antigravity-view/releases/tag/v0.5.2) - 2026-12-15

### Features

- add real-time paid account runway estimator and calibrate quota alignment ([`d551a2a`](https://github.com/lubezhang/antigravity-view/commit/d551a2a91ddc6bb1001a203f8b835831d7c4489c))
- revamp token usage analytics, add refresh token extractor, and refine UI ([`145e665`](https://github.com/lubezhang/antigravity-view/commit/145e665afcce0e31b5121f8306c4545e41f80983))
- initial commit of AntigravityView macOS multi-account manager ([`c626c38`](https://github.com/lubezhang/antigravity-view/commit/c626c38846ae78f1197949b3fe91771dcd97c358))

### Documentation, CI & Chores

- set initial release version baseline to 0.5.2 ([`c7bf011`](https://github.com/lubezhang/antigravity-view/commit/c7bf01109ee48d9c85de5a803ccbd0445e1a1ac9))
- add GitHub Actions CI and automated macOS release pipeline ([`c4f3668`](https://github.com/lubezhang/antigravity-view/commit/c4f366860dff98602dbe2ca3388c4792ed931b89))
- add English README.md ([`85be00c`](https://github.com/lubezhang/antigravity-view/commit/85be00c0bfd4a1366dee911770f5d96b07a4a554))
