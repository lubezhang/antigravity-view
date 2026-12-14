import Foundation

// MARK: - Speed Test Target & Configuration

/// Gemini / Antigravity 模型服务测速目标端点。
public enum GeminiSpeedTestEndpoint: String, CaseIterable, Codable, Identifiable, Sendable {
    case dailyCloudCode = "daily_cloudcode"
    case prodCloudCode = "prod_cloudcode"
    case generativeLanguage = "generativelanguage"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .dailyCloudCode: return "Antigravity 主力 (daily)"
        case .prodCloudCode: return "Cloud Code 正式 (prod)"
        case .generativeLanguage: return "Gemini API 官方"
        }
    }

    public var host: String {
        switch self {
        case .dailyCloudCode: return "daily-cloudcode-pa.googleapis.com"
        case .prodCloudCode: return "cloudcode-pa.googleapis.com"
        case .generativeLanguage: return "generativelanguage.googleapis.com"
        }
    }

    /// 冷建连预热 GET URL。
    public var warmupURL: URL {
        switch self {
        case .dailyCloudCode:
            return URL(string: "https://daily-cloudcode-pa.googleapis.com/")!
        case .prodCloudCode:
            return URL(string: "https://cloudcode-pa.googleapis.com/")!
        case .generativeLanguage:
            return URL(string: "https://generativelanguage.googleapis.com/v1beta/models")!
        }
    }

    /// 零消耗大上下文上行 POST 探测端点（服务端收完整请求体后返回 401/403/400，不扣模型配额）。
    public var uploadProbeURL: URL {
        switch self {
        case .dailyCloudCode:
            return URL(string: "https://daily-cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse")!
        case .prodCloudCode:
            return URL(string: "https://cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse")!
        case .generativeLanguage:
            return URL(string: "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse")!
        }
    }

    public var descriptionText: String {
        switch self {
        case .dailyCloudCode: return "Antigravity Desktop / IDE 默认推理与安全审核域名"
        case .prodCloudCode: return "GCP ToS 企业/正式项目主力推理域名"
        case .generativeLanguage: return "Google AI Studio / Gemini SDK 直连推理域名"
        }
    }
}

/// 测速网络代理模式。
public enum SpeedTestNetworkMode: String, CaseIterable, Codable, Identifiable, Sendable {
    case systemProxy = "system_proxy"
    case customProxy = "custom_proxy"
    case direct = "direct"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .systemProxy: return "系统代理"
        case .customProxy: return "自定义代理"
        case .direct: return "直连"
        }
    }
}

/// 测速配置参数。
public struct GeminiSpeedTestConfig: Codable, Sendable, Equatable {
    public var endpoint: GeminiSpeedTestEndpoint
    public var networkMode: SpeedTestNetworkMode
    public var customProxyURL: String
    public var expectedExitIP: String
    public var routeLabel: String
    public var stabilityDoubleRound: Bool
    public var includeDownlinkCheck: Bool
    public var requestTimeoutSeconds: Double

    public init(
        endpoint: GeminiSpeedTestEndpoint = .dailyCloudCode,
        networkMode: SpeedTestNetworkMode = .systemProxy,
        customProxyURL: String = "",
        expectedExitIP: String = "",
        routeLabel: String = "",
        stabilityDoubleRound: Bool = false,
        includeDownlinkCheck: Bool = true,
        requestTimeoutSeconds: Double = 15.0
    ) {
        self.endpoint = endpoint
        self.networkMode = networkMode
        self.customProxyURL = customProxyURL
        self.expectedExitIP = expectedExitIP
        self.routeLabel = routeLabel
        self.stabilityDoubleRound = stabilityDoubleRound
        self.includeDownlinkCheck = includeDownlinkCheck
        self.requestTimeoutSeconds = requestTimeoutSeconds
    }
}

// MARK: - Layer 1: Environment & Exit IP Gate

public struct ProxyProcessHealth: Codable, Sendable, Equatable {
    public var processName: String
    public var pid: Int32
    public var cpuPercent: Double
    public var memoryPercent: Double

