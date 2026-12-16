# Antigravity View → Tauri 2 架构迁移设计文档

> **分支**：`feat/tauri2-migration`（基于 `main` 创建，迁移完成验收前 `main` 保持 Swift 6 版本不动）  
> **目标**：将整个项目从 `Swift 6 + SwiftUI (macOS-only)` 完整迁移至 `Tauri 2 (Rust Workspace + Web 前端)` 架构，**100% 保留现有全部功能、磁盘数据格式、外部协议与 macOS 原生使用体验**，并为未来跨平台（Windows / Linux）演进奠定基础。

---

## 1. 现状盘点与迁移边界

### 1.1 现有项目资产规模

经对仓库全量 92 个源码与资源文件、29 项单元测试、6 个脚本及 2 条 CI 流水线审计，当前代码库结构如下：

| 现有模块 | 文件数 | 代码行数（约） | 核心职责 | Tauri 2 目标归属 |
| :--- | :---: | :---: | :--- | :--- |
| `Sources/AntigravityCore/` | 34 | ~7,600 | 数据路径、AES-256-GCM 加密信封、Electron SafeStorage、Protobuf Wire、6 个 SQLite Store、7 大纯领域引擎 | `src-tauri/crates/antigravity-core` |
| `Sources/AntigravityServices/` | 27 Swift + 11 资源 | ~11,500 | OAuth/导入、客户端探测与切号状态机、三通道配额调度、CDP 注入、Token 扫描与归因、测速、环回代理/Mihomo、唤醒/验证、备份/WebDAV、WS/HTTP/生态同步 | `src-tauri/crates/antigravity-services` + `src-tauri/resources/` |
| `Sources/AntigravityView/` | 16 | ~11,000 | App 生命周期、菜单栏与 330pt 弹层、`AppState` 状态编排、一体化工具栏、4 大主页面 + 设置 + 9 个弹窗、设计系统 | `src-tauri/`（壳层/托盘/IPC） + `src/`（React + TS Web UI） |
| `Sources/AntigravityCLI/` | 3 | ~350 | `antigravity-view-cli` 命令行工具、WS 自动化客户端、Stdio JSON-RPC 2.0 MCP Server（9 个工具） | `src-tauri/crates/antigravity-cli`（作为 Tauri Sidecar 随包分发） |
| `Tests/` | 2 | ~1,325 | 13 项 Core 测试 + 16 项 Services 测试 | `cargo test --workspace` + 黄金数据跨实现兼容测试 |
| `scripts/` & `.github/` | 8 | ~1,600 | 图标生成、`.app`/`.dmg`/`.zip`/CLI `.tar.gz` 打包、`install.sh`、SemVer 自动发版 | `tauri.conf.json` + 适配版打包脚本与 GitHub Actions |

### 1.2 五大硬性迁移不变量

1. **功能 100% 等价**：现网所有界面能力、后台服务、快捷键、弹窗交互、错误恢复与诊断能力均完整保留，不做缩水。
2. **磁盘数据 100% 字节级互通**：直接读写既有 `~/.antigravity_view`（及 `ANTIGRAVITY_VIEW_DATA_DIR`），无需用户重新登录、无需数据转换脚本，且新旧版本可安全回滚互读。
3. **外部协议与生态 100% 向后兼容**：
   - `server.json` 与本地 WebSocket Automation v1 协议（端口 `19528..19627`）不变；
   - `antigravity-view-cli` 内嵌路径保持 `/Applications/Antigravity View.app/Contents/MacOS/antigravity-view-cli`，全部 CLI 子命令与 9 个 MCP 工具签名不变；
   - `antigravity-view://`（及 `cockpit-tools://`）Deep Link、Web Report（`18081..18180`）、`Agy Powertools` / `T3 Code` / `Orca` 集成行为不变。
4. **macOS 原生体验零妥协**：保留隐藏标题栏一体化工具栏、`1020×680` 最小尺寸、菜单栏双行配额常驻读数与 `330×440pt` 磨砂弹层、`⌘K` 全局命令面板，以及写入共享 Keychain 零系统弹窗的 `-U` 策略。
5. **跨平台解耦**：所有 macOS 专属系统调用收敛在 `PlatformAdapter` trait 之后，业务层纯 Rust 跨平台实现，便于二期平滑支持 Windows / Linux。

### 1.3 现网落地 UI vs. 后端已具备能力的边界说明

经核对代码与 `docs/` 历史文档，需明确区分两类模块以保证范围精准：
- **现网主界面已实装（Phase 1–5 100% 必保真迁移）**：
  - 4 个主页面：`账号总览`、`Token 用量`（含付费池实时续航）、`模型测速`、`2FA 保险库`；
  - 1 个独立弹窗：`设置中心`（常用 / 配额与切号 / 数据与备份 3 Tab）；
  - 1 个全局命令面板：`⌘K Command Palette`；
  - 9 个业务 Sheet/Modal（切号与启动客户端、添加账号 3 Tab、提取全部 RT、备注与 2FA 编辑、错误诊断详情、回收站、切号历史、会话逐轮审计、14 天配额预测与 Rehydrate Hook、2FA 二维码导出）；
  - macOS 顶部菜单栏双行/单行配额状态项 + `330×440` 磨砂快速切号弹层。
- **后端已有完整 Store/Service 但原 SwiftUI 未做独立页面的能力（Rust 后端 100% 迁移保留，UI 按需在二期渐进开放）**：
  - `AccountGroupStore`（账号分组存储与导入/备份联动）、`InstanceManagerService`（多开实例与孤儿目录清理）、`ProxyManagementService` / `LoopbackProxyRouter` / Mihomo、`WakeupSchedulerAndVerificationService`（定时唤醒与批量验证）、`T3CodeIntegrator` / `OrcaIntegrator`（已通过 WS/CLI/MCP 暴露）、`WebReportHttpServer`、`MailPickupOtpService`。
  - **关键原则**：这些模块的 Rust 后端全部完整迁移（因为已被切号、备份、WS/MCP、导入等主链路直接调用），同时在 Tauri Command 层预留接口，后续随时可低成本补前端页面。

---

## 2. Tauri 2 目标架构与技术选型

### 2.1 系统总架构图

```mermaid
flowchart TB
    subgraph UI["Frontend Webviews (React 19 + TypeScript + Vite 6 + Tailwind v4)"]
        MainWin["Main Window (1220x800, min 1020x680, Overlay Titlebar)"]
        TrayPop["Tray Popover Window (330x440, borderless vibrancy)"]
        Stores["Zustand State Stores + tauri-specta Typed IPC"]
        MainWin --> Stores
        TrayPop --> Stores
    end

    subgraph TauriShell["Tauri 2 Host Shell (src-tauri)"]
        IPC["Typed IPC Commands (~65) & Real-time Events"]
        TrayMgr["TrayIcon + Dual-Line Quota Renderer"]
        Plugins["Plugins: single-instance / deep-link / autostart / notification / dialog / opener / window-state"]
        Lifecycle["AppState Orchestrator & 9-Step Graceful Shutdown"]
    end

    subgraph Services["crates/antigravity-services (Tokio Async)"]
        Auth["Auth: OAuth / Callback / Import / RT Extractor / LocalWatcher"]
        Client["Client: Detector / ProcessCtrl / Keychain&Hub / VscdbInjector / SwitchCoordinator"]
        Quota["Quota: AgyCliFetcher / CloudCodeClient / RefreshScheduler / DesktopCDP"]
        Analytics["Analytics: TokenUsageScanner / AttributionSampler / RehydrateHook"]
        Net["Network: GeminiSpeedTest / LoopbackProxyRouter / Mihomo / Wakeup"]
        Integ["Integrations: LocalWsServer(:19528) / WebReportHttp(:18081) / Backup&WebDAV / Powertools / T3Code / Orca"]
    end

    subgraph Core["crates/antigravity-core (Pure Rust)"]
        Crypto["Crypto: AES-256-GCM / LocalVaultCipher / ElectronSafeStorage / AtomicIO"]
        Storage["Storage: 6 SQLite Stores + JSON Stores + RecycleBin"]
        Proto["Protobuf: StateVscdbProto / TokenUsageProto / Hash128"]
        Engines["Engines: TierNormalizer / QuotaProjection / AutoSwitch / Calibration / Forecast / PaidRunway / Pricing / TOTP"]
    end

    subgraph CLI["crates/antigravity-cli (Sidecar Binary)"]
        CliMain["antigravity-view-cli (doctor / account / t3code / skill)"]
        McpSrv["Stdio JSON-RPC 2.0 MCP Server (9 Tools)"]
    end

    Stores <-->|"invoke() / listen()"| IPC
    IPC --> Lifecycle
    TrayMgr --> TrayPop
    Lifecycle --> Services
    Services --> Core
    CLI <-->|"ws://127.0.0.1:19528 (server.json)"| Integ
    CLI --> Core
```

### 2.2 技术栈选型

