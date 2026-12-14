import Foundation

public enum WakeupTriggerKind: String, Codable, CaseIterable, Sendable {
    case fixedTime = "fixed_time"       // daily or weekly days
    case interval = "interval"          // every N hours with optional window
    case crontab = "crontab"            // standard 5-field cron
    case wakeOnReset = "wake_on_reset"  // normal or weekly_reset_only
    case startup = "startup"            // delay 0..1440 min once per launch
}

public enum WakeupTransportMode: String, Codable, CaseIterable, Sendable {
    case acp = "acp"
    case clientGateway = "client_gateway"
    case clientless = "clientless"
}

public struct WakeupTaskRule: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var name: String
    public var enabled: Bool
    public var triggerKind: WakeupTriggerKind
    public var accountIds: [String]
    public var models: [String]
    public var prompt: String
    public var maxOutputTokens: Int

    // Fixed time (HH:mm + weekdays 1..7 where 1=Mon..7=Sun; empty = daily)
    public var fixedHour: Int
    public var fixedMinute: Int
    public var weekdays: [Int]

    // Interval
    public var intervalHours: Int
    public var windowStartHour: Int?
    public var windowEndHour: Int?

    // Crontab
    public var cronExpression: String?

    // Reset trigger
    public var weeklyResetOnly: Bool
    public var resetCooldownMinutes: Int // >= 10
    public var fallbackHour: Int?
    public var fallbackMinute: Int?

    // Startup trigger
    public var startupDelayMinutes: Int // 0..1440

    // Confirmation mode
    public var requireConfirmation: Bool
    public var confirmationTimeoutMinutes: Int // 1..60, default 5

    public var createdAt: Int64
    public var updatedAt: Int64

    public init(
        id: String = UUID().uuidString.lowercased(),
        name: String,
        enabled: Bool = true,
        triggerKind: WakeupTriggerKind = .fixedTime,
        accountIds: [String] = [],
        models: [String] = ["gemini-3.8-flash"],
        prompt: String = "hi",
        maxOutputTokens: Int = 128,
        fixedHour: Int = 8,
        fixedMinute: Int = 0,
        weekdays: [Int] = [],
        intervalHours: Int = 4,
        windowStartHour: Int? = nil,
        windowEndHour: Int? = nil,
        cronExpression: String? = nil,
        weeklyResetOnly: Bool = false,
        resetCooldownMinutes: Int = 15,
        fallbackHour: Int? = nil,
        fallbackMinute: Int? = nil,
        startupDelayMinutes: Int = 1,
        requireConfirmation: Bool = false,
        confirmationTimeoutMinutes: Int = 5,
        createdAt: Int64 = Int64(Date().timeIntervalSince1970),
        updatedAt: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.id = id
        self.name = name
        self.enabled = enabled
        self.triggerKind = triggerKind
        self.accountIds = accountIds
        self.models = models
        self.prompt = prompt
        self.maxOutputTokens = maxOutputTokens
        self.fixedHour = fixedHour
        self.fixedMinute = fixedMinute
        self.weekdays = weekdays
        self.intervalHours = max(1, intervalHours)
        self.windowStartHour = windowStartHour
        self.windowEndHour = windowEndHour
        self.cronExpression = cronExpression
        self.weeklyResetOnly = weeklyResetOnly
        self.resetCooldownMinutes = max(10, resetCooldownMinutes)
        self.fallbackHour = fallbackHour
        self.fallbackMinute = fallbackMinute
        self.startupDelayMinutes = max(0, min(1440, startupDelayMinutes))
        self.requireConfirmation = requireConfirmation
        self.confirmationTimeoutMinutes = max(1, min(60, confirmationTimeoutMinutes))
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }
}

public struct WakeupRulesDocument: Codable, Sendable, Equatable {
    public var rulesRevision: Int64
    public var tasks: [WakeupTaskRule]

    enum CodingKeys: String, CodingKey {
        case rulesRevision = "rules_revision"
        case tasks
    }

    public init(rulesRevision: Int64 = 1, tasks: [WakeupTaskRule] = []) {
        self.rulesRevision = rulesRevision
        self.tasks = tasks
    }
}

public struct WakeupHistoryRecord: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var taskId: String?
    public var taskName: String
    public var accountId: String
    public var email: String
    public var model: String
    public var transport: WakeupTransportMode
    public var status: String // "success" | "failed" | "skipped_timeout"
    public var replyPreview: String?
    public var errorMessage: String?
    public var durationMs: Int64
    public var timestamp: Int64

    public init(
        id: String = UUID().uuidString.lowercased(),
        taskId: String? = nil,
        taskName: String,
        accountId: String,
        email: String,
        model: String,
        transport: WakeupTransportMode,
        status: String,
        replyPreview: String? = nil,
        errorMessage: String? = nil,
        durationMs: Int64 = 0,
        timestamp: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.id = id
        self.taskId = taskId
        self.taskName = taskName
        self.accountId = accountId
        self.email = email
        self.model = model
        self.transport = transport
        self.status = status
        self.replyPreview = replyPreview
        self.errorMessage = errorMessage
        self.durationMs = durationMs
        self.timestamp = timestamp
    }
}

public enum VerificationStatus: String, Codable, CaseIterable, Sendable {
    case idle
    case success
    case verificationRequired = "verification_required"
    case tosViolation = "tos_violation"
    case authExpired = "auth_expired"
    case failed
}

public struct AccountVerificationResult: Codable, Identifiable, Sendable, Equatable {
    public var id: String { accountId }
    public var accountId: String
    public var email: String
    public var status: VerificationStatus
    public var message: String?
    public var validationUrl: String?
    public var appealUrl: String?
    public var trajectoryId: String?
    public var durationMs: Int64
    public var checkedAt: Int64

    public init(
        accountId: String,
        email: String,
        status: VerificationStatus,
        message: String? = nil,
        validationUrl: String? = nil,
        appealUrl: String? = nil,
        trajectoryId: String? = nil,
        durationMs: Int64 = 0,
        checkedAt: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.accountId = accountId
        self.email = email
        self.status = status
        self.message = message
        self.validationUrl = validationUrl
        self.appealUrl = appealUrl
        self.trajectoryId = trajectoryId
        self.durationMs = durationMs
        self.checkedAt = checkedAt
    }
}

public struct VerificationBatchRecord: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var startedAt: Int64
    public var finishedAt: Int64
    public var model: String
    public var results: [AccountVerificationResult]

    public init(
        id: String = UUID().uuidString.lowercased(),
        startedAt: Int64,
        finishedAt: Int64 = Int64(Date().timeIntervalSince1970),
        model: String,
        results: [AccountVerificationResult]
    ) {
        self.id = id
        self.startedAt = startedAt
        self.finishedAt = finishedAt
        self.model = model
        self.results = results
    }
}

public struct WakeupVerificationState: Codable, Sendable, Equatable {
    public var latestByAccount: [String: AccountVerificationResult]
    public var batches: [VerificationBatchRecord] // max 100

    public init(latestByAccount: [String: AccountVerificationResult] = [:], batches: [VerificationBatchRecord] = []) {
        self.latestByAccount = latestByAccount
        self.batches = batches
    }
}
