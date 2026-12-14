import AppKit
import Darwin
import Foundation

public struct InstalledBrowser: Identifiable, Sendable, Equatable {
    public let id: String
    public let name: String
    public let appPath: String
}

public struct OAuthCallbackResult: Sendable, Equatable {
    public let code: String
    public let state: String
}

public enum OAuthCallbackError: Error, LocalizedError, Sendable {
    case bindFailed(String)
    case stateMismatch
    case missingCode
    case cancelled
    case timedOut
    case invalidCallbackURL(String)

    public var errorDescription: String? {
        switch self {
        case .bindFailed(let m): return "Failed to bind OAuth callback server: \(m)"
        case .stateMismatch: return "OAuth state mismatch"
        case .missingCode: return "OAuth callback missing code parameter"
        case .cancelled: return "OAuth flow cancelled"
        case .timedOut: return "OAuth callback timed out after 10 minutes"
        case .invalidCallbackURL(let m): return "Invalid callback URL: \(m)"
        }
    }
}

/// Dual-stack (`[::1]:0` + `127.0.0.1:<port>`) local HTTP server for `/oauth-callback`, plus manual callback parser and browser launcher.
public actor OAuthCallbackServer {
    public static let callbackPath = "/oauth-callback"
    public static let maxRequestBytes = 32 * 1024
    public static let defaultTimeoutSeconds: TimeInterval = 600

    private var ipv4Fd: Int32 = -1
    private var ipv6Fd: Int32 = -1
    private var activeState: String = ""
    private var activeRedirectURI: String = ""
    private var continuation: CheckedContinuation<OAuthCallbackResult, Error>?
    private var acceptTasks: [Task<Void, Never>] = []
    private var timeoutTask: Task<Void, Never>?

    public init() {}

    public func start() throws -> (redirectURI: String, state: String) {
        stop(with: OAuthCallbackError.cancelled)

        let state = UUID().uuidString.lowercased()
        let (v6, v4, port) = try Self.bindDualStack()
        self.ipv6Fd = v6
        self.ipv4Fd = v4
        self.activeState = state

        if v6 >= 0 && v4 >= 0 {
            self.activeRedirectURI = "http://localhost:\(port)\(Self.callbackPath)"
        } else if v4 >= 0 {
            self.activeRedirectURI = "http://127.0.0.1:\(port)\(Self.callbackPath)"
        } else {
            self.activeRedirectURI = "http://[::1]:\(port)\(Self.callbackPath)"
        }

        if v6 >= 0 {
            let fd = v6
            acceptTasks.append(Task.detached { [weak self] in
                await Self.acceptLoop(server: self, listenFd: fd)
            })
        }
        if v4 >= 0 {
            let fd = v4
            acceptTasks.append(Task.detached { [weak self] in
                await Self.acceptLoop(server: self, listenFd: fd)
            })
        }

        return (activeRedirectURI, state)
    }

    public func waitForCallback(timeoutSeconds: TimeInterval = defaultTimeoutSeconds) async throws -> OAuthCallbackResult {
        try await withCheckedThrowingContinuation { cont in
            self.continuation = cont
            self.timeoutTask?.cancel()
            self.timeoutTask = Task { [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(timeoutSeconds * 1_000_000_000))
                await self?.stop(with: OAuthCallbackError.timedOut)
            }
        }
    }

    public func submitManualCallback(_ input: String) throws -> OAuthCallbackResult {
        let parsed = try Self.parseManualCallbackURL(input, expectedState: activeState.isEmpty ? nil : activeState)
        if let cont = continuation {
            continuation = nil
            cleanupSockets()
            cont.resume(returning: parsed)
        }
        return parsed
    }

    public func cancel() {
        stop(with: OAuthCallbackError.cancelled)
    }

    private func stop(with error: Error) {
        timeoutTask?.cancel()
        timeoutTask = nil
        cleanupSockets()
        if let cont = continuation {
            continuation = nil
            cont.resume(throwing: error)
        }
    }

    private func cleanupSockets() {
        for t in acceptTasks { t.cancel() }
        acceptTasks.removeAll()
        if ipv4Fd >= 0 {
            Darwin.shutdown(ipv4Fd, SHUT_RDWR)
            Darwin.close(ipv4Fd)
            ipv4Fd = -1
        }
        if ipv6Fd >= 0 {
            Darwin.shutdown(ipv6Fd, SHUT_RDWR)
            Darwin.close(ipv6Fd)
            ipv6Fd = -1
        }
    }

    private nonisolated static func acceptLoop(server: OAuthCallbackServer?, listenFd: Int32) async {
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
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { saPtr in
                    Darwin.accept(listenFd, saPtr, &len)
                }
            }
            if clientFd < 0 {
                if errno == EINTR { continue }
                break
            }
            guard let server else {
                Darwin.close(clientFd)
                break
            }
            await server.handleClient(fd: clientFd)
        }
    }

    private func handleClient(fd: Int32) {
        defer { Darwin.close(fd) }
        var tv = timeval(tv_sec: 5, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var buffer = [UInt8](repeating: 0, count: Self.maxRequestBytes)
        let n = Darwin.recv(fd, &buffer, buffer.count, 0)
        guard n > 0 else { return }
        let reqText = String(decoding: buffer.prefix(n), as: UTF8.self)
        guard let firstLine = reqText.split(separator: "\r\n", maxSplits: 1).first else { return }
        let parts = firstLine.split(separator: " ")
        guard parts.count >= 2 else { return }
        let method = String(parts[0]).uppercased()
        let target = String(parts[1])

        if method == "OPTIONS" {
            sendHTTP(fd: fd, status: "200 OK", contentType: "text/plain", body: "")
            return
        }
        guard target == Self.callbackPath || target.hasPrefix(Self.callbackPath + "?") else {
            sendHTTP(fd: fd, status: "404 Not Found", contentType: "text/plain; charset=utf-8", body: "Not Found")
            return
        }

        do {
            let result = try Self.parseManualCallbackURL(target, expectedState: activeState)
            sendHTTP(
                fd: fd,
                status: "200 OK",
                contentType: "text/html; charset=utf-8",
                body: """
                <!doctype html><html><head><meta charset="utf-8"><title>Antigravity View</title>
                <style>body{font-family:-apple-system,BlinkMacSystemFont,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh;margin:0;background:#f5f5f7;color:#1d1d1f;}
                .card{background:#fff;padding:32px 40px;border-radius:16px;box-shadow:0 8px 30px rgba(0,0,0,.08);text-align:center;}
                h2{margin:0 0 8px;color:#16a34a;}p{margin:0;color:#6e6e73;}</style></head>
                <body><div class="card"><h2>授权成功</h2><p>可以关闭此页面并返回 Antigravity View。</p></div></body></html>
                """
            )
            if let cont = continuation {
                continuation = nil
                timeoutTask?.cancel()
                cleanupSockets()
                cont.resume(returning: result)
            }
        } catch {
            sendHTTP(
                fd: fd,
                status: "400 Bad Request",
                contentType: "text/plain; charset=utf-8",
                body: "Authorization failed: \(error.localizedDescription)"
            )
        }
    }

    private func sendHTTP(fd: Int32, status: String, contentType: String, body: String) {
        let bodyData = Data(body.utf8)
        let response = """
        HTTP/1.1 \(status)\r
        Content-Type: \(contentType)\r
        Content-Length: \(bodyData.count)\r
        Access-Control-Allow-Origin: *\r
        Connection: close\r
        \r
        """
        var raw = Data(response.utf8)
        raw.append(bodyData)
        raw.withUnsafeBytes { ptr in
            if let base = ptr.baseAddress {
                _ = Darwin.send(fd, base, raw.count, 0)
            }
        }
    }

    /// Parse full `http(s)://...`, relative `/oauth-callback?...`, or raw query string `code=...&state=...`.
    public static func parseManualCallbackURL(_ raw: String, expectedState: String?) throws -> OAuthCallbackResult {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw OAuthCallbackError.invalidCallbackURL("Empty input")
        }
        let comps: URLComponents?
        if trimmed.contains("://") {
            comps = URLComponents(string: trimmed)
        } else if trimmed.hasPrefix("/") {
            comps = URLComponents(string: "http://localhost\(trimmed)")
        } else {
            let cleaned = trimmed.hasPrefix("?") ? String(trimmed.dropFirst()) : trimmed
            comps = URLComponents(string: "http://localhost/oauth-callback?\(cleaned)")
        }
        guard let c = comps, let items = c.queryItems else {
            throw OAuthCallbackError.invalidCallbackURL("Could not parse query parameters")
        }
        let code = items.first(where: { $0.name == "code" })?.value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let state = items.first(where: { $0.name == "state" })?.value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !code.isEmpty else { throw OAuthCallbackError.missingCode }
        if let expected = expectedState, !expected.isEmpty {
            guard state == expected else { throw OAuthCallbackError.stateMismatch }
        }
        return OAuthCallbackResult(code: code, state: state)
    }

    private static func bindDualStack() throws -> (v6: Int32, v4: Int32, port: UInt16) {
        if let (v6, port) = bindIPv6(port: 0) {
            let v4 = bindIPv4(port: port)?.0 ?? -1
            return (v6, v4, port)
        }
        if let (v4, port) = bindIPv4(port: 0) {
            let v6 = bindIPv6(port: port)?.0 ?? -1
            return (v6, v4, port)
        }
        throw OAuthCallbackError.bindFailed("Neither IPv6 [::1] nor IPv4 127.0.0.1 could bind")
    }

    private static func bindIPv6(port: UInt16) -> (Int32, UInt16)? {
        let fd = Darwin.socket(AF_INET6, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, IPPROTO_IPV6, IPV6_V6ONLY, &one, socklen_t(MemoryLayout<Int32>.size))

        var addr = sockaddr_in6()
        addr.sin6_len = UInt8(MemoryLayout<sockaddr_in6>.size)
        addr.sin6_family = sa_family_t(AF_INET6)
        addr.sin6_port = port.bigEndian
        addr.sin6_addr = in6addr_loopback

        let bound = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                Darwin.bind(fd, sa, socklen_t(MemoryLayout<sockaddr_in6>.size))
            }
        }
        guard bound == 0, Darwin.listen(fd, 8) == 0 else {
            Darwin.close(fd)
            return nil
        }

        var actual = sockaddr_in6()
        var len = socklen_t(MemoryLayout<sockaddr_in6>.size)
        _ = withUnsafeMutablePointer(to: &actual) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                Darwin.getsockname(fd, sa, &len)
            }
        }
        return (fd, UInt16(bigEndian: actual.sin6_port))
    }

    private static func bindIPv4(port: UInt16) -> (Int32, UInt16)? {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, socklen_t(MemoryLayout<Int32>.size))

        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))

        let bound = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                Darwin.bind(fd, sa, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0, Darwin.listen(fd, 8) == 0 else {
            Darwin.close(fd)
            return nil
        }

        var actual = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                Darwin.getsockname(fd, sa, &len)
            }
        }
        return (fd, UInt16(bigEndian: actual.sin_port))
    }

    // MARK: - Installed macOS Browser Detection & Launching
    public static func detectInstalledBrowsers() -> [InstalledBrowser] {
        let candidates: [(id: String, name: String, path: String)] = [
            ("chrome", "Google Chrome", "/Applications/Google Chrome.app"),
            ("edge", "Microsoft Edge", "/Applications/Microsoft Edge.app"),
            ("safari", "Safari", "/Applications/Safari.app"),
            ("firefox", "Firefox", "/Applications/Firefox.app"),
            ("brave", "Brave Browser", "/Applications/Brave Browser.app"),
            ("chromium", "Chromium", "/Applications/Chromium.app"),
            ("vivaldi", "Vivaldi", "/Applications/Vivaldi.app"),
            ("opera", "Opera", "/Applications/Opera.app")
        ]
        let fm = FileManager.default
        return candidates.compactMap { c in
            fm.fileExists(atPath: c.path) ? InstalledBrowser(id: c.id, name: c.name, appPath: c.path) : nil
        }
    }

    public static func openInBrowser(url: URL, preferredBrowser: String, customBrowserPath: String) {
        if preferredBrowser == "custom", !customBrowserPath.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let trimmed = customBrowserPath.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.hasPrefix("/"), FileManager.default.isExecutableFile(atPath: trimmed) || FileManager.default.fileExists(atPath: trimmed) {
                let proc = Process()
                proc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
                proc.arguments = ["-a", trimmed, url.absoluteString]
                try? proc.run()
                return
            }
        }
        if preferredBrowser != "system",
           let hit = detectInstalledBrowsers().first(where: { $0.id == preferredBrowser }) {
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
            proc.arguments = ["-a", hit.appPath, url.absoluteString]
            try? proc.run()
            return
        }
        NSWorkspace.shared.open(url)
    }
}
