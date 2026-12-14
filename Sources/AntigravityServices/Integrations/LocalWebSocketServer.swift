import AntigravityCore
import Foundation
import Network

public struct ServerStatusFile: Codable, Sendable, Equatable {
    public var wsPort: Int
    public var version: String
    public var pid: Int32
    public var startedAt: Int64
    public var authToken: String
    public var automationVersion: Int
    public var automationSwitchTargets: [String]
    public var automationQueryTargets: [String]
    public var automationFeatures: [String]

    enum CodingKeys: String, CodingKey {
        case wsPort = "ws_port"
        case version, pid
        case startedAt = "started_at"
        case authToken = "auth_token"
        case automationVersion = "automation_version"
        case automationSwitchTargets = "automation_switch_targets"
        case automationQueryTargets = "automation_query_targets"
        case automationFeatures = "automation_features"
    }
}

/// Local loopback WebSocket server (`19528..19627`) writing `server.json` (`0o600` + 32B random `auth_token`),
/// handling IDE extension sync (`event.*`, `event.plugin_switch_account`) and `request.automation` v1 for CLI/MCP.
public actor LocalWebSocketServer {
    public static let defaultPort = 19528
    public static let portRange = 100

    private let paths: DataPaths
    private let configStore: ConfigStore
    private let accountStore: AccountStore
    private let switchCoordinator: AccountSwitchCoordinator
    private let quotaScheduler: QuotaRefreshScheduler
    private let t3CodeIntegrator: T3CodeIntegrator

    private var listener: NWListener?
    private var activePort: Int?
    private var authToken: String = ""
    private var connections: [UUID: NWConnection] = [:]
    private var pendingPluginSwitchContinuations: [String: CheckedContinuation<Bool, Never>] = [:]
    private let queue = DispatchQueue(label: "com.antigravity.view.ws")

    public init(
        paths: DataPaths,
        configStore: ConfigStore,
        accountStore: AccountStore,
        switchCoordinator: AccountSwitchCoordinator,
        quotaScheduler: QuotaRefreshScheduler,
        t3CodeIntegrator: T3CodeIntegrator
    ) {
        self.paths = paths
        self.configStore = configStore
        self.accountStore = accountStore
        self.switchCoordinator = switchCoordinator
        self.quotaScheduler = quotaScheduler
        self.t3CodeIntegrator = t3CodeIntegrator
    }

    public func currentPort() -> Int? { activePort }

    public func start() async throws -> Int {
        stop()
        let cfg = configStore.load()
        guard cfg.wsEnabled else { return 0 }

        var tokenBytes = [UInt8](repeating: 0, count: 32)
        _ = SecRandomCopyBytes(kSecRandomDefault, tokenBytes.count, &tokenBytes)
        self.authToken = Data(tokenBytes).base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")

        let basePort = max(1024, cfg.wsPort)
        for offset in 0..<Self.portRange {
            let port = basePort + offset
            if let started = try await tryStartListener(port: UInt16(port)) {
                self.listener = started
                self.activePort = port
                try writeServerStatus(port: port)
                return port
            }
        }
        throw NSError(domain: "LocalWebSocketServer", code: 1, userInfo: [NSLocalizedDescriptionKey: "端口 \(basePort)..\(basePort + Self.portRange - 1) 均不可用"])
    }

    public func stop() {
        listener?.cancel()
        listener = nil
        activePort = nil
        for (_, conn) in connections { conn.cancel() }
        connections.removeAll()
        for (_, cont) in pendingPluginSwitchContinuations { cont.resume(returning: false) }
        pendingPluginSwitchContinuations.removeAll()
        try? FileManager.default.removeItem(at: paths.serverStatusFile)
    }

    public func broadcast(type: String, payload: [String: Any]) {
        let msg: [String: Any] = ["type": type, "payload": payload]
        guard let data = try? JSONSerialization.data(withJSONObject: msg) else { return }
        for (_, conn) in connections {
            sendText(data, on: conn)
        }
    }

    /// Dispatch `event.plugin_switch_account` (12s timeout) for IDE < 2.6 DualNoRestart seamless switching.
    public func requestSeamlessPluginSwitch(account: Account, triggerType: String, triggerSource: String) async -> Bool {
        guard !connections.isEmpty else { return false }
        let reqId = UUID().uuidString.lowercased()
        broadcast(type: "event.plugin_switch_account", payload: [
            "request_id": reqId,
            "target_email": account.email,
            "switch_mode": "dual_no_restart",
            "trigger_type": triggerType,
            "trigger_source": triggerSource,
            "reason": "antigravity_view"
        ])

        return await withCheckedContinuation { cont in
            pendingPluginSwitchContinuations[reqId] = cont
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: 12_000_000_000)
                await self?.resolvePendingPluginSwitch(requestId: reqId, success: false)
            }
        }
    }

    private func resolvePendingPluginSwitch(requestId: String, success: Bool) {
        if let cont = pendingPluginSwitchContinuations.removeValue(forKey: requestId) {
            cont.resume(returning: success)
        }
    }

    private func tryStartListener(port: UInt16) async throws -> NWListener? {
        let wsOptions = NWProtocolWebSocket.Options()
        wsOptions.autoReplyPing = true
        let tcpOptions = NWProtocolTCP.Options()
        let params = NWParameters(tls: nil, tcp: tcpOptions)
        params.defaultProtocolStack.applicationProtocols.insert(wsOptions, at: 0)
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: .ipv4(.loopback), port: NWEndpoint.Port(rawValue: port)!)

        guard let nwListener = try? NWListener(using: params) else { return nil }

        let ready: Bool = await withCheckedContinuation { cont in
            let resumed = LockedFlag()
            nwListener.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    if resumed.trySet() { cont.resume(returning: true) }
                case .failed, .cancelled:
                    if resumed.trySet() { cont.resume(returning: false) }
                default: break
                }
            }
            nwListener.newConnectionHandler = { [weak self] conn in
                Task { await self?.acceptConnection(conn) }
            }
            nwListener.start(queue: self.queue)
        }

        if ready {
            return nwListener
        }
        nwListener.cancel()
        return nil
    }

    private func acceptConnection(_ conn: NWConnection) {
        // Strict loopback check
        if case let .hostPort(host, _) = conn.endpoint {
            let hStr = "\(host)"
            guard hStr.contains("127.0.0.1") || hStr.contains("::1") || hStr.contains("localhost") else {
                conn.cancel()
                return
            }
        }
        let id = UUID()
        connections[id] = conn
        conn.stateUpdateHandler = { [weak self] state in
            if case .cancelled = state { Task { await self?.removeConnection(id) } }
            else if case .failed = state { Task { await self?.removeConnection(id) } }
        }
        conn.start(queue: queue)

        if let readyData = try? JSONSerialization.data(withJSONObject: ["type": "event.ready", "payload": ["version": "1.0.0"]]) {
            sendText(readyData, on: conn)
        }
        receiveNext(id: id, on: conn)
    }

    private func removeConnection(_ id: UUID) {
        connections.removeValue(forKey: id)
    }

    private func receiveNext(id: UUID, on conn: NWConnection) {
        conn.receiveMessage { [weak self] data, _, _, error in
            guard let self else { return }
            if error != nil {
                Task { await self.removeConnection(id) }
                return
            }
            if let data, !data.isEmpty {
                Task { await self.handleIncomingFrame(data, connectionId: id) }
            }
            Task { await self.receiveNext(id: id, on: conn) }
        }
    }

    private func handleIncomingFrame(_ data: Data, connectionId: UUID) async {
        guard let conn = connections[connectionId],
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = obj["type"] as? String else { return }
        let payload = (obj["payload"] as? [String: Any]) ?? [:]

        switch type {
        case "ping":
            sendJSON(["type": "pong"], on: conn)

        case "response.plugin_switch_account":
            if let reqId = payload["request_id"] as? String {
                let ok = (payload["success"] as? Bool) ?? false
                resolvePendingPluginSwitch(requestId: reqId, success: ok)
            }

        case "request.get_accounts":
            let accounts = (try? accountStore.listAccounts()) ?? []
            let list = accounts.map { acc -> [String: Any] in
                [
                    "id": acc.id,
                    "email": acc.email,
                    "name": acc.name ?? "",
                    "disabled": acc.disabled,
                    "subscription_tier": acc.quota?.subscriptionTier ?? ""
                ]
            }
            sendJSON(["type": "response.accounts", "payload": ["accounts": list]], on: conn)

        case "request.get_current_account":
            let curId = accountStore.currentAccountId()
            let acc = curId.flatMap { try? accountStore.loadAccount(id: $0) }
            let curPayload: [String: Any] = [
                "account_id": curId ?? NSNull(),
                "email": acc?.email ?? NSNull()
            ]
            sendJSON([
                "type": "response.current_account",
                "payload": curPayload
            ], on: conn)

        case "request.get_accounts_with_tokens":
            guard isAuthorized(payload) else {
                sendJSON(["type": "response.error", "payload": ["code": "UNAUTHORIZED", "message": "Invalid auth_token"]], on: conn)
                return
            }
            let accounts = (try? accountStore.listAccounts()) ?? []
            let encoded = accounts.map { $0.sanitizedForExport(includeSensitiveNotes: false) }
            if let d = try? JSONEncoder.compactSorted.encode(encoded),
               let arr = try? JSONSerialization.jsonObject(with: d) {
                sendJSON(["type": "response.accounts_with_tokens", "payload": ["accounts": arr]], on: conn)
            }

        case "request.switch_account":
            guard let accId = payload["account_id"] as? String, !accId.isEmpty else {
                sendJSON(["type": "response.error", "payload": ["code": SwitchErrorCode.targetInvalid.rawValue, "message": "Missing account_id"]], on: conn)
                return
            }
            let targetRaw = (payload["runtime_target"] as? String) ?? "antigravity"
            guard let client = AntigravityLaunchClient(rawValue: targetRaw) else {
                sendJSON(["type": "response.error", "payload": ["code": SwitchErrorCode.targetInvalid.rawValue, "message": "Invalid runtime_target"]], on: conn)
                return
            }
            let launch = (payload["launch_on_switch"] as? Bool) ?? configStore.load().launchOnSwitch
            do {
                let res = try await switchCoordinator.switchAccount(SwitchRequest(accountId: accId, client: client, launchAfterSwitch: launch, triggerType: "manual", triggerSource: "ws"))
                sendJSON(["type": "response.success", "payload": ["account_id": res.account.id, "email": res.account.email]], on: conn)
                broadcast(type: "event.account_switched", payload: ["account_id": res.account.id, "email": res.account.email])
            } catch {
                sendJSON(["type": "response.error", "payload": ["code": error.localizedDescription, "message": error.localizedDescription]], on: conn)
            }

        case "request.set_language":
            if let lang = payload["language"] as? String, !lang.isEmpty {
                _ = try? configStore.update { $0.language = lang }
                broadcast(type: "event.language_changed", payload: ["language": lang, "source": "ws"])
                sendJSON(["type": "response.success", "payload": ["language": lang]], on: conn)
            }

        case "request.automation":
            await handleAutomationRequest(payload: payload, on: conn)

        default:
            sendJSON(["type": "response.error", "payload": ["code": "UNSUPPORTED_TYPE", "message": "Unknown message type: \(type)"]], on: conn)
        }
    }

    private func handleAutomationRequest(payload: [String: Any], on conn: NWConnection) async {
        let reqId = (payload["requestId"] as? String) ?? UUID().uuidString.lowercased()
        let token = (payload["authToken"] as? String) ?? ""
        guard token == authToken, !authToken.isEmpty else {
            sendAutomationError(reqId: reqId, code: "UNAUTHORIZED", message: "Invalid automation authToken", on: conn)
            return
        }
        guard let cmd = payload["command"] as? [String: Any],
              let op = cmd["operation"] as? String else {
            sendAutomationError(reqId: reqId, code: "INVALID_REQUEST", message: "Missing command.operation", on: conn)
            return
        }

        switch op {
        case "health":
            sendAutomationOK(reqId: reqId, data: [
                "connected": true,
                "protocolVersion": 1,
                "targets": [
                    ["id": "antigravity", "launch": "native"],
                    ["id": "antigravity_ide", "launch": "native"],
                    ["id": "cli", "launch": "terminal"]
                ]
            ], on: conn)

        case "platforms":
            sendAutomationOK(reqId: reqId, data: ["platforms": ["antigravity", "antigravity_ide", "cli"]], on: conn)

        case "list":
            let accounts = (try? accountStore.listAccounts()) ?? []
            let curId = accountStore.currentAccountId()
            let list = accounts.map { acc -> [String: Any] in
                let tier = TierNormalizer.normalize(acc.quota?.subscriptionTier)
                return [
                    "id": acc.id,
                    "email": acc.email,
                    "name": acc.name ?? "",
                    "isCurrent": acc.id == curId,
                    "disabled": acc.disabled,
                    "pendingOAuth": acc.pendingOAuth,
                    "tier": tier.label,
                    "lastUsed": acc.lastUsed
                ]
            }
            sendAutomationOK(reqId: reqId, data: ["accounts": list], on: conn)

        case "quota":
            guard let accId = cmd["accountId"] as? String else {
                sendAutomationError(reqId: reqId, code: "MISSING_ACCOUNT_ID", message: "accountId is required", on: conn)
                return
            }
            let doRefresh = (cmd["refresh"] as? Bool) ?? false
            do {
                let acc = doRefresh
                    ? try await quotaScheduler.refreshSingleAccount(id: accId, skipCache: true)
                    : try accountStore.loadAccount(id: accId)
                let projected = acc.quota.map(QuotaProjection.effectiveNow)
                let models = (projected?.models ?? []).map { ["name": $0.name, "percentage": $0.percentage, "resetTime": $0.resetTime] as [String: Any] }
                sendAutomationOK(reqId: reqId, data: [
                    "accountId": acc.id,
                    "email": acc.email,
                    "tier": TierNormalizer.normalize(projected?.subscriptionTier).label,
                    "isForbidden": projected?.isForbidden ?? false,
                    "credits": projected?.totalAvailableCredits ?? 0,
                    "models": models
                ], on: conn)
            } catch {
                sendAutomationError(reqId: reqId, code: "QUOTA_ERROR", message: error.localizedDescription, on: conn)
            }

        case "switch", "switch_and_start":
            guard let accId = cmd["accountId"] as? String else {
                sendAutomationError(reqId: reqId, code: "MISSING_ACCOUNT_ID", message: "accountId is required", on: conn)
                return
            }
            let platformStr = (cmd["platform"] as? String) ?? "antigravity"
            let client = AntigravityLaunchClient(rawValue: platformStr) ?? .antigravity
            let launch = (op == "switch_and_start")
            do {
                let res = try await switchCoordinator.switchAccount(SwitchRequest(accountId: accId, client: client, launchAfterSwitch: launch, triggerType: "manual", triggerSource: "cli"))
                let effect = launch ? (client == .cli ? "cli_launch_dispatched" : "client_started") : "client_credentials_applied"
                sendAutomationOK(reqId: reqId, data: [
                    "platform": client.rawValue,
                    "accountId": res.account.id,
                    "email": res.account.email,
                    "effect": effect,
                    "warnings": res.warnings
                ], on: conn)
            } catch {
                sendAutomationError(reqId: reqId, code: "SWITCH_FAILED", message: error.localizedDescription, on: conn)
            }

        case "t3_code_instances":
            let instances = await t3CodeIntegrator.listInstances()
            sendAutomationOK(reqId: reqId, data: ["instances": instances.map { ["id": $0.id, "name": $0.name, "running": $0.running] }], on: conn)

        case "t3_code_providers":
            let providers = await t3CodeIntegrator.listProviders()
            sendAutomationOK(reqId: reqId, data: ["providers": providers.map { ["instanceId": $0.instanceId, "driver": $0.driver, "boundAccountId": $0.boundAccountId ?? ""] }], on: conn)

        case "t3_code_switch_provider":
            guard let accId = cmd["accountId"] as? String else {
                sendAutomationError(reqId: reqId, code: "MISSING_ACCOUNT_ID", message: "accountId is required", on: conn)
                return
            }
            let providerId = (cmd["providerInstanceId"] as? String) ?? "antigravity-default"
            do {
                let applied = try await t3CodeIntegrator.bindAccount(accountId: accId, providerInstanceId: providerId)
                sendAutomationOK(reqId: reqId, data: [
                    "t3InstanceId": "default",
                    "driver": "antigravity",
                    "providerInstanceId": providerId,
                    "accountId": accId,
                    "effect": applied.liveUpdated ? "provider_account_applied_live" : "provider_binding_saved",
                    "appliedLive": applied.liveUpdated,
                    "restartRequired": !applied.liveUpdated,
                    "running": applied.running
                ], on: conn)
            } catch {
                sendAutomationError(reqId: reqId, code: "T3_SWITCH_FAILED", message: error.localizedDescription, on: conn)
            }

        default:
            sendAutomationError(reqId: reqId, code: "UNSUPPORTED_OPERATION", message: "Unsupported operation: \(op)", on: conn)
        }
    }

    private func isAuthorized(_ payload: [String: Any]) -> Bool {
        guard let token = payload["auth_token"] as? String ?? payload["authToken"] as? String else { return false }
        return !authToken.isEmpty && token == authToken
    }

    private func sendAutomationOK(reqId: String, data: [String: Any], on conn: NWConnection) {
        sendJSON([
            "type": "response.automation",
            "payload": ["version": 1, "requestId": reqId, "status": "ok", "data": data]
        ], on: conn)
    }

    private func sendAutomationError(reqId: String, code: String, message: String, on conn: NWConnection) {
        sendJSON([
            "type": "response.automation",
            "payload": ["version": 1, "requestId": reqId, "status": "error", "code": code, "message": message]
        ], on: conn)
    }

    private func sendJSON(_ obj: [String: Any], on conn: NWConnection) {
        if let data = try? JSONSerialization.data(withJSONObject: obj) {
            sendText(data, on: conn)
        }
    }

    private func sendText(_ data: Data, on conn: NWConnection) {
        let meta = NWProtocolWebSocket.Metadata(opcode: .text)
        let ctx = NWConnection.ContentContext(identifier: "ws-text", metadata: [meta])
        conn.send(content: data, contentContext: ctx, isComplete: true, completion: .contentProcessed { _ in })
    }

    private func writeServerStatus(port: Int) throws {
        let status = ServerStatusFile(
            wsPort: port,
            version: "1.0.0",
            pid: getpid(),
            startedAt: Int64(Date().timeIntervalSince1970),
            authToken: authToken,
            automationVersion: 1,
            automationSwitchTargets: ["antigravity", "antigravity_ide", "cli"],
            automationQueryTargets: ["antigravity", "antigravity_ide", "cli"],
            automationFeatures: ["client_actions_v1"]
        )
        let data = try JSONEncoder.prettySorted.encode(status)
        try AtomicFileIO.writeAtomic(data, to: paths.serverStatusFile, permissions: 0o600)
    }
}

private final class LockedFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var flag = false
    func trySet() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if flag { return false }
        flag = true
        return true
    }
}
