import AntigravityCore
import Foundation

public struct WakeupPromptResult: Sendable {
    public let replyText: String
    public let transport: WakeupTransportMode
    public let durationMs: Int64
}

/// Implements all 3 wakeup transport channels:
/// 1. Standalone ACP (`agy acp --sandbox`, JSON-RPC 2.0, concurrency 3, 90s / 128KB, rejects interactive/tool_call, verifies acp-server.log)
/// 2. Wakeup Gateway (official `language_server` + Cascade RPC; falls back cleanly to Clientless if binary unavailable)
/// 3. Clientless SSE (`POST {base_url}/v1internal:streamGenerateContent?alt=sse`, ignores `thought == true`)
public actor WakeupTransportCoordinator {
    private static let maxAcpConcurrency = 3
    private static let maxReplyBytes = 128 * 1024

    private let configStore: ConfigStore
    private var activeAcpSlots = 0
    private var acpWaiters: [CheckedContinuation<Void, Never>] = []

    public init(configStore: ConfigStore) {
        self.configStore = configStore
    }

    public func execute(
        account: Account,
        model: String,
        prompt: String,
        maxOutputTokens: Int,
        preferredTransport: WakeupTransportMode,
        proxyEnv: [String: String] = [:]
    ) async throws -> WakeupPromptResult {
        switch preferredTransport {
        case .acp:
            if supportsAcp() {
                return try await runAcp(account: account, model: model, prompt: prompt, proxyEnv: proxyEnv)
            }
            return try await runClientless(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens)
        case .clientGateway:
            if locateOfficialLanguageServer() != nil {
                do {
                    return try await runGateway(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens, proxyEnv: proxyEnv)
                } catch {
                    // Preserve structured risk errors from official LS without falling back
                    if error.localizedDescription.hasPrefix(WakeupErrorClassifier.structuredPrefix) {
                        throw error
                    }
                    return try await runClientless(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens)
                }
            }
            return try await runClientless(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens)
        case .clientless:
            return try await runClientless(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens)
        }
    }

    // MARK: - Channel 1: Standalone ACP (`agy acp --sandbox`)
    public func supportsAcp() -> Bool {
        guard let agy = ClientDetector.resolveAgyExecutablePath(configuredPath: configStore.load().antigravityCliPath) else {
            return false
        }
        guard let out = MacOSProcessController.runCapture(agy, ["acp", "--help"], timeoutSeconds: 3.0) else { return false }
        return ["--gemini-dir", "--app-data-dir", "--include-default-customizations", "--sandbox"].allSatisfy { out.contains($0) }
    }

    private func acquireAcpSlot() async {
        if activeAcpSlots < Self.maxAcpConcurrency {
            activeAcpSlots += 1
            return
        }
        await withCheckedContinuation { acpWaiters.append($0) }
    }

    private func releaseAcpSlot() {
        if let next = acpWaiters.first {
            acpWaiters.removeFirst()
            next.resume()
        } else {
            activeAcpSlots = max(0, activeAcpSlots - 1)
        }
    }

    private func runAcp(account: Account, model: String, prompt: String, proxyEnv: [String: String]) async throws -> WakeupPromptResult {
        await acquireAcpSlot()
        defer { releaseAcpSlot() }
        let start = Date()

        guard let agyPath = ClientDetector.resolveAgyExecutablePath(configuredPath: configStore.load().antigravityCliPath) else {
            throw NSError(domain: "WakeupACP", code: 1, userInfo: [NSLocalizedDescriptionKey: "未找到 agy 可执行文件"])
        }

        let tempRoot = DataPaths.darwinUserTempDirectory().appendingPathComponent("agv-acp-\(UUID().uuidString.lowercased())", isDirectory: true)
        let profileDir = tempRoot.appendingPathComponent("profile", isDirectory: true)
        let acpDir = profileDir.appendingPathComponent("antigravity-acp", isDirectory: true)
        let acpTmp = acpDir.appendingPathComponent("tmp", isDirectory: true)
        let workspaceDir = tempRoot.appendingPathComponent("workspace", isDirectory: true)
        try FileManager.default.createDirectory(at: acpTmp, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try FileManager.default.createDirectory(at: workspaceDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        // Write 3 isolated profile files
        try AtomicFileIO.writeAtomic(Data("{\"auth\":{\"type\":\"oauth-personal\"}}".utf8), to: acpDir.appendingPathComponent("settings.json"), permissions: 0o600)

        var acpTokenObj: [String: Any] = [
            "client_id": GoogleOAuthService.clientId,
            "client_secret": GoogleOAuthService.clientSecret,
            "refresh_token": account.token.refreshToken,
            "token_uri": GoogleOAuthService.tokenURL,
            "scopes": [
                "https://www.googleapis.com/auth/cloud-platform",
                "https://www.googleapis.com/auth/userinfo.email",
                TokenData.aicodeScope
            ]
        ]
        if let pid = TokenData.sanitizeProjectId(account.token.projectId) {
            acpTokenObj["project_id"] = pid
        }
        try AtomicFileIO.writeAtomic(try JSONSerialization.data(withJSONObject: acpTokenObj), to: acpDir.appendingPathComponent("acp_token.json"), permissions: 0o600)

        let payload = SharedCredentialPayload(from: account.token)
        var oauthDict = (try? JSONSerialization.jsonObject(with: JSONEncoder.compactSorted.encode(payload)) as? [String: Any]) ?? [:]
        oauthDict["id_token_email"] = account.email
        try AtomicFileIO.writeAtomic(try JSONSerialization.data(withJSONObject: oauthDict), to: acpDir.appendingPathComponent("antigravity-oauth-token"), permissions: 0o600)

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: agyPath)
        proc.arguments = [
            "acp",
            "--gemini-dir", profileDir.path,
            "--app-data-dir", "antigravity-acp",
            "--include-default-customizations=false",
            "--sandbox"
        ]
        proc.currentDirectoryURL = workspaceDir

        var env = ProcessInfo.processInfo.environment
        for bad in [
            "GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_APPLICATION_CREDENTIALS",
            "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_LOCATION", "GOOGLE_CLOUD_QUOTA_PROJECT",
            "GOOGLE_GENAI_USE_VERTEXAI", "GCLOUD_PROJECT", "CLOUDSDK_CORE_PROJECT",
            "AGY_ACP_CCPA_PROJECT", "AGY_ACP_ENABLE_OAUTH", "BROWSER", "NODE_OPTIONS"
        ] {
            env.removeValue(forKey: bad)
        }
        env["GEMINI_HOME"] = profileDir.path
        env["SSH_CONNECTION"] = "127.0.0.1 0 127.0.0.1 0"
        env["AGY_CLI_FORCE_FILE_TOKEN_STORAGE"] = "1"
        env["AGY_ACP_FORCE_FILE_STORAGE"] = "1"
        env["AGY_CLI_DISABLE_AUTO_UPDATE"] = "true"
        env["TMPDIR"] = acpTmp.path
        for (k, v) in proxyEnv { env[k] = v }
        proc.environment = env

        let stdinPipe = Pipe()
        let stdoutPipe = Pipe()
        proc.standardInput = stdinPipe
        proc.standardOutput = stdoutPipe
        proc.standardError = FileHandle.nullDevice

        try proc.run()
        defer {
            try? stdinPipe.fileHandleForWriting.close()
            if proc.isRunning {
                proc.terminate()
                kill(proc.processIdentifier, SIGKILL)
            }
        }

        let session = AcpJsonRpcClient(writer: stdinPipe.fileHandleForWriting, reader: stdoutPipe.fileHandleForReading)

        // 1. initialize
        _ = try session.request(id: 1, method: "initialize", params: [
            "protocolVersion": 1,
            "clientCapabilities": ["fs": ["readTextFile": false, "writeTextFile": false], "terminal": false],
            "clientInfo": ["name": "antigravity-view", "title": "Antigravity View", "version": "1.0.0"]
        ], timeoutSeconds: 20)

        // 2. authenticate
        _ = try session.request(id: 2, method: "authenticate", params: ["methodId": "oauth-personal"], timeoutSeconds: 20)

        // 3. session/new
        let sessionResp = try session.request(id: 3, method: "session/new", params: [
            "cwd": workspaceDir.path,
            "mcpServers": []
        ], timeoutSeconds: 25)
        guard let sessionId = sessionResp["sessionId"] as? String, !sessionId.isEmpty else {
            throw NSError(domain: "WakeupACP", code: 2, userInfo: [NSLocalizedDescriptionKey: "WAKEUP_ACP_NO_SESSION"])
        }

        // Verify acp-server log identity (best-effort if log exists)
        if let logEmail = inspectAcpServerLogEmail(acpDir: acpDir, pid: proc.processIdentifier),
           logEmail.caseInsensitiveCompare(account.email) != .orderedSame {
            throw NSError(domain: "WakeupACP", code: 401, userInfo: [NSLocalizedDescriptionKey: "WAKEUP_ACP_AUTH_REQUIRED"])
        }

        // 4. Select model via set_config_option or set_model
        if let cfgOpts = sessionResp["configOptions"] as? [[String: Any]],
           cfgOpts.contains(where: { ($0["id"] as? String) == "model" && ($0["type"] as? String) == "select" }) {
            _ = try? session.request(id: 4, method: "session/set_config_option", params: [
                "sessionId": sessionId,
                "configId": "model",
                "value": model
            ], timeoutSeconds: 15)
        } else {
            _ = try? session.request(id: 4, method: "session/set_model", params: [
                "sessionId": sessionId,
                "modelId": model
            ], timeoutSeconds: 15)
        }

        // 5. session/prompt (up to 90s, 128KB cap, rejecting interactive tool_call)
        var collected = ""
        let promptResp = try session.request(
            id: 5,
            method: "session/prompt",
            params: [
                "sessionId": sessionId,
                "prompt": [["type": "text", "text": prompt]]
            ],
            timeoutSeconds: 90,
            onNotification: { method, params in
                guard method == "session/update",
                      (params["sessionId"] as? String) == sessionId,
                      let upd = params["update"] as? [String: Any],
                      let kind = upd["sessionUpdate"] as? String else { return nil }
                if kind == "tool_call" || kind == "tool_call_update" {
                    return "WAKEUP_ACP_INTERACTIVE"
                }
                if kind == "agent_message_chunk",
                   let content = upd["content"] as? [String: Any],
                   let text = content["text"] as? String {
                    if collected.utf8.count < Self.maxReplyBytes {
                        collected.append(text)
                    }
                }
                return nil
            }
        )

        let stopReason = (promptResp["stopReason"] as? String ?? "").lowercased()
        guard (stopReason == "end_turn" || stopReason == "max_tokens") && !collected.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw NSError(domain: "WakeupACP", code: 3, userInfo: [NSLocalizedDescriptionKey: "WAKEUP_ACP_NO_REPLY"])
        }

        return WakeupPromptResult(
            replyText: collected.trimmingCharacters(in: .whitespacesAndNewlines),
            transport: .acp,
            durationMs: Int64(Date().timeIntervalSince(start) * 1000)
        )
    }

    private func inspectAcpServerLogEmail(acpDir: URL, pid: Int32) -> String? {
        let logDir = acpDir.appendingPathComponent("log", isDirectory: true)
        guard let files = try? FileManager.default.contentsOfDirectory(at: logDir, includingPropertiesForKeys: nil) else { return nil }
        guard let match = files.first(where: { $0.lastPathComponent.hasPrefix("acp-server-") && $0.lastPathComponent.hasSuffix("-\(pid).log") }),
              let raw = try? Data(contentsOf: match) else { return nil }
        let text = String(decoding: raw.prefix(64 * 1024), as: UTF8.self)
        if text.contains("Using keyring") { return "__keyring_forbidden__" }
        for line in text.components(separatedBy: .newlines).reversed() {
            if let r = line.range(of: "email=") {
                let tok = line[r.upperBound...].split(whereSeparator: \.isWhitespace).first.map(String.init) ?? ""
                let clean = tok.trimmingCharacters(in: CharacterSet(charactersIn: "\",;"))
                if clean.contains("@") { return clean }
            }
        }
        return nil
    }

    // MARK: - Channel 2: Wakeup Gateway (Official language_server + Cascade RPC)
    private func locateOfficialLanguageServer() -> (path: String, standalone: Bool)? {
        let cfg = configStore.load()
        let fm = FileManager.default
        let ideRoot = URL(fileURLWithPath: cfg.antigravityAppPath)
        #if arch(arm64)
        let ideNames = ["language_server_macos_arm", "language_server_macos_arm64", "language_server"]
        #else
        let ideNames = ["language_server_macos_x64", "language_server_macos_amd64", "language_server"]
        #endif
        for name in ideNames {
            let p = ideRoot.appendingPathComponent("Contents/Resources/app/extensions/antigravity/bin/\(name)").path
            if fm.isExecutableFile(atPath: p) { return (p, false) }
        }
        let deskRoot = URL(fileURLWithPath: cfg.antigravityLegacyAppPath)
        let standalonePath = deskRoot.appendingPathComponent("Contents/Resources/bin/language_server").path
        if fm.isExecutableFile(atPath: standalonePath) { return (standalonePath, true) }
        return nil
    }

    private func runGateway(
        account: Account,
        model: String,
        prompt: String,
        maxOutputTokens: Int,
        proxyEnv: [String: String]
    ) async throws -> WakeupPromptResult {
        // Launch standalone language_server in isolated gemini dir with JETSKI_OAUTH_TOKEN (never --subclient_type hub)
        guard let ls = locateOfficialLanguageServer(), ls.standalone else {
            return try await runClientless(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens)
        }
        let start = Date()
        let tempRoot = DataPaths.darwinUserTempDirectory().appendingPathComponent("agv-ls-\(UUID().uuidString.lowercased())", isDirectory: true)
        try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let csrf = UUID().uuidString.lowercased()
        let endpoint = CloudCodeHttpClient.resolveBaseURL(isGcpTos: account.token.isGcpTos, projectId: account.token.projectId)
        let ideVer = CloudCodeHttpClient.effectiveIdeVersion(configuredIdePath: configStore.load().antigravityLegacyAppPath)

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: ls.path)
        proc.arguments = [
            "--standalone",
            "--csrf_token", csrf,
            "--cloud_code_endpoint", endpoint,
            "--gemini_dir", tempRoot.path,
            "--app_data_dir", "cockpit-antigravity-wakeup",
            "--override_ide_name", "antigravity",
            "--override_ide_version", ideVer,
            "--override_user_agent_name", "antigravity"
        ]
        var env = ProcessInfo.processInfo.environment
        for k in ["GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_QUOTA_PROJECT", "AGY_ACP_CCPA_PROJECT"] { env.removeValue(forKey: k) }
        env["GEMINI_HOME"] = tempRoot.path
        env["JETSKI_OAUTH_TOKEN"] = account.token.accessToken
        for (k, v) in proxyEnv { env[k] = v }
        proc.environment = env

        let logPipe = Pipe()
        proc.standardOutput = logPipe
        proc.standardError = logPipe
        proc.standardInput = FileHandle.nullDevice

        try proc.run()
        defer {
            if proc.isRunning {
                proc.terminate()
                kill(proc.processIdentifier, SIGKILL)
            }
        }

        // Wait up to 15s for LS port announcement in stdout/stderr
        guard let lsPort = await detectListeningPort(from: logPipe.fileHandleForReading, pid: proc.processIdentifier, timeoutSeconds: 15) else {
            return try await runClientless(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens)
        }

        let loopbackSession = Self.makeLoopbackSelfSignedSession()
        defer { loopbackSession.invalidateAndCancel() }

        func rpcData(_ method: String, bodyData: Data) async throws -> Data {
            var req = URLRequest(url: URL(string: "https://127.0.0.1:\(lsPort)/exa.language_server_pb.LanguageServerService/\(method)")!)
            req.httpMethod = "POST"
            req.timeoutInterval = 20
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.setValue("1", forHTTPHeaderField: "Connect-Protocol-Version")
            req.setValue(csrf, forHTTPHeaderField: "x-codeium-csrf-token")
            req.httpBody = bodyData
            let (data, _) = try await loopbackSession.data(for: req)
            return data
        }

        let startBody = try JSONSerialization.data(withJSONObject: ["source": "CORTEX_TRAJECTORY_SOURCE_INTERACTIVE_CASCADE"])
        let startRaw = try await rpcData("StartCascade", bodyData: startBody)
        let startResp = (try? JSONSerialization.jsonObject(with: startRaw) as? [String: Any]) ?? [:]
        guard let cascadeId = startResp["cascadeId"] as? String, !cascadeId.isEmpty else {
            return try await runClientless(account: account, model: model, prompt: prompt, maxOutputTokens: maxOutputTokens)
        }
        let deleteBody = (try? JSONSerialization.data(withJSONObject: ["cascadeId": cascadeId])) ?? Data()
        defer {
            Task { _ = try? await rpcData("DeleteCascadeTrajectory", bodyData: deleteBody) }
        }

        let modelEnum = mapModelNameToEnum(model)
        let sendBody = try JSONSerialization.data(withJSONObject: [
            "cascadeId": cascadeId,
            "items": [["text": prompt]],
            "cascadeConfig": [
                "plannerConfig": ["requestedModel": ["model": modelEnum], "maxOutputTokens": max(128, maxOutputTokens)],
                "checkpointConfig": ["maxOutputTokens": max(128, maxOutputTokens)]
            ]
        ])
        _ = try await rpcData("SendUserCascadeMessage", bodyData: sendBody)

        // Poll GetCascadeTrajectory every 250ms up to 240 rounds (60s)
        var lastRunningError: String?
        let getBody = try JSONSerialization.data(withJSONObject: ["cascadeId": cascadeId])
        for _ in 0..<240 {
            try await Task.sleep(nanoseconds: 250_000_000)
            let trajRaw = try await rpcData("GetCascadeTrajectory", bodyData: getBody)
            let trajResp = (try? JSONSerialization.jsonObject(with: trajRaw) as? [String: Any]) ?? [:]
            let trajectory = trajResp["trajectory"] as? [String: Any]
            let trajId = trajectory?["trajectoryId"] as? String
            let statusStr = (trajResp["status"] as? String ?? "").uppercased()
            let steps = (trajectory?["steps"] as? [[String: Any]]) ?? []

            for step in steps.reversed() {
                if let pr = step["plannerResponse"] as? [String: Any] {
                    if let text = (pr["modifiedResponse"] as? String ?? pr["response"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty {
                        return WakeupPromptResult(replyText: text, transport: .clientGateway, durationMs: Int64(Date().timeIntervalSince(start) * 1000))
                    }
                }
                if let errMsg = step["errorMessage"] as? [String: Any] {
                    let encoded = buildStructuredLsError(errMsg: errMsg, trajectoryId: trajId, email: account.email)
                    if statusStr.contains("RUNNING") {
                        lastRunningError = encoded
                    } else {
                        throw NSError(domain: "WakeupGateway", code: 403, userInfo: [NSLocalizedDescriptionKey: encoded])
                    }
                }
            }
            if !statusStr.contains("RUNNING") && lastRunningError != nil {
                throw NSError(domain: "WakeupGateway", code: 403, userInfo: [NSLocalizedDescriptionKey: lastRunningError!])
            }
        }
        throw NSError(domain: "WakeupGateway", code: -1001, userInfo: [NSLocalizedDescriptionKey: "Wakeup Gateway 轮询超时 (60s)"])
    }

    // MARK: - Channel 3: Clientless SSE (`v1internal:streamGenerateContent?alt=sse`)
    public func runClientless(
        account: Account,
        model: String,
        prompt: String,
        maxOutputTokens: Int,
        session: URLSession = .shared
    ) async throws -> WakeupPromptResult {
        let start = Date()
        let baseURL = CloudCodeHttpClient.resolveBaseURL(isGcpTos: account.token.isGcpTos, projectId: account.token.projectId)
        let ideVer = CloudCodeHttpClient.effectiveIdeVersion()
        let tsMs = Int64(Date().timeIntervalSince1970 * 1000)
        let rand6 = String(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(6).lowercased())

        var innerRequest: [String: Any] = [
            "contents": [["role": "user", "parts": [["text": prompt]]]],
            "session_id": "sess_\(tsMs)_\(rand6)",
            "systemInstruction": [
                "parts": [[
                    "text": "You are Antigravity, a powerful agentic AI coding assistant designed by the Google Deepmind team working on Advanced Agentic Coding.You are pair programming with a USER to solve their coding task. The task may require creating a new codebase, modifying or debugging an existing codebase, or simply answering a question.**Absolute paths only****Proactiveness**"
                ]]
            ]
        ]
        if maxOutputTokens > 0 {
            innerRequest["generationConfig"] = ["temperature": 0, "maxOutputTokens": maxOutputTokens]
        }

        var body: [String: Any] = [
            "requestId": "req_\(tsMs)_\(rand6)",
            "model": model,
            "userAgent": "antigravity",
            "requestType": "agent",
            "request": innerRequest
        ]
        if let pid = TokenData.sanitizeProjectId(account.token.projectId) {
            body["project"] = pid
        }

        var req = URLRequest(url: URL(string: "\(baseURL)/v1internal:streamGenerateContent?alt=sse")!)
        req.httpMethod = "POST"
        req.timeoutInterval = 25
        req.setValue("Bearer \(account.token.accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue(CloudCodeHttpClient.cloudCodeUserAgent(ideVersion: ideVer), forHTTPHeaderField: "User-Agent")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, resp) = try await session.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 {
            throw NSError(domain: "WakeupClientless", code: 401, userInfo: [NSLocalizedDescriptionKey: "Authorization expired"])
        }
        guard (200..<300).contains(status) else {
            let errText = String(decoding: data.prefix(1500), as: UTF8.self)
            throw NSError(domain: "WakeupClientless", code: status, userInfo: [NSLocalizedDescriptionKey: errText])
        }

        let text = Self.parseSseResponseText(data: data)
        guard !text.isEmpty else {
            throw NSError(domain: "WakeupClientless", code: 2, userInfo: [NSLocalizedDescriptionKey: "WAKEUP_DIRECT_NO_REPLY"])
        }
        return WakeupPromptResult(replyText: text, transport: .clientless, durationMs: Int64(Date().timeIntervalSince(start) * 1000))
    }

    public static func parseSseResponseText(data: Data) -> String {
        let raw = String(decoding: data, as: UTF8.self)
        var collected = ""
        for line in raw.components(separatedBy: .newlines) {
            let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty || trimmed == "data: [DONE]" { continue }
            let jsonStr = trimmed.hasPrefix("data:") ? String(trimmed.dropFirst(5)).trimmingCharacters(in: .whitespaces) : trimmed
            guard jsonStr.hasPrefix("{"), let d = jsonStr.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { continue }
            let container = (obj["response"] as? [String: Any]) ?? obj
            guard let candidates = container["candidates"] as? [[String: Any]],
                  let content = candidates.first?["content"] as? [String: Any],
                  let parts = content["parts"] as? [[String: Any]] else { continue }
            for part in parts {
                if (part["thought"] as? Bool) == true { continue }
                if let t = part["text"] as? String { collected.append(t) }
            }
        }
        return collected.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func detectListeningPort(from handle: FileHandle, pid: Int32, timeoutSeconds: TimeInterval) async -> Int? {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            if !MacOSProcessController.isProcessAlive(pid) { return nil }
            if let out = MacOSProcessController.runCapture("/usr/sbin/lsof", ["-nP", "-a", "-p", "\(pid)", "-iTCP", "-sTCP:LISTEN", "-Fn"], timeoutSeconds: 0.5) {
                for line in out.components(separatedBy: .newlines) where line.hasPrefix("n") {
                    if let colon = line.lastIndex(of: ":"), let port = Int(line[line.index(after: colon)...]) {
                        return port
                    }
                }
            }
            try? await Task.sleep(nanoseconds: 150_000_000)
        }
        return nil
    }

    private func mapModelNameToEnum(_ model: String) -> Int {
        let lower = model.lowercased()
        if lower.contains("3.8-flash") { return 1318 }
        if lower.contains("4-carbon") { return 1427 }
        if lower.contains("4-hydrogen") { return 1525 }
        if lower.contains("4-neon") { return 1600 }
        if lower.contains("3.1-pro-high") { return 1037 }
        if lower.contains("3.1-pro-low") { return 1036 }
        if lower.contains("sonnet-4-6") { return 1035 }
        if lower.contains("gpt-oss-120b") { return 342 }
        return 1318
    }

    private func buildStructuredLsError(errMsg: [String: Any], trajectoryId: String?, email: String) -> String {
        let msg = (errMsg["userErrorMessage"] as? String ?? errMsg["shortError"] as? String ?? "Cascade error")
        let rawStr = (try? String(decoding: JSONSerialization.data(withJSONObject: errMsg), as: UTF8.self)) ?? msg
        let classified = WakeupErrorClassifier.classify(rawMessage: rawStr, email: email)
        return WakeupErrorClassifier.encodeStructured(
            kind: classified.kind,
            message: msg,
            errorCode: classified.errorCode,
            validationUrl: classified.validationUrl,
            appealUrl: classified.appealUrl,
            trajectoryId: trajectoryId
        )
    }

    private static func makeLoopbackSelfSignedSession() -> URLSession {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.connectionProxyDictionary = [:]
        return URLSession(configuration: cfg, delegate: LoopbackTrustDelegate(), delegateQueue: nil)
    }
}

private final class LoopbackTrustDelegate: NSObject, URLSessionDelegate, @unchecked Sendable {
    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge, completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        if challenge.protectionSpace.host == "127.0.0.1" || challenge.protectionSpace.host == "localhost",
           let trust = challenge.protectionSpace.serverTrust {
            completionHandler(.useCredential, URLCredential(trust: trust))
        } else {
            completionHandler(.performDefaultHandling, nil)
        }
    }
}

