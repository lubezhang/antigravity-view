import AntigravityCore
import AntigravityServices
import AppKit
import Foundation
import Observation
import ServiceManagement

public enum SidebarSection: String, CaseIterable, Identifiable, Sendable {
    case accounts
    case tokenUsage
    case speedTest
    case mfaVault

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .accounts: return "账号总览"
        case .tokenUsage: return "Token 用量"
        case .speedTest: return "模型测速"
        case .mfaVault: return "2FA 保险库"
        }
    }

    public var icon: String {
        switch self {
        case .accounts: return "person.2.fill"
        case .tokenUsage: return "chart.bar.xaxis"
        case .speedTest: return "gauge.with.dots.needle.67percent"
        case .mfaVault: return "key.fill"
        }
    }

    public var tint: SidebarTint {
        switch self {
        case .accounts: return .blue
        case .tokenUsage: return .purple
        case .speedTest: return .teal
        case .mfaVault: return .pink
        }
    }

    /// 侧边栏分组(顺序即显示顺序)。
    public static let groups: [(title: String, items: [SidebarSection])] = [
        ("概览", [.accounts, .tokenUsage]),
        ("工具", [.speedTest, .mfaVault])
    ]

    /// ⌘1 … ⌘9 / ⌘0 对应的页面。
    public var shortcutDigit: String? {
        guard let idx = SidebarSection.allCases.firstIndex(of: self) else { return nil }
        return idx < 9 ? String(idx + 1) : (idx == 9 ? "0" : nil)
    }
}

public enum SidebarTint: Sendable {
    case blue, indigo, purple, teal, orange, green, cyan, pink, gray, brown
}

@MainActor
@Observable
public final class AppState {
    // Core stores & services
    public let paths: DataPaths
    public let configStore: ConfigStore
    public let accountStore: AccountStore
    public let recycleBinStore: RecycleBinStore
    public let batchDeleteRunner: BatchDeleteJobRunner
    public let accountGroupStore: AccountGroupStore
    public let groupSettingsStore: GroupSettingsStore
    public let instanceStore: InstanceRegistryStore
    public let mfaStore: MfaVaultStore
    public let quotaHistoryStore: QuotaHistoryStore
    public let wakeupStore: WakeupAndHistoryStore

    public let oauthService: GoogleOAuthService
    public let oauthServer: OAuthCallbackServer
    public let importService: AccountImportService
    public let mailOtpService: MailPickupOtpService
    public let localAutoImportWatcher: LocalAutoImportWatcher
    public let backupService: BackupAndWebDavService

    public let switchCoordinator: AccountSwitchCoordinator
    public let agyInstaller: AgyCliInstaller

    public let cloudCodeClient: CloudCodeHttpClient
    public let agyQuotaFetcher: AgyCliQuotaFetcher
    public let quotaScheduler: QuotaRefreshScheduler

    public let tokenScanner: TokenUsageScanner
    public let attributionSampler: AccountAttributionSampler

    public let proxyService: ProxyManagementService
    public let cdpManager: DesktopCdpManager

    public let t3CodeIntegrator: T3CodeIntegrator
    public let orcaIntegrator: OrcaIntegrator
    public let wsServer: LocalWebSocketServer
    public let webReportServer: WebReportHttpServer
    public let speedTestService: GeminiSpeedTestService
    public let speedTestHistoryStore: SpeedTestHistoryStore