| 层次 | 选型方案 | 选型理由 |
| :--- | :--- | :--- |
| **桌面框架** | **Tauri 2.x**（`tauri = "2"`） | 原生 WKWebView（macOS 安装包 ~8–15MB，常驻内存远低于 Electron），内置多窗口、托盘、Sidecar、资源打包与细粒度 Capability 权限模型 |
| **后端语言与异步运行时** | **Rust 1.92+ / Tokio**（多 Crate Cargo Workspace） | 零 GC 停顿、内存安全、原生并发；Workspace 将 `core` / `services` / `cli` / `tauri-app` 解耦，CLI 编译体积极小且冷启动 `< 15ms` |
| **IPC 类型桥接** | **`tauri-specta` + `specta`** | 从 Rust Command / Event 自动生成严格 TypeScript 绑定，消除前后端字段漂移 |
| **前端框架** | **React 19 + TypeScript 5.x + Vite 6 + pnpm** | 生态最成熟，复杂高频交互表（Token 用量 12 列分页 + 365 天 Canvas 热力图 + 实时测速 + 多布局账号卡片）开发与调优效率最高 |
| **样式与组件** | **Tailwind CSS v4 + Radix UI Primitives** | CSS Variables 精确还原 macOS Sequoia 亮/暗双套语义色与毛玻璃质感；Radix 提供无障碍 Dialog/Popover/ContextMenu/Dropdown/Tabs 键盘导航 |
| **前端状态管理** | **Zustand** | 轻量无样板，按域拆 slice（`accountsSlice` / `tokenUsageSlice` / `speedTestSlice` / `mfaSlice` / `uiSlice`），轻松承接高频 Tauri Event 局部更新 |
| **图表与二维码** | **HTML5 Canvas（365 天热力图 & 面积趋势图）+ 轻量 SVG / ECharts（测速横向柱图）+ `qrcode`（2FA QR）** | 与原 SwiftUI `Canvas` 单层绘制思路一致，365 天热力图（371 格）与平滑贝塞尔趋势图渲染 `< 2ms` |

### 2.3 目标仓库目录结构

```text
antigravity-view/
├── package.json
├── pnpm-lock.yaml
├── vite.config.ts
├── tsconfig.json
├── index.html
├── tray-popover.html                    # 独立 330x440 菜单栏弹层入口
├── src/                                 # React + TypeScript 前端
│   ├── main.tsx                         # 主窗口入口
│   ├── tray-main.tsx                    # 菜单栏弹层入口
│   ├── bindings.ts                      # tauri-specta 自动生成的 IPC 类型与方法
│   ├── styles/
│   │   ├── tokens.css                   # DS + TokenPalette 亮/暗 CSS 变量
│   │   └── animations.css               # shimmer 流光、旋转、呼吸动效
│   ├── stores/                          # Zustand 状态切片 + Tauri Event 订阅桥
│   ├── components/
│   │   ├── layout/                      # UnifiedToolbar / CommandPalette / Toast / SwitchConfirmDialog
│   │   ├── icons/                       # BrandIcon / GeminiSparkle / ClaudeStarburst / AccountAvatar
│   │   └── ui/                          # TierBadge / ProgressBar / RingGauge / KeyCap / Shimmer
│   └── features/
│       ├── accounts/                    # AccountsPage + 3布局视图 + 7个业务 Sheet
│       ├── token-usage/                 # TokenUsagePage + PaidRunway + Canvas图表 + 2个 Sheet
│       ├── speed-test/                  # SpeedTestPage + 7阶段进度 + 柱状图 + 保活探测
│       ├── mfa-vault/                   # MfaVaultPage + 实时TOTP圆环 + QR 导出弹窗
│       ├── settings/                    # SettingsDialog (常用 / 配额与切号 / 数据与备份)
│       └── tray-popover/                # 330x440 菜单栏快速切号弹层组件
├── src-tauri/
│   ├── Cargo.toml                       # Cargo Workspace 根 + Tauri App Crate
│   ├── tauri.conf.json                  # 窗口、图标、资源、externalBin、macOS 配置
│   ├── capabilities/
│   │   └── default.json                 # Tauri 2 最小权限 Capability 清单
│   ├── icons/                           # tauri icon 生成的多平台图标 + 菜单栏模板图
│   ├── resources/                       # 原 Sources/AntigravityServices/Resources/ 全量迁入
│   │   ├── cockpit_rehydrate_after_compact.py
│   │   └── cdp/                         # 9 个 CDP 注入脚本、样式与中文化词典
│   ├── binaries/                        # 构建期放置 antigravity-view-cli-<target-triple>
│   ├── src/                             # Tauri 2 壳层：main.rs / lib.rs / commands/ / events.rs / tray.rs / state.rs
│   └── crates/
│       ├── antigravity-core/            # 纯领域、加密、Protobuf、SQLite、引擎
│       ├── antigravity-services/        # 全部外部服务、OS Adapter、本地 Server
│       └── antigravity-cli/             # 独立 CLI 与 Stdio MCP Server
├── scripts/                             # 适配 Tauri 2 的打包/安装/发版脚本
├── Assets/                              # 源设计图与图标资产
└── docs/                                # 需求、UI 设计与本迁移设计文档
```

### 2.4 核心 Rust Crates 依赖映射

| 功能领域 | Swift 原实现 | Rust Crate 选型 | 关键说明 |
| :--- | :--- | :--- | :--- |
| SQLite | `libsqlite3` C API | `rusqlite`（`bundled` 或系统链接，建议 `bundled` 保一致版本） | 精确控制 `OpenFlags`、`busy_timeout`、`PRAGMA`、`BEGIN IMMEDIATE` |
| 对称加密 & 哈希 | `CryptoKit` / `CommonCrypto` | `aes-gcm`、`aes` + `cbc` + `cipher`、`pbkdf2`、`hmac`、`sha2`、`sha1`、`md-5`、`base64`、`rand` | `aes-gcm` 输出默认 `ciphertext \|\| 16B tag`，与 Swift `AES.GCM` 字节级一致 |
| JSON 序列化 | `Foundation.JSONEncoder/Decoder` | `serde`、`serde_json` | 按模型显式标注 `#[serde(rename_all = "snake_case" \| "camelCase")]` |
| HTTP / 代理 / TLS | `URLSession` / `CFNetwork` | `reqwest`（`rustls-tls`, `socks`, `stream`）+ `hyper` / `h2` / `tokio-rustls` | 业务 API 用 `reqwest`；**Gemini 测速引擎用 `hyper` + 自定义 `Connector` 精准采集 DNS/TCP/TLS/H2 复用指标** |
| WebSocket | `Network.NWListener` / `URLSessionWebSocketTask` | `tokio-tungstenite` + `socket2` | Local WS Server、CLI WS Client、CDP WS Client 统一基于 `tokio-tungstenite` |
| HTTP 本地服 | Darwin BSD Sockets | `tokio::net::TcpListener` + `socket2`（或 `hyper`） | 双栈 OAuth 回调服（`only_v6(true)` 同端口双绑）、WebReport HTTP Server |
| 文件锁 & 权限 | `Darwin.flock` / `lstat` / `fchmod` | `fs2` / `libc`（`nix`） | 保持与 Swift 完全相同的 `flock` 排他锁、`lstat` 防 symlink、`0o600`/`0o700` |
| 归档与废纸篓 | `/usr/bin/ditto`、`/usr/bin/tar`、`FileManager.trashItem` | `zip`、`flate2` + `tar`、`trash` | 纯 Rust 跨平台替代，内置路径穿越防护 |
| 进程与系统调用 | `proc_pidpath`、`sysctl(KERN_PROCARGS2)`、`NSRunningApplication` | `sysinfo` + macOS `libc`（`proc_pidpath`/`sysctl`）+ `objc2-app-kit` | 零 TCC 弹窗精确读取空格安全 `argv` 与优雅 `terminate`/`activate` |
| TOTP & 正则 | 自实现 + `NSRegularExpression` | `hmac` + `sha1`（沿用极简自实现保 100% 一致）、`regex`、`url`、`uuid`、`chrono` | 严格复现 Base32 清洗与 RFC 6238 规则 |

---

## 3. 磁盘数据、加密与协议 100% 兼容规范

> **本节是迁移成败的生命线**。Rust 实现必须逐字节对齐下列规约，确保升级后直接识别现有 `~/.antigravity_view` 全部账号、配额历史、2FA 与配置。

### 3.1 数据目录解析与权限规范

1. **根目录解析优先级（`DataPaths::resolve`）**：
   1. 环境变量 `ANTIGRAVITY_VIEW_TEST_DATA_DIR`（trim + 展开 `~`）
   2. 环境变量 `ANTIGRAVITY_VIEW_DATA_DIR`
   3. 偏好文件 `~/.antigravity_view-data-root.json`（`{"data_dir": "...", "updated_at": <i64>}`，`0o600` 原子写）
   4. 默认目录：`~/.antigravity_view`
