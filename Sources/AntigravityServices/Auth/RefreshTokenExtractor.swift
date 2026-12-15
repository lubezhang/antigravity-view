import AntigravityCore
import Foundation

public enum RefreshTokenSource: String, Codable, Sendable, Equatable {
    case accountStore = "account_store"
    case localStandaloneFallback = "local_standalone_fallback"
    case localCliFallback = "local_cli_fallback"
    case localIdeStateDb = "local_ide_state_db"
    case localKeychain = "local_keychain"
    case missing = "missing"

    public var displayName: String {
        switch self {
        case .accountStore: return "账号库"
        case .localStandaloneFallback: return "本机回退文件"
        case .localCliFallback: return "agy CLI 凭据"
        case .localIdeStateDb: return "IDE state.vscdb"
        case .localKeychain: return "macOS Keychain"
        case .missing: return "未获取"
        }
    }
}

public enum RefreshTokenExportFormat: String, CaseIterable, Identifiable, Sendable {
    case emailAndToken = "email_and_token"
    case tokenOnly = "token_only"
    case json = "json"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .emailAndToken: return "邮箱----RT"
        case .tokenOnly: return "仅 RT（每行一条）"
        case .json: return "JSON"
        }
    }

    public var fileExtension: String {
        switch self {
        case .json: return "json"
        case .emailAndToken, .tokenOnly: return "txt"
        }
    }
}

public struct ExtractedRefreshToken: Identifiable, Sendable, Equatable {
    public var id: String { accountId }
    public let accountId: String
    public let email: String
    public let name: String?
    public let tier: NormalizedTier
    public let isCurrent: Bool
    public let isDisabled: Bool
    public let pendingOAuth: Bool
    public let refreshToken: String
    public let source: RefreshTokenSource
    public let tags: [String]

    public var hasToken: Bool { !refreshToken.isEmpty }
    public var maskedToken: String { RefreshTokenExtractor.mask(refreshToken) }
    public var isRecoveredFromLocalFallback: Bool {
        hasToken && source != .accountStore
    }

    public init(
        accountId: String,
        email: String,
        name: String?,
        tier: NormalizedTier,
        isCurrent: Bool,
        isDisabled: Bool,
        pendingOAuth: Bool,
        refreshToken: String,
        source: RefreshTokenSource,
        tags: [String]
    ) {
        self.accountId = accountId
        self.email = email
        self.name = name
        self.tier = tier
        self.isCurrent = isCurrent
        self.isDisabled = isDisabled
        self.pendingOAuth = pendingOAuth
        self.refreshToken = refreshToken
        self.source = source
        self.tags = tags
    }
}

/// Extracts, masks, optionally recovers (from local client files / Keychain), and formats Refresh Tokens (RT) for managed accounts.
public enum RefreshTokenExtractor {
    private struct LocalCandidate: Sendable {
        let refreshToken: String
        let email: String?
        let source: RefreshTokenSource
    }

    private struct ExportJSONRow: Codable {
        let email: String
        let name: String?
        let tier: String
        let refreshToken: String
        let source: String

        enum CodingKeys: String, CodingKey {
            case email, name, tier, source
            case refreshToken = "refresh_token"
        }
    }

    /// Mask a refresh token for safe on-screen display while keeping recognizable prefix/suffix characters.
    public static func mask(_ rawToken: String) -> String {
        let token = rawToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !token.isEmpty else { return "" }
        let count = token.count
        if count <= 4 {
            return "••••"
        }
        if count <= 8 {
            return "\(token.prefix(2))••••"
        }
        if count <= 18 {
            return "\(token.prefix(4))••••\(token.suffix(4))"
        }
        return "\(token.prefix(10))••••••\(token.suffix(6))"
    }

