# Antigravity 多账号管理功能需求文档（PRD）

> **文档来源**：基于开源项目 [`jlcodes99/cockpit-tools`](https://github.com/jlcodes99/cockpit-tools) 完整源码深度分析提取。
> **范围说明**：本需求文档剥离了原仓库中的其他 AI 平台模块（Codex、Cursor、Windsurf 等），完整提取并系统化沉淀其中**管理 Antigravity 多账号的全部功能**（包含 Antigravity 专属模块及直接服务于 Antigravity 的通用基础设施）。

---

## 目录

1. [产品定位与目标客户端生态](#1-产品定位与目标客户端生态)
2. [核心数据模型与本地安全存储架构](#2-核心数据模型与本地安全存储架构)
3. [账号录入、认证、元数据与全生命周期管理](#3-账号录入认证元数据与全生命周期管理)
4. [多客户端切号、启动初始化与桌面端增强注入](#4-多客户端切号启动初始化与桌面端增强注入)
5. [应用多开与运行环境隔离](#5-应用多开与运行环境隔离)
6. [配额监控、自动刷新与智能自动切号](#6-配额监控自动刷新与智能自动切号)
7. [定时唤醒（Wakeup）与批量唤醒验证](#7-定时唤醒wakeup与批量唤醒验证)
8. [Token 用量统计、成本分析与配额容量校准](#8-token-用量统计成本分析与配额容量校准)
9. [账号级代理管理与 SSH 远程服务器同步](#9-账号级代理管理与-ssh-远程服务器同步)
10. [外部集成与自动化接口（WebSocket / CLI / MCP / Web Report）](#10-外部集成与自动化接口websocket--cli--mcp--web-report)
11. [前端界面、交互设计与桌面常驻入口](#11-前端界面交互设计与桌面常驻入口)
12. [非功能性需求与跨平台能力矩阵](#12-非功能性需求与跨平台能力矩阵)

---

## 1. 产品定位与目标客户端生态

### 1.1 产品定位
构建一款本地优先、跨平台（macOS / Windows / Linux）的 **Antigravity 多账号管理桌面工具**，面向同时持有多个 Google / Antigravity 账号的开发者与重度用户，解决多账号安全保管、一键/无感切号、多客户端统一调度、配额实时监控、耗尽自动切号、定时唤醒重置、多开隔离并行、Token 成本审计、账号级代理隔离及远程 SSH 环境同步等全链路需求。

### 1.2 三类 Antigravity 客户端形态与版本分水岭
系统必须同时纳管 Antigravity 生态下的三类运行时客户端（枚举 `AntigravityLaunchClient`：`antigravity` | `antigravity_ide` | `cli`），并根据客户端实际版本自动路由认证存储与多开隔离策略：

| 客户端形态 | 运行时标识 | 版本分水岭 | 认证存储机制 | 多开登录隔离能力 |
| :--- | :--- | :--- | :--- | :--- |
| **Antigravity Desktop App**（独立桌面端） | `antigravity` | `< 2.0.0` | 旧版独立 SQLite（`state.vscdb` + Protobuf） | 支持多实例独立账号并行 |
| **Antigravity Desktop App**（独立桌面端） | `antigravity` | `>= 2.0.0`（或版本未知默认回退） | 系统凭据库 + 回退文件 `~/.gemini/jetski-standalone-oauth-token` | **Windows**：支持文件存储级真·独立账号多开；<br>**macOS / Linux**：共享系统登录，仅隔离项目与配置 |
| **Antigravity IDE**（VS Code 派生） | `antigravity_ide` | `< 2.6`（以 `product.json` 的 `ideVersion` 为准） | 独立 SQLite（`state.vscdb` + Protobuf） | 支持多实例独立账号并行，支持扩展无感切号 |
| **Antigravity IDE**（VS Code 派生） | `antigravity_ide` | `>= 2.6` | 与 Desktop App / `agy` CLI 共享系统凭据，并事务性同步 `state.vscdb` | 共享全局登录，独立目录仅隔离项目与本地设置 |
| **Antigravity 官方 CLI**（`agy`） | `cli` | 最低兼容版本 `>= 1.5.22` | 共享系统凭据 + `~/.gemini/antigravity-cli/antigravity-oauth-token` | 终端切号启动，支持工作目录记忆与代理环境注入 |

### 1.3 功能全景架构图

```mermaid
flowchart TB
    UI["桌面 UI / 代理管理中心 / 2FA 保险库 / 托盘 / macOS 菜单栏 / 悬浮卡片"]
    EXT["外部与生态联动：WebSocket 扩展 / CLI / MCP / Web Report / T3 Code & Orca"]

    subgraph Core["Antigravity 多账号核心能力层"]
        M1["账号数据与加密存储<br/>AES-256-GCM / SQLite 索引 / 2FA 保险库 / 回收站 / 备份与 WebDAV"]
        M2["认证与多源导入<br/>OAuth / Token / 本机导入 / 插件同步 / DeepLink"]
        M3["多客户端切号与启动<br/>系统凭据 / SQLite Protobuf / 无感切号 / 进程控制"]
        M4["多开与运行隔离<br/>App & IDE 实例 / Win 独立登录 / 孤立目录清理"]
        M5["配额监控与自动切号<br/>agy CLI / CloudCode API / CDP 胶囊 / 历史趋势 / 族级阈值"]
        M6["定时唤醒与验证<br/>ACP / Gateway / Cron & 重置触发 / 风控批量验证"]
        M7["Token 用量与容量预测<br/>Protobuf 扫描 / 归因计费 / 容量校准 / 14 天预测 / Rehydrate"]
        M8["网络代理与 SSH 同步<br/>四级代理路由 / 代理目录中心 / Win->Linux 远端安全切号"]
    end

    UI --> Core
    EXT --> Core
    Core --> Clients["目标客户端：Antigravity App / Antigravity IDE / agy CLI / 远端 SSH Server"]
```

---

## 2. 核心数据模型与本地安全存储架构

### 2.1 核心数据结构

#### 2.1.1 账号实体（`Account`）
采用 **核心共享层 + 桌面扩展层** 双层兼容模型（非桌面进程写回时必须无损保留桌面扩展字段）：

| 字段分类 | 字段名 | 类型 | 语义与业务约束 |
| :--- | :--- | :--- | :--- |
| **基础标识** | `id` | `String` | 新账号确定性生成：`antigravity_{md5(email.trim().to_lowercase())}`；历史或重导入账号保留原 ID 以维系实例、分组、唤醒任务引用 |
| | `email` | `String` | Google 账号邮箱 |
| | `name` | `Option<String>` | 显示名（优先 `name`，回退 `given_name + family_name`） |
| | `created_at` / `last_used` | `i64` | 创建时间、最后使用/更新 Unix 秒时间戳 |
| | `last_switched_at` | `Option<i64>` | 最后成功切号 Unix 秒时间戳（写入时取新旧最大值，保证单调不回退） |
| **元数据** | `tags` | `Vec<String>` | 自定义标签（小写去重，单标签 `<= 20` Unicode 字符，最多 `10` 个） |
| | `notes` | `Option<String>` | 自由备注（前端上限 `200` 字符） |
| **扩展凭据备注**（仅本地加密存储） | `two_factor_secret` | `Option<String>` | 2FA TOTP Base32 密钥 |
| | `account_password` | `Option<String>` | 账号登录密码 |
| | `phone_number` | `Option<String>` | 绑定手机号 |
| | `mail_url` | `Option<String>` | 邮件取件/收件箱查询 URL |
| | `aux_email` | `Option<String>` | 辅助/恢复邮箱 |
| **状态与风控** | `pending_oauth` | `bool` | 预创建待授权草稿卡片标记（未完成 OAuth 前为 `true`） |
| | `disabled` | `bool` | 禁用标记（自动切号与令牌池自动忽略） |
| | `disabled_reason` | `Option<String>` | 禁用原因（`invalid_grant` / `verification_required` / `subscription_required` / `tos_violation`） |
| | `disabled_at` | `Option<i64>` | 禁用 Unix 秒时间戳 |
| | `protected_models` | `HashSet<String>` | 配额保护机制屏蔽的模型集合 |
| | `quota_error` | `Option<QuotaErrorInfo>` | 最近配额错误（`code`、`message`、`reason`、`validation_url`、`timestamp`） |
| | `agy_quota_check` | `Option<AgyQuotaCheck>` | `agy` CLI 刷新诊断（微秒 `started_at`、`error{reason, detail, exit_code, cli}`、`fallback_succeeded`） |
| **核心载荷** | `token` | `TokenData` | OAuth 凭据与 Cloud Code 项目上下文 |
| | `quota` | `Option<QuotaData>` | 配额快照、窗口摘要、AI 积分与订阅等级 |
| | `usage_updated_at` | `Option<i64>` | 配额最后落盘时间戳 |
| **内部保护** | `storage_generation` | `Option<String>` | UUID v4 代际标识；新建或从回收站恢复时刷新，防止异步刷新覆盖已删除重导入的同名账号 |
| | `egress_proxy_url` | `Option<String>` | 历史遗留出口代理 URL，**永不序列化到 IPC、WebSocket 或导出 JSON** |

#### 2.1.2 凭据实体（`TokenData`）
- `access_token`、`refresh_token`、`expires_in`、`expiry_timestamp`、`token_type`（默认 `"Bearer"`）、`id_token`（写入本地客户端登录态）
- `email`、`session_id`（Google UserInfo `id`）
- `project_id`（Google Cloud 项目 ID；加载时若为占位假值 `"aicode-consumers"` 自动清洗为 `None`）
- `is_gcp_tos`（是否 GCP ToS 账号；若 `project_id` 为空则自动清除假标记）
- `oauth_client_key`（当前标识为 `"antigravity_enterprise"`）
- `granted_scopes`（空格分隔的实际授予权限；需提供 `lacks_aicode_scope()` 检测是否缺少 `https://www.googleapis.com/auth/aicode`，缺失会导致新版客户端自动登出）

#### 2.1.3 配额实体（`QuotaData`）
- `models: Vec<ModelQuota>`：单模型配额（`name`、`display_name`、`percentage: 0..=100`、`reset_time` RFC3339、`summary_exhausted` 精确耗尽标记）
- `quota_summary_groups: Option<Vec<QuotaSummaryGroup>>`：窗口化摘要分组（`id`、`name`、`models`、`windows[{id, period, percentage, reset_time, summary_exhausted}]`，涵盖 `claude:5h`、`claude:weekly`、`gemini:5h`、`gemini:weekly`、`carbon:weekly`），内置退役 Argon 池清理逻辑
- `credits: Vec<CreditInfo>`：付费账号 AI 积分（`credit_type`、`credit_amount`、`minimum_credit_amount_for_usage`）
- `subscription_tier` / `tier_id`：订阅层级，前端规范化展示为 `FREE`、`PRO`、**`ULTRA 5X`**（对应 `G1_ULTRA_LITE_TIER` / `Google AI Ultra 5x`）与 **`ULTRA 20X`**（对应 `G1_ULTRA_TIER` / `Google AI Ultra 20x`）；新值为空或 `"unknown"` 时保留已有有效值
- `is_gcp_tos`、`project_id`、`is_forbidden`（403/封禁）
- `queried_with_agy: Option<bool>`、`quota_data_stale`、`quota_summary_stale`、`quota_summary_updated_at`、`last_updated`

#### 2.1.4 索引实体（`AccountIndex` & `AccountSummary`）
- `AccountIndex`：`version`（`"2.0"`）、`accounts: Vec<AccountSummary>`、`current_account_id: Option<String>`
- `AccountSummary`：`id`、`email`、`name`、`created_at`、`last_used`（索引中严禁存储任何 Token 或敏感备注字段）

### 2.2 账号异常与禁用状态机
1. **待授权（`pending_oauth = true`）**：仅录入资料未授权，不可切号、不参与自动切号；完成 OAuth 后自动就地转正为正常账号。
2. **凭据失效（`invalid_grant`）**：Token 刷新遇到 `invalid_grant` 后退避 500ms 二次确认，仍失败则置 `disabled = true` 并写入原因；重新导入/授权或刷新成功后自动解除。
3. **需网页验证（`verification_required`）**：配额查询或唤醒验证返回 `VALIDATION_REQUIRED` 时标记禁用，并提取带 `authuser`/`login_hint`/`Email` 参数的 `validation_url`；配额刷新成功或唤醒验证通过后自动解除。
4. **订阅受限（`subscription_required`）**：配额返回 `SUBSCRIPTION_REQUIRED` 时标记禁用；若加载或刷新存在有效模型配额则自动清理假性禁用。
5. **违反条款封禁（`tos_violation`）**：由唤醒验证识别并记录 `appeal_url` 与 `trajectory_id`；**普通配额刷新不得自动解除**，仅当唤醒或唤醒验证成功时解除。

### 2.3 本地存储架构与安全加密需求
- **数据目录解析与旧目录兼容**：
  - 优先级：环境变量覆盖（`COCKPIT_TOOLS_DATA_DIR` 等） > 用户自定义目录配置（`~/.cockpit_tools-data-root.json`，修改后重启生效） > 默认目录 `~/.cockpit_tools`（兼容历史目录 `~/.antigravity_cockpit`）。
  - 旧目录兼容策略：若旧目录已存在且新目录未指向同一位置，本进程保持旧路径不变，并在后台创建新目录指向旧目录的 Unix 符号链接或 Windows 目录联接（Junction），绝不静默搬迁或合并冲突目录。
- **核心存储布局**：
  - `antigravity_accounts.sqlite`：活跃账号 SQLite 索引（Unix `0o600`，配合 `antigravity_account_index.lock` 跨进程排他锁，支持从历史 `accounts.json`/`.bak` 后台分批流式迁移，单批上限 32 条 / 2MB / 25ms；列表读接口内置 800ms 版本化缓存）。
  - `accounts/<account_id>.json`（及 `.bak` / `.lock`）：单账号详情加密文件。
  - `current_account.json`：明文记录当前活跃账号邮箱与更新时间，供 IDE 扩展启动读取。
  - `secure-account-storage.key`（`0o600`）：32 字节 Base64 随机主密钥，通过排他锁防并发初始化、拒绝软链接；只读恢复路径严禁隐式新建密钥。
- **加密与轮换**：
  - 采用 **AES-256-GCM**（每次 12 字节随机 Nonce）封装整文件 JSON 信封（`SecureAccountEnvelope`）。
  - 兼容读取明文、旧版仅 Token 加密、新版整文件加密三代格式；遇到旧格式或加密满 **30 天**，通过后台去重队列结合 **SHA-256 CAS 原子校验**异步重加密轮换，绝不覆盖并发新写入。
- **原子写入与损坏自愈**：
  - 普通配置采用 `.bak` 备份 → `.tmp` 写入 → `rename` 原子替换；敏感凭据文件使用 `create_new` + `0o600` + `fsync`。
  - 单账号损坏时自动验证 `.bak` 解密与 ID 一致性后基于原损坏文件 SHA-256 做 CAS 恢复；配置 JSON 损坏时自动隔离为 `.invalid-json.<ts>-<uuid>`（保留最近 5 份）。
  - 索引缺失或损坏时自动扫描 `accounts/*.json` 重建索引；若索引非空但全部详情无法读取则直接报错，保护前端不被误清空。

---

## 3. 账号录入、认证、元数据与全生命周期管理

### 3.1 Google OAuth 2.0 授权录入
- **授权参数**：使用 `antigravity_enterprise` 客户端，请求 7 项 Scopes（`openid`、`cloud-platform`、`userinfo.email`、`userinfo.profile`、`cclog`、`experimentsandconfigs`、`https://www.googleapis.com/auth/aicode`），固定 `access_type=offline`、`prompt=consent`、`include_granted_scopes=true` 及 UUID v4 `state`。
- **双栈本地回调服务**：同时监听 `[::1]:0` 与 `127.0.0.1:<port>`（双栈均成功则回调使用 `http://localhost:<port>/oauth-callback`，单栈则使用实际 IP），严格校验路径 `/oauth-callback` 与 `state`，整体等待超时 **10 分钟**。
- **多样化授权方式**：
  1. **一键拉起浏览器**：支持系统默认浏览器、已安装的 8 款主流浏览器（Chrome/Edge/Safari/Firefox/Brave/Chromium/Vivaldi/Opera）或校验通过的自定义绝对路径可执行文件。
  2. **复制授权链接**：预生成授权 URL 供用户在外部或隔离浏览器打开。
  3. **手动提交回调 URL**：支持粘贴完整回调 URL、相对路径或纯 query 参数（`code=...&state=...`）完成授权。
  4. **预创建待授权卡片**：支持在 OAuth 前先创建 `pending_oauth = true` 占位账号并预填备注/2FA/密码/取件链接，后续该邮箱完成 OAuth 自动就地关联转正。
  5. **随时取消**：支持中断监听并清理 pending 状态。
- **Token 续期与降级容错**：
  - 过期前 **15 分钟（900s）**自动触发刷新。
  - 若提前续期遇到网络瞬断或 `408`/`429`/`5xx` 瞬时错误（且非 `invalid_grant` 等永久错误），只要现有 `access_token` 剩余有效期 `> 30s`，允许降级复用旧 Token。

### 3.2 多源账号导入与去重策略
| 导入通道 | 功能与格式要求 |
| :--- | :--- |
| **Refresh Token 直接添加** | 输入 `refresh_token`，自动换取 `access_token`、拉取 Google UserInfo 并落盘 |
| **本机客户端手动导入** | 按目标客户端（IDE / Desktop）自动选择读取系统凭据库或 `state.vscdb` 中的 Protobuf `refresh_token` |
| **本机客户端后台自动发现** | 受开关 `auto_import_from_local_enabled` 控制，启动 10s 后每 30s 轮询；首次建立基线不导入，仅当本机登录身份变化时自动导入；macOS 后台轮询仅读 `state.vscdb` 不碰 Keychain 防弹窗 |
| **旧版工具迁移导入** | 扫描 `~/.antigravity_tools/` 下的历史索引与账号文件批量导入 |
| **文本 / JSON 批量导入** | 支持 3 种格式：① `----` 分隔行（3~5 列：支持邮箱、密码、辅助邮箱、2FA、`1//` Token、取件链接；Token 刷新失败自动降级保存为待授权资料卡）；② 简化对象/数组 JSON（兼容驼峰/下划线多别名）；③ 完整 `Account` JSON |
| **本地多文件批量导入** | 批量选择多个 JSON 文件，支持单对象或数组，缺邮箱时尝试从文件名推断（`_at_` → `@`），并实时推送逐条导入进度事件 |
| **VS Code 扩展同步** | 读取 IDE `SecretStorage` 中扩展 `jlcodes.antigravity-cockpit` / `jlcodes99.antigravity-cockpit` 的凭据；仅新增不覆盖已有邮箱，分两阶段（导入 → 拉取配额）上报进度 |
| **外部 Deep Link / 启动参数导入** | 支持 `cockpit-tools://` 与 `cockpittools://` 协议的 `import` / `provider-import` / `account-import`，支持直接传凭据载荷或 `import_url`、控制是否自动提交与自动切号，兼容冷启动与单实例唤起 |

**统一账号去重与覆盖优先级（`upsert_account`）**：
1. 优先匹配 `pending_oauth == true` 且同邮箱记录；
2. 其次匹配确定性 ID（`antigravity_{md5(email)}`）；
3. 其次严格身份匹配（同 `session_id` / 同 `refresh_token` / 同邮箱且同 `project_id`）；
4. 其次唯一同邮箱记录；
5. 多同邮箱冲突按 `pending_oauth` → 同 `project_id` → `(disabled ASC, last_used DESC)` 消解；
6. 未命中则新建。更新时自动继承旧的 `project_id`/`is_gcp_tos`/`id_token`/`session_id` 缺失项，并清除禁用与配额错误。

### 3.3 账号元数据管理
- **两套独立分组**：
  - **账号分组（Account Groups）**：存储于 `account_groups.sqlite`（带乐观锁 `revision` 防并发冲突），用于账号归类、总览筛选与自动切号账号池选定；账号移入回收站时自动从分组移除。
  - **模型分组（Model Groups）**：存储于与插件共享的 `group_settings.json`，用于聚合计算配额展示（详见 6.3 节）。
- **标签管理（Tags）**：单标签 `<= 20` 字符、小写去重、每账号最多 `10` 个，支持全局删除标签与按标签分组展示。
- **备注与结构化凭据（Notes）**：
  - 支持自由备注 + 2FA 密钥（支持 TOTP 实时取码及 MFA 保险库联动）+ 账号密码 + 手机号 + 辅助邮箱 + 邮件取件 URL。
  - **取件链接验证码自动提取**：支持对 `http`/`https` 取件 URL 发起受限请求（12s 超时、最多 5 跳、最大截断 512KB），清洗 HTML 后通过正则自动提取 6 位数字验证码及前后文摘要，并标记相对上次抓取是否有更新（`initial` / `changed` / `unchanged`）。
- **独立 2FA / MFA 保险库联动（`mfa_vault.sqlite`）**：
  - 独立加密保存账号 2FA 密钥与查询历史，提供实时 TOTP 验证码生成、二维码识别导入（`jsQR`）、二维码分页批量导出迁移、搜索/排序/编辑、恢复检查点（Checkpoint 创建、校验与一键还原），并与 Antigravity 账号备注及 OAuth 授权表单内的 2FA 取码器双向联动。
- **自定义拖拽排序（Reorder）**：支持在弹窗或列表内调整账号展示顺序并持久化至 SQLite 索引（未包含在传入列表中的账号追加至末尾保持相对顺序）。

### 3.4 删除、异步批量删除与回收站
- **安全软删除（回收站）**：桌面端所有删除操作均**先移入回收站**（`<data_dir>/antigravity_account_recycle_bin/<uuid>.json`），保存完整 AES-256-GCM 密文快照。事务顺序：写入快照 → 删原 `.json` 与 `.bak` → 移除索引并置空当前账号（若适用）→ 清理代理绑定与账号分组成员；索引提交失败自动回滚恢复原文件。
- **异步批量删除任务**：大批量删除采用可持久化后台任务（`<data_dir>/antigravity_batch_delete_jobs/`），每条完成后原子落盘进度，支持前端轮询（250ms）、**暂停、恢复、仅重试失败项、清除任务**；应用异常崩溃重启后自动置为 `paused` 可断点续删。
- **回收站操作**：支持搜索与按套餐筛选、一键还原（拦截同邮箱活跃冲突，并基于 `storage_generation` 防中断重复恢复覆盖）、导出为 JSON（禁止导出到数据目录内部，支持“导出并清空”防呆）、单条/批量彻底删除。

### 3.5 数据导出、全量迁移与云端同步
- **单选 / 批量账号导出**：导出精简 JSON 数组；前端默认关闭「包含敏感备注」开关（剥离 2FA、密码、手机号、取件链接），且 `egress_proxy_url` 永远不导出。
- **全量数据迁移（Data Transfer）**：
  - 支持打包/还原全量 `accounts` + `config`（含用户配置、模型分组、账号分组、实例配置、唤醒任务、2FA 记录与 UI 偏好；导出自动剔除 WebDAV 密码、本机备份目录与运行时 PID）。
  - **跨设备账号引用重绑定**：导出配置时将分组、自动切号范围、实例绑定、唤醒任务中的账号 ID 转为 `{ platform: "antigravity", email }` 语义引用；导入到新设备时按邮箱重映射到本机 ID，避免跨设备引用失效。
- **独立备份目录与带进度迁移**：支持自定义备份根目录，迁移前预览文件数与体积，迁移过程推送 7 阶段进度事件（`scanning` → `copying` → `verifying` → `switching` → `cleaning` → `completed`/`cancelled`），禁止目录互相嵌套、忽略符号链接并支持取消。
- **定时本地自动备份**：默认开启，覆盖账号+配置，每 **24 小时**自动执行一次（启动 5 分钟首检 + 每小时巡检），默认保留 **15 天**（`1..=365` 天）。双格式落盘：主 `.json` + 伴生 `.zip`（含 `backup.json`、`manifest.json` 及 `accounts/<platform>.json`），恢复时主文件损坏自动回退读 ZIP。
- **WebDAV 云同步**：
  - 支持标准 WebDAV（如坚果云），配置服务器地址、远端目录、账号密码、远端保留天数（默认 15 天）与**域名白名单**（防 SSRF / 误配置）；受全局外连总开关管控，严格校验远端目录防路径穿越与备份文件名白名单。
  - 本地定时备份完成后自动上传 `.zip` 归档包并清理远端过期备份；支持远端列表查看、一键拉取解压恢复与删除。

---

## 4. 多客户端切号、启动初始化与桌面端增强注入

### 4.1 客户端路径探测与版本识别
- **三端路径配置**：支持用户手动指定或自动扫描 `antigravity_legacy_app_path`（Desktop App）、`antigravity_app_path`（IDE）、`antigravity_cli_path`（`agy` CLI）。
- **防误判版本探测**：
  - Desktop App **优先解析 Electron `app.asar` 内的 `package.json`**（零依赖解析 Chromium Pickle 头，校验 `productName`/`name == "Antigravity"`），避免 2.x 覆盖安装 1.x 时残留旧 `product.json` 导致版本误判；依次回退 `product.json`、macOS `Info.plist`、Windows `.exe` VersionInfo / 注册表。
  - IDE 读取 `product.json` 的 `ideVersion` 判断是否 `>= 2.6`。
  - `agy` CLI 在独立隔离临时目录执行 `agy --version`（4s 超时、防自动更新、文件指纹缓存 + 单飞互斥）校验 `>= 1.5.22`。

### 4.2 多模式切号核心链路
所有切号与凭据写入操作共享全局单飞信号量 `ANTIGRAVITY_SWITCH_GATE (1)`（并发冲突立即返回 `ANTIGRAVITY_SWITCH_BUSY`），遵循**“先准备账号（60s 超时刷新 Token 并识别 GCP ToS/Project） → 写客户端真实凭据 → 提交本地当前账号与默认实例绑定 → 启动/重启客户端”**的严格提交顺序。

#### 1. 新版共享凭据写入（Desktop `>= 2.0` / IDE `>= 2.6` / `agy` CLI）
- **统一 JSON Payload**：`{ token: { access_token, token_type: "Bearer", refresh_token, expiry }, auth_method: "consumer", id_token? }`。
- **三平台系统凭据写入**：
  - **macOS**：Base64 封装 `go-keyring-base64:...` 写入 Keychain（`service=gemini, account=antigravity`），刻意不重置 ACL 避免反复弹出系统授权框。
  - **Windows**：调用 Win32 `CredWriteW`（`target="gemini:antigravity"`），预检 2560B 容量上限（超限返回 `ANTIGRAVITY_WINDOWS_CREDENTIAL_TOO_LARGE`）。
  - **Linux**：通过 `secret-tool store` 经 stdin 写入 `service=gemini username=antigravity`。
- **回退文件强制原子同步**：必须同步原子写入 `~/.gemini/jetski-standalone-oauth-token`，此步失败则整次切号报错（防止系统凭据超时回退时复活旧账号）。
- **`agy` CLI 会话同步**：按场景策略（`Skip` / `IfInitialized` / `Always`）同步写入 `~/.gemini/antigravity-cli/antigravity-oauth-token`。
- **macOS Hub 协同停启**：切号前按 UID 与父进程树识别 `~/.gemini/bin/agy --hub` 进程，停止旧 Hub（5s 超时）→ 写凭据 → 拉起非 IDE 自管 Hub 并通过 `lsof` 确认监听就绪。
- **IDE `>= 2.6` 事务协同**：在 SQLite `IMMEDIATE` 事务内校验/按需清理 `antigravity.authSync`、写入 USS 字段并在提交前执行系统凭据同步回调。
- **Windows Standalone ACP 同步（可选勾选）**：校验账号包含 `aicode` scope 后，原子写入 `$GEMINI_HOME/antigravity-acp/{settings.json, acp_token.json}`，写失败自动回滚。

#### 2. 旧版 SQLite 数据库注入（Desktop `< 2.0` / IDE `< 2.6`）
- 在 `state.vscdb` 的 `ItemTable` 事务内写入 4 类键：
  1. `antigravityUnifiedStateSync.oauthToken`：Protobuf 编码 `OAuthTokenInfo`（`access_token`、`Bearer`、`refresh_token`、`Timestamp`、`id_token`、`is_gcp_tos`）替换 `oauthTokenInfoSentinelKey` 并清理 `authStateWithContextSentinelKey`；
  2. `antigravityUnifiedStateSync.userStatus`：同邮箱保留缓存，异邮箱重建最小 Protobuf 载荷；
  3. `antigravityUnifiedStateSync.enterprisePreferences`：有效 `project_id` 写入 `enterpriseGcpProjectId`，否则清理；
  4. `antigravityOnboarding`：写入 `"true"` 跳过首次引导。

#### 3. IDE `< 2.6` 扩展无感切号（DualNoRestart）
- 当开启 `antigravity_launch_on_switch` 与 `antigravity_dual_switch_no_restart_enabled` 时：先本地注入 SQLite → 确保 IDE 运行并等待扩展 WebSocket 就绪 → 下发 `event.plugin_switch_account`（12s 超时）由插件热切换，无需重启 IDE。
- **代理安全拦截**：若源账号或目标账号任一方存在托管代理绑定，严禁不重启热切，返回 `ANTIGRAVITY_PROXY_RESTART_REQUIRED`。

#### 4. 失败恢复与切号历史审计
- 若切号时已关闭旧客户端但凭据写入失败，按关闭前捕获的原始参数尽力拉起已关闭客户端；若凭据切换成功但重启失败，前端进入 `launchOnly` 断点重试模式（调用 `antigravity_launch_current` 而不重复切号）。
- 持久化最近 **200 条**切号历史（`antigravity_switch_history`），记录时间戳、目标邮箱、触发方式（手动/自动）、触发来源、本地落盘与无感切换两阶段结果及耗时、错误阶段/错误码，以及自动切号命中原因（规则、阈值、命中分组、积分与候选数）。

### 4.3 跨平台进程控制、CLI 安装与 IDE 初始化
- **精准进程控制**：
  - 按当前用户 UID、可执行文件路径与 `--user-data-dir` 精准定位目标主进程（macOS 二次读取真实 `argv` 防空格截断，排除 helper 与 crashpad 进程），绝不误杀其他实例。
  - **优雅停止 vs 重启强杀**：停止实例先尝试优雅退出等待 2s（macOS `Cmd+Q`、Windows 无 `/F` `taskkill`、Linux `SIGTERM`）；切号重启直接强杀等待 20s（残留二次重试 6s）。
  - **Windows UAC 提权关闭**：普通关闭遇权限不足时弹窗引导，白名单校验进程名（最多 32 个 PID）后以 `runas` 提权执行 `taskkill /T /F`（区分 UAC 取消错误码）。
  - **调试参数安全保留**：重启前捕获并保留用户合法的回环 `--remote-debugging-port`/`address`（排除工具自动注入的临时端口，用户自定义 `extra_args` 优先）。
- **`agy` CLI 终端启动与一键安装**：
  - 记住上次工作目录，支持生成防注入的安全命令（Unix 单引号转义 / Windows UTF-16LE Base64 PowerShell `-EncodedCommand`）并直接拉起终端或复制。
  - **一键安装 `agy`**：跨进程文件锁防重 → 仅允许白名单 HTTPS Host（`antigravity-cli-auto-updater-*.run.app` / `storage.googleapis.com`，最多 5 跳）拉取清单 → 流式下载边下边算 **SHA-512**（支持进度汇报与取消）→ 防路径穿越解包 → 清除 macOS 隔离属性 → **替换前预运行探测版本 `>= 1.5.22`** → 原子替换并修复配置路径。
- **IDE `< 2.6` 首次初始化引导**：
  - 检测目标 `state.vscdb` 是否已存在 `ItemTable`；未就绪时提示初始化，自动拉起 IDE 轮询最多 25s 等待建表完成再执行注入，并实时推送初始化进度。

### 4.4 桌面端增强注入（基于本地回环 CDP）
当开启以下任一增强开关时，启动桌面端自动附加临时回环调试端口并由后台协程管理注入生命周期（工具退出时在 550ms 内下发清理脚本无痕卸载）：
1. **Composer 状态栏额度胶囊（`antigravity_desktop_quota_capsule_enabled`）**：
   - 在主对话区底部居中注入只读额度胶囊与可展开详情浮窗，直调本机 Language Server Connect-RPC（每 30s 拉配额、每 1.5s 增量拉会话轨迹）。
   - 展示当前模型对应额度池（Claude / Gemini / Carbon）的 `5h` 与 `Weekly` 剩余百分比（4 档配色）、重置倒计时、上下文占用率、生成速率与 TTFT，宽度不足时自适应折叠次要指标。
   - **反向实时额度回传**：Rust 后台轮询采集胶囊快照并核验邮箱身份，发生变化时立即落盘并触发自动切号/预警评估；在活跃同步 TTL（**90 秒**）内，后台定时全量/当前账号刷新自动跳过该账号，降低重复请求。
2. **桌面端中文化注入（`antigravity_desktop_chinese_enabled`）**：
   - 内置简体中文词典与占位符模板，支持运行期热开关；采用严格白名单（按钮、菜单、设置面板、弹窗）+ 黑名单（代码区、编辑器、聊天正文、终端、文件树、模型名）防内容污染，关闭或 DOM 移入保护区时自动无损还原原文。
3. **桌面默认布局与权限预设注入**：
   - 支持配置启动默认布局（`software_engineering` / `knowledge_work`）与权限模式（`request_review` / `default` / `auto` / `turbo`）；通过遍历 React Fiber 树定位 `settingsStore` 写入偏好，同时严格遵守企业 `policy` 禁用项限制。
4. **Windows 任务栏窗口身份识别**：
   - 仅针对未隔离的默认桌面主实例，通过 Win32 COM `SHGetPropertyStoreForWindow` 补写 `PKEY_AppUserModel_ID = "com.google.antigravity"`，使直启窗口正确合并到 Windows 任务栏固定图标（不影响隔离副实例独立分组）。

---

## 5. 应用多开与运行环境隔离

### 5.1 实例模型与统一 SQLite 注册表
- **数据结构**：
  - 默认实例（`__default__`）：`bind_account_id`、`extra_args`、`launch_mode`、`follow_local_account`（默认 `true`）、`last_pid`。
  - 命名实例（`InstanceProfile`）：`id`（UUID）、`name`、`user_data_dir`、`working_dir`、`extra_args`、`bind_account_id`、`launch_mode`（`app`/`cli`）、`created_at`、`last_launched_at`、`last_pid`；视图叠加实时探测的 `running` 与 `initialized` 状态。
- **双维度实例管理**：在同一个多开模块中通过 Tab 分别管理 **Antigravity Desktop 实例**（`instances/antigravity-legacy`）与 **Antigravity IDE 实例**（`instances/antigravity`），统一持久化在 `<data_dir>/instance_registry.sqlite`（乐观锁 + 跨进程锁 + 旧 JSON 自动迁移）。

### 5.2 Windows Desktop `>= 2.0` 真·独立登录多开隔离
针对 Windows 平台 `>= 2.0` 桌面端，提供突破全局系统凭据限制的多账号并行运行方案：
1. **能力探测**：扫描 `resources/bin/language_server.exe` 是否包含 `AGY_CLI_FORCE_FILE_TOKEN_STORAGE` 支持标记。
2. **目录与重解析点安全校验**：禁止 `extra_args` 覆写 `--user-data-dir`，禁止目录与默认目录或其他实例重叠，逐级拦截符号链接/联接点（`WINDOWS_REPARSE_POINT`）。
3. **环境与凭据隔离**：为每个副实例创建独立隔离目录 `%LOCALAPPDATA%\CockpitTools-Antigravity\<instance_uuid>\.gemini`，将绑定账号凭据仅写入该目录的 `jetski-standalone-oauth-token`（不动系统 Credential Manager），启动时注入 `USERPROFILE=<isolated_home>`、`AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`、`ANTIGRAVITY_USER_DATA_DIR=<profile>`、`--user-data-dir=<profile>`、`--disable-http-cache`。
4. **登录就绪验证**：通过 CDP 轮询 30s 调用 `GetUserStatus` 验证副实例实际登录邮箱与绑定账号一致，防止串号。
5. **主副实例账号互斥与独立自动切号**：
   - 实时扫描所有运行中主/副实例凭据反查活跃账号集合；主实例禁止切换到正在被副实例占用的账号（`ANTIGRAVITY_ACCOUNT_USED_BY_NAMED_INSTANCE`），副实例禁止启动主实例正在使用的账号（`ANTIGRAVITY_ACCOUNT_USED_BY_MAIN_INSTANCE`）。
   - 后台定时刷新同步刷新所有运行中副实例的绑定账号配额，并支持副实例独立触发自动切号（自动排除主实例及其他运行中副实例占用账号）。

### 5.3 实例生命周期与孤立目录安全清理
- **创建实例**：支持 3 种初始化模式 —— `copy`（克隆默认或指定实例）、`empty`（空目录）、`existing_dir`（接入已有外部目录）；名称与路径大小写不敏感去重并登记目录所有权。
- **运行控制**：启动（先闭旧 PID 保留合法调试参数、注入凭据与代理）、停止、聚焦窗口（跨平台置前）、批量关闭全部实例、编辑参数/绑定账号。
- **删除保护**：禁止删除默认实例及运行中的 Windows 副实例；仅对通过所有权、路径直属、无软链与非挂载点严格校验的受管目录移入系统回收站（外部接入目录仅解除登记不删磁盘文件）。
- **孤立实例目录存储清理（Fail-Closed）**：
  - 汇总全部默认目录、SQLite/备份登记目录以及全系统运行进程的命令行/工作目录/环境变量引用（遇到损坏隔离文件或无法读取相关进程信息直接 fail-closed 报错中止）。
  - 扫描展示未登记的孤立目录体积（按大小降序）；删除前二次快照校验 → 落盘 `.cleanup-<uuid>.cleanup.json` 恢复日志 → 原子重命名隔离 → 释放注册表锁后迭代安全删除（单次 30s / 25 万条目上限，支持断点续删）并汇报释放空间。

---

## 6. 配额监控、自动刷新与智能自动切号

### 6.1 三通道配额采集与回退策略
1. **首选通道：`agy` CLI 隔离采集**：
   - 全局并发上限 **3**，每次创建独立临时 `HOME` 并清除 `GEMINI_API_KEY`/`GOOGLE_API_KEY` 等环境变量干扰，为每个账号持久化稳定 `installation_id`；路由遵循账号代理设置。
   - 执行 `agy usage --json`（30s 超时）解析模型与窗口配额，从 `cli.log` 强校验真实执行邮箱防串号，并回写 CLI 续签的 Token（校验 `storage_generation` 防覆盖）；补充调用 `agy -p /credits` 获取 AI Credits，订阅等级缺失时轻调 `v1internal:loadCodeAssist` 补齐。
2. **回退通道：Cloud Code HTTP API**：
   - 当 `agy` 不可用或失败时自动回退并保留诊断信息。
   - 按规则路由端点（GCP ToS 且有有效 `project_id` → `cloudcode-pa.googleapis.com`；默认 → `daily-cloudcode-pa.googleapis.com`）。
   - 依次调用 `v1internal:loadCodeAssist`（无项目时自动轮询 `onboardUser`）、`v1internal:fetchAvailableModels`（最多重试 3 次）与 `v1internal:retrieveUserQuotaSummary`。
3. **实时通道：Composer CDP 胶囊回传**（详见 4.4 节，90s 活跃期内自动豁免后台重复拉取）。
4. **缓存与降级保留**：
   - API 缓存 TTL **60 秒**；若 `retrieveUserQuotaSummary` 失败但账号未封禁且项目/套餐兼容，保留上次成功摘要并标记 `quota_summary_stale = true` 提示用户。

### 6.2 本地过期重置推演与周限额门控
- 在读取展示与自动切号评估时实时执行 `effective_now()` 本地推演（不污染磁盘快照）：
  - 若某窗口或模型的 `reset_time <= now`，自动恢复为 `100%`；
  - **周限额门控**：若同模型族的 `Weekly` 窗口仍处于未过期的耗尽状态（`0%`），即使 `5h` 窗口或子模型重置时间已过，也强制保持 `0%` 并在前端显示周限额阻断提示；当 `Weekly` 窗口过期恢复时同步解除 `5h` 阻断。

### 6.3 自定义模型分组（Model Groups）
- 持久化于 `~/.cockpit_tools/group_settings.json`（与插件共享），内置默认 4 组顺序：`Gemini 4 Carbon`、`Claude 4.5`（含 Claude 4.5/4.6/5.5 及 `gpt-oss-120b-medium`）、`Gemini Pro`、`Gemini Flash`（含 Gemini 3/3.8 Flash 与 Gemini 4 Hydrogen）。
- 自动过滤废弃黑名单模型（如 Gemini 2.5 等）及已退役分组（`g3_image`、`g4_argon`），未归类模型归入只读「其他模型」组；支持自定义组名与排序，桌面摘要截取前 **3** 组并联动更新托盘菜单。

### 6.4 刷新策略与跨平台隐身保活
- **触发与并发**：手动单刷（跳缓存）、手动全量批刷（最大并发 **5**，跳缓存）、自动全量刷新（最大并发 **1** 防限流，自动跳过禁用/403 非 `agy`/胶囊实时同步中账号）、仅刷新当前账号。
- **原生后台双计时器**：每 10s 巡检配置，同时驱动：① 全局定时全量刷新（`auto_refresh_minutes`）；② 当前账号高频刷新（默认 1 分钟，支持 1–999 分钟及按账号邮箱独立覆写或设 `-1` 关闭）。
- **零闪窗后台执行**：
  - Windows 通过自举 `--antigravity-background-worker` 创建进程私有隐藏 Win32 Desktop + `CREATE_NO_WINDOW` + `JobObject (KILL_ON_JOB_CLOSE)`，保证 `agy` 及其子进程全程无黑框闪屏且宿主退出/超时自动整树清理。
  - 提供唤醒后与 OAuth 后的两个单飞去重补刷队列（单账号 90s 超时）。

### 6.5 智能自动切号（Auto Switch）与低配额预警
- **触发条件**（陈旧快照 `quota_data_stale == true` 时绝不触发）：
  1. **硬故障**：当前账号被禁用或 `is_forbidden == true`；
  2. **监控范围**：全部官方摘要分组（`any_group`）或用户勾选的指定分组（`selected_groups`）；
  3. **模型族独立开关与三级优先级阈值**：支持分别为 **Claude 族**与 **Antigravity（Gemini/Carbon）族**独立启停与设置阈值（关闭某族后从触发、准入、排序全链路剔除）；阈值优先级为：**族级独立阈值 > 5h / Weekly 分窗口双阈值 > 全局统一阈值（默认 5%）**；
  4. **AI Credits 阈值**：可选开启积分监控（默认 `<= 5` 触发）；两个模型族均关闭时仍支持纯 Credits 监控模式。
- **候选范围与防乒乓准入**：
  - 支持「全部账号」或「指定账号/按标签/按账号分组筛选范围」（当前账号本身须在范围内才触发）。
  - 剔除禁用、待授权、受限、陈旧、无配额及 Windows 副实例占用账号。
  - **防乒乓边界**：候选账号的每个监控分组/窗口必须**严格大于**对应有效阈值（`percentage > 0 && percentage > effective_threshold`），且 Credits（若启用）严格大于阈值。
- **选号排序策略**：`监控范围平均配额降序 → 可用 AI Credits 降序 → last_used 升序（最久未用优先）`。
- **并发防抖与系统通知**：
  - 全局 `AUTO_SWITCH_IN_PROGRESS` 单飞防抖 + `ANTIGRAVITY_SWITCH_GATE` 互斥。
  - 切号后广播事件并发送系统原生通知，按 `(from_id, to_id)` 有向对做 **10 分钟冷却**去重（需手动重启告警绕过冷却立即推送）。
  - 若未触发自动切号，则降级评估 **低配额预警（Quota Alert）**（同账号同阈值 **300 秒**冷却，推送预警通知并附推荐切入账号）。

### 6.6 配额历史趋势图表与观测审计（`PlatformQuotaHistory`）
- **自动观测采集**：每次 Antigravity 账号成功刷新配额（非 `is_forbidden`）时，后台自动将所有有效模型观测点 `(platform="antigravity", account_id, account_created_at, metric, label, observed_at, remaining, reset_at)` 写入本地 SQLite 库 `platform-quota-history-v1.sqlite`（WAL 模式，`WITHOUT ROWID` 联合主键防重）。
- **可视化趋势弹窗**：在账号总览工具栏提供独立历史图标入口，支持：
  - **三联筛选**：账号选择器（附带套餐徽章）、时间周期预设（`今天` / `本周` / `本月`）及前后翻页导航、模型/指标切换与手动刷新；
  - **SVG 折线趋势图**：按 0%–100% 纵轴绘制剩余配额变化曲线，在 `reset_at` 变更（跨重置周期）处自动断线重起并高亮关键端点；
  - **观测变更明细表**：倒序展示每次观测时间、剩余百分比、较同周期上一次观测的变动点数（`+/-`）、重置时间及相对倒计时，默认每页 50 条支持加载更多。

---

## 7. 定时唤醒（Wakeup）与批量唤醒验证

### 7.1 三大唤醒传输通道
| 通道 | 标识 | 运行机制 | 适用场景 |
| :--- | :--- | :--- | :--- |
| **Standalone ACP（默认）** | `acp` | 并发上限 3，隔离临时目录拉起 `agy acp --sandbox`，执行 JSON-RPC 2.0 握手与 `session/prompt`（90s 超时、128KB 上限、拒绝交互式 `tool_call`）并校验进程身份 | 日常定时唤醒、重置唤醒首选 |
| **Wakeup Gateway（LanguageServer）** | `client_gateway` | 本地 `127.0.0.1:0` 自签名 HTTPS 网关，按需拉起官方 `language_server` 代理 Cascade RPC 并在结束后关闭 | 批量唤醒验证默认通道（可获取结构化验证/申诉链接） |
| **Clientless 直连** | `clientless` | 直连 Cloud Code 流式接口，支持取消令牌与指数退避重试 | 无本地运行时环境降级 |

### 7.2 调度规则与防重认领
后台调度器每 **30 秒**巡检，支持 5 类触发方式（均支持多账号、多模型、自定义提示词默认 `"hi"`、最大输出 Token 上限）：
1. **固定时间**：按日（Daily）或按周几（Weekly）定时触发；
2. **固定间隔**：按小时（`>= 1h`）间隔触发，支持起止时间窗（兼容跨午夜时段与夏令时）；
3. **Crontab 表达式**：标准 5 段式解析与前端实时校验；
4. **配额重置触发（`wake_on_reset`）**：
   - **普通重置模式**：检测配额回满至 `100%` + 2 分钟安全裕度 + 可配冷却（下限 10 分钟），支持允许生效时段与兜底触发时间点；
   - **仅周重置模式（`weekly_reset_only`）**：SQLite 持久化各模型族周重置边界，仅在跨过旧边界且快照刷新后精准触发一次；
5. **应用启动触发**：支持 `0..=1440` 分钟启动延时（每次启动仅触发一次）。

- **双存储防重**：规则存 `wakeup_tasks.rules.json`（乐观锁 `rules_revision`），运行态存 SQLite `antigravity_wakeup_state.sqlite`，通过事务 `claim()` / `finish()` 严防重入或前端同步导致重复唤醒。
- **待确认模式与失败告警**：支持任务设为「确认后执行」（通知确认，超时 1–60 分钟默认 5 分钟自动记为 `skipped_timeout`）；启动期或后台执行失败存入内存告警队列，待前端挂载后统一弹窗提示。
- **唤醒后联动**：唤醒成功自动解除该账号全部禁用状态并清空 `quota_error`，将成功账号推入后台配额补刷队列；保留最近 **100 条**唤醒历史并支持清空。

### 7.3 批量唤醒验证（Wakeup Verification）
- 面向批量风控/封禁体检场景：勾选多账号以最大并发 **3** 发送探测请求，实时流式推送进度。
- 自动将结果精确归类为 6 种状态：`idle`、`success`（自动解禁）、`verification_required`（提取验证链接并自动标记禁用）、`tos_violation`（提取申诉链接与 `trajectory_id` 并自动标记禁用）、`auth_expired`（401）、`failed`。
- 持久化最新账号验证态及最近 **100 批**历史记录，支持按状态筛选、查看链接与批量删除历史批次。

---

## 8. Token 用量统计、成本分析与配额容量校准

### 8.1 本地只读多源扫描与 Protobuf 解析
- **零写入多源聚合**：以只读无锁模式扫描默认 `~/.gemini/antigravity`（支持自定义路径），自动发现并合并伴随 CLI 目录（`~/.gemini/antigravity-cli`）与 Windows 多开隔离实例目录，覆盖 5 类数据源：`conversation_summaries.db`、`annotations/*.pbtxt`、`brain/*/swarm` & `transcript.jsonl`、`.token-monitor/rpc-cache`、`conversations/<id>.db`（含 `.db-wal` 变更感知）。
- **手写 Protobuf 解码与计费不变量**：
  - 精确提取 `input_tokens`、`response_output_tokens`、`thinking_tokens`、`cache_read_tokens`、`cache_write_tokens`、TTFT、流式耗时与模型名；
  - 严格保证 `total_tokens = input + output + thinking + cache_read + cache_write` 无重复计费，彻底分离 API 精确值（`Exact`）与缺失遥测估算值（`Estimated`）；
  - 通过 128-bit `message_id` 哈希消除分叉会话（Fork）重复统计。
- **高性能缓存**：内存读写分离快照 + 单飞扫描协调器（2.5s 内合并增量同步）+ WAL 感知指纹增量缓存（分钟桶 + 字符串驻留）；单对话完整 Turn 明细与上下文审计（峰值占比、压缩节点、工具调用 Top、活跃文件、Swarm/Subagent 父子树）按需懒加载。

### 8.2 后台账号归因与时间感知定价
- **归因采样器**：每 30s 采样运行中桌面实例与活跃账号/PID，维护连续归属区间（保留 8 天，最大断档 45s；冲突或切号立即截断防串账），支撑按 `(accountId, windowKey, startAt)` 查询各账号在对应配额窗口内的真实成本。
- **时间感知模型定价**：按百万 Token（Input / Output / Cache Read / Cache Write；Thinking 计入 Output）内置 Claude 4/4.5/4.6/5.5、Gemini 2.5/3/3.1/3.8/4（含 Carbon/Neon/Hydrogen 优惠期分界时间点定价）及 GPT-OSS 120B 定价表，自动计算参考美元费用与缓存命中节省额。

### 8.3 配额容量校准与预测（Quota Calibration）
- 关联最多 **180 天**配额历史观测序列（`platform-quota-history-v1.sqlite`）与本地 Exact Token 消费，自动识别重置周期（Era 切分），经分桶去噪后累计单调降幅。
- 内置**防跨账号污染保护**：归因率不足且检测到范围外账号同步消耗时自动隐藏不可信估算。
- 反推出各订阅档位或单账号的 **Weekly / 5h 美元等价容量**，结合用户实测 Token 占比折算各主力模型（Hydrogen / Neon / Carbon）的 **100% 周期等价 Token 容量**与**当前剩余预估可用 Token**（标注高/中/低样本置信度），并在仪表盘提供每日覆盖/缺口预测。

### 8.4 Post-Compact Rehydrate（会话重水合 Hook）
- 提供零侵入一键开关（不改客户端二进制/ASAR）：探测系统 Python 3.10+，在 `~/.gemini/config/hooks/` 部署脚本并注册到 `~/.gemini/config/hooks.json` 的 `PreInvocation`（保留用户已有 Hook）。
- 常规轮次 `<2ms` 零开销跳过；检测到新压缩事件（`CHECKPOINT` / `CONTEXT_COMPACTION`）时提取用户请求时间线、最近文件（最多 10 个）与工具序列（最多 16 步），自动脱敏常见 API Key/Token 后注入上下文恢复记忆（42KB 上限、6.5s 软超时）。

---

## 9. 账号级代理管理与 SSH 远程服务器同步

### 9.1 四级代理体系与账号独立代理
- **优先级链（高 → 低）**：单账号独立代理绑定 > Cockpit 统一代理出口 > 平台代理（`platform_proxies["antigravity"]`）> 全局代理（匹配平台白名单）> 系统环境。
- **单账号 4 种模式**（加密存储于 `antigravity-proxy-routes.json`，上限 1024 条，IPC 视图永不回传明文密码或完整代理 URL）：
  1. **跟随默认（`follow`）**：写入墓碑记录屏蔽旧版明文 `egress_proxy_url`；
  2. **强制直连（`disabled`）**：清空代理环境变量并设 `no_proxy=*`、Electron 附加 `--no-proxy-server`；
  3. **独立代理 · 资源节点**：绑定共享代理目录中的订阅节点/策略组，支持引擎预检、测速探测，上游节点失效自动标记 `ANTIGRAVITY_PROXY_STALE`；
  4. **独立代理 · 直连上游**：支持 `http`/`https`/`socks5`/`socks5h`（必填端口，有密码必填用户名），通过本地无明文凭据的稳定环回端口终结上游鉴权，支持同 Host 复用已加密密码。
- **生效范围与严防泄漏**：
  - 覆盖配额查询、OAuth、定时唤醒与客户端启动（桌面端注入 `socks5h` + `HTTPS_PROXY=http` + `--proxy-server`；CLI 注入 `http`）；
  - **绝不静默降级直连**：代理失效直接报错；存在托管代理绑定时禁止无感热切，强制重启生效；支持与 T3 Code 代理配置原子联动及失败回滚。
- **侧栏独立「代理管理」中心（`ProxyManagementPage`）**：
  - 集中管理共用代理订阅/节点/策略组目录、代理引擎一键安装与前置校验、节点连通性测速与自动更新、Antigravity 全部账号的代理绑定总览（与账号卡片/列表入口互通）、平台级代理覆写及全局默认代理配置；
  - 账号代理选择器默认直显「订阅分组 + 节点/成员」，高级策略折叠展开；当代理目录加载缓慢或失败时，仍保障用户可随时切回「跟随平台代理」。

### 9.2 Windows → Linux SSH 远程服务器同步
- **平台边界**：宿主机端仅 Windows 可用，远端目标为 Linux x86_64 Antigravity SSH Server（Python `>= 3.8`、`~/.antigravity-hub-server`、文件凭据模式）。
- **自动发现与本地独立存储**：结合 `ssh_windows.json` 与宿主机 Antigravity 子进程树（匹配 `-D 127.0.0.1:<socks_port>` 且端口连通）发现活跃 SSH 会话；配置独立存于 `app_local_data_dir()/antigravity-ssh-sync.json`（上限 20 台，乐观锁，不参与备份/WebDAV 同步）。
- **防劫持双重校验**：
  1. **Host Key Proof**：强制 `StrictHostKeyChecking=yes` + `BatchMode=yes`，通过 `KnownHostsCommand` 回调本进程计算主机密钥指纹证明；
  2. **隧道绑定 RPC 校验**：通过原会话本地 SOCKS 隧道调用远端 `GetLocalUserInfo`，确认目标主机与当前隧道服务一致。
- **远端安全写入与切号联动**：
  - 远端脚本先校验非桌面 Keyring 环境、目录权限防符号链接/他组可写、服务完全空闲（无活跃终端与运行中轨迹），再加安装目录锁 → 接收凭据暂存 `fsync` → 调用 `Exit` RPC 停旧服务 → 原子替换凭据。
  - 仅在常规切号（非无感切号）完成后串行同步（单台 40s 超时），等待旧 SOCKS 关闭并触发重连验证，向前端返回每台主机的精确结果态（12 种：`verified`、`reconnect`、`unverified`、`manualSignIn`、`incompatible`、`busy`、`interrupted`、`unavailable`、`offline`、`identityChanged`、`cancelled`、`failed`）。

---

## 10. 外部集成与自动化接口（WebSocket / CLI / MCP / Web Report）

### 10.1 本地 WebSocket 服务与 IDE 扩展联动
- **服务与鉴权**：默认端口 `19528`（冲突在 `19528–19627` 顺序探测），将端口、PID 与 32 字节随机 `auth_token` 写入共享 `server_status`；仅放行 Loopback 及 Windows 下探测到的 WSL 网段（自动化请求严格限定 Loopback + `auth_token`）。
- **核心消息契约**：
  - **广播事件**：`event.ready`、`event.data_changed`、`event.language_changed`、`event.account_switched`、`event.switch_error`、`event.wakeup_override`（通知扩展停用自带唤醒防冲突）、`event.plugin_switch_account`（Tools 下发无感切号指令）。
  - **请求接口**：`ping`/`pong`、`request.get_accounts`、`request.get_current_account`、`request.get_accounts_with_tokens`（鉴权）、`request.switch_account`（支持 `runtime_target: "antigravity" | "antigravity_ide"` 与 `launch_on_switch`，严格返回对应错误码如 `WS_SWITCH_TARGET_INVALID`、`ANTIGRAVITY_SWITCH_BUSY`、`ANTIGRAVITY_SWITCH_STATE_SAVE_FAILED`）、`request.add_account` / `request.delete_account`（鉴权）、`request.automation`。

### 10.2 `cockpit-cli` 自动化命令与本地 stdio MCP Server
- 通过本地 WebSocket `request.automation` 协议（v1）与桌面宿主通信，对外隐藏本地文件路径与明文凭据，支持全局 `--json` 输出：
  - **CLI 命令**：`doctor`、`account platforms`、`account list antigravity|antigravity_ide`、`account quota <target> <id> [--refresh]`、`account switch <target> <id> [--launch]`、`t3code instances|providers|switch antigravity ...`、`mcp`、`skill`。
  - **MCP Server（stdio）工具**：
    - 只读：`check_connection`、`list_platforms`、`list_accounts`、`get_account_quota`、`list_t3code_instances`、`list_t3code_providers`；
    - 写入：`refresh_account_quota`、`switch_account`、`switch_t3code_provider_account`。

### 10.3 网页查询服务（Web Report）
- 默认端口 `18081`（冲突顺延 100 端口），必填 `report_token` 鉴权，提供 `GET /report?token=<token>[&format=md|yaml][&render=1]`（`Cache-Control: no-store`）。
- 访问时若距上次采集超过 **10 分钟**且开启自动刷新，按需触发全量配额刷新后输出 `Antigravity IDE` 逐账号逐模型的已用/剩余/重置周期/状态报表。

### 10.4 第三方编排工具跨生态复用联动（T3 Code & Orca）
允许将本工具统一管理的 Antigravity 账号池作为上游供应商能力无缝复用到同生态编排客户端：
- **T3 Code 联动**：支持将 Antigravity 账号绑定至 T3 Code 实例的内置 `antigravity` 供应商，提供一键安装 T3 Code Antigravity 运行时、自动继承该账号在 Cockpit 配置的托管代理出口（隔离不影响其他供应商与非代理环境变量）、支持 `Orchestrator`（`Neon`/`Carbon` 等）配额池展示、模型刷新超时/中断后一键重试，以及通过 CLI/MCP 远程切换绑定账号。
- **Orca 联动**：支持在 Orca 默认实例工作区中关联、切换、刷新和展示本工具托管的 Antigravity 账号与实时配额。

---

## 11. 前端界面、交互设计与桌面常驻入口

### 11.1 账号总览页（`AccountsPage`）
- **顶部区域**：总览 / 应用多开 / 接入手册 Tab；**已安装客户端版本徽章（`AntigravityInstalledVersionBadge`）**（两阶段 `quick` → `full` 探测当前 Desktop/IDE 版本与安装路径提示）；右上角快捷设置气泡（`QuickSettingsPopover`）与配额历史趋势入口；Token 用量速览条（可切换周期并直达用量详情页）；`agy` CLI 安装指引横幅；可隐藏的桌面常用设置条（语言、布局、权限预设、Composer 胶囊开关、一键还原）。
- **三视图模式**：
  - **卡片视图（`grid`）**：展示勾选框、隐私脱敏邮箱、`当前` 标签、套餐徽章（`PRO` / `ULTRA 5X` / `ULTRA 20X` / `FREE`）、GCP ToS 徽章、异常/待授权徽章、内嵌网页验证外链与复制按钮、备注预览、配额网格（付费四格 5h/Weekly、免费双格 Weekly，含进度条/重置时间/周限额阻断/陈旧提示）、AI Credits、可切换「刷新时间/切换时间」指示器、完整快捷操作（独立代理按钮含鉴权锁标、继续 OAuth、错误/状态详情、配额详情、标签、备注、切号启动、刷新、导出、移入回收站）。
  - **列表视图（`list`）**：5 列表格，支持 `<details>` 展开全部模型明细，操作列吸顶并自适应折叠次要动作。
  - **紧凑视图（`compact`）**：顶部模型分组图例随账号实际可用额度池动态更新并支持**拖拽排序、调色盘换色、显隐切换**；单行高密度展示核心状态与配额条。
- **筛选、排序与批量操作**：
  - 实时邮箱搜索（自动忽略首尾空格）、套餐/风控状态多选筛选（含计数）、标签多选与「按标签分组」、账号分组 Tabs、多维度排序（综合配额/创建时间/切换时间/指定分组配额或重置时间/自定义拖拽排序）与分页。
  - 批量操作栏：同一筛选条件内支持跨页勾选，**执行批量操作时严格仅作用于当前筛选命中的已选账号**；提供全选/半选、加入/移出分组、批量唤醒测试、批量移入回收站（附带可暂停/恢复/重试的任务进度条）、回收站弹窗入口、带敏感字段脱敏开关的批量导出。
- **核心业务弹窗**：统一启动/切号弹窗（三客户端切换 + 记忆 + 路径修复 + IDE 初始化状态 + CLI 目录/终端/命令复制 + 仅切号/切号并启动 + Win ACP 联动）、三 Tab 添加账号弹窗（OAuth/Token & JSON/多源导入）、账号备注弹窗（含 2FA 取码与取件链接验证码抓取）、**错误与状态详情弹窗**（按「账号 / 状态 / 错误信息」分组展示；即使 `agy` 失败后旧 API 回退成功，仍保留入口查看并复制 `agy` 路径、版本、代理来源及地区资格不符等原始错误）、切换记录审计弹窗。

### 11.2 仪表盘（`DashboardPage`）
- 启动首屏优先加载 Antigravity 数据；顶部汇总卡支持直达总览。
- **双栏主卡片**：左栏「当前账户」vs 右栏「推荐账号」，支持单卡刷新与一键拉起启动切号弹框。
- **14 天 Pro 配额覆盖预测模块（`AntigravityQuotaForecast`，默认折叠）**：
  - 调用容量校准引擎面向 Pro 账号池推演未来 **14 天**按日配额覆盖情况，展示每日状态（`covered` 已覆盖 / `gap` 存在缺口 / `unknown` 数据不足）、预期需求 Token vs 可覆盖 Token 及重置标记圆点；
  - 点击任意日期展开当日详情：展示需求/覆盖汇总、各账号周/短周期重置具体时间点、各账号 Token 贡献拆分；选中**今日**时额外按时间段（`todaySlots`）细分覆盖情况；
  - 内置自动重算机制：在时段结束、配额读数过期、跨午夜（`nextRefreshAt`）或窗口切回前台聚焦时自动刷新预测结果。

### 11.3 应用多开页（`InstancesPage`）
- 顶部双 Tab 切换 **Antigravity Desktop** 与 **Antigravity IDE** 实例管理。
- 实例绑定下拉同步总览排序并展示套餐徽章与 3 行配额预览；点击启动弹出实例启动弹框，支持切换桌面/IDE 实例或以该实例绑定账号直接拉起 `agy` CLI 终端。

### 11.4 系统托盘、macOS 菜单栏与桌面悬浮卡片
- **系统托盘**：展示当前 Antigravity 账号与最多 3 行配额摘要；支持自定义关闭行为（每次询问 / 最小化到托盘 / 直接退出；在 Windows 后台刷新或 macOS 菜单栏额度刷新开启时智能保活 WebView，否则销毁主 WebView 释放内存）。
- **macOS 菜单栏配额直显**：支持横向单行 / 紧凑双行布局、可选显示邮箱前 4 位；支持选择监控指标（自动取最低剩余百分比，或指定任意汇总窗口/单模型）。
- **桌面悬浮卡片**：支持全局主悬浮窗与多开实例专属锁定悬浮窗；支持极简/完整模式切换、多档透明度、置顶开关、账号翻页、一键跳转推荐/当前账号、直接切号与单卡刷新；主窗口切号时悬浮窗自动跟随。

### 11.5 设置中心 Antigravity 配置项清单
| 分类 | 核心配置项 |
| :--- | :--- |
| **路径与网络** | IDE 路径、Desktop 路径、`agy` CLI 路径、Antigravity 平台代理覆写、全局代理、WebSocket 开关与端口（`19528`）、Web Report 开关/端口（`18081`）/Token |
| **配额与切号** | 全量自动刷新间隔（存在重置唤醒任务时限制下限）、当前账号高频刷新间隔及单账号覆写、切号自动启动开关、IDE 无感双通道切号开关、低配额预警开关与阈值 |
| **自动切号** | 总开关、统一阈值、5h/Weekly 独立阈值开关与值、Claude 族与 Antigravity 族独立开关与阈值、AI Credits 监控开关与阈值、分组范围与候选账号范围 |
| **桌面增强 & SSH** | 桌面中文汉化、默认布局、权限预设、Composer 额度胶囊注入、常用设置条显隐、Windows 端 SSH 远端同步总开关与主机列表 |
| **唤醒与常驻** | 启动唤醒开关与延迟秒数、插件唤醒互斥自动同步、托盘图标样式、macOS 菜单栏配额直显与监控指标、悬浮卡片启动显示/置顶/极简/透明度 |
| **数据与备份** | 自定义数据目录、独立备份目录与迁移、本机客户端后台自动导入开关、定时本地备份开关/内容/保留天数、WebDAV 同步配置与域名白名单、全局外连总开关 |
| **通用与外观** | 18 种界面语言、默认终端程序、亮/暗主题与强调色/背景皮肤、UI 缩放与减弱动效、开机自启/启动最小化/默认启动页、关闭与最小化窗口行为、日志诊断上报 |

### 11.6 通用桌面基础设施（直接服务于 Antigravity 管理）
- **国际化与双向语言同步**：内置 18 种界面语言，支持启动时与 IDE 扩展双向合并同步语言偏好。
- **个性化外观与窗口记忆**：亮色/暗色/跟随系统主题、主题强调色、自定义背景皮肤、UI 缩放与减弱动效；支持开机自启动、启动后最小化、自定义默认启动页、记忆主窗口位置与尺寸、关闭/最小化窗口行为配置及单实例唤起。
- **运维诊断与自动更新**：内置使用引导手册（`ManualPage`）、实时日志查看与日志目录直达、崩溃/启动耗时诊断与可选错误上报、应用内自动检查与安装更新（含版本跳跃提示与发布说明查看）。

---

## 12. 非功能性需求与跨平台能力矩阵

### 12.1 安全性要求
1. **静态加密与最小权限**：所有单账号凭据、代理路由与 2FA 资料必须采用 AES-256-GCM 加密存储，密钥与敏感文件在 Unix 强制 `0o600` 权限，支持 30 天静默重加密轮换。
2. **凭据零泄漏**：历史 `egress_proxy_url`、代理密码、WebDAV 密码不得出现在任何 IPC 返回值、导出包或 WebSocket 广播中；`agy` 错误日志及 Rehydrate Hook 注入内容必须自动脱敏 Token/JWT/密钥。
3. **防注入与防劫持**：CLI 终端命令防 Shell/PowerShell 注入；`agy` 自动安装限定 HTTPS 白名单 + SHA-512 校验 + 防 tar 路径穿越；SSH 同步强制 `StrictHostKeyChecking=yes` + Host Key Proof + SOCKS 隧道 RPC 绑定校验；WebDAV 强制域名白名单与路径穿越拦截。
4. **隐私模式**：前端界面与告警弹窗支持邮箱脱敏展示；外部 API（CLI/MCP）禁止暴露本机绝对路径与原始凭据。

### 12.2 可靠性与性能要求
1. **并发与原子性**：跨进程文件锁 + 全局切号单飞信号量 + SQLite 事务 + 乐观锁 `revision` + SHA-256 CAS 写回 + 代际标识 `storage_generation`，杜绝多端并发写脏与覆盖。
2. **启动性能**：主窗口与骨架托盘必须秒级呈现，索引迁移、缓存清理、唤醒调度恢复、更新检查、Deep Link 注册全部后置至后台线程非阻塞执行。
3. **限流与防抖**：`agy` CLI 与唤醒 ACP 并发上限 3，手动全量刷新并发上限 5，自动全量刷新串行并发 1；Token 扫描读写分离 + 2.5s 去重合并 + WAL 增量缓存。
4. **Fail-Closed 破坏性操作保护**：孤立目录清理、回收站删除、代理防直连降级均遵循 fail-closed 原则，状态异常时宁可中止报错，绝不静默误删或泄漏流量。

### 12.3 跨平台能力差异矩阵

| 功能特性 | macOS | Windows | Linux |
| :--- | :---: | :---: | :---: |
| 账号存储加密 / OAuth / 多源导入 / 回收站 / 备份 & WebDAV / 2FA 保险库 | 全支持 | 全支持 | 全支持 |
| 配额历史趋势 / 14 天 Pro 覆盖预测 / 侧栏代理管理中心 / T3 Code & Orca 联动 | 全支持 | 全支持 | 全支持 |
| 新版共享凭据写入 | Keychain（无 ACL 弹窗）+ 回退文件 + Hub 停启 | `CredWriteW`（2560B 预检）+ 回退文件 | `secret-tool` + 回退文件 |
| 旧版 SQLite 注入 / IDE 无感切号 | 支持 | 支持 | 支持 |
| Desktop `>= 2.0` 多开独立账号登录 | 仅隔离目录（共享登录） | **真·独立登录多开 + 主副互斥 + 副实例自动切号** | 仅隔离目录（共享登录） |
| 后台 `agy` 零闪窗执行 | 原生无窗 + per-user temp dir | 隐藏 Win32 Desktop + JobObject 自举 Worker | 原生无窗 |
| 进程提权强制关闭 | 不需要 | **支持 UAC `runas` 白名单提权** | 不需要 |
| Standalone ACP 独立凭据同步 | 不支持 | **支持** | 不支持 |
| SSH 远程 Linux Server 切号同步 | 不支持 | **支持** | 不支持 |
| 窗口任务栏合并（AppUserModelID） | 原生支持 | **支持 COM 属性补写** | 原生支持 |
| 菜单栏原生配额直显 | **支持（横向/双行 + 指标选择）** | 系统托盘菜单摘要 | 系统托盘菜单摘要 |
| 桌面悬浮卡片 / Composer 胶囊 / 中文化注入 | 支持（透明圆角 NSWindow） | 支持 | 支持 |
| Token 用量扫描 / 容量校准 / Rehydrate Hook | 支持 | 支持（含多开隔离实例扫描 + 后台归因） | 支持 |
