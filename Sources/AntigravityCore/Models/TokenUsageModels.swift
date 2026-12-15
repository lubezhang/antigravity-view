import Foundation

public struct TokenTotals: Codable, Sendable, Equatable {
    public var inputTokens: UInt64 = 0
    public var outputTokens: UInt64 = 0
    public var thinkingTokens: UInt64 = 0
    public var cacheReadTokens: UInt64 = 0
    public var cacheWriteTokens: UInt64 = 0

    public var totalTokens: UInt64 {
        inputTokens &+ outputTokens &+ thinkingTokens &+ cacheReadTokens &+ cacheWriteTokens
    }

    public init(
        inputTokens: UInt64 = 0,
        outputTokens: UInt64 = 0,
        thinkingTokens: UInt64 = 0,
        cacheReadTokens: UInt64 = 0,
        cacheWriteTokens: UInt64 = 0
    ) {
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.thinkingTokens = thinkingTokens
        self.cacheReadTokens = cacheReadTokens
        self.cacheWriteTokens = cacheWriteTokens
    }

    public mutating func add(_ other: TokenTotals) {
        inputTokens &+= other.inputTokens
        outputTokens &+= other.outputTokens
        thinkingTokens &+= other.thinkingTokens
        cacheReadTokens &+= other.cacheReadTokens
        cacheWriteTokens &+= other.cacheWriteTokens
    }
}

public struct ModelUsageBreakdown: Codable, Identifiable, Sendable, Equatable {
    public var id: String { modelId }
    public var modelId: String
    public var exact: TokenTotals
    public var estimatedOutputTokens: UInt64
    public var turnCount: Int
    public var estimatedCostUsd: Double
    public var cacheSavingsUsd: Double

    public init(
        modelId: String,
        exact: TokenTotals = TokenTotals(),
        estimatedOutputTokens: UInt64 = 0,
        turnCount: Int = 0,
        estimatedCostUsd: Double = 0,
        cacheSavingsUsd: Double = 0
    ) {
        self.modelId = modelId
        self.exact = exact
        self.estimatedOutputTokens = estimatedOutputTokens
        self.turnCount = turnCount
        self.estimatedCostUsd = estimatedCostUsd
        self.cacheSavingsUsd = cacheSavingsUsd
    }
}

public struct TurnUsageRecord: Codable, Identifiable, Sendable, Equatable {
    public var id: String { "\(stepIndex)-\(timestampMs)" }
    public var stepIndex: Int
    public var timestampMs: Int64
    public var modelId: String
    public var exact: TokenTotals?
    public var estimatedOutputTokens: UInt64
    public var ttftSeconds: Double?
    public var streamingDurationSeconds: Double?
    public var costUsd: Double
    public var cacheSavingsUsd: Double
    public var messageId: String?

    public init(
        stepIndex: Int,
        timestampMs: Int64,
        modelId: String,
        exact: TokenTotals?,
        estimatedOutputTokens: UInt64 = 0,
        ttftSeconds: Double? = nil,
        streamingDurationSeconds: Double? = nil,
        costUsd: Double = 0,
        cacheSavingsUsd: Double = 0,
        messageId: String? = nil
    ) {
        self.stepIndex = stepIndex
        self.timestampMs = timestampMs
        self.modelId = modelId
        self.exact = exact
        self.estimatedOutputTokens = estimatedOutputTokens
        self.ttftSeconds = ttftSeconds
        self.streamingDurationSeconds = streamingDurationSeconds
        self.costUsd = costUsd
        self.cacheSavingsUsd = cacheSavingsUsd
        self.messageId = messageId
    }
}

public enum ConversationSessionType: String, Codable, Sendable, Equatable, CaseIterable, Identifiable {
    case main = "main"
    case subagent = "subagent"
    case other = "other"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .main: return "主会话"
        case .subagent: return "Subagent"
        case .other: return "其他"
        }
    }

    public var callSourceLabel: String {
        switch self {
        case .main: return "主会话调用"
        case .subagent: return "子代理调用"
        case .other: return "其他调用"
        }
    }
}

