import AntigravityCore
import Darwin
import Foundation

/// HTTP Web Report Server (`18081..18180`, mandatory `token` auth, `Cache-Control: no-store`,
/// `format=md|yaml` & `render=1` HTML, 10-minute on-demand quota refresh).
public actor WebReportHttpServer {
    public static let defaultPort = 18081
    public static let portRange = 100
    private static let staleRefreshSeconds: TimeInterval = 600

    private let configStore: ConfigStore
    private let accountStore: AccountStore
    private let quotaScheduler: QuotaRefreshScheduler

    private var listenFd: Int32 = -1
    private var activePort: Int?
    private var acceptTask: Task<Void, Never>?
    private var lastCollectedAt: Date = .distantPast
    private var refreshInFlight = false

    public init(configStore: ConfigStore, accountStore: AccountStore, quotaScheduler: QuotaRefreshScheduler) {
        self.configStore = configStore
        self.accountStore = accountStore
        self.quotaScheduler = quotaScheduler
    }

    public func currentPort() -> Int? { activePort }

    public func start() throws -> Int {
        stop()
        let cfg = configStore.load()
        guard cfg.reportEnabled, !cfg.reportToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return 0
        }
        let basePort = max(1024, cfg.reportPort)
        for offset in 0..<Self.portRange {
            let port = UInt16(basePort + offset)
            if let fd = Self.bindIPv4(port: port) {
                self.listenFd = fd
                self.activePort = Int(port)
                self.acceptTask = Task.detached { [weak self] in
                    await Self.acceptLoop(server: self, listenFd: fd)
                }
                return Int(port)
            }
        }
        throw NSError(domain: "WebReportHttpServer", code: 1, userInfo: [NSLocalizedDescriptionKey: "Web Report 端口 \(basePort)..\(basePort + Self.portRange - 1) 不可用"])
    }

    public func stop() {
        acceptTask?.cancel()
        acceptTask = nil
        if listenFd >= 0 {
            Darwin.shutdown(listenFd, SHUT_RDWR)
            Darwin.close(listenFd)
            listenFd = -1
        }
        activePort = nil
    }

    private nonisolated static func acceptLoop(server: WebReportHttpServer?, listenFd: Int32) async {
        while !Task.isCancelled {
            var pfd = pollfd(fd: listenFd, events: Int16(POLLIN), revents: 0)
            let rc = poll(&pfd, 1, 200)
            if rc == 0 { continue }
            if rc < 0 {
                if errno == EINTR { continue }
                break
            }
            var addr = sockaddr_storage()
            var len = socklen_t(MemoryLayout<sockaddr_storage>.size)
            let clientFd = withUnsafeMutablePointer(to: &addr) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.accept(listenFd, $0, &len) }
            }
            if clientFd < 0 { continue }
            guard let server else { Darwin.close(clientFd); break }
            Task.detached {
                await server.handleClient(fd: clientFd)
            }
        }
    }

    private func handleClient(fd: Int32) async {
        defer { Darwin.close(fd) }
        var tv = timeval(tv_sec: 5, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var buf = [UInt8](repeating: 0, count: 16 * 1024)
        let n = Darwin.recv(fd, &buf, buf.count, 0)
        guard n > 0 else { return }
        let reqText = String(decoding: buf.prefix(n), as: UTF8.self)
        guard let firstLine = reqText.split(separator: "\r\n", maxSplits: 1).first else { return }
        let parts = firstLine.split(separator: " ")
        guard parts.count >= 2 else { return }
        let method = String(parts[0]).uppercased()
        let rawTarget = String(parts[1])

        if method == "OPTIONS" {
            Self.sendResponse(fd: fd, status: "200 OK", contentType: "text/plain", body: "")
            return
        }
        guard method == "GET" else {
            Self.sendResponse(fd: fd, status: "405 Method Not Allowed", contentType: "text/plain; charset=utf-8", body: "Method Not Allowed")
            return
        }
        guard let comps = URLComponents(string: "http://localhost\(rawTarget)"), comps.path == "/report" else {
            Self.sendResponse(fd: fd, status: "404 Not Found", contentType: "text/plain; charset=utf-8", body: "Not Found")
            return
        }

        let query = Dictionary(uniqueKeysWithValues: (comps.queryItems ?? []).compactMap { item -> (String, String)? in
            guard let v = item.value else { return nil }
            return (item.name.lowercased(), v)
        })

        let cfg = configStore.load()
        guard let token = query["token"], !cfg.reportToken.isEmpty, token == cfg.reportToken else {
            Self.sendResponse(fd: fd, status: "401 Unauthorized", contentType: "text/plain; charset=utf-8", body: "Unauthorized")
            return
        }

        // On-demand refresh if > 10 minutes stale and auto-refresh is enabled
        if cfg.autoRefreshMinutes > 0, !refreshInFlight, Date().timeIntervalSince(lastCollectedAt) > Self.staleRefreshSeconds {
            refreshInFlight = true
            _ = await quotaScheduler.refreshAllAccounts(manual: false)
            lastCollectedAt = Date()
            refreshInFlight = false
        }

        let accounts = (try? accountStore.listAccounts()) ?? []
        let renderHTML = ["1", "true", "yes", "on"].contains((query["render"] ?? "").lowercased())
        let format = (query["format"] ?? "md").lowercased()

        if renderHTML {
            let html = Self.renderHTMLReport(accounts: accounts, generatedAt: Date(), collectedAt: lastCollectedAt)
            Self.sendResponse(fd: fd, status: "200 OK", contentType: "text/html; charset=utf-8", body: html)
        } else if format == "yaml" || format == "yml" {
            let yaml = Self.renderYAMLReport(accounts: accounts, generatedAt: Date(), collectedAt: lastCollectedAt)
            Self.sendResponse(fd: fd, status: "200 OK", contentType: "application/x-yaml; charset=utf-8", body: yaml)
        } else {
            let md = Self.renderMarkdownReport(accounts: accounts, generatedAt: Date(), collectedAt: lastCollectedAt)
            Self.sendResponse(fd: fd, status: "200 OK", contentType: "text/markdown; charset=utf-8", body: md)
        }
    }

    public static func renderMarkdownReport(accounts: [Account], generatedAt: Date, collectedAt: Date) -> String {
        let iso = ISO8601DateFormatter()
        var lines: [String] = [
            "# Antigravity Quota Report",
            "",
            "- generated_at: `\(iso.string(from: generatedAt))`",
            "- data_collected_at: `\(iso.string(from: collectedAt))`",
            "- total_accounts: `\(accounts.count)`",
            "",
            "| Account | Tier | Status | Models / Remaining |",
            "| :--- | :--- | :--- | :--- |"
        ]
        for acc in accounts {
            let q = acc.quota.map(QuotaProjection.effectiveNow)
            let tier = TierNormalizer.normalize(q?.subscriptionTier).label
            let status = acc.disabled ? "disabled(\(acc.disabledReason ?? ""))" : (acc.pendingOAuth ? "pending_oauth" : (q?.isForbidden == true ? "forbidden" : "ok"))
            let modelStr = (q?.models ?? []).prefix(6).map { "\($0.name): \($0.percentage)%" }.joined(separator: ", ")
            lines.append("| \(acc.email) | \(tier) | \(status) | \(modelStr.isEmpty ? "—" : modelStr) |")
        }
        return lines.joined(separator: "\n") + "\n"
    }

    public static func renderYAMLReport(accounts: [Account], generatedAt: Date, collectedAt: Date) -> String {
        let iso = ISO8601DateFormatter()
        var out = """
        generated_at: "\(iso.string(from: generatedAt))"
        data_collected_at: "\(iso.string(from: collectedAt))"
        platform: "Antigravity IDE"
        accounts:
        """
        for acc in accounts {
            let q = acc.quota.map(QuotaProjection.effectiveNow)
            let tier = TierNormalizer.normalize(q?.subscriptionTier).label
            out += "\n  - email: \"\(acc.email)\"\n    tier: \"\(tier)\"\n    disabled: \(acc.disabled)\n    models:\n"
            for m in (q?.models ?? []) {
                out += "      - name: \"\(m.name)\"\n        remaining: \(m.percentage)\n        used: \(100 - m.percentage)\n        reset_time: \"\(m.resetTime)\"\n"
            }
        }
        return out + "\n"
    }

    public static func renderHTMLReport(accounts: [Account], generatedAt: Date, collectedAt: Date) -> String {
        let iso = ISO8601DateFormatter()
        var rows = ""
        for acc in accounts {
            let q = acc.quota.map(QuotaProjection.effectiveNow)
            let tier = TierNormalizer.normalize(q?.subscriptionTier).label
            let status = acc.disabled ? "Disabled" : (q?.isForbidden == true ? "Forbidden" : "Active")
            let models = (q?.models ?? []).prefix(6).map { "\($0.name): <b>\($0.percentage)%</b>" }.joined(separator: " · ")
            rows += "<tr><td>\(acc.email)</td><td>\(tier)</td><td>\(status)</td><td>\(models)</td></tr>"
        }
        return """
        <!doctype html><html><head><meta charset="utf-8"><title>Antigravity Quota Report</title>
        <style>body{font-family:-apple-system,sans-serif;padding:24px;background:#f5f5f7;color:#1d1d1f}
        table{border-collapse:collapse;width:100%;background:#fff;border-radius:12px;overflow:hidden;box-shadow:0 2px 10px rgba(0,0,0,.06)}
        th,td{padding:10px 14px;border-bottom:1px solid #ececec;text-align:left;font-size:13px}th{background:#fafafa}</style>
        </head><body><h1>Antigravity Quota Report</h1><p>Generated: \(iso.string(from: generatedAt))</p>
        <table><thead><tr><th>Account</th><th>Tier</th><th>Status</th><th>Quota</th></tr></thead><tbody>\(rows)</tbody></table></body></html>
        """
    }

    private static func sendResponse(fd: Int32, status: String, contentType: String, body: String) {
        let bodyData = Data(body.utf8)
        let header = """
        HTTP/1.1 \(status)\r
        Content-Type: \(contentType)\r
        Content-Length: \(bodyData.count)\r
        Cache-Control: no-store\r
        Connection: close\r
        \r
        """
        var raw = Data(header.utf8)
        raw.append(bodyData)
        raw.withUnsafeBytes { ptr in
            if let base = ptr.baseAddress {
                _ = Darwin.send(fd, base, raw.count, 0)
            }
        }
    }

    private static func bindIPv4(port: UInt16) -> Int32? {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        addr.sin_addr = in_addr(s_addr: INADDR_ANY)
        let ok = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        if ok == 0 && Darwin.listen(fd, 16) == 0 { return fd }
        Darwin.close(fd)
        return nil
    }
}
