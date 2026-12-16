# Antigravity View 全量 UI 与交互巡检报告

- **巡检时间**：2026-12-16
- **巡检对象**：`Antigravity View v0.6.0`（Tauri 2 macOS 桌面端，窗口分辨率 `1220×800`）
- **巡检手段**：`cua-driver` 实机窗口控制（Accessibility Tree 遍历 + 点击/滚动交互 + 深浅主题与侧边栏状态切换截图）结合源码静态审计

---

## 一、巡检覆盖范围

| 模块 / 状态 | 覆盖内容 | 巡检方式 |
| :--- | :--- | :--- |
| **仪表盘 (`⌘1`)** | 活跃账号 Hero 双环分组、快速切换列表、Token 趋势卡、账号星图、140 天热力阵 | 实机截图 + 源码核查 |
| **账号总览 (`⌘2`)** | 列表视图、卡片网格视图、视图切换器、`GlassSelect`（套餐/排序）、切号历史、添加账号弹窗 | 实机截图 + AX Tree + 弹窗点击 |
| **Token 用量 (`⌘3`)** | 4 项 `GlassSelect` 筛选、包含缓存开关、KPI 指标、续航预估、趋势/热力图、分页明细表滚动 | 实机截图 + 滚动 + 下拉展开 |
| **模型测速 (`⌘4`)** | 端点 `GlassSelect`、网络模式滑动分段控件、测速报告 Hero、阶段耗时、历史测速列表 | 实机截图 + 滚动 |
| **2FA 保险库 (`⌘5`)** | 加密状态条、全局 30s 倒计时环、卡片点击复制反馈与右下角玻璃 Toast | 实机截图 + 点击触发复制 |
| **全局交互与壳层** | 悬浮侧边栏收起/展开、深色/浅色模式切换、`⌘K` 命令面板、设置弹窗、托盘弹层 | 实机截图 + 源码核查 |

---

## 二、发现的问题清单与修复方案

### 1. 严重度：高（功能显示缺失 / 视觉阻塞）

| 编号 | 模块 | 问题描述 | 根因分析 | 修复方案 |
| :--- | :--- | :--- | :--- | :--- |
| **BUG-01** | **仪表盘 (`DashboardPage`)** | 中栏「Token 用量」卡片在默认「今天」口径下趋势面积图区域完全空白 | `defaultTokenReport.dailyTrend` 在 `timeRange: 'today'` 时仅 1 个数据点，`DashboardTrendChart` 生成的面积路径起止横坐标重合（零宽度），导致图形不可见 | 当 `dailyTrend.length < 2` 时，自动取 `heatmap365` 最近 14 天每日数据绘制完整 14 天趋势曲线；单点时渲染基线与发光圆点兜底 |
| **BUG-02** | **全局切换与主题 (`index.css`, `ContentTopBar`)** | 切换页面时偶现短瞬空白；切换深/浅主题时顶栏标题文字颜色滞后（黑底黑字或白底白字） | ① `.animate-page-enter` 从 `opacity: 0` + `filter: blur(5px)` 起步且持续 `380ms`；② `ContentTopBar` 标题使用 `transition-all` 连带过渡了 `color` | ① 将页面切换动画收敛为 `180ms` 轻量位移渐显（`opacity: 0.78 → 1`，移除全屏 `blur`）；② `ContentTopBar` 仅过渡尺寸/位移/透明度，严禁过渡 `color` |
| **BUG-03** | **悬浮顶栏 (`ContentTopBar`, `App.tsx`, `index.css`)** | 长页面向下滚动后，内容文字直接穿透顶栏 `⌘K` 与标题造成视觉重叠 | `.glass` 透明度（`0.66`）在强对比文字上方过透，且 `App.tsx` 滚动阈值偏大（`24px`） | 为滚动激活态新增高密度磨砂样式 `.topbar-scrolled`（深/浅色 `0.88` 透明度 + `blur(28px)` + 底部细分割线），并将触发阈值调整为 `scrollTop > 12` |

### 2. 严重度：中（浅色适配 / 交互聚焦体验 / 图标细节）

