import AntigravityCore
import Darwin
import Foundation

public enum AgyCliTokenSyncPolicy: Sendable {
    case skip
    case ifInitialized
    case always
}

public struct SharedCredentialPayload: Codable, Sendable {
    public struct InnerToken: Codable, Sendable {
        public let accessToken: String
        public let tokenType: String
        public let refreshToken: String
        public let expiry: String

        enum CodingKeys: String, CodingKey {
            case accessToken = "access_token"
            case tokenType = "token_type"
            case refreshToken = "refresh_token"
            case expiry
        }
    }

    public let token: InnerToken
    public let authMethod: String
    public let idToken: String?
    public let idTokenEmail: String?

    enum CodingKeys: String, CodingKey {
        case token
        case authMethod = "auth_method"
        case idToken = "id_token"
        case idTokenEmail = "id_token_email"
    }

    public init(from tokenData: TokenData, email: String? = nil) {
        let date = Date(timeIntervalSince1970: Double(tokenData.expiryTimestamp))
        let fmt = ISO8601DateFormatter()
        fmt.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        fmt.timeZone = TimeZone(secondsFromGMT: 0)
        // Format microseconds precision `.000000Z`
        var iso = fmt.string(from: date)
        if let dot = iso.firstIndex(of: "."), let z = iso.firstIndex(of: "Z") {
            let frac = String(iso[iso.index(after: dot)..<z]).padding(toLength: 6, withPad: "0", startingAt: 0)
            iso = "\(iso[..<dot]).\(frac)Z"
        }
        self.token = InnerToken(
            accessToken: tokenData.accessToken,
            tokenType: tokenData.tokenType.isEmpty ? "Bearer" : tokenData.tokenType,
            refreshToken: tokenData.refreshToken,
            expiry: iso
        )
        self.authMethod = "consumer"
        if let idt = tokenData.idToken?.trimmingCharacters(in: .whitespacesAndNewlines), !idt.isEmpty {
            self.idToken = idt
        } else {
            self.idToken = nil
        }
        if let cleanEmail = email?.trimmingCharacters(in: .whitespacesAndNewlines), !cleanEmail.isEmpty {
            self.idTokenEmail = cleanEmail
        } else {
            self.idTokenEmail = nil
        }
    }
}

/// Manages macOS Keychain (`service=gemini, account=antigravity` using `-U` WITHOUT `-A`/`-T` to prevent ACL prompts)
/// and mandatory atomic sync to `~/.gemini/jetski-standalone-oauth-token` and `~/.gemini/antigravity-cli/antigravity-oauth-token`.
public enum MacOSCredentialService {
    public static let keychainService = "gemini"
    public static let keychainAccount = "antigravity"
    public static let goKeyringPrefix = "go-keyring-base64:"