    public init(processName: String, pid: Int32, cpuPercent: Double, memoryPercent: Double) {
        self.processName = processName
        self.pid = pid
        self.cpuPercent = cpuPercent
        self.memoryPercent = memoryPercent
    }
}

public enum ExitIPStatus: String, Codable, Sendable, Equatable {
    case pass
    case warningDualStack
    case failDrift
    case failDualStackLeak
    case failUnreachable

    public var label: String {
        switch self {
        case .pass: return "单栈零漂移"
        case .warningDualStack: return "检测到双栈 IPv6"
        case .failDrift: return "出口 IP 漂移"
        case .failDualStackLeak: return "双栈泄漏"
        case .failUnreachable: return "出口探测失败"
        }
    }

    public var isHardFailure: Bool {
        switch self {
        case .failDrift, .failDualStackLeak, .failUnreachable:
            return true
        case .pass, .warningDualStack:
            return false
        }
    }
}

public struct EnvironmentGateResult: Codable, Sendable, Equatable {
    public var detectedSystemProxy: String?
    public var effectiveNetworkSummary: String
    public var proxyProcesses: [ProxyProcessHealth]
    public var highCpuWarning: Bool
    public var ipv4Samples: [String]
    public var dualStackSamples: [String]
    public var primaryExitIP: String?
    public var expectedExitIP: String?
    public var ipStatus: ExitIPStatus
    public var ipDetail: String

    public init(
        detectedSystemProxy: String? = nil,
        effectiveNetworkSummary: String = "直连",
        proxyProcesses: [ProxyProcessHealth] = [],
        highCpuWarning: Bool = false,
        ipv4Samples: [String] = [],
        dualStackSamples: [String] = [],
        primaryExitIP: String? = nil,
        expectedExitIP: String? = nil,
        ipStatus: ExitIPStatus = .pass,
        ipDetail: String = ""
    ) {
        self.detectedSystemProxy = detectedSystemProxy
        self.effectiveNetworkSummary = effectiveNetworkSummary
        self.proxyProcesses = proxyProcesses
        self.highCpuWarning = highCpuWarning
        self.ipv4Samples = ipv4Samples
        self.dualStackSamples = dualStackSamples
        self.primaryExitIP = primaryExitIP
        self.expectedExitIP = expectedExitIP
        self.ipStatus = ipStatus
        self.ipDetail = ipDetail
    }
}

// MARK: - Layer 2: HTTP/2 Warm Connection, Context Upload & Concurrency

/// 单次网络请求的精确分段耗时指标（单位：秒）。
public struct SpeedProbeMetrics: Codable, Sendable, Equatable {
    public var label: String
    public var payloadBytes: Int
    public var estimatedTokensLabel: String?
    public var succeeded: Bool
    public var timedOut: Bool
    public var httpStatus: Int?
    public var protocolName: String?
    public var reusedConnection: Bool
    public var dnsSeconds: Double
    public var tcpSeconds: Double
    public var tlsSeconds: Double
    /// 冷握手总计（DNS + TCP + TLS）。
    public var handshakeSeconds: Double
    /// 扣除握手后的纯传输 + 服务端首字节耗时（大包上行核心体验指标）。
    public var warmTransferSeconds: Double
    /// 端到端总耗时。
    public var totalSeconds: Double
    /// 扣除握手后的纯有效传输速率（KB/s）。
    public var pureThroughputKBps: Double
    public var errorMessage: String?

