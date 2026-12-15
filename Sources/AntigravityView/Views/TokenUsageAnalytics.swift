import AntigravityCore
import Foundation

// MARK: - Filter & Metric Enums

enum TokenTimeRange: String, CaseIterable, Identifiable, Sendable {
    case all = "all"
    case today = "today"
    case last7Days = "7d"
    case last30Days = "30d"
    case last90Days = "90d"
    case last365Days = "365d"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .all: return "全部"
        case .today: return "今天"
        case .last7Days: return "近 7 天"
        case .last30Days: return "近 30 天"
        case .last90Days: return "近 90 天"
        case .last365Days: return "近 365 天"
        }
    }

    func startTimestampMs(now: Date = Date(), calendar: Calendar = .current) -> Int64? {
        switch self {
        case .all:
            return nil
        case .today:
            return Int64(calendar.startOfDay(for: now).timeIntervalSince1970 * 1000)
        case .last7Days:
            let start = calendar.date(byAdding: .day, value: -6, to: calendar.startOfDay(for: now)) ?? now
            return Int64(start.timeIntervalSince1970 * 1000)
        case .last30Days:
            let start = calendar.date(byAdding: .day, value: -29, to: calendar.startOfDay(for: now)) ?? now
            return Int64(start.timeIntervalSince1970 * 1000)
        case .last90Days:
            let start = calendar.date(byAdding: .day, value: -89, to: calendar.startOfDay(for: now)) ?? now
            return Int64(start.timeIntervalSince1970 * 1000)
        case .last365Days:
            let start = calendar.date(byAdding: .day, value: -364, to: calendar.startOfDay(for: now)) ?? now
            return Int64(start.timeIntervalSince1970 * 1000)
        }
    }
}

enum TokenSessionTypeFilter: String, CaseIterable, Identifiable, Sendable {
    case all = "all"
    case main = "main"
    case subagent = "subagent"
    case other = "other"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .all: return "全部类型"
        case .main: return "主会话"
        case .subagent: return "Subagent"
        case .other: return "其他"
        }
    }

    func matches(_ type: ConversationSessionType) -> Bool {
        switch self {
        case .all: return true
        case .main: return type == .main
        case .subagent: return type == .subagent
        case .other: return type == .other
        }
    }
}

enum TokenTrendMetric: String, CaseIterable, Identifiable, Sendable {
    case total = "total"
    case input = "input"
    case thinking = "thinking"
    case output = "output"
    case cache = "cache"
    case calls = "calls"
    case cacheHitRate = "cache_hit_rate"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .total: return "全部 Token"
        case .input: return "输入 Token"
        case .thinking: return "思考 Token"
        case .output: return "输出 Token"
        case .cache: return "缓存 Token"
        case .calls: return "调用次数"
        case .cacheHitRate: return "缓存命中率"
        }
    }
}

struct TokenUsageFilterState: Equatable, Sendable {
    var timeRange: TokenTimeRange = .today
    var sessionType: TokenSessionTypeFilter = .all
    var modelId: String? = nil
    var workspaceName: String? = nil
    var includeCache: Bool = true
    var searchText: String = ""

    var isDefault: Bool {
        timeRange == .today
            && sessionType == .all
            && modelId == nil
            && workspaceName == nil
            && includeCache == true
            && searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}

// MARK: - Aggregated Report Models

struct DailyTrendPoint: Identifiable, Equatable, Sendable {
    let id: String // yyyy-MM-dd
    let date: Date
    let shortDateLabel: String // MM-dd
    let totalTokens: UInt64
    let inputTokens: UInt64
    let thinkingTokens: UInt64
    let outputTokens: UInt64
    let cacheTokens: UInt64
    let cacheReadTokens: UInt64
    let callCount: Int

    var cacheHitRate: Double {
        let denom = inputTokens &+ cacheReadTokens
        guard denom > 0 else { return 0 }
        return Double(cacheReadTokens) / Double(denom)
    }

    func value(for metric: TokenTrendMetric, includeCache: Bool) -> Double {
        switch metric {
        case .total:
            return Double(includeCache ? totalTokens : (inputTokens &+ thinkingTokens &+ outputTokens))
        case .input:
            return Double(inputTokens)
        case .thinking:
            return Double(thinkingTokens)
        case .output:
            return Double(outputTokens)
        case .cache:
            return Double(cacheTokens)
        case .calls:
            return Double(callCount)
        case .cacheHitRate:
            return cacheHitRate * 100.0
        }
    }

