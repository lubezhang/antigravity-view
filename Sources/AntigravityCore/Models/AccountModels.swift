import CryptoKit
import Foundation

public enum AntigravityLaunchClient: String, Codable, CaseIterable, Sendable {
    case antigravity = "antigravity"
    case antigravityIDE = "antigravity_ide"
    case cli = "cli"

    public var displayName: String {
        switch self {
        case .antigravity: return "Antigravity Desktop"
        case .antigravityIDE: return "Antigravity IDE"
        case .cli: return "agy CLI"
        }
    }
}

public struct TokenData: Codable, Sendable, Equatable {
    public static let aicodeScope = "https://www.googleapis.com/auth/aicode"
    public static let placeholderProjectId = "aicode-consumers"

    public var accessToken: String
    public var refreshToken: String
    public var expiresIn: Int64
    public var expiryTimestamp: Int64
    public var tokenType: String
    public var idToken: String?
    public var email: String?
    public var sessionId: String?
    public var projectId: String?
    public var isGcpTos: Bool
    public var oauthClientKey: String?
    public var grantedScopes: String?

    enum CodingKeys: String, CodingKey {
        case accessToken = "access_token"
        case refreshToken = "refresh_token"
        case expiresIn = "expires_in"
        case expiryTimestamp = "expiry_timestamp"
        case tokenType = "token_type"
        case idToken = "id_token"
        case email
        case sessionId = "session_id"
        case projectId = "project_id"
        case isGcpTos = "is_gcp_tos"
        case oauthClientKey = "oauth_client_key"
        case grantedScopes = "granted_scopes"
    }

    public init(
        accessToken: String = "",
        refreshToken: String = "",
        expiresIn: Int64 = 3600,
        expiryTimestamp: Int64 = 0,
        tokenType: String = "Bearer",
        idToken: String? = nil,
        email: String? = nil,
        sessionId: String? = nil,
        projectId: String? = nil,
        isGcpTos: Bool = false,
        oauthClientKey: String? = "antigravity_enterprise",
        grantedScopes: String? = nil
    ) {
        self.accessToken = accessToken
        self.refreshToken = refreshToken
        self.expiresIn = expiresIn
        self.expiryTimestamp = expiryTimestamp
        self.tokenType = tokenType.isEmpty ? "Bearer" : tokenType
        self.idToken = idToken
        self.email = email
        self.sessionId = sessionId
        self.projectId = Self.sanitizeProjectId(projectId)
        self.isGcpTos = self.projectId == nil ? false : isGcpTos
        self.oauthClientKey = oauthClientKey
        self.grantedScopes = grantedScopes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.accessToken = try c.decodeIfPresent(String.self, forKey: .accessToken) ?? ""
        self.refreshToken = try c.decodeIfPresent(String.self, forKey: .refreshToken) ?? ""
        self.expiresIn = try c.decodeIfPresent(Int64.self, forKey: .expiresIn) ?? 3600
        self.expiryTimestamp = try c.decodeIfPresent(Int64.self, forKey: .expiryTimestamp) ?? 0
        let tt = try c.decodeIfPresent(String.self, forKey: .tokenType) ?? "Bearer"
        self.tokenType = tt.isEmpty ? "Bearer" : tt
        self.idToken = try c.decodeIfPresent(String.self, forKey: .idToken)
        self.email = try c.decodeIfPresent(String.self, forKey: .email)
        self.sessionId = try c.decodeIfPresent(String.self, forKey: .sessionId)
        let rawProj = try c.decodeIfPresent(String.self, forKey: .projectId)
        self.projectId = Self.sanitizeProjectId(rawProj)
        let rawTos = try c.decodeIfPresent(Bool.self, forKey: .isGcpTos) ?? false
        self.isGcpTos = self.projectId == nil ? false : rawTos
        self.oauthClientKey = try c.decodeIfPresent(String.self, forKey: .oauthClientKey)
        self.grantedScopes = try c.decodeIfPresent(String.self, forKey: .grantedScopes)
    }

