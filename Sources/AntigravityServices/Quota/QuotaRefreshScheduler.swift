import AntigravityCore
import Foundation
import UserNotifications

public struct QuotaRefreshBatchResult: Sendable {
    public var refreshedCount: Int = 0
    public var failedCount: Int = 0
    public var skippedCount: Int = 0
}

/// Orchestrates 3-channel quota refresh (agy CLI -> Cloud Code HTTP -> CDP 90s live sync exemption),
/// dual background timers (global + high-freq current account + per-email overrides), post-OAuth/post-wakeup
/// single-flight refresh queues, Quota History recording, Auto-Switch triggering, and Quota Alert notifications.
public actor QuotaRefreshScheduler {
    private static let cdpLiveSyncTTLSeconds: TimeInterval = 90.0
    private static let legacyApiCacheTTLSeconds: Int64 = 60
    private static let autoSwitchNotifyCooldownSeconds: TimeInterval = 600.0
    private static let quotaAlertCooldownSeconds: TimeInterval = 300.0

    private let accountStore: AccountStore
    private let configStore: ConfigStore
    private let groupSettingsStore: GroupSettingsStore
    private let accountGroupStore: AccountGroupStore
    private let quotaHistoryStore: QuotaHistoryStore
    private let oauthService: GoogleOAuthService
    private let agyFetcher: AgyCliQuotaFetcher
    private let cloudCodeClient: CloudCodeHttpClient
    private let switchCoordinator: AccountSwitchCoordinator

    private var timerTask: Task<Void, Never>?
    private var lastGlobalRefreshAt: Date = .distantPast
    private var lastCurrentRefreshAt: Date = .distantPast
    private var cdpLiveSyncByAccount: [String: Date] = [:]
    private var autoSwitchInProgress = false
    private var autoSwitchCooldowns: [String: Date] = [:] // "from->to"
    private var quotaAlertCooldowns: [String: Date] = [:] // "accountId:threshold"
    private var queuedFollowUpIds: Set<String> = []

    public var resolveProxyEnvForAccount: (@Sendable (String) async -> [String: String])?
    public var onAccountsChanged: (@Sendable () -> Void)?

    public init(
        accountStore: AccountStore,
        configStore: ConfigStore,
        groupSettingsStore: GroupSettingsStore,
        accountGroupStore: AccountGroupStore,
        quotaHistoryStore: QuotaHistoryStore,
        oauthService: GoogleOAuthService,
        agyFetcher: AgyCliQuotaFetcher,
        cloudCodeClient: CloudCodeHttpClient,
        switchCoordinator: AccountSwitchCoordinator
    ) {
        self.accountStore = accountStore
        self.configStore = configStore
        self.groupSettingsStore = groupSettingsStore
        self.accountGroupStore = accountGroupStore
        self.quotaHistoryStore = quotaHistoryStore
        self.oauthService = oauthService
        self.agyFetcher = agyFetcher
        self.cloudCodeClient = cloudCodeClient
        self.switchCoordinator = switchCoordinator
    }

    public func setCallbacks(
        proxyEnvResolver: (@Sendable (String) async -> [String: String])? = nil,
        onChanged: (@Sendable () -> Void)? = nil
    ) {
        if let proxyEnvResolver { self.resolveProxyEnvForAccount = proxyEnvResolver }
        if let onChanged { self.onAccountsChanged = onChanged }
    }

    public func startTimers() {
        timerTask?.cancel()
        timerTask = Task {
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 10_000_000_000) // 10s patrol
                await patrolTick()
            }
        }
    }

    public func stopTimers() {
        timerTask?.cancel()
        timerTask = nil
    }

    /// Called by Desktop CDP Composer Capsule every 2s when a fresh snapshot arrives.
    public func ingestComposerLiveSnapshot(email: String, quota: QuotaData, quotaResponsesFresh: Bool) async {
        guard let accounts = try? accountStore.listAccounts(),
              var target = accounts.first(where: { $0.email.caseInsensitiveCompare(email) == .orderedSame }) else {
            return
        }
        var mergedQuota = quota
        if !TierNormalizer.isValidTierString(mergedQuota.subscriptionTier) {
            mergedQuota.subscriptionTier = target.quota?.subscriptionTier
            if (mergedQuota.tierId ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                mergedQuota.tierId = target.quota?.tierId
            }
        }
        if mergedQuota.credits.isEmpty, let oldCredits = target.quota?.credits, !oldCredits.isEmpty {
            mergedQuota.credits = oldCredits
        }
        if mergedQuota.projectId == nil {
            mergedQuota.projectId = target.quota?.projectId ?? target.token.projectId
        }
        if !mergedQuota.isGcpTos, target.token.isGcpTos {
            mergedQuota.isGcpTos = true
        }
        target.quota = mergedQuota
        target.usageUpdatedAt = Int64(Date().timeIntervalSince1970)
        if let saved = try? accountStore.saveAccount(target, expectedGeneration: target.storageGeneration) {
            try? quotaHistoryStore.record(account: saved)
            if quotaResponsesFresh {
                cdpLiveSyncByAccount[saved.id] = Date()
            }
            onAccountsChanged?()
            await evaluateAutoSwitchAndAlertIfCurrent(accountId: saved.id)
        }
    }

    public func isInCdpLiveSyncWindow(accountId: String) -> Bool {
        guard let last = cdpLiveSyncByAccount[accountId] else { return false }
        return Date().timeIntervalSince(last) < Self.cdpLiveSyncTTLSeconds
    }

    /// Single-flight deduplicated follow-up refresh queue (used after OAuth or Wakeup, 90s cap).
    public func enqueueFollowUpRefresh(accountId: String) {
        guard queuedFollowUpIds.insert(accountId).inserted else { return }
        Task {
            defer { self.clearFollowUp(accountId) }
            _ = try? await self.refreshSingleAccount(id: accountId, skipCache: true)
        }
    }

    private func clearFollowUp(_ accountId: String) {
        queuedFollowUpIds.remove(accountId)
    }

    private func patrolTick() async {
        let cfg = configStore.load()
        let now = Date()

        // 1. Current account high-frequency timer
        if let curId = accountStore.currentAccountId(),
           let curAcc = try? accountStore.loadAccount(id: curId) {
            let overrideMin = cfg.currentAccountRefreshOverrides[curAcc.email.lowercased()]
            let effectiveMin = overrideMin ?? cfg.currentAccountRefreshMinutes
            if effectiveMin > 0, !isInCdpLiveSyncWindow(accountId: curId),
               now.timeIntervalSince(lastCurrentRefreshAt) >= TimeInterval(effectiveMin * 60) {
                lastCurrentRefreshAt = now
                _ = try? await refreshSingleAccount(id: curId, skipCache: false)
            }
        }

        // 2. Global auto-refresh timer (serial concurrency 1 to prevent rate limiting)
        if cfg.autoRefreshMinutes > 0,
           now.timeIntervalSince(lastGlobalRefreshAt) >= TimeInterval(cfg.autoRefreshMinutes * 60) {
            lastGlobalRefreshAt = now
            _ = await refreshAllAccounts(manual: false)
        }
    }

    @discardableResult
    public func refreshSingleAccount(id: String, skipCache: Bool) async throws -> Account {
        var account = try accountStore.loadAccount(id: id)
        guard !account.pendingOAuth else { return account }
        let expectedGen = account.storageGeneration
        let nowSec = Int64(Date().timeIntervalSince1970)

        // Reuse 60s cache if not skipping
        if !skipCache, let q = account.quota, !q.isForbidden, !q.quotaDataStale, account.quotaError == nil,
           nowSec - q.lastUpdated < Self.legacyApiCacheTTLSeconds {
            return account
        }

        // Refresh OAuth token first
        do {
            account.token = try await oauthService.ensureFreshToken(account.token)
        } catch GoogleOAuthError.invalidGrant(let msg) {
            account.disabled = true
            account.disabledReason = "invalid_grant: \(msg)"
            account.disabledAt = nowSec
            let saved = try accountStore.saveAccount(account, expectedGeneration: expectedGen)
            onAccountsChanged?()
            await evaluateAutoSwitchAndAlertIfCurrent(accountId: saved.id)
            return saved
        }

        let proxyEnv = await resolveProxyEnvForAccount?(account.id) ?? [:]
        let checkStartUs = Int64(Date().timeIntervalSince1970 * 1_000_000)

        // Channel 1: agy CLI isolated
        do {
            let cliRes = try await agyFetcher.fetch(account: account, proxyEnv: proxyEnv)
            if let renewed = cliRes.renewedToken { account.token = renewed }
            if let updatedProjectId = cliRes.updatedProjectId {
                account.token.projectId = updatedProjectId
            }
            if let updatedIsGcpTos = cliRes.updatedIsGcpTos {
                account.token.isGcpTos = account.token.projectId == nil ? false : updatedIsGcpTos
            }
            account.quota = cliRes.quota
            account.usageUpdatedAt = nowSec
            account.quotaError = nil
            account.agyQuotaCheck = AgyQuotaCheck(startedAt: checkStartUs, error: nil, fallbackSucceeded: false)
            // Clear invalid_grant / subscription_required / verification_required on success (NEVER clear tos_violation!)
            if !account.isTosViolation {
                account.disabled = false
                account.disabledReason = nil
                account.disabledAt = nil
            }
            let saved = try accountStore.saveAccount(account, expectedGeneration: expectedGen)
            try? quotaHistoryStore.record(account: saved)
            onAccountsChanged?()
            await evaluateAutoSwitchAndAlertIfCurrent(accountId: saved.id)
            return saved
        } catch {
            // Record agy diagnostic & fallback to Cloud Code HTTP API
            let diagErr: AgyQuotaCheckError
            if case let AgyCliQuotaError.classified(reason, detail, exitCode, cliPath) = error {
                diagErr = AgyQuotaCheckError(reason: reason, detail: detail, exitCode: exitCode, cli: cliPath)
            } else {
                diagErr = AgyQuotaCheckError(reason: "agy_unavailable", detail: error.localizedDescription, exitCode: nil, cli: nil)
            }

            // Channel 2: Cloud Code HTTP API fallback
            do {
                let httpRes = try await cloudCodeClient.fetchQuota(account: account, proxyEnv: proxyEnv)
                account.token.projectId = httpRes.updatedProjectId
                account.token.isGcpTos = httpRes.updatedIsGcpTos
                account.quota = httpRes.quota
                account.usageUpdatedAt = nowSec
                account.quotaError = httpRes.quotaError
                account.agyQuotaCheck = AgyQuotaCheck(startedAt: checkStartUs, error: diagErr, fallbackSucceeded: httpRes.quotaError == nil)

                if let qErr = httpRes.quotaError {
                    let r = (qErr.reason ?? "").uppercased()
                    if r == "VALIDATION_REQUIRED" || qErr.validationUrl != nil {
                        account.disabled = true
                        account.disabledReason = "verification_required"
                        account.disabledAt = nowSec
                    } else if r == "SUBSCRIPTION_REQUIRED" {
                        account.disabled = true
                        account.disabledReason = "subscription_required"
                        account.disabledAt = nowSec
                    }
                } else if !account.isTosViolation {
                    account.disabled = false
                    account.disabledReason = nil
                    account.disabledAt = nil
                }

                let saved = try accountStore.saveAccount(account, expectedGeneration: expectedGen)
                if !httpRes.quota.isForbidden {
                    try? quotaHistoryStore.record(account: saved)
                }
                onAccountsChanged?()
                await evaluateAutoSwitchAndAlertIfCurrent(accountId: saved.id)
                return saved
            } catch {
                account.agyQuotaCheck = AgyQuotaCheck(startedAt: checkStartUs, error: diagErr, fallbackSucceeded: false)
                account.quotaError = QuotaErrorInfo(message: error.localizedDescription)
                if var q = account.quota {
                    q.quotaDataStale = true
                    account.quota = q
                }
                let saved = try accountStore.saveAccount(account, expectedGeneration: expectedGen)
                onAccountsChanged?()
                return saved
            }
        }
    }

    /// Manual batch refresh uses concurrency 5 (skipCache=true); automatic refresh uses serial concurrency 1 and skips disabled/403/CDP-active.
    public func refreshAllAccounts(manual: Bool) async -> QuotaRefreshBatchResult {
        var result = QuotaRefreshBatchResult()
        let accounts = (try? accountStore.listAccounts(bypassCache: true)) ?? []
        let targets = accounts.filter { acc in
            if acc.pendingOAuth { return false }
            if !manual {
                if acc.disabled { return false }
                if acc.quota?.isForbidden == true && acc.quota?.queriedWithAgy != true { return false }
                if isInCdpLiveSyncWindow(accountId: acc.id) { return false }
            }
            return true
        }
        result.skippedCount = accounts.count - targets.count

        if !manual {
            // Serial concurrency = 1
            for acc in targets {
                if (try? await refreshSingleAccount(id: acc.id, skipCache: false)) != nil {
                    result.refreshedCount += 1
                } else {
                    result.failedCount += 1
                }
            }
            return result
        }

        // Manual batch: bounded concurrency 5
        let maxBatch = 5
        var idx = 0
        await withTaskGroup(of: Bool.self) { group in
            while idx < min(maxBatch, targets.count) {
                let id = targets[idx].id
                idx += 1
                group.addTask {
                    (try? await self.refreshSingleAccount(id: id, skipCache: true)) != nil
                }
            }
            for await ok in group {
                if ok { result.refreshedCount += 1 } else { result.failedCount += 1 }
                if idx < targets.count {
                    let nextId = targets[idx].id
                    idx += 1
                    group.addTask {
                        (try? await self.refreshSingleAccount(id: nextId, skipCache: true)) != nil
                    }
                }
            }
        }
        return result
    }

    private func evaluateAutoSwitchAndAlertIfCurrent(accountId: String) async {
        guard accountStore.currentAccountId() == accountId else { return }
        guard !autoSwitchInProgress else { return }
        let cfg = configStore.load()
        guard let allAccounts = try? accountStore.listAccounts(bypassCache: true),
              let current = allAccounts.first(where: { $0.id == accountId }) else { return }

        let groupSettings = groupSettingsStore.load()
        let (_, accountGroups) = (try? accountGroupStore.load()) ?? (0, [])

        if cfg.autoSwitch.enabled {
            let decision = AutoSwitchEngine.evaluate(
                current: current,
                allAccounts: allAccounts,
                config: cfg.autoSwitch,
                groupSettings: groupSettings,
                accountGroups: accountGroups
            )
            if decision.shouldSwitch, let candidate = decision.candidateAccount {
                autoSwitchInProgress = true
                defer { autoSwitchInProgress = false }
                let req = SwitchRequest(
                    accountId: candidate.id,
                    client: cfg.lastLaunchClient,
                    launchAfterSwitch: cfg.launchOnSwitch,
                    triggerType: "auto",
                    triggerSource: "auto_switch",
                    autoSwitchMeta: (
                        reason: decision.triggerReason ?? "threshold",
                        threshold: decision.effectiveThreshold,
                        hitGroup: decision.hitGroupId,
                        credits: decision.currentCredits,
                        candidateCount: decision.eligibleCandidateCount
                    )
                )
                if let res = try? await switchCoordinator.switchAccount(req) {
                    let pairKey = "\(current.id)->\(candidate.id)"
                    let needsRestartNotice = !res.warnings.isEmpty
                    let lastSent = autoSwitchCooldowns[pairKey] ?? .distantPast
                    if needsRestartNotice || Date().timeIntervalSince(lastSent) >= Self.autoSwitchNotifyCooldownSeconds {
                        autoSwitchCooldowns[pairKey] = Date()
                        sendNativeNotification(
                            title: "已自动切换 Antigravity 账号",
                            body: "从 \(current.email) 切换至 \(candidate.email)（原因：\(decision.triggerReason ?? "低配额")）"
                        )
                    }
                    return
                }
            }
        }

        // Fallback: Quota Alert evaluation (300s cooldown per accountId:threshold)
        if cfg.quotaAlertEnabled {
            let alert = AutoSwitchEngine.evaluateQuotaAlert(
                current: current,
                allAccounts: allAccounts,
                threshold: cfg.quotaAlertThreshold
            )
            let key = "\(current.id):\(cfg.quotaAlertThreshold)"
            if alert.shouldAlert {
                let last = quotaAlertCooldowns[key] ?? .distantPast
                if Date().timeIntervalSince(last) >= Self.quotaAlertCooldownSeconds {
                    quotaAlertCooldowns[key] = Date()
                    let lowText = alert.lowModels.prefix(3).map { "\($0.name) \($0.percentage)%" }.joined(separator: ", ")
                    let recText = alert.recommendedAccount.map { "，建议切换至 \($0.email)" } ?? ""
                    sendNativeNotification(title: "Antigravity 低配额预警", body: "\(current.email): \(lowText)\(recText)")
                }
            } else {
                quotaAlertCooldowns.removeValue(forKey: key)
            }
        }
    }

    private func sendNativeNotification(title: String, body: String) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        let req = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        UNUserNotificationCenter.current().add(req)
    }
}
