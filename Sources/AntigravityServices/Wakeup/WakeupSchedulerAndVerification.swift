import AntigravityCore
import Foundation

/// Standard 5-field Crontab parser & matcher (`min hour dom month dow`).
public enum SimpleCronMatcher {
    public static func validate(_ expression: String) -> Bool {
        parse(expression) != nil
    }

    public static func matches(_ expression: String, date: Date, calendar: Calendar = .current) -> Bool {
        guard let fields = parse(expression) else { return false }
        let comps = calendar.dateComponents([.minute, .hour, .day, .month, .weekday], from: date)
        guard let min = comps.minute, let hour = comps.hour, let dom = comps.day, let month = comps.month, let wk = comps.weekday else {
            return false
        }
        // Calendar weekday: 1=Sun..7=Sat -> cron dow 0=Sun..6=Sat (7 also Sun)
        let cronDow = wk - 1
        return fields[0].contains(min)
            && fields[1].contains(hour)
            && fields[2].contains(dom)
            && fields[3].contains(month)
            && (fields[4].contains(cronDow) || (cronDow == 0 && fields[4].contains(7)))
    }

    private static func parse(_ expr: String) -> [Set<Int>]? {
        let parts = expr.trimmingCharacters(in: .whitespacesAndNewlines).split(whereSeparator: \.isWhitespace).map(String.init)
        guard parts.count == 5 else { return nil }
        let ranges: [(Int, Int)] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)]
        var out: [Set<Int>] = []
        for (part, range) in zip(parts, ranges) {
            guard let set = parseField(part, minVal: range.0, maxVal: range.1), !set.isEmpty else { return nil }
            out.append(set)
        }
        return out
    }

    private static func parseField(_ field: String, minVal: Int, maxVal: Int) -> Set<Int>? {
        var result = Set<Int>()
        for token in field.split(separator: ",").map(String.init) {
            let stepParts = token.split(separator: "/").map(String.init)
            guard stepParts.count <= 2 else { return nil }
            let step = stepParts.count == 2 ? (Int(stepParts[1]) ?? 0) : 1
            guard step > 0 else { return nil }
            let base = stepParts[0]

            if base == "*" {
                var v = minVal
                while v <= maxVal { result.insert(v); v += step }
            } else if base.contains("-") {
                let bounds = base.split(separator: "-").map(String.init)
                guard bounds.count == 2, let a = Int(bounds[0]), let b = Int(bounds[1]), a >= minVal, b <= maxVal, a <= b else { return nil }
                var v = a
                while v <= b { result.insert(v); v += step }
            } else if let single = Int(base), single >= minVal, single <= maxVal {
                result.insert(single)
            } else {
                return nil
            }
        }
        return result
    }
}

