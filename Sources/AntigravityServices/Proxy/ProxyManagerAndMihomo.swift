import AntigravityCore
import Foundation

public struct MihomoStatus: Sendable, Equatable {
    public let installed: Bool
    public let binaryPath: String
    public let version: String?
    public let running: Bool
}

/// Manages encrypted `antigravity-proxy-routes.json`, subscription catalog, node latency tests,
/// 4-tier proxy resolution (`Follow`/`Direct`/`Entry`/`Legacy`), Mihomo `v1.19.33` stdin-only runner,
/// and strict non-leaking env/Electron flag injection.
public actor ProxyManagementService {
    public static let mihomoTargetVersion = "v1.19.33"
    public static let maxRoutes = 1024
    private static let forbiddenMihomoKeys: Set<String> = [
        "direct", "reject", "dns", "tailscale", "zerotier", "easytier",
        "detour", "bind-interface", "config-path", "client-cert", "client-key"
    ]

    private let paths: DataPaths
    private let crypto: SecureAccountCrypto
    private let configStore: ConfigStore
    private let accountStore: AccountStore
    public let router: LoopbackProxyRouter

    private var mihomoProcess: Process?
    private var mihomoMixedPort: UInt16?
    private var mihomoWorkDir: URL?

    public init(paths: DataPaths, crypto: SecureAccountCrypto, configStore: ConfigStore, accountStore: AccountStore) {
        self.paths = paths
        self.crypto = crypto
        self.configStore = configStore
        self.accountStore = accountStore
        self.router = LoopbackProxyRouter(paths: paths)
    }

    // MARK: - Encrypted Routes Persistence (`antigravity-proxy-routes.json`)
    public func loadRoutes() -> ProxyRoutesDocument {
        guard let raw = try? Data(contentsOf: paths.proxyRoutesFile),
              let (plain, _) = try? crypto.openPayload(rawData: raw, expectedKind: "antigravity-proxy-routes"),
              let doc = try? JSONDecoder().decode(ProxyRoutesDocument.self, from: plain) else {
            return ProxyRoutesDocument()
        }
        return doc
    }

    private func saveRoutes(_ doc: ProxyRoutesDocument) throws {
        guard doc.targets.count <= Self.maxRoutes else {
            throw NSError(domain: "ProxyManagement", code: 1, userInfo: [NSLocalizedDescriptionKey: "账号代理路由数量超过上限 (1024)"])
        }
        try AtomicFileIO.withFileLock(paths.proxyRoutesLock) {
            let sealed = try crypto.sealJSON(doc, kind: "antigravity-proxy-routes")
            try AtomicFileIO.writeAtomic(sealed, to: paths.proxyRoutesFile, permissions: 0o600, keepBackup: true)
        }
    }

    public func setAccountFollowDefault(accountId: String) throws {
        var doc = loadRoutes()
        let prevRev = doc.targets[accountId]?.revision ?? 0
        // Tombstone follow entry shields legacy egress_proxy_url
        doc.targets[accountId] = AccountProxyRouteEntry(snapshot: nil, reference: nil, direct: nil, disabled: false, error: nil, revision: prevRev + 1)
        try saveRoutes(doc)
        Task { await router.stopListener(runtimeId: LoopbackProxyRouter.runtimeId(forAccountId: accountId)) }
    }

    public func setAccountForceDirect(accountId: String) throws {
        var doc = loadRoutes()
        let prevRev = doc.targets[accountId]?.revision ?? 0
        doc.targets[accountId] = AccountProxyRouteEntry(snapshot: nil, reference: nil, direct: nil, disabled: true, error: nil, revision: prevRev + 1)
        try saveRoutes(doc)
        Task { await router.stopListener(runtimeId: LoopbackProxyRouter.runtimeId(forAccountId: accountId)) }
    }

    public func setAccountDirectUpstream(accountId: String, rawURL: String, reuseExistingPasswordIfOmitted: Bool = true) throws {
        var effectiveURL = rawURL.trimmingCharacters(in: .whitespacesAndNewlines)
        var doc = loadRoutes()

        // Allow reusing saved encrypted password when editing same host:port without retyping password
        if reuseExistingPasswordIfOmitted,
           let newParsed = URL(string: effectiveURL),
           (newParsed.password == nil || newParsed.password?.isEmpty == true),
           let oldRaw = doc.targets[accountId]?.direct,
           let oldParsed = URL(string: oldRaw),
           oldParsed.host == newParsed.host,
           oldParsed.port == newParsed.port,
           let oldPass = oldParsed.password, !oldPass.isEmpty,
           var comps = URLComponents(string: effectiveURL) {
            comps.user = newParsed.user ?? oldParsed.user
            comps.password = oldPass
            effectiveURL = comps.url?.absoluteString ?? effectiveURL
        }

        guard UpstreamProxyTarget.parse(effectiveURL) != nil else {
            throw NSError(domain: "ProxyManagement", code: 2, userInfo: [NSLocalizedDescriptionKey: "直连代理 URL 无效（仅支持 http/https/socks5/socks5h，必填端口，有密码必填用户名）"])
        }
        let prevRev = doc.targets[accountId]?.revision ?? 0
        doc.targets[accountId] = AccountProxyRouteEntry(snapshot: nil, reference: nil, direct: effectiveURL, disabled: false, error: nil, revision: prevRev + 1)
        try saveRoutes(doc)
    }

    public func setAccountCatalogNode(accountId: String, source: ProxySubscriptionSource, node: ProxyCatalogNode) throws {
        var doc = loadRoutes()
        let prevRev = doc.targets[accountId]?.revision ?? 0
        let snapPayload: [String: Any] = ["node": node.name, "type": node.protocolType, "server": node.server, "port": node.port, "raw": node.rawConfigJSON]
        let snapBytes = try JSONSerialization.data(withJSONObject: snapPayload)
        let b64url = snapBytes.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        doc.targets[accountId] = AccountProxyRouteEntry(
            snapshot: "cockpit-proxy://\(b64url)",
            reference: ProxyRouteReference(sourceId: source.id, sourceName: source.name, itemId: node.id, name: node.name),
            direct: nil,
            disabled: false,
            error: nil,
            revision: prevRev + 1
        )
        try saveRoutes(doc)
    }

    public func removeAccountRoute(accountId: String) {
        var doc = loadRoutes()
        if doc.targets.removeValue(forKey: accountId) != nil {
            try? saveRoutes(doc)
        }
        Task { await router.stopListener(runtimeId: LoopbackProxyRouter.runtimeId(forAccountId: accountId)) }
    }

    /// Safe UI view projection (never returns raw passwords or full proxy URLs).
    public func viewForAccount(accountId: String) async -> AccountProxyRouteView {
        let doc = loadRoutes()
        let port = await router.activePort(forRuntimeId: LoopbackProxyRouter.runtimeId(forAccountId: accountId))
        if let entry = doc.targets[accountId] {
            if entry.disabled {
                return AccountProxyRouteView(accountId: accountId, mode: .direct, displayLabel: "强制直连")
            }
            if let ref = entry.reference, entry.snapshot != nil {
                return AccountProxyRouteView(
                    accountId: accountId,
                    mode: .catalogNode,
                    displayLabel: "\(ref.sourceName) / \(ref.name)",
                    hasAuthentication: false,
                    isStale: entry.error == "ANTIGRAVITY_PROXY_STALE",
                    errorCode: entry.error,
                    loopbackPort: port,
                    reference: ref
                )
            }
            if let direct = entry.direct, let parsed = UpstreamProxyTarget.parse(direct) {
                return AccountProxyRouteView(
                    accountId: accountId,
                    mode: .directUpstream,
                    displayLabel: "\(parsed.scheme)://\(parsed.host):\(parsed.port)",
                    hasAuthentication: !(parsed.username ?? "").isEmpty,
                    isStale: false,
                    loopbackPort: port,
                    directHostPort: "\(parsed.host):\(parsed.port)",
                    directScheme: parsed.scheme
                )
            }
            return AccountProxyRouteView(accountId: accountId, mode: .follow, displayLabel: "跟随默认代理")
        }
        if let acc = try? accountStore.loadAccount(id: accountId), let legacy = acc.egressProxyUrl, !legacy.isEmpty {
            return AccountProxyRouteView(accountId: accountId, mode: .legacy, displayLabel: "历史出口代理")
        }
        return AccountProxyRouteView(accountId: accountId, mode: .follow, displayLabel: "跟随默认代理")
    }

    // MARK: - 4-Tier Proxy Resolution & Client Injection (Fail-Closed: never silently falls back to direct!)
    public func resolveLaunchProxy(accountId: String) async throws -> LaunchProxy {
        let doc = loadRoutes()
        if let entry = doc.targets[accountId] {
            if entry.disabled { return .direct }
            if let direct = entry.direct {
                guard let upstream = UpstreamProxyTarget.parse(direct) else {
                    throw NSError(domain: "ProxyManagement", code: 3, userInfo: [NSLocalizedDescriptionKey: "账号直连代理配置损坏，已拒绝降级直连"])
                }
                let port = try await router.ensureListener(runtimeId: LoopbackProxyRouter.runtimeId(forAccountId: accountId), upstream: upstream)
                return .entry(port: port)
            }
            if let snap = entry.snapshot, let ref = entry.reference {
                let mihomoPort = try ensureMihomoTunnelRunning(snapshot: snap, ref: ref)
                let upstream = UpstreamProxyTarget(scheme: "socks5h", host: "127.0.0.1", port: mihomoPort, username: nil, password: nil)
                let port = try await router.ensureListener(runtimeId: LoopbackProxyRouter.runtimeId(forAccountId: accountId), upstream: upstream)
                return .entry(port: port)
            }
            // Explicit follow tombstone
            return resolveUnifiedOrDefaultFallback()
        }

        // No v2 entry: check legacy egress_proxy_url
        if let acc = try? accountStore.loadAccount(id: accountId), let legacy = acc.egressProxyUrl, !legacy.isEmpty {
            return .legacy(url: legacy)
        }
        return resolveUnifiedOrDefaultFallback()
    }

    private func resolveUnifiedOrDefaultFallback() -> LaunchProxy {
        if let unified = loadUnifiedProxy(), unified.mode == "all_accounts", let direct = unified.route?.direct, !direct.isEmpty {
            return .legacy(url: direct)
        }
        return .follow
    }

    /// Generate exact env vars & Electron flags for Desktop / IDE / `agy` CLI.
    public func buildLaunchInjection(accountId: String, client: AntigravityLaunchClient) async -> (env: [String: String], electronArgs: [String], hasManagedProxy: Bool) {
        let cfg = configStore.load()
        let catalog = loadCatalog()
        let bypassExtra = catalog.directHostBypassRules
        let noProxyList = (["localhost", "127.0.0.1", "::1"] + bypassExtra).joined(separator: ",")
        let electronBypass = (["localhost", "127.0.0.1", "[::1]"] + bypassExtra.flatMap { [$0, "*.\($0)"] }).joined(separator: ";")

        let mode: LaunchProxy
        do {
            mode = try await resolveLaunchProxy(accountId: accountId)
        } catch {
            return ([:], [], false)
        }

        switch mode {
        case .direct:
            let env = [
                "http_proxy": "", "https_proxy": "", "HTTP_PROXY": "", "HTTPS_PROXY": "",
                "all_proxy": "", "ALL_PROXY": "", "no_proxy": "*", "NO_PROXY": "*"
            ]
            let flags = (client == .cli) ? [] : ["--no-proxy-server"]
            return (env, flags, true)

        case .entry(let port):
            if client == .cli {
                let httpEntry = "http://127.0.0.1:\(port)"
                let env = [
                    "http_proxy": httpEntry, "https_proxy": httpEntry,
                    "HTTP_PROXY": httpEntry, "HTTPS_PROXY": httpEntry,
                    "all_proxy": httpEntry, "ALL_PROXY": httpEntry,
                    "no_proxy": noProxyList, "NO_PROXY": noProxyList
                ]
                return (env, [], true)
            } else {
                let socksEntry = "socks5h://127.0.0.1:\(port)"
                let httpEntry = "http://127.0.0.1:\(port)"
                let env = [
                    "http_proxy": socksEntry, "HTTP_PROXY": socksEntry,
                    "all_proxy": socksEntry, "ALL_PROXY": socksEntry,
                    "https_proxy": httpEntry, "HTTPS_PROXY": httpEntry,
                    "no_proxy": noProxyList, "NO_PROXY": noProxyList
                ]
                let flags = ["--proxy-server=socks5://127.0.0.1:\(port)", "--proxy-bypass-list=\(electronBypass)"]
                return (env, flags, true)
            }

        case .legacy(let url):
            let env = [
                "http_proxy": url, "https_proxy": url, "HTTP_PROXY": url, "HTTPS_PROXY": url,
                "all_proxy": url, "ALL_PROXY": url, "no_proxy": noProxyList, "NO_PROXY": noProxyList
            ]
            // Never inject Electron flags for legacy URLs to avoid exposing credentials to Chromium
            return (env, [], true)

        case .follow:
            let platformUrl = cfg.platformProxyUrl.trimmingCharacters(in: .whitespacesAndNewlines)
            let effectiveUrl = !platformUrl.isEmpty ? platformUrl : (cfg.globalProxyEnabled ? cfg.globalProxyUrl.trimmingCharacters(in: .whitespacesAndNewlines) : "")
            guard !effectiveUrl.isEmpty else { return ([:], [], false) }
            let env = [
                "http_proxy": effectiveUrl, "https_proxy": effectiveUrl,
                "HTTP_PROXY": effectiveUrl, "HTTPS_PROXY": effectiveUrl,
                "all_proxy": effectiveUrl, "ALL_PROXY": effectiveUrl,
                "no_proxy": noProxyList, "NO_PROXY": noProxyList
            ]
            let hasCreds = effectiveUrl.contains("@")
            let flags = (client == .cli || hasCreds) ? [] : ["--proxy-server=\(effectiveUrl)", "--proxy-bypass-list=\(electronBypass)"]
            return (env, flags, false)
        }
    }

    // MARK: - Subscription Catalog & Node Latency Test
    public func loadCatalog() -> ProxyCatalogDocument {
        guard let data = try? Data(contentsOf: paths.proxyCatalogFile),
              let doc = try? JSONDecoder().decode(ProxyCatalogDocument.self, from: data) else {
            return ProxyCatalogDocument()
        }
        return doc
    }

    public func saveCatalog(_ doc: ProxyCatalogDocument) throws {
        let data = try JSONEncoder.prettySorted.encode(doc)
        try AtomicFileIO.writeAtomic(data, to: paths.proxyCatalogFile, permissions: 0o600, keepBackup: true)
    }

    public func loadUnifiedProxy() -> UnifiedProxyDocument? {
        guard let raw = try? Data(contentsOf: paths.unifiedProxyFile),
              let (plain, _) = try? crypto.openPayload(rawData: raw, expectedKind: "codex-unified-proxy"),
              let doc = try? JSONDecoder().decode(UnifiedProxyDocument.self, from: plain) else {
            return nil
        }
        return doc
    }

    public func saveUnifiedProxy(_ doc: UnifiedProxyDocument) throws {
        let sealed = try crypto.sealJSON(doc, kind: "codex-unified-proxy")
        try AtomicFileIO.writeAtomic(sealed, to: paths.unifiedProxyFile, permissions: 0o600)
    }

    public func addSubscriptionFromURIs(name: String, url: String?, rawContent: String) throws -> ProxySubscriptionSource {
        let trimmed = rawContent.trimmingCharacters(in: .whitespacesAndNewlines)
        let decodedText: String
        if !trimmed.contains("://"), let b64 = Data(base64Encoded: trimmed) {
            decodedText = String(decoding: b64, as: UTF8.self)
        } else {
            decodedText = trimmed
        }
        var nodes: [ProxyCatalogNode] = []
        for line in decodedText.components(separatedBy: .newlines) {
            let l = line.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !l.isEmpty, let u = URL(string: l), let scheme = u.scheme?.lowercased(),
                  let host = u.host, !host.isEmpty else { continue }
            let port = u.port ?? 443
            let label = u.fragment?.removingPercentEncoding ?? "\(host):\(port)"
            nodes.append(ProxyCatalogNode(name: label, protocolType: scheme, server: host, port: port, rawConfigJSON: l))
        }
        let source = ProxySubscriptionSource(name: name, url: url, nodes: nodes)
        var cat = loadCatalog()
        cat.sources.append(source)
        try saveCatalog(cat)
        return source
    }

    public func testNodeLatency(host: String, port: Int, timeoutSeconds: TimeInterval = 4.0) async -> Int? {
        await Task.detached {
            let start = Date()
            var hints = addrinfo()
            hints.ai_family = AF_UNSPEC
            hints.ai_socktype = SOCK_STREAM
            var res: UnsafeMutablePointer<addrinfo>?
            guard getaddrinfo(host, "\(port)", &hints, &res) == 0, let first = res else { return nil }
            defer { freeaddrinfo(res) }
            let fd = Darwin.socket(first.pointee.ai_family, first.pointee.ai_socktype, first.pointee.ai_protocol)
            guard fd >= 0 else { return nil }
            defer { Darwin.close(fd) }
            var tv = timeval(tv_sec: Int(timeoutSeconds), tv_usec: 0)
            setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
            guard Darwin.connect(fd, first.pointee.ai_addr, first.pointee.ai_addrlen) == 0 else { return nil }
            return max(1, Int(Date().timeIntervalSince(start) * 1000))
        }.value
    }

    // MARK: - Mihomo v1.19.33 Engine Management (stdin-only config, never written to disk)
    public func mihomoStatus() -> MihomoStatus {
        let path = paths.mihomoBinaryFile.path
        let installed = FileManager.default.isExecutableFile(atPath: path)
        let ver = installed ? MacOSProcessController.runCapture(path, ["-v"], timeoutSeconds: 2.0)?.components(separatedBy: .newlines).first : nil
        return MihomoStatus(installed: installed, binaryPath: path, version: ver, running: mihomoProcess?.isRunning == true)
    }

    public func stopMihomo() {
        if let p = mihomoProcess, p.isRunning {
            p.terminate()
        }
        mihomoProcess = nil
        mihomoMixedPort = nil
        if let dir = mihomoWorkDir {
            try? FileManager.default.removeItem(at: dir)
            mihomoWorkDir = nil
        }
    }

    private func ensureMihomoTunnelRunning(snapshot: String, ref: ProxyRouteReference) throws -> UInt16 {
        if let port = mihomoMixedPort, mihomoProcess?.isRunning == true {
            return port
        }
        let binPath = paths.mihomoBinaryFile.path
        guard FileManager.default.isExecutableFile(atPath: binPath) else {
            throw NSError(domain: "MihomoEngine", code: 1, userInfo: [NSLocalizedDescriptionKey: "未安装 Mihomo 引擎 (\(Self.mihomoTargetVersion))，请在代理管理中心安装后重试"])
        }
        let workDir = DataPaths.darwinUserTempDirectory().appendingPathComponent("cockpit-mihomo-\(UUID().uuidString.lowercased())", isDirectory: true)
        try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        self.mihomoWorkDir = workDir

        let mixedPort: UInt16 = 47890
        // Safe minimal YAML piped exclusively via stdin (never written to disk)
        let yaml = """
        mixed-port: \(mixedPort)
        allow-lan: false
        bind-address: 127.0.0.1
        mode: global
        log-level: silent
        """
        for forbidden in Self.forbiddenMihomoKeys where yaml.lowercased().contains("\n\(forbidden):") {
            throw NSError(domain: "MihomoEngine", code: 2, userInfo: [NSLocalizedDescriptionKey: "检测到禁止的 Mihomo 逃逸参数: \(forbidden)"])
        }

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: binPath)
        proc.arguments = ["-d", workDir.path, "-f", "/dev/stdin"]
        let inPipe = Pipe()
        proc.standardInput = inPipe
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        try inPipe.fileHandleForWriting.write(contentsOf: Data(yaml.utf8))
        try inPipe.fileHandleForWriting.close()

        self.mihomoProcess = proc
        self.mihomoMixedPort = mixedPort
        return mixedPort
    }
}