    public static var standaloneFallbackURL: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".gemini/jetski-standalone-oauth-token")
    }

    public static var cliTokenDirURL: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".gemini/antigravity-cli", isDirectory: true)
    }

    public static var cliTokenFileURL: URL {
        cliTokenDirURL.appendingPathComponent("antigravity-oauth-token")
    }

    /// Write shared credentials to macOS Keychain + mandatory fallback file + optional `agy` CLI token file.
    /// Returns the exact encoded string written to macOS Keychain (useful for computing plugin credential fingerprints).
    @discardableResult
    public static func writeSharedCredentials(token: TokenData, email: String? = nil, cliPolicy: AgyCliTokenSyncPolicy) throws -> String {
        let payload = SharedCredentialPayload(from: token, email: email)
        let jsonData = try JSONEncoder.compactSorted.encode(payload)
        let encodedKeychainValue = goKeyringPrefix + jsonData.base64EncodedString()

        // 1. Keychain update via `/usr/bin/security add-generic-password -U` (deliberately omitting -A/-T!)
        try writeKeychainGenericPassword(service: keychainService, account: keychainAccount, value: encodedKeychainValue)

        // 2. Mandatory atomic sync to ~/.gemini/jetski-standalone-oauth-token (prevents stale fallback resurrection)
        try AtomicFileIO.writeAtomic(jsonData, to: standaloneFallbackURL, permissions: 0o600, keepBackup: false)

        // 3. Optional agy CLI token sync
        switch cliPolicy {
        case .skip:
            break
        case .ifInitialized:
            if FileManager.default.fileExists(atPath: cliTokenDirURL.path) {
                try AtomicFileIO.writeAtomic(jsonData, to: cliTokenFileURL, permissions: 0o600, keepBackup: false)
                removeKeyringUnavailableMarker()
            }
        case .always:
            try FileManager.default.createDirectory(at: cliTokenDirURL, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            try AtomicFileIO.writeAtomic(jsonData, to: cliTokenFileURL, permissions: 0o600, keepBackup: false)
            removeKeyringUnavailableMarker()
        }
        return encodedKeychainValue
    }

    public static func readKeychainSharedPayload() -> SharedCredentialPayload? {
        guard let raw = readKeychainGenericPassword(service: keychainService, account: keychainAccount) else { return nil }
        let jsonStr: String
        if raw.hasPrefix(goKeyringPrefix) {
            let b64 = String(raw.dropFirst(goKeyringPrefix.count))
            guard let decoded = Data(base64Encoded: b64) else { return nil }
            jsonStr = String(decoding: decoded, as: UTF8.self)
        } else {
            jsonStr = raw
        }
        return try? JSONDecoder().decode(SharedCredentialPayload.self, from: Data(jsonStr.utf8))
    }

    public static func readKeychainGenericPassword(service: String, account: String?) -> String? {
        var args = ["find-generic-password", "-s", service]
        if let account { args.append(contentsOf: ["-a", account]) }
        args.append("-w")
        guard let out = runSecurity(args: args, timeoutSeconds: 15) else { return nil }
        let trimmed = out.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private final class LockedBytesBox: @unchecked Sendable {
        private let lock = NSLock()
        private var data = Data()
        func set(_ d: Data) { lock.lock(); data = d; lock.unlock() }
        func get() -> Data { lock.lock(); defer { lock.unlock() }; return data }
    }

    private static func writeKeychainGenericPassword(service: String, account: String, value: String) throws {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/security")
        // CRITICAL: Never pass -A or -T; -U updates password in place preserving existing ACL without prompting!
        proc.arguments = ["add-generic-password", "-U", "-s", service, "-a", account, "-w", value]
        let errPipe = Pipe()
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = errPipe
        proc.standardInput = FileHandle.nullDevice

        try proc.run()
        try? errPipe.fileHandleForWriting.close()
        let errBox = LockedBytesBox()
        let errDone = DispatchSemaphore(value: 0)
        let errRead = errPipe.fileHandleForReading
        DispatchQueue.global(qos: .userInitiated).async {
            errBox.set(errRead.readDataToEndOfFile())
            errDone.signal()
        }

        let deadline = Date().addingTimeInterval(15)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.03)
        }
        if proc.isRunning {
            proc.terminate()
            _ = errDone.wait(timeout: .now() + 0.5)
            try? errRead.close()
            throw NSError(domain: "MacOSCredentialService", code: -1, userInfo: [NSLocalizedDescriptionKey: "macOS Keychain 写入超时"])
        }
        _ = errDone.wait(timeout: .now() + 1.0)
        try? errRead.close()
        guard proc.terminationStatus == 0 else {
            let msg = String(decoding: errBox.get(), as: UTF8.self)
            throw NSError(domain: "MacOSCredentialService", code: Int(proc.terminationStatus), userInfo: [NSLocalizedDescriptionKey: "macOS Keychain 写入失败: \(msg)"])
        }
    }

    private static func runSecurity(args: [String], timeoutSeconds: TimeInterval) -> String? {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/security")
        proc.arguments = args
        let outPipe = Pipe()
        proc.standardOutput = outPipe
        proc.standardError = FileHandle.nullDevice
        proc.standardInput = FileHandle.nullDevice
        do { try proc.run() } catch { return nil }
        try? outPipe.fileHandleForWriting.close()

        let outBox = LockedBytesBox()
        let outDone = DispatchSemaphore(value: 0)
        let outRead = outPipe.fileHandleForReading
        DispatchQueue.global(qos: .userInitiated).async {
            outBox.set(outRead.readDataToEndOfFile())
            outDone.signal()
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.03)
        }
        if proc.isRunning {
            proc.terminate()
            _ = outDone.wait(timeout: .now() + 0.5)
            try? outRead.close()
            return nil
        }
        _ = outDone.wait(timeout: .now() + 1.0)
        try? outRead.close()
        guard proc.terminationStatus == 0 else { return nil }
        return String(decoding: outBox.get(), as: UTF8.self)
    }

    private static func removeKeyringUnavailableMarker() {
        let marker = cliTokenDirURL.appendingPathComponent("cache/antigravity-keyring-unavailable")
        try? FileManager.default.removeItem(at: marker)
    }
}

public struct AgyHubProcessSnapshot: Sendable, Equatable {
    public let pid: Int32
    public let executable: String
    public let args: [String]
    public let ideOwned: Bool
}

/// Discovers, stops, and restarts `~/.gemini/bin/agy --hub --app_data_dir antigravity` on macOS during shared-credential switches.
public enum AgyHubController {
    public static func snapshotHubs(targetClient: AntigravityLaunchClient, restartIde: Bool) -> [AgyHubProcessSnapshot] {
        let agyHubURL = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".gemini/bin/agy")
        guard FileManager.default.fileExists(atPath: agyHubURL.path) else { return [] }
        let canonicalAgy = agyHubURL.resolvingSymlinksInPath().path
        let euid = geteuid()

        guard let psOut = MacOSProcessController.runCapture("/bin/ps", ["-axww", "-o", "uid=,pid=,ppid=,command="]) else {
            return []
        }