    public static func sanitizeProjectId(_ value: String?) -> String? {
        guard let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty,
              trimmed.caseInsensitiveCompare(placeholderProjectId) != .orderedSame else {
            return nil
        }
        return trimmed
    }

    public func lacksAicodeScope() -> Bool {
        guard let scopes = grantedScopes?.trimmingCharacters(in: .whitespacesAndNewlines), !scopes.isEmpty else {
            return false
        }
        let parts = scopes.split(whereSeparator: \.isWhitespace).map(String.init)
        return !parts.contains(Self.aicodeScope)
    }
}

public struct ModelQuota: Codable, Sendable, Equatable, Hashable {
    public var name: String
    public var displayName: String?
    public var percentage: Int
    public var resetTime: String
    public var summaryExhausted: Bool?

    enum CodingKeys: String, CodingKey {
        case name
        case displayName = "display_name"
        case percentage
        case resetTime = "reset_time"
        case summaryExhausted = "summary_exhausted"
    }

    public init(
        name: String,
        displayName: String? = nil,
        percentage: Int,
        resetTime: String = "",
        summaryExhausted: Bool? = nil
    ) {
        self.name = name
        self.displayName = displayName
        self.percentage = max(0, min(100, percentage))
        self.resetTime = resetTime
        self.summaryExhausted = summaryExhausted
    }
}

public struct QuotaSummaryWindow: Codable, Sendable, Equatable, Hashable {
    public var id: String
    public var period: String // "5h" | "weekly" | other
    public var percentage: Int
    public var resetTime: String
    public var summaryExhausted: Bool?

    enum CodingKeys: String, CodingKey {
        case id
        case period
        case percentage
        case resetTime = "reset_time"
        case summaryExhausted = "summary_exhausted"
    }

    public init(id: String, period: String, percentage: Int, resetTime: String = "", summaryExhausted: Bool? = nil) {
        self.id = id
        self.period = period
        self.percentage = max(0, min(100, percentage))
        self.resetTime = resetTime
        self.summaryExhausted = summaryExhausted
    }
}

public struct QuotaSummaryGroup: Codable, Sendable, Equatable, Hashable {
    public var id: String
    public var name: String
    public var models: [String]
    public var windows: [QuotaSummaryWindow]

    public init(id: String, name: String, models: [String] = [], windows: [QuotaSummaryWindow] = []) {
        self.id = id
        self.name = name
        self.models = models
        self.windows = windows
    }
}

public struct CreditInfo: Codable, Sendable, Equatable, Hashable {
    public var creditType: String
    public var creditAmount: String?
    public var minimumCreditAmountForUsage: String?

    enum CodingKeys: String, CodingKey {
        case creditType = "credit_type"
        case creditAmount = "credit_amount"
        case minimumCreditAmountForUsage = "minimum_credit_amount_for_usage"
    }

    public init(creditType: String, creditAmount: String? = nil, minimumCreditAmountForUsage: String? = nil) {
        self.creditType = creditType
        self.creditAmount = creditAmount
        self.minimumCreditAmountForUsage = minimumCreditAmountForUsage
    }
}

public struct QuotaData: Codable, Sendable, Equatable {
    public var models: [ModelQuota]
    public var quotaSummaryGroups: [QuotaSummaryGroup]?
    public var credits: [CreditInfo]
    public var subscriptionTier: String?
    public var tierId: String?
    public var isGcpTos: Bool
    public var projectId: String?
    public var isForbidden: Bool
    public var queriedWithAgy: Bool?
    public var quotaDataStale: Bool
    public var quotaSummaryStale: Bool
    public var quotaSummaryUpdatedAt: Int64?
    public var lastUpdated: Int64