| 编号 | 模块 | 问题描述 | 根因分析 | 修复方案 |
| :--- | :--- | :--- | :--- | :--- |
| **BUG-04** | **账号星图 (`AccountOrbitMap`)** | 浅色模式下三圈同心轨道与连接线极淡几乎不可见，中心核仍使用硬编码深色底 | 轨道使用 `var(--border-strong)` 再叠加 `0.16–0.52` 透明度，浅色下有效不透明度不足 `8%`；中心圆核写死 `rgba(22,26,46,0.85)` | 轨道线改为自适应边框色并按主题提升基础对比度；中心核填充改用 `var(--bg-card-solid)` 与紫蓝发光描边 |
| **BUG-05** | **命令面板与弹窗 (`CommandPalette`, `Primitives`)** | ① `⌘K` 打开时输入框外出现浏览器原生蓝色矩形聚焦框；② 各类 Modal 打开时默认把蓝色焦点圈套在右上角 `×` 关闭按钮上 | 全局 `:focus-visible` 作用于无边框透明 `<input>`；`Modal` 自动聚焦 `focusables[0]` 命中了头部关闭按钮 | ① 无边框内嵌搜索框统一关闭自身 `outline`（由外层胶囊承载焦点态）；② 为关闭按钮标记 `data-modal-close`，弹窗打开优先聚焦内容区首个表单/主控元素 |
| **BUG-06** | **账号总览视图切换 (`AccountsPage`, `Primitives`)** | 网格/列表/紧凑三态切换按钮的无障碍树名称为空 (`AXRadioButton ""`) | `VIEW_MODE_OPTIONS` 仅传图标、`label` 为空字符串，`SegmentedControl` 未透传 `ariaLabel` / `title` | 为 `SegmentedOption` 新增 `title` / `ariaLabel` 支持，并补齐 `"卡片网格"` / `"详细列表"` / `"紧凑行"` 语义标签 |
| **BUG-07** | **Token 趋势画布 (`DailyTrendCanvas`)** | 折线节点圆圈内部透出背景与底部线段 | 新主题将 `--token-bg-canvas` 设为 `transparent`，画布用该变量填充空心点内圆导致透明穿透 | 改读实体卡片色 `--bg-card-solid` 作为节点圆心遮罩填充色 |

### 3. 严重度：低（体验细节打磨）

| 编号 | 模块 | 问题描述 | 修复方案 |
| :--- | :--- | :--- | :--- |
| **BUG-08** | **菜单栏弹层 (`TrayPopover`)** | 底部「主窗口」按钮沿用旧式平面边框，与新版 Liquid Glass 胶囊风格不完全一致 | 升级为 `.btn-bezel` 微立体玻璃按钮，列表项悬停增加柔和玻璃高亮 |
| **BUG-09** | **命令面板 (`CommandPalette`)** | 页面跳转列表仍残留旧版 `⌘1–⌘4` 快捷键且缺失「前往 仪表盘 `⌘1`」；部分关键帧动画从 `opacity: 0` 起步导致 WKWebView 后台节流时短瞬隐身 | 改为直接读取 `NAV_ITEMS` 保证 `⌘1–⌘5` 全局一致；全部入场动画改为从 `opacity: 0.92` 起步、移除模糊滤镜关键帧 |

---

## 三、修复状态与验证记录

| 编号 | 修复状态 | 涉及文件 | 验证方式 |
| :--- | :---: | :--- | :--- |
| **BUG-01** | ✅ 已修复 | `src/features/dashboard/DashboardPage.tsx` | `pnpm build` + `cua-driver` 实机复验（14 天趋势面积图正常显示） |
| **BUG-02** | ✅ 已修复 | `src/styles/index.css`, `src/components/layout/ContentTopBar.tsx` | `pnpm build` + `cua-driver` 实机复验（切页与主题文字切换） |
| **BUG-03** | ✅ 已修复 | `src/styles/index.css`, `src/components/layout/ContentTopBar.tsx`, `src/App.tsx` | `pnpm build` + `cua-driver` 实机复验（长页面滚动顶栏磨砂不透字） |
| **BUG-04** | ✅ 已修复 | `src/features/dashboard/AccountOrbitMap.tsx` | `pnpm build`（源码适配 `var(--bg-card-solid)` 与高对比轨道线） |
| **BUG-05** | ✅ 已修复 | `src/components/layout/CommandPalette.tsx`, `src/components/ui/Primitives.tsx`, `src/features/accounts/AccountsPage.tsx`, `src/features/mfa-vault/MfaVaultPage.tsx`, `src/features/token-usage/TokenUsagePage.tsx` | `pnpm build`（无边框搜索框移除原生焦点框，Modal 跳过关闭按钮聚焦） |
| **BUG-06** | ✅ 已修复 | `src/components/ui/Primitives.tsx`, `src/features/accounts/AccountsPage.tsx` | `pnpm build`（视图切换补齐 `ariaLabel` 与 `title`） |
| **BUG-07** | ✅ 已修复 | `src/features/token-usage/DailyTrendCanvas.tsx` | `pnpm build`（空心圆点改读 `--bg-card-solid`） |
| **BUG-08** | ✅ 已修复 | `src/features/tray-popover/TrayPopover.tsx` | `pnpm build`（弹层底部按钮升级为 `.btn-bezel`） |
| **BUG-09** | ✅ 已修复 | `src/components/layout/CommandPalette.tsx`, `src/styles/index.css` | `pnpm build` + 重新打包启动 `Antigravity View.app`（`⌘1–⌘5` 统一自 `NAV_ITEMS`，入场动画从 `opacity: 0.92` 起步） |

- **最终构建校验**：`tsc --noEmit && vite build` 通过（0 errors，built in 1.39s / 1.51s），并已完成 macOS `.app` 重新打包与重启（PID `67597`）。