    public init(
        label: String,
        payloadBytes: Int,
        estimatedTokensLabel: String? = nil,
        succeeded: Bool,
        timedOut: Bool = false,
        httpStatus: Int? = nil,
        protocolName: String? = nil,
        reusedConnection: Bool = false,
        dnsSeconds: Double = 0,
        tcpSeconds: Double = 0,
        tlsSeconds: Double = 0,
        handshakeSeconds: Double = 0,
        warmTransferSeconds: Double = 0,
        totalSeconds: Double = 0,
        pureThroughputKBps: Double = 0,
        errorMessage: String? = nil
    ) {
        self.label = label
        self.payloadBytes = payloadBytes
        self.estimatedTokensLabel = estimatedTokensLabel
        self.succeeded = succeeded
        self.timedOut = timedOut
        self.httpStatus = httpStatus
        self.protocolName = protocolName
        self.reusedConnection = reusedConnection
        self.dnsSeconds = dnsSeconds
        self.tcpSeconds = tcpSeconds
        self.tlsSeconds = tlsSeconds
        self.handshakeSeconds = handshakeSeconds
        self.warmTransferSeconds = warmTransferSeconds
        self.totalSeconds = totalSeconds
        self.pureThroughputKBps = pureThroughputKBps
        self.errorMessage = errorMessage
    }
}

/// 并发多智能体压测汇总（如 4 × 300KB 同时上行）。
public struct ConcurrencyBurstResult: Codable, Sendable, Equatable {
    public var concurrency: Int
    public var payloadBytesEach: Int
    public var succeededCount: Int
    public var failedCount: Int
    public var minSeconds: Double
    public var medianSeconds: Double
    public var maxSeconds: Double
    public var wallSeconds: Double
    public var aggregateThroughputKBps: Double
    public var probes: [SpeedProbeMetrics]

    public init(
        concurrency: Int = 4,
        payloadBytesEach: Int = 307_200,
        succeededCount: Int = 0,
        failedCount: Int = 0,
        minSeconds: Double = 0,
        medianSeconds: Double = 0,
        maxSeconds: Double = 0,
        wallSeconds: Double = 0,
        aggregateThroughputKBps: Double = 0,
        probes: [SpeedProbeMetrics] = []
    ) {
        self.concurrency = concurrency
        self.payloadBytesEach = payloadBytesEach
        self.succeededCount = succeededCount
        self.failedCount = failedCount
        self.minSeconds = minSeconds
        self.medianSeconds = medianSeconds
        self.maxSeconds = maxSeconds
        self.wallSeconds = wallSeconds
        self.aggregateThroughputKBps = aggregateThroughputKBps
        self.probes = probes
    }
}

/// 单轮核心测速结果（冷建连 + 150KB/500KB/1.5MB 热连接上行 + 4×300KB 并发 + 下行验证）。
public struct SpeedTestRoundResult: Codable, Sendable, Equatable {
    public var roundIndex: Int
    public var coldHandshake: SpeedProbeMetrics
    public var upload150KB: SpeedProbeMetrics
    public var upload500KB: SpeedProbeMetrics
    public var upload1500KB: SpeedProbeMetrics
    public var concurrencyBurst: ConcurrencyBurstResult
    public var downlinkCheck: SpeedProbeMetrics?
    /// 单轮大模型综合体感耗时分（秒，越低越好）。
    public var roundScore: Double

    public init(
        roundIndex: Int,
        coldHandshake: SpeedProbeMetrics,
        upload150KB: SpeedProbeMetrics,
        upload500KB: SpeedProbeMetrics,
        upload1500KB: SpeedProbeMetrics,
        concurrencyBurst: ConcurrencyBurstResult,
        downlinkCheck: SpeedProbeMetrics? = nil,
        roundScore: Double = 0
    ) {
        self.roundIndex = roundIndex
        self.coldHandshake = coldHandshake
        self.upload150KB = upload150KB
        self.upload500KB = upload500KB
        self.upload1500KB = upload1500KB
        self.concurrencyBurst = concurrencyBurst
        self.downlinkCheck = downlinkCheck
        self.roundScore = roundScore
    }
}

// MARK: - Layer 3: Long Thinking Idle Keep-Alive Probe

public enum IdleKeepAliveMode: String, Codable, Sendable, Equatable {
    case http2PoolReuse = "h2_pool_reuse"
    case customDelayedEndpoint = "custom_delayed_endpoint"
}

public struct IdleKeepAliveResult: Codable, Sendable, Equatable {
    public var mode: IdleKeepAliveMode
    public var targetDescription: String
    public var idleDurationSeconds: Int
    public var survived: Bool
    public var reusedConnection: Bool
    public var probeLatencySeconds: Double
    public var httpStatus: Int?
    public var detail: String
    public var testedAt: Int64

