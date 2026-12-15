import Foundation

// MARK: - Runway Burn Rate Window & Quota Pool

/// 实时 Token 消耗速率采样窗口。
public enum RunwayBurnRateWindow: String, CaseIterable, Identifiable, Sendable {
    case auto = "auto"
    case last15Minutes = "15m"
    case last1Hour = "1h"
    case today = "today"
    case last24Hours = "24h"
    case last7Days = "7d"

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .auto: return "智能实时"
        case .last15Minutes: return "近 15 分钟"
        case .last1Hour: return "近 1 小时"
        case .today: return "今天"
        case .last24Hours: return "近 24 小时"
        case .last7Days: return "近 7 天"
        }
    }

    public var shortLabel: String {
        switch self {
        case .auto: return "实时"
        case .last15Minutes: return "15m"
        case .last1Hour: return "1h"
        case .today: return "今天"
        case .last24Hours: return "24h"
        case .last7Days: return "7d"
        }
    }
}

/// 独立计费配额池（Antigravity 中 Gemini 共享池与 Claude / 3P 池分别独立计数）。
public enum RunwayQuotaPool: String, Sendable, Equatable, CaseIterable {
    case gemini = "gemini"
    case claude = "claude"

    public var label: String {
        switch self {
        case .gemini: return "Gemini 共享池"
        case .claude: return "Claude / 3P 池"
        }
    }

    public var shortLabel: String {
        switch self {
        case .gemini: return "Gemini"
        case .claude: return "Claude/3P"
        }
    }
}

// MARK: - Burn Rate & Capacity Models

public struct RunwayBurnRateSnapshot: Sendable, Equatable {
    public let window: RunwayBurnRateWindow
    public let windowStartMs: Int64
    public let windowEndMs: Int64
    public let effectiveHours: Double
    public let callCount: Int
    public let totalTokens: UInt64
    public let nonCacheTokens: UInt64
    public let totalCostUsd: Double
    public let tokensPerHour: Double
    public let nonCacheTokensPerHour: Double
    public let usdPerHour: Double
    public let callsPerHour: Double
    public let geminiUsdPerHour: Double
    public let claudeUsdPerHour: Double

    public var hasUsage: Bool {
        callCount > 0 && (totalCostUsd > 0 || totalTokens > 0)
    }

    public var dominantPool: RunwayQuotaPool {
        claudeUsdPerHour > geminiUsdPerHour ? .claude : .gemini
    }

    public init(
        window: RunwayBurnRateWindow,
        windowStartMs: Int64,
        windowEndMs: Int64,
        effectiveHours: Double,
        callCount: Int,
        totalTokens: UInt64,
        nonCacheTokens: UInt64,
        totalCostUsd: Double,
        tokensPerHour: Double,
        nonCacheTokensPerHour: Double,
        usdPerHour: Double,
        callsPerHour: Double,
        geminiUsdPerHour: Double = 0,
        claudeUsdPerHour: Double = 0
    ) {
        self.window = window
        self.windowStartMs = windowStartMs
        self.windowEndMs = windowEndMs
        self.effectiveHours = effectiveHours
        self.callCount = callCount
        self.totalTokens = totalTokens
        self.nonCacheTokens = nonCacheTokens
        self.totalCostUsd = totalCostUsd
        self.tokensPerHour = tokensPerHour
        self.nonCacheTokensPerHour = nonCacheTokensPerHour
        self.usdPerHour = usdPerHour
        self.callsPerHour = callsPerHour
        self.geminiUsdPerHour = geminiUsdPerHour
        self.claudeUsdPerHour = claudeUsdPerHour
    }
}

public enum RunwayCapacitySource: String, Sendable, Equatable {
    /// 来自本机历史配额降幅与同窗口 Token 消费的实测校准。
    case calibrated
    /// 无足够配额降幅历史时的行业经验基准（Pro 5h ≈ $12 / 周 ≈ $48）。
    case priorEstimate

    public var label: String {
        switch self {
        case .calibrated: return "历史配额实测校准"
        case .priorEstimate: return "基准经验估算"
        }
    }
}

public enum RunwayBottleneck: String, Sendable, Equatable {
    case none
    case fiveHourRateLimited
    case weeklyExhausted
    case mixed

    public var label: String {
        switch self {
        case .none: return "配额充足"
        case .fiveHourRateLimited: return "5 小时窗口打满（冷却中）"
        case .weeklyExhausted: return "周限额耗尽"
        case .mixed: return "5h 与周限额同时触顶"
        }
    }
}

public enum RunwayHealthLevel: String, Sendable, Equatable {
    case sustainable
    case healthy
    case warning
    case critical
    case unavailable
}

public struct PaidAccountRunwayContribution: Identifiable, Sendable, Equatable {
    public var id: String { accountId }
    public let accountId: String
    public let email: String
    public let tierLabel: String
    public let tierClass: NormalizedTierClass
    public let capacityMultiplier: Double
    public let shortFraction: Double
    public let weeklyFraction: Double
    public let hasWeeklyWindow: Bool
    public let shortResetAtMs: Int64?
    public let weeklyResetAtMs: Int64?
    public let shortCapacityUsd: Double
    public let weeklyCapacityUsd: Double
    public let immediateAvailableUsd: Double
    public let pendingLocalDeductionUsd: Double
    public let stockRunwayHours: Double?
    public let isExhaustedNow: Bool
    public let isWeeklyBlockedNow: Bool

    public var shortPercent: Int { Int((shortFraction * 100.0).rounded()) }
    public var weeklyPercent: Int { Int((weeklyFraction * 100.0).rounded()) }
}

public struct PaidAccountTierSummary: Identifiable, Sendable, Equatable {
    public var id: String { label }
    public let label: String
    public let count: Int
    public let multiplier: Double
}

public struct PaidAccountRunwayEstimate: Sendable, Equatable {
    public let generatedAtMs: Int64
    public let requestedWindow: RunwayBurnRateWindow
    public let activeBurnRate: RunwayBurnRateSnapshot
    public let instant15mBurnRate: RunwayBurnRateSnapshot
    public let bindingPool: RunwayQuotaPool
    public let bindingPoolUsdPerHour: Double
    public let capacitySource: RunwayCapacitySource
    public let proFiveHourCapacityUsd: Double
    public let proWeeklyCapacityUsd: Double
    public let calibrationSpanHours: Double?
    public let calibrationWeeklyDrop: Double
    public let calibrationFiveHourDrop: Double
    public let calibrationConfidence: String?
    public let pendingLocalDeductionUsd: Double