    func formattedValue(for metric: TokenTrendMetric, includeCache: Bool) -> String {
        switch metric {
        case .total:
            let v = includeCache ? totalTokens : (inputTokens &+ thinkingTokens &+ outputTokens)
            return TokenUsageFormatter.compactChinese(v)
        case .input:
            return TokenUsageFormatter.compactChinese(inputTokens)
        case .thinking:
            return TokenUsageFormatter.compactChinese(thinkingTokens)
        case .output:
            return TokenUsageFormatter.compactChinese(outputTokens)
        case .cache:
            return TokenUsageFormatter.compactChinese(cacheTokens)
        case .calls:
            return TokenUsageFormatter.groupedInt(UInt64(max(0, callCount)))
        case .cacheHitRate:
            return TokenUsageFormatter.percent(cacheHitRate)
        }
    }
}

struct HeatmapDayCell: Identifiable, Equatable, Sendable {
    let id: String // yyyy-MM-dd
    let date: Date
    let weekIndex: Int // 0...52
    let weekdayIndex: Int // 0 = Mon ... 6 = Sun
    let totalTokens: UInt64
    let callCount: Int
    let level: Int // 0...4
    let isToday: Bool
}

struct ModelDistributionRow: Identifiable, Equatable, Sendable {
    var id: String { modelId }
    let modelId: String
    let displayName: String
    let providerName: String
    let callCount: Int
    let inputTokens: UInt64
    let thinkingTokens: UInt64
    let outputTokens: UInt64
    let cacheTokens: UInt64
    let totalTokens: UInt64
    let costUsd: Double
    let share: Double
}

struct WorkspaceDistributionRow: Identifiable, Equatable, Sendable {
    var id: String { workspaceName }
    let workspaceName: String
    let workspacePath: String
    let conversationCount: Int
    let callCount: Int
    let inputTokens: UInt64
    let thinkingTokens: UInt64
    let outputTokens: UInt64
    let cacheTokens: UInt64
    let totalTokens: UInt64
}

struct SessionTypeDistributionRow: Identifiable, Equatable, Sendable {
    var id: String { sessionType.rawValue }
    let sessionType: ConversationSessionType
    let conversationCount: Int
    let callCount: Int
    let inputTokens: UInt64
    let thinkingTokens: UInt64
    let outputTokens: UInt64
    let cacheTokens: UInt64
    let totalTokens: UInt64
    let share: Double
}

struct ConversationDetailRow: Identifiable, Equatable, Sendable {
    let id: String
    let title: String
    let sessionType: ConversationSessionType
    let sourceKind: String
    let workspaceName: String
    let workspacePath: String
    let primaryModelId: String
    let primaryModelDisplayName: String
    let lastModifiedMs: Int64
    let callCount: Int
    let inputTokens: UInt64
    let thinkingTokens: UInt64
    let outputTokens: UInt64
    let cacheTokens: UInt64
    let totalTokens: UInt64
    let costUsd: Double
    let isEmptyCalls: Bool
}

struct TokenUsageReport: Equatable, Sendable {
    let revision: UInt64
    let totalTokens: UInt64
    let allExactTotalTokens: UInt64
    let inputTokens: UInt64
    let thinkingTokens: UInt64
    let outputTokens: UInt64
    let cacheReadTokens: UInt64
    let cacheWriteTokens: UInt64
    let cacheTokens: UInt64
    let nonCacheTokens: UInt64
    let estimatedOutputTokens: UInt64
    let conversationCount: Int
    let callCount: Int
    let avgTokensPerCall: UInt64
    let cacheHitRate: Double
    let totalCostUsd: Double
    let cacheSavingsUsd: Double

    let dailyTrend: [DailyTrendPoint]
    let filteredCalls: [TokenCallRecord]
    let heatmap365: [HeatmapDayCell]
    let heatmapStartDate: String
    let heatmapEndDate: String
    let modelRows: [ModelDistributionRow]
    let workspaceRows: [WorkspaceDistributionRow]
    let sessionTypeRows: [SessionTypeDistributionRow]
    let conversationRows: [ConversationDetailRow]

    let availableModels: [String]
    let availableWorkspaces: [String]

    static func == (lhs: TokenUsageReport, rhs: TokenUsageReport) -> Bool {
        lhs.revision == rhs.revision
    }

