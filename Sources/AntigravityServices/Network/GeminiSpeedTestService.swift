import AntigravityCore
import CFNetwork
import Foundation

/// 面向 Gemini / Antigravity 大模型流量特征的三层递进测速引擎。
public final class GeminiSpeedTestService: Sendable {
    public init() {}

    // MARK: - System Proxy Inspection

    /// 读取当前 macOS 系统生效的代理描述（零子进程开销）。
    public static func detectSystemProxySummary() -> String? {
        guard let unmanaged = CFNetworkCopySystemProxySettings() else {
            return detectEnvProxySummary()
        }
        let dict = unmanaged.takeRetainedValue() as NSDictionary
        var parts: [String] = []

        if let enabled = dict[kCFNetworkProxiesHTTPSEnable as String] as? Int, enabled == 1,
           let host = dict[kCFNetworkProxiesHTTPSProxy as String] as? String, !host.isEmpty,
           let port = dict[kCFNetworkProxiesHTTPSPort as String] as? Int, port > 0 {
            parts.append("HTTPS \(host):\(port)")
        } else if let enabled = dict[kCFNetworkProxiesHTTPEnable as String] as? Int, enabled == 1,
                  let host = dict[kCFNetworkProxiesHTTPProxy as String] as? String, !host.isEmpty,
                  let port = dict[kCFNetworkProxiesHTTPPort as String] as? Int, port > 0 {
            parts.append("HTTP \(host):\(port)")
        }

        if let enabled = dict[kCFNetworkProxiesSOCKSEnable as String] as? Int, enabled == 1,
           let host = dict[kCFNetworkProxiesSOCKSProxy as String] as? String, !host.isEmpty,
           let port = dict[kCFNetworkProxiesSOCKSPort as String] as? Int, port > 0 {
            let socksDesc = "SOCKS5 \(host):\(port)"
            if !parts.contains(where: { $0.hasSuffix("\(host):\(port)") }) {
                parts.append(socksDesc)
            }
        }

        if !parts.isEmpty {
            return parts.joined(separator: " · ")
        }
        return detectEnvProxySummary()
    }