    // Reactive UI State
    public var selectedSection: SidebarSection = .accounts
    public var config: AppConfig
    public var accounts: [Account] = []
    public var currentAccountId: String?
    public var accountGroups: [AccountGroup] = []
    public var modelGroupSettings: ModelGroupSettings
    public var desktopClientInfo: InstalledClientInfo?
    public var ideClientInfo: InstalledClientInfo?
    public var cliClientInfo: InstalledClientInfo?
    public var tokenSnapshot: TokenUsageSnapshot = TokenUsageSnapshot()
    var precomputedTokenReport: TokenUsageReport = .empty
    var precomputedTokenReportScannedAtMs: Int64 = 0
    public var calibrationResult: QuotaCalibrationResult?
    public var forecastResult: ProQuotaForecastResult?
    public var runwayWindowSelection: RunwayBurnRateWindow = .auto
    public var paidRunwayEstimate: PaidAccountRunwayEstimate = .empty()
    private var isRefreshingTokenUsage = false
    private var liveTokenScanTask: Task<Void, Never>?
    public var mfaEntries: [MfaVaultEntry] = []
    public var switchHistory: [SwitchHistoryEntry] = []
    public var rehydrateStatus: RehydrateHookStatus = RehydrateHookService.status()
    public var activeWsPort: Int?
    public var activeReportPort: Int?
    public var toastMessage: String?
    public var isRefreshingAll = false
    public var refreshingAccountIds: Set<String> = []
    public var recentlyRefreshedAccountIds: Set<String> = []
    public var pendingDeepLink: ExternalImportDeepLink?
    public var showCommandPalette = false
    public var showSettings = false
    public var addAccountRequested = false
    public var extractRefreshTokensRequested = false
    public var switchingAccountId: String?
    public var pendingSwitchConfirmationAccount: Account?

    // Gemini Model Speed Test State
    public var speedTestConfig: GeminiSpeedTestConfig = GeminiSpeedTestConfig()
    public var speedTestHistory: [GeminiSpeedTestReport] = []
    public var currentSpeedTestReport: GeminiSpeedTestReport?
    public var speedTestProgress: SpeedTestProgressSnapshot?
    public var isRunningSpeedTest = false
    public var detectedSystemProxy: String?
    public var idleKeepAliveResult: IdleKeepAliveResult?
    public var isRunningIdleKeepAlive = false
    public var idleKeepAliveElapsed: Int = 0
    public var idleKeepAliveTotal: Int = 65
    public var idleKeepAliveStatusText: String = ""
    private var speedTestTask: Task<Void, Never>?
    private var idleKeepAliveTask: Task<Void, Never>?

    public var onMenuBarNeedsRefresh: (() -> Void)?