    static let empty = TokenUsageReport(
        revision: 0,
        totalTokens: 0,
        allExactTotalTokens: 0,
        inputTokens: 0,
        thinkingTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        cacheTokens: 0,
        nonCacheTokens: 0,
        estimatedOutputTokens: 0,
        conversationCount: 0,
        callCount: 0,
        avgTokensPerCall: 0,
        cacheHitRate: 0,
        totalCostUsd: 0,
        cacheSavingsUsd: 0,
        dailyTrend: [],
        filteredCalls: [],
        heatmap365: [],
        heatmapStartDate: "",
        heatmapEndDate: "",
        modelRows: [],
        workspaceRows: [],
        sessionTypeRows: [],
        conversationRows: [],
        availableModels: [],
        availableWorkspaces: []
    )
}

// MARK: - Formatting Helpers

enum TokenUsageFormatter {
    private static let groupedNumberFormatter: NumberFormatter = {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        f.groupingSeparator = ","
        f.maximumFractionDigits = 0
        return f
    }()

    private static let wanDecimalFormatter: NumberFormatter = {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        f.groupingSeparator = ","
        f.minimumFractionDigits = 1
        f.maximumFractionDigits = 1
        return f
    }()

    private static let callDateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "MM-dd HH:mm"
        return f
    }()

    private static let shortDateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "MM-dd"
        return f
    }()

    private static let isoDateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    /// Chinese compact token count matching design spec: `1.92 亿`, `2,473.1 万`, `798.4 万`, `2,648`.
    static func compactChinese(_ count: UInt64) -> String {
        if count >= 100_000_000 {
            let yi = Double(count) / 100_000_000.0
            return String(format: "%.2f 亿", yi)
        }
        if count >= 10_000 {
            let wan = Double(count) / 10_000.0
            if let formatted = wanDecimalFormatter.string(from: NSNumber(value: wan)) {
                return "\(formatted) 万"
            }
            return String(format: "%.1f 万", wan)
        }
        return groupedInt(count)
    }

    static func compactK(_ count: UInt64) -> String {
        if count >= 1_000_000 {
            return String(format: "%.2fM", Double(count) / 1_000_000.0)
        }
        if count >= 1_000 {
            return String(format: "%.1fk", Double(count) / 1_000.0)
        }
        return "\(count)"
    }

    static func groupedInt(_ count: UInt64) -> String {
        groupedNumberFormatter.string(from: NSNumber(value: count)) ?? "\(count)"
    }

    static func percent(_ ratio: Double, zeroAsInt: Bool = false) -> String {
        let pct = max(0, min(100, ratio * 100.0))
        if zeroAsInt && pct < 0.05 { return "0%" }
        return String(format: "%.1f%%", pct)
    }

    static func usd(_ amount: Double) -> String {
        if amount <= 0 { return "≈ $0.00" }
        if amount < 0.01 { return String(format: "≈ $%.4f", amount) }
        return String(format: "≈ $%.2f", amount)
    }

    static func callTimestamp(_ ms: Int64) -> String {
        guard ms > 0 else { return "—" }
        return callDateFormatter.string(from: Date(timeIntervalSince1970: Double(ms) / 1000.0))
    }

    static func shortDate(_ date: Date) -> String {
        shortDateFormatter.string(from: date)
    }

    static func isoDate(_ date: Date) -> String {
        isoDateFormatter.string(from: date)
    }

    static func runwayDuration(hours: Double, isSustainable: Bool = false, horizonDays: Int = 30) -> String {
        if isSustainable {
            return "可持续使用 (\(horizonDays)天+)"
        }
        guard hours.isFinite, hours >= 0 else { return "—" }
        let totalMinutes = Int((hours * 60.0).rounded())
        if totalMinutes <= 0 { return "已耗尽" }
        if totalMinutes < 60 {
            return "\(totalMinutes) 分钟"
        }
        let totalHours = totalMinutes / 60
        let remMinutes = totalMinutes % 60
        if totalHours < 24 {
            return remMinutes > 0 ? "\(totalHours) 小时 \(remMinutes) 分" : "\(totalHours) 小时"
        }
        let days = totalHours / 24
        let remHours = totalHours % 24
        return remHours > 0 ? "\(days) 天 \(remHours) 小时" : "\(days) 天"
    }

    static func compactRunwayDuration(hours: Double, isSustainable: Bool = false, horizonDays: Int = 30) -> String {
        if isSustainable {
            return "\(horizonDays)天+"
        }
        guard hours.isFinite, hours >= 0 else { return "—" }
        let totalMinutes = Int((hours * 60.0).rounded())
        if totalMinutes <= 0 { return "已耗尽" }
        if totalMinutes < 60 {
            return "\(totalMinutes)分"
        }
        let totalHours = totalMinutes / 60
        let remMinutes = totalMinutes % 60
        if totalHours < 24 {
            return remMinutes > 0 ? "\(totalHours)h \(remMinutes)m" : "\(totalHours)h"
        }
        let days = totalHours / 24
        let remHours = totalHours % 24
        return remHours > 0 ? "\(days)天\(remHours)h" : "\(days)天"
    }

    static func tokenRatePerHour(_ tokensPerHour: Double) -> String {
        guard tokensPerHour.isFinite, tokensPerHour > 0 else { return "0 / h" }
        if tokensPerHour >= 100_000_000 {
            return String(format: "%.2f 亿 / h", tokensPerHour / 100_000_000.0)
        }
        if tokensPerHour >= 10_000 {
            return String(format: "%.1f 万 / h", tokensPerHour / 10_000.0)
        }
        return "\(groupedInt(UInt64(tokensPerHour.rounded()))) / h"
    }

    static func usdRatePerHour(_ usdPerHour: Double) -> String {
        guard usdPerHour.isFinite, usdPerHour > 0 else { return "$0.00 / h" }
        if usdPerHour < 0.01 {
            return String(format: "$%.4f / h", usdPerHour)
        }
        return String(format: "$%.2f / h", usdPerHour)
    }

    static func exactClock(_ ms: Int64) -> String {
        let target = Date(timeIntervalSince1970: Double(ms) / 1000.0)
        let cal = Calendar.current
        let fmt = DateFormatter()
        fmt.locale = Locale(identifier: "zh_CN")
        if cal.isDateInToday(target) {
            fmt.dateFormat = "今天 HH:mm"
        } else if cal.isDateInTomorrow(target) {
            fmt.dateFormat = "明天 HH:mm"
        } else {
            fmt.dateFormat = "MM-dd HH:mm"
        }
        return fmt.string(from: target)
    }

    static func countdownFromMs(_ targetMs: Int64, nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) -> String {
        let secs = Int((targetMs - nowMs) / 1000)
        if secs <= 0 { return "即将刷新" }
        let d = secs / 86_400
        let h = (secs % 86_400) / 3600
        let m = (secs % 3600) / 60
        if d >= 1 { return h > 0 ? "\(d)天\(h)时后" : "\(d)天后" }
        if h >= 1 { return m > 0 ? "\(h)时\(m)分后" : "\(h)小时后" }
        return "\(max(1, m))分钟后"
    }
}