2. **外部只读探测目录**：
   - Cockpit Tools：`COCKPIT_TOOLS_DATA_DIR` → `~/.cockpit_tools-data-root.json`（兼容 `data_dir`/`dataDir`）→ `~/.cockpit_tools` → `~/.antigravity_cockpit`
   - Legacy：`~/.antigravity_tools`
   - macOS 用户私有临时目录：`libc::confstr(_CS_DARWIN_USER_TEMP_DIR)`，回退 `std::env::temp_dir()`。
3. **目录树与文件权限**：
   - 所有目录（`rootDir`, `accounts/`, `antigravity_account_recycle_bin/`, `antigravity_batch_delete_jobs/`, `antigravity_cli_quota_installations/`, `oauth_pending/`, `instances/`, `instances/antigravity-legacy/`, `instances/antigravity/`, `logs/`, `backups/`, `antigravity_token_usage/`, `mfa_checkpoints/`）统一 **`0o700`**。
   - 所有数据/密钥/锁/SQLite 文件统一 **`0o600`**。

### 3.2 加密与原子 I/O 精确规约

#### (1) `SecureAccountCrypto`（主密钥与信封）
- **主密钥文件**：`secure-account-storage.key`（32 字节 CSPRNG，标准 Base64 + `"\n"`，`0o600`），持 `secure-account-storage.key.lock` 排他 `flock` + `lstat` 拒绝符号链接；只读模式（迁移 `~/.cockpit_tools` 时）**严禁隐式生成密钥**。
- **算法**：`AES-256-GCM`，随机 12 字节 nonce，**空 AAD**，密文布局 `ciphertext || 16B_tag` 后 Base64。
- **信封 JSON（`snake_case`）**：
  ```json
  {
    "algorithm": "AES-256-GCM",
    "ciphertext": "<base64(ct || 16B_tag)>",
    "encrypted_at": 1730000000,
    "key_id": "local-secure-account-storage-v1",
    "kind": "antigravity",
    "nonce": "<base64(12B_nonce)>",
    "version": 1
  }
  ```
  已知 `kind`：`"antigravity"`、`"antigravity-recycle-bin"`、`"mfa-vault-saved"`、`"mfa-vault-history"`、`"mfa-vault-checkpoint"`、`"antigravity-proxy-routes"`、`"codex-unified-proxy"`。
- **3 代格式读取兼容**：① 整文件 `SecureAccountEnvelope`（校验 `version==1`, `algorithm=="AES-256-GCM"`, `kind==expectedKind`；若 `now - encrypted_at >= 2_592_000`（30 天）标 `needs_rewrite=true` 触发 CAS 重加密）；② 明文 JSON 内含 `"token_encrypted"` 字段（用 `account-token.key` 或主密钥解出写入 `"token"` 并标 `needs_rewrite=true`）；③ 纯明文 JSON（标 `needs_rewrite=true`）。

#### (2) `LocalVaultCipher`（2FA 保险库子密钥）
- **子密钥**：`HMAC-SHA256(key = masterKey32B, msg = "cockpit-local-vault-encryption:" + kind)` → 32 字节密钥传入 `SecureAccountCrypto`。
- **主键指纹 `identityBlob`**：`HMAC-SHA256(key = masterKey32B, msg = kind + secretIdentity)` → 32 字节 `BLOB`，其中 `secretIdentity = "{UPPER_BASE32_SECRET}|{label.to_lowercase()}|{issuer.unwrap_or("").to_lowercase()}"`。

#### (3) `ElectronSafeStorage`（macOS `state.vscdb` `authSync` 解密）
- 按序查询 5 个 macOS Keychain 候选（`Antigravity IDE Safe Storage` / `Antigravity Safe Storage`）；
- `decodeStoredBlob` 兼容 Node Buffer JSON `{"type":"Buffer","data":[...]}`、JSON 整数数组、Base64、偶数长度 Hex；
- 校验前 3 字节为 ASCII `"v10"` 或 `"v11"`；IV 固定 16 字节 `0x20`；KDF 为 `PBKDF2-HMAC-SHA1(password, salt="saltysalt", dk_len=16)`；对称算法 `AES-128-CBC + PKCS7`；先试 `iterations = 1003`，若为 `"v11"` 且失败或非合法 UTF-8 则回退 `iterations = 1`。

#### (4) `AtomicFileIO`
- 任何读写/加锁前 `lstat()` 拒绝 `S_IFLNK`；
- 原子写流程：如需 `keepBackup` 且原文件存在则先原子写 `<dest>.bak` → 同目录创建 `.<basename>.tmp-<pid>-<8位UUID>`（`O_CREAT|O_EXCL|O_WRONLY`）→ 循环写处理 `EINTR` → `fchmod(mode)` → `fsync()` → `close()` → `rename()`；
- `writeCAS`：校验现文件小写 SHA-256 hex 一致后原子替换；
- `quarantineCorruptedFile`：重命名为 `<filename>.invalid-json.<unix_sec>-<8位小写UUID>`，按 mtime 最多保留 5 份。

### 3.3 六大 SQLite 数据库精确 Schema 对照

| 文件名 | PRAGMA & `user_version` | 并发锁 | 核心表与索引（保持 100% 一致） |
| :--- | :--- | :--- | :--- |
| `antigravity_accounts.sqlite` | `busy=100ms`, `WAL=off`, `FK=off`, `uv=4` | `antigravity_account_index.lock` + `accounts/<id>.json.lock` | `summaries(source, position, account_id, email, name, created_at, last_used, plan_type, subscription_active_until, provider_login, provider_user_id, payload, PK(source,position))`；`account_index_state(singleton PK CHECK(singleton=1), state)`；5 个索引含部分索引 `summary_missing_identity` |
| `account_groups.sqlite` | `busy=120ms`, `WAL=off`, **`FK=on`**, `uv=1` | `BEGIN IMMEDIATE` + 乐观锁 `revision` | `collections(scope PK, state)`；`account_groups(scope, source, position, group_id, name_key, sort_order, metadata, has_members, PK)`；`group_members(..., FK ON DELETE CASCADE)` |
| `instance_registry.sqlite` | `busy=80ms`, `WAL=off`, `FK=off`, `uv=1` | `instance_registry.lock` | `instance_registry(registry PK, active, state)`；`instance_profiles(registry, position, instance_id, user_data_dir, account_id, profile, PK)` |
| `mfa_vault.sqlite` | `busy=150ms`, `WAL=off`, `FK=off`, `uv=1` | `BEGIN IMMEDIATE` | `vault_progress(list PK, revision, migration_offset, migration_complete, migration_source)`（`1`=Saved, `2`=History）；`vault_records(list, identity BLOB, time, removed, ciphertext, PK(list,identity))` |
| `platform-quota-history-v1.sqlite` | `busy=500ms`, **`WAL=on`**, `FK=off` | `BEGIN IMMEDIATE` | `quota_observations(platform, account_id, account_created_at, metric, label, observed_at, remaining, reset_at, PK(...)) WITHOUT ROWID` |
| `antigravity_wakeup_state.sqlite` | `busy=100ms`, `WAL=off`, `FK=off`, `uv=1` | `BEGIN IMMEDIATE` | `task_runtime(task_id PK, last_run_at, last_claim_at, reset)`；`migration(singleton PK CHECK(singleton=1), stamp, cursor, complete)` |

### 3.4 高危跨语言兼容性陷阱清单（必读）

> [!WARNING]
> 以下 5 项是在代码审计中发现的极易踩坑的跨语言细节，必须在 Phase 1 代码中以单元测试锁定。

1. **JSON 键名混用 `snake_case` 与 `camelCase`（严禁一刀切！）**：
   - **必须 `snake_case`**：`DataRootPreference`、`SecureAccountEnvelope`、`Account`、`AccountSummary`、`AccountIndex`、`CurrentAccountPointer`、`TokenData`、`ModelQuota`、`QuotaSummaryWindow`、`CreditInfo`、`QuotaData`、`QuotaErrorInfo`、`AgyQuotaCheck`、`AgyQuotaCheckError`、`DefaultInstanceConfig`、`InstanceProfile`、`WakeupRulesDocument`（顶层）、以及 `AntigravityLaunchClient` 等绝大多数持久化枚举值。
   - **必须 `camelCase`**：`AppConfig`（含枚举 `WindowCloseBehavior::MinimizeToTray => "minimizeToTray"`）、`WebDavConfig`、`ScheduledBackupConfig`、`AutoSwitchConfig`、`ModelGroupSettings`、`AccountGroup`（注：SQLite `account_groups.metadata` 内为 `{"name":...,"created_at":...}`）、`RegState`、`SwitchHistoryEntry`、`MfaVaultEntry`、`MfaCheckpointMeta`、`CheckpointFile`、`Proxy*`、`WakeupTaskRule`/`HistoryRecord`/`Verification*`、`RecycleBin*`、`BatchDeleteJob`、`GeminiSpeedTest*`（含 `ExitIPStatus`）、`TokenUsage*`/`AttributionSpan`。