    private static func detectEnvProxySummary() -> String? {
        let env = ProcessInfo.processInfo.environment
        for key in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy"] {
            if let v = env[key]?.trimmingCharacters(in: .whitespacesAndNewlines), !v.isEmpty {
                return "ENV(\(key)) \(v)"
            }
        }
        return nil
    }

    /// 检测常见本机代理内核进程的 CPU / 内存占用（防内耗卡顿）。
    public static func inspectLocalProxyProcesses() -> [ProxyProcessHealth] {
        guard let output = runFastCapture("/bin/ps", arguments: ["-axo", "pid=,pcpu=,pmem=,comm="], timeoutSeconds: 3) else {
            return []
        }
        let keywords = ["mihomo", "clash", "sing-box", "xray", "v2ray", "surge", "shadowrocket", "hysteria"]
        var results: [ProxyProcessHealth] = []
        for rawLine in output.split(separator: "\n") {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            guard !line.isEmpty else { continue }
            let parts = line.split(maxSplits: 3, omittingEmptySubsequences: true, whereSeparator: { $0 == " " || $0 == "\t" })
            guard parts.count == 4,
                  let pid = Int32(parts[0]),
                  let cpu = Double(parts[1]),
                  let mem = Double(parts[2]) else { continue }
            let commPath = String(parts[3])
            let baseName = URL(fileURLWithPath: commPath).lastPathComponent
            let lower = baseName.lowercased()
            if keywords.contains(where: { lower.contains($0) }) {
                results.append(ProxyProcessHealth(processName: baseName, pid: pid, cpuPercent: cpu, memoryPercent: mem))
            }
        }
        return results.sorted { $0.cpuPercent > $1.cpuPercent }
    }

    // MARK: - Full Layer 1 + Layer 2 Speed Test

    /// 执行完整的第 1 层（出口安全门禁）+ 第 2 层（HTTP/2 热连接梯度上行 + 4 路并发 + 下行验证）测速。
    public func runFullTest(
        config: GeminiSpeedTestConfig,
        onProgress: @escaping @Sendable (SpeedTestProgressSnapshot) -> Void
    ) async throws -> GeminiSpeedTestReport {
        let startedAt = Date()
        let totalRounds = config.stabilityDoubleRound ? 2 : 1

        // Pre-build high-entropy JSON payloads once (not counted in network time)
        let payload150KB = GeminiSpeedTestPayloadBuilder.makeJsonPayload(targetBytes: 153_600, seed: 0x150A_0001)
        let payload500KB = GeminiSpeedTestPayloadBuilder.makeJsonPayload(targetBytes: 512_000, seed: 0x500B_0002)
        let payload1500KB = GeminiSpeedTestPayloadBuilder.makeJsonPayload(targetBytes: 1_572_864, seed: 0x150C_0003)
        let concurrentPayloads = (0..<4).map { idx in
            GeminiSpeedTestPayloadBuilder.makeJsonPayload(targetBytes: 307_200, seed: 0x300D_0010 + UInt64(idx))
        }

        // Layer 1: Environment & Exit IP Gate
        onProgress(SpeedTestProgressSnapshot(
            stage: .environmentGate,
            roundIndex: 1,
            totalRounds: totalRounds,
            fractionCompleted: 0.05,
            statusMessage: "正在检查本机代理内核与出口 IP 零漂移（IPv4 + 双栈）…"
        ))

        let envResult = await runEnvironmentGate(config: config)
        try Task.checkCancellation()

        onProgress(SpeedTestProgressSnapshot(
            stage: .coldHandshake,
            roundIndex: 1,
            totalRounds: totalRounds,
            fractionCompleted: 0.16,
            statusMessage: "出口门禁完成（\(envResult.primaryExitIP ?? "未知") · \(envResult.ipStatus.label)），开始冷启动握手…",
            partialEnvironment: envResult
        ))

        var rounds: [SpeedTestRoundResult] = []
        for roundIdx in 1...totalRounds {
            try Task.checkCancellation()
            let roundBaseProgress = 0.16 + Double(roundIdx - 1) * (0.80 / Double(totalRounds))
            let roundSpan = 0.80 / Double(totalRounds)

            let roundResult = try await runSingleCoreRound(
                roundIndex: roundIdx,
                totalRounds: totalRounds,
                config: config,
                environment: envResult,
                payload150KB: payload150KB,
                payload500KB: payload500KB,
                payload1500KB: payload1500KB,
                concurrentPayloads: concurrentPayloads,
                baseProgress: roundBaseProgress,
                spanProgress: roundSpan,
                onProgress: onProgress
            )
            rounds.append(roundResult)
        }

        onProgress(SpeedTestProgressSnapshot(
            stage: .scoring,
            roundIndex: totalRounds,
            totalRounds: totalRounds,
            fractionCompleted: 0.98,
            statusMessage: "正在汇总大模型体感评分与诊断结论…",
            partialEnvironment: envResult,
            partialCold: rounds.last?.coldHandshake,
            partialUpload150KB: rounds.last?.upload150KB,
            partialUpload500KB: rounds.last?.upload500KB,
            partialUpload1500KB: rounds.last?.upload1500KB,
            partialConcurrency: rounds.last?.concurrencyBurst,
            partialDownlink: rounds.last?.downlinkCheck
        ))

        let duration = Date().timeIntervalSince(startedAt)
        return GeminiSpeedTestScorer.evaluate(
            config: config,
            environment: envResult,
            rounds: rounds,
            durationSeconds: duration
        )
    }

    // MARK: - Layer 3: Long Thinking Idle Keep-Alive Probe

    /// 第 3 层：长思考静默保活探测（排查 60s/90s 空闲断流）。
    public func runIdleKeepAliveProbe(
        config: GeminiSpeedTestConfig,
        idleDurationSeconds: Int,
        customDelayedURL: String = "",
        onTick: @escaping @Sendable (_ elapsedSeconds: Int, _ totalSeconds: Int, _ phaseText: String) -> Void
    ) async throws -> IdleKeepAliveResult {
        let clampedIdle = max(10, min(180, idleDurationSeconds))
        let trimmedCustom = customDelayedURL.trimmingCharacters(in: .whitespacesAndNewlines)

        if !trimmedCustom.isEmpty, let customURL = URL(string: trimmedCustom), customURL.scheme?.hasPrefix("http") == true {
            // 模式 B：自定义服务端延迟回包端点
            let probeSession = SpeedProbeSession(
                configuration: Self.makeSessionConfiguration(for: config, timeout: TimeInterval(clampedIdle + 30), maxConnectionsPerHost: 2)
            )
            defer { probeSession.invalidate() }

            onTick(0, clampedIdle, "已发起长等待请求，等待服务端静默回包…")
            let ticker = Task {
                for sec in 1...clampedIdle {
                    try await Task.sleep(nanoseconds: 1_000_000_000)
                    onTick(sec, clampedIdle, "等待服务端延迟回包（已静默 \(sec)s / \(clampedIdle)s）…")
                }
            }
            defer { ticker.cancel() }

            var req = URLRequest(url: customURL)
            req.httpMethod = "GET"
            req.timeoutInterval = TimeInterval(clampedIdle + 30)
            req.setValue("AntigravityView-KeepAlive/1.0", forHTTPHeaderField: "User-Agent")

            let probe = await probeSession.execute(request: req, payloadBytes: 0, label: "自定义静默回包", isDownload: true)
            ticker.cancel()

            let survived = probe.succeeded && probe.totalSeconds >= Double(clampedIdle) * 0.5
            let detail: String
            if probe.succeeded {
                detail = String(format: "长等待 %.1fs 后完整收到 HTTP %d 响应，整条代理链保活正常。", probe.totalSeconds, probe.httpStatus ?? 200)
            } else {
                detail = "长等待中途连接异常中断（\(probe.errorMessage ?? "超时/断连")），代理链可能存在空闲超时掐断。"
            }
            return IdleKeepAliveResult(
                mode: .customDelayedEndpoint,
                targetDescription: customURL.absoluteString,
                idleDurationSeconds: clampedIdle,
                survived: survived,
                reusedConnection: probe.reusedConnection,
                probeLatencySeconds: probe.totalSeconds,
                httpStatus: probe.httpStatus,
                detail: detail
            )
        }

        // 模式 A：零配置内置 HTTP/2 长连接池静默复用探测
        let probeSession = SpeedProbeSession(
            configuration: Self.makeSessionConfiguration(for: config, timeout: max(15, config.requestTimeoutSeconds), maxConnectionsPerHost: 1)
        )
        defer { probeSession.invalidate() }

        onTick(0, clampedIdle, "正在向 \(config.endpoint.host) 建立 HTTP/2 长连接…")
        var warmReq = URLRequest(url: config.endpoint.warmupURL)
        warmReq.httpMethod = "GET"
        warmReq.timeoutInterval = max(12, config.requestTimeoutSeconds)
        warmReq.setValue("AntigravityView-KeepAlive/1.0", forHTTPHeaderField: "User-Agent")

        let firstProbe = await probeSession.execute(request: warmReq, payloadBytes: 0, label: "保活建连")
        guard firstProbe.succeeded else {
            return IdleKeepAliveResult(
                mode: .http2PoolReuse,
                targetDescription: config.endpoint.host,
                idleDurationSeconds: clampedIdle,
                survived: false,
                reusedConnection: false,
                probeLatencySeconds: firstProbe.totalSeconds,
                httpStatus: firstProbe.httpStatus,
                detail: "初始建连失败：\(firstProbe.errorMessage ?? "无法连接到目标域名")"
            )
        }

        for sec in 1...clampedIdle {
            try Task.checkCancellation()
            try await Task.sleep(nanoseconds: 1_000_000_000)
            onTick(sec, clampedIdle, "保持连接静默不发包（\(sec)s / \(clampedIdle)s），模拟模型深度思考等待…")
        }

        onTick(clampedIdle, clampedIdle, "静默期结束，正在检测原连接是否仍存活可复用…")
        let followUp = await probeSession.execute(request: warmReq, payloadBytes: 0, label: "静默后复用验证")

        let survived = followUp.succeeded && followUp.reusedConnection
        let detail: String
        if survived {
            detail = String(
                format: "静默 %ds 后原 %@ 长连接依然存活（复用响应 %.2fs，无重建握手），长思考阶段不易发生静默断流。",
                clampedIdle,
                followUp.protocolName ?? "HTTP/2",
                followUp.totalSeconds
            )
        } else if followUp.succeeded {
            detail = String(
                format: "静默 %ds 后原连接已被中转节点/NAT 静默回收（被迫重新握手 %.2fs），超过 %ds 的长思考存在 EOF 断流风险。",
                clampedIdle,
                followUp.handshakeSeconds,
                clampedIdle
            )
        } else {
            detail = "静默 \(clampedIdle)s 后发送探测报错（\(followUp.errorMessage ?? "连接断开")），确认存在静默断流阈值。"
        }

        return IdleKeepAliveResult(
            mode: .http2PoolReuse,
            targetDescription: config.endpoint.host,
            idleDurationSeconds: clampedIdle,
            survived: survived,
            reusedConnection: followUp.reusedConnection,
            probeLatencySeconds: followUp.totalSeconds,
            httpStatus: followUp.httpStatus,
            detail: detail
        )
    }

    // MARK: - Private Layer Implementations

    private func runEnvironmentGate(config: GeminiSpeedTestConfig) async -> EnvironmentGateResult {
        let detectedProxy = Self.detectSystemProxySummary()
        let effectiveSummary: String
        switch config.networkMode {
        case .systemProxy:
            effectiveSummary = detectedProxy.map { "系统代理 · \($0)" } ?? "系统代理（未检测到全局代理，当前直连）"
        case .customProxy:
            let p = config.customProxyURL.trimmingCharacters(in: .whitespacesAndNewlines)
            effectiveSummary = p.isEmpty ? "自定义代理（未填写，回退直连）" : "自定义代理 · \(p)"
        case .direct:
            effectiveSummary = "强制直连（绕过系统代理）"
        }

        let procs = Self.inspectLocalProxyProcesses()
        let highCpu = procs.contains { $0.cpuPercent >= 15.0 }

        // 连续 3 次短连接分别探测 IPv4 与双栈出口 IP
        var ipv4List: [String] = []
        var dualList: [String] = []

        for _ in 0..<3 {
            if Task.isCancelled { break }
            async let v4 = fetchExitIP(
                urls: [
                    URL(string: "https://api.ipify.org?format=json")!,
                    URL(string: "https://ipv4.icanhazip.com")!
                ],
                config: config
            )
            async let v64 = fetchExitIP(
                urls: [
                    URL(string: "https://api64.ipify.org?format=json")!,
                    URL(string: "https://icanhazip.com")!
                ],
                config: config
            )
            if let ip = await v4 { ipv4List.append(ip) }
            if let ip = await v64 { dualList.append(ip) }
        }

        let expected = config.expectedExitIP.trimmingCharacters(in: .whitespacesAndNewlines)
        let expectedOpt: String? = expected.isEmpty ? nil : expected

        let v4Set = Set(ipv4List)
        let dualSet = Set(dualList)
        let primaryIP = ipv4List.first ?? dualList.first
        let hasIPv6InDual = dualList.contains { $0.contains(":") }

        let status: ExitIPStatus
        let detail: String

        if ipv4List.isEmpty && dualList.isEmpty {
            status = .failUnreachable
            detail = "连续 3 次出口 IP 探测均超时或失败，请检查代理连通性。"
        } else if v4Set.count > 1 {
            status = .failDrift
            detail = "3 次 IPv4 探测出现多个出口 IP：\(v4Set.sorted().joined(separator: ", "))"
        } else if let exp = expectedOpt {
            if let p = primaryIP, p != exp {
                status = .failDrift
                detail = "当前出口 \(p) 与预期固定 IP（\(exp)）不一致"
            } else if hasIPv6InDual || dualSet.contains(where: { $0 != exp }) {
                status = .failDualStackLeak
                detail = "双栈探测出现非预期地址：\(dualSet.sorted().joined(separator: ", "))（预期 \(exp)）"
            } else {
                status = .pass
                detail = "3 次 IPv4 与双栈探测均精准锁死预期出口 \(exp)"
            }
        } else {
            if hasIPv6InDual {
                status = .warningDualStack
                let v6Sample = dualList.first(where: { $0.contains(":") }) ?? ""
                detail = "IPv4 固定为 \(primaryIP ?? "-")，但双栈返回 IPv6（\(v6Sample)）"
            } else if dualSet.count > 1 || (!v4Set.isEmpty && !dualSet.isEmpty && v4Set != dualSet) {
                status = .failDrift
                let combined = v4Set.union(dualSet).sorted().joined(separator: ", ")
                detail = "多次短连接探测出现 IP 跳变：\(combined)"
            } else {
                status = .pass
                detail = "连续 3 次短连接（IPv4 + 双栈）均稳定为单一出口 \(primaryIP ?? "-")"
            }
        }

        return EnvironmentGateResult(
            detectedSystemProxy: detectedProxy,
            effectiveNetworkSummary: effectiveSummary,
            proxyProcesses: procs,
            highCpuWarning: highCpu,
            ipv4Samples: ipv4List,
            dualStackSamples: dualList,
            primaryExitIP: primaryIP,
            expectedExitIP: expectedOpt,
            ipStatus: status,
            ipDetail: detail
        )
    }

    private func fetchExitIP(urls: [URL], config: GeminiSpeedTestConfig) async -> String? {
        for url in urls {
            let sessionCfg = Self.makeSessionConfiguration(for: config, timeout: 6, maxConnectionsPerHost: 1)
            sessionCfg.httpShouldUsePipelining = false
            let session = URLSession(configuration: sessionCfg)
            defer { session.finishTasksAndInvalidate() }

            var req = URLRequest(url: url)
            req.httpMethod = "GET"
            req.timeoutInterval = 6
            req.setValue("close", forHTTPHeaderField: "Connection")
            req.setValue("AntigravityView-SpeedTest/1.0", forHTTPHeaderField: "User-Agent")

            do {
                let (data, resp) = try await session.data(for: req)
                guard let http = resp as? HTTPURLResponse, (200..<300).contains(http.statusCode) else { continue }
                if let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                   let ip = obj["ip"] as? String {
                    let trimmed = ip.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !trimmed.isEmpty { return trimmed }
                }
                if let text = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !text.isEmpty, text.count <= 64, !text.contains(" ") {
                    return text
                }
            } catch {
                continue
            }
        }
        return nil
    }

    private func runSingleCoreRound(
        roundIndex: Int,
        totalRounds: Int,
        config: GeminiSpeedTestConfig,
        environment: EnvironmentGateResult,
        payload150KB: Data,
        payload500KB: Data,
        payload1500KB: Data,
        concurrentPayloads: [Data],
        baseProgress: Double,
        spanProgress: Double,
        onProgress: @escaping @Sendable (SpeedTestProgressSnapshot) -> Void
    ) async throws -> SpeedTestRoundResult {
        // 整轮共用同一个 URLSession 连接池，真实测量 HTTP/2 长连接复用表现
        let probeSession = SpeedProbeSession(
            configuration: Self.makeSessionConfiguration(for: config, timeout: config.requestTimeoutSeconds, maxConnectionsPerHost: 6)
        )
        defer { probeSession.invalidate() }

        let roundPrefix = totalRounds > 1 ? "[第 \(roundIndex)/\(totalRounds) 轮] " : ""

        // Step A: 冷启动握手 GET
        onProgress(SpeedTestProgressSnapshot(
            stage: .coldHandshake,
            roundIndex: roundIndex,
            totalRounds: totalRounds,
            fractionCompleted: baseProgress + spanProgress * 0.05,
            statusMessage: "\(roundPrefix)正在测试 \(config.endpoint.host) 冷启动 TCP + TLS 握手…",
            partialEnvironment: environment
        ))

        var warmReq = URLRequest(url: config.endpoint.warmupURL)
        warmReq.httpMethod = "GET"
        warmReq.timeoutInterval = config.requestTimeoutSeconds
        warmReq.setValue("AntigravityView-SpeedTest/1.0", forHTTPHeaderField: "User-Agent")

        let cold = await probeSession.execute(request: warmReq, payloadBytes: 0, label: "冷启动握手")
        try Task.checkCancellation()

        // Step B1: 150KB (~40K token)
        onProgress(SpeedTestProgressSnapshot(
            stage: .warmUpload150KB,
            roundIndex: roundIndex,
            totalRounds: totalRounds,
            fractionCompleted: baseProgress + spanProgress * 0.20,
            statusMessage: "\(roundPrefix)冷握手 \(String(format: "%.2fs", cold.totalSeconds))，正在复用连接上传 150KB（~40K token）…",
            partialEnvironment: environment,
            partialCold: cold
        ))

        let up150 = await probeSession.execute(
            request: makeUploadRequest(url: config.endpoint.uploadProbeURL, body: payload150KB, timeout: config.requestTimeoutSeconds),
            payloadBytes: payload150KB.count,
            label: "150KB 上行",
            estimatedTokensLabel: "~40K token"
        )
        try Task.checkCancellation()

        // Step B2: 500KB (~120K token)
        onProgress(SpeedTestProgressSnapshot(
            stage: .warmUpload500KB,
            roundIndex: roundIndex,
            totalRounds: totalRounds,
            fractionCompleted: baseProgress + spanProgress * 0.38,
            statusMessage: "\(roundPrefix)正在复用连接上传 500KB（~120K token 日常对话体积）…",
            partialEnvironment: environment,
            partialCold: cold,
            partialUpload150KB: up150
        ))

        let up500 = await probeSession.execute(
            request: makeUploadRequest(url: config.endpoint.uploadProbeURL, body: payload500KB, timeout: config.requestTimeoutSeconds),
            payloadBytes: payload500KB.count,
            label: "500KB 上行",
            estimatedTokensLabel: "~120K token"
        )
        try Task.checkCancellation()

        // Step B3: 1.5MB (~350K token)
        onProgress(SpeedTestProgressSnapshot(
            stage: .warmUpload1500KB,
            roundIndex: roundIndex,
            totalRounds: totalRounds,
            fractionCompleted: baseProgress + spanProgress * 0.56,
            statusMessage: "\(roundPrefix)正在复用连接上传 1.5MB（~350K token 超长上下文）…",
            partialEnvironment: environment,
            partialCold: cold,
            partialUpload150KB: up150,
            partialUpload500KB: up500
        ))

        let up1500 = await probeSession.execute(
            request: makeUploadRequest(url: config.endpoint.uploadProbeURL, body: payload1500KB, timeout: config.requestTimeoutSeconds),
            payloadBytes: payload1500KB.count,
            label: "1.5MB 上行",
            estimatedTokensLabel: "~350K token"
        )
        try Task.checkCancellation()

        // Step C: 4 × 300KB 多智能体并发抢占压测
        onProgress(SpeedTestProgressSnapshot(
            stage: .concurrencyBurst,
            roundIndex: roundIndex,
            totalRounds: totalRounds,
            fractionCompleted: baseProgress + spanProgress * 0.74,
            statusMessage: "\(roundPrefix)正在发起 4 × 300KB 并发上行，模拟多子智能体同时请求…",
            partialEnvironment: environment,
            partialCold: cold,
            partialUpload150KB: up150,
            partialUpload500KB: up500,
            partialUpload1500KB: up1500
        ))

        let concStart = Date()
        let concProbes: [SpeedProbeMetrics] = await withTaskGroup(of: (Int, SpeedProbeMetrics).self) { group in
            for (idx, body) in concurrentPayloads.enumerated() {
                let req = makeUploadRequest(url: config.endpoint.uploadProbeURL, body: body, timeout: config.requestTimeoutSeconds)
                group.addTask {
                    let metric = await probeSession.execute(
                        request: req,
                        payloadBytes: body.count,
                        label: "并发 #\(idx + 1) (300KB)",
                        estimatedTokensLabel: "~80K token"
                    )
                    return (idx, metric)
                }
            }
            var indexed: [(Int, SpeedProbeMetrics)] = []
            for await item in group {
                indexed.append(item)
            }
            return indexed.sorted { $0.0 < $1.0 }.map(\.1)
        }
        let concWall = max(0.01, Date().timeIntervalSince(concStart))
        try Task.checkCancellation()

        let succeededProbes = concProbes.filter(\.succeeded)
        let sortedWarm = succeededProbes.map(\.warmTransferSeconds).sorted()
        let minSec = sortedWarm.first ?? 0
        let maxSec = sortedWarm.last ?? (concProbes.map(\.totalSeconds).max() ?? config.requestTimeoutSeconds)
        let medianSec: Double
        if sortedWarm.isEmpty {
            medianSec = 0
        } else if sortedWarm.count % 2 == 1 {
            medianSec = sortedWarm[sortedWarm.count / 2]
        } else {
            medianSec = (sortedWarm[sortedWarm.count / 2 - 1] + sortedWarm[sortedWarm.count / 2]) / 2.0
        }
        let totalSuccBytes = succeededProbes.reduce(0) { $0 + $1.payloadBytes }
        let aggKBps = (Double(totalSuccBytes) / 1024.0) / concWall

        let burst = ConcurrencyBurstResult(
            concurrency: concurrentPayloads.count,
            payloadBytesEach: concurrentPayloads.first?.count ?? 307_200,
            succeededCount: succeededProbes.count,
            failedCount: concProbes.count - succeededProbes.count,
            minSeconds: minSec,
            medianSeconds: medianSec,
            maxSeconds: maxSec,
            wallSeconds: concWall,
            aggregateThroughputKBps: aggKBps,
            probes: concProbes
        )

        // Step D: 下行非阻塞验证（512KB）
        var downlink: SpeedProbeMetrics? = nil
        if config.includeDownlinkCheck {
            onProgress(SpeedTestProgressSnapshot(
                stage: .downlinkCheck,
                roundIndex: roundIndex,
                totalRounds: totalRounds,
                fractionCompleted: baseProgress + spanProgress * 0.90,
                statusMessage: "\(roundPrefix)正在验证 512KB 下行流畅度（模拟流式代码吐字）…",
                partialEnvironment: environment,
                partialCold: cold,
                partialUpload150KB: up150,
                partialUpload500KB: up500,
                partialUpload1500KB: up1500,
                partialConcurrency: burst
            ))

            var downReq = URLRequest(url: URL(string: "https://speed.cloudflare.com/__down?bytes=524288")!)
            downReq.httpMethod = "GET"
            downReq.timeoutInterval = config.requestTimeoutSeconds
            downReq.setValue("AntigravityView-SpeedTest/1.0", forHTTPHeaderField: "User-Agent")
            downlink = await probeSession.execute(request: downReq, payloadBytes: 524_288, label: "512KB 下行验证", isDownload: true)
            try Task.checkCancellation()
        }

        // 计算单轮综合体感耗时分
        let coldMetric = cold.succeeded ? (cold.handshakeSeconds > 0 ? cold.handshakeSeconds : cold.totalSeconds) : config.requestTimeoutSeconds
        let u500Metric = up500.succeeded ? up500.warmTransferSeconds : config.requestTimeoutSeconds
        let u1500Metric = up1500.succeeded ? up1500.warmTransferSeconds : config.requestTimeoutSeconds
        let concMaxMetric = burst.failedCount == 0 ? burst.maxSeconds : config.requestTimeoutSeconds

        let roundScore = GeminiSpeedTestScorer.computeRoundScore(
            coldHandshakeSeconds: coldMetric,
            warm500KBSeconds: u500Metric,
            warm1500KBSeconds: u1500Metric,
            concurrencyMaxSeconds: concMaxMetric
        )

        return SpeedTestRoundResult(
            roundIndex: roundIndex,
            coldHandshake: cold,
            upload150KB: up150,
            upload500KB: up500,
            upload1500KB: up1500,
            concurrencyBurst: burst,
            downlinkCheck: downlink,
            roundScore: roundScore
        )
    }

    private func makeUploadRequest(url: URL, body: Data, timeout: Double) -> URLRequest {
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.timeoutInterval = timeout
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        req.setValue("AntigravityView-SpeedTest/1.0", forHTTPHeaderField: "User-Agent")
        return req
    }

    // MARK: - URLSession Configuration Builder

    public static func makeSessionConfiguration(
        for config: GeminiSpeedTestConfig,
        timeout: TimeInterval,
        maxConnectionsPerHost: Int
    ) -> URLSessionConfiguration {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = timeout
        cfg.timeoutIntervalForResource = max(timeout + 5, timeout * 1.5)
        cfg.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        cfg.urlCache = nil
        cfg.httpCookieStorage = nil
        cfg.httpShouldSetCookies = false
        cfg.httpMaximumConnectionsPerHost = maxConnectionsPerHost
        cfg.waitsForConnectivity = false

        switch config.networkMode {
        case .systemProxy:
            // 不覆盖 connectionProxyDictionary，完整遵循 macOS 系统代理设置
            break
        case .direct:
            cfg.connectionProxyDictionary = [:]
        case .customProxy:
            if let dict = parseCustomProxyDictionary(config.customProxyURL) {
                cfg.connectionProxyDictionary = dict
            }
        }
        return cfg
    }

    public static func parseCustomProxyDictionary(_ raw: String) -> [AnyHashable: Any]? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let normalized = trimmed.contains("://") ? trimmed : "http://\(trimmed)"
        guard let comps = URLComponents(string: normalized),
              let host = comps.host, !host.isEmpty,
              let port = comps.port, port > 0 else {
            return nil
        }
        let scheme = (comps.scheme ?? "http").lowercased()
        if scheme.hasPrefix("socks") {
            return [
                kCFNetworkProxiesSOCKSEnable as String: 1,
                kCFNetworkProxiesSOCKSProxy as String: host,
                kCFNetworkProxiesSOCKSPort as String: port
            ]
        }
        return [
            kCFNetworkProxiesHTTPEnable as String: 1,
            kCFNetworkProxiesHTTPProxy as String: host,
            kCFNetworkProxiesHTTPPort as String: port,
            kCFNetworkProxiesHTTPSEnable as String: 1,
            kCFNetworkProxiesHTTPSProxy as String: host,
            kCFNetworkProxiesHTTPSPort as String: port
        ]
    }

    // MARK: - Lightweight Process Capture (Pipe-Deadlock Safe)

    private static func runFastCapture(_ executable: String, arguments: [String], timeoutSeconds: TimeInterval) -> String? {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: executable)
        proc.arguments = arguments
        let pipe = Pipe()
        proc.standardOutput = pipe
        proc.standardError = FileHandle.nullDevice
        do {
            try proc.run()
        } catch {
            return nil
        }
        try? pipe.fileHandleForWriting.close()

        let box = LockedDataBuffer()
        let readGroup = DispatchGroup()
        readGroup.enter()
        DispatchQueue.global(qos: .utility).async {
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            box.set(data)
            readGroup.leave()
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.02)
        }
        if proc.isRunning {
            proc.terminate()
            return nil
        }
        _ = readGroup.wait(timeout: .now() + 1.0)
        return String(data: box.get(), encoding: .utf8)
    }
}