// MARK: - Analytics Aggregation Engine

enum TokenUsageAnalytics {
    private final class RevisionCounter: @unchecked Sendable {
        private let lock = NSLock()
        private var value: UInt64 = 1
        func next() -> UInt64 {
            lock.lock()
            defer { lock.unlock() }
            let v = value
            value &+= 1
            return v
        }
    }

    private static let revisionCounter = RevisionCounter()

    private static func allocateRevision() -> UInt64 {
        revisionCounter.next()
    }

    static func buildReport(
        snapshot: TokenUsageSnapshot,
        filter: TokenUsageFilterState,
        now: Date = Date(),
        calendar: Calendar = .current
    ) -> TokenUsageReport {
        let startMs = filter.timeRange.startTimestampMs(now: now, calendar: calendar)
        let query = filter.searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()

        // Available filter options from full snapshot
        var modelSet = Set<String>()
        var wsSet = Set<String>()
        for c in snapshot.calls {
            if !c.modelId.isEmpty { modelSet.insert(c.modelId) }
            if !c.workspaceName.isEmpty { wsSet.insert(c.workspaceName) }
        }
        for conv in snapshot.conversations {
            if !conv.primaryModelId.isEmpty && conv.primaryModelId != "unknown" {
                modelSet.insert(conv.primaryModelId)
            }
            let ws = conv.workspaceName.isEmpty ? "未关联工作区" : conv.workspaceName
            wsSet.insert(ws)
        }
        let availableModels = modelSet.sorted {
            TokenPricing.displayName(for: $0).localizedCaseInsensitiveCompare(TokenPricing.displayName(for: $1)) == .orderedAscending
        }
        let availableWorkspaces = wsSet.sorted {
            if $0 == "未关联工作区" { return false }
            if $1 == "未关联工作区" { return true }
            return $0.localizedCaseInsensitiveCompare($1) == .orderedAscending
        }

        // Helper matchers
        func matchesSearch(title: String, wsName: String, wsPath: String, modelId: String, convId: String) -> Bool {
            guard !query.isEmpty else { return true }
            let display = TokenPricing.displayName(for: modelId).lowercased()
            return title.lowercased().contains(query)
                || wsName.lowercased().contains(query)
                || wsPath.lowercased().contains(query)
                || modelId.lowercased().contains(query)
                || display.contains(query)
                || convId.lowercased().contains(query)
        }

        // 1. Filter calls
        let filteredCalls = snapshot.calls.filter { call in
            if let s = startMs, call.timestampMs > 0, call.timestampMs < s { return false }
            if !filter.sessionType.matches(call.sessionType) { return false }
            if let m = filter.modelId, call.modelId != m { return false }
            let ws = call.workspaceName.isEmpty ? "未关联工作区" : call.workspaceName
            if let targetWs = filter.workspaceName, ws != targetWs { return false }
            return matchesSearch(
                title: call.conversationTitle,
                wsName: ws,
                wsPath: call.workspacePath,
                modelId: call.modelId,
                convId: call.conversationId
            )
        }

        // 2. Group filtered calls by conversationId
        var callsByConv: [String: [TokenCallRecord]] = [:]
        for call in filteredCalls {
            callsByConv[call.conversationId, default: []].append(call)
        }

        // 3. Filter conversations (keep matching zero-call conversations when model filter isn't excluding them)
        let matchingConversations = snapshot.conversations.filter { conv in
            let convCalls = callsByConv[conv.id] ?? []
            if !convCalls.isEmpty { return true }

            // Zero-call conversation in current filter scope
            if let s = startMs, conv.lastModifiedMs > 0, conv.lastModifiedMs < s { return false }
            if !filter.sessionType.matches(conv.sessionType) { return false }
            if let m = filter.modelId {
                if conv.primaryModelId != m && !conv.modelsUsed.contains(m) { return false }
            }
            let ws = conv.workspaceName.isEmpty ? "未关联工作区" : conv.workspaceName
            if let targetWs = filter.workspaceName, ws != targetWs { return false }
            return matchesSearch(
                title: conv.title,
                wsName: ws,
                wsPath: conv.workspacePath,
                modelId: conv.primaryModelId,
                convId: conv.id
            )
        }

        // 4. Grand totals from filteredCalls
        var inputTok: UInt64 = 0
        var thinkTok: UInt64 = 0
        var outputTok: UInt64 = 0
        var cacheReadTok: UInt64 = 0
        var cacheWriteTok: UInt64 = 0
        var estOutTok: UInt64 = 0
        var costUsd = 0.0
        var savingsUsd = 0.0

        // Per-model, per-day, per-workspace accumulators
        struct ModelAcc {
            var calls = 0
            var input: UInt64 = 0
            var thinking: UInt64 = 0
            var output: UInt64 = 0
            var cache: UInt64 = 0
            var cost: Double = 0
        }
        struct WsAcc {
            var path = ""
            var convIds = Set<String>()
            var calls = 0
            var input: UInt64 = 0
            var thinking: UInt64 = 0
            var output: UInt64 = 0
            var cache: UInt64 = 0
        }
        struct DayAcc {
            var date: Date
            var input: UInt64 = 0
            var thinking: UInt64 = 0
            var output: UInt64 = 0
            var cache: UInt64 = 0
            var cacheRead: UInt64 = 0
            var calls = 0
        }
        struct TypeAcc {
            var convIds = Set<String>()
            var calls = 0
            var input: UInt64 = 0
            var thinking: UInt64 = 0
            var output: UInt64 = 0
            var cache: UInt64 = 0
        }

        var modelMap: [String: ModelAcc] = [:]
        var wsMap: [String: WsAcc] = [:]
        var dayMap: [Int: DayAcc] = [:]
        var typeMap: [ConversationSessionType: TypeAcc] = [
            .main: TypeAcc(),
            .subagent: TypeAcc(),
            .other: TypeAcc()
        ]

        let todayStart = calendar.startOfDay(for: now)
        let todayStartMs = Int64(todayStart.timeIntervalSince1970 * 1000)
        let dayMs: Double = 86_400_000.0
        @inline(__always)
        func dayOffset(_ tsMs: Int64) -> Int {
            Int(floor(Double(tsMs - todayStartMs) / dayMs))
        }

        // Seed conversation presence into workspace & sessionType maps (so 0-call conversations count!)
        for conv in matchingConversations {
            let wsName = conv.workspaceName.isEmpty ? "未关联工作区" : conv.workspaceName
            var w = wsMap[wsName] ?? WsAcc(path: conv.workspacePath)
            if w.path.isEmpty && !conv.workspacePath.isEmpty { w.path = conv.workspacePath }
            w.convIds.insert(conv.id)
            wsMap[wsName] = w

            var t = typeMap[conv.sessionType] ?? TypeAcc()
            t.convIds.insert(conv.id)
            typeMap[conv.sessionType] = t
        }

        for call in filteredCalls {
            let cCache = call.cacheTokens
            inputTok &+= call.exact.inputTokens
            thinkTok &+= call.exact.thinkingTokens
            outputTok &+= call.exact.outputTokens
            cacheReadTok &+= call.exact.cacheReadTokens
            cacheWriteTok &+= call.exact.cacheWriteTokens
            estOutTok &+= call.estimatedOutputTokens
            costUsd += call.costUsd
            savingsUsd += call.cacheSavingsUsd

            // Model
            var m = modelMap[call.modelId] ?? ModelAcc()
            m.calls += 1
            m.input &+= call.exact.inputTokens
            m.thinking &+= call.exact.thinkingTokens
            m.output &+= call.exact.outputTokens
            m.cache &+= cCache
            m.cost += call.costUsd
            modelMap[call.modelId] = m

            // Workspace
            let wsName = call.workspaceName.isEmpty ? "未关联工作区" : call.workspaceName
            var w = wsMap[wsName] ?? WsAcc(path: call.workspacePath)
            if w.path.isEmpty && !call.workspacePath.isEmpty { w.path = call.workspacePath }
            w.convIds.insert(call.conversationId)
            w.calls += 1
            w.input &+= call.exact.inputTokens
            w.thinking &+= call.exact.thinkingTokens
            w.output &+= call.exact.outputTokens
            w.cache &+= cCache
            wsMap[wsName] = w

            // Session type
            var st = typeMap[call.sessionType] ?? TypeAcc()
            st.convIds.insert(call.conversationId)
            st.calls += 1
            st.input &+= call.exact.inputTokens
            st.thinking &+= call.exact.thinkingTokens
            st.output &+= call.exact.outputTokens
            st.cache &+= cCache
            typeMap[call.sessionType] = st

            // Day bucket (O(1) integer offset without DateFormatter)
            if call.timestampMs > 0 {
                let offset = dayOffset(call.timestampMs)
                var da = dayMap[offset] ?? DayAcc(date: todayStart)
                da.input &+= call.exact.inputTokens
                da.thinking &+= call.exact.thinkingTokens
                da.output &+= call.exact.outputTokens
                da.cache &+= cCache
                da.cacheRead &+= call.exact.cacheReadTokens
                da.calls += 1
                dayMap[offset] = da
            }
        }

        let cacheTok = cacheReadTok &+ cacheWriteTok
        let nonCacheTok = inputTok &+ thinkTok &+ outputTok
        let allExactTotal = nonCacheTok &+ cacheTok
        let effectiveTotal = filter.includeCache ? allExactTotal : nonCacheTok
        let callCount = filteredCalls.count
        let avgPerCall = callCount > 0 ? effectiveTotal / UInt64(callCount) : 0
        let hitDenom = inputTok &+ cacheReadTok
        let cacheHitRate = hitDenom > 0 ? Double(cacheReadTok) / Double(hitDenom) : 0

        // 5. Daily trend points (continuous daily series, at least 12 days span so chart looks balanced)
        let maxDaysToPlot: Int = {
            switch filter.timeRange {
            case .today: return 1
            case .last7Days: return 7
            case .last30Days: return 30
            case .last90Days: return 90
            case .last365Days: return 365
            case .all:
                if let earliestOffset = dayMap.keys.min() {
                    let span = max(1, -earliestOffset + 1)
                    return min(60, max(12, span + 2))
                }
                return 12
            }
        }()

        let dailyTrend: [DailyTrendPoint] = stride(from: -(maxDaysToPlot - 1), through: 0, by: 1).compactMap { offset in
            guard let date = calendar.date(byAdding: .day, value: offset, to: todayStart) else { return nil }
            let comps = calendar.dateComponents([.year, .month, .day], from: date)
            let y = comps.year ?? 2026
            let mo = comps.month ?? 1
            let d = comps.day ?? 1
            let key = String(format: "%04d-%02d-%02d", y, mo, d)
            let shortLabel = String(format: "%02d-%02d", mo, d)
            if let acc = dayMap[offset] {
                let total = acc.input &+ acc.thinking &+ acc.output &+ acc.cache
                return DailyTrendPoint(
                    id: key,
                    date: date,
                    shortDateLabel: shortLabel,
                    totalTokens: total,
                    inputTokens: acc.input,
                    thinkingTokens: acc.thinking,
                    outputTokens: acc.output,
                    cacheTokens: acc.cache,
                    cacheReadTokens: acc.cacheRead,
                    callCount: acc.calls
                )
            }
            return DailyTrendPoint(
                id: key,
                date: date,
                shortDateLabel: shortLabel,
                totalTokens: 0,
                inputTokens: 0,
                thinkingTokens: 0,
                outputTokens: 0,
                cacheTokens: 0,
                cacheReadTokens: 0,
                callCount: 0
            )
        }

        // 6. 365-day heatmap (always reflects non-time-range filters across past 365 days)
        let heatmap365Start = calendar.date(byAdding: .day, value: -364, to: todayStart) ?? todayStart
        let heatmapStartMs = Int64(heatmap365Start.timeIntervalSince1970 * 1000)
        var hmTokensByOffset: [Int: (tokens: UInt64, calls: Int)] = [:]
        for call in snapshot.calls {
            guard call.timestampMs >= heatmapStartMs else { continue }
            if !filter.sessionType.matches(call.sessionType) { continue }
            if let m = filter.modelId, call.modelId != m { continue }
            let ws = call.workspaceName.isEmpty ? "未关联工作区" : call.workspaceName
            if let targetWs = filter.workspaceName, ws != targetWs { continue }
            guard matchesSearch(
                title: call.conversationTitle,
                wsName: ws,
                wsPath: call.workspacePath,
                modelId: call.modelId,
                convId: call.conversationId
            ) else { continue }

            let offset = dayOffset(call.timestampMs)
            let tok = filter.includeCache
                ? call.exact.totalTokens
                : (call.exact.inputTokens &+ call.exact.thinkingTokens &+ call.exact.outputTokens)
            var cur = hmTokensByOffset[offset] ?? (0, 0)
            cur.tokens &+= tok
            cur.calls += 1
            hmTokensByOffset[offset] = cur
        }

        let maxDayTok = hmTokensByOffset.values.map(\.tokens).max() ?? 0
        func mondayIndex(_ date: Date) -> Int {
            let wd = calendar.component(.weekday, from: date)
            return (wd + 5) % 7
        }
        let startOffsetFromMonday = mondayIndex(heatmap365Start)
        let gridOriginOffset = -(364 + startOffsetFromMonday)

        var heatmapCells: [HeatmapDayCell] = []
        let totalSpanDays = -gridOriginOffset + 1
        heatmapCells.reserveCapacity(totalSpanDays)
        for i in 0..<totalSpanDays {
            let offset = gridOriginOffset + i
            guard let d = calendar.date(byAdding: .day, value: offset, to: todayStart) else { continue }
            let comps = calendar.dateComponents([.year, .month, .day], from: d)
            let key = String(format: "%04d-%02d-%02d", comps.year ?? 2026, comps.month ?? 1, comps.day ?? 1)
            let entry = hmTokensByOffset[offset] ?? (0, 0)
            let level: Int
            if entry.tokens == 0 || maxDayTok == 0 {
                level = 0
            } else {
                let ratio = Double(entry.tokens) / Double(maxDayTok)
                if ratio >= 0.72 { level = 4 }
                else if ratio >= 0.40 { level = 3 }
                else if ratio >= 0.14 { level = 2 }
                else { level = 1 }
            }
            heatmapCells.append(HeatmapDayCell(
                id: key,
                date: d,
                weekIndex: i / 7,
                weekdayIndex: i % 7,
                totalTokens: entry.tokens,
                callCount: entry.calls,
                level: level,
                isToday: offset == 0
            ))
        }

        // 7. Model rows
        let modelRows: [ModelDistributionRow] = modelMap.map { (mid, acc) in
            let total = filter.includeCache ? (acc.input &+ acc.thinking &+ acc.output &+ acc.cache) : (acc.input &+ acc.thinking &+ acc.output)
            let share = effectiveTotal > 0 ? Double(total) / Double(effectiveTotal) : 0
            return ModelDistributionRow(
                modelId: mid,
                displayName: TokenPricing.displayName(for: mid),
                providerName: TokenPricing.providerName(for: mid),
                callCount: acc.calls,
                inputTokens: acc.input,
                thinkingTokens: acc.thinking,
                outputTokens: acc.output,
                cacheTokens: acc.cache,
                totalTokens: total,
                costUsd: acc.cost,
                share: share
            )
        }.sorted {
            if $0.totalTokens != $1.totalTokens { return $0.totalTokens > $1.totalTokens }
            return $0.callCount > $1.callCount
        }

        // 8. Workspace rows
        let workspaceRows: [WorkspaceDistributionRow] = wsMap.map { (wsName, acc) in
            let total = filter.includeCache ? (acc.input &+ acc.thinking &+ acc.output &+ acc.cache) : (acc.input &+ acc.thinking &+ acc.output)
            return WorkspaceDistributionRow(
                workspaceName: wsName,
                workspacePath: acc.path,
                conversationCount: acc.convIds.count,
                callCount: acc.calls,
                inputTokens: acc.input,
                thinkingTokens: acc.thinking,
                outputTokens: acc.output,
                cacheTokens: acc.cache,
                totalTokens: total
            )
        }.sorted {
            if $0.totalTokens != $1.totalTokens { return $0.totalTokens > $1.totalTokens }
            if $0.conversationCount != $1.conversationCount { return $0.conversationCount > $1.conversationCount }
            return $0.workspaceName.localizedCaseInsensitiveCompare($1.workspaceName) == .orderedAscending
        }

        // 9. Session type rows (fixed order: main, subagent, other)
        let sessionTypeRows: [SessionTypeDistributionRow] = ConversationSessionType.allCases.map { st in
            let acc = typeMap[st] ?? TypeAcc()
            let total = filter.includeCache ? (acc.input &+ acc.thinking &+ acc.output &+ acc.cache) : (acc.input &+ acc.thinking &+ acc.output)
            let share = effectiveTotal > 0 ? Double(total) / Double(effectiveTotal) : 0
            return SessionTypeDistributionRow(
                sessionType: st,
                conversationCount: acc.convIds.count,
                callCount: acc.calls,
                inputTokens: acc.input,
                thinkingTokens: acc.thinking,
                outputTokens: acc.output,
                cacheTokens: acc.cache,
                totalTokens: total,
                share: share
            )
        }

        // 10. Conversation detail rows
        let conversationRows: [ConversationDetailRow] = matchingConversations.map { conv in
            let convCalls = callsByConv[conv.id] ?? []
            var cIn: UInt64 = 0, cThink: UInt64 = 0, cOut: UInt64 = 0, cCache: UInt64 = 0
            var cCost = 0.0
            var perModel: [String: UInt64] = [:]
            for c in convCalls {
                cIn &+= c.exact.inputTokens
                cThink &+= c.exact.thinkingTokens
                cOut &+= c.exact.outputTokens
                cCache &+= c.cacheTokens
                cCost += c.costUsd
                perModel[c.modelId, default: 0] &+= c.exact.totalTokens
            }
            let total = filter.includeCache ? (cIn &+ cThink &+ cOut &+ cCache) : (cIn &+ cThink &+ cOut)
            let primaryModel = perModel.max(by: { $0.value < $1.value })?.key ?? conv.primaryModelId
            let wsName = conv.workspaceName.isEmpty ? "未关联工作区" : conv.workspaceName
            return ConversationDetailRow(
                id: conv.id,
                title: conv.title,
                sessionType: conv.sessionType,
                sourceKind: conv.sourceKind,
                workspaceName: wsName,
                workspacePath: conv.workspacePath,
                primaryModelId: primaryModel,
                primaryModelDisplayName: TokenPricing.displayName(for: primaryModel),
                lastModifiedMs: conv.lastModifiedMs,
                callCount: convCalls.count,
                inputTokens: cIn,
                thinkingTokens: cThink,
                outputTokens: cOut,
                cacheTokens: cCache,
                totalTokens: total,
                costUsd: cCost,
                isEmptyCalls: convCalls.isEmpty
            )
        }.sorted { $0.lastModifiedMs > $1.lastModifiedMs }

        return TokenUsageReport(
            revision: allocateRevision(),
            totalTokens: effectiveTotal,
            allExactTotalTokens: allExactTotal,
            inputTokens: inputTok,
            thinkingTokens: thinkTok,
            outputTokens: outputTok,
            cacheReadTokens: cacheReadTok,
            cacheWriteTokens: cacheWriteTok,
            cacheTokens: cacheTok,
            nonCacheTokens: nonCacheTok,
            estimatedOutputTokens: estOutTok,
            conversationCount: conversationRows.count,
            callCount: callCount,
            avgTokensPerCall: avgPerCall,
            cacheHitRate: cacheHitRate,
            totalCostUsd: costUsd,
            cacheSavingsUsd: savingsUsd,
            dailyTrend: dailyTrend,
            filteredCalls: filteredCalls,
            heatmap365: heatmapCells,
            heatmapStartDate: TokenUsageFormatter.isoDate(heatmap365Start),
            heatmapEndDate: TokenUsageFormatter.isoDate(todayStart),
            modelRows: modelRows,
            workspaceRows: workspaceRows,
            sessionTypeRows: sessionTypeRows,
            conversationRows: conversationRows,
            availableModels: availableModels,
            availableWorkspaces: availableWorkspaces
        )
    }
}