        var parentMap: [Int32: Int32] = [:]
        var candidates: [(pid: Int32, ppid: Int32)] = []

        for line in psOut.components(separatedBy: .newlines) {
            let parts = line.trimmingCharacters(in: .whitespaces)
                .split(maxSplits: 3, omittingEmptySubsequences: true, whereSeparator: \.isWhitespace)
            guard parts.count == 4,
                  let uid = UInt32(parts[0]),
                  let pid = Int32(parts[1]),
                  let ppid = Int32(parts[2]) else { continue }
            parentMap[pid] = ppid
            if uid == euid, parts[3].contains("--hub") {
                candidates.append((pid, ppid))
            }
        }

        var hubs: [AgyHubProcessSnapshot] = []
        for item in candidates {
            guard let exe = MacOSProcessController.executablePath(for: item.pid),
                  URL(fileURLWithPath: exe).resolvingSymlinksInPath().path == canonicalAgy,
                  let argv = MacOSProcessController.readExactArgv(pid: item.pid),
                  isAppDataHub(argv: argv) else {
                continue
            }

            let owner = resolveOwner(pid: item.pid, parentMap: parentMap)
            let ideOwned = (owner == .ide)
            if owner == .ide && targetClient != .antigravityIDE && !restartIde {
                continue
            }
            if owner == .desktop && targetClient == .antigravityIDE {
                continue
            }

            hubs.append(AgyHubProcessSnapshot(
                pid: item.pid,
                executable: exe,
                args: Array(argv.dropFirst()),
                ideOwned: ideOwned
            ))
        }
        return hubs
    }

    /// Stop a hub process (5s timeout). Returns `true` if the hub should be manually restarted by us (i.e. not IDE-owned).
    public static func stop(_ hub: AgyHubProcessSnapshot) -> Bool {
        guard MacOSProcessController.isProcessAlive(hub.pid) else {
            return !hub.ideOwned
        }
        _ = kill(hub.pid, SIGTERM)
        _ = MacOSProcessController.waitForExit(pids: [hub.pid], timeoutSeconds: 5.0)
        return !hub.ideOwned
    }

    /// Restart stopped non-IDE hubs and verify TCP LISTEN readiness via `lsof` within 5s.
    public static func restart(_ hubs: [AgyHubProcessSnapshot]) throws {
        for hub in hubs where !hub.ideOwned {
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: hub.executable)
            proc.arguments = hub.args
            proc.standardInput = FileHandle.nullDevice
            proc.standardOutput = FileHandle.nullDevice
            proc.standardError = FileHandle.nullDevice
            try proc.run()

            let pid = proc.processIdentifier
            let ready = waitForTcpListener(pid: pid, timeoutSeconds: 5.0)
            if !ready {
                proc.terminate()
                throw NSError(domain: "AgyHubController", code: 1, userInfo: [NSLocalizedDescriptionKey: "agy --hub 重启后 5 秒内未就绪监听"])
            }
        }
    }

    private static func waitForTcpListener(pid: Int32, timeoutSeconds: TimeInterval) -> Bool {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            if !MacOSProcessController.isProcessAlive(pid) { return false }
            let remaining = max(0.1, min(0.5, deadline.timeIntervalSinceNow))
            if let out = MacOSProcessController.runCapture(
                "/usr/sbin/lsof",
                ["-nP", "-a", "-p", "\(pid)", "-iTCP", "-sTCP:LISTEN", "-Fn"],
                timeoutSeconds: remaining
            ) {
                if out.components(separatedBy: .newlines).contains(where: { $0.hasPrefix("n") }) {
                    return true
                }
            }
            Thread.sleep(forTimeInterval: 0.1)
        }
        return false
    }

    private enum HubOwner { case ide, desktop, standalone }

    private static func resolveOwner(pid: Int32, parentMap: [Int32: Int32]) -> HubOwner {
        var cur = parentMap[pid] ?? 0
        for _ in 0..<16 {
            guard cur > 1 else { break }
            if let exe = MacOSProcessController.executablePath(for: cur)?.lowercased() {
                if exe.contains("antigravity ide.app") { return .ide }
                if exe.contains("antigravity.app") { return .desktop }
            }
            guard let next = parentMap[cur], next != cur else { break }
            cur = next
        }
        return .standalone
    }

    private static func isAppDataHub(argv: [String]) -> Bool {
        var hubCount = 0
        var appDataMatches = 0
        var i = 1
        while i < argv.count {
            let a = argv[i]
            if a == "--hub" {
                hubCount += 1
            } else if a == "--app_data_dir", i + 1 < argv.count {
                if argv[i + 1] == "antigravity" { appDataMatches += 1 }
                i += 2
                continue
            } else if a == "--app_data_dir=antigravity" {
                appDataMatches += 1
            }
            i += 1
        }
        return hubCount == 1 && appDataMatches == 1
    }
}