// MARK: - Internal Metric-Collecting URLSession Wrapper

private final class LockedDataBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private var data = Data()
    func set(_ d: Data) { lock.lock(); data = d; lock.unlock() }
    func get() -> Data { lock.lock(); defer { lock.unlock() }; return data }
}

private final class LockedIntBox: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Int = 0
    func set(_ v: Int) { lock.lock(); value = v; lock.unlock() }
    func get() -> Int { lock.lock(); defer { lock.unlock() }; return value }
}

private final class SpeedProbeDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [Int: URLSessionTaskTransactionMetrics] = [:]

    func urlSession(_ session: URLSession, task: URLSessionTask, didFinishCollecting metrics: URLSessionTaskMetrics) {
        if let tx = metrics.transactionMetrics.last {
            lock.lock()
            storage[task.taskIdentifier] = tx
            lock.unlock()
        }
    }

    func consumeMetrics(for taskIdentifier: Int) -> URLSessionTaskTransactionMetrics? {
        lock.lock()
        defer { lock.unlock() }
        return storage.removeValue(forKey: taskIdentifier)
    }
}

private final class SpeedProbeSession: @unchecked Sendable {
    private let delegate = SpeedProbeDelegate()
    private let session: URLSession

    init(configuration: URLSessionConfiguration) {
        self.session = URLSession(configuration: configuration, delegate: delegate, delegateQueue: nil)
    }