    enum CodingKeys: String, CodingKey {
        case models
        case quotaSummaryGroups = "quota_summary_groups"
        case credits
        case subscriptionTier = "subscription_tier"
        case tierId = "tier_id"
        case isGcpTos = "is_gcp_tos"
        case projectId = "project_id"
        case isForbidden = "is_forbidden"
        case queriedWithAgy = "queried_with_agy"
        case quotaDataStale = "quota_data_stale"
        case quotaSummaryStale = "quota_summary_stale"
        case quotaSummaryUpdatedAt = "quota_summary_updated_at"
        case lastUpdated = "last_updated"
    }

    public init(
        models: [ModelQuota] = [],
        quotaSummaryGroups: [QuotaSummaryGroup]? = nil,
        credits: [CreditInfo] = [],
        subscriptionTier: String? = nil,
        tierId: String? = nil,
        isGcpTos: Bool = false,
        projectId: String? = nil,
        isForbidden: Bool = false,
        queriedWithAgy: Bool? = nil,
        quotaDataStale: Bool = false,
        quotaSummaryStale: Bool = false,
        quotaSummaryUpdatedAt: Int64? = nil,
        lastUpdated: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.models = models
        self.quotaSummaryGroups = quotaSummaryGroups
        self.credits = credits
        self.subscriptionTier = subscriptionTier
        self.tierId = tierId
        self.isGcpTos = isGcpTos
        self.projectId = TokenData.sanitizeProjectId(projectId)
        self.isForbidden = isForbidden
        self.queriedWithAgy = queriedWithAgy
        self.quotaDataStale = quotaDataStale
        self.quotaSummaryStale = quotaSummaryStale
        self.quotaSummaryUpdatedAt = quotaSummaryUpdatedAt
        self.lastUpdated = lastUpdated
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.models = try c.decodeIfPresent([ModelQuota].self, forKey: .models) ?? []
        self.quotaSummaryGroups = try c.decodeIfPresent([QuotaSummaryGroup].self, forKey: .quotaSummaryGroups)
        self.credits = try c.decodeIfPresent([CreditInfo].self, forKey: .credits) ?? []
        self.subscriptionTier = try c.decodeIfPresent(String.self, forKey: .subscriptionTier)
        self.tierId = try c.decodeIfPresent(String.self, forKey: .tierId)
        self.isGcpTos = try c.decodeIfPresent(Bool.self, forKey: .isGcpTos) ?? false
        self.projectId = TokenData.sanitizeProjectId(try c.decodeIfPresent(String.self, forKey: .projectId))
        self.isForbidden = try c.decodeIfPresent(Bool.self, forKey: .isForbidden) ?? false
        self.queriedWithAgy = try c.decodeIfPresent(Bool.self, forKey: .queriedWithAgy)
        self.quotaDataStale = try c.decodeIfPresent(Bool.self, forKey: .quotaDataStale) ?? false
        self.quotaSummaryStale = try c.decodeIfPresent(Bool.self, forKey: .quotaSummaryStale) ?? false
        self.quotaSummaryUpdatedAt = try c.decodeIfPresent(Int64.self, forKey: .quotaSummaryUpdatedAt)
        self.lastUpdated = try c.decodeIfPresent(Int64.self, forKey: .lastUpdated) ?? 0
    }

    public var totalAvailableCredits: Double? {
        var total = 0.0
        var hasValid = false
        for credit in credits {
            guard let raw = credit.creditAmount?.replacingOccurrences(of: ",", with: "").trimmingCharacters(in: .whitespacesAndNewlines),
                  let val = Double(raw), val.isFinite, val >= 0 else { continue }
            total += val
            hasValid = true
        }
        return hasValid ? total : nil
    }
}

public struct QuotaErrorInfo: Codable, Sendable, Equatable {
    public var code: Int?
    public var message: String
    public var reason: String?
    public var validationUrl: String?
    public var appealUrl: String?
    public var trajectoryId: String?
    public var timestamp: Int64

    enum CodingKeys: String, CodingKey {
        case code, message, reason
        case validationUrl = "validation_url"
        case appealUrl = "appeal_url"
        case trajectoryId = "trajectory_id"
        case timestamp
    }

