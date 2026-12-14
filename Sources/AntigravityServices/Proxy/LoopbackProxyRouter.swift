import AntigravityCore
import CryptoKit
import Darwin
import Foundation

public struct UpstreamProxyTarget: Sendable, Equatable {
    public let scheme: String // "http" | "https" | "socks5" | "socks5h"
    public let host: String
    public let port: UInt16
    public let username: String?
    public let password: String?

    public static func parse(_ raw: String) -> UpstreamProxyTarget? {
        guard let url = URL(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = url.scheme?.lowercased(),
              ["http", "https", "socks5", "socks5h"].contains(scheme),
              let host = url.host, !host.isEmpty,
              let portInt = url.port, portInt > 0 && portInt <= 65535 else {
            return nil
        }
        let user = url.user?.removingPercentEncoding
        let pass = url.password?.removingPercentEncoding
        if let pass, !pass.isEmpty, (user ?? "").isEmpty {
            return nil // Invariant: password requires username
        }
        return UpstreamProxyTarget(scheme: scheme, host: host, port: UInt16(portInt), username: user, password: pass)
    }
}

/// Deterministic loopback dual-protocol router (SOCKS5 `0x05` + HTTP CONNECT on a single `127.0.0.1:<port>`)
/// terminating upstream HTTP Basic / SOCKS5 authentication so local clients never see proxy passwords.
public actor LoopbackProxyRouter {
    public static let portRangeStart: UInt16 = 40000
    public static let portRangeSize: UInt16 = 20000

    private struct PortRegistry: Codable {
        var version: Int = 1
        var ports: [String: UInt16] = [:]
    }

    private final class ListenerHandle: @unchecked Sendable {
        let port: UInt16
        let listenFd: Int32
        var task: Task<Void, Never>?
        init(port: UInt16, listenFd: Int32) {
            self.port = port
            self.listenFd = listenFd
        }
        func close() {
            task?.cancel()
            Darwin.shutdown(listenFd, SHUT_RDWR)
            Darwin.close(listenFd)
        }
    }

    private let paths: DataPaths
    private var registry: PortRegistry
    private var listeners: [String: ListenerHandle] = [:]
    private var upstreamByRuntime: [String: UpstreamProxyTarget] = [:]

    public init(paths: DataPaths) {
        self.paths = paths
        if let data = try? Data(contentsOf: paths.proxyPortsFile),
           let loaded = try? JSONDecoder().decode(PortRegistry.self, from: data) {
            self.registry = loaded
        } else {
            self.registry = PortRegistry()
        }
    }

    public static func runtimeId(forAccountId accountId: String) -> String {
        "__antigravity_proxy__:\(accountId)"
    }

    public func ensureListener(runtimeId: String, upstream: UpstreamProxyTarget) throws -> UInt16 {
        upstreamByRuntime[runtimeId] = upstream
        if let existing = listeners[runtimeId] {
            return existing.port
        }

        let preferred = registry.ports[runtimeId] ?? Self.deterministicBasePort(runtimeId: runtimeId)
        let (fd, boundPort) = try bindLoopbackPort(startingAt: preferred)
        registry.ports[runtimeId] = boundPort
        persistRegistry()

        let handle = ListenerHandle(port: boundPort, listenFd: fd)
        let rtId = runtimeId
        handle.task = Task.detached { [weak self] in
            await Self.acceptLoop(router: self, listenFd: fd, runtimeId: rtId)
        }
        listeners[runtimeId] = handle
        return boundPort
    }

    private func lookupUpstream(runtimeId: String) -> UpstreamProxyTarget? {
        upstreamByRuntime[runtimeId]
    }

    public func stopListener(runtimeId: String) {
        if let h = listeners.removeValue(forKey: runtimeId) {
            h.close()
        }
        upstreamByRuntime.removeValue(forKey: runtimeId)
    }

    public func stopAll() {
        for (_, h) in listeners { h.close() }
        listeners.removeAll()
        upstreamByRuntime.removeAll()
    }

    public func activePort(forRuntimeId runtimeId: String) -> UInt16? {
        listeners[runtimeId]?.port
    }

    public static func deterministicBasePort(runtimeId: String) -> UInt16 {
        let digest = Array(SHA256.hash(data: Data(runtimeId.utf8)))
        let val = (UInt16(digest[0]) << 8) | UInt16(digest[1])
        return portRangeStart + (val % portRangeSize)
    }

    private func bindLoopbackPort(startingAt start: UInt16) throws -> (Int32, UInt16) {
        var candidates: [UInt16] = []
        // 64 sequential probes + 128 stride-997 probes
        for offset in 0..<64 {
            let p = Self.portRangeStart + UInt16((Int(start - Self.portRangeStart) + offset) % Int(Self.portRangeSize))
            candidates.append(p)
        }
        for step in 1...128 {
            let p = Self.portRangeStart + UInt16((Int(start - Self.portRangeStart) + step * 997) % Int(Self.portRangeSize))
            candidates.append(p)
        }
        for port in candidates {
            if let fd = tryBind(port: port) { return (fd, port) }
        }
        if let (fd, ephemeral) = tryBindEphemeral() { return (fd, ephemeral) }
        throw NSError(domain: "LoopbackProxyRouter", code: 1, userInfo: [NSLocalizedDescriptionKey: "无法分配本地环回代理端口"])
    }

    private func tryBind(port: UInt16) -> Int32? {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let ok = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        if ok == 0 && Darwin.listen(fd, 64) == 0 {
            return fd
        }
        Darwin.close(fd)
        return nil
    }

    private func tryBindEphemeral() -> (Int32, UInt16)? {
        guard let fd = tryBind(port: 0) else { return nil }
        var actual = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.getsockname(fd, $0, &len) }
        }
        return (fd, UInt16(bigEndian: actual.sin_port))
    }

    private nonisolated static func acceptLoop(router: LoopbackProxyRouter?, listenFd: Int32, runtimeId: String) async {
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
            if clientFd < 0 {
                if errno == EINTR { continue }
                break
            }
            guard let router, let upstream = await router.lookupUpstream(runtimeId: runtimeId) else {
                Darwin.close(clientFd)
                continue
            }
            Task.detached {
                Self.handleConnection(clientFd: clientFd, upstream: upstream)
            }
        }
    }

    private func persistRegistry() {
        if let data = try? JSONEncoder.prettySorted.encode(registry) {
            try? AtomicFileIO.writeAtomic(data, to: paths.proxyPortsFile, permissions: 0o600)
        }
    }

    // MARK: - Single-Port Dual Protocol Handler (SOCKS5 0x05 vs HTTP CONNECT)
    private static func handleConnection(clientFd: Int32, upstream: UpstreamProxyTarget) {
        defer { Darwin.close(clientFd) }
        var firstByte: UInt8 = 0
        let peeked = Darwin.recv(clientFd, &firstByte, 1, MSG_PEEK)
        guard peeked == 1 else { return }

        if firstByte == 0x05 {
            handleSocks5Client(clientFd: clientFd, upstream: upstream)
        } else if (firstByte >= 0x41 && firstByte <= 0x5A) || (firstByte >= 0x61 && firstByte <= 0x7A) {
            handleHttpClient(clientFd: clientFd, upstream: upstream)
        }
    }

    private static func handleSocks5Client(clientFd: Int32, upstream: UpstreamProxyTarget) {
        // Read local greeting (VER, NMETHODS, METHODS...)
        guard let head = readExact(fd: clientFd, count: 2), head[0] == 0x05 else { return }
        let nMethods = Int(head[1])
        guard readExact(fd: clientFd, count: nMethods) != nil else { return }
        // Reply NO AUTH REQUIRED (0x05 0x00)
        guard writeAll(fd: clientFd, data: Data([0x05, 0x00])) else { return }

        // Read CONNECT request: VER CMD RSV ATYP ...
        guard let reqHead = readExact(fd: clientFd, count: 4), reqHead[0] == 0x05, reqHead[1] == 0x01 else {
            _ = writeAll(fd: clientFd, data: Data([0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0]))
            return
        }
        let targetHost: String
        switch reqHead[3] {
        case 0x01: // IPv4
            guard let ip = readExact(fd: clientFd, count: 4) else { return }
            targetHost = "\(ip[0]).\(ip[1]).\(ip[2]).\(ip[3])"
        case 0x03: // Domain
            guard let lenB = readExact(fd: clientFd, count: 1),
                  let dom = readExact(fd: clientFd, count: Int(lenB[0])) else { return }
            targetHost = String(decoding: dom, as: UTF8.self)
        case 0x04: // IPv6
            guard let ip6 = readExact(fd: clientFd, count: 16) else { return }
            var buf = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
            var addr6 = in6_addr()
            _ = withUnsafeMutableBytes(of: &addr6) { ip6.copyBytes(to: $0) }
            inet_ntop(AF_INET6, &addr6, &buf, socklen_t(INET6_ADDRSTRLEN))
            targetHost = String(cString: buf)
        default:
            return
        }
        guard let portBytes = readExact(fd: clientFd, count: 2) else { return }
        let targetPort = (UInt16(portBytes[0]) << 8) | UInt16(portBytes[1])

        guard let upFd = connectToTargetViaUpstream(targetHost: targetHost, targetPort: targetPort, upstream: upstream) else {
            _ = writeAll(fd: clientFd, data: Data([0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]))
            return
        }
        defer { Darwin.close(upFd) }
        guard writeAll(fd: clientFd, data: Data([0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])) else { return }
        relayBidirectional(fdA: clientFd, fdB: upFd)
    }

    private static func handleHttpClient(clientFd: Int32, upstream: UpstreamProxyTarget) {
        guard let headerData = readUntilHeaderEnd(fd: clientFd, maxBytes: 16 * 1024),
              let headerText = String(data: headerData, encoding: .utf8) else { return }
        let lines = headerText.components(separatedBy: "\r\n")
        guard let requestLine = lines.first else { return }
        let parts = requestLine.split(separator: " ")
        guard parts.count >= 2 else { return }
        let method = String(parts[0]).uppercased()
        let target = String(parts[1])

        if method == "CONNECT" {
            let hp = target.split(separator: ":", maxSplits: 1)
            let host = String(hp[0])
            let port = hp.count == 2 ? (UInt16(hp[1]) ?? 443) : 443
            guard let upFd = connectToTargetViaUpstream(targetHost: host, targetPort: port, upstream: upstream) else {
                _ = writeAll(fd: clientFd, data: Data("HTTP/1.1 502 Bad Gateway\r\n\r\n".utf8))
                return
            }
            defer { Darwin.close(upFd) }
            guard writeAll(fd: clientFd, data: Data("HTTP/1.1 200 Connection Established\r\n\r\n".utf8)) else { return }
            relayBidirectional(fdA: clientFd, fdB: upFd)
        } else {
            // Plain HTTP proxy request
            guard let url = URL(string: target), let host = url.host else { return }
            let port = UInt16(url.port ?? 80)
            if upstream.scheme == "http" || upstream.scheme == "https" {
                guard let upFd = tcpConnect(host: upstream.host, port: upstream.port) else { return }
                defer { Darwin.close(upFd) }
                var injected = headerText
                if let u = upstream.username {
                    let cred = Data("\(u):\(upstream.password ?? "")".utf8).base64EncodedString()
                    if let idx = injected.range(of: "\r\n\r\n") {
                        injected.insert(contentsOf: "\r\nProxy-Authorization: Basic \(cred)", at: idx.lowerBound)
                    }
                }
                guard writeAll(fd: upFd, data: Data(injected.utf8)) else { return }
                relayBidirectional(fdA: clientFd, fdB: upFd)
            } else {
                guard let upFd = connectToTargetViaUpstream(targetHost: host, targetPort: port, upstream: upstream) else { return }
                defer { Darwin.close(upFd) }
                guard writeAll(fd: upFd, data: headerData) else { return }
                relayBidirectional(fdA: clientFd, fdB: upFd)
            }
        }
    }

    private static func connectToTargetViaUpstream(targetHost: String, targetPort: UInt16, upstream: UpstreamProxyTarget) -> Int32? {
        guard let fd = tcpConnect(host: upstream.host, port: upstream.port) else { return nil }
        if upstream.scheme == "http" || upstream.scheme == "https" {
            var req = "CONNECT \(targetHost):\(targetPort) HTTP/1.1\r\nHost: \(targetHost):\(targetPort)\r\n"
            if let u = upstream.username {
                let cred = Data("\(u):\(upstream.password ?? "")".utf8).base64EncodedString()
                req += "Proxy-Authorization: Basic \(cred)\r\n"
            }
            req += "\r\n"
            guard writeAll(fd: fd, data: Data(req.utf8)),
                  let resp = readUntilHeaderEnd(fd: fd, maxBytes: 8192),
                  let respStr = String(data: resp, encoding: .utf8),
                  respStr.contains(" 200 ") else {
                Darwin.close(fd)
                return nil
            }
            return fd
        } else {
            // Upstream SOCKS5 handshake (with optional RFC 1929 username/password auth)
            let hasAuth = !(upstream.username ?? "").isEmpty
            let methods: [UInt8] = hasAuth ? [0x05, 0x02, 0x00, 0x02] : [0x05, 0x01, 0x00]
            guard writeAll(fd: fd, data: Data(methods)),
                  let choice = readExact(fd: fd, count: 2), choice[0] == 0x05 else {
                Darwin.close(fd); return nil
            }
            if choice[1] == 0x02 {
                let uBytes = Data((upstream.username ?? "").utf8)
                let pBytes = Data((upstream.password ?? "").utf8)
                guard uBytes.count <= 255, pBytes.count <= 255 else { Darwin.close(fd); return nil }
                var auth = Data([0x01, UInt8(uBytes.count)])
                auth.append(uBytes)
                auth.append(UInt8(pBytes.count))
                auth.append(pBytes)
                guard writeAll(fd: fd, data: auth),
                      let authResp = readExact(fd: fd, count: 2), authResp[1] == 0x00 else {
                    Darwin.close(fd); return nil
                }
            } else if choice[1] != 0x00 {
                Darwin.close(fd); return nil
            }

            let hostBytes = Data(targetHost.utf8)
            guard hostBytes.count <= 255 else { Darwin.close(fd); return nil }
            var req = Data([0x05, 0x01, 0x00, 0x03, UInt8(hostBytes.count)])
            req.append(hostBytes)
            req.append(UInt8((targetPort >> 8) & 0xFF))
            req.append(UInt8(targetPort & 0xFF))
            guard writeAll(fd: fd, data: req),
                  let repHead = readExact(fd: fd, count: 4), repHead[1] == 0x00 else {
                Darwin.close(fd); return nil
            }
            let skipLen: Int
            switch repHead[3] {
            case 0x01: skipLen = 6
            case 0x04: skipLen = 18
            case 0x03:
                guard let l = readExact(fd: fd, count: 1) else { Darwin.close(fd); return nil }
                skipLen = Int(l[0]) + 2
            default: Darwin.close(fd); return nil
            }
            guard readExact(fd: fd, count: skipLen) != nil else { Darwin.close(fd); return nil }
            return fd
        }
    }

    private static func tcpConnect(host: String, port: UInt16) -> Int32? {
        var hints = addrinfo()
        hints.ai_family = AF_UNSPEC
        hints.ai_socktype = SOCK_STREAM
        var res: UnsafeMutablePointer<addrinfo>?
        guard getaddrinfo(host, "\(port)", &hints, &res) == 0, let first = res else { return nil }
        defer { freeaddrinfo(res) }

        var cur: UnsafeMutablePointer<addrinfo>? = first
        while let info = cur {
            let fd = Darwin.socket(info.pointee.ai_family, info.pointee.ai_socktype, info.pointee.ai_protocol)
            if fd >= 0 {
                var tv = timeval(tv_sec: 10, tv_usec: 0)
                setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
                setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
                if Darwin.connect(fd, info.pointee.ai_addr, info.pointee.ai_addrlen) == 0 {
                    // Remove short timeout for long-lived tunnel relay
                    var zero = timeval(tv_sec: 0, tv_usec: 0)
                    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &zero, socklen_t(MemoryLayout<timeval>.size))
                    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &zero, socklen_t(MemoryLayout<timeval>.size))
                    return fd
                }
                Darwin.close(fd)
            }
            cur = info.pointee.ai_next
        }
        return nil
    }

    private static func relayBidirectional(fdA: Int32, fdB: Int32) {
        var pfds = [
            pollfd(fd: fdA, events: Int16(POLLIN), revents: 0),
            pollfd(fd: fdB, events: Int16(POLLIN), revents: 0)
        ]
        var buf = [UInt8](repeating: 0, count: 16 * 1024)
        while true {
            pfds[0].revents = 0
            pfds[1].revents = 0
            let rc = poll(&pfds, 2, 60_000)
            if rc <= 0 { break }
            if (pfds[0].revents & Int16(POLLIN)) != 0 {
                let n = Darwin.recv(fdA, &buf, buf.count, 0)
                if n <= 0 || !writeAll(fd: fdB, data: Data(buf.prefix(n))) { break }
            }
            if (pfds[1].revents & Int16(POLLIN)) != 0 {
                let n = Darwin.recv(fdB, &buf, buf.count, 0)
                if n <= 0 || !writeAll(fd: fdA, data: Data(buf.prefix(n))) { break }
            }
            if ((pfds[0].revents | pfds[1].revents) & Int16(POLLERR | POLLHUP | POLLNVAL)) != 0 {
                break
            }
        }
    }

    private static func readExact(fd: Int32, count: Int) -> Data? {
        var out = Data(capacity: count)
        var buf = [UInt8](repeating: 0, count: count)
        while out.count < count {
            let need = count - out.count
            let n = Darwin.recv(fd, &buf, need, 0)
            if n <= 0 { return nil }
            out.append(contentsOf: buf.prefix(n))
        }
        return out
    }

    private static func readUntilHeaderEnd(fd: Int32, maxBytes: Int) -> Data? {
        var out = Data()
        var byte: UInt8 = 0
        let marker = Data([0x0D, 0x0A, 0x0D, 0x0A])
        while out.count < maxBytes {
            let n = Darwin.recv(fd, &byte, 1, 0)
            if n <= 0 { return nil }
            out.append(byte)
            if out.count >= 4 && out.suffix(4) == marker {
                return out
            }
        }
        return nil
    }

    private static func writeAll(fd: Int32, data: Data) -> Bool {
        data.withUnsafeBytes { ptr in
            guard let base = ptr.baseAddress else { return true }
            var sent = 0
            while sent < ptr.count {
                let n = Darwin.send(fd, base.advanced(by: sent), ptr.count - sent, 0)
                if n <= 0 { return false }
                sent += n
            }
            return true
        }
    }
}