    func invalidate() {
        session.finishTasksAndInvalidate()
    }

    func execute(
        request: URLRequest,
        payloadBytes: Int,
        label: String,
        estimatedTokensLabel: String? = nil,
        isDownload: Bool = false
    ) async -> SpeedProbeMetrics {
        let start = Date()
        do {
            let (data, response, taskId) = try await performDataTask(for: request)
            let wallTotal = max(0.001, Date().timeIntervalSince(start))
            let http = response as? HTTPURLResponse
            let status = http?.statusCode
            let tx = delegate.consumeMetrics(for: taskId)

            let reused = tx?.isReusedConnection ?? false
            let proto = tx?.networkProtocolName

            let dns: Double
            let tcp: Double
            let tls: Double
            let handshake: Double
            if let tx, !reused {
                dns = interval(tx.domainLookupStartDate, tx.domainLookupEndDate)
                let connectEnd = tx.secureConnectionStartDate ?? tx.connectEndDate
                tcp = interval(tx.connectStartDate, connectEnd)
                tls = interval(tx.secureConnectionStartDate, tx.secureConnectionEndDate)
                let hsStart = tx.domainLookupStartDate ?? tx.connectStartDate
                let hsEnd = tx.connectEndDate ?? tx.secureConnectionEndDate
                handshake = max(dns + tcp + tls, interval(hsStart, hsEnd))
            } else {
                dns = 0; tcp = 0; tls = 0; handshake = 0
            }

            let warmTransfer: Double
            let effectiveBytes: Int
            if isDownload {
                effectiveBytes = max(data.count, 0)
                if let tx, let rs = tx.responseStartDate, let re = tx.responseEndDate {
                    warmTransfer = max(0.005, re.timeIntervalSince(rs))
                } else {
                    warmTransfer = max(0.005, wallTotal - handshake)
                }
            } else {
                effectiveBytes = payloadBytes
                if let tx, let reqStart = tx.requestStartDate, let respStart = tx.responseStartDate {
                    warmTransfer = max(0.005, respStart.timeIntervalSince(reqStart))
                } else if let tx, let reqStart = tx.requestStartDate, let reqEnd = tx.requestEndDate {
                    warmTransfer = max(0.005, reqEnd.timeIntervalSince(reqStart))
                } else {
                    warmTransfer = max(0.005, wallTotal - handshake)
                }
            }

            let throughputKBps = effectiveBytes > 0 ? (Double(effectiveBytes) / 1024.0) / warmTransfer : 0

            // 判定是否网络送达成功：
            // - 下载测速要求 2xx 且收到 >= 50% 目标字节
            // - Gemini API 无鉴权探针只要收到 200-499（非 407 代理认证失败）即说明完整送达上游
            let succeeded: Bool
            var errorMsg: String? = nil
            if let status {
                if status == 407 {
                    succeeded = false
                    errorMsg = "代理认证失败 (HTTP 407)"
                } else if isDownload {
                    succeeded = (200..<300).contains(status) && data.count >= payloadBytes / 2
                    if !succeeded {
                        errorMsg = "HTTP \(status)（收到 \(data.count) B）"
                    }
                } else {
                    succeeded = (200..<500).contains(status)
                    if !succeeded {
                        errorMsg = "上游服务端异常 (HTTP \(status))"
                    }
                }
            } else {
                succeeded = false
                errorMsg = "未收到有效 HTTP 响应"
            }

            return SpeedProbeMetrics(
                label: label,
                payloadBytes: effectiveBytes,
                estimatedTokensLabel: estimatedTokensLabel,
                succeeded: succeeded,
                timedOut: false,
                httpStatus: status,
                protocolName: proto,
                reusedConnection: reused,
                dnsSeconds: dns,
                tcpSeconds: tcp,
                tlsSeconds: tls,
                handshakeSeconds: handshake,
                warmTransferSeconds: warmTransfer,
                totalSeconds: wallTotal,
                pureThroughputKBps: throughputKBps,
                errorMessage: errorMsg
            )
        } catch {
            let wallTotal = max(0.001, Date().timeIntervalSince(start))
            let nsErr = error as NSError
            let timedOut = nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorTimedOut
            return SpeedProbeMetrics(
                label: label,
                payloadBytes: payloadBytes,
                estimatedTokensLabel: estimatedTokensLabel,
                succeeded: false,
                timedOut: timedOut,
                totalSeconds: wallTotal,
                errorMessage: timedOut ? "请求超时 (\(String(format: "%.1fs", wallTotal)))" : error.localizedDescription
            )
        }
    }