    // Account Pool Counts
    public let totalManagedAccounts: Int
    public let eligiblePaidCount: Int
    public let ignoredFreeCount: Int
    public let ignoredUnknownCount: Int
    public let unavailablePaidCount: Int
    public let tierBreakdown: [PaidAccountTierSummary]

    // Pool Capacity & Current Stock
    public let totalImmediateAvailableUsd: Double
    public let totalShortPoolCapacityUsd: Double
    public let totalWeeklyPoolCapacityUsd: Double
    /// 付费池理论周再生速率（USD/h），等于 sum(weeklyCapacity / 168h)。
    public let weeklyRegenUsdPerHour: Double
    /// 当前实时消耗速率 ÷ 付费池周再生速率（< 1.0 表示长期可持续）。
    public let steadyStateLoadRatio: Double?

    // Runway Projections
    /// 不计未来配额重置的当前存量续航（小时）。
    public let stockRunwayHours: Double?
    /// 计入 5h / 周配额自动重置与多账号轮切后的预计连续可用时长（小时）；当 `isSustainable == true` 时代表已超过最大推演地平线（30 天）。
    public let continuousRunwayHours: Double?
    /// 是否在 30 天推演期内可持续覆盖不断供。
    public let isSustainable: Bool
    /// 推演地平线时长（小时，默认 720h = 30 天）。
    public let horizonHours: Double
    /// 预计首次断供时间戳（UTC ms，若可持续或无数据则为 nil）。
    public let estimatedExhaustedAtMs: Int64?
    /// 断供后最近一次可恢复额度的重置时间戳（UTC ms）。
    public let nextRecoveryAtMs: Int64?
    public let bottleneck: RunwayBottleneck
    public let healthLevel: RunwayHealthLevel
    public let unavailableReason: String?

    public let accountContributions: [PaidAccountRunwayContribution]

    public var activeNowPaidCount: Int {
        accountContributions.filter { !$0.isExhaustedNow }.count
    }

    public static func empty(nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) -> PaidAccountRunwayEstimate {
        let zeroRate = RunwayBurnRateSnapshot(
            window: .last1Hour,
            windowStartMs: nowMs - 3_600_000,
            windowEndMs: nowMs,
            effectiveHours: 1.0,
            callCount: 0,
            totalTokens: 0,
            nonCacheTokens: 0,
            totalCostUsd: 0,
            tokensPerHour: 0,
            nonCacheTokensPerHour: 0,
            usdPerHour: 0,
            callsPerHour: 0
        )
        return PaidAccountRunwayEstimate(
            generatedAtMs: nowMs,
            requestedWindow: .auto,
            activeBurnRate: zeroRate,
            instant15mBurnRate: zeroRate,
            bindingPool: .gemini,
            bindingPoolUsdPerHour: 0,
            capacitySource: .priorEstimate,
            proFiveHourCapacityUsd: PaidAccountRunwayEngine.defaultProFiveHourUsd,
            proWeeklyCapacityUsd: PaidAccountRunwayEngine.defaultProWeeklyUsd,
            calibrationSpanHours: nil,
            calibrationWeeklyDrop: 0,
            calibrationFiveHourDrop: 0,
            calibrationConfidence: nil,
            pendingLocalDeductionUsd: 0,
            totalManagedAccounts: 0,
            eligiblePaidCount: 0,
            ignoredFreeCount: 0,
            ignoredUnknownCount: 0,
            unavailablePaidCount: 0,
            tierBreakdown: [],
            totalImmediateAvailableUsd: 0,
            totalShortPoolCapacityUsd: 0,
            totalWeeklyPoolCapacityUsd: 0,
            weeklyRegenUsdPerHour: 0,
            steadyStateLoadRatio: nil,
            stockRunwayHours: nil,
            continuousRunwayHours: nil,
            isSustainable: false,
            horizonHours: 720,
            estimatedExhaustedAtMs: nil,
            nextRecoveryAtMs: nil,
            bottleneck: .none,
            healthLevel: .unavailable,
            unavailableReason: "正在初始化账号与 Token 用量数据…",
            accountContributions: []
        )
    }
}

// MARK: - Paid Account Runway Engine

/// 基于已管理付费账号（自动忽略免费账号）与实时 Token 消耗速度的可用时长预估引擎。
/// 特性：
/// 1. 严格忽略免费/未识别/禁用/异常账号，按套餐档位倍率（0.5× / 1× / 5× / 10× / 20×）折算容量；
/// 2. 严格区分 Gemini 共享池与 Claude/3P 池，双池混用时分别独立推演并取先触顶的瓶颈池；
/// 3. 对当前活跃账号自动预扣「上次配额刷新后」的本地新增消费，消除刷新周期滞后；
/// 4. 输出不计重置的当前存量续航 + 含 5h/周自动重置的事件驱动连续可用时长（最长推演 30 天）。
public enum PaidAccountRunwayEngine {
    public static let defaultProFiveHourUsd: Double = 12.0
    public static let defaultProWeeklyUsd: Double = 48.0
    public static let horizonDays: Int = 30

    private static let usdEpsilon = 1e-6
    private static let hourMs: Int64 = 3_600_000
    private static let fiveHoursMs: Int64 = 5 * 3_600_000
    private static let sevenDaysMs: Int64 = 7 * 24 * 3_600_000
    private static let horizonMs: Int64 = Int64(horizonDays) * 24 * 3_600_000