public struct TokenCallRecord: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var conversationId: String
    public var conversationTitle: String
    public var sessionType: ConversationSessionType
    public var sourceKind: String
    public var workspaceName: String
    public var workspacePath: String
    public var stepIndex: Int
    public var timestampMs: Int64
    public var modelId: String
    public var exact: TokenTotals
    public var estimatedOutputTokens: UInt64
    public var costUsd: Double
    public var cacheSavingsUsd: Double
    public var ttftSeconds: Double?

    public var cacheTokens: UInt64 {
        exact.cacheReadTokens &+ exact.cacheWriteTokens
    }

    public var cacheHitRate: Double {
        let denom = exact.inputTokens &+ exact.cacheReadTokens
        guard denom > 0 else { return 0 }
        return Double(exact.cacheReadTokens) / Double(denom)
    }

    public init(
        id: String? = nil,
        conversationId: String,
        conversationTitle: String,
        sessionType: ConversationSessionType = .main,
        sourceKind: String = "desktop",
        workspaceName: String = "",
        workspacePath: String = "",
        stepIndex: Int,
        timestampMs: Int64,
        modelId: String,
        exact: TokenTotals = TokenTotals(),
        estimatedOutputTokens: UInt64 = 0,
        costUsd: Double = 0,
        cacheSavingsUsd: Double = 0,
        ttftSeconds: Double? = nil
    ) {
        self.id = id ?? "\(conversationId)-\(stepIndex)-\(timestampMs)"
        self.conversationId = conversationId
        self.conversationTitle = conversationTitle
        self.sessionType = sessionType
        self.sourceKind = sourceKind
        self.workspaceName = workspaceName
        self.workspacePath = workspacePath
        self.stepIndex = stepIndex
        self.timestampMs = timestampMs
        self.modelId = modelId
        self.exact = exact
        self.estimatedOutputTokens = estimatedOutputTokens
        self.costUsd = costUsd
        self.cacheSavingsUsd = cacheSavingsUsd
        self.ttftSeconds = ttftSeconds
    }
}

public struct ConversationUsageSummary: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var title: String
    public var sourceKind: String // "desktop" | "cli"
    public var workspaceUri: String?
    public var workspaceName: String
    public var workspacePath: String
    public var parentConversationId: String?
    public var isSwarmWorker: Bool
    public var sessionType: ConversationSessionType
    public var stepCount: Int
    public var callCount: Int
    public var createdAtMs: Int64
    public var lastModifiedMs: Int64
    public var exact: TokenTotals
    public var estimatedOutputTokens: UInt64
    public var totalCostUsd: Double
    public var cacheSavingsUsd: Double
    public var primaryModelId: String
    public var modelsUsed: [String]
    public var attributedAccountId: String?

    public init(
        id: String,
        title: String,
        sourceKind: String = "desktop",
        workspaceUri: String? = nil,
        workspaceName: String = "",
        workspacePath: String = "",
        parentConversationId: String? = nil,
        isSwarmWorker: Bool = false,
        sessionType: ConversationSessionType = .main,
        stepCount: Int = 0,
        callCount: Int = 0,
        createdAtMs: Int64 = 0,
        lastModifiedMs: Int64 = 0,
        exact: TokenTotals = TokenTotals(),
        estimatedOutputTokens: UInt64 = 0,
        totalCostUsd: Double = 0,
        cacheSavingsUsd: Double = 0,
        primaryModelId: String = "unknown",
        modelsUsed: [String] = [],
        attributedAccountId: String? = nil
    ) {
        self.id = id
        self.title = title
        self.sourceKind = sourceKind
        self.workspaceUri = workspaceUri
        self.workspaceName = workspaceName
        self.workspacePath = workspacePath
        self.parentConversationId = parentConversationId
        self.isSwarmWorker = isSwarmWorker
        self.sessionType = sessionType
        self.stepCount = stepCount
        self.callCount = callCount
        self.createdAtMs = createdAtMs
        self.lastModifiedMs = lastModifiedMs
        self.exact = exact
        self.estimatedOutputTokens = estimatedOutputTokens
        self.totalCostUsd = totalCostUsd
        self.cacheSavingsUsd = cacheSavingsUsd
        self.primaryModelId = primaryModelId
        self.modelsUsed = modelsUsed
        self.attributedAccountId = attributedAccountId
    }
}

public struct ConversationAuditDetail: Sendable, Equatable {
    public var conversationId: String
    public var turns: [TurnUsageRecord]
    public var peakContextTokens: UInt64
    public var contextWindowLimit: UInt64
    public var compactionStepIndices: [Int]
    public var topTools: [(name: String, count: Int)]
    public var activeFiles: [String]
    public var childConversationIds: [String]