    public init(paths: DataPaths = DataPaths.resolve()) throws {
        self.paths = paths
        try paths.ensureDirectoriesExist()
        self.configStore = ConfigStore(paths: paths)
        self.accountStore = try AccountStore(paths: paths)
        self.recycleBinStore = RecycleBinStore(paths: paths, crypto: accountStore.crypto, accountStore: accountStore)
        self.accountGroupStore = try AccountGroupStore(paths: paths)
        self.groupSettingsStore = GroupSettingsStore(paths: paths)
        self.instanceStore = try InstanceRegistryStore(paths: paths)
        self.mfaStore = try MfaVaultStore(paths: paths, crypto: accountStore.crypto)
        self.quotaHistoryStore = try QuotaHistoryStore(paths: paths)
        self.wakeupStore = try WakeupAndHistoryStore(paths: paths)

        self.oauthService = GoogleOAuthService()
        self.oauthServer = OAuthCallbackServer()
        self.importService = AccountImportService(
            accountStore: accountStore,
            groupStore: accountGroupStore,
            groupSettingsStore: groupSettingsStore,
            mfaStore: mfaStore,
            quotaHistoryStore: quotaHistoryStore,
            oauthService: oauthService
        )
        self.mailOtpService = MailPickupOtpService()
        self.backupService = BackupAndWebDavService(
            paths: paths,
            configStore: configStore,
            accountStore: accountStore,
            accountGroupStore: accountGroupStore,
            groupSettingsStore: groupSettingsStore,
            mfaStore: mfaStore,
            wakeupStore: wakeupStore
        )

        self.switchCoordinator = AccountSwitchCoordinator(
            accountStore: accountStore,
            configStore: configStore,
            instanceStore: instanceStore,
            historyStore: wakeupStore,
            oauthService: oauthService
        )
        self.agyInstaller = AgyCliInstaller(paths: paths, configStore: configStore)

        self.cloudCodeClient = CloudCodeHttpClient()
        self.agyQuotaFetcher = AgyCliQuotaFetcher(paths: paths, configStore: configStore, cloudCodeClient: cloudCodeClient)
        self.quotaScheduler = QuotaRefreshScheduler(
            accountStore: accountStore,
            configStore: configStore,
            groupSettingsStore: groupSettingsStore,
            accountGroupStore: accountGroupStore,
            quotaHistoryStore: quotaHistoryStore,
            oauthService: oauthService,
            agyFetcher: agyQuotaFetcher,
            cloudCodeClient: cloudCodeClient,
            switchCoordinator: switchCoordinator
        )

        self.tokenScanner = TokenUsageScanner(configStore: configStore, quotaHistoryStore: quotaHistoryStore, accountStore: accountStore)
        self.attributionSampler = AccountAttributionSampler(paths: paths, accountStore: accountStore)

        self.proxyService = ProxyManagementService(paths: paths, crypto: accountStore.crypto, configStore: configStore, accountStore: accountStore)
        self.cdpManager = DesktopCdpManager(configStore: configStore, quotaScheduler: quotaScheduler)

        self.t3CodeIntegrator = T3CodeIntegrator(paths: paths, crypto: accountStore.crypto, accountStore: accountStore, proxyService: proxyService)
        self.orcaIntegrator = OrcaIntegrator(paths: paths, accountStore: accountStore, proxyService: proxyService)
        self.wsServer = LocalWebSocketServer(
            paths: paths,
            configStore: configStore,
            accountStore: accountStore,
            switchCoordinator: switchCoordinator,
            quotaScheduler: quotaScheduler,
            t3CodeIntegrator: t3CodeIntegrator
        )
        self.webReportServer = WebReportHttpServer(configStore: configStore, accountStore: accountStore, quotaScheduler: quotaScheduler)
        self.speedTestService = GeminiSpeedTestService()
        self.speedTestHistoryStore = SpeedTestHistoryStore(paths: paths)

        let grpStore = self.accountGroupStore
        self.batchDeleteRunner = BatchDeleteJobRunner(paths: paths, recycleBin: recycleBinStore) { accId in
            grpStore.removeAccountFromAllGroups(accountId: accId)
        }

        self.localAutoImportWatcher = LocalAutoImportWatcher(
            configStore: configStore,
            importService: importService,
            oauthService: oauthService,
            accountStore: accountStore
        )

        let loadedCfg = configStore.load()
        self.config = loadedCfg
        self.modelGroupSettings = groupSettingsStore.load()
        if ProcessInfo.processInfo.environment["ANTIGRAVITY_VIEW_DEV_RELOAD"] == "1",
           let savedRaw = UserDefaults.standard.string(forKey: "dev.lastSelectedSection"),
           let savedSec = SidebarSection(rawValue: savedRaw) {
            self.selectedSection = savedSec
        } else if let sec = SidebarSection(rawValue: loadedCfg.defaultPage) {
            self.selectedSection = sec
        }
    }

    public func bootstrap() async {
        // Wire cross-service hooks
        let cdp = self.cdpManager
        let ws = self.wsServer
        let attr = self.attributionSampler

        await switchCoordinator.setHooks(
            proxyResolver: { _, _ in
                ([:], [], false)
            },
            cdpAllocator: { userDataDir, email in
                await cdp.allocateArgsAndAttachIfNeeded(userDataDir: userDataDir, expectedEmail: email)
            },
            seamlessDispatcher: { acc, trigType, trigSrc in
                await ws.requestSeamlessPluginSwitch(account: acc, triggerType: trigType, triggerSource: trigSrc)
            },
            onSwitched: { [weak self] acc, _ in
                Task { await attr.notifyAccountSwitched() }
                Task { await ws.broadcast(type: "event.account_switched", payload: ["account_id": acc.id, "email": acc.email]) }
                Task { @MainActor in self?.reloadAllData() }
            }
        )

        await quotaScheduler.setCallbacks(
            proxyEnvResolver: { _ in
                [:]
            },
            onChanged: { [weak self] in
                Task { @MainActor in self?.reloadAllData() }
            }
        )

        reloadAllData()

        // Deferred background startup (non-blocking UI)
        Task.detached(priority: .utility) { [weak self] in
            guard let self else { return }
            let cfg = await MainActor.run { self.config }
            let desk = ClientDetector.detectDesktop(configuredPath: cfg.antigravityLegacyAppPath)
            let ide = ClientDetector.detectIDE(configuredPath: cfg.antigravityAppPath)
            let cli = ClientDetector.detectAgyCLI(configuredPath: cfg.antigravityCliPath)
            await MainActor.run {
                self.desktopClientInfo = desk
                self.ideClientInfo = ide
                self.cliClientInfo = cli
            }
        }

        // Start daemons
        await quotaScheduler.startTimers()
        await localAutoImportWatcher.start()
        await backupService.startScheduler()
        await attributionSampler.start()

        if let p = try? await wsServer.start(), p > 0 {
            activeWsPort = p
        }
        if let rp = try? await webReportServer.start(), rp > 0 {
            activeReportPort = rp
        }

        await refreshTokenUsageAndForecast(force: false)
        startLiveTokenUsageTimer()
    }