    public static func estimate(
        accounts: [Account],
        calls: [TokenCallRecord],
        calibration: QuotaCalibrationResult? = nil,
        windowSelection: RunwayBurnRateWindow = .auto,
        currentAccountId: String? = nil,
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        calendar: Calendar = .current
    ) -> PaidAccountRunwayEstimate {
        // 1. Compute real-time burn rate snapshots (including per-pool rates)
        let instant15m = computeBurnRate(calls: calls, window: .last15Minutes, nowMs: nowMs, calendar: calendar)
        let activeRate: RunwayBurnRateSnapshot = {
            if windowSelection != .auto {
                return computeBurnRate(calls: calls, window: windowSelection, nowMs: nowMs, calendar: calendar)
            }
            let candidates: [RunwayBurnRateWindow] = [.last1Hour, .today, .last24Hours, .last7Days]
            for win in candidates {
                let snap = computeBurnRate(calls: calls, window: win, nowMs: nowMs, calendar: calendar)
                if snap.hasUsage && snap.usdPerHour > usdEpsilon {
                    return snap
                }
            }
            return computeBurnRate(calls: calls, window: .last1Hour, nowMs: nowMs, calendar: calendar)
        }()

        // 2. Pre-filter paid accounts once (strictly ignore free / unknown / disabled / forbidden / error)
        var ignoredFreeCount = 0
        var ignoredUnknownCount = 0
        var unavailablePaidCount = 0
        var paidEntries: [(account: Account, effectiveQuota: QuotaData, tier: NormalizedTier, multiplier: Double)] = []
        var tierCounts: [String: (count: Int, multiplier: Double, sortRank: Int)] = [:]

        for acc in accounts {
            let effQuota = acc.quota.map { QuotaProjection.effectiveAt($0, nowMs: nowMs) }
            let rawTier = effQuota?.subscriptionTier ?? acc.quota?.subscriptionTier ?? acc.quota?.tierId
            let tier = TierNormalizer.normalize(rawTier)

            switch tier.tierClass {
            case .free:
                ignoredFreeCount += 1
                continue
            case .unknown:
                ignoredUnknownCount += 1
                continue
            case .pro, .ultra:
                break
            }

            if acc.disabled || acc.pendingOAuth || acc.quotaError != nil {
                unavailablePaidCount += 1
                continue
            }
            guard let q = effQuota, !q.isForbidden else {
                unavailablePaidCount += 1
                continue
            }

            let multiplier = capacityMultiplier(for: tier)
            paidEntries.append((acc, q, tier, multiplier))

            var tc = tierCounts[tier.label] ?? (0, multiplier, tier.sortRank)
            tc.count += 1
            tierCounts[tier.label] = tc
        }

        let tierBreakdown = tierCounts
            .map { (key, val) in
                (rank: val.sortRank, summary: PaidAccountTierSummary(label: key, count: val.count, multiplier: val.multiplier))
            }
            .sorted { a, b in
                if a.rank != b.rank { return a.rank < b.rank }
                return a.summary.multiplier > b.summary.multiplier
            }
            .map(\.summary)

        let defaultBaseline = resolveCapacityBaseline(calibration: calibration, pool: activeRate.dominantPool)

        // Guard: no eligible paid accounts
        guard !paidEntries.isEmpty else {
            let reason: String
            if accounts.isEmpty {
                reason = "尚未添加任何账号"
            } else if ignoredFreeCount > 0 && unavailablePaidCount == 0 {
                reason = "当前仅检测到 \(ignoredFreeCount) 个免费账号（已按规则忽略），暂无可用付费账号"
            } else if unavailablePaidCount > 0 {
                reason = "已忽略 \(ignoredFreeCount) 个免费账号，其余 \(unavailablePaidCount) 个付费账号当前不可用（禁用/待授权/配额异常）"
            } else {
                reason = "暂无已识别套餐的可用付费账号，请先刷新账号配额"
            }
            return PaidAccountRunwayEstimate(
                generatedAtMs: nowMs,
                requestedWindow: windowSelection,
                activeBurnRate: activeRate,
                instant15mBurnRate: instant15m,
                bindingPool: activeRate.dominantPool,
                bindingPoolUsdPerHour: 0,
                capacitySource: defaultBaseline.source,
                proFiveHourCapacityUsd: defaultBaseline.proFiveHourUsd,
                proWeeklyCapacityUsd: defaultBaseline.proWeeklyUsd,
                calibrationSpanHours: defaultBaseline.spanHours,
                calibrationWeeklyDrop: defaultBaseline.weeklyDrop,
                calibrationFiveHourDrop: defaultBaseline.fiveHourDrop,
                calibrationConfidence: defaultBaseline.confidence,
                pendingLocalDeductionUsd: 0,
                totalManagedAccounts: accounts.count,
                eligiblePaidCount: 0,
                ignoredFreeCount: ignoredFreeCount,
                ignoredUnknownCount: ignoredUnknownCount,
                unavailablePaidCount: unavailablePaidCount,
                tierBreakdown: tierBreakdown,
                totalImmediateAvailableUsd: 0,
                totalShortPoolCapacityUsd: 0,
                totalWeeklyPoolCapacityUsd: 0,
                weeklyRegenUsdPerHour: 0,
                steadyStateLoadRatio: nil,
                stockRunwayHours: nil,
                continuousRunwayHours: nil,
                isSustainable: false,
                horizonHours: Double(horizonDays * 24),
                estimatedExhaustedAtMs: nil,
                nextRecoveryAtMs: nil,
                bottleneck: .none,
                healthLevel: .unavailable,
                unavailableReason: reason,
                accountContributions: []
            )
        }

        // Guard: no burn rate data in selected / fallback window
        guard activeRate.hasUsage, activeRate.usdPerHour > usdEpsilon else {
            let geminiPoolEval = buildPoolAccounts(
                paidEntries: paidEntries,
                pool: .gemini,
                baseline: defaultBaseline,
                calls: calls,
                currentAccountId: currentAccountId,
                nowMs: nowMs
            )
            let contributions = makeContributions(simAccounts: geminiPoolEval.accounts, usdPerHour: nil)
            let reason = windowSelection == .auto
                ? "近 7 天暂无有效 Token 消耗记录，开始对话或刷新扫描后自动计算可用时长"
                : "「\(windowSelection.label)」内暂无 Token 消耗记录，可切换其他速率窗口查看"
            return PaidAccountRunwayEstimate(
                generatedAtMs: nowMs,
                requestedWindow: windowSelection,
                activeBurnRate: activeRate,
                instant15mBurnRate: instant15m,
                bindingPool: .gemini,
                bindingPoolUsdPerHour: 0,
                capacitySource: defaultBaseline.source,
                proFiveHourCapacityUsd: defaultBaseline.proFiveHourUsd,
                proWeeklyCapacityUsd: defaultBaseline.proWeeklyUsd,
                calibrationSpanHours: defaultBaseline.spanHours,
                calibrationWeeklyDrop: defaultBaseline.weeklyDrop,
                calibrationFiveHourDrop: defaultBaseline.fiveHourDrop,
                calibrationConfidence: defaultBaseline.confidence,
                pendingLocalDeductionUsd: geminiPoolEval.totalPendingDeductionUsd,
                totalManagedAccounts: accounts.count,
                eligiblePaidCount: paidEntries.count,
                ignoredFreeCount: ignoredFreeCount,
                ignoredUnknownCount: ignoredUnknownCount,
                unavailablePaidCount: unavailablePaidCount,
                tierBreakdown: tierBreakdown,
                totalImmediateAvailableUsd: geminiPoolEval.totalImmediateAvail,
                totalShortPoolCapacityUsd: geminiPoolEval.totalShortCap,
                totalWeeklyPoolCapacityUsd: geminiPoolEval.totalWeeklyCap,
                weeklyRegenUsdPerHour: geminiPoolEval.totalWeeklyCap / 168.0,
                steadyStateLoadRatio: nil,
                stockRunwayHours: nil,
                continuousRunwayHours: nil,
                isSustainable: false,
                horizonHours: Double(horizonDays * 24),
                estimatedExhaustedAtMs: nil,
                nextRecoveryAtMs: nil,
                bottleneck: .none,
                healthLevel: .unavailable,
                unavailableReason: reason,
                accountContributions: contributions
            )
        }

        // 3. Evaluate each active pool independently (Gemini shared pool & Claude/3P pool)
        // If only Carbon/other models were used, fall back to Gemini pool with overall usdPerHour.
        var activePools: [(pool: RunwayQuotaPool, usdPerHour: Double)] = []
        if activeRate.geminiUsdPerHour > usdEpsilon {
            activePools.append((.gemini, activeRate.geminiUsdPerHour))
        }
        if activeRate.claudeUsdPerHour > usdEpsilon {
            activePools.append((.claude, activeRate.claudeUsdPerHour))
        }
        if activePools.isEmpty {
            activePools.append((.gemini, activeRate.usdPerHour))
        }

        struct PoolEvaluation {
            let pool: RunwayQuotaPool
            let usdPerHour: Double
            let baseline: CapacityBaseline
            let accounts: [SimAccount]
            let totalImmediateAvail: Double
            let totalShortCap: Double
            let totalWeeklyCap: Double
            let totalPendingDeductionUsd: Double
            let stockHours: Double
            let loadRatio: Double?
            let sim: SimResult
        }

        var evals: [PoolEvaluation] = []
        for item in activePools {
            let baseline = resolveCapacityBaseline(calibration: calibration, pool: item.pool)
            let built = buildPoolAccounts(
                paidEntries: paidEntries,
                pool: item.pool,
                baseline: baseline,
                calls: calls,
                currentAccountId: currentAccountId,
                nowMs: nowMs
            )
            let stockHours = built.totalImmediateAvail / item.usdPerHour
            let weeklyRegen = built.totalWeeklyCap / 168.0
            let loadRatio = weeklyRegen > usdEpsilon ? (item.usdPerHour / weeklyRegen) : nil
            let sim = simulateContinuousRunway(
                initialAccounts: built.accounts,
                usdPerHour: item.usdPerHour,
                nowMs: nowMs
            )
            evals.append(PoolEvaluation(
                pool: item.pool,
                usdPerHour: item.usdPerHour,
                baseline: baseline,
                accounts: built.accounts,
                totalImmediateAvail: built.totalImmediateAvail,
                totalShortCap: built.totalShortCap,
                totalWeeklyCap: built.totalWeeklyCap,
                totalPendingDeductionUsd: built.totalPendingDeductionUsd,
                stockHours: stockHours,
                loadRatio: loadRatio,
                sim: sim
            ))
        }

        // Pick the binding (most constrained) pool: shortest continuous runway first, then highest load ratio
        let chosen = evals.min { lhs, rhs in
            if lhs.sim.isSustainable != rhs.sim.isSustainable {
                return !lhs.sim.isSustainable
            }
            if !lhs.sim.isSustainable {
                return lhs.sim.continuousHours < rhs.sim.continuousHours
            }
            return (lhs.loadRatio ?? 0) > (rhs.loadRatio ?? 0)
        }!

        let contributions = makeContributions(simAccounts: chosen.accounts, usdPerHour: chosen.usdPerHour)
        let health: RunwayHealthLevel = {
            if chosen.sim.isSustainable { return .sustainable }
            let h = chosen.sim.continuousHours
            if h >= 48 { return .healthy }
            if h >= 8 { return .warning }
            return .critical
        }()

        return PaidAccountRunwayEstimate(
            generatedAtMs: nowMs,
            requestedWindow: windowSelection,
            activeBurnRate: activeRate,
            instant15mBurnRate: instant15m,
            bindingPool: chosen.pool,
            bindingPoolUsdPerHour: chosen.usdPerHour,
            capacitySource: chosen.baseline.source,
            proFiveHourCapacityUsd: chosen.baseline.proFiveHourUsd,
            proWeeklyCapacityUsd: chosen.baseline.proWeeklyUsd,
            calibrationSpanHours: chosen.baseline.spanHours,
            calibrationWeeklyDrop: chosen.baseline.weeklyDrop,
            calibrationFiveHourDrop: chosen.baseline.fiveHourDrop,
            calibrationConfidence: chosen.baseline.confidence,
            pendingLocalDeductionUsd: chosen.totalPendingDeductionUsd,
            totalManagedAccounts: accounts.count,
            eligiblePaidCount: paidEntries.count,
            ignoredFreeCount: ignoredFreeCount,
            ignoredUnknownCount: ignoredUnknownCount,
            unavailablePaidCount: unavailablePaidCount,
            tierBreakdown: tierBreakdown,
            totalImmediateAvailableUsd: chosen.totalImmediateAvail,
            totalShortPoolCapacityUsd: chosen.totalShortCap,
            totalWeeklyPoolCapacityUsd: chosen.totalWeeklyCap,
            weeklyRegenUsdPerHour: chosen.totalWeeklyCap / 168.0,
            steadyStateLoadRatio: chosen.loadRatio,
            stockRunwayHours: chosen.stockHours,
            continuousRunwayHours: chosen.sim.continuousHours,
            isSustainable: chosen.sim.isSustainable,
            horizonHours: Double(horizonDays * 24),
            estimatedExhaustedAtMs: chosen.sim.exhaustedAtMs,
            nextRecoveryAtMs: chosen.sim.nextRecoveryAtMs,
            bottleneck: chosen.sim.bottleneck,
            healthLevel: health,
            unavailableReason: nil,
            accountContributions: contributions
        )
    }