2. **MFA Checkpoint SHA-256 格式差异**：Swift `JSONEncoder.prettyPrinted` 输出 `"key" : value`（冒号前有空格），而 Rust `serde_json::to_string_pretty` 输出 `"key": value`。`MfaVaultStore::restore_checkpoint` 校验 SHA-256 时，若标准紧凑/pretty 校验未命中，需回退用 Swift 风格格式化器（冒号两侧加空格 + key 排序）再算一次 SHA-256，保证 100% 可恢复旧 Swift 生成的 Checkpoint。
3. **`TokenData.project_id` 占位过滤**：反序列化与构造时遇到 `"aicode-consumers"` 必须视为 `None`；当 `project_id` 为 `None` 时强制将 `is_gcp_tos` 置为 `false`；空 `token_type` 回退 `"Bearer"`。
4. **`AccountStore` 6 级 `upsertAccount` 与自愈机制**：必须严格复现 6 级匹配（`pending_oauth` 同邮箱 → `antigravity_<md5(lower(email))>` / `id` → `session_id`/`refresh_token`/`(email,project_id)` → 同邮箱唯一 → 多条冲突消解 → 新建）、`storage_generation` 防旧写覆盖、`.bak` 自动恢复、以及“索引非空但全部文件解密失败时拒绝覆写”的防数据灾难保护。
5. **CDP 注入 `styles` 参数修复点**：现网 `antigravity_composer_status.js:15` 调用 `styles.join('\n')`，Rust 迁移调用时应传入 JSON 数组 `[css_str]`（同时确认脚本兼容性），避免类型错误。

### 3.5 Protobuf Wire 协议（手工轻量解码器）

为避免引入重量级 `.proto` 编译依赖并精确保留未知字段透传行为，Rust 沿用手工 `ProtobufWire` 编解码器：
- **`StateVscdbProto`**：支持 `Topic(f1 repeated) → TopicEntry(f1 sentinelKey, f2 Row) → Row(f1 innerBase64)`；更新 OAuth Topic 时**保留未知 sentinel**，仅替换 `oauthTokenInfoSentinelKey` 并清除 `authStateWithContextSentinelKey`；支持 `OAuthTokenInfo(f1..f6)`、`MinimalUserStatus(f3/f7)`、`EnterprisePreferences(f3)`。
- **`TokenUsageProto`**：
  - `steps.metadata`：`f1` Timestamp(ms)、`f9` `UsageRecord`、`f11` `fallbackModelEnum`；
  - `UsageRecord`：`f1` modelEnum、`f2` input、`f3` rawCombinedOutput、`f4` cacheWrite、`f5` cacheRead、`f6` apiProvider、`f7` messageId、`f9` thinking、`f10` responseOutput；**零重复计费不变量**：`output = f10.unwrap_or_else(|| f3.unwrap_or(0).saturating_sub(f9))`；所有 `varint > i64::MAX as u64` 归零；
  - `gen_metadata.data`：`f2`（支持 unpacked 与 packed varints）→ `stepIndices`、`f1` 子消息（`f3`/`f4`/`f11`/`f12`/`f19`/`f20` KV）；
  - **128-bit `hash_message_id`**：精确移植 FNV-1a (`0xcbf29ce484222325` / `0x100000001b3`) + 旋转哈希 (`0x84222325cbf29ce4`, `rotl64(7)`, `0x9e3779b97f4a7c15`) + `splitMix64`，保证跨 fork 去重结果与 Swift 版本逐 bit 一致。

---

## 4. 核心领域引擎迁移设计（`crates/antigravity-core`）

7 大领域引擎全部为无 I/O 纯函数模块，直接 1:1 移植为 Rust 并以黄金测试锁定边界条件：

| 引擎模块 | 核心算法与必须保留的不变量 |
| :--- | :--- |
| **`TierNormalizer`** | 55+ 精确映射表（`g1-ultra-lite-tier` → `ULTRA 5X`、`g1-ultra-tier` → `ULTRA 20X`、`aida-tier` → `(Free, "AIDA")` 等）+ 前后缀剥离正则兜底；`sort_rank`: Ultra(0) < Pro(1) < Plus(2) < Free(3) < Unknown(4) |
| **`QuotaProjection`** | 非破坏性本地配额投影：过滤退役组/模型（`g3_image`/`g4_argon`/`gemini-2.5-*` 等）；两阶段计算——周耗尽时**周门控压制**已过期 5h 短窗为 `(0%, true)`，周窗过期后双窗恢复 `(100%, false)` |
| **`AutoSwitchEngine`** | 监控池解析（全账号或 `ids ∪ tags ∪ groupIds`）；触发优先级 `disabled` → `isForbidden` → 监控组/Credits 阈值；阈值优先级 `家族覆盖 > 5h/Weekly 窗口阈值 > 全局阈值`；**防乒乓严格 `>`**（候选所有监控组必须 `> 0 && > effectiveThreshold`）；候选排序 `rankPct DESC → credits DESC → lastUsed ASC` |
| **`QuotaCalibrationEngine`** | 归因覆盖率 `>= 0.5` 走 `attributed` 否则 `local_pool`；`cleanSpikePoints` 清洗单点 99% 毛刺；按 `(accountId, resetBucket)` 单调降幅聚合（周窗 3600s / 5h 窗 600s）并乘套餐倍率；跨账号污染检测（域外降幅 `>= max(5.0, inScope * 0.15)` 清空估算）；**Gemini 成本池严格排除 Carbon**；默认 Token 构成比 `(0.09, 0.01, 0.90, 0.0)` |
| **`QuotaForecastEngine`** | 14 天事件驱动 EDF 覆盖预测：仅纳入 Pro 非 GCP-ToS 健康且 5h 内刷新账号；以 `gemini-4-hydrogen` 等效 Token 折算；当日拆 5 时段（`00-05/05-10/10-15/15-20/20-24`）+ 未来 13 天全天推演；重置后标 `laterQuotaUnknown` |
| **`PaidAccountRunwayEngine`** | 严格忽略 FREE/UNKNOWN/禁用/异常账号；套餐倍率 `ULTRA 20X=20x / ULTRA 5X=5x / ULTRA=10x / PRO=1x / PLUS=0.5x`；默认基线 Pro 5h `$12` / 周 `$48`；`auto` 速率窗按 `1h → today(min 0.25h) → 24h → 7d` 回退；**活跃账号刷新后本地未同步消费预扣**；Gemini 共享池与 Claude/3P 池独立做 30 天（上限 4096 步）EDF 推演取短板 `bindingPool` |
| **`TokenPricing` & `TotpGenerator` & 测速评分** | 3 个促销分界时间戳（`2026-12-01`、`2027-01-01`、`2027-01-12` UTC ms）、思考按输出价计费、`round4` 舍入、7 级模型名解析；RFC 6238 HMAC-SHA1 TOTP；Xorshift64* 高熵 Payload 与加权评分公式 + 4 项一票否决红线 |

---

## 5. 后端服务层与平台适配设计（`crates/antigravity-services`）

### 5.1 平台抽象层（`PlatformAdapter` Trait）

将全部操作系统差异封装在 `crates/antigravity-services/src/platform/`：

```rust
#[async_trait]
pub trait PlatformAdapter: Send + Sync {
    // 1. 客户端与进程
    fn detect_clients(&self, cfg: &AppConfig) -> DetectedClients;
    fn list_app_processes(&self, bundle_or_exe: &Path) -> Result<Vec<ProcessSnapshot>>;
    async fn stop_app_tree(&self, target: &Path, complete_bundle: bool) -> Result<()>;
    async fn launch_app(&self, spec: &AppLaunchSpec) -> Result<()>;
    async fn launch_cli_in_terminal(&self, terminal: &str, cmd: &str) -> Result<()>;
    fn list_listening_tcp_pids(&self, pid: u32) -> Result<bool>;

    // 2. 凭据与系统钥匙串
    async fn read_shared_credential(&self) -> Result<Option<String>>;
    async fn write_shared_credential(&self, encoded: &str) -> Result<()>;
    async fn read_electron_safe_storage_keys(&self) -> Vec<String>;

    // 3. 系统代理与系统工具
    fn detect_system_proxy(&self) -> Option<String>;
    fn list_proxy_daemon_health(&self) -> Vec<ProxyProcessHealth>;
    fn clear_quarantine(&self, path: &Path) -> Result<()>;
    fn private_temp_dir(&self) -> PathBuf;
}
```

