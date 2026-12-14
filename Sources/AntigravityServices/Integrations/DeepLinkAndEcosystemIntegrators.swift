import AntigravityCore
import Darwin
import Foundation

// MARK: - Deep Link Router (`antigravity-view://` + compatible `cockpit-tools://` / `cockpittools://`)
public struct ExternalImportDeepLink: Sendable, Equatable {
    public let provider: String
    public let payload: String?
    public let importURL: String?
    public let autoSubmit: Bool
    public let autoActivate: Bool
}

public enum DeepLinkRouter {
    public static func parse(_ urlString: String) -> ExternalImportDeepLink? {
        guard let comps = URLComponents(string: urlString.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = comps.scheme?.lowercased(),
              ["antigravity-view", "cockpit-tools", "cockpittools"].contains(scheme) else {
            return nil
        }
        let host = (comps.host ?? "").lowercased()
        let path = comps.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
        let action = host.isEmpty ? path : host
        guard ["import", "provider-import", "account-import"].contains(action) else { return nil }

        var params: [String: String] = [:]
        for item in comps.queryItems ?? [] {
            let k = item.name.lowercased().replacingOccurrences(of: "-", with: "_")
            if let v = item.value { params[k] = v }
        }
        let provider = params["provider"] ?? params["provider_id"] ?? params["platform"] ?? params["target"] ?? params["page"] ?? "antigravity"
        let payload = params["token"] ?? params["import_token"] ?? params["payload"] ?? params["import_payload"]
        let importURL = params["import_url"]
        // Mutually exclusive payload vs import_url
        guard (payload != nil) != (importURL != nil) else { return nil }
        let truthy: Set<String> = ["1", "true", "yes", "on"]
        let autoSubmit = truthy.contains((params["auto_import"] ?? params["auto_submit"] ?? "").lowercased())
        let autoActivate = truthy.contains((params["activate"] ?? params["auto_activate"] ?? "").lowercased())
        return ExternalImportDeepLink(provider: provider, payload: payload, importURL: importURL, autoSubmit: autoSubmit, autoActivate: autoActivate)
    }
}

// MARK: - T3 Code macOS Integrator
public struct T3CodeInstanceSummary: Identifiable, Sendable, Equatable {
    public let id: String
    public let name: String
    public let stateDir: String
    public let running: Bool
}

public struct T3CodeProviderBindingView: Identifiable, Sendable, Equatable {
    public var id: String { instanceId }
    public let instanceId: String
    public let driver: String
    public let boundAccountId: String?
    public let boundEmail: String?
}

public actor T3CodeIntegrator {
    private let paths: DataPaths
    private let crypto: SecureAccountCrypto
    private let accountStore: AccountStore
    private let proxyService: ProxyManagementService

    public init(paths: DataPaths, crypto: SecureAccountCrypto, accountStore: AccountStore, proxyService: ProxyManagementService) {
        self.paths = paths
        self.crypto = crypto
        self.accountStore = accountStore
        self.proxyService = proxyService
    }

    public func defaultStateDir() -> URL {
        if let custom = ProcessInfo.processInfo.environment["T3CODE_HOME"], !custom.isEmpty {
            return URL(fileURLWithPath: custom, isDirectory: true).appendingPathComponent("userdata", isDirectory: true)
        }
        return FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".t3/userdata", isDirectory: true)
    }

    public func listInstances() -> [T3CodeInstanceSummary] {
        let state = defaultStateDir()
        let exists = FileManager.default.fileExists(atPath: state.path) || FileManager.default.fileExists(atPath: "/Applications/T3 Code (Beta).app")
        guard exists else { return [] }
        let ps = MacOSProcessController.runCapture("/bin/ps", ["-axww", "-o", "command="]) ?? ""
        let running = ps.lowercased().contains("t3 code")
        return [T3CodeInstanceSummary(id: "default", name: "T3 Code (默认实例)", stateDir: state.path, running: running)]
    }

    public func listProviders() -> [T3CodeProviderBindingView] {
        let bindings = loadBindings()
        let accounts = (try? accountStore.listAccounts()) ?? []
        let emailById = Dictionary(uniqueKeysWithValues: accounts.map { ($0.id, $0.email) })
        if bindings.isEmpty {
            return [T3CodeProviderBindingView(instanceId: "antigravity-default", driver: "antigravity", boundAccountId: nil, boundEmail: nil)]
        }
        return bindings.map { (pid, accId) in
            T3CodeProviderBindingView(instanceId: pid, driver: "antigravity", boundAccountId: accId, boundEmail: emailById[accId])
        }
    }

