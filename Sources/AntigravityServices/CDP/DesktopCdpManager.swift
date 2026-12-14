import AntigravityCore
import Darwin
import Foundation

/// Manages local loopback CDP attachment for Antigravity Desktop App:
/// - Allocates ephemeral `127.0.0.1:<port>` pairs (`--remote-debugging-address=127.0.0.1 --remote-debugging-port=<port>`)
/// - Discovers `https://127.0.0.1:<ls_port>` Chat Targets via `no_proxy` `/json/list`
/// - Injects & polls (2s): Composer Quota Capsule (reverse-syncs live quota into Swift), Chinese i18n (2,506 dict + 183 templates),
///   Default Layout & Permission Preset (React Fiber), and 30s login readiness check
/// - Cleanly disposes all targets within 550ms on app exit
public actor DesktopCdpManager {
    private struct AttachedSession {
        let port: UInt16
        let expectedEmail: String?
        var lastQuotaSnapshotAt: Double = 0
        var launchPrefsDone = false
        var pollTask: Task<Void, Never>?
    }

    private let configStore: ConfigStore
    private let quotaScheduler: QuotaRefreshScheduler
    private var sessions: [UInt16: AttachedSession] = [:]
    private var shutdownStarted = false

    public init(configStore: ConfigStore, quotaScheduler: QuotaRefreshScheduler) {
        self.configStore = configStore
        self.quotaScheduler = quotaScheduler
    }

    public func needsCdpAttachment(expectedEmail: String?) -> Bool {
        let cfg = configStore.load()
        return cfg.desktopChineseEnabled
            || cfg.desktopQuotaCapsuleEnabled
            || cfg.desktopLayout != .softwareEngineering
            || cfg.desktopPermission != .requestReview
            || (expectedEmail != nil && !expectedEmail!.isEmpty)
    }

    /// Allocate an ephemeral loopback CDP port and schedule background attachment polling if any enhancement is enabled.
    public func allocateArgsAndAttachIfNeeded(userDataDir: String, expectedEmail: String?) -> [String] {
        guard !shutdownStarted, needsCdpAttachment(expectedEmail: expectedEmail) else { return [] }
        guard let port = Self.allocateEphemeralLoopbackPort() else { return [] }

        var session = AttachedSession(port: port, expectedEmail: expectedEmail)
        session.pollTask = Task { [weak self] in
            await self?.runAttachmentLoop(port: port)
        }
        sessions[port] = session

        // Exact fixed pair order so MacOSProcessController strips it on future restarts
        return ["--remote-debugging-address=127.0.0.1", "--remote-debugging-port=\(port)"]
    }

    /// Cleanly dispose Composer Capsule & Chinese Localization across all attached targets within 550ms on app quit.
    public func stopAllAndDispose() async {
        shutdownStarted = true
        let activePorts = Array(sessions.keys)
        for (_, s) in sessions {
            s.pollTask?.cancel()
        }
        sessions.removeAll()

        guard !activePorts.isEmpty else { return }
        let cleanupJS = "window.__cockpitAntigravityComposer?.dispose?.();window.__cockpitAntigravityLocalization?.setEnabled?.(false);true"

        await withTaskGroup(of: Void.self) { group in
            group.addTask {
                for port in activePorts {
                    let targets = await Self.discoverChatTargets(port: port)
                    for wsURL in targets {
                        _ = try? await Self.evaluateJS(wsURL: wsURL, expression: cleanupJS, awaitPromise: false, timeoutSeconds: 0.45)
                    }
                }
            }
            group.addTask {
                try? await Task.sleep(nanoseconds: 550_000_000)
            }
            _ = await group.next()
            group.cancelAll()
        }
    }

    private func runAttachmentLoop(port: UInt16) async {
        let start = Date()
        let connectionGraceSeconds: TimeInterval = 45.0
        var everConnected = false

        while !Task.isCancelled && !shutdownStarted {
            let targets = await Self.discoverChatTargets(port: port)
            if targets.isEmpty {
                if !everConnected && Date().timeIntervalSince(start) > connectionGraceSeconds {
                    break
                }
                if everConnected {
                    break
                }
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                continue
            }
            everConnected = true
            let cfg = configStore.load()

            for wsURL in targets {
                // 1. Composer Quota Capsule
                if cfg.desktopQuotaCapsuleEnabled {
                    await syncComposerCapsule(wsURL: wsURL, port: port, language: cfg.language)
                } else {
                    _ = try? await Self.evaluateJS(wsURL: wsURL, expression: "window.__cockpitAntigravityComposer?.dispose?.();true", awaitPromise: false, timeoutSeconds: 2.0)
                }

                // 2. Chinese i18n injection (hot toggle)
                await syncChineseLocalization(wsURL: wsURL, enabled: cfg.desktopChineseEnabled)

                // 3. Default Layout & Permission Preset via React Fiber (within first 45s)
                if sessions[port]?.launchPrefsDone == false,
                   Date().timeIntervalSince(start) <= 45.0,
                   (cfg.desktopLayout != .softwareEngineering || cfg.desktopPermission != .requestReview) {
                    if let res = await applyLaunchPreferences(wsURL: wsURL, layout: cfg.desktopLayout, permission: cfg.desktopPermission),
                       ["applied", "restricted", "layout_restricted", "permission_restricted", "unsupported", "failed"].contains(res) {
                        sessions[port]?.launchPrefsDone = true
                    }
                }
            }

            try? await Task.sleep(nanoseconds: 2_000_000_000)
        }
        sessions.removeValue(forKey: port)
    }

    private func syncComposerCapsule(wsURL: URL, port: UInt16, language: String) async {
        let checkJS = "Boolean(window.__cockpitAntigravityComposer)"
        let installed = Self.decodeBool(try? await Self.evaluateJS(wsURL: wsURL, expression: checkJS, awaitPromise: false, timeoutSeconds: 2.0))
        if !installed {
            guard let statusJS = loadCdpResource("antigravity_composer_status", ext: "js"),
                  let dataJS = loadCdpResource("antigravity_composer_data", ext: "js"),
                  let ctxJS = loadCdpResource("composer_context_usage", ext: "js"),
                  let css = loadCdpResource("antigravity_composer_status", ext: "css") else { return }
            let cssJSON = Self.jsonLiteral(css)
            let langJSON = Self.jsonLiteral(language)
            let bootstrap = """
            (() => {
              const dataHelpers = (\(dataJS));
              const contextHelpers = (\(ctxJS));
              const init = (\(statusJS));
              if (typeof init === 'function') {
                init({ enabled: true, language: \(langJSON) }, dataHelpers, \(cssJSON), contextHelpers);
              }
              return Boolean(window.__cockpitAntigravityComposer);
            })()
            """
            _ = try? await Self.evaluateJS(wsURL: wsURL, expression: bootstrap, awaitPromise: false, timeoutSeconds: 3.0)
        }

        // Poll back live quota snapshot
        let since = sessions[port]?.lastQuotaSnapshotAt ?? 0
        let pollJS = "window.__cockpitAntigravityComposer?.quotaSnapshot?.(\(since)) ?? null"
        if let rawData = try? await Self.evaluateJS(wsURL: wsURL, expression: pollJS, awaitPromise: false, timeoutSeconds: 2.0),
           let snap = (try? JSONSerialization.jsonObject(with: rawData)) as? [String: Any],
           let updatedAt = snap["updatedAt"] as? Double, updatedAt > since {
            sessions[port]?.lastQuotaSnapshotAt = updatedAt
            await ingestSnapshotDictionary(snap)
        }
    }

    private func ingestSnapshotDictionary(_ snap: [String: Any]) async {
        let fresh = (snap["quotaResponsesFresh"] as? Bool) ?? false
        guard let statusObj = snap["status"] as? [String: Any],
              let userStatus = statusObj["userStatus"] as? [String: Any],
              let email = (userStatus["email"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !email.isEmpty else {
            return
        }
        guard let summaryObj = snap["summary"] as? [String: Any],
              let summaryData = try? JSONSerialization.data(withJSONObject: summaryObj),
              let parsed = CloudCodeHttpClient.parseQuotaSummaryJSON(data: summaryData) else {
            return
        }
        let userTier = userStatus["userTier"] as? [String: Any]
        let tierId = userTier?["id"] as? String
        let tierName = userTier?["name"] as? String
        let nowSec = Int64(Date().timeIntervalSince1970)
        let quota = QuotaData(
            models: parsed.bucketModels,
            quotaSummaryGroups: parsed.groups,
            subscriptionTier: TierNormalizer.isValidTierString(tierId) ? tierId : tierName,
            tierId: tierId,
            queriedWithAgy: false,
            quotaDataStale: false,
            quotaSummaryStale: false,
            quotaSummaryUpdatedAt: nowSec,
            lastUpdated: nowSec
        )
        await quotaScheduler.ingestComposerLiveSnapshot(email: email, quota: quota, quotaResponsesFresh: fresh)
    }

    private func syncChineseLocalization(wsURL: URL, enabled: Bool) async {
        let checkJS = "Boolean(window.__cockpitAntigravityLocalization)"
        let installed = Self.decodeBool(try? await Self.evaluateJS(wsURL: wsURL, expression: checkJS, awaitPromise: false, timeoutSeconds: 2.0))
        if !installed {
            guard enabled,
                  let locJS = loadCdpResource("antigravity_desktop_localization", ext: "js"),
                  let dictJSON = loadCdpResource("antigravity_desktop_zh_cn", ext: "json"),
                  let tplJSON = loadCdpResource("antigravity_desktop_zh_cn_templates", ext: "json") else {
                return
            }
            let bootstrap = "(\(locJS))(\(dictJSON), \(tplJSON)); window.__cockpitAntigravityLocalization?.setEnabled?.(true); true"
            _ = try? await Self.evaluateJS(wsURL: wsURL, expression: bootstrap, awaitPromise: false, timeoutSeconds: 3.0)
        } else {
            let toggleJS = "window.__cockpitAntigravityLocalization?.setEnabled?.(\(enabled ? "true" : "false")); true"
            _ = try? await Self.evaluateJS(wsURL: wsURL, expression: toggleJS, awaitPromise: false, timeoutSeconds: 2.0)
        }
    }

    private func applyLaunchPreferences(wsURL: URL, layout: DesktopLayoutPreset, permission: DesktopPermissionPreset) async -> String? {
        guard let prefJS = loadCdpResource("antigravity_launch_preferences", ext: "js") else { return nil }
        let expr = "(\(prefJS))({ layout: \(Self.jsonLiteral(layout.rawValue)), permission: \(Self.jsonLiteral(permission.rawValue)) })"
        guard let data = try? await Self.evaluateJS(wsURL: wsURL, expression: expr, awaitPromise: true, timeoutSeconds: 4.0) else { return nil }
        return try? JSONDecoder().decode(String.self, from: data)
    }

    private static func decodeBool(_ data: Data?) -> Bool {
        guard let data else { return false }
        return (try? JSONDecoder().decode(Bool.self, from: data)) ?? false
    }

    private func loadCdpResource(_ name: String, ext: String) -> String? {
        if let url = Bundle.module.url(forResource: name, withExtension: ext, subdirectory: "Resources/cdp"),
           let text = try? String(contentsOf: url, encoding: .utf8) {
            return text
        }
        return nil
    }

    private static func jsonLiteral(_ string: String) -> String {
        if let data = try? JSONSerialization.data(withJSONObject: [string]),
           let arr = String(data: data, encoding: .utf8),
           arr.count >= 2 {
            return String(arr.dropFirst().dropLast())
        }
        return "\"\""
    }

    // MARK: - Loopback CDP Target Discovery & WebSocket Runtime.evaluate
    public static func discoverChatTargets(port: UInt16) async -> [URL] {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.connectionProxyDictionary = [:] // Strict no_proxy for loopback
        cfg.timeoutIntervalForRequest = 2.0
        let session = URLSession(configuration: cfg)
        defer { session.invalidateAndCancel() }

        guard let listURL = URL(string: "http://127.0.0.1:\(port)/json/list"),
              let (data, _) = try? await session.data(from: listURL),
              let targets = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            return []
        }

        var wsURLs: [URL] = []
        for t in targets {
            guard (t["type"] as? String) == "page",
                  let pageStr = t["url"] as? String,
                  let pageURL = URL(string: pageStr),
                  pageURL.scheme?.lowercased() == "https",
                  pageURL.host == "127.0.0.1",
                  pageURL.port != nil,
                  let wsStr = t["webSocketDebuggerUrl"] as? String,
                  let wsURL = URL(string: wsStr),
                  isSafeCdpWebSocketURL(wsURL, expectedPort: port) else {
                continue
            }
            wsURLs.append(wsURL)
        }
        return wsURLs
    }

    public static func isSafeCdpWebSocketURL(_ url: URL, expectedPort: UInt16) -> Bool {
        guard url.scheme?.lowercased() == "ws",
              let port = url.port, UInt16(port) == expectedPort,
              let host = url.host?.lowercased() else {
            return false
        }
        return host == "127.0.0.1" || host == "localhost" || host == "::1"
    }

    private static func evaluateJS(wsURL: URL, expression: String, awaitPromise: Bool, timeoutSeconds: TimeInterval) async throws -> Data? {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.connectionProxyDictionary = [:]
        let session = URLSession(configuration: cfg)
        defer { session.invalidateAndCancel() }

        let task = session.webSocketTask(with: wsURL)
        task.resume()
        defer { task.cancel(with: .normalClosure, reason: nil) }

        let reqObj: [String: Any] = [
            "id": 3,
            "method": "Runtime.evaluate",
            "params": [
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": awaitPromise
            ]
        ]
        let reqStr = String(decoding: try JSONSerialization.data(withJSONObject: reqObj), as: UTF8.self)
        try await task.send(.string(reqStr))

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            let msg = try await task.receive()
            let text: String
            switch msg {
            case .string(let s): text = s
            case .data(let d): text = String(decoding: d, as: UTF8.self)
            @unknown default: continue
            }
            guard let obj = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any],
                  (obj["id"] as? Int) == 3 else { continue }
            if let res = obj["result"] as? [String: Any],
               let inner = res["result"] as? [String: Any],
               let val = inner["value"],
               !(val is NSNull) {
                return try? JSONSerialization.data(withJSONObject: val, options: [.fragmentsAllowed])
            }
            return nil
        }
        return nil
    }

    private static func allocateEphemeralLoopbackPort() -> UInt16? {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        defer { Darwin.close(fd) }
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = 0
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let ok = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard ok == 0 else { return nil }
        var actual = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.getsockname(fd, $0, &len) }
        }
        return UInt16(bigEndian: actual.sin_port)
    }
}