- **macOS 实现关键约束（100% 保留零弹窗行为）**：
  - **共享凭据写入**：继续调用 `/usr/bin/security add-generic-password -U -s gemini -a antigravity -w <val>`（超时 15s），**严禁传 `-A` / `-T` 或改用 C Security API 覆写他人 item**，避免触发 macOS 钥匙串授权弹窗；
  - **进程与精确 `argv`**：通过 `libc` 直接调用 `proc_pidpath` + `sysctl(CTL_KERN, KERN_PROCARGS2)` 获取零 TCC 弹窗的空格安全参数，配合 `objc2-app-kit` `NSRunningApplication::terminate()` / `activate()` 执行三阶段关闭（`4s` 优雅 → `2.5s` SIGTERM → `6s` SIGKILL + `250ms` 锁释放）；
  - **系统代理探测**：通过 CoreFoundation/CFNetwork FFI 读取 `CFNetworkCopySystemProxySettings()`，无子进程开销，未命中回退环境变量；
  - **`.asar` 版本探测**：纯 Rust 零依赖 Chromium Pickle 头解析（`w0 == 4`, `headerSize <= 4MB`），天然跨平台。

### 5.2 核心服务模块迁移细则

1. **Auth & 导入 (`auth/`)**：
   - `GoogleOAuthService`：保留 7 个 scopes、固定 UA 与 `refreshSkewSeconds = 900`；`invalid_grant` **等待 500ms 后二次确认**防误封；瞬时网络错误且旧 token 距过期 `> 30s` 降级复用。
   - `OAuthCallbackServer`：`socket2` 设 `only_v6(true)` 实现 `[::1]:0` + `127.0.0.1:<port>` 同端口双栈绑定，路由 `/oauth-callback`，默认超时 600s，保留手动回调 URL 解析与中文成功 HTML 页。
   - `AccountImportService`：完整迁移 `~/.cockpit_tools` 6 项只读导入、`~/.antigravity_tools` 导入、JSON/`----`/裸 RT 文本导入（失败降级 `pending_oauth` 草稿卡）、多文件导入、本地 `state.vscdb`/回退文件读取。
   - `LocalAutoImportWatcher`：启动延迟 10s、每 30s 仅只读两个 `state.vscdb`（绝不碰 Keychain），首次建基线、变更自动导入。
   - `MailPickupOtpService` & `RefreshTokenExtractor`：12s 超时 + 512KB 截断提取 6 位 OTP；RT 提取 4 级本地回退 + JWT `id_token` 邮箱防串号校验 + 3 种导出格式。

2. **账号切换状态机 (`client/switch_coordinator.rs`)**：
   - 使用 `tokio::sync::Mutex` 实现全局单飞锁（冲突返回 `ANTIGRAVITY_SWITCH_BUSY`），完整复现 8 阶段状态机：
     1. 账号与 `aicode` scope 检查 + 60s 超时 `ensureFreshToken`；
     2. 客户端探测 + IDE `< 2.6` 无感热切代理守卫（`ANTIGRAVITY_PROXY_RESTART_REQUIRED`）；
     3. 共享 Keychain 伴生客户端（Desktop `>= 2.0` ↔ IDE `>= 2.6`）与 `agy --hub` 快照；
     4. 停主客户端进程树 + 停伴生客户端 + 停非豁免 `agy --hub`；
     5. 凭据注入（`StateVscdbInjector` 事务外解密 `authSync`、事务内 `syncCredentialsBeforeCommit` 钩子保证 Keychain 与 SQLite 原子一致）+ 失败回滚重启原进程；
     6. 提交 `lastSwitchedAt` / `currentAccountId` / 默认实例绑定 + `AgyPowertoolsSyncService` 无损原地同步（`app_storage.json` + `accounts.json` v2 指纹防冲突）+ 重启非 IDE Hub（`lsof` 5s 监听确认）；
     7. 拉起客户端（注入托管代理参数与 Desktop CDP 参数，支持 `launchOnlyRetryAvailable` 断点重试）或执行无感插件热切 + 恢复伴生客户端；
     8. 写入 `antigravity_switch_history.json`（上限 200 条）并触发归因采样截断与 WS `event.account_switched` 广播。
   - 同步迁移 `AgyCliInstaller`（域名白名单 + 流式 SHA-512 + `flate2`/`tar` 防路径穿越 + 去 quarantine + 版本 `>= 1.5.22` 预检）与 `InstanceManagerService`（Fail-Closed 孤儿目录扫描清理，30s / 250,000 条目硬限 + `.cleanup.json` 恢复日志）。

3. **三通道配额调度与 CDP 注入 (`quota/`, `cdp/`)**：
   - `AgyCliQuotaFetcher`：`tokio::sync::Semaphore(3)` 限流，隔离 `0o700` 临时目录 + 持久化 `installation_id`，强制文件 token 存储并执行 `cli.log` 身份防串号校验，并发执行 `/credits` + `loadCodeAssist` 刷新套餐等级，错误日志正则脱敏截断 1200 字符。
   - `CloudCodeHttpClient`：4 步完整链（`loadCodeAssist` daily/prod 互备 → `onboardUser` 轮询 → `fetchAvailableModels` 3 次重试与 403 Google 验证链接注入 `authuser`/`login_hint` → `retrieveUserQuotaSummary` 窗口归一化与 stale 保留）。
   - `QuotaRefreshScheduler`：10s 后台巡检 + CDP 90s 免刷窗口 + 定时串行（并发 1）/ 手动全量并发 5 + 60s 单账号缓存 + 自动切号（600s 同对冷却）与低配额预警通知（300s 冷却）+ 永不误清 `isTosViolation`。
   - `DesktopCdpManager`：端口 `127.0.0.1:0` 分配、45s 宽限期 + 2s 轮询 `http://127.0.0.1:<port>/json/list`（显式 `no_proxy`）、`tokio-tungstenite` 严格 loopback+端口校验、注入 3 项能力（Composer 胶囊 + 中文化热开关 + React Fiber 布局/权限预设），停机 550ms 硬超时清理；全部 10 个有效文件通过 `tauri.conf.json` `bundle.resources` 打包（或 CDP 静态文本支持编译期/资源双路径读取）。

4. **Token 用量扫描、归因与 Rehydrate (`token_usage/`)**：
   - `TokenUsageScanner`：`rusqlite` 只读无锁（`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX` + `query_only=ON`, `temp_store=MEMORY`, `mmap_size=67108864`, `busy_timeout=250ms`），2.5s 防抖 + singleflight + 6 元文件指纹缓存 + Desktop/CLI 跨根去重 + JSONL 回退 + 精确/估算严格隔离 + 按需单会话审计（含 `swarm/members.json`）。
   - 后台 30s 定时任务驱动增量扫描、容量校准、14 天预测与付费池续航重算，并通过 Tauri Event 推送到前端。
   - `AccountAttributionSampler`（30s 轮询、8 天保留、45s 合并间隙、切号强制截断）与 `RehydrateHookService`（无损编辑 `~/.gemini/config/hooks.json`、部署 `0o700` `cockpit_rehydrate_after_compact.py`）。

5. **Gemini 模型测速 (`network/speed_test.rs`)**：
   - 保留 3 个目标端点、3 档上行（150KB/500KB/1.5MB）+ 4×300KB 并发 + 512KB 下行 + 双轮稳定性校验 + 第 3 层长思考静默保活（10..180s）。
   - **关键技术方案**：使用 `tokio` + `hyper` + `tokio-rustls` + 自定义计时 `Connector`（而非黑盒 `reqwest`）精准采集 `dns_ms` / `tcp_ms` / `tls_ms` / `ttfb_ms` / `protocol (h2/http1.1)` 与 `reused_connection` 标志；通过 `tokio_util::sync::CancellationToken` 实现毫秒级取消，每阶段向前端发送 `speedtest:progress` 事件。

6. **代理、唤醒、备份与本地服务 (`proxy/`, `wakeup/`, `backup/`, `integrations/`)**：
   - `LoopbackProxyRouter`：`tokio::net::TcpListener` + `peek(1)` 识别 `0x05`（SOCKS5）vs ASCII（HTTP CONNECT/明文），本地终结上游凭据，确定性端口区间 `40000..59999`，60s 双向空闲超时。
   - `ProxyManagementService`：4 级 Fail-Closed 代理决议、精确环境变量与 Electron flags 注入、Mihomo `stdin` 管道注入 + 11 项安全黑名单。
   - `WakeupTransportCoordinator`：完整保留 3 通道（Standalone `agy acp --sandbox` + 日志防串号审计 / 官方 `language_server` Connect-RPC / Clientless SSE 过滤 `thought: true`）、5 字段 Cron、30s 巡检 + SQLite `claim` 防重入、并发 3 批量验证。
   - `BackupAndWebDavService`：`zip` crate 替代 `ditto` 生成双格式本地备份、7 阶段可取消备份目录迁移、WebDAV 域名白名单 + Basic Auth 同步。
   - `LocalWebSocketServer`（`127.0.0.1:19528..19627` + `server.json` + 完整普通消息与 `request.automation` v1 9 个操作）、`WebReportHttpServer`（`0.0.0.0:18081..18180` `/report` MD/YAML/HTML）、`DeepLinkRouter`、`T3CodeIntegrator`、`OrcaIntegrator`（Unix Domain Socket JSONL RPC）、`AgyPowertoolsSyncService`。

---

## 6. CLI 与 MCP Server 迁移设计（`crates/antigravity-cli`）