    public init(
        code: Int? = nil,
        message: String,
        reason: String? = nil,
        validationUrl: String? = nil,
        appealUrl: String? = nil,
        trajectoryId: String? = nil,
        timestamp: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.code = code
        self.message = message
        self.reason = reason
        self.validationUrl = validationUrl
        self.appealUrl = appealUrl
        self.trajectoryId = trajectoryId
        self.timestamp = timestamp
    }
}

public struct AgyQuotaCheckError: Codable, Sendable, Equatable {
    public var reason: String
    public var detail: String
    public var exitCode: Int32?
    public var cli: String?

    enum CodingKeys: String, CodingKey {
        case reason, detail
        case exitCode = "exit_code"
        case cli
    }

    public init(reason: String, detail: String, exitCode: Int32? = nil, cli: String? = nil) {
        self.reason = reason
        self.detail = detail
        self.exitCode = exitCode
        self.cli = cli
    }
}

public struct AgyQuotaCheck: Codable, Sendable, Equatable {
    public var startedAt: Int64 // microseconds
    public var error: AgyQuotaCheckError?
    public var fallbackSucceeded: Bool

    enum CodingKeys: String, CodingKey {
        case startedAt = "started_at"
        case error
        case fallbackSucceeded = "fallback_succeeded"
    }

    public init(startedAt: Int64 = Int64(Date().timeIntervalSince1970 * 1_000_000), error: AgyQuotaCheckError? = nil, fallbackSucceeded: Bool = false) {
        self.startedAt = startedAt
        self.error = error
        self.fallbackSucceeded = fallbackSucceeded
    }
}