/// 30s background wakeup scheduler + concurrency-3 batch verification engine.
public actor WakeupSchedulerAndVerificationService {
    private static let maxVerificationConcurrency = 3

    private let accountStore: AccountStore
    private let configStore: ConfigStore
    private let wakeupStore: WakeupAndHistoryStore
    private let oauthService: GoogleOAuthService
    private let transport: WakeupTransportCoordinator
    private let quotaScheduler: QuotaRefreshScheduler

    private var patrolTask: Task<Void, Never>?
    private var startupDate = Date()
    private var executedStartupTasks: Set<String> = []
    private var pendingConfirmations: [String: (rule: WakeupTaskRule, expiresAt: Date)] = [:]
    private var startupAlerts: [String] = []

    public var resolveProxyEnv: (@Sendable (String) async -> [String: String])?
    public var onAccountsChanged: (@Sendable () -> Void)?

    public init(
        accountStore: AccountStore,
        configStore: ConfigStore,
        wakeupStore: WakeupAndHistoryStore,
        oauthService: GoogleOAuthService,
        transport: WakeupTransportCoordinator,
        quotaScheduler: QuotaRefreshScheduler
    ) {
        self.accountStore = accountStore
        self.configStore = configStore
        self.wakeupStore = wakeupStore
        self.oauthService = oauthService
        self.transport = transport
        self.quotaScheduler = quotaScheduler
    }

    public func setCallbacks(
        proxyEnvResolver: (@Sendable (String) async -> [String: String])? = nil,
        onChanged: (@Sendable () -> Void)? = nil
    ) {
        if let proxyEnvResolver { self.resolveProxyEnv = proxyEnvResolver }
        if let onChanged { self.onAccountsChanged = onChanged }
    }

    public func start() {
        startupDate = Date()
        patrolTask?.cancel()
        patrolTask = Task {
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 30_000_000_000) // 30s patrol
                await patrolOnce()
            }
        }
    }

    public func stop() {
        patrolTask?.cancel()
        patrolTask = nil
    }

    public func consumeStartupAlerts() -> [String] {
        let copy = startupAlerts
        startupAlerts.removeAll()
        return copy
    }

    public func listPendingConfirmations() -> [WakeupTaskRule] {
        pendingConfirmations.values.map(\.rule)
    }

    public func confirmPendingTask(taskId: String) async {
        guard let item = pendingConfirmations.removeValue(forKey: taskId) else { return }
        await executeRule(item.rule)
    }

    public func runTaskNow(_ rule: WakeupTaskRule) async {
        await executeRule(rule)
    }

    private func patrolOnce() async {
        let now = Date()
        let nowSec = Int64(now.timeIntervalSince1970)

        // Expire unconfirmed pending tasks -> skipped_timeout
        for (tid, item) in pendingConfirmations where now >= item.expiresAt {
            pendingConfirmations.removeValue(forKey: tid)
            for accId in item.rule.accountIds {
                let email = (try? accountStore.loadAccount(id: accId).email) ?? accId
                try? wakeupStore.appendWakeupHistory(WakeupHistoryRecord(
                    taskId: item.rule.id,
                    taskName: item.rule.name,
                    accountId: accId,
                    email: email,
                    model: item.rule.models.first ?? "gemini-3.8-flash",
                    transport: activeTransportMode(),
                    status: "skipped_timeout",
                    errorMessage: "确认超时，已跳过执行"
                ))
            }
        }

        let doc = wakeupStore.loadRules()
        for rule in doc.tasks where rule.enabled {
            guard shouldTrigger(rule: rule, now: now, nowSec: nowSec) else { continue }
            guard (try? wakeupStore.claim(taskId: rule.id, nowSec: nowSec)) == true else { continue }

            if rule.requireConfirmation {
                pendingConfirmations[rule.id] = (rule, now.addingTimeInterval(TimeInterval(rule.confirmationTimeoutMinutes * 60)))
                continue
            }
            await executeRule(rule)
        }
    }

    private func shouldTrigger(rule: WakeupTaskRule, now: Date, nowSec: Int64) -> Bool {
        let cal = Calendar.current
        let comps = cal.dateComponents([.hour, .minute, .weekday], from: now)
        let hour = comps.hour ?? 0
        let minute = comps.minute ?? 0
        let runtime = wakeupStore.loadRuntimeState(taskId: rule.id)

        switch rule.triggerKind {
        case .fixedTime:
            guard hour == rule.fixedHour && minute == rule.fixedMinute else { return false }
            if !rule.weekdays.isEmpty {
                // Convert Apple weekday (1=Sun..7=Sat) to ISO 1=Mon..7=Sun
                let isoDay = ((comps.weekday ?? 1) == 1) ? 7 : ((comps.weekday ?? 2) - 1)
                guard rule.weekdays.contains(isoDay) else { return false }
            }
            if let last = runtime?.lastRunAt, nowSec - last < 90 { return false }
            return true

        case .interval:
            if let s = rule.windowStartHour, let e = rule.windowEndHour {
                let inWindow: Bool = (s <= e) ? (hour >= s && hour <= e) : (hour >= s || hour <= e)
                guard inWindow else { return false }
            }
            let gap = Int64(max(1, rule.intervalHours)) * 3600
            if let last = runtime?.lastRunAt, nowSec - last < gap { return false }
            return true

        case .crontab:
            guard let expr = rule.cronExpression, SimpleCronMatcher.matches(expr, date: now, calendar: cal) else { return false }
            if let last = runtime?.lastRunAt, nowSec - last < 90 { return false }
            return true

        case .wakeOnReset:
            let cooldown = Int64(max(10, rule.resetCooldownMinutes)) * 60
            if let last = runtime?.lastRunAt, nowSec - last < cooldown { return false }
            // Check if any target account has reset to 100% (with 2m safety margin) or weekly boundary crossed
            let nowMs = Int64(now.timeIntervalSince1970 * 1000)
            for accId in rule.accountIds {
                guard let acc = try? accountStore.loadAccount(id: accId), let rawQ = acc.quota else { continue }
                let projected = QuotaProjection.effectiveAt(rawQ, nowMs: nowMs - 120_000)
                if rule.weeklyResetOnly {
                    let weeklyWindows = (projected.quotaSummaryGroups ?? []).flatMap(\.windows).filter { $0.period.lowercased().contains("week") }
                    if weeklyWindows.contains(where: { $0.percentage >= 100 }) { return true }
                } else {
                    if projected.models.contains(where: { $0.percentage >= 100 }) { return true }
                }
            }
            if let fh = rule.fallbackHour, let fm = rule.fallbackMinute, hour == fh && minute == fm {
                return true
            }
            return false

        case .startup:
            guard !executedStartupTasks.contains(rule.id) else { return false }
            let elapsedMin = Int(now.timeIntervalSince(startupDate) / 60.0)
            guard elapsedMin >= rule.startupDelayMinutes else { return false }
            executedStartupTasks.insert(rule.id)
            return true
        }
    }

    private func executeRule(_ rule: WakeupTaskRule) async {
        let mode = activeTransportMode()
        let models = rule.models.isEmpty ? ["gemini-3.8-flash"] : rule.models
        for accId in rule.accountIds {
            guard var acc = try? accountStore.loadAccount(id: accId), !acc.pendingOAuth else { continue }
            let proxyEnv = await resolveProxyEnv?(acc.id) ?? [:]
            if let fresh = try? await oauthService.ensureFreshToken(acc.token) {
                acc.token = fresh
            }
            for model in models {
                let t0 = Date()
                do {
                    let res = try await transport.execute(
                        account: acc,
                        model: model,
                        prompt: rule.prompt.isEmpty ? "hi" : rule.prompt,
                        maxOutputTokens: rule.maxOutputTokens,
                        preferredTransport: mode,
                        proxyEnv: proxyEnv
                    )
                    // Wakeup success clears ALL disabled states (including tos_violation) and queues follow-up quota refresh
                    acc.disabled = false
                    acc.disabledReason = nil
                    acc.disabledAt = nil
                    acc.quotaError = nil
                    _ = try? accountStore.saveAccount(acc)
                    await quotaScheduler.enqueueFollowUpRefresh(accountId: acc.id)
                    onAccountsChanged?()

                    try? wakeupStore.appendWakeupHistory(WakeupHistoryRecord(
                        taskId: rule.id,
                        taskName: rule.name,
                        accountId: acc.id,
                        email: acc.email,
                        model: model,
                        transport: res.transport,
                        status: "success",
                        replyPreview: String(res.replyText.prefix(200)),
                        durationMs: res.durationMs
                    ))
                } catch {
                    let dur = Int64(Date().timeIntervalSince(t0) * 1000)
                    startupAlerts.append("唤醒任务「\(rule.name)」(\(acc.email)) 失败: \(error.localizedDescription)")
                    try? wakeupStore.appendWakeupHistory(WakeupHistoryRecord(
                        taskId: rule.id,
                        taskName: rule.name,
                        accountId: acc.id,
                        email: acc.email,
                        model: model,
                        transport: mode,
                        status: "failed",
                        errorMessage: error.localizedDescription,
                        durationMs: dur
                    ))
                }
            }
        }
        try? wakeupStore.finish(taskId: rule.id)
    }

    // MARK: - Batch Wakeup Verification (concurrency 3, 6 states, 100-batch history)
    public func runBatchVerification(
        accountIds: [String],
        model: String = "gemini-3.8-flash",
        onProgress: (@Sendable (AccountVerificationResult, Int, Int) -> Void)? = nil
    ) async throws -> VerificationBatchRecord {
        let startedAt = Int64(Date().timeIntervalSince1970)
        var results: [AccountVerificationResult] = []
        let total = accountIds.count

        var idx = 0
        await withTaskGroup(of: AccountVerificationResult.self) { group in
            while idx < min(Self.maxVerificationConcurrency, total) {
                let id = accountIds[idx]
                idx += 1
                group.addTask { await self.verifySingleAccount(id: id, model: model) }
            }
            for await res in group {
                results.append(res)
                onProgress?(res, results.count, total)
                if idx < total {
                    let nextId = accountIds[idx]
                    idx += 1
                    group.addTask { await self.verifySingleAccount(id: nextId, model: model) }
                }
            }
        }

        let batch = VerificationBatchRecord(startedAt: startedAt, model: model, results: results)
        try wakeupStore.recordVerificationBatch(batch)
        onAccountsChanged?()
        return batch
    }

    private func verifySingleAccount(id: String, model: String) async -> AccountVerificationResult {
        let t0 = Date()
        guard var acc = try? accountStore.loadAccount(id: id) else {
            return AccountVerificationResult(accountId: id, email: id, status: .failed, message: "账号不存在")
        }
        let nowSec = Int64(Date().timeIntervalSince1970)
        let proxyEnv = await resolveProxyEnv?(acc.id) ?? [:]

        do {
            acc.token = try await oauthService.ensureFreshToken(acc.token)
            _ = try await transport.execute(
                account: acc,
                model: model,
                prompt: "hi",
                maxOutputTokens: 32,
                preferredTransport: .clientGateway,
                proxyEnv: proxyEnv
            )
            // Success clears disabled & quotaError
            acc.disabled = false
            acc.disabledReason = nil
            acc.disabledAt = nil
            acc.quotaError = nil
            _ = try? accountStore.saveAccount(acc)
            return AccountVerificationResult(
                accountId: acc.id,
                email: acc.email,
                status: .success,
                message: "验证通过",
                durationMs: Int64(Date().timeIntervalSince(t0) * 1000)
            )
        } catch {
            let classified = WakeupErrorClassifier.classify(rawMessage: error.localizedDescription, email: acc.email)
            if classified.status == .tosViolation {
                acc.disabled = true
                acc.disabledReason = "tos_violation"
                acc.disabledAt = nowSec
                acc.quotaError = QuotaErrorInfo(
                    code: classified.errorCode,
                    message: classified.message,
                    reason: "TOS_VIOLATION",
                    appealUrl: classified.appealUrl,
                    trajectoryId: classified.trajectoryId
                )
                _ = try? accountStore.saveAccount(acc)
            } else if classified.status == .verificationRequired {
                acc.disabled = true
                acc.disabledReason = "verification_required"
                acc.disabledAt = nowSec
                acc.quotaError = QuotaErrorInfo(
                    code: classified.errorCode,
                    message: classified.message,
                    reason: "VALIDATION_REQUIRED",
                    validationUrl: classified.validationUrl
                )
                _ = try? accountStore.saveAccount(acc)
            }
            return AccountVerificationResult(
                accountId: acc.id,
                email: acc.email,
                status: classified.status,
                message: classified.message,
                validationUrl: classified.validationUrl,
                appealUrl: classified.appealUrl,
                trajectoryId: classified.trajectoryId,
                durationMs: Int64(Date().timeIntervalSince(t0) * 1000)
            )
        }
    }

    private func activeTransportMode() -> WakeupTransportMode {
        let raw = configStore.load().wakeupTransportMode.lowercased()
        if raw == "client_gateway" || raw == "gateway" { return .clientGateway }
        if raw == "clientless" { return .clientless }
        return .acp
    }
}