    // MARK: - Pool Classification & Burn Rate Calculation

    public static func quotaPool(for modelId: String) -> RunwayQuotaPool? {
        let lower = modelId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.hasPrefix("claude-") || lower == "gpt-oss-120b-medium" || lower.hasPrefix("3p") {
            return .claude
        }
        if (lower.hasPrefix("gemini-") || lower.contains("orchestrator")) && !lower.contains("carbon") {
            return .gemini
        }
        return nil
    }

    public static func computeBurnRate(
        calls: [TokenCallRecord],
        window: RunwayBurnRateWindow,
        nowMs: Int64,
        calendar: Calendar = .current
    ) -> RunwayBurnRateSnapshot {
        let resolvedWindow: RunwayBurnRateWindow = (window == .auto) ? .last1Hour : window
        let windowStartMs: Int64
        let effectiveHours: Double

        switch resolvedWindow {
        case .last15Minutes:
            windowStartMs = nowMs - 15 * 60 * 1000
            effectiveHours = 0.25
        case .last1Hour, .auto:
            windowStartMs = nowMs - hourMs
            effectiveHours = 1.0
        case .today:
            let todayStart = calendar.startOfDay(for: Date(timeIntervalSince1970: Double(nowMs) / 1000.0))
            windowStartMs = Int64(todayStart.timeIntervalSince1970 * 1000)
            let elapsedHours = Double(max(0, nowMs - windowStartMs)) / Double(hourMs)
            effectiveHours = max(0.25, elapsedHours)
        case .last24Hours:
            windowStartMs = nowMs - 24 * hourMs
            effectiveHours = 24.0
        case .last7Days:
            windowStartMs = nowMs - sevenDaysMs
            effectiveHours = 168.0
        }

        let upperBoundMs = nowMs + 60_000
        var count = 0
        var totalTok: UInt64 = 0
        var nonCacheTok: UInt64 = 0
        var totalUsd = 0.0
        var geminiUsd = 0.0
        var claudeUsd = 0.0

        for call in calls {
            guard call.timestampMs >= windowStartMs && call.timestampMs <= upperBoundMs else { continue }
            count += 1
            let exact = call.exact
            totalTok &+= exact.totalTokens
            nonCacheTok &+= (exact.inputTokens &+ exact.outputTokens &+ exact.thinkingTokens)
            let callCost: Double
            if call.costUsd > 0 {
                callCost = call.costUsd
            } else if exact.totalTokens > 0 {
                callCost = TokenPricing.calculateCost(totals: exact, modelId: call.modelId, timestampMs: call.timestampMs).costUsd
            } else {
                callCost = 0
            }
            totalUsd += callCost
            switch quotaPool(for: call.modelId) {
            case .gemini:
                geminiUsd += callCost
            case .claude:
                claudeUsd += callCost
            case nil:
                break
            }
        }

        return RunwayBurnRateSnapshot(
            window: resolvedWindow,
            windowStartMs: windowStartMs,
            windowEndMs: nowMs,
            effectiveHours: effectiveHours,
            callCount: count,
            totalTokens: totalTok,
            nonCacheTokens: nonCacheTok,
            totalCostUsd: totalUsd,
            tokensPerHour: Double(totalTok) / effectiveHours,
            nonCacheTokensPerHour: Double(nonCacheTok) / effectiveHours,
            usdPerHour: totalUsd / effectiveHours,
            callsPerHour: Double(count) / effectiveHours,
            geminiUsdPerHour: geminiUsd / effectiveHours,
            claudeUsdPerHour: claudeUsd / effectiveHours
        )
    }