    public init(
        mode: IdleKeepAliveMode,
        targetDescription: String,
        idleDurationSeconds: Int,
        survived: Bool,
        reusedConnection: Bool,
        probeLatencySeconds: Double,
        httpStatus: Int? = nil,
        detail: String,
        testedAt: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.mode = mode
        self.targetDescription = targetDescription
        self.idleDurationSeconds = idleDurationSeconds
        self.survived = survived
        self.reusedConnection = reusedConnection
        self.probeLatencySeconds = probeLatencySeconds
        self.httpStatus = httpStatus
        self.detail = detail
        self.testedAt = testedAt
    }
}

// MARK: - Final Report & Rating

public enum SpeedTestGrade: String, Codable, Sendable, Equatable {
    case S
    case A
    case B
    case C
    case F

    public var title: String {
        switch self {
        case .S: return "极速流畅"
        case .A: return "良好可用"
        case .B: return "轻度偏慢"
        case .C: return "明显卡顿"
        case .F: return "未达红线"
        }
    }
}

public struct GeminiSpeedTestReport: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var createdAt: Int64
    public var durationSeconds: Double
    public var config: GeminiSpeedTestConfig
    public var environment: EnvironmentGateResult
    public var rounds: [SpeedTestRoundResult]
    public var redLineViolations: [String]
    public var warnings: [String]
    /// 最终综合体感耗时分（秒，越低越好；含双轮方差惩罚）。
    public var finalScore: Double
    /// 稳定度抖动（双轮时为 |r1 - r2|）。
    public var stabilityVariance: Double?
    public var grade: SpeedTestGrade
    public var diagnosisSummary: String
    public var recommendations: [String]

    public var primaryRound: SpeedTestRoundResult? { rounds.last }

    public init(
        id: String = UUID().uuidString,
        createdAt: Int64 = Int64(Date().timeIntervalSince1970),
        durationSeconds: Double,
        config: GeminiSpeedTestConfig,
        environment: EnvironmentGateResult,
        rounds: [SpeedTestRoundResult],
        redLineViolations: [String],
        warnings: [String],
        finalScore: Double,
        stabilityVariance: Double? = nil,
        grade: SpeedTestGrade,
        diagnosisSummary: String,
        recommendations: [String]
    ) {
        self.id = id
        self.createdAt = createdAt
        self.durationSeconds = durationSeconds
        self.config = config
        self.environment = environment
        self.rounds = rounds
        self.redLineViolations = redLineViolations
        self.warnings = warnings
        self.finalScore = finalScore
        self.stabilityVariance = stabilityVariance
        self.grade = grade
        self.diagnosisSummary = diagnosisSummary
        self.recommendations = recommendations
    }
}

// MARK: - Live Progress Event

public enum SpeedTestStage: String, CaseIterable, Sendable, Identifiable {
    case environmentGate
    case coldHandshake
    case warmUpload150KB
    case warmUpload500KB
    case warmUpload1500KB
    case concurrencyBurst
    case downlinkCheck
    case scoring

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .environmentGate: return "环境与出口 IP 门禁"
        case .coldHandshake: return "冷启动 TLS 握手"
        case .warmUpload150KB: return "热连接 150KB 上行"
        case .warmUpload500KB: return "热连接 500KB 上行"
        case .warmUpload1500KB: return "热连接 1.5MB 上行"
        case .concurrencyBurst: return "4×300KB 多智能体并发"
        case .downlinkCheck: return "SSE 下行流畅度"
        case .scoring: return "综合评分与诊断"
        }
    }
}

public struct SpeedTestProgressSnapshot: Sendable {
    public var stage: SpeedTestStage
    public var roundIndex: Int
    public var totalRounds: Int
    public var fractionCompleted: Double
    public var statusMessage: String
    public var partialEnvironment: EnvironmentGateResult?
    public var partialCold: SpeedProbeMetrics?
    public var partialUpload150KB: SpeedProbeMetrics?
    public var partialUpload500KB: SpeedProbeMetrics?
    public var partialUpload1500KB: SpeedProbeMetrics?
    public var partialConcurrency: ConcurrencyBurstResult?
    public var partialDownlink: SpeedProbeMetrics?

