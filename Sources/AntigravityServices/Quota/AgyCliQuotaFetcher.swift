import AntigravityCore
import CryptoKit
import Foundation

public struct AgyCliQuotaResult: Sendable {
    public let quota: QuotaData
    public let renewedToken: TokenData?
    public let updatedProjectId: String?
    public let updatedIsGcpTos: Bool?

    public init(
        quota: QuotaData,
        renewedToken: TokenData? = nil,
        updatedProjectId: String? = nil,
        updatedIsGcpTos: Bool? = nil
    ) {
        self.quota = quota
        self.renewedToken = renewedToken
        self.updatedProjectId = updatedProjectId
        self.updatedIsGcpTos = updatedIsGcpTos
    }
}

public struct MergedSubscriptionMetadata: Sendable, Equatable {
    public let subscriptionTier: String?
    public let tierId: String?
    public let projectId: String?
    public let isGcpTos: Bool
    public let credits: [CreditInfo]
    public let updatedProjectId: String?
    public let updatedIsGcpTos: Bool?
}

public enum AgyCliQuotaError: Error, LocalizedError, Sendable {
    case cliNotInstalled
    case cliVersionTooOld(String)
    case identityMismatch(expected: String, actual: String?)
    case classified(reason: String, detail: String, exitCode: Int32?, cliPath: String)

    public var errorDescription: String? {
        switch self {
        case .cliNotInstalled: return "未安装 agy CLI"
        case .cliVersionTooOld(let v): return "agy CLI 版本过低 (\(v)，需 >= 1.5.22)"
        case .identityMismatch(let e, let a): return "ANTIGRAVITY_QUOTA_CLI_IDENTITY_MISMATCH (expected \(e), actual \(a ?? "none"))"
        case .classified(let r, let d, _, _): return "[\(r)] \(d)"
        }
    }
}