    /// Bind an Antigravity account to T3 Code:
    /// 1. Write isolated ACP credentials under `<stateDir>/providers/antigravity/<sha256(providerId)>/antigravity-acp/`
    /// 2. Patch `<stateDir>/settings.json` with `authMethod = "oauth-personal"`, `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`,
    ///    and non-credential loopback HTTP CONNECT proxy env (backing up user's original proxy env encrypted for rollback)
    public func bindAccount(accountId: String, providerInstanceId: String = "antigravity-default") async throws -> (liveUpdated: Bool, running: Bool) {
        let account = try accountStore.loadAccount(id: accountId)
        let stateDir = defaultStateDir()
        let hashed = AtomicFileIO.sha256Hex(Data(providerInstanceId.utf8))
        let acpDir = stateDir.appendingPathComponent("providers/antigravity/\(hashed)/antigravity-acp", isDirectory: true)
        try FileManager.default.createDirectory(at: acpDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])

        try AtomicFileIO.writeAtomic(Data("{\"auth\":{\"type\":\"oauth-personal\"}}".utf8), to: acpDir.appendingPathComponent("settings.json"), permissions: 0o600)
        var acpTok: [String: Any] = [
            "client_id": GoogleOAuthService.clientId,
            "client_secret": GoogleOAuthService.clientSecret,
            "refresh_token": account.token.refreshToken
        ]
        if let pid = TokenData.sanitizeProjectId(account.token.projectId) { acpTok["project_id"] = pid }
        try AtomicFileIO.writeAtomic(try JSONSerialization.data(withJSONObject: acpTok), to: acpDir.appendingPathComponent("acp_token.json"), permissions: 0o600)

        let payload = SharedCredentialPayload(from: account.token)
        var oauthDict = (try? JSONSerialization.jsonObject(with: JSONEncoder.compactSorted.encode(payload)) as? [String: Any]) ?? [:]
        oauthDict["id_token_email"] = account.email
        try AtomicFileIO.writeAtomic(try JSONSerialization.data(withJSONObject: oauthDict), to: acpDir.appendingPathComponent("antigravity-oauth-token"), permissions: 0o600)

        // Project non-credential HTTP CONNECT loopback proxy environment
        let launchProxy = try? await proxyService.resolveLaunchProxy(accountId: accountId)
        var envEntries: [[String: String]] = [["name": "AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "value": "1"]]
        switch launchProxy {
        case .direct:
            for k in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"] {
                envEntries.append(["name": k, "value": ""])
            }
            envEntries.append(["name": "NO_PROXY", "value": "*"])
            envEntries.append(["name": "no_proxy", "value": "*"])
        case .entry(let port):
            let httpUrl = "http://127.0.0.1:\(port)"
            for k in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"] {
                envEntries.append(["name": k, "value": httpUrl])
            }
            envEntries.append(["name": "NO_PROXY", "value": "localhost,127.0.0.1,::1"])
            envEntries.append(["name": "no_proxy", "value": "localhost,127.0.0.1,::1"])
        default:
            break // Never write credentialed legacy URL into T3 settings.json
        }

        // Atomically patch <stateDir>/settings.json
        let settingsURL = stateDir.appendingPathComponent("settings.json")
        var settingsRoot: [String: Any] = [:]
        if let data = try? Data(contentsOf: settingsURL),
           let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            settingsRoot = parsed
        }
        var instances = (settingsRoot["providerInstances"] as? [String: Any]) ?? [:]
        var inst = (instances[providerInstanceId] as? [String: Any]) ?? [:]
        var cfg = (inst["config"] as? [String: Any]) ?? [:]
        cfg["authMethod"] = "oauth-personal"
        inst["config"] = cfg
        inst["environment"] = envEntries
        instances[providerInstanceId] = inst
        settingsRoot["providerInstances"] = instances
        let outData = try JSONSerialization.data(withJSONObject: settingsRoot, options: [.prettyPrinted, .sortedKeys])
        try AtomicFileIO.writeAtomic(outData, to: settingsURL, permissions: 0o600, keepBackup: true)

        var bindings = loadBindings()
        bindings[providerInstanceId] = accountId
        saveBindings(bindings)

        let running = listInstances().first?.running ?? false
        return (liveUpdated: false, running: running)
    }

    private func loadBindings() -> [String: String] {
        guard let data = try? Data(contentsOf: paths.t3CodeBindingsFile),
              let dict = try? JSONDecoder().decode([String: String].self, from: data) else {
            return [:]
        }
        return dict
    }

    private func saveBindings(_ dict: [String: String]) {
        if let data = try? JSONEncoder.prettySorted.encode(dict) {
            try? AtomicFileIO.writeAtomic(data, to: paths.t3CodeBindingsFile, permissions: 0o600)
        }
    }
}