- **架构形态**：与主应用同处 `src-tauri` Cargo Workspace，但作为**独立极简二进制 Crate** 编译，仅依赖 `antigravity-core`（路径与协议常量）+ `tokio-tungstenite` + `serde_json`，不链接任何 GUI/WebView 库，保证冷启动 `< 15ms`、单文件体积 `< 3MB`。
- **100% 协议与命令对齐**：
  - 保留全部子命令：`doctor`、`account platforms|list|quota [--refresh]|switch [--launch]`、`t3code instances|providers|switch`、`mcp`、`skill`；
  - 全局 `--json` 解析、stdout/stderr 格式、退出码（`0`/`1`）完全不变；
  - `AutomationWsClient` 强制绕过系统代理直连 `ws://127.0.0.1:<ws_port>`（建连 5s / 请求 120s 超时）；
  - `StdioMcpServer` 保留 NDJSON JSON-RPC 2.0（`protocolVersion: "2024-11-05"`）及全部 9 个 MCP 工具（`check_connection`、`list_platforms`、`list_accounts`、`get_account_quota`、`refresh_account_quota`、`switch_account`、`list_t3code_instances`、`list_t3code_providers`、`switch_t3code_provider_account`）。
- **Tauri 2 Sidecar 打包兼容**：
  - 在 `tauri.conf.json` 配置 `"bundle": { "externalBin": ["binaries/antigravity-view-cli"] }`；
  - Tauri 打包时自动剥离 target triple 后缀并置入 `Antigravity View.app/Contents/MacOS/antigravity-view-cli`，使现有用户的 MCP JSON 配置、Agent 脚本与 `scripts/install.sh --link-cli` **零修改无缝沿用**。

---

## 7. Tauri 2 壳层、原生交互与 IPC 契约（`src-tauri/`）

### 7.1 Tauri 2 插件与窗口配置

- **官方插件清单**：
  - `tauri-plugin-single-instance`（防双开 + 唤醒主窗 + 转发 Deep Link）
  - `tauri-plugin-deep-link`（注册 `antigravity-view://`）
  - `tauri-plugin-autostart`（替代 `SMAppService.mainApp`，绑定 `config.launchAtLogin`）
  - `tauri-plugin-notification`（替代 `UNUserNotificationCenter`，发自动切号与低配额预警）
  - `tauri-plugin-dialog`（替代 `NSOpenPanel`/`NSSavePanel`，导入多文件与 `0o600` 导出）
  - `tauri-plugin-clipboard-manager`（替代 `NSPasteboard`）
  - `tauri-plugin-opener`（替代 `NSWorkspace.shared.open` 打开目录与浏览器链接）
  - `tauri-plugin-positioner`（精准锚定 330×440 托盘弹层在状态栏图标下方）
  - `tauri-plugin-window-state`（可选，记忆主窗口几何位置）
- **主窗口配置（`tauri.conf.json`）**：
  - `label: "main"`, `title: "Antigravity View"`, `width: 1220`, `height: 800`, `minWidth: 1020`, `minHeight: 680`, `titleBarStyle: "Overlay"`, `hiddenTitle: true`；
  - 拦截 `WindowEvent::CloseRequested`：关闭窗口时 `api.prevent_close()` + `window.hide()` 保持托盘常驻（点击菜单栏「退出」或 `⌘Q` 才真正退出）；
  - `RunEvent::ExitRequested` / `Exit` 执行 9 步有序优雅停机（总预算 `900ms`）：取消 Token/测速/保活任务 → `cdp.stop_all_and_dispose()` → 停配额调度 → 停本地自动导入 → 停定时备份 → 停归因采样 → 停 WS（删除 `server.json`）→ 停 WebReport → 停环回代理与 Mihomo。

### 7.2 macOS 菜单栏双行配额与 330×440 弹层方案

1. **状态栏动态配额展示**：
   - Tauri 2 内置 `TrayIcon` 支持 `set_title`（天然覆盖 `horizontal` 单行布局）与动态 `set_icon`（支持 Retina 2x RGBA 位图）。
   - **针对 `stacked` 紧凑双行布局（如 `G5 88%` / `C5 64%` 右对齐 + 语义红/橙/绿着色）**：
     - **推荐方案（纯 Rust + 零私有 API 风险）**：使用轻量 2D 渲染（`tiny-skia` + `ab_glyph` 或 macOS CoreGraphics/CoreText）按 2x Retina 像素绘制 `品牌矢量图标 + 双行等宽数字` PNG/RGBA 图像，直接通过 `tray.set_icon(Some(Image::new_owned(...)))` 更新；在深浅菜单栏变化时响应系统主题事件自动重绘，**同时兼容 `horizontal` 与 `stacked` 两种布局且完全支持按状态着色（`<=30%` 红、`<=60%` 橙、其余绿）**。
     - 点击托盘图标切换显示隐藏副窗口 `tray-popover`（`330×440`, `decorations: false`, `transparent: true`, `alwaysOnTop: true`, `skipTaskbar: true`, `visible: false`，macOS 上通过 `window-vibrancy` 应用 `NSVisualEffectMaterial::Popover` + `14px` 圆角），通过 `positioner` 定位至托盘正下方并监听 `WindowEvent::Focused(false)` 自动隐藏。
2. **弹层切号确认**：
   - 在托盘弹层点击候选账号切号时，调用 `tauri-plugin-dialog` 原生系统确认弹窗（`MessageDialog`），确保主窗口隐藏时确认框仍置顶可见。

### 7.3 Tauri IPC Commands 与 Events 契约总览

采用 `tauri-specta` 导出强类型接口，前端按领域调用：

| 领域 | Tauri Commands（`invoke`） | 后端推送 Events（`emit`） |
| :--- | :--- | :--- |
| **启动与全局** | `bootstrap_state`, `reload_all_data`, `get_config`, `update_config`, `detect_clients`, `handle_deep_link`, `open_data_dir`, `quit_app` | `app:state_changed`, `app:toast`, `app:deep_link`, `app:clients_detected` |
| **账号与切号** | `list_accounts`, `get_account_detail`, `quick_switch`, `switch_account_with_options`, `launch_current_client`, `switch_to_recommended`, `refresh_all_quotas`, `refresh_account_quota`, `update_account_notes_and_2fa`, `copy_refresh_token`, `export_accounts_json`, `get_switch_history`, `clear_switch_history` | `quota:refresh_state`（含 `isRefreshingAll`、`refreshingIds`、`recentlyRefreshedIds`）, `account:switched`, `accounts:updated` |
| **添加/导入/RT** | `oauth_start_login`, `oauth_cancel_login`, `oauth_submit_manual_callback`, `import_from_text`, `import_from_files`, `import_from_cockpit_tools`, `import_from_local_client`, `import_from_legacy_tools`, `extract_refresh_tokens`, `persist_recovered_rt`, `export_refresh_tokens` | `oauth:status` |
| **回收站与批量删** | `list_recycle_bin`, `move_to_recycle_bin`, `restore_from_recycle_bin`, `delete_recycle_bin_item`, `export_and_clear_recycle_bin`, `start_batch_delete`, `get_batch_delete_job`, `pause_batch_delete`, `resume_batch_delete`, `retry_failed_batch_delete`, `clear_batch_delete_job` | `batch_delete:progress`（替代原前端 250ms 轮询） |
| **Token 用量与续航** | `get_token_usage_snapshot`, `refresh_token_usage(force)`, `query_token_usage_report(filter)`, `load_conversation_audit(conv_id)`, `get_calibration_and_forecast(force)`, `set_runway_window(window)`, `get_rehydrate_hook_status`, `set_rehydrate_hook_enabled(enabled)` | `token_usage:updated`（30s 定时与手动扫描完成后推送） |
| **模型测速** | `get_speed_test_state`, `start_speed_test(config)`, `cancel_speed_test`, `start_idle_keep_alive(config)`, `cancel_idle_keep_alive`, `refresh_system_proxy`, `delete_speed_test_report(id)`, `clear_speed_test_history`, `format_speed_test_markdown(id)` | `speedtest:progress`, `speedtest:completed`, `keepalive:tick`, `keepalive:completed` |
| **2FA 保险库** | `list_mfa_entries`, `save_mfa_entry`, `delete_mfa_entry`, `parse_otpauth_uri`, `compute_totp_codes`（或前端纯 JS/WASM 每秒计算零 IPC 开销） | `mfa:updated` |
| **备份与 WebDAV** | `create_local_backup`, `list_webdav_backups`, `restore_webdav_backup`, `migrate_backup_dir`, `cancel_backup_migration` | `backup:migration_progress` |
| **代理/多开/唤醒（预留完整后端）** | `list_proxy_routes`, `save_proxy_route`, `list_instances`, `create_instance`, `delete_instance`, `scan_orphan_dirs`, `clean_orphan_dirs`, `list_wakeup_rules`, `save_wakeup_rule`, `run_batch_verification` | `wakeup:event`, `verification:progress` |

---