    public init(
        stage: SpeedTestStage,
        roundIndex: Int,
        totalRounds: Int,
        fractionCompleted: Double,
        statusMessage: String,
        partialEnvironment: EnvironmentGateResult? = nil,
        partialCold: SpeedProbeMetrics? = nil,
        partialUpload150KB: SpeedProbeMetrics? = nil,
        partialUpload500KB: SpeedProbeMetrics? = nil,
        partialUpload1500KB: SpeedProbeMetrics? = nil,
        partialConcurrency: ConcurrencyBurstResult? = nil,
        partialDownlink: SpeedProbeMetrics? = nil
    ) {
        self.stage = stage
        self.roundIndex = roundIndex
        self.totalRounds = totalRounds
        self.fractionCompleted = fractionCompleted
        self.statusMessage = statusMessage
        self.partialEnvironment = partialEnvironment
        self.partialCold = partialCold
        self.partialUpload150KB = partialUpload150KB
        self.partialUpload500KB = partialUpload500KB
        self.partialUpload1500KB = partialUpload1500KB
        self.partialConcurrency = partialConcurrency
        self.partialDownlink = partialDownlink
    }
}

// MARK: - Scoring Engine & Payload Builder

/// 大模型专用测速评分引擎（一票否决红线 + 加权体感分 + 双轮抖动惩罚）。
public enum GeminiSpeedTestScorer {
    /// 计算单轮综合体感耗时分（单位：秒，越低越好）：
    /// score = 0.15 * t_cold_tls + 0.35 * t_warm_500kb + 0.30 * (t_warm_1.5mb / 3.0) + 0.20 * (t_conc_max / 2.0)
    public static func computeRoundScore(
        coldHandshakeSeconds: Double,
        warm500KBSeconds: Double,
        warm1500KBSeconds: Double,
        concurrencyMaxSeconds: Double
    ) -> Double {
        let cold = max(0, coldHandshakeSeconds)
        let u500 = max(0, warm500KBSeconds)
        let u1500 = max(0, warm1500KBSeconds)
        let concMax = max(0, concurrencyMaxSeconds)
        return 0.15 * cold
            + 0.35 * u500
            + 0.30 * (u1500 / 3.0)
            + 0.20 * (concMax / 2.0)
    }

