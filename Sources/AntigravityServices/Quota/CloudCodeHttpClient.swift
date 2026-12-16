import AntigravityCore
import Foundation

public struct LoadCodeAssistResult: Sendable, Equatable {
    public var projectId: String?
    public var subscriptionTier: String?
    public var tierId: String?
    public var isGcpTos: Bool
    public var credits: [CreditInfo]
    public var onboardTierCandidate: String?

    public init(
        projectId: String? = nil,
        subscriptionTier: String? = nil,
        tierId: String? = nil,
        isGcpTos: Bool = false,
        credits: [CreditInfo] = [],
        onboardTierCandidate: String? = nil
    ) {
        self.projectId = projectId
        self.subscriptionTier = subscriptionTier
        self.tierId = tierId
        self.isGcpTos = isGcpTos
        self.credits = credits
        self.onboardTierCandidate = onboardTierCandidate
    }
}

/// Cloud Code HTTP API client (`loadCodeAssist`, `onboardUser` 500ms polling, `fetchAvailableModels`, `retrieveUserQuotaSummary`).
public final class CloudCodeHttpClient: Sendable {
    public static let prodBaseURL = "https://cloudcode-pa.googleapis.com"
    public static let dailyBaseURL = "https://daily-cloudcode-pa.googleapis.com"
    public static let sandboxBaseURL = "https://autopush-cloudcode-pa.sandbox.googleapis.com"
    public static let defaultCL = "1003475615"

    public init() {}

    public static func resolveBaseURL(isGcpTos: Bool, projectId: String?) -> String {
        let env = ProcessInfo.processInfo.environment
        if let ov = env["ANTIGRAVITY_CLOUD_CODE_URL_OVERRIDE"]?.trimmingCharacters(in: .whitespacesAndNewlines), !ov.isEmpty {
            return ov.hasSuffix("/") ? String(ov.dropLast()) : ov
        }
        if isGcpTos, TokenData.sanitizeProjectId(projectId) != nil {
            return prodBaseURL
        }
        if let internalFlag = env["ANTIGRAVITY_IS_GOOGLE_INTERNAL"]?.lowercased(),
           ["1", "true", "yes"].contains(internalFlag),
           let q = env["ANTIGRAVITY_APP_QUALITY"]?.lowercased(),
           ["insider", "dev"].contains(q) {
            return sandboxBaseURL
        }
        return dailyBaseURL
    }

    public static var macOSArch: String {
        #if arch(arm64)
        return "arm64"
        #else
        return "amd64"
        #endif
    }

    public static var macOSPlatformEnum: String {
        #if arch(arm64)
        return "DARWIN_ARM64"
        #else
        return "DARWIN_AMD64"
        #endif
    }

    public static func effectiveIdeVersion(configuredIdePath: String? = nil) -> String {
        let minVer = SemVer(2, 25, 0)
        if let detected = ClientDetector.detectDesktop(configuredPath: configuredIdePath).semVer, detected > minVer {
            return detected.description
        }
        return minVer.description
    }

    public static func loadCodeAssistUserAgent(ideVersion: String) -> String {
        "antigravity/\(ideVersion) darwin/\(macOSArch) google-api-nodejs-client/10.3.0"
    }

    public static func cloudCodeUserAgent(ideVersion: String) -> String {
        "antigravity/\(ideVersion) (aidev_client; os_type=darwin; arch=\(macOSArch); cl=\(defaultCL))"
    }

    public static func buildMetadata(ideVersion: String, projectId: String?) -> [String: Any] {
        var meta: [String: Any] = [
            "ideName": "antigravity",
            "ideType": "ANTIGRAVITY",
            "ideVersion": ideVersion,
            "pluginVersion": "1.0.0",
            "platform": macOSPlatformEnum,
            "updateChannel": "stable",
            "pluginType": "GEMINI"
        ]
        if let pid = TokenData.sanitizeProjectId(projectId) {
            meta["duetProject"] = pid
        }
        return meta
    }

    public static func fallbackBaseURL(for primaryBaseURL: String) -> String? {
        let env = ProcessInfo.processInfo.environment
        if let ov = env["ANTIGRAVITY_CLOUD_CODE_URL_OVERRIDE"]?.trimmingCharacters(in: .whitespacesAndNewlines), !ov.isEmpty {
            return nil
        }
        if primaryBaseURL == dailyBaseURL { return prodBaseURL }
        if primaryBaseURL == prodBaseURL { return dailyBaseURL }
        return nil
    }