    // MARK: - Tier Capacity & Pool Account Construction

    public static func capacityMultiplier(for tier: NormalizedTier) -> Double {
        let upper = tier.label.uppercased()
        switch tier.tierClass {
        case .ultra:
            if upper.contains("20X") { return 20.0 }
            if upper.contains("5X") { return 5.0 }
            return 10.0
        case .pro:
            if tier.isPlus { return 0.5 }
            return 1.0
        case .free, .unknown:
            return 0.0
        }
    }

    private struct CapacityBaseline {
        let source: RunwayCapacitySource
        let proFiveHourUsd: Double
        let proWeeklyUsd: Double
        let spanHours: Double?
        let weeklyDrop: Double
        let fiveHourDrop: Double
        let confidence: String?
    }

    private static func resolveCapacityBaseline(
        calibration: QuotaCalibrationResult?,
        pool: RunwayQuotaPool
    ) -> CapacityBaseline {
        if let cal = calibration, !cal.crossAccountContaminated {
            let span: Double? = cal.calibrationSpanHours > 0 ? cal.calibrationSpanHours : nil
            if pool == .claude,
               (cal.thirdPartyWeeklyDrop >= 5 || cal.thirdPartyFiveHourDrop >= 10),
               let wkUsd = cal.bestThirdPartyWeeklyUsd,
               wkUsd.isFinite,
               wkUsd >= 5.0 && wkUsd <= 2500.0 {
                let raw5h = cal.bestThirdPartyFiveHourUsd ?? (wkUsd / 4.0)
                let clamped5h = min(wkUsd, max(wkUsd * 0.1, raw5h))
                return CapacityBaseline(
                    source: .calibrated,
                    proFiveHourUsd: clamped5h,
                    proWeeklyUsd: wkUsd,
                    spanHours: span,
                    weeklyDrop: cal.thirdPartyWeeklyDrop,
                    fiveHourDrop: cal.thirdPartyFiveHourDrop,
                    confidence: cal.confidence
                )
            }

            if (cal.weeklyDrop >= 5 || cal.fiveHourDrop >= 10),
               let wkUsd = cal.bestWeeklyUsd,
               wkUsd.isFinite,
               wkUsd >= 5.0 && wkUsd <= 2500.0 {
                let raw5h = cal.bestFiveHourUsd ?? (wkUsd / 4.0)
                let clamped5h = min(wkUsd, max(wkUsd * 0.1, raw5h))
                return CapacityBaseline(
                    source: .calibrated,
                    proFiveHourUsd: clamped5h,
                    proWeeklyUsd: wkUsd,
                    spanHours: span,
                    weeklyDrop: cal.weeklyDrop,
                    fiveHourDrop: cal.fiveHourDrop,
                    confidence: cal.confidence
                )
            }
        }
        return CapacityBaseline(
            source: .priorEstimate,
            proFiveHourUsd: defaultProFiveHourUsd,
            proWeeklyUsd: defaultProWeeklyUsd,
            spanHours: nil,
            weeklyDrop: 0,
            fiveHourDrop: 0,
            confidence: nil
        )
    }

    private struct BuiltPool {
        let accounts: [SimAccount]
        let totalImmediateAvail: Double
        let totalShortCap: Double
        let totalWeeklyCap: Double
        let totalPendingDeductionUsd: Double
    }