    private func performDataTask(for request: URLRequest) async throws -> (Data, URLResponse, Int) {
        let taskHolder = TaskCancellationHolder()
        let taskIdBox = LockedIntBox()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let task = session.dataTask(with: request) { data, response, error in
                    let tid = taskIdBox.get()
                    if let error {
                        continuation.resume(throwing: error)
                    } else if let response {
                        continuation.resume(returning: (data ?? Data(), response, tid))
                    } else {
                        continuation.resume(throwing: URLError(.badServerResponse))
                    }
                }
                taskIdBox.set(task.taskIdentifier)
                taskHolder.set(task)
                task.resume()
            }
        } onCancel: {
            taskHolder.cancel()
        }
    }

    private func interval(_ start: Date?, _ end: Date?) -> Double {
        guard let start, let end else { return 0 }
        return max(0, end.timeIntervalSince(start))
    }
}

private final class TaskCancellationHolder: @unchecked Sendable {
    private let lock = NSLock()
    private var task: URLSessionTask?
    private var cancelled = false

    func set(_ task: URLSessionTask) {
        lock.lock()
        self.task = task
        let shouldCancel = cancelled
        lock.unlock()
        if shouldCancel { task.cancel() }
    }

    func cancel() {
        lock.lock()
        cancelled = true
        let t = task
        lock.unlock()
        t?.cancel()
    }
}