    public static func == (lhs: ConversationAuditDetail, rhs: ConversationAuditDetail) -> Bool {
        lhs.conversationId == rhs.conversationId
            && lhs.turns == rhs.turns
            && lhs.peakContextTokens == rhs.peakContextTokens
            && lhs.contextWindowLimit == rhs.contextWindowLimit
            && lhs.compactionStepIndices == rhs.compactionStepIndices
            && lhs.activeFiles == rhs.activeFiles
            && lhs.childConversationIds == rhs.childConversationIds
    }

    public init(
        conversationId: String,
        turns: [TurnUsageRecord],
        peakContextTokens: UInt64,
        contextWindowLimit: UInt64,
        compactionStepIndices: [Int],
        topTools: [(name: String, count: Int)],
        activeFiles: [String],
        childConversationIds: [String]
    ) {
        self.conversationId = conversationId
        self.turns = turns
        self.peakContextTokens = peakContextTokens
        self.contextWindowLimit = contextWindowLimit
        self.compactionStepIndices = compactionStepIndices
        self.topTools = topTools
        self.activeFiles = activeFiles
        self.childConversationIds = childConversationIds
    }
}

public struct TokenUsageSnapshot: Sendable, Equatable {
    public var scannedAtMs: Int64
    public var scanDurationMs: Int
    public var scannedRoots: [String]
    public var conversations: [ConversationUsageSummary]
    public var calls: [TokenCallRecord]
    public var byModel: [ModelUsageBreakdown]
    public var exactTotals: TokenTotals
    public var estimatedOutputTokens: UInt64
    public var totalCostUsd: Double
    public var totalCacheSavingsUsd: Double

    public init(
        scannedAtMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        scanDurationMs: Int = 0,
        scannedRoots: [String] = [],
        conversations: [ConversationUsageSummary] = [],
        calls: [TokenCallRecord] = [],
        byModel: [ModelUsageBreakdown] = [],
        exactTotals: TokenTotals = TokenTotals(),
        estimatedOutputTokens: UInt64 = 0,
        totalCostUsd: Double = 0,
        totalCacheSavingsUsd: Double = 0
    ) {
        self.scannedAtMs = scannedAtMs
        self.scanDurationMs = scanDurationMs
        self.scannedRoots = scannedRoots
        self.conversations = conversations
        self.calls = calls
        self.byModel = byModel
        self.exactTotals = exactTotals
        self.estimatedOutputTokens = estimatedOutputTokens
        self.totalCostUsd = totalCostUsd
        self.totalCacheSavingsUsd = totalCacheSavingsUsd
    }
}

public struct AttributionSpan: Codable, Sendable, Equatable {
    public var accountId: String
    public var email: String
    public var pid: Int32
    public var startMs: Int64
    public var endMs: Int64

    public init(accountId: String, email: String, pid: Int32, startMs: Int64, endMs: Int64) {
        self.accountId = accountId
        self.email = email
        self.pid = pid
        self.startMs = startMs
        self.endMs = endMs
    }
}

public struct BenchmarkModelCapacity: Sendable, Equatable, Identifiable {
    public var id: String { modelId }
    public var modelId: String
    public var displayName: String
    public var blendedUsdPerMillion: Double
    public var fullWeeklyTokens: Double?
    public var fullFiveHourTokens: Double?
    public var remainingTokens: Double?

    public init(
        modelId: String,
        displayName: String,
        blendedUsdPerMillion: Double,
        fullWeeklyTokens: Double?,
        fullFiveHourTokens: Double?,
        remainingTokens: Double?
    ) {
        self.modelId = modelId
        self.displayName = displayName
        self.blendedUsdPerMillion = blendedUsdPerMillion
        self.fullWeeklyTokens = fullWeeklyTokens
        self.fullFiveHourTokens = fullFiveHourTokens
        self.remainingTokens = remainingTokens
    }
}

public struct QuotaCalibrationResult: Sendable, Equatable {
    public var attributionMode: String // "attributed" | "local_pool"
    public var crossAccountContaminated: Bool
    public var confidence: String // "high" | "medium" | "low"
    public var weeklyDrop: Double
    public var fiveHourDrop: Double
    public var geminiCostUsd: Double
    public var thirdPartyCostUsd: Double
    public var bestWeeklyUsd: Double?
    public var bestFiveHourUsd: Double?
    public var mixIsObserved: Bool
    public var tokenMix: (input: Double, output: Double, cacheRead: Double, cacheWrite: Double)
    public var benchmarks: [BenchmarkModelCapacity]
    public var calibrationSpanHours: Double
    public var thirdPartyWeeklyDrop: Double
    public var thirdPartyFiveHourDrop: Double
    public var bestThirdPartyWeeklyUsd: Double?
    public var bestThirdPartyFiveHourUsd: Double?