    private static func buildPoolAccounts(
        paidEntries: [(account: Account, effectiveQuota: QuotaData, tier: NormalizedTier, multiplier: Double)],
        pool: RunwayQuotaPool,
        baseline: CapacityBaseline,
        calls: [TokenCallRecord],
        currentAccountId: String?,
        nowMs: Int64
    ) -> BuiltPool {
        var simAccounts: [SimAccount] = []
        var totalPendingDeduction = 0.0

        for entry in paidEntries {
            let acc = entry.account
            let q = entry.effectiveQuota
            let extracted = extractQuotaWindows(from: q, pool: pool, nowMs: nowMs)

            let shortCap = baseline.proFiveHourUsd * entry.multiplier
            let weeklyCap = baseline.proWeeklyUsd * entry.multiplier
            var shortRem = extracted.shortFraction * shortCap
            var weeklyRem = extracted.hasWeeklyWindow ? (extracted.weeklyFraction * weeklyCap) : weeklyCap
            var pendingDeduction = 0.0

            // Apply local unreported spend deduction for the currently active account since its last quota refresh
            if let curId = currentAccountId, acc.id == curId {
                let updatedSec = q.quotaSummaryUpdatedAt ?? q.lastUpdated
                let updatedMs = updatedSec > 10_000_000_000 ? updatedSec : (updatedSec * 1000)
                if updatedMs > 0 && updatedMs < nowMs && (nowMs - updatedMs) <= fiveHoursMs {
                    let unreported = computeUnreportedSpendUsd(calls: calls, pool: pool, afterMs: updatedMs, nowMs: nowMs)
                    if unreported > usdEpsilon {
                        let preAvail = extracted.hasWeeklyWindow ? min(shortRem, weeklyRem) : shortRem
                        pendingDeduction = min(preAvail, unreported)
                        shortRem = max(0, shortRem - unreported)
                        if extracted.hasWeeklyWindow {
                            weeklyRem = max(0, weeklyRem - unreported)
                        }
                        totalPendingDeduction += pendingDeduction
                    }
                }
            }

            let adjShortFrac = shortCap > usdEpsilon ? max(0.0, min(1.0, shortRem / shortCap)) : extracted.shortFraction
            let adjWeeklyFrac = (extracted.hasWeeklyWindow && weeklyCap > usdEpsilon)
                ? max(0.0, min(1.0, weeklyRem / weeklyCap))
                : extracted.weeklyFraction
            let immediateAvail = extracted.hasWeeklyWindow ? min(shortRem, weeklyRem) : shortRem

            simAccounts.append(SimAccount(
                accountId: acc.id,
                email: acc.email,
                tierLabel: entry.tier.label,
                tierClass: entry.tier.tierClass,
                tierSortRank: entry.tier.sortRank,
                multiplier: entry.multiplier,
                shortFraction: adjShortFrac,
                weeklyFraction: adjWeeklyFrac,
                hasWeeklyWindow: extracted.hasWeeklyWindow,
                shortRem: shortRem,
                shortCap: shortCap,
                shortResetAt: extracted.shortResetAtMs,
                weeklyRem: weeklyRem,
                weeklyCap: weeklyCap,
                weeklyResetAt: extracted.weeklyResetAtMs,
                initialImmediateAvail: immediateAvail,
                pendingLocalDeductionUsd: pendingDeduction,
                isWeeklyBlockedNow: extracted.hasWeeklyWindow && adjWeeklyFrac <= 0.0001
            ))
        }

        let totalImmediateAvail = simAccounts.reduce(0.0) { $0 + $1.initialImmediateAvail }
        let totalShortCap = simAccounts.reduce(0.0) { $0 + $1.shortCap }
        let totalWeeklyCap = simAccounts.reduce(0.0) { $0 + $1.weeklyCap }
        return BuiltPool(
            accounts: simAccounts,
            totalImmediateAvail: totalImmediateAvail,
            totalShortCap: totalShortCap,
            totalWeeklyCap: totalWeeklyCap,
            totalPendingDeductionUsd: totalPendingDeduction
        )
    }

    private static func computeUnreportedSpendUsd(
        calls: [TokenCallRecord],
        pool: RunwayQuotaPool,
        afterMs: Int64,
        nowMs: Int64
    ) -> Double {
        let upper = nowMs + 60_000
        var sum = 0.0
        for call in calls {
            guard call.timestampMs > afterMs && call.timestampMs <= upper else { continue }
            guard quotaPool(for: call.modelId) == pool else { continue }
            if call.costUsd > 0 {
                sum += call.costUsd
            } else if call.exact.totalTokens > 0 {
                sum += TokenPricing.calculateCost(totals: call.exact, modelId: call.modelId, timestampMs: call.timestampMs).costUsd
            }
        }
        return sum
    }

    private static func makeContributions(
        simAccounts: [SimAccount],
        usdPerHour: Double?
    ) -> [PaidAccountRunwayContribution] {
        simAccounts
            .sorted { a, b in
                if a.tierSortRank != b.tierSortRank { return a.tierSortRank < b.tierSortRank }
                if abs(a.initialImmediateAvail - b.initialImmediateAvail) > usdEpsilon {
                    return a.initialImmediateAvail > b.initialImmediateAvail
                }
                return a.email.localizedCaseInsensitiveCompare(b.email) == .orderedAscending
            }
            .map { s in
                let stockHours: Double?
                if let rate = usdPerHour, rate > usdEpsilon {
                    stockHours = s.initialImmediateAvail / rate
                } else {
                    stockHours = nil
                }
                return PaidAccountRunwayContribution(
                    accountId: s.accountId,
                    email: s.email,
                    tierLabel: s.tierLabel,
                    tierClass: s.tierClass,
                    capacityMultiplier: s.multiplier,
                    shortFraction: s.shortFraction,
                    weeklyFraction: s.weeklyFraction,
                    hasWeeklyWindow: s.hasWeeklyWindow,
                    shortResetAtMs: s.shortResetAt,
                    weeklyResetAtMs: s.weeklyResetAt,
                    shortCapacityUsd: s.shortCap,
                    weeklyCapacityUsd: s.weeklyCap,
                    immediateAvailableUsd: s.initialImmediateAvail,
                    pendingLocalDeductionUsd: s.pendingLocalDeductionUsd,
                    stockRunwayHours: stockHours,
                    isExhaustedNow: s.initialImmediateAvail <= usdEpsilon,
                    isWeeklyBlockedNow: s.isWeeklyBlockedNow
                )
            }
    }

    private struct ExtractedQuota {
        let shortFraction: Double
        let shortResetAtMs: Int64?
        let weeklyFraction: Double
        let weeklyResetAtMs: Int64?
        let hasWeeklyWindow: Bool
    }