private final class AcpJsonRpcClient {
    private let writer: FileHandle
    private let reader: FileHandle
    private var lineBuffer = Data()

    init(writer: FileHandle, reader: FileHandle) {
        self.writer = writer
        self.reader = reader
    }

    func request(
        id: Int,
        method: String,
        params: [String: Any],
        timeoutSeconds: TimeInterval,
        onNotification: ((String, [String: Any]) -> String?)? = nil
    ) throws -> [String: Any] {
        let frame: [String: Any] = ["jsonrpc": "2.0", "id": id, "method": method, "params": params]
        var data = try JSONSerialization.data(withJSONObject: frame)
        data.append(0x0A)
        try writer.write(contentsOf: data)

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            guard let line = readLineWithTimeout(until: deadline) else { continue }
            guard let obj = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any] else { continue }

            // Reject any bidirectional RPC request from server (has both method and id)
            if obj["method"] != nil && obj["id"] != nil {
                throw NSError(domain: "WakeupACP", code: 400, userInfo: [NSLocalizedDescriptionKey: "WAKEUP_ACP_INTERACTIVE"])
            }
            if let notifMethod = obj["method"] as? String, let notifParams = obj["params"] as? [String: Any] {
                if let abortReason = onNotification?(notifMethod, notifParams) {
                    throw NSError(domain: "WakeupACP", code: 400, userInfo: [NSLocalizedDescriptionKey: abortReason])
                }
                continue
            }
            if let respId = obj["id"] as? Int, respId == id {
                if let err = obj["error"] as? [String: Any] {
                    let code = err["code"] as? Int ?? -1
                    let msg = err["message"] as? String ?? "ACP RPC error"
                    if code == -32000 {
                        throw NSError(domain: "WakeupACP", code: 401, userInfo: [NSLocalizedDescriptionKey: "WAKEUP_ACP_AUTH_REQUIRED: \(msg)"])
                    }
                    throw NSError(domain: "WakeupACP", code: code, userInfo: [NSLocalizedDescriptionKey: msg])
                }
                return (obj["result"] as? [String: Any]) ?? [:]
            }
        }
        throw NSError(domain: "WakeupACP", code: -1001, userInfo: [NSLocalizedDescriptionKey: "ACP \(method) 超时"])
    }

    private func readLineWithTimeout(until deadline: Date) -> String? {
        let fd = reader.fileDescriptor
        while Date() < deadline {
            if let nl = lineBuffer.firstIndex(of: 0x0A) {
                let slice = lineBuffer.prefix(upTo: nl)
                lineBuffer.removeSubrange(lineBuffer.startIndex...nl)
                return String(decoding: slice, as: UTF8.self)
            }
            var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            let remMs = Int32(max(10, min(200, deadline.timeIntervalSinceNow * 1000)))
            let rc = poll(&pfd, 1, remMs)
            if rc > 0 {
                var chunk = [UInt8](repeating: 0, count: 4096)
                let n = Darwin.read(fd, &chunk, chunk.count)
                if n > 0 {
                    lineBuffer.append(contentsOf: chunk.prefix(n))
                } else {
                    return nil
                }
            }
        }
        return nil
    }
}