/// Primary quota channel: isolated `agy usage --json` + `agy -p /credits` with concurrency cap 3,
/// per-account stable `installation_id`, `confstr` temp HOME, `cli.log` email/storage verification, and renewed token writeback.
public actor AgyCliQuotaFetcher {
    private static let maxConcurrency = 3
    private static let outputLimitBytes = 256 * 1024

    private let paths: DataPaths
    private let configStore: ConfigStore
    private let cloudCodeClient: CloudCodeHttpClient
    private var activeSlots = 0
    private var waiters: [CheckedContinuation<Void, Never>] = []

    public init(paths: DataPaths, configStore: ConfigStore, cloudCodeClient: CloudCodeHttpClient = CloudCodeHttpClient()) {
        self.paths = paths
        self.configStore = configStore
        self.cloudCodeClient = cloudCodeClient
    }

    private func acquireSlot() async {
        if activeSlots < Self.maxConcurrency {
            activeSlots += 1
            return
        }
        await withCheckedContinuation { cont in
            waiters.append(cont)
        }
    }

    private func releaseSlot() {
        if let next = waiters.first {
            waiters.removeFirst()
            next.resume()
        } else {
            activeSlots = max(0, activeSlots - 1)
        }
    }

    public func fetch(account: Account, proxyEnv: [String: String] = [:]) async throws -> AgyCliQuotaResult {
        await acquireSlot()
        defer { releaseSlot() }

        let cfg = configStore.load()
        let cliInfo = ClientDetector.detectAgyCLI(configuredPath: cfg.antigravityCliPath)
        guard cliInfo.installed, let agyPath = cliInfo.path else {
            throw AgyCliQuotaError.cliNotInstalled
        }
        if let sv = cliInfo.semVer, sv < ClientDetector.minAgyCliVersion {
            throw AgyCliQuotaError.cliVersionTooOld(sv.description)
        }

        // Create isolated macOS user temp HOME (`0o700`) via confstr(_CS_DARWIN_USER_TEMP_DIR)
        let tempHome = DataPaths.darwinUserTempDirectory()
            .appendingPathComponent("cockpit-agy-\(UUID().uuidString.lowercased())", isDirectory: true)
        let profileDir = tempHome.appendingPathComponent(".gemini/antigravity-cli", isDirectory: true)
        try FileManager.default.createDirectory(at: profileDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: tempHome) }

        // Stable per-account installation_id
        let installId = try loadOrCreateInstallationId(accountId: account.id)
        try AtomicFileIO.writeAtomic(Data(installId.utf8), to: profileDir.appendingPathComponent("installation_id"), permissions: 0o600)

        // Write isolated oauth token payload (including id_token_email)
        let payload = SharedCredentialPayload(from: account.token)
        var tokenDict = (try? JSONSerialization.jsonObject(with: JSONEncoder.compactSorted.encode(payload)) as? [String: Any]) ?? [:]
        tokenDict["id_token_email"] = account.email
        let tokenData = try JSONSerialization.data(withJSONObject: tokenDict, options: [.sortedKeys])
        let tokenFile = profileDir.appendingPathComponent("antigravity-oauth-token")
        try AtomicFileIO.writeAtomic(tokenData, to: tokenFile, permissions: 0o600)

        // Prepare sanitized isolated environment
        var env = ProcessInfo.processInfo.environment
        for bad in ["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_APPLICATION_CREDENTIALS", "AGY_ADC_AUTH", "GOOGLE_GEMINI_BASE_URL", "CLOUD_CODE_URL"] {
            env.removeValue(forKey: bad)
        }
        env["HOME"] = tempHome.path
        env["USERPROFILE"] = tempHome.path
        env["TMPDIR"] = tempHome.path
        env["TMP"] = tempHome.path
        env["TEMP"] = tempHome.path
        env["GEMINI_HOME"] = tempHome.appendingPathComponent(".gemini").path
        env["AGY_CLI_FORCE_FILE_TOKEN_STORAGE"] = "1"
        env["AGY_CLI_NONINTERACTIVE_HEADLESS"] = "1"
        env["AGY_CLI_DISABLE_AUTO_UPDATE"] = "true"
        for (k, v) in proxyEnv { env[k] = v }

        // Command 1: `agy usage --json` (30s timeout)
        let usageOut = try Self.runAgyCommand(agyPath: agyPath, args: ["usage", "--json"], cwd: tempHome, env: env, timeoutSeconds: 30)
        guard usageOut.exitCode == 0 else {
            let combined = usageOut.stdout + "\n" + usageOut.stderr
            let reason = Self.classifyCliError(combined)
            let redacted = Self.redactSensitive(combined, account: account, proxyEnv: proxyEnv)
            throw AgyCliQuotaError.classified(reason: reason, detail: redacted, exitCode: usageOut.exitCode, cliPath: agyPath)
        }

        // Verify cli.log identity & file-based token storage
        try verifyCliLogIdentity(profileDir: profileDir, expectedEmail: account.email)

        guard let parsedSummary = Self.parseUsageCommandJSON(usageOut.stdout) else {
            let redacted = Self.redactSensitive(usageOut.stdout + "\n" + usageOut.stderr, account: account, proxyEnv: proxyEnv)
            throw AgyCliQuotaError.classified(reason: "invalid_usage_json", detail: redacted, exitCode: 0, cliPath: agyPath)
        }

        // Read back renewed token if `agy usage` refreshed it, so loadCodeAssist uses the latest access token.
        let renewedAfterUsage = readRenewedToken(from: tokenFile, original: account.token)
        let tokenForAssist = renewedAfterUsage ?? account.token

        // Run Command 2 (`/credits`) and `loadCodeAssist` concurrently so subscription tier stays fresh without extra latency.
        let creditsTask = Task.detached(priority: .userInitiated) { () -> (exitCode: Int32, stdout: String, stderr: String)? in
            try? Self.runAgyCommand(
                agyPath: agyPath,
                args: ["-p", "/credits", "--output-format", "json", "--print-timeout", "10s"],
                cwd: tempHome,
                env: env,
                timeoutSeconds: 12
            )
        }
        async let assistTask: LoadCodeAssistResult? = try? await cloudCodeClient.loadCodeAssist(
            accessToken: tokenForAssist.accessToken,
            projectId: tokenForAssist.projectId,
            isGcpTos: tokenForAssist.isGcpTos,
            timeoutSeconds: 8,
            proxyEnv: proxyEnv
        )

        var cliCredits: [CreditInfo]?
        if let credOut = await creditsTask.value,
           credOut.exitCode == 0,
           (try? verifyCliLogIdentity(profileDir: profileDir, expectedEmail: account.email)) != nil,
           let remainingCredits = Self.parseCreditsCommandJSON(credOut.stdout) {
            cliCredits = [CreditInfo(creditType: "AI_CREDITS", creditAmount: "\(remainingCredits)", minimumCreditAmountForUsage: nil)]
        }

        let assistResult = await assistTask
        let renewed = readRenewedToken(from: tokenFile, original: account.token) ?? renewedAfterUsage
        let effectiveToken = renewed ?? account.token

        let merged = Self.mergeSubscriptionMetadata(
            existingQuota: account.quota,
            effectiveToken: effectiveToken,
            cliCredits: cliCredits,
            assist: assistResult
        )

        let nowSec = Int64(Date().timeIntervalSince1970)
        let quota = QuotaData(
            models: parsedSummary.bucketModels,
            quotaSummaryGroups: parsedSummary.groups,
            credits: merged.credits,
            subscriptionTier: merged.subscriptionTier,
            tierId: merged.tierId,
            isGcpTos: merged.isGcpTos,
            projectId: merged.projectId,
            isForbidden: false,
            queriedWithAgy: true,
            quotaDataStale: false,
            quotaSummaryStale: false,
            quotaSummaryUpdatedAt: nowSec,
            lastUpdated: nowSec
        )
        return AgyCliQuotaResult(
            quota: quota,
            renewedToken: renewed,
            updatedProjectId: merged.updatedProjectId,
            updatedIsGcpTos: merged.updatedIsGcpTos
        )
    }

    public static func mergeSubscriptionMetadata(
        existingQuota: QuotaData?,
        effectiveToken: TokenData,
        cliCredits: [CreditInfo]?,
        assist: LoadCodeAssistResult?
    ) -> MergedSubscriptionMetadata {
        var subTier = existingQuota?.subscriptionTier
        var tierId = existingQuota?.tierId
        var projectId = TokenData.sanitizeProjectId(effectiveToken.projectId)
        var isGcpTos = effectiveToken.isGcpTos
        var credits = cliCredits ?? (existingQuota?.credits ?? [])
        var updatedProjectId: String?
        var updatedIsGcpTos: Bool?

        if let assist {
            if TierNormalizer.isValidTierString(assist.subscriptionTier) {
                subTier = assist.subscriptionTier
                tierId = assist.tierId
            } else if let tid = assist.tierId?.trimmingCharacters(in: .whitespacesAndNewlines), !tid.isEmpty {
                tierId = tid
            }
            if let assistProject = TokenData.sanitizeProjectId(assist.projectId) {
                projectId = assistProject
                updatedProjectId = assistProject
            }
            let resolvedGcpTos = projectId == nil ? false : assist.isGcpTos
            isGcpTos = resolvedGcpTos
            updatedIsGcpTos = resolvedGcpTos
            if cliCredits == nil, !assist.credits.isEmpty {
                credits = assist.credits
            }
        }

        return MergedSubscriptionMetadata(
            subscriptionTier: subTier,
            tierId: tierId,
            projectId: projectId,
            isGcpTos: isGcpTos,
            credits: credits,
            updatedProjectId: updatedProjectId,
            updatedIsGcpTos: updatedIsGcpTos
        )
    }

    private func loadOrCreateInstallationId(accountId: String) throws -> String {
        let hex = AtomicFileIO.sha256Hex(Data(accountId.utf8))
        let file = paths.cliQuotaInstallationsDir.appendingPathComponent(hex)
        if let existing = try? String(contentsOf: file, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines),
           !existing.isEmpty {
            return existing
        }
        let fresh = UUID().uuidString.lowercased()
        try? AtomicFileIO.writeAtomic(Data(fresh.utf8), to: file, permissions: 0o600)
        return fresh
    }

    private func verifyCliLogIdentity(profileDir: URL, expectedEmail: String) throws {
        let logURL = profileDir.appendingPathComponent("cli.log")
        guard let raw = try? Data(contentsOf: logURL) else {
            throw AgyCliQuotaError.identityMismatch(expected: expectedEmail, actual: nil)
        }
        let text = String(decoding: raw.prefix(Self.outputLimitBytes), as: UTF8.self)
        let lines = text.components(separatedBy: .newlines)

        let usesFileStorage = lines.contains { $0.contains("composite_token_storage.go:") && $0.contains("Using file-based token storage") }
        var observedEmail: String?
        for line in lines.reversed() {
            if line.contains("server_oauth.go:"), let range = line.range(of: "applyAuthResult: email=") {
                let tail = line[range.upperBound...]
                let tok = tail.split(whereSeparator: \.isWhitespace).first.map(String.init) ?? ""
                let clean = tok.trimmingCharacters(in: CharacterSet(charactersIn: "\",;"))
                if clean.contains("@") {
                    observedEmail = clean
                    break
                }
            }
        }
        guard usesFileStorage, let actual = observedEmail, actual.caseInsensitiveCompare(expectedEmail.trimmingCharacters(in: .whitespaces)) == .orderedSame else {
            throw AgyCliQuotaError.identityMismatch(expected: expectedEmail, actual: observedEmail)
        }
    }

    private func readRenewedToken(from fileURL: URL, original: TokenData) -> TokenData? {
        guard let data = try? Data(contentsOf: fileURL),
              let payload = try? JSONDecoder().decode(SharedCredentialPayload.self, from: data),
              let expMs = QuotaProjection.parseRFC3339Ms(payload.token.expiry) else {
            return nil
        }
        let expSec = expMs / 1000
        let nowSec = Int64(Date().timeIntervalSince1970)
        guard expSec > nowSec else { return nil }

        let changed = payload.token.accessToken != original.accessToken
            || payload.token.refreshToken != original.refreshToken
            || expSec != original.expiryTimestamp
            || (payload.idToken != nil && payload.idToken != original.idToken)
        guard changed else { return nil }

        var copy = original
        copy.accessToken = payload.token.accessToken
        if !payload.token.refreshToken.isEmpty { copy.refreshToken = payload.token.refreshToken }
        copy.expiryTimestamp = expSec
        if let idt = payload.idToken, !idt.isEmpty { copy.idToken = idt }
        return copy
    }

    private final class LockedPipeBox: @unchecked Sendable {
        private let lock = NSLock()
        private var data = Data()
        func set(_ d: Data) { lock.lock(); data = d; lock.unlock() }
        func get() -> Data { lock.lock(); defer { lock.unlock() }; return data }
    }

    private static func runAgyCommand(
        agyPath: String,
        args: [String],
        cwd: URL,
        env: [String: String],
        timeoutSeconds: TimeInterval
    ) throws -> (exitCode: Int32, stdout: String, stderr: String) {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: agyPath)
        proc.arguments = args
        proc.currentDirectoryURL = cwd
        proc.environment = env

        let outPipe = Pipe()
        let errPipe = Pipe()
        proc.standardOutput = outPipe
        proc.standardError = errPipe
        proc.standardInput = FileHandle.nullDevice

        try proc.run()
        try? outPipe.fileHandleForWriting.close()
        try? errPipe.fileHandleForWriting.close()

        let outBox = LockedPipeBox()
        let errBox = LockedPipeBox()
        let group = DispatchGroup()
        let outRead = outPipe.fileHandleForReading
        let errRead = errPipe.fileHandleForReading
        group.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            outBox.set(outRead.readDataToEndOfFile())
            group.leave()
        }
        group.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            errBox.set(errRead.readDataToEndOfFile())
            group.leave()
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.03)
        }
        if proc.isRunning {
            proc.terminate()
            Thread.sleep(forTimeInterval: 0.1)
            if proc.isRunning { kill(proc.processIdentifier, SIGKILL) }
            _ = group.wait(timeout: .now() + 0.5)
            try? outRead.close()
            try? errRead.close()
            return (-1, "", "Command timed out after \(Int(timeoutSeconds))s")
        }
        _ = group.wait(timeout: .now() + 2.0)
        try? outRead.close()
        try? errRead.close()
        let outData = outBox.get().prefix(Self.outputLimitBytes)
        let errData = errBox.get().prefix(Self.outputLimitBytes)
        return (proc.terminationStatus, String(decoding: outData, as: UTF8.self), String(decoding: errData, as: UTF8.self))
    }

    public static func parseUsageCommandJSON(_ raw: String) -> (groups: [QuotaSummaryGroup], bucketModels: [ModelQuota])? {
        guard let data = raw.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              (obj["status"] as? String) == "SUCCESS",
              let cmd = obj["command"] as? [String: Any],
              ((cmd["name"] as? String)?.trimmingCharacters(in: CharacterSet(charactersIn: "/")) == "usage"),
              let cmdData = cmd["data"] as? [String: Any],
              let normalizedData = try? JSONSerialization.data(withJSONObject: cmdData) else {
            return nil
        }
        return CloudCodeHttpClient.parseQuotaSummaryJSON(data: normalizedData)
    }

    public static func parseCreditsCommandJSON(_ raw: String) -> UInt64? {
        guard let data = raw.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              (obj["status"] as? String) == "SUCCESS",
              let cmd = obj["command"] as? [String: Any],
              ((cmd["name"] as? String)?.trimmingCharacters(in: CharacterSet(charactersIn: "/")) == "credits"),
              let cmdData = cmd["data"] as? [String: Any],
              let num = cmdData["remaining_credits"] as? NSNumber else {
            return nil
        }
        return num.uint64Value
    }

    public static func classifyCliError(_ text: String) -> String {
        let lower = text.lowercased()
        if lower.contains("invalid_grant") { return "invalid_grant" }
        if lower.contains("validation_required") || lower.contains("verify your account") { return "verification_required" }
        if lower.contains("subscription_required") || lower.contains("subscription required") { return "subscription_required" }
        if lower.contains("your current account is not eligible for antigravity") { return "region_ineligible" }
        if lower.contains("authentication required") || lower.contains("not authenticated") || lower.contains("you are not logged into antigravity") {
            return "auth_required"
        }
        if lower.contains("https://www.googleapis.com/oauth2/v2/userinfo") && lower.contains(": eof") {
            return "userinfo_connection_closed"
        }
        return "cli_failed"
    }

    public static func redactSensitive(_ raw: String, account: Account, proxyEnv: [String: String]) -> String {
        var text = raw
        for secret in [account.token.accessToken, account.token.refreshToken, account.token.idToken ?? ""] where !secret.isEmpty {
            text = text.replacingOccurrences(of: secret, with: "[REDACTED]")
        }
        for (_, val) in proxyEnv where val.contains("@") {
            text = text.replacingOccurrences(of: val, with: "[REDACTED_PROXY]")
        }
        let pattern = "ya29\\.[A-Za-z0-9._-]+|1//[A-Za-z0-9._/-]+|eyJ[A-Za-z0-9_-]+\\.[A-Za-z0-9_-]+\\.[A-Za-z0-9_-]+"
        text = text.replacingOccurrences(of: pattern, with: "[REDACTED]", options: .regularExpression)
        if text.count > 1200 {
            return String(text.prefix(1200)) + "..."
        }
        return text
    }
}