    private static func extractQuotaWindows(from q: QuotaData, pool: RunwayQuotaPool, nowMs: Int64) -> ExtractedQuota {
        let summaryWindows = (q.quotaSummaryGroups ?? []).flatMap(\.windows)
            .filter { !ModelGroupSettings.isRetiredModel($0.id) }

        func parseFutureReset(_ raw: String) -> Int64? {
            guard let ms = QuotaProjection.parseRFC3339Ms(raw), ms > nowMs else { return nil }
            return ms
        }

        func fraction(of w: QuotaSummaryWindow) -> Double {
            if w.summaryExhausted == true { return 0.0 }
            return max(0.0, min(1.0, Double(w.percentage) / 100.0))
        }

        func isWeekly(_ w: QuotaSummaryWindow) -> Bool {
            let p = w.period.lowercased()
            let id = w.id.lowercased()
            return p.contains("week") || p == "7d" || id.contains("weekly")
        }

        func matchesPool(_ id: String) -> Bool {
            let l = id.lowercased()
            switch pool {
            case .gemini:
                return l.contains("gemini") && !l.contains("carbon")
            case .claude:
                return l.contains("claude") || l.hasPrefix("3p") || l.contains("3p-") || l.contains("3p:")
            }
        }

        if !summaryWindows.isEmpty {
            let weeklyWins = summaryWindows.filter(isWeekly)
            let shortWins = summaryWindows.filter { !isWeekly($0) }

            let chosenShort: QuotaSummaryWindow? = {
                switch pool {
                case .gemini:
                    return shortWins.first { let id = $0.id.lowercased(); return id == "gemini:5h" || id == "gemini-5h" }
                        ?? shortWins.first { matchesPool($0.id) }
                        ?? shortWins.first
                case .claude:
                    return shortWins.first { let id = $0.id.lowercased(); return id == "claude:5h" || id == "3p-5h" || id == "3p:5h" }
                        ?? shortWins.first { matchesPool($0.id) }
                        ?? shortWins.first
                }
            }()

            let chosenWeekly: QuotaSummaryWindow? = {
                switch pool {
                case .gemini:
                    return weeklyWins.first { let id = $0.id.lowercased(); return id == "gemini:weekly" || id == "gemini-weekly" }
                        ?? weeklyWins.first { matchesPool($0.id) }
                        ?? weeklyWins.first
                case .claude:
                    return weeklyWins.first { let id = $0.id.lowercased(); return id == "claude:weekly" || id == "3p-weekly" || id == "3p:weekly" }
                        ?? weeklyWins.first { matchesPool($0.id) }
                        ?? weeklyWins.first
                }
            }()

            let sFrac: Double
            let sReset: Int64?
            if let sw = chosenShort {
                sFrac = fraction(of: sw)
                sReset = parseFutureReset(sw.resetTime)
            } else if !shortWins.isEmpty {
                sFrac = shortWins.map(fraction(of:)).reduce(0, +) / Double(shortWins.count)
                sReset = shortWins.compactMap { parseFutureReset($0.resetTime) }.min()
            } else if let wk = chosenWeekly {
                sFrac = fraction(of: wk)
                sReset = parseFutureReset(wk.resetTime)
            } else {
                sFrac = 1.0
                sReset = nil
            }

            if let wk = chosenWeekly {
                return ExtractedQuota(
                    shortFraction: sFrac,
                    shortResetAtMs: sReset,
                    weeklyFraction: fraction(of: wk),
                    weeklyResetAtMs: parseFutureReset(wk.resetTime),
                    hasWeeklyWindow: true
                )
            }
            return ExtractedQuota(
                shortFraction: sFrac,
                shortResetAtMs: sReset,
                weeklyFraction: 1.0,
                weeklyResetAtMs: nil,
                hasWeeklyWindow: false
            )
        }

        // Fallback to raw model list
        let activeModels = q.models.filter { !ModelGroupSettings.isRetiredModel($0.name) }
        guard !activeModels.isEmpty else {
            return ExtractedQuota(shortFraction: 1.0, shortResetAtMs: nil, weeklyFraction: 1.0, weeklyResetAtMs: nil, hasWeeklyWindow: false)
        }
        let poolModels = activeModels.filter { matchesPool($0.name) }
        let targetModels = poolModels.isEmpty ? activeModels : poolModels
        let weeklyModels = targetModels.filter { $0.name.lowercased().contains("weekly") }
        let shortModels = targetModels.filter { !$0.name.lowercased().contains("weekly") }

        let shortFrac: Double
        let shortReset: Int64?
        if !shortModels.isEmpty {
            let fracs = shortModels.map { ($0.summaryExhausted == true) ? 0.0 : Double($0.percentage) / 100.0 }
            shortFrac = fracs.reduce(0, +) / Double(shortModels.count)
            shortReset = shortModels.compactMap { parseFutureReset($0.resetTime) }.min()
        } else {
            let fracs = weeklyModels.map { ($0.summaryExhausted == true) ? 0.0 : Double($0.percentage) / 100.0 }
            shortFrac = fracs.reduce(0, +) / Double(max(1, fracs.count))
            shortReset = weeklyModels.compactMap { parseFutureReset($0.resetTime) }.min()
        }

        if !weeklyModels.isEmpty {
            let fracs = weeklyModels.map { ($0.summaryExhausted == true) ? 0.0 : Double($0.percentage) / 100.0 }
            let wkFrac = fracs.reduce(0, +) / Double(fracs.count)
            let wkReset = weeklyModels.compactMap { parseFutureReset($0.resetTime) }.min()
            return ExtractedQuota(
                shortFraction: shortFrac,
                shortResetAtMs: shortReset,
                weeklyFraction: wkFrac,
                weeklyResetAtMs: wkReset,
                hasWeeklyWindow: true
            )
        }

        return ExtractedQuota(
            shortFraction: shortFrac,
            shortResetAtMs: shortReset,
            weeklyFraction: 1.0,
            weeklyResetAtMs: nil,
            hasWeeklyWindow: false
        )
    }

    // MARK: - Event-Driven Continuous Runway Simulation

    private struct SimAccount {
        let accountId: String
        let email: String
        let tierLabel: String
        let tierClass: NormalizedTierClass
        let tierSortRank: Int
        let multiplier: Double
        let shortFraction: Double
        let weeklyFraction: Double
        let hasWeeklyWindow: Bool
        var shortRem: Double
        let shortCap: Double
        var shortResetAt: Int64?
        var weeklyRem: Double
        let weeklyCap: Double
        var weeklyResetAt: Int64?
        let initialImmediateAvail: Double
        let pendingLocalDeductionUsd: Double
        let isWeeklyBlockedNow: Bool

        var availableNow: Double {
            hasWeeklyWindow ? min(shortRem, weeklyRem) : shortRem
        }

        func nextBindingReset() -> Int64 {
            if !hasWeeklyWindow {
                return shortResetAt ?? Int64.max
            }
            if weeklyRem < shortRem - usdEpsilon {
                return weeklyResetAt ?? Int64.max
            } else if abs(weeklyRem - shortRem) <= usdEpsilon {
                return min(weeklyResetAt ?? Int64.max, shortResetAt ?? Int64.max)
            } else {
                return shortResetAt ?? Int64.max
            }
        }
    }