## 8. 前端应用与设计系统迁移设计（`src/`）

### 8.1 页面与弹窗 1:1 功能映射表

| 原 SwiftUI 视图 | 新 React 模块 | 必须 100% 保留的核心功能与交互 |
| :--- | :--- | :--- |
| `SidebarShellView` + `CommandPaletteView` | `UnifiedToolbar` + `CommandPalette` + `GlobalShortcuts` | 左侧品牌图标 + WS 在线状态点（tooltip 示端口）；居中 `240×28px` `⌘K` 搜索条；右侧 4 项分段导航（账号总览带总数胶囊）+ 旋转刷新按钮 + 设置按钮；全局 `⌘K`/`⌘R`/`⌘N`/`⇧⌘S`/`⌘,`/`⌘1..4`；600px 命令面板（账号/操作/页面 3 分组 + 多词 AND 搜索 + 键盘循环选择）；底部毛玻璃 Toast（3.5s）与全局切号确认 Dialog |
| `AccountsView`（1,706 行） | `features/accounts/` | 页头续航胶囊 `AccountsHeaderRunwayPill`、空列表 `~/.cockpit_tools` 导入按钮、切号历史/回收站/添加账号入口；可隐藏桌面增强快捷条（中文化/额度胶囊/布局/权限）；批量删除实时进度条（暂停/恢复/重试）；搜索/套餐筛选/4 项排序（当前账号恒置顶不变量）/3 态视图持久化（`grid` 295–400px 自适应、`list`、`compact` 双击切号）；账号卡片验证提醒条、按族排序配额井区（5h 优先于周池、流光刷新动画、精确重置 tooltip）、内嵌 RT 脱敏条（展开/复制）、`⌥ Option`+主按钮弹出切号选端、右键菜单、多选底部悬浮批量胶囊 |
| 账号页 7 个 Sheet | `features/accounts/modals/` | ① `LaunchSwitchModal`（Desktop/IDE/CLI + CLI 目录与复制安全命令 + 仅重试启动断点）；② `AddAccountModal`（OAuth 自动/手动回调、Token/批量文本/多文件、3 源迁移导入）；③ `RefreshTokenExtractorModal`（780×560，搜索/仅有效/显隐/本机补提/写回加密库/3 格式复制导出）；④ `AccountNotes2FAModal`（RT、标签<=10、备注<=200、实时 TOTP 同步保险库、手机号）；⑤ `AccountErrorDetailModal`（禁用/配额风控链接/`agy` CLI 诊断）；⑥ `RecycleBinModal`（还原/删/导出清空）；⑦ `SwitchHistoryModal`（200 条审计日志） |
| `TokenUsageView` + `TokenUsageAnalytics` + `PaidAccountRunwaySection` | `features/token-usage/` | 9 大分析模块：筛选栏（默认今天/6 范围、会话类型、模型/工作区、含缓存开关、150ms 防抖搜索、元信息）→ 核心 KPI 与 4 等分拆解 → **付费池实时续航**（健康徽章、速率窗口切换、双池瓶颈、2×2 指标格、可折叠账号倍率明细）→ 双横向比例条 → **Canvas 按天平滑面积折线图**（7 指标切换、Top 4 峰值、连续 Hover 游标）→ 12 列分页调用明细（20/页）→ **Canvas 365 天 53×7 热力图**（5 色阶、点击锁定）→ 双栏可交叉筛选分页表（模型/工作区，8/页）→ 会话类型表 → 按会话明细表（25/页）；+ 2 弹窗：逐轮审计（780×520）& 14 天配额预测/校准/Rehydrate Hook（760×540） |
| `SpeedTestView`（1,061 行） | `features/speed-test/` | 3 端点选择、直连/系统代理/自定义代理切换、系统代理实时探测徽章、线路备注与一键锁定当前 IP、双轮校验与 512KB 下行复选；7 阶段实时进度胶囊；Hero 评级卡（`S/A/B/C/F`、与上次 Δ 对比、双轮抖动、复制 Markdown 报告、4 项红线门禁胶囊）；2×2 Bento 指标卡（含本机代理内核 CPU% 预警）；5 阶段耗时横向柱状图；第 3 层长思考静默保活探测（30/65/95/120s 读秒）；历史对比表（按时间/综合分排序、最优皇冠标、点击切换、单删/清空） |
| `MfaVaultView` | `features/mfa-vault/` | 添加条目（自动解析 `otpauth://`）、实时搜索、自适应卡片网格（>=320px）、每秒平滑倒计时圆环（`<=5s` 变红）、`123 456` 等宽码、复制、前端 Canvas/SVG 生成 `220×220` 无插值清晰二维码弹窗、删除 |
| `SettingsView` | `features/settings/` | 760×600 居中 Modal + 3 Tab：常用（主题、7 项核心开关、已检测客户端版本徽章、菜单栏布局/前缀/指标、路径与终端）、配额与切号（定时刷新与预警、自动切号双窗口阈值与家族/积分开关、CDP 预设）、数据与备份（目录、定时备份、保留天数、立即双格式备份、WebDAV 开关/配置/远端列表与一键还原） |

### 8.2 设计系统与视觉令牌（CSS Variables 精确对照）

```css
/* src/styles/tokens.css — 100% 复现 DesignSystem.swift 与 TokenPalette */
:root {
  --font-sans: -apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", sans-serif;
  --font-rounded: "SF Pro Rounded", -apple-system, BlinkMacSystemFont, sans-serif;
  --font-mono: ui-monospace, "SF Mono", Menlo, monospace;

  --radius-sm: 8px;
  --radius-well: 10px;
  --radius-card: 16px;
  --radius-lg: 20px;

  /* Light Theme */
  --bg-canvas: #F5F6F9;
  --bg-card: #FFFFFF;
  --bg-well: #F5F6F9;
  --border-hairline: rgba(0, 0, 0, 0.085);
  --text-primary: rgba(0, 0, 0, 0.88);
  --text-secondary: rgba(0, 0, 0, 0.55);

  /* Semantic Colors (macOS System) */
  --color-accent: #007AFF;
  --color-green: #34C759;
  --color-orange: #FF9500;
  --color-red: #FF3B30;
  --color-purple: #AF52DE;
  --color-teal: #30B0C7;

  /* Token Usage Dedicated Palette (Light) */
  --token-bg-canvas: #F5F6F9;
  --token-heat-0: #EAEFF6;
  --token-heat-4: #144FC2;
}

:root[data-theme="dark"] {
  --bg-canvas: #1C1D21;
  --bg-card: #28292E;
  --bg-well: rgba(255, 255, 255, 0.045);
  --border-hairline: rgba(255, 255, 255, 0.085);
  --text-primary: rgba(255, 255, 255, 0.92);
  --text-secondary: rgba(255, 255, 255, 0.58);

  /* Token Usage Dedicated Palette (Dark) */
  --token-bg-canvas: #1C212D;
  --token-bg-control: #282E3C;
  --token-border: rgba(69, 82, 105, 0.8);
  --token-heat-4: #F0F5FC;
}
```

- **性能保障**：
  - 数字统一 `font-variant-numeric: tabular-nums`；
  - 账号网格/列表超过 50 条或 Token 明细表超过 200 条时使用 `@tanstack/react-virtual`；
  - Token 用量重算（筛选、聚合、365 天矩阵）由 Rust 后端 `query_token_usage_report` 异步计算返回轻量聚合 DTO，避免将上万条原始 Call 一次性序列化到 WebView 引起主线程卡顿；
  - 2FA 每秒倒计时与 TOTP 码计算在前端轻量纯 TypeScript HMAC-SHA1 实现（不每秒跨 IPC 轮询）。

---

## 9. 构建、打包、发布与 CI/CD 迁移方案

### 9.1 图标、资源与 Sidecar 装配

1. **图标**：复用 `Assets/AppIcon-preview.png`（已具 macOS Sequoia Squircle + 投影）经 `pnpm tauri icon` 生成 `src-tauri/icons/` 整套 `.icns` / `.ico` / PNG，另生成 `tray-template.png`（18×18 / 36×36@2x）用于菜单栏基础图标。
2. **资源打包**：`Sources/AntigravityServices/Resources/{cdp/*, cockpit_rehydrate_after_compact.py}` 完整迁至 `src-tauri/resources/`，并在 `tauri.conf.json` 声明 `bundle.resources`。
3. **Sidecar 编译前置脚本（`scripts/build-sidecar.sh`）**：编译 `cargo build --release -p antigravity-cli --target <triple>`，将产物拷贝为 `src-tauri/binaries/antigravity-view-cli-<triple>`，交由 `tauri build` 自动打入 `.app/Contents/MacOS/antigravity-view-cli`。

### 9.2 发布产物与 `install.sh` 100% 向后兼容