public struct Account: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var email: String
    public var name: String?
    public var createdAt: Int64
    public var lastUsed: Int64
    public var lastSwitchedAt: Int64?

    public var tags: [String]
    public var notes: String?

    // Local encrypted sensitive credentials
    public var twoFactorSecret: String?
    public var accountPassword: String?
    public var phoneNumber: String?
    public var mailUrl: String?
    public var auxEmail: String?

    // Status & risk control
    public var pendingOAuth: Bool
    public var disabled: Bool
    public var disabledReason: String?
    public var disabledAt: Int64?
    public var protectedModels: Set<String>
    public var quotaError: QuotaErrorInfo?
    public var agyQuotaCheck: AgyQuotaCheck?

    // Core payload
    public var token: TokenData
    public var quota: QuotaData?
    public var usageUpdatedAt: Int64?

    // Internal guard fields
    public var storageGeneration: String?
    /// Legacy egress proxy URL: persisted ONLY in local encrypted file, NEVER serialized to IPC/WS/export.
    public var egressProxyUrl: String?

    enum CodingKeys: String, CodingKey {
        case id, email, name
        case createdAt = "created_at"
        case lastUsed = "last_used"
        case lastSwitchedAt = "last_switched_at"
        case tags, notes
        case twoFactorSecret = "two_factor_secret"
        case accountPassword = "account_password"
        case phoneNumber = "phone_number"
        case mailUrl = "mail_url"
        case auxEmail = "aux_email"
        case pendingOAuth = "pending_oauth"
        case disabled
        case disabledReason = "disabled_reason"
        case disabledAt = "disabled_at"
        case protectedModels = "protected_models"
        case quotaError = "quota_error"
        case agyQuotaCheck = "agy_quota_check"
        case token, quota
        case usageUpdatedAt = "usage_updated_at"
        case storageGeneration = "storage_generation"
        case egressProxyUrl = "egress_proxy_url"
    }

    public init(
        id: String? = nil,
        email: String,
        name: String? = nil,
        createdAt: Int64 = Int64(Date().timeIntervalSince1970),
        lastUsed: Int64 = Int64(Date().timeIntervalSince1970),
        lastSwitchedAt: Int64? = nil,
        tags: [String] = [],
        notes: String? = nil,
        twoFactorSecret: String? = nil,
        accountPassword: String? = nil,
        phoneNumber: String? = nil,
        mailUrl: String? = nil,
        auxEmail: String? = nil,
        pendingOAuth: Bool = false,
        disabled: Bool = false,
        disabledReason: String? = nil,
        disabledAt: Int64? = nil,
        protectedModels: Set<String> = [],
        quotaError: QuotaErrorInfo? = nil,
        agyQuotaCheck: AgyQuotaCheck? = nil,
        token: TokenData = TokenData(),
        quota: QuotaData? = nil,
        usageUpdatedAt: Int64? = nil,
        storageGeneration: String? = UUID().uuidString.lowercased(),
        egressProxyUrl: String? = nil
    ) {
        let normalizedEmail = email.trimmingCharacters(in: .whitespacesAndNewlines)
        self.id = id ?? Self.deterministicId(forEmail: normalizedEmail)
        self.email = normalizedEmail
        self.name = name
        self.createdAt = createdAt
        self.lastUsed = lastUsed
        self.lastSwitchedAt = lastSwitchedAt
        self.tags = Self.normalizeTags(tags)
        self.notes = notes
        self.twoFactorSecret = twoFactorSecret
        self.accountPassword = accountPassword
        self.phoneNumber = phoneNumber
        self.mailUrl = mailUrl
        self.auxEmail = auxEmail
        self.pendingOAuth = pendingOAuth
        self.disabled = disabled
        self.disabledReason = disabledReason
        self.disabledAt = disabledAt
        self.protectedModels = protectedModels
        self.quotaError = quotaError
        self.agyQuotaCheck = agyQuotaCheck
        self.token = token
        self.quota = quota
        self.usageUpdatedAt = usageUpdatedAt
        self.storageGeneration = storageGeneration
        self.egressProxyUrl = egressProxyUrl
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let email = (try c.decodeIfPresent(String.self, forKey: .email) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.email = email
        self.id = try c.decodeIfPresent(String.self, forKey: .id) ?? Self.deterministicId(forEmail: email)
        self.name = try c.decodeIfPresent(String.self, forKey: .name)
        let now = Int64(Date().timeIntervalSince1970)
        self.createdAt = try c.decodeIfPresent(Int64.self, forKey: .createdAt) ?? now
        self.lastUsed = try c.decodeIfPresent(Int64.self, forKey: .lastUsed) ?? self.createdAt
        self.lastSwitchedAt = try c.decodeIfPresent(Int64.self, forKey: .lastSwitchedAt)
        self.tags = Self.normalizeTags(try c.decodeIfPresent([String].self, forKey: .tags) ?? [])
        self.notes = try c.decodeIfPresent(String.self, forKey: .notes)
        self.twoFactorSecret = try c.decodeIfPresent(String.self, forKey: .twoFactorSecret)
        self.accountPassword = try c.decodeIfPresent(String.self, forKey: .accountPassword)
        self.phoneNumber = try c.decodeIfPresent(String.self, forKey: .phoneNumber)
        self.mailUrl = try c.decodeIfPresent(String.self, forKey: .mailUrl)
        self.auxEmail = try c.decodeIfPresent(String.self, forKey: .auxEmail)
        self.pendingOAuth = try c.decodeIfPresent(Bool.self, forKey: .pendingOAuth) ?? false
        self.disabled = try c.decodeIfPresent(Bool.self, forKey: .disabled) ?? false
        self.disabledReason = try c.decodeIfPresent(String.self, forKey: .disabledReason)
        self.disabledAt = try c.decodeIfPresent(Int64.self, forKey: .disabledAt)
        self.protectedModels = try c.decodeIfPresent(Set<String>.self, forKey: .protectedModels) ?? []
        self.quotaError = try c.decodeIfPresent(QuotaErrorInfo.self, forKey: .quotaError)
        self.agyQuotaCheck = try c.decodeIfPresent(AgyQuotaCheck.self, forKey: .agyQuotaCheck)
        self.token = try c.decodeIfPresent(TokenData.self, forKey: .token) ?? TokenData()
        self.quota = try c.decodeIfPresent(QuotaData.self, forKey: .quota)
        self.usageUpdatedAt = try c.decodeIfPresent(Int64.self, forKey: .usageUpdatedAt)
        self.storageGeneration = try c.decodeIfPresent(String.self, forKey: .storageGeneration)
        self.egressProxyUrl = try c.decodeIfPresent(String.self, forKey: .egressProxyUrl)
    }

    public static func deterministicId(forEmail email: String) -> String {
        let normalized = email.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let digest = Insecure.MD5.hash(data: Data(normalized.utf8))
        let hex = digest.map { String(format: "%02x", $0) }.joined()
        return "antigravity_\(hex)"
    }

    public static func normalizeTags(_ raw: [String]) -> [String] {
        var seen = Set<String>()
        var result: [String] = []
        for t in raw {
            let clean = String(t.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().prefix(20))
            guard !clean.isEmpty, seen.insert(clean).inserted else { continue }
            result.append(clean)
            if result.count >= 10 { break }
        }
        return result
    }

    /// Return a redacted copy suitable for external export (never contains `egressProxyUrl`; strips sensitive notes unless opted in).
    public func sanitizedForExport(includeSensitiveNotes: Bool) -> Account {
        var copy = self
        copy.egressProxyUrl = nil
        if !includeSensitiveNotes {
            copy.twoFactorSecret = nil
            copy.accountPassword = nil
            copy.phoneNumber = nil
            copy.mailUrl = nil
            copy.auxEmail = nil
        }
        return copy
    }

    public var maskedEmail: String {
        let parts = email.split(separator: "@", maxSplits: 1)
        guard parts.count == 2 else { return "***" }
        let local = String(parts[0])
        let domain = String(parts[1])
        if local.count <= 2 {
            return "\(local.prefix(1))***@\(domain)"
        }
        return "\(local.prefix(2))***\(local.suffix(1))@\(domain)"
    }

    public var isTosViolation: Bool {
        disabledReason?.lowercased().contains("tos_violation") == true
    }

    public var isVerificationRequired: Bool {
        disabledReason?.lowercased().contains("verification_required") == true
    }

    public var isSubscriptionRequired: Bool {
        disabledReason?.lowercased().contains("subscription_required") == true
    }

    public var isInvalidGrant: Bool {
        disabledReason?.lowercased().contains("invalid_grant") == true
    }
}