    private struct SimResult {
        let continuousHours: Double
        let isSustainable: Bool
        let exhaustedAtMs: Int64?
        let nextRecoveryAtMs: Int64?
        let bottleneck: RunwayBottleneck
    }

    private static func simulateContinuousRunway(
        initialAccounts: [SimAccount],
        usdPerHour: Double,
        nowMs: Int64
    ) -> SimResult {
        var accs = initialAccounts
        let horizonEndMs = nowMs + horizonMs
        let usdPerMs = usdPerHour / Double(hourMs)
        var cursor = nowMs
        var iterations = 0
        let maxIterations = 4096

        while cursor < horizonEndMs && iterations < maxIterations {
            iterations += 1

            // 1. Apply any resets occurring at or before cursor
            for i in accs.indices {
                if let sr = accs[i].shortResetAt, sr <= cursor {
                    accs[i].shortRem = accs[i].shortCap
                    accs[i].shortResetAt = nil
                }
                if accs[i].hasWeeklyWindow, let wr = accs[i].weeklyResetAt, wr <= cursor {
                    accs[i].weeklyRem = accs[i].weeklyCap
                    accs[i].weeklyResetAt = nil
                }
            }

            // 2. Determine next upcoming reset event timestamp (bounded by horizonEndMs)
            var nextEventMs = horizonEndMs
            for a in accs {
                if let sr = a.shortResetAt, sr > cursor, sr < nextEventMs {
                    nextEventMs = sr
                }
                if a.hasWeeklyWindow, let wr = a.weeklyResetAt, wr > cursor, wr < nextEventMs {
                    nextEventMs = wr
                }
            }

            // 3. Total available USD right now across all paid accounts
            let totalAvail = accs.reduce(0.0) { $0 + max(0.0, $1.availableNow) }
            if totalAvail <= usdEpsilon {
                let bottleneck = classifyBottleneck(accs)
                let nextRecovery = findNextRecoveryMs(accs, afterMs: cursor)
                return SimResult(
                    continuousHours: Double(max(0, cursor - nowMs)) / Double(hourMs),
                    isSustainable: false,
                    exhaustedAtMs: cursor,
                    nextRecoveryAtMs: nextRecovery,
                    bottleneck: bottleneck
                )
            }

            // 4. Consume along [cursor, effectiveNextEventMs] one account at a time (EDF)
            var effectiveNextEventMs = nextEventMs
            if effectiveNextEventMs <= cursor {
                cursor = effectiveNextEventMs
                continue
            }

            var order = Array(accs.indices)
            order.sort { lhs, rhs in
                let la = accs[lhs].nextBindingReset()
                let ra = accs[rhs].nextBindingReset()
                if la != ra { return la < ra }
                return accs[lhs].accountId < accs[rhs].accountId
            }

            var localCursor = cursor

            for idx in order {
                if localCursor >= effectiveNextEventMs { break }
                let avail = accs[idx].availableNow
                if avail <= usdEpsilon { continue }

                if accs[idx].shortResetAt == nil {
                    let sr = localCursor + fiveHoursMs
                    accs[idx].shortResetAt = sr
                    if sr < effectiveNextEventMs { effectiveNextEventMs = sr }
                }
                if accs[idx].hasWeeklyWindow && accs[idx].weeklyResetAt == nil {
                    let wr = localCursor + sevenDaysMs
                    accs[idx].weeklyResetAt = wr
                    if wr < effectiveNextEventMs { effectiveNextEventMs = wr }
                }

                let remainingSegDemand = Double(effectiveNextEventMs - localCursor) * usdPerMs
                if remainingSegDemand <= usdEpsilon {
                    localCursor = effectiveNextEventMs
                    break
                }

                let take = min(remainingSegDemand, avail)
                accs[idx].shortRem = max(0, accs[idx].shortRem - take)
                if accs[idx].hasWeeklyWindow {
                    accs[idx].weeklyRem = max(0, accs[idx].weeklyRem - take)
                }

                if take + usdEpsilon >= remainingSegDemand {
                    localCursor = effectiveNextEventMs
                    break
                } else {
                    let advancedMs = Int64((take / usdPerMs).rounded())
                    localCursor = min(effectiveNextEventMs, localCursor + max(0, advancedMs))
                }
            }

            if localCursor < effectiveNextEventMs {
                let exhaustedAt = localCursor
                let bottleneck = classifyBottleneck(accs)
                let nextRecovery = findNextRecoveryMs(accs, afterMs: exhaustedAt)
                return SimResult(
                    continuousHours: Double(max(0, exhaustedAt - nowMs)) / Double(hourMs),
                    isSustainable: false,
                    exhaustedAtMs: exhaustedAt,
                    nextRecoveryAtMs: nextRecovery,
                    bottleneck: bottleneck
                )
            }

            cursor = effectiveNextEventMs
        }

        return SimResult(
            continuousHours: Double(horizonDays * 24),
            isSustainable: true,
            exhaustedAtMs: nil,
            nextRecoveryAtMs: nil,
            bottleneck: .none
        )
    }

    private static func classifyBottleneck(_ accs: [SimAccount]) -> RunwayBottleneck {
        var weeklyBlocked = 0
        var shortBlockedOnly = 0
        for a in accs {
            if a.hasWeeklyWindow && a.weeklyRem <= usdEpsilon {
                weeklyBlocked += 1
            } else if a.shortRem <= usdEpsilon {
                shortBlockedOnly += 1
            }
        }
        if weeklyBlocked > 0 && shortBlockedOnly == 0 {
            return .weeklyExhausted
        }
        if shortBlockedOnly > 0 && weeklyBlocked == 0 {
            return .fiveHourRateLimited
        }
        if weeklyBlocked > 0 && shortBlockedOnly > 0 {
            return .mixed
        }
        return .fiveHourRateLimited
    }

    private static func findNextRecoveryMs(_ accs: [SimAccount], afterMs: Int64) -> Int64? {
        var earliest: Int64? = nil
        for a in accs {
            let candidate: Int64?
            if a.hasWeeklyWindow && a.weeklyRem <= usdEpsilon {
                if let wr = a.weeklyResetAt, wr > afterMs {
                    candidate = wr
                } else {
                    candidate = nil
                }
            } else {
                if let sr = a.shortResetAt, sr > afterMs {
                    candidate = sr
                } else {
                    candidate = nil
                }
            }
            if let c = candidate {
                earliest = min(earliest ?? Int64.max, c)
            }
        }
        return earliest
    }
}