    /// 评估整份测速报告：判定红线、计算双轮稳定性惩罚分、生成评级与诊断建议。
    public static func evaluate(
        config: GeminiSpeedTestConfig,
        environment: EnvironmentGateResult,
        rounds: [SpeedTestRoundResult],
        durationSeconds: Double
    ) -> GeminiSpeedTestReport {
        var violations: [String] = []
        var warnings: [String] = []
        var recommendations: [String] = []

        // 1. 红线一：出口 IP 漂移 / 双栈泄漏
        switch environment.ipStatus {
        case .failDrift:
            violations.append("出口 IP 漂移：\(environment.ipDetail)")
            recommendations.append("检查代理规则或关闭负载均衡，锁定唯一固定出口 IP 以防风控与 429。")
        case .failDualStackLeak:
            violations.append("双栈泄漏：\(environment.ipDetail)")
            recommendations.append("在代理配置中禁用 IPv6 出口或固定单栈路由，防止 IPv4/IPv6 归属地漂移。")
        case .failUnreachable:
            violations.append("出口 IP 探测不可达：\(environment.ipDetail)")
            recommendations.append("确认当前代理端口正常监听且网络可连通外网。")
        case .warningDualStack:
            warnings.append("检测到 IPv6 双栈地址（\(environment.ipDetail)），建议尽量保持单栈出口。")
        case .pass:
            break
        }

        if environment.highCpuWarning {
            warnings.append("本机代理内核 CPU 占用偏高（≥ 15%），可能存在异常连接或带宽抢占。")
            recommendations.append("检查代理面板是否存在长期占满带宽的僵尸连接或异常 UDP 流量。")
        }

        // 2. 红线二 & 三：大包上传超时 & 并发丢包/断连
        for r in rounds {
            if !r.upload500KB.succeeded {
                violations.append("第 \(r.roundIndex) 轮 500KB 上行失败（\(r.upload500KB.timedOut ? "超时" : (r.upload500KB.errorMessage ?? "错误"))）")
            }
            if !r.upload1500KB.succeeded {
                violations.append("第 \(r.roundIndex) 轮 1.5MB 大上下文上行失败（\(r.upload1500KB.timedOut ? "超时" : (r.upload1500KB.errorMessage ?? "错误"))）")
            }
            if r.concurrencyBurst.failedCount > 0 {
                violations.append("第 \(r.roundIndex) 轮 4×300KB 并发存在 \(r.concurrencyBurst.failedCount) 路失败/断连")
            }
        }

        // 3. 综合评分与双轮稳定性修正
        let roundScores = rounds.map(\.roundScore)
        let finalScore: Double
        let variance: Double?
        if roundScores.count >= 2 {
            let s1 = roundScores[0]
            let s2 = roundScores[1]
            let diff = abs(s1 - s2)
            finalScore = (s1 + s2) / 2.0 + 0.5 * diff
            variance = diff
            if diff > 1.2 {
                warnings.append(String(format: "两轮测速抖动较大（Δ %.2fs），线路存在明显波动。", diff))
            }
        } else {
            finalScore = roundScores.first ?? 99.0
            variance = nil
        }

        // 4. 细分性能告警与建议（基于最后一轮数据）
        if let latest = rounds.last {
            if latest.coldHandshake.totalSeconds > 2.5 {
                warnings.append(String(format: "冷启动握手偏慢（%.2fs），首轮建连略有延迟。", latest.coldHandshake.totalSeconds))
            }
            if latest.upload500KB.succeeded && latest.upload500KB.warmTransferSeconds > 2.0 {
                warnings.append(String(format: "500KB（~120K token）热上行耗时 %.2fs，超过 2.0s 目标线。", latest.upload500KB.warmTransferSeconds))
                recommendations.append("更换上行更稳的中转节点，或在长会话超过 150K token 时使用 /compact 压缩上下文。")
            }
            if latest.upload1500KB.succeeded && latest.upload1500KB.warmTransferSeconds > 5.0 {
                warnings.append(String(format: "1.5MB（~350K token）大上下文上行耗时 %.2fs（纯速 %.0f KB/s），超长对话易卡顿。", latest.upload1500KB.warmTransferSeconds, latest.upload1500KB.pureThroughputKBps))
            }
            if latest.concurrencyBurst.failedCount == 0 && latest.concurrencyBurst.maxSeconds > 6.0 {
                warnings.append(String(format: "4 路并发尾延迟（Max）达 %.2fs，超过 6.0s 合格线。", latest.concurrencyBurst.maxSeconds))
                recommendations.append("多子智能体并发时上行带宽吃紧，建议减少并发数或切换更高带宽中转节点。")
            }
            if let down = latest.downlinkCheck, down.succeeded && down.pureThroughputKBps < 300 {
                warnings.append(String(format: "下行速率仅 %.0f KB/s（低于 300 KB/s），大段代码流式吐字可能卡顿。", down.pureThroughputKBps))
            }
            if !latest.upload500KB.reusedConnection && !latest.upload1500KB.reusedConnection && latest.upload500KB.succeeded {
                warnings.append("热上行阶段未检测到 HTTP/2 连接复用，可能存在代理短连接退化。")
            }
        }

        // 5. 最终评级
        let grade: SpeedTestGrade
        if !violations.isEmpty {
            grade = .F
        } else if finalScore < 1.5 {
            grade = .S
        } else if finalScore < 2.8 {
            grade = .A
        } else if finalScore < 4.5 {
            grade = .B
        } else {
            grade = .C
        }

        // 6. 诊断摘要
        let summary: String
        if !violations.isEmpty {
            summary = "触发 \(violations.count) 项大模型核心红线，当前线路不建议直接用于长上下文或高并发 Agent 任务。"
            if recommendations.isEmpty {
                recommendations.append("优先更换更稳定的中转节点（或检查链式代理 dialer-proxy），消除大包上传超时与并发断连。")
            }
        } else if let latest = rounds.last {
            switch grade {
            case .S:
                summary = String(
                    format: "线路极佳：长连接上传 1.5MB（~350K token）仅需 %.2fs（%.0f KB/s），4 路并发零丢包，可流畅支撑超长对话与多智能体并发。",
                    latest.upload1500KB.warmTransferSeconds,
                    latest.upload1500KB.pureThroughputKBps
                )
            case .A:
                summary = String(
                    format: "线路良好可用：日常 500KB（~120K token）上行 %.2fs，1.5MB 上行 %.2fs，可稳定满足常规 Coding Agent 开发。",
                    latest.upload500KB.warmTransferSeconds,
                    latest.upload1500KB.warmTransferSeconds
                )
            case .B:
                summary = String(
                    format: "整体可用但大上下文上行偏慢（1.5MB 耗时 %.2fs），建议控制单会话在 150K token 内或对比备用中转节点。",
                    latest.upload1500KB.warmTransferSeconds
                )
            case .C, .F:
                summary = String(
                    format: "上行与并发尾延迟明显偏高（综合分 %.2fs），长对话会带来显著首字等待，强烈建议更换更优线路。",
                    finalScore
                )
            }
            if recommendations.isEmpty {
                recommendations.append("当前线路表现稳健；如遇超长思考（>60s）偶发断流，可按需运行一次「长思考静默保活探测」。")
            }
        } else {
            summary = "测速未采集到完整样本。"
        }

        return GeminiSpeedTestReport(
            durationSeconds: durationSeconds,
            config: config,
            environment: environment,
            rounds: rounds,
            redLineViolations: violations,
            warnings: warnings,
            finalScore: finalScore,
            stabilityVariance: variance,
            grade: grade,
            diagnosisSummary: summary,
            recommendations: recommendations
        )
    }
}