    /// Best-effort decode of the `email` claim from an OIDC JWT `id_token` without verifying signatures.
    public static func extractEmailFromIdToken(_ idToken: String?) -> String? {
        guard let idToken else { return nil }
        let parts = idToken.split(separator: ".")
        guard parts.count >= 2 else { return nil }
        var b64 = String(parts[1])
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = b64.count % 4
        if remainder != 0 {
            b64 += String(repeating: "=", count: 4 - remainder)
        }
        guard let data = Data(base64Encoded: b64),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let email = obj["email"] as? String else {
            return nil
        }
        let clean = email.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return clean.isEmpty ? nil : clean
    }

    /// Extract Refresh Tokens for every provided account.
    /// - Parameters:
    ///   - accounts: Accounts to extract RTs for.
    ///   - currentAccountId: Currently active account ID (used to disambiguate local fallback credentials lacking an email claim).
    ///   - includeLocalFallback: If true, reads local fallback credential files and IDE `state.vscdb` for accounts whose stored RT is empty. Never touches Keychain unless `includeKeychain` is also true.
    ///   - includeKeychain: If true, also checks macOS Keychain (`gemini/antigravity`) for missing RTs.
    public static func extractAll(
        accounts: [Account],
        currentAccountId: String?,
        includeLocalFallback: Bool = false,
        includeKeychain: Bool = false,
        standaloneFallbackURL: URL = MacOSCredentialService.standaloneFallbackURL,
        cliTokenFileURL: URL = MacOSCredentialService.cliTokenFileURL,
        ideStateDbURL: URL = StateVscdbInjector.stateDbURL(forUserDataDir: MacOSProcessController.defaultUserDataDir(for: .ide))
    ) -> [ExtractedRefreshToken] {
        let needsLocalFallback = includeLocalFallback && accounts.contains {
            $0.token.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }

        let candidates: [LocalCandidate] = needsLocalFallback
            ? loadLocalCandidates(
                includeKeychain: includeKeychain,
                standaloneFallbackURL: standaloneFallbackURL,
                cliTokenFileURL: cliTokenFileURL,
                ideStateDbURL: ideStateDbURL
            )
            : []

        return accounts.map { acc in
            let isCurrent = acc.id == currentAccountId
            let tier = TierNormalizer.normalize(
                acc.quota.map(QuotaProjection.effectiveNow)?.subscriptionTier ?? acc.quota?.subscriptionTier
            )
            let stored = acc.token.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
            if !stored.isEmpty {
                return ExtractedRefreshToken(
                    accountId: acc.id,
                    email: acc.email,
                    name: acc.name,
                    tier: tier,
                    isCurrent: isCurrent,
                    isDisabled: acc.disabled,
                    pendingOAuth: acc.pendingOAuth,
                    refreshToken: stored,
                    source: .accountStore,
                    tags: acc.tags
                )
            }

            if let matched = matchLocalCandidate(for: acc, isCurrent: isCurrent, candidates: candidates) {
                return ExtractedRefreshToken(
                    accountId: acc.id,
                    email: acc.email,
                    name: acc.name,
                    tier: tier,
                    isCurrent: isCurrent,
                    isDisabled: acc.disabled,
                    pendingOAuth: acc.pendingOAuth,
                    refreshToken: matched.refreshToken,
                    source: matched.source,
                    tags: acc.tags
                )
            }

            return ExtractedRefreshToken(
                accountId: acc.id,
                email: acc.email,
                name: acc.name,
                tier: tier,
                isCurrent: isCurrent,
                isDisabled: acc.disabled,
                pendingOAuth: acc.pendingOAuth,
                refreshToken: "",
                source: .missing,
                tags: acc.tags
            )
        }
    }