    private func startLiveTokenUsageTimer() {
        liveTokenScanTask?.cancel()
        liveTokenScanTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 30_000_000_000)
                if Task.isCancelled { break }
                guard let self else { break }
                await self.refreshTokenUsageAndForecast(force: false)
            }
        }
    }

    public func shutdownGracefully() async {
        liveTokenScanTask?.cancel()
        speedTestTask?.cancel()
        idleKeepAliveTask?.cancel()
        await cdpManager.stopAllAndDispose()
        await quotaScheduler.stopTimers()
        await localAutoImportWatcher.stop()
        await backupService.stopScheduler()
        await attributionSampler.stop()
        await wsServer.stop()
        await webReportServer.stop()
        await proxyService.router.stopAll()
        await proxyService.stopMihomo()
    }

    public func reloadAllData() {
        config = configStore.load()
        accounts = (try? accountStore.listAccounts(bypassCache: true)) ?? []
        currentAccountId = accountStore.currentAccountId()
        accountGroups = (try? accountGroupStore.load().groups) ?? []
        modelGroupSettings = groupSettingsStore.load()
        mfaEntries = (try? mfaStore.listEntries(isHistory: false)) ?? []
        switchHistory = wakeupStore.loadSwitchHistory()
        rehydrateStatus = RehydrateHookService.status()
        speedTestHistory = speedTestHistoryStore.loadAll()
        if currentSpeedTestReport == nil {
            currentSpeedTestReport = speedTestHistory.first
        }
        detectedSystemProxy = GeminiSpeedTestService.detectSystemProxySummary()
        recomputePaidRunway()
        onMenuBarNeedsRefresh?()
    }

    public func setRunwayWindow(_ window: RunwayBurnRateWindow) {
        guard runwayWindowSelection != window else { return }
        runwayWindowSelection = window
        recomputePaidRunway()
    }

    public func recomputePaidRunway(nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) {
        paidRunwayEstimate = PaidAccountRunwayEngine.estimate(
            accounts: accounts,
            calls: tokenSnapshot.calls,
            calibration: calibrationResult,
            windowSelection: runwayWindowSelection,
            currentAccountId: currentAccountId,
            nowMs: nowMs
        )
    }

    public func refreshTokenUsageAndForecast(force: Bool) async {
        guard !isRefreshingTokenUsage else { return }
        isRefreshingTokenUsage = true
        defer { isRefreshingTokenUsage = false }

        let spans = await attributionSampler.currentSpans()
        let snap = await tokenScanner.scan(force: force, attributionSpans: spans)
        let accountsCopy = self.accounts
        let currentAccIdCopy = self.currentAccountId
        let windowSelectionCopy = self.runwayWindowSelection
        let (cal, forecast) = await tokenScanner.computeCalibrationAndForecast(
            accounts: accountsCopy,
            snapshot: snap,
            attributionSpans: spans
        )
        let (defaultReport, runway) = await Task.detached(priority: .userInitiated) {
            let report = TokenUsageAnalytics.buildReport(snapshot: snap, filter: TokenUsageFilterState())
            let est = PaidAccountRunwayEngine.estimate(
                accounts: accountsCopy,
                calls: snap.calls,
                calibration: cal,
                windowSelection: windowSelectionCopy,
                currentAccountId: currentAccIdCopy,
                nowMs: snap.scannedAtMs
            )
            return (report, est)
        }.value
        self.tokenSnapshot = snap
        self.precomputedTokenReport = defaultReport
        self.precomputedTokenReportScannedAtMs = snap.scannedAtMs
        self.calibrationResult = cal
        self.forecastResult = forecast
        self.paidRunwayEstimate = runway
    }

    public func updateConfig(_ mutate: (inout AppConfig) -> Void) {
        if let updated = try? configStore.update(mutate) {
            self.config = updated
            if updated.launchAtLogin {
                try? SMAppService.mainApp.register()
            } else {
                try? SMAppService.mainApp.unregister()
            }
            onMenuBarNeedsRefresh?()
        }
    }

    public func isRefreshingAccount(_ accountId: String) -> Bool {
        isRefreshingAll || refreshingAccountIds.contains(accountId)
    }

    public func isRecentlyRefreshedAccount(_ accountId: String) -> Bool {
        recentlyRefreshedAccountIds.contains(accountId)
    }

    /// 刷新全部账号配额(带 toast 与列表联动动画状态)。
    public func refreshAllQuotas() {
        guard !isRefreshingAll else { return }
        isRefreshingAll = true
        let activeIds = Set(accounts.filter { !$0.disabled }.map(\.id))
        let startTime = Date()
        Task {
            let res = await quotaScheduler.refreshAllAccounts(manual: true)
            let elapsed = Date().timeIntervalSince(startTime)
            if elapsed < 0.45 {
                try? await Task.sleep(nanoseconds: UInt64((0.45 - elapsed) * 1_000_000_000))
            }
            isRefreshingAll = false
            reloadAllData()
            markRecentlyRefreshed(activeIds)
            showToast("刷新完成:成功 \(res.refreshedCount),失败 \(res.failedCount)")
        }
    }

    /// 刷新单个账号配额(带真实刷新态与完成反馈)。
    public func refreshQuota(accountId: String) {
        guard !isRefreshingAccount(accountId) else { return }
        refreshingAccountIds.insert(accountId)
        let startTime = Date()
        Task {
            _ = try? await quotaScheduler.refreshSingleAccount(id: accountId, skipCache: true)
            let elapsed = Date().timeIntervalSince(startTime)
            if elapsed < 0.45 {
                try? await Task.sleep(nanoseconds: UInt64((0.45 - elapsed) * 1_000_000_000))
            }
            refreshingAccountIds.remove(accountId)
            reloadAllData()
            markRecentlyRefreshed([accountId])
        }
    }

    private func markRecentlyRefreshed(_ ids: Set<String>) {
        guard !ids.isEmpty else { return }
        recentlyRefreshedAccountIds.formUnion(ids)
        Task {
            try? await Task.sleep(nanoseconds: 1_250_000_000)
            recentlyRefreshedAccountIds.subtract(ids)
        }
    }

    /// 生成切号确认弹窗提示文案。
    public func switchConfirmationMessage(for target: Account) -> String {
        let targetEmail = displayEmail(for: target)
        let clientName = config.lastLaunchClient.displayName
        let fromPrefix: String
        if let cur = currentAccount, cur.id != target.id {
            fromPrefix = "将从当前账号（\(displayEmail(for: cur))）切换至 \(targetEmail)。"
        } else {
            fromPrefix = "将切换至账号 \(targetEmail)。"
        }
        if config.launchOnSwitch {
            return "\(fromPrefix)\n\n目标客户端：\(clientName)。切换时会自动关闭并重启 Antigravity 以加载新账号凭据，请确保当前任务已保存。"
        }
        return "\(fromPrefix)\n\n目标客户端：\(clientName)（仅写入凭据与同步插件配置，不自动重启客户端）。"
    }

    /// 请求切号：先弹框确认，确认后再执行真实切号。
    public func quickSwitch(_ account: Account) {
        guard switchingAccountId == nil else { return }
        guard !account.pendingOAuth else {
            showToast("该账号尚未完成授权")
            return
        }
        let hasVisibleMainWindow = NSApp.windows.contains { $0.isVisible && $0.canBecomeKey }
        if hasVisibleMainWindow {
            pendingSwitchConfirmationAccount = account
        } else {
            quickSwitchFromMenuBar(account)
        }
    }

    /// 从菜单栏触发切号时使用系统原生 NSAlert 弹框确认（无需依赖主窗口可见）。
    public func quickSwitchFromMenuBar(_ account: Account) {
        guard switchingAccountId == nil else { return }
        guard !account.pendingOAuth else {
            showToast("该账号尚未完成授权")
            return
        }
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.alertStyle = .informational
        alert.messageText = "确认切换账号？"
        alert.informativeText = switchConfirmationMessage(for: account)
        alert.addButton(withTitle: "确认切换")
        alert.addButton(withTitle: "取消")
        if alert.runModal() == .alertFirstButtonReturn {
            performQuickSwitch(account)
        }
    }

    /// 用户确认弹窗后实际执行一键切号。
    public func performQuickSwitch(_ account: Account) {
        guard switchingAccountId == nil else { return }
        guard !account.pendingOAuth else {
            showToast("该账号尚未完成授权")
            return
        }
        pendingSwitchConfirmationAccount = nil
        switchingAccountId = account.id
        let client = config.lastLaunchClient
        let launch = config.launchOnSwitch
        let cwd = config.lastCliWorkingDir.isEmpty ? NSHomeDirectory() : config.lastCliWorkingDir
        Task {
            do {
                let res = try await switchCoordinator.switchAccount(SwitchRequest(
                    accountId: account.id,
                    client: client,
                    launchAfterSwitch: launch,
                    cliWorkingDir: cwd
                ))
                switchingAccountId = nil
                reloadAllData()
                if res.launchOnlyRetryAvailable {
                    showToast("已切换,但启动失败:\(res.warnings.first ?? "请重试")")
                } else {
                    showToast("已切换至 \(displayEmail(for: res.account))")
                }
            } catch {
                switchingAccountId = nil
                showToast("切换失败:\(error.localizedDescription)")
            }
        }
    }

    public func switchToRecommended() {
        if let acc = recommendedAccount { quickSwitch(acc) } else { showToast("暂无可推荐的账号") }
    }

    // MARK: - Gemini Model Service Speed Test

    public func refreshDetectedSystemProxy() {
        detectedSystemProxy = GeminiSpeedTestService.detectSystemProxySummary()
    }

    public func startSpeedTest() {
        guard !isRunningSpeedTest else { return }
        refreshDetectedSystemProxy()
        isRunningSpeedTest = true
        speedTestProgress = SpeedTestProgressSnapshot(
            stage: .environmentGate,
            roundIndex: 1,
            totalRounds: speedTestConfig.stabilityDoubleRound ? 2 : 1,
            fractionCompleted: 0.02,
            statusMessage: "正在初始化 Gemini 大模型测速环境…"
        )
        let cfg = speedTestConfig
        let service = speedTestService
        let store = speedTestHistoryStore
        let progressHandler: @Sendable (SpeedTestProgressSnapshot) -> Void = { [weak self] progress in
            Task { @MainActor in
                self?.speedTestProgress = progress
            }
        }
        speedTestTask = Task { [weak self] in
            do {
                let report = try await service.runFullTest(config: cfg, onProgress: progressHandler)
                let updatedHistory = (try? store.append(report)) ?? store.loadAll()
                await MainActor.run {
                    guard let self else { return }
                    self.currentSpeedTestReport = report
                    self.speedTestHistory = updatedHistory
                    self.isRunningSpeedTest = false
                    self.speedTestProgress = nil
                    self.showToast("测速完成：评级 \(report.grade.rawValue)（综合分 \(String(format: "%.2fs", report.finalScore))）")
                }
            } catch is CancellationError {
                await MainActor.run {
                    guard let self else { return }
                    self.isRunningSpeedTest = false
                    self.speedTestProgress = nil
                    self.showToast("已取消模型测速")
                }
            } catch {
                await MainActor.run {
                    guard let self else { return }
                    self.isRunningSpeedTest = false
                    self.speedTestProgress = nil
                    self.showToast("测速失败：\(error.localizedDescription)")
                }
            }
        }
    }

    public func cancelSpeedTest() {
        speedTestTask?.cancel()
        speedTestTask = nil
    }

    public func startIdleKeepAlive(idleSeconds: Int, customURL: String) {
        guard !isRunningIdleKeepAlive else { return }
        isRunningIdleKeepAlive = true
        idleKeepAliveElapsed = 0
        idleKeepAliveTotal = idleSeconds
        idleKeepAliveStatusText = "正在建立长连接…"
        let cfg = speedTestConfig
        let service = speedTestService
        let tickHandler: @Sendable (Int, Int, String) -> Void = { [weak self] elapsed, total, text in
            Task { @MainActor in
                self?.idleKeepAliveElapsed = elapsed
                self?.idleKeepAliveTotal = total
                self?.idleKeepAliveStatusText = text
            }
        }
        idleKeepAliveTask = Task { [weak self] in
            do {
                let res = try await service.runIdleKeepAliveProbe(
                    config: cfg,
                    idleDurationSeconds: idleSeconds,
                    customDelayedURL: customURL,
                    onTick: tickHandler
                )
                await MainActor.run {
                    guard let self else { return }
                    self.idleKeepAliveResult = res
                    self.isRunningIdleKeepAlive = false
                    self.idleKeepAliveStatusText = ""
                    self.showToast(res.survived ? "长思考保活探测通过（\(idleSeconds)s 未断流）" : "长思考保活异常：\(idleSeconds)s 内连接未保持复用")
                }
            } catch is CancellationError {
                await MainActor.run {
                    guard let self else { return }
                    self.isRunningIdleKeepAlive = false
                    self.idleKeepAliveStatusText = ""
                    self.showToast("已取消长思考保活探测")
                }
            } catch {
                await MainActor.run {
                    guard let self else { return }
                    self.isRunningIdleKeepAlive = false
                    self.idleKeepAliveStatusText = ""
                    self.showToast("保活探测失败：\(error.localizedDescription)")
                }
            }
        }
    }

    public func cancelIdleKeepAlive() {
        idleKeepAliveTask?.cancel()
        idleKeepAliveTask = nil
    }

    public func deleteSpeedTestReport(id: String) {
        if let updated = try? speedTestHistoryStore.delete(id: id) {
            speedTestHistory = updated
            if currentSpeedTestReport?.id == id {
                currentSpeedTestReport = updated.first
            }
        }
    }

    public func clearSpeedTestHistory() {
        try? speedTestHistoryStore.clear()
        speedTestHistory = []
        currentSpeedTestReport = nil
        showToast("已清空测速历史")
    }

    public func showToast(_ message: String) {
        toastMessage = message
        Task {
            try? await Task.sleep(nanoseconds: 3_500_000_000)
            if self.toastMessage == message {
                self.toastMessage = nil
            }
        }
    }

    public var currentAccount: Account? {
        accounts.first { $0.id == currentAccountId } ?? accounts.first
    }

    public var recommendedAccount: Account? {
        AutoSwitchEngine.pickRecommendedAccount(excluding: currentAccountId, allAccounts: accounts)
    }

    public func displayEmail(for account: Account) -> String {
        account.email
    }

    /// Copy a single account's Refresh Token (RT) to the clipboard and show feedback.
    @discardableResult
    public func copyRefreshToken(for account: Account) -> Bool {
        let rt = account.token.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rt.isEmpty else {
            showToast("该账号暂无可提取的 Refresh Token (RT)")
            return false
        }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(rt, forType: .string)
        showToast("已复制 \(account.email) 的 RT")
        return true
    }

    /// Persist a locally recovered Refresh Token back into the encrypted account store.
    @discardableResult
    public func persistRecoveredRefreshToken(accountId: String, refreshToken: String) -> Bool {
        let cleanRT = refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanRT.isEmpty, var acc = accounts.first(where: { $0.id == accountId }) else {
            return false
        }
        acc.token.refreshToken = cleanRT
        if acc.pendingOAuth {
            acc.pendingOAuth = false
        }
        guard (try? accountStore.saveAccount(acc)) != nil else {
            return false
        }
        reloadAllData()
        showToast("已将补提的 RT 写入账号库（\(acc.email)）")
        return true
    }

    public func handleIncomingDeepLink(_ urlString: String) {
        if let parsed = DeepLinkRouter.parse(urlString) {
            pendingDeepLink = parsed
            selectedSection = .accounts
            if parsed.autoSubmit, let payload = parsed.payload {
                Task {
                    let report = await importService.importFromText(payload)
                    reloadAllData()
                    showToast("Deep Link 导入完成：新增 \(report.importedCount) 个账号")
                }
            } else {
                showToast("已收到外部导入链接，请在添加账号弹窗中确认")
            }
        }
    }
}