public struct AccountSummary: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var email: String
    public var name: String?
    public var createdAt: Int64
    public var lastUsed: Int64

    enum CodingKeys: String, CodingKey {
        case id, email, name
        case createdAt = "created_at"
        case lastUsed = "last_used"
    }

    public init(id: String, email: String, name: String? = nil, createdAt: Int64, lastUsed: Int64) {
        self.id = id
        self.email = email
        self.name = name
        self.createdAt = createdAt
        self.lastUsed = lastUsed
    }

    public init(from account: Account) {
        self.id = account.id
        self.email = account.email
        self.name = account.name
        self.createdAt = account.createdAt
        self.lastUsed = account.lastUsed
    }
}

public struct AccountIndex: Codable, Sendable, Equatable {
    public var version: String
    public var accounts: [AccountSummary]
    public var currentAccountId: String?

    enum CodingKeys: String, CodingKey {
        case version, accounts
        case currentAccountId = "current_account_id"
    }

    public init(version: String = "2.0", accounts: [AccountSummary] = [], currentAccountId: String? = nil) {
        self.version = version
        self.accounts = accounts
        self.currentAccountId = currentAccountId
    }
}

public struct CurrentAccountPointer: Codable, Sendable, Equatable {
    public var accountId: String?
    public var email: String?
    public var updatedAt: Int64

    enum CodingKeys: String, CodingKey {
        case accountId = "account_id"
        case email
        case updatedAt = "updated_at"
    }

    public init(accountId: String?, email: String?, updatedAt: Int64 = Int64(Date().timeIntervalSince1970)) {
        self.accountId = accountId
        self.email = email
        self.updatedAt = updatedAt
    }
}