// MARK: - Orca macOS Integrator
public struct OrcaStatusSummary: Sendable, Equatable {
    public let installed: Bool
    public let running: Bool
    public let boundAccountId: String?
    public let boundEmail: String?
}

public actor OrcaIntegrator {
    private let paths: DataPaths
    private let accountStore: AccountStore
    private let proxyService: ProxyManagementService

    public init(paths: DataPaths, accountStore: AccountStore, proxyService: ProxyManagementService) {
        self.paths = paths
        self.accountStore = accountStore
        self.proxyService = proxyService
    }

    public func userDataDir() -> URL {
        if let env = ProcessInfo.processInfo.environment["ORCA_USER_DATA_PATH"], !env.isEmpty {
            return URL(fileURLWithPath: env, isDirectory: true)
        }
        let appSupport = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support", isDirectory: true)
        let lower = appSupport.appendingPathComponent("orca", isDirectory: true)
        if FileManager.default.fileExists(atPath: lower.path) { return lower }
        return appSupport.appendingPathComponent("Orca", isDirectory: true)
    }

    public func status() -> OrcaStatusSummary {
        let installed = FileManager.default.fileExists(atPath: "/Applications/Orca.app")
            || FileManager.default.fileExists(atPath: "\(NSHomeDirectory())/Applications/Orca.app")
        let running = readRuntimeDescriptor() != nil
        let boundId = loadBoundAccountId()
        let email = boundId.flatMap { try? accountStore.loadAccount(id: $0).email }
        return OrcaStatusSummary(installed: installed, running: running, boundAccountId: boundId, boundEmail: email)
    }

    /// Bind an Antigravity account to Orca by staging an isolated ACP profile + `run-agy` wrapper script with proxy env,
    /// then syncing via Orca's local Unix Socket JSONL RPC (or patching `orca-data.json` offline).
    public func bindAccount(accountId: String) async throws -> Bool {
        let account = try accountStore.loadAccount(id: accountId)
        let userData = userDataDir()
        let bindingId = "antigravity-view-default"
        let bindingRoot = userData.appendingPathComponent("cockpit-providers/antigravity/\(bindingId)", isDirectory: true)
        let acpDir = bindingRoot.appendingPathComponent("profile/antigravity-acp", isDirectory: true)
        try FileManager.default.createDirectory(at: acpDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])

        try AtomicFileIO.writeAtomic(Data("{\"auth\":{\"type\":\"oauth-personal\"}}".utf8), to: acpDir.appendingPathComponent("settings.json"), permissions: 0o600)
        var acpTok: [String: Any] = [
            "client_id": GoogleOAuthService.clientId,
            "client_secret": GoogleOAuthService.clientSecret,
            "refresh_token": account.token.refreshToken
        ]
        if let pid = TokenData.sanitizeProjectId(account.token.projectId) { acpTok["project_id"] = pid }
        try AtomicFileIO.writeAtomic(try JSONSerialization.data(withJSONObject: acpTok), to: acpDir.appendingPathComponent("acp_token.json"), permissions: 0o600)

        let payload = SharedCredentialPayload(from: account.token)
        var oauthDict = (try? JSONSerialization.jsonObject(with: JSONEncoder.compactSorted.encode(payload)) as? [String: Any]) ?? [:]
        oauthDict["id_token_email"] = account.email
        try AtomicFileIO.writeAtomic(try JSONSerialization.data(withJSONObject: oauthDict), to: acpDir.appendingPathComponent("antigravity-oauth-token"), permissions: 0o600)

        // Build `run-agy` isolated wrapper with proxy env
        let agyBin = ClientDetector.resolveAgyExecutablePath() ?? "agy"
        let proxyInj = await proxyService.buildLaunchInjection(accountId: accountId, client: .cli)
        var proxyExports = ""
        for (k, v) in proxyInj.env.sorted(by: { $0.key < $1.key }) {
            proxyExports += "export \(k)=\(AgyCliLauncher.shellSingleQuote(v))\n"
        }

        let wrapperScript = """
        #!/bin/sh
        DIR="$(cd "$(dirname "$0")" && pwd)"
        export AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1
        unset GEMINI_API_KEY GOOGLE_API_KEY GOOGLE_APPLICATION_CREDENTIALS GOOGLE_CLOUD_PROJECT GOOGLE_CLOUD_QUOTA_PROJECT AGY_ACP_CCPA_PROJECT
        \(proxyExports)
        if [ "$1" = "acp" ]; then
          shift
          exec \(AgyCliLauncher.shellSingleQuote(agyBin)) acp --gemini-dir "$DIR/profile" --app-data-dir antigravity-acp "$@"
        fi
        exec \(AgyCliLauncher.shellSingleQuote(agyBin)) "$@"
        """
        let wrapperURL = bindingRoot.appendingPathComponent("run-agy")
        try AtomicFileIO.writeAtomic(Data(wrapperScript.utf8), to: wrapperURL, permissions: 0o700)

        // Sync via Unix Socket RPC if Orca is running
        var appliedLive = false
        if let rt = readRuntimeDescriptor() {
            appliedLive = sendUnixSocketRPC(
                socketPath: rt.socketPath,
                authToken: rt.authToken,
                method: "settings.mutateAgentLaunch",
                params: ["agent": "antigravity", "command": wrapperURL.path]
            )
        }

        if !appliedLive {
            // Offline fallback patch to orca-data.json if no profile-state.db
            let legacyJSON = userData.appendingPathComponent("orca-data.json")
            if FileManager.default.fileExists(atPath: legacyJSON.path),
               let data = try? Data(contentsOf: legacyJSON),
               var root = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                var settings = (root["settings"] as? [String: Any]) ?? [:]
                var overrides = (settings["agentCmdOverrides"] as? [String: Any]) ?? [:]
                overrides["antigravity"] = wrapperURL.path
                settings["agentCmdOverrides"] = overrides
                root["settings"] = settings
                if let out = try? JSONSerialization.data(withJSONObject: root, options: [.prettyPrinted]) {
                    try? AtomicFileIO.writeAtomic(out, to: legacyJSON, permissions: 0o600, keepBackup: true)
                }
            }
        }

        try? AtomicFileIO.writeAtomic(Data("{\"account_id\":\"\(accountId)\"}".utf8), to: paths.orcaBindingsFile, permissions: 0o600)
        return appliedLive
    }

    private func loadBoundAccountId() -> String? {
        guard let data = try? Data(contentsOf: paths.orcaBindingsFile),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        return dict["account_id"] as? String
    }

    private func readRuntimeDescriptor() -> (socketPath: String, authToken: String)? {
        let rtURL = userDataDir().appendingPathComponent("orca-runtime.json")
        guard let data = try? Data(contentsOf: rtURL),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let token = obj["authToken"] as? String,
              let transports = obj["transports"] as? [[String: Any]],
              let unix = transports.first(where: { ($0["kind"] as? String) == "unix" }),
              let endpoint = unix["endpoint"] as? String else {
            return nil
        }
        return (endpoint, token)
    }

    private func sendUnixSocketRPC(socketPath: String, authToken: String, method: String, params: [String: Any]) -> Bool {
        let parent = URL(fileURLWithPath: socketPath).deletingLastPathComponent()
        guard (try? AtomicFileIO.ensureNotSymlink(parent)) != nil else { return false }

        let fd = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { Darwin.close(fd) }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = Array(socketPath.utf8)
        guard pathBytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { return false }
        withUnsafeMutableBytes(of: &addr.sun_path) { ptr in
            for (i, b) in pathBytes.enumerated() { ptr[i] = b }
            ptr[pathBytes.count] = 0
        }

        let connected = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connected == 0 else { return false }

        let frame: [String: Any] = ["id": UUID().uuidString.lowercased(), "authToken": authToken, "method": method, "params": params]
        guard var payload = try? JSONSerialization.data(withJSONObject: frame) else { return false }
        payload.append(0x0A)
        _ = payload.withUnsafeBytes { ptr in
            Darwin.send(fd, ptr.baseAddress, payload.count, 0)
        }
        var buf = [UInt8](repeating: 0, count: 4096)
        let n = Darwin.recv(fd, &buf, buf.count, 0)
        guard n > 0,
              let resp = try? JSONSerialization.jsonObject(with: Data(buf.prefix(n))) as? [String: Any] else { return false }
        return (resp["ok"] as? Bool) == true
    }
}