    public init(
        attributionMode: String,
        crossAccountContaminated: Bool,
        confidence: String,
        weeklyDrop: Double,
        fiveHourDrop: Double,
        geminiCostUsd: Double,
        thirdPartyCostUsd: Double,
        bestWeeklyUsd: Double?,
        bestFiveHourUsd: Double?,
        mixIsObserved: Bool,
        tokenMix: (input: Double, output: Double, cacheRead: Double, cacheWrite: Double),
        benchmarks: [BenchmarkModelCapacity],
        calibrationSpanHours: Double = 0,
        thirdPartyWeeklyDrop: Double = 0,
        thirdPartyFiveHourDrop: Double = 0,
        bestThirdPartyWeeklyUsd: Double? = nil,
        bestThirdPartyFiveHourUsd: Double? = nil
    ) {
        self.attributionMode = attributionMode
        self.crossAccountContaminated = crossAccountContaminated
        self.confidence = confidence
        self.weeklyDrop = weeklyDrop
        self.fiveHourDrop = fiveHourDrop
        self.geminiCostUsd = geminiCostUsd
        self.thirdPartyCostUsd = thirdPartyCostUsd
        self.bestWeeklyUsd = bestWeeklyUsd
        self.bestFiveHourUsd = bestFiveHourUsd
        self.mixIsObserved = mixIsObserved
        self.tokenMix = tokenMix
        self.benchmarks = benchmarks
        self.calibrationSpanHours = calibrationSpanHours
        self.thirdPartyWeeklyDrop = thirdPartyWeeklyDrop
        self.thirdPartyFiveHourDrop = thirdPartyFiveHourDrop
        self.bestThirdPartyWeeklyUsd = bestThirdPartyWeeklyUsd
        self.bestThirdPartyFiveHourUsd = bestThirdPartyFiveHourUsd
    }

    public static func == (lhs: QuotaCalibrationResult, rhs: QuotaCalibrationResult) -> Bool {
        lhs.attributionMode == rhs.attributionMode
            && lhs.crossAccountContaminated == rhs.crossAccountContaminated
            && lhs.confidence == rhs.confidence
            && lhs.weeklyDrop == rhs.weeklyDrop
            && lhs.fiveHourDrop == rhs.fiveHourDrop
            && lhs.calibrationSpanHours == rhs.calibrationSpanHours
            && lhs.thirdPartyWeeklyDrop == rhs.thirdPartyWeeklyDrop
            && lhs.thirdPartyFiveHourDrop == rhs.thirdPartyFiveHourDrop
            && lhs.benchmarks == rhs.benchmarks
    }
}

public enum ForecastCoverageStatus: String, Sendable {
    case covered, gap, unknown
}

public struct ForecastAccountContribution: Sendable, Equatable, Identifiable {
    public var id: String { accountId }
    public var accountId: String
    public var email: String
    public var tokensProvided: Double
    public var resetEventsMs: [Int64]
}

public struct ForecastSlot: Sendable, Equatable, Identifiable {
    public var id: String { "\(startMs)-\(endMs)" }
    public var label: String
    public var startMs: Int64
    public var endMs: Int64
    public var demandTokens: Double
    public var coveredTokens: Double
    public var status: ForecastCoverageStatus
}

public struct ForecastDay: Sendable, Equatable, Identifiable {
    public var id: Int { dayOffset }
    public var dayOffset: Int
    public var dayStartMs: Int64
    public var dayEndMs: Int64
    public var status: ForecastCoverageStatus
    public var demandTokens: Double
    public var coveredTokens: Double
    public var resetTimestampsMs: [Int64]
    public var contributions: [ForecastAccountContribution]
    public var todaySlots: [ForecastSlot]
}

public struct ProQuotaForecastResult: Sendable, Equatable {
    public var generatedAtMs: Int64
    public var nextRefreshAtMs: Int64
    public var dailyDemandTokens: Double
    public var estimatedWeeklyPoolTokens: Double
    public var estimatedShortPoolTokens: Double
    public var eligibleAccountCount: Int
    public var days: [ForecastDay]
    public var unavailableReason: String?
}