- 复用现有 `scripts/release-version.py`（Conventional Commits 自动 SemVer + Release Notes + `CHANGELOG.md`），新增一步 `scripts/sync-version.py <version>` 同步更新 `package.json`、`src-tauri/tauri.conf.json` 及 `src-tauri/Cargo.toml`。
- 调整 `scripts/package-release.sh` 在 `pnpm tauri build --bundles app,dmg` 后重命名/补充归档，**保持发布产物命名与 `scripts/install.sh` 零破坏兼容**：
  - `AntigravityView-v{V}-macos-{ARCH}.zip`
  - `AntigravityView-v{V}-macos-{ARCH}.dmg`
  - `antigravity-view-cli-v{V}-macos-{ARCH}.tar.gz`
  - `SHA256SUMS.txt`
- **CI/CD 改造**：
  - `.github/workflows/ci.yml`：前端 `pnpm install --frozen-lockfile && pnpm typecheck && pnpm build` + Rust `cargo clippy --workspace -- -D warnings && cargo test --workspace`（启用 `Swatinem/rust-cache@v2` 与 pnpm cache）。
  - `.github/workflows/release.yml`：支持 `macos-15` (`arm64`) 及可扩展 `macos-13` / `x86_64-apple-darwin` 交叉编译（乃至未来 Windows/Linux 矩阵），保留 Ad-hoc 签名并预留 Apple Developer 公证与 `tauri-plugin-updater` `latest.json` 扩展位。
- **本地开发体验**：`pnpm tauri dev` 原生取代 `scripts/dev-watch.sh`，支持前端毫秒级 Vite HMR 与 Rust 增量重编译重启。

---

## 10. 分阶段实施路线图、验收矩阵与风险控制

### 10.1 六阶段实施路线图

| 阶段 | 里程碑目标 | 核心交付物 | 阶段退出验收标准 |
| :--- | :--- | :--- | :--- |
| **Phase 0** | 脚手架与黄金样本固化 | 初始化 Tauri 2 + React/Vite + Cargo Workspace 骨架；使用现网 Swift 版导出包含加密账号、2FA Checkpoint、6 个 SQLite 库、测速历史的黄金测试夹具目录 | `pnpm tauri dev` 空壳可运行；`cargo test --workspace` 与 `pnpm build` 绿灯 |
| **Phase 1** | `antigravity-core` 全量迁移与字节级兼容验证 | 完成 Paths、Crypto（AES-256-GCM / LocalVault / ElectronSafeStorage / AtomicIO）、Protobuf、全部 6 个 SQLite/JSON Store 与 7 大纯领域引擎 | 13 项 Core 单测 100% 通过 + **Rust 读取 Swift 黄金样本并回写再交 Swift 读取双向 100% 通过** |
| **Phase 2** | 核心服务主链路 + `antigravity-cli` | 完成 `PlatformAdapter` (macOS)、Auth/OAuth/Import/RT Extractor、ClientDetector/Process/Keychain/Vscdb/SwitchCoordinator、三通道 Quota、Desktop CDP、LocalWSServer 与独立 `antigravity-view-cli` (含 MCP) | `antigravity-view-cli doctor/account/mcp` 与现网协议 100% 互通；可完成真实账号 OAuth、配额刷新与三端切号 |
| **Phase 3** | 全量扩展服务完备化 | 完成 TokenUsageScanner + 归因 + Rehydrate Hook、GeminiSpeedTest（`hyper`/`rustls` 分段耗时 + 静默保活）、LoopbackProxy + Mihomo、Wakeup 3 通道、Backup/WebDAV、WebReport HTTP、T3Code/Orca/Powertools | 16 项 Services 单测 100% 移植通过；覆盖 pipe >220KB 无死锁、代理防凭据泄漏、测速红线等全部回归场景 |
| **Phase 4** | Tauri 2 壳层、菜单栏与全部前端页面 | 实现 ~65 个 `tauri-specta` IPC Commands + Events、双行配额 TrayIcon + 330×440 Popover、一体化工具栏 + `⌘K`、4 大主页面 + 设置弹窗 + 全部 9 个业务 Sheet | 全量界面视觉与交互逐项对齐现网 SwiftUI 版本；亮/暗主题、快捷键、拖拽/导出/复制/Toast 全部真机验证通过 |
| **Phase 5** | 构建打包、CI/CD 与清理收尾 | 适配 `package-release.sh`、`install.sh`、`ci.yml`、`release.yml`；完成 `.dmg`/`.zip`/Sidecar CLI 实机安装验证；在迁移分支移除旧 `Sources/`、`Tests/`、`Package.swift` 并更新 `README.md` | 完整走通 `install.sh --link-cli`、零 Gatekeeper 拦截、CLI/MCP 联调、真实 `~/.antigravity_view` 原地无损升级验收 |

### 10.2 核心回归验收矩阵

1. **跨实现双向兼容测试（新增必做）**：
   - Swift 写 → Rust 读：账号解密、30 天轮换判断、SQLite 索引、配额历史、`group_settings.json` 迁移、MFA Vault 及 Checkpoint SHA-256 校验、代理路由解密、测速历史。
   - Rust 写 → Swift 读：确认新版本写入的数据在回滚至 `main` Swift 版本后依然完全可读。
2. **单元与集成测试全量移植（29/29 项）**：
   - Core 13 项：信封轮换、Electron `v10`/`v11`、Vscdb Protobuf、Token 零重复计费、回收站恢复、Group 乐观锁与 MFA Checkpoint、Tier 归一化、周门控投影、自动切号防乒乓、定价时间节点与 TOTP、付费池续航（忽略免费号 / 5h 瓶颈与可持续 / 自动窗回退与双池预扣 / 校准排除 Carbon）。
   - Services 16 项：OAuth 手动回调、Mail OTP、`.asar` Pickle、`state.vscdb` 注入、进程参数与安全 CLI 命令、孤儿目录清理、配额解析与脱敏、Wakeup 分类与 Cron、Rehydrate 无损切换、代理模式与注入、CDP WS 环回校验、Deep Link 互斥、WebReport 3 格式、Powertools 同步、大 stdout 无死锁、测速与 RT 提取。
3. **真机端到端验收**：
   - 冷启动自动读取现有 `~/.antigravity_view`；菜单栏双行配额显示与 Popover 切号；`⌘K` 切号；Desktop/IDE/CLI 三端切号与伴生客户端重启；CDP 胶囊 90s 回传与中文化热切换；Token 用量 365 天热力图与 30s 实时刷新；Gemini 测速 7 阶段与静默保活；2FA 倒计时与 QR 导出；`antigravity-view-cli doctor --json` 与 MCP 客户端接入；优雅退出后无僵尸子进程与残留 `server.json`。

### 10.3 Top 8 迁移风险与防控预案

| 编号 | 风险点 | 潜在后果 | 防控预案 |
| :---: | :--- | :--- | :--- |
| R1 | Rust `serde` 键名与现有 JSON 不一致 | 无法读取存量 `config.json` / `accounts/*.json` 或写坏文件 | 严格按第 3.4 节分结构体标注 `rename_all`，并用 Swift 黄金样本跑反序列化与 round-trip 断言 |
| R2 | macOS Keychain C API 覆写触发系统弹窗 | 每次切号弹出“输入登录钥匙串密码”打断自动切号 | macOS 写入共享凭据严格沿用 `/usr/bin/security add-generic-password -U`，严禁 `-A`/`-T` |
| R3 | 测速引擎使用黑盒 `reqwest` 丢失分段指标 | 缺失 DNS/TCP/TLS 拆分与 H2 连接复用检测 | 测速模块独立基于 `hyper` + `tokio-rustls` 自定义计时 `Connector` 实现 |
| R4 | macOS 菜单栏双行紧凑排版在 WebView/Tray 受限 | 无法像 AppKit 原生渲染 `G5/C5` 双行及语义着色 | 通过 Rust 离屏绘制 2x Retina 图标位图传入 `TrayIcon::set_icon`，完美复现双行与语义色 |
| R5 | 托盘 Popover 失去焦点不收起或跨 Space 失效 | 弹层悬浮遮挡屏幕体验差 | 副窗口配 `skip_taskbar` + macOS `NSWindowCollectionBehavior`（`canJoinAllSpaces`）+ `Focused(false)` 自动隐藏 |
| R6 | MFA Checkpoint SHA-256 格式不匹配 | 无法恢复历史 Swift 生成的 2FA 备份点 | 校验层内置标准 JSON 与 Swift `prettyPrinted`（`"key" : value`）双格式回退校验 |
| R7 | 大规模 Token 日志序列化阻塞 WebView 主线程 | Token 用量页筛选/翻页卡顿 | 全部聚合、筛选、热力图矩阵与分页在 Rust 侧完成，前端仅接收当前视图聚合 DTO 与当页 20/25 条记录 |
| R8 | Sidecar CLI 路径变更破坏外部 MCP 配置 | 用户已配置的 Claude/Cursor/Antigravity MCP 失联 | 通过 `externalBin` 保证 CLI 仍位于 `.app/Contents/MacOS/antigravity-view-cli`，并保持 `server.json` 与 WS v1 协议逐字段兼容 |