    /// Format extracted Refresh Tokens for clipboard copy or file export (only includes accounts with a valid RT).
    public static func formatExport(_ items: [ExtractedRefreshToken], format: RefreshTokenExportFormat) -> String {
        let valid = items.filter(\.hasToken)
        switch format {
        case .emailAndToken:
            return valid.map { "\($0.email)----\($0.refreshToken)" }.joined(separator: "\n")
        case .tokenOnly:
            return valid.map(\.refreshToken).joined(separator: "\n")
        case .json:
            let rows = valid.map {
                ExportJSONRow(
                    email: $0.email,
                    name: $0.name,
                    tier: $0.tier.label,
                    refreshToken: $0.refreshToken,
                    source: $0.source.rawValue
                )
            }
            guard let data = try? JSONEncoder.prettySorted.encode(rows),
                  let text = String(data: data, encoding: .utf8) else {
                return "[]"
            }
            return text
        }
    }

    // MARK: - Local Credential Candidate Loading

    private static func loadLocalCandidates(
        includeKeychain: Bool,
        standaloneFallbackURL: URL,
        cliTokenFileURL: URL,
        ideStateDbURL: URL
    ) -> [LocalCandidate] {
        var result: [LocalCandidate] = []

        if includeKeychain, let payload = MacOSCredentialService.readKeychainSharedPayload() {
            let rt = payload.token.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
            if !rt.isEmpty {
                let email = normalizedEmail(payload.idTokenEmail) ?? extractEmailFromIdToken(payload.idToken)
                result.append(LocalCandidate(refreshToken: rt, email: email, source: .localKeychain))
            }
        }

        if let candidate = readFallbackFileCandidate(at: standaloneFallbackURL, source: .localStandaloneFallback) {
            result.append(candidate)
        }

        if let candidate = readFallbackFileCandidate(at: cliTokenFileURL, source: .localCliFallback) {
            result.append(candidate)
        }

        if let candidate = readStateVscdbCandidate(at: ideStateDbURL) {
            result.append(candidate)
        }

        return result
    }

    private static func matchLocalCandidate(
        for account: Account,
        isCurrent: Bool,
        candidates: [LocalCandidate]
    ) -> LocalCandidate? {
        let targetEmail = account.email.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        // 1. Prefer strict email match so we never associate another account's RT.
        if !targetEmail.isEmpty,
           let exact = candidates.first(where: { $0.email == targetEmail }) {
            return exact
        }
        // 2. If a local credential carries no email metadata, only associate it with the active current account.
        if isCurrent,
           let currentFallback = candidates.first(where: { $0.email == nil }) {
            return currentFallback
        }
        return nil
    }

    private static func readFallbackFileCandidate(at url: URL, source: RefreshTokenSource) -> LocalCandidate? {
        guard let data = try? Data(contentsOf: url),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let tok = dict["token"] as? [String: Any],
              let rawRT = tok["refresh_token"] as? String else {
            return nil
        }
        let rt = rawRT.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rt.isEmpty else { return nil }
        let email = normalizedEmail(dict["id_token_email"] as? String)
            ?? extractEmailFromIdToken(dict["id_token"] as? String)
        return LocalCandidate(refreshToken: rt, email: email, source: source)
    }

    private static func readStateVscdbCandidate(at dbURL: URL) -> LocalCandidate? {
        guard FileManager.default.fileExists(atPath: dbURL.path),
              let roDb = try? SQLiteDatabase(url: dbURL, readOnly: true, busyTimeoutMs: 200) else {
            return nil
        }
        let rows = try? roDb.query(
            "SELECT value FROM ItemTable WHERE key = ?",
            bindings: [.text(StateVscdbProto.oauthTokenKey)]
        ) { $0.string(0) }
        guard let base64 = rows?.first ?? nil,
              let info = StateVscdbProto.extractOAuthTokenInfo(fromTopicBase64: base64) else {
            return nil
        }
        let rt = info.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rt.isEmpty else { return nil }
        let email = extractEmailFromIdToken(info.idToken)
        return LocalCandidate(refreshToken: rt, email: email, source: .localIdeStateDb)
    }

    private static func normalizedEmail(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return clean.isEmpty ? nil : clean
    }
}