/// 生成接近真实代码上下文熵值的合法 JSON Payload（避免全 `'a'` 触发底层压缩失真）。
public enum GeminiSpeedTestPayloadBuilder {
    private static let alphabet: [UInt8] = Array("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-./:=+()[]{};,".utf8)

    public static func makeJsonPayload(targetBytes: Int, seed: UInt64 = 0x5EED_CAFE_1234_5678) -> Data {
        let prefix = Data(#"{"contents":[{"role":"user","parts":[{"text":""#.utf8)
        let suffix = Data(#""}]}],"generationConfig":{"maxOutputTokens":1}}"#.utf8)
        let minSize = prefix.count + suffix.count
        let clampedTarget = max(minSize, targetBytes)
        let bodyLen = clampedTarget - minSize

        var data = Data()
        data.reserveCapacity(clampedTarget)
        data.append(prefix)

        // Xorshift64* 确定性高熵字符填充（无引号/反斜杠，确保 JSON 100% 合法）
        var state = seed == 0 ? 0x9E37_79B9_7F4A_7C15 : seed
        var chunk = [UInt8](repeating: 0, count: min(bodyLen, 4096))
        var remaining = bodyLen
        let count = alphabet.count

        while remaining > 0 {
            let n = min(remaining, chunk.count)
            for i in 0..<n {
                state ^= state >> 12
                state ^= state << 25
                state ^= state >> 27
                let v = state &* 0x2545_F491_4F6C_DD1D
                // 偶尔插入空格模拟真实代码 token 分隔
                if (v & 0x0F) == 0 {
                    chunk[i] = 0x20
                } else {
                    chunk[i] = alphabet[Int(v % UInt64(count))]
                }
            }
            data.append(contentsOf: chunk[0..<n])
            remaining -= n
        }

        data.append(suffix)
        return data
    }
}