    public static func makeSession(proxyEnv: [String: String]) -> (session: URLSession, shouldInvalidate: Bool) {
        guard !proxyEnv.isEmpty else { return (.shared, false) }
        let noProxy = (proxyEnv["NO_PROXY"] ?? proxyEnv["no_proxy"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if noProxy == "*" {
            let cfg = URLSessionConfiguration.ephemeral
            cfg.connectionProxyDictionary = [:]
            return (URLSession(configuration: cfg), true)
        }
        let rawProxy = proxyEnv["HTTPS_PROXY"]
            ?? proxyEnv["https_proxy"]
            ?? proxyEnv["HTTP_PROXY"]
            ?? proxyEnv["http_proxy"]
            ?? proxyEnv["ALL_PROXY"]
            ?? proxyEnv["all_proxy"]
        if let rawProxy, let dict = parseProxyDictionary(rawProxy) {
            let cfg = URLSessionConfiguration.ephemeral
            cfg.connectionProxyDictionary = dict
            return (URLSession(configuration: cfg), true)
        }
        return (.shared, false)
    }

    private static func parseProxyDictionary(_ raw: String) -> [AnyHashable: Any]? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let normalized = trimmed.contains("://") ? trimmed : "http://\(trimmed)"
        guard let comps = URLComponents(string: normalized),
              let host = comps.host, !host.isEmpty,
              let port = comps.port, port > 0 else {
            return nil
        }
        let scheme = (comps.scheme ?? "http").lowercased()
        if scheme.hasPrefix("socks") {
            return [
                kCFNetworkProxiesSOCKSEnable as String: 1,
                kCFNetworkProxiesSOCKSProxy as String: host,
                kCFNetworkProxiesSOCKSPort as String: port
            ]
        }
        return [
            kCFNetworkProxiesHTTPEnable as String: 1,
            kCFNetworkProxiesHTTPProxy as String: host,
            kCFNetworkProxiesHTTPPort as String: port,
            kCFNetworkProxiesHTTPSEnable as String: 1,
            kCFNetworkProxiesHTTPSProxy as String: host,
            kCFNetworkProxiesHTTPSPort as String: port
        ]
    }

    public func loadCodeAssist(
        accessToken: String,
        projectId: String?,
        isGcpTos: Bool,
        timeoutSeconds: TimeInterval = 15,
        session: URLSession? = nil,
        proxyEnv: [String: String] = [:]
    ) async throws -> LoadCodeAssistResult {
        let resolvedSession: URLSession
        let shouldInvalidate: Bool
        if let session {
            resolvedSession = session
            shouldInvalidate = false
        } else {
            let built = Self.makeSession(proxyEnv: proxyEnv)
            resolvedSession = built.session
            shouldInvalidate = built.shouldInvalidate
        }
        defer {
            if shouldInvalidate {
                resolvedSession.finishTasksAndInvalidate()
            }
        }

        let primaryBaseURL = Self.resolveBaseURL(isGcpTos: isGcpTos, projectId: projectId)
        do {
            let primaryResult = try await performLoadCodeAssist(
                baseURL: primaryBaseURL,
                accessToken: accessToken,
                projectId: projectId,
                isGcpTos: isGcpTos,
                timeoutSeconds: timeoutSeconds,
                session: resolvedSession
            )
            if !TierNormalizer.isValidTierString(primaryResult.subscriptionTier),
               let altBaseURL = Self.fallbackBaseURL(for: primaryBaseURL),
               let altResult = try? await performLoadCodeAssist(
                baseURL: altBaseURL,
                accessToken: accessToken,
                projectId: primaryResult.projectId ?? projectId,
                isGcpTos: primaryResult.isGcpTos,
                timeoutSeconds: timeoutSeconds,
                session: resolvedSession
               ),
               TierNormalizer.isValidTierString(altResult.subscriptionTier) {
                return altResult
            }
            return primaryResult
        } catch {
            if let altBaseURL = Self.fallbackBaseURL(for: primaryBaseURL) {
                return try await performLoadCodeAssist(
                    baseURL: altBaseURL,
                    accessToken: accessToken,
                    projectId: projectId,
                    isGcpTos: isGcpTos,
                    timeoutSeconds: timeoutSeconds,
                    session: resolvedSession
                )
            }
            throw error
        }
    }

    private func performLoadCodeAssist(
        baseURL: String,
        accessToken: String,
        projectId: String?,
        isGcpTos: Bool,
        timeoutSeconds: TimeInterval,
        session: URLSession
    ) async throws -> LoadCodeAssistResult {
        let ideVer = Self.effectiveIdeVersion()
        var body: [String: Any] = [
            "metadata": Self.buildMetadata(ideVersion: ideVer, projectId: projectId),
            "mode": "FULL_ELIGIBILITY_CHECK"
        ]
        if let pid = TokenData.sanitizeProjectId(projectId) {
            body["cloudaicompanionProject"] = pid
        }

        var req = URLRequest(url: URL(string: "\(baseURL)/v1internal:loadCodeAssist")!)
        req.httpMethod = "POST"
        req.timeoutInterval = timeoutSeconds
        req.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue(Self.loadCodeAssistUserAgent(ideVersion: ideVer), forHTTPHeaderField: "User-Agent")
        let nodeVer = ProcessInfo.processInfo.environment["AG_LOAD_CODE_ASSIST_NODE_VERSION"] ?? "22.21.1"
        req.setValue("gl-node/\(nodeVer)", forHTTPHeaderField: "x-goog-api-client")
        req.setValue("*/*", forHTTPHeaderField: "Accept")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, resp) = try await session.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw parseGoogleAPIError(status: status, data: data, email: nil)
        }
        return Self.parseLoadCodeAssistResponse(
            data: data,
            fallbackProjectId: projectId,
            fallbackIsGcpTos: isGcpTos
        )
    }

    public static func parseLoadCodeAssistResponse(
        data: Data,
        fallbackProjectId: String?,
        fallbackIsGcpTos: Bool
    ) -> LoadCodeAssistResult {
        guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return LoadCodeAssistResult(
                projectId: TokenData.sanitizeProjectId(fallbackProjectId),
                subscriptionTier: nil,
                tierId: nil,
                isGcpTos: fallbackIsGcpTos,
                credits: [],
                onboardTierCandidate: nil
            )
        }

        let extractedProject = extractProjectId(from: obj["cloudaicompanionProject"]) ?? TokenData.sanitizeProjectId(fallbackProjectId)
        let paidTier = obj["paidTier"] as? [String: Any]
        let currentTier = obj["currentTier"] as? [String: Any]
        let allowedTiers = (obj["allowedTiers"] as? [[String: Any]]) ?? []

        let subTier = pickValidTier(from: paidTier) ?? pickValidTier(from: currentTier)
        let tierId = nonEmptyString(paidTier?["id"]) ?? nonEmptyString(currentTier?["id"])

        var resolvedGcpTos = false
        if let u = currentTier?["usesGcpTos"] as? Bool {
            resolvedGcpTos = u
        } else if let cid = currentTier?["id"] as? String,
                  let match = allowedTiers.first(where: { ($0["id"] as? String) == cid }),
                  let u = match["usesGcpTos"] as? Bool {
            resolvedGcpTos = u
        }
        if extractedProject == nil { resolvedGcpTos = false }

        var credits: [CreditInfo] = []
        if let avail = paidTier?["availableCredits"] as? [[String: Any]] {
            for c in avail {
                if let ct = c["creditType"] as? String, !ct.isEmpty,
                   let ca = c["creditAmount"] as? String, !ca.isEmpty {
                    credits.append(CreditInfo(
                        creditType: ct,
                        creditAmount: ca,
                        minimumCreditAmountForUsage: c["minimumCreditAmountForUsage"] as? String
                    ))
                }
            }
        }

        let onboardTier = (allowedTiers.first(where: { ($0["isDefault"] as? Bool) == true })?["id"] as? String)
            ?? (allowedTiers.first(where: { ($0["id"] as? String)?.isEmpty == false })?["id"] as? String)
            ?? "LEGACY"

        return LoadCodeAssistResult(
            projectId: extractedProject,
            subscriptionTier: subTier,
            tierId: tierId,
            isGcpTos: resolvedGcpTos,
            credits: credits,
            onboardTierCandidate: onboardTier
        )
    }

    public func onboardUserIfNeeded(
        accessToken: String,
        tierId: String,
        projectId: String?,
        isGcpTos: Bool,
        session: URLSession = .shared
    ) async -> String? {
        let baseURL = Self.resolveBaseURL(isGcpTos: isGcpTos, projectId: projectId)
        let ideVer = Self.effectiveIdeVersion()
        var body: [String: Any] = [
            "tierId": tierId,
            "metadata": Self.buildMetadata(ideVersion: ideVer, projectId: projectId)
        ]
        if let pid = TokenData.sanitizeProjectId(projectId) {
            body["cloudaicompanionProject"] = pid
        }

        var req = URLRequest(url: URL(string: "\(baseURL)/v1internal:onboardUser")!)
        req.httpMethod = "POST"
        req.timeoutInterval = 15
        req.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue(Self.loadCodeAssistUserAgent(ideVersion: ideVer), forHTTPHeaderField: "User-Agent")
        guard let httpBody = try? JSONSerialization.data(withJSONObject: body) else { return nil }
        req.httpBody = httpBody

        guard let (data, resp) = try? await session.data(for: req),
              let status = (resp as? HTTPURLResponse)?.statusCode, (200..<300).contains(status),
              var opObj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
            return nil
        }

        for _ in 0..<20 {
            if (opObj["done"] as? Bool) == true {
                if let inner = opObj["response"] as? [String: Any] {
                    return Self.extractProjectId(from: inner["cloudaicompanionProject"])
                }
                return nil
            }
            guard let opName = opObj["name"] as? String, !opName.isEmpty else { break }
            try? await Task.sleep(nanoseconds: 500_000_000)
            var pollReq = URLRequest(url: URL(string: "\(baseURL)/v1internal/\(opName)")!)
            pollReq.httpMethod = "GET"
            pollReq.timeoutInterval = 10
            pollReq.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
            pollReq.setValue(Self.loadCodeAssistUserAgent(ideVersion: ideVer), forHTTPHeaderField: "User-Agent")
            guard let (pData, pResp) = try? await session.data(for: pollReq),
                  let pStatus = (pResp as? HTTPURLResponse)?.statusCode, (200..<300).contains(pStatus),
                  let nextObj = (try? JSONSerialization.jsonObject(with: pData)) as? [String: Any] else {
                break
            }
            opObj = nextObj
        }
        return nil
    }

    /// Full legacy Cloud Code HTTP quota fetch (`loadCodeAssist` -> `onboardUser` -> `fetchAvailableModels` -> `retrieveUserQuotaSummary`).
    public func fetchQuota(
        account: Account,
        session: URLSession? = nil,
        proxyEnv: [String: String] = [:]
    ) async throws -> (quota: QuotaData, updatedProjectId: String?, updatedIsGcpTos: Bool, quotaError: QuotaErrorInfo?) {
        let resolvedSession: URLSession
        let shouldInvalidate: Bool
        if let session {
            resolvedSession = session
            shouldInvalidate = false
        } else {
            let built = Self.makeSession(proxyEnv: proxyEnv)
            resolvedSession = built.session
            shouldInvalidate = built.shouldInvalidate
        }
        defer {
            if shouldInvalidate {
                resolvedSession.finishTasksAndInvalidate()
            }
        }

        let nowSec = Int64(Date().timeIntervalSince1970)
        var projectId = TokenData.sanitizeProjectId(account.token.projectId)
        var isGcpTos = account.token.isGcpTos
        var subTier = account.quota?.subscriptionTier
        var tierId = account.quota?.tierId
        var credits = account.quota?.credits ?? []

        // 1. loadCodeAssist
        if let assist = try? await loadCodeAssist(accessToken: account.token.accessToken, projectId: projectId, isGcpTos: isGcpTos, session: resolvedSession) {
            if let p = assist.projectId { projectId = p }
            isGcpTos = assist.isGcpTos
            if TierNormalizer.isValidTierString(assist.subscriptionTier) {
                subTier = assist.subscriptionTier
                tierId = assist.tierId
            } else if let tid = assist.tierId, !tid.isEmpty {
                tierId = tid
            }
            if !assist.credits.isEmpty { credits = assist.credits }

            if projectId == nil, let candTier = assist.onboardTierCandidate {
                if let onboarded = await onboardUserIfNeeded(accessToken: account.token.accessToken, tierId: candTier, projectId: nil, isGcpTos: isGcpTos, session: resolvedSession) {
                    projectId = onboarded
                }
            }
        }

        let baseURL = Self.resolveBaseURL(isGcpTos: isGcpTos, projectId: projectId)
        let ideVer = Self.effectiveIdeVersion()
        let reqPayload: [String: Any] = projectId != nil ? ["project": projectId!] : [:]
        let reqBody = try JSONSerialization.data(withJSONObject: reqPayload)

        // 2. fetchAvailableModels (up to 3 retries, 1s delay)
        var models: [ModelQuota] = []
        var forbiddenError: QuotaErrorInfo?
        var modelsSucceeded = false

        for attempt in 1...3 {
            var req = URLRequest(url: URL(string: "\(baseURL)/v1internal:fetchAvailableModels")!)
            req.httpMethod = "POST"
            req.timeoutInterval = 15
            req.setValue("Bearer \(account.token.accessToken)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.setValue(Self.cloudCodeUserAgent(ideVersion: ideVer), forHTTPHeaderField: "User-Agent")
            req.httpBody = reqBody

            do {
                let (data, resp) = try await resolvedSession.data(for: req)
                let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
                if (200..<300).contains(status) {
                    models = parseAvailableModels(data: data)
                    modelsSucceeded = true
                    break
                } else if status == 403 {
                    let qErr = parseGoogleAPIErrorInfo(status: status, data: data, email: account.email)
                    forbiddenError = qErr
                    if AutoSwitchEngine.isExplicitQuotaDenial(qErr) {
                        let q = QuotaData(
                            models: [],
                            quotaSummaryGroups: nil,
                            credits: credits,
                            subscriptionTier: subTier,
                            tierId: tierId,
                            isGcpTos: isGcpTos,
                            projectId: projectId,
                            isForbidden: true,
                            queriedWithAgy: false,
                            lastUpdated: nowSec
                        )
                        return (q, projectId, isGcpTos, qErr)
                    }
                    break
                } else if attempt < 3 && (status == 429 || status >= 500) {
                    try? await Task.sleep(nanoseconds: 1_000_000_000)
                } else {
                    throw parseGoogleAPIError(status: status, data: data, email: account.email)
                }
            } catch {
                if attempt < 3 {
                    try? await Task.sleep(nanoseconds: 1_000_000_000)
                } else {
                    throw error
                }
            }
        }

        // 3. retrieveUserQuotaSummary
        var summaryGroups: [QuotaSummaryGroup]?
        var summaryStale = false
        var summaryUpdatedAt = account.quota?.quotaSummaryUpdatedAt

        var sumReq = URLRequest(url: URL(string: "\(baseURL)/v1internal:retrieveUserQuotaSummary")!)
        sumReq.httpMethod = "POST"
        sumReq.timeoutInterval = 15
        sumReq.setValue("Bearer \(account.token.accessToken)", forHTTPHeaderField: "Authorization")
        sumReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
        sumReq.setValue(Self.cloudCodeUserAgent(ideVersion: ideVer), forHTTPHeaderField: "User-Agent")
        sumReq.httpBody = reqBody

        if let (sData, sResp) = try? await resolvedSession.data(for: sumReq),
           let sStatus = (sResp as? HTTPURLResponse)?.statusCode, (200..<300).contains(sStatus),
           let parsed = Self.parseQuotaSummaryJSON(data: sData) {
            summaryGroups = parsed.groups
            // Append summary buckets to models list if not present
            for bucketModel in parsed.bucketModels where !models.contains(where: { $0.name == bucketModel.name }) {
                models.append(bucketModel)
            }
            summaryUpdatedAt = nowSec
            summaryStale = false
        } else {
            // Preserve previous summary when compatible
            if let old = account.quota, !old.isForbidden, old.projectId == projectId, old.isGcpTos == isGcpTos,
               let oldGroups = old.quotaSummaryGroups {
                summaryGroups = oldGroups
                summaryStale = true
            }
        }

        if !modelsSucceeded && summaryGroups == nil, let err = forbiddenError {
            let q = QuotaData(
                models: [],
                quotaSummaryGroups: nil,
                credits: credits,
                subscriptionTier: subTier,
                tierId: tierId,
                isGcpTos: isGcpTos,
                projectId: projectId,
                isForbidden: true,
                queriedWithAgy: false,
                lastUpdated: nowSec
            )
            return (q, projectId, isGcpTos, err)
        }

        let quota = QuotaData(
            models: models,
            quotaSummaryGroups: summaryGroups,
            credits: credits,
            subscriptionTier: subTier,
            tierId: tierId,
            isGcpTos: isGcpTos,
            projectId: projectId,
            isForbidden: false,
            queriedWithAgy: false,
            quotaDataStale: false,
            quotaSummaryStale: summaryStale,
            quotaSummaryUpdatedAt: summaryUpdatedAt,
            lastUpdated: nowSec
        )
        return (quota, projectId, isGcpTos, nil)
    }

    /// Parses `retrieveUserQuotaSummary` OR `agy usage --json` normalized summary into `QuotaSummaryGroup` + bucket `ModelQuota` entries.
    public static func parseQuotaSummaryJSON(data: Data) -> (groups: [QuotaSummaryGroup], bucketModels: [ModelQuota])? {
        guard let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rawGroups = root["groups"] as? [[String: Any]] else {
            return nil
        }

        var groups: [QuotaSummaryGroup] = []
        var bucketModels: [ModelQuota] = []

        for g in rawGroups {
            let displayName = (g["displayName"] as? String ?? g["name"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let desc = (g["description"] as? String) ?? ""
            guard let rawBuckets = g["buckets"] as? [[String: Any]] else { continue }

            var windows: [QuotaSummaryWindow] = []
            for b in rawBuckets {
                if (b["disabled"] as? Bool) == true { continue }
                let rawId = (b["bucketId"] as? String ?? b["id"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                guard !rawId.isEmpty, !ModelGroupSettings.isRetiredModel(rawId) else { continue }
                guard let frac = (b["remainingFraction"] as? Double) ?? (b["remaining_fraction"] as? Double),
                      frac.isFinite, frac >= 0.0, frac <= 1.0 else { continue }

                let period = (b["window"] as? String ?? inferPeriod(from: rawId)).lowercased()
                let resetTime = (b["resetTime"] as? String ?? b["reset_time"] as? String ?? "")
                let pct = Int(frac * 100.0)
                let canonId = canonicalSummaryWindowId(rawId: rawId, period: period)
                guard !ModelGroupSettings.isRetiredModel(canonId) else { continue }

                let exhausted = (frac == 0.0)
                windows.append(QuotaSummaryWindow(id: canonId, period: period, percentage: pct, resetTime: resetTime, summaryExhausted: exhausted))
                bucketModels.append(ModelQuota(
                    name: canonId,
                    displayName: (b["displayName"] as? String ?? b["name"] as? String ?? canonId),
                    percentage: pct,
                    resetTime: resetTime,
                    summaryExhausted: exhausted
                ))
            }

            guard !windows.isEmpty else { continue }
            let groupId = windows.map { windowGroupKey($0.id) }.min() ?? displayName.lowercased()
            guard !ModelGroupSettings.isRetiredModel(groupId) else { continue }

            let listedModels = extractModelsFromDescription(desc)
            groups.append(QuotaSummaryGroup(id: groupId, name: displayName.isEmpty ? groupId : displayName, models: listedModels, windows: windows))
        }

        return groups.isEmpty ? nil : (groups, bucketModels)
    }

    public static func formatGoogleValidationURL(_ rawURL: String, email: String?) -> String {
        guard var comps = URLComponents(string: rawURL.trimmingCharacters(in: .whitespacesAndNewlines)),
              let host = comps.host?.lowercased(),
              host == "google.com" || host.hasSuffix(".google.com"),
              let email = email?.trimmingCharacters(in: .whitespacesAndNewlines), !email.isEmpty else {
            return rawURL
        }
        var items = comps.queryItems ?? []
        if let idx = items.firstIndex(where: { $0.name.lowercased() == "authuser" }) {
            let existing = items[idx].value ?? ""
            if existing.isEmpty || existing.allSatisfy(\.isNumber) {
                items[idx].value = email
            }
        } else {
            items.append(URLQueryItem(name: "authuser", value: email))
        }
        if !items.contains(where: { $0.name.lowercased() == "login_hint" }) {
            items.append(URLQueryItem(name: "login_hint", value: email))
        }
        if !items.contains(where: { $0.name == "Email" }) {
            items.append(URLQueryItem(name: "Email", value: email))
        }
        comps.queryItems = items
        return comps.url?.absoluteString ?? rawURL
    }

    // MARK: - Helpers
    private func parseAvailableModels(data: Data) -> [ModelQuota] {
        guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let map = obj["models"] as? [String: [String: Any]] else {
            return []
        }
        var out: [ModelQuota] = []
        for (modelId, info) in map {
            let lower = modelId.lowercased()
            guard (lower.contains("gemini") || lower.contains("claude")),
                  !ModelGroupSettings.isRetiredModel(modelId),
                  let qi = info["quotaInfo"] as? [String: Any],
                  let frac = qi["remainingFraction"] as? Double else { continue }
            let pct = Int(max(0.0, min(1.0, frac)) * 100.0)
            let reset = (qi["resetTime"] as? String) ?? ""
            out.append(ModelQuota(
                name: modelId,
                displayName: info["displayName"] as? String,
                percentage: pct,
                resetTime: reset,
                summaryExhausted: frac == 0.0
            ))
        }
        return out.sorted { $0.name < $1.name }
    }

    private func parseGoogleAPIErrorInfo(status: Int, data: Data, email: String?) -> QuotaErrorInfo {
        let raw = String(decoding: data.prefix(1200), as: UTF8.self)
        var message = "HTTP \(status): \(raw)"
        var reason: String?
        var validationUrl: String?
        var appealUrl: String?

        if let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let err = obj["error"] as? [String: Any] {
            if let m = err["message"] as? String, !m.isEmpty { message = m }
            if let details = err["details"] as? [[String: Any]] {
                for d in details {
                    if reason == nil, let r = d["reason"] as? String, !r.isEmpty { reason = r }
                    if let meta = d["metadata"] as? [String: Any] {
                        if validationUrl == nil, let v = meta["validation_url"] as? String, !v.isEmpty {
                            validationUrl = Self.formatGoogleValidationURL(v, email: email)
                        }
                        if appealUrl == nil, let a = meta["appeal_url"] as? String, !a.isEmpty {
                            appealUrl = a
                        }
                    }
                }
            }
        }
        return QuotaErrorInfo(code: status, message: message, reason: reason, validationUrl: validationUrl, appealUrl: appealUrl)
    }

    private func parseGoogleAPIError(status: Int, data: Data, email: String?) -> NSError {
        let info = parseGoogleAPIErrorInfo(status: status, data: data, email: email)
        return NSError(domain: "CloudCodeHttpClient", code: status, userInfo: [NSLocalizedDescriptionKey: info.message])
    }

    private static func extractProjectId(from any: Any?) -> String? {
        if let s = any as? String { return TokenData.sanitizeProjectId(s) }
        if let d = any as? [String: Any], let id = d["id"] as? String { return TokenData.sanitizeProjectId(id) }
        return nil
    }

    private static func nonEmptyString(_ value: Any?) -> String? {
        guard let raw = value as? String else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func pickValidTier(from tierDict: [String: Any]?) -> String? {
        guard let d = tierDict else { return nil }
        let candidateKeys = ["id", "clientExperienceTag", "name", "description"]
        for key in candidateKeys {
            if let v = nonEmptyString(d[key]),
               TierNormalizer.isValidTierString(v),
               TierNormalizer.normalize(v).tierClass != .unknown {
                return v
            }
        }
        for key in candidateKeys {
            if let v = nonEmptyString(d[key]), TierNormalizer.isValidTierString(v) {
                return v
            }
        }
        return nil
    }

    private static func inferPeriod(from rawId: String) -> String {
        let l = rawId.lowercased()
        if l.contains("5h") { return "5h" }
        if l.contains("week") { return "weekly" }
        return "other"
    }

    private static func canonicalSummaryWindowId(rawId: String, period: String) -> String {
        let l = rawId.lowercased()
        if l.hasPrefix("3p-") || l.hasPrefix("claude:") { return "claude:\(period)" }
        if l.contains("carbon") { return "carbon:\(period)" }
        if l.hasPrefix("gemini-") || l.hasPrefix("gemini:") { return "gemini:\(period)" }
        return l
    }

    private static func windowGroupKey(_ windowId: String) -> String {
        let head = windowId.split(separator: ":").first.map(String.init) ?? windowId
        if head == "3p" { return "claude" }
        if head.hasPrefix("gemini-carbon") { return "carbon" }
        return head
    }

    private static func extractModelsFromDescription(_ desc: String) -> [String] {
        guard let range = desc.range(of: "Models within this group:", options: .caseInsensitive) else { return [] }
        return desc[range.upperBound...]
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }
}
