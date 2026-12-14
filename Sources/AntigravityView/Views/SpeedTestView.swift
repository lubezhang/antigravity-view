import AntigravityCore
import AntigravityServices
import AppKit
import Charts
import SwiftUI

struct SpeedTestView: View {
    @Bindable var appState: AppState

    @State private var idleDurationSeconds: Int = 65
    @State private var customKeepAliveURL: String = ""
    @State private var historySortByScore: Bool = false

    private var activeReport: GeminiSpeedTestReport? {
        appState.currentSpeedTestReport ?? appState.speedTestHistory.first
    }

    private var previousComparableReport: GeminiSpeedTestReport? {
        guard let cur = activeReport else { return nil }
        return appState.speedTestHistory.first {
            $0.id != cur.id && $0.config.endpoint == cur.config.endpoint && $0.createdAt < cur.createdAt
        } ?? appState.speedTestHistory.first { $0.id != cur.id }
    }

    private var bestHistoryId: String? {
        appState.speedTestHistory
            .filter { $0.redLineViolations.isEmpty }
            .min(by: { $0.finalScore < $1.finalScore })?.id
    }

    private var sortedHistory: [GeminiSpeedTestReport] {
        if historySortByScore {
            return appState.speedTestHistory.sorted { a, b in
                let aPass = a.redLineViolations.isEmpty
                let bPass = b.redLineViolations.isEmpty
                if aPass != bPass { return aPass }
                return a.finalScore < b.finalScore
            }
        }
        return appState.speedTestHistory
    }

    var body: some View {
        PageScaffold(
            title: "Gemini 模型测速",
            subtitle: "面向 Coding Agent 流量特征：大上下文上行、HTTP/2 长连接复用、多智能体并发与出口零漂移"
        ) {
            endpointMenu

            if appState.isRunningSpeedTest {
                PillButton(title: "停止测速", icon: "stop.fill", tint: .red) {
                    appState.cancelSpeedTest()
                }
            } else {
                PillButton(title: "开始测速", icon: "play.fill") {
                    appState.startSpeedTest()
                }
            }
        } content: {
            VStack(alignment: .leading, spacing: DS.Space.l) {
                configPanel

                if let progress = appState.speedTestProgress, appState.isRunningSpeedTest {
                    liveProgressCard(progress)
                }

                if let report = activeReport {
                    heroSummaryCard(report)
                    bentoMetricsGrid(report)
                    stageLatencyChartCard(report)
                } else if !appState.isRunningSpeedTest {
                    EmptyStateView(
                        icon: "gauge.with.dots.needle.67percent",
                        title: "尚未运行 Gemini 模型测速",
                        message: "标准测速全程零配额消耗（~12 秒）：自动校验出口 IP 零漂移，并在同一条 HTTP/2 长连接上实测 150KB / 500KB / 1.5MB 大上下文上行与 4 路并发尾延迟。",
                        actionTitle: "立即开始测速"
                    ) {
                        appState.startSpeedTest()
                    }
                    .card()
                }

                idleKeepAliveCard

                if !appState.speedTestHistory.isEmpty {
                    historyComparisonCard
                }
            }
        }
        .onAppear {
            appState.refreshDetectedSystemProxy()
        }
    }

    // MARK: - Header Endpoint Picker

    private var endpointMenu: some View {
        Menu {
            Picker("", selection: $appState.speedTestConfig.endpoint) {
                ForEach(GeminiSpeedTestEndpoint.allCases) { ep in
                    Text("\(ep.displayName) — \(ep.host)").tag(ep)
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            HStack(spacing: 6) {
                ModelFamilyGlyph(familyId: "gemini", color: Color(nsColor: .systemBlue), size: 10)
                Text(appState.speedTestConfig.endpoint.displayName)
                    .font(.system(size: 12, weight: .medium))
                    .lineLimit(1)
                Image(systemName: "chevron.down")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 10)
            .frame(height: 30)
            .background(RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous).fill(Color.cardFill))
            .overlay(RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous).strokeBorder(Color.primary.opacity(0.12), lineWidth: 1))
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(appState.speedTestConfig.endpoint.descriptionText)
    }

    // MARK: - Config Panel

    private var configPanel: some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack(spacing: 12) {
                // 网络模式
                HStack(spacing: 6) {
                    Text("网络模式")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.secondary)
                    Picker("", selection: $appState.speedTestConfig.networkMode) {
                        ForEach(SpeedTestNetworkMode.allCases) { mode in
                            Text(mode.displayName).tag(mode)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(width: 210)
                }

                if appState.speedTestConfig.networkMode == .customProxy {
                    TextField("代理地址，如 http://127.0.0.1:7897 或 socks5://127.0.0.1:7897", text: $appState.speedTestConfig.customProxyURL)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 12))
                        .frame(maxWidth: 320)
                } else {
                    HStack(spacing: 6) {
                        StatusDot(color: appState.speedTestConfig.networkMode == .direct ? .orange : (appState.detectedSystemProxy != nil ? .green : .secondary))
                        Text(networkStatusCaption)
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.surfaceWell))
                }

                Spacer(minLength: 8)

                // 线路备注
                HStack(spacing: 6) {
                    Image(systemName: "tag")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                    TextField("线路/节点备注（如 日本[CM]）", text: $appState.speedTestConfig.routeLabel)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12))
                }
                .padding(.horizontal, 9)
                .frame(width: 210, height: 28)
                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.surfaceWell))
                .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.8))
            }

            Divider()

            HStack(spacing: 14) {
                HStack(spacing: 6) {
                    Text("预期固定出口 IP")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.secondary)
                    TextField("留空仅校验不漂移", text: $appState.speedTestConfig.expectedExitIP)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12, design: .monospaced))
                        .padding(.horizontal, 8)
                        .frame(width: 155, height: 26)
                        .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Color.surfaceWell))
                        .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.8))

                    if let detectedIP = activeReport?.environment.primaryExitIP, !detectedIP.isEmpty,
                       appState.speedTestConfig.expectedExitIP != detectedIP {
                        Button("锁定当前 \(detectedIP)") {
                            appState.speedTestConfig.expectedExitIP = detectedIP
                            appState.showToast("已锁定预期固定出口 IP：\(detectedIP)")
                        }
                        .buttonStyle(.link)
                        .font(.system(size: 11.5))
                    }
                }

                Toggle("双轮稳定性校验", isOn: $appState.speedTestConfig.stabilityDoubleRound)
                    .toggleStyle(.checkbox)
                    .font(.system(size: 12))
                    .help("连续测 2 轮并叠加方差惩罚 mean(r1, r2) + 0.5×|r1 - r2|，识别抖动线路")

                Toggle("包含 512KB 下行检查", isOn: $appState.speedTestConfig.includeDownlinkCheck)
                    .toggleStyle(.checkbox)
                    .font(.system(size: 12))

                Spacer(minLength: 8)

                Text("目标：\(appState.speedTestConfig.endpoint.host)")
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
            }
        }
        .card(padding: 14)
    }

    private var networkStatusCaption: String {
        switch appState.speedTestConfig.networkMode {
        case .direct:
            return "将绕过系统代理直连目标域名"
        case .systemProxy:
            return appState.detectedSystemProxy.map { "已检测到系统代理：\($0)" } ?? "未检测到系统代理（将直连）"
        case .customProxy:
            return appState.speedTestConfig.customProxyURL
        }
    }

    // MARK: - Live Progress Card

    private func liveProgressCard(_ progress: SpeedTestProgressSnapshot) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                ProgressView()
                    .controlSize(.small)
                Text(progress.statusMessage)
                    .font(.system(size: 13, weight: .semibold))
                Spacer()
                Text("\(Int(progress.fractionCompleted * 100))%")
                    .font(.system(size: 12, weight: .semibold).monospacedDigit())
                    .foregroundStyle(Color.accentColor)
            }

            ProgressView(value: progress.fractionCompleted, total: 1.0)
                .tint(Color.accentColor)

            // 分阶段实时进度胶囊
            let visibleStages: [SpeedTestStage] = [
                .environmentGate, .coldHandshake, .warmUpload150KB,
                .warmUpload500KB, .warmUpload1500KB, .concurrencyBurst, .downlinkCheck
            ]
            let currentIdx = visibleStages.firstIndex(of: progress.stage) ?? visibleStages.count
            HStack(spacing: 6) {
                ForEach(Array(visibleStages.enumerated()), id: \.element.id) { idx, st in
                    let done = idx < currentIdx
                    let running = idx == currentIdx
                    HStack(spacing: 4) {
                        Image(systemName: done ? "checkmark.circle.fill" : (running ? "record.circle" : "circle"))
                            .font(.system(size: 10))
                            .foregroundStyle(done ? Color(nsColor: .systemGreen) : (running ? Color.accentColor : Color.secondary.opacity(0.45)))
                        Text(shortStageLabel(st))
                            .font(.system(size: 11, weight: running ? .semibold : .regular))
                            .foregroundStyle(running ? .primary : .secondary)
                            .lineLimit(1)
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(running ? Color.accentColor.opacity(0.12) : Color.surfaceWell)
                    )
                }
            }

            // 实时回传的中间数据预览
            HStack(spacing: 14) {
                if let env = progress.partialEnvironment {
                    liveChip("出口 IP", env.primaryExitIP ?? "探测失败", tint: env.ipStatus.isHardFailure ? .red : .green)
                }
                if let cold = progress.partialCold {
                    liveChip("冷握手", String(format: "%.2fs", cold.totalSeconds), tint: cold.totalSeconds < 2.5 ? .blue : .orange)
                }
                if let u150 = progress.partialUpload150KB {
                    liveChip("150KB 上行", u150.succeeded ? String(format: "%.2fs (%.0f KB/s)", u150.warmTransferSeconds, u150.pureThroughputKBps) : "失败", tint: u150.succeeded ? .green : .red)
                }
                if let u500 = progress.partialUpload500KB {
                    liveChip("500KB 上行", u500.succeeded ? String(format: "%.2fs (%.0f KB/s)", u500.warmTransferSeconds, u500.pureThroughputKBps) : "失败", tint: u500.succeeded ? .green : .red)
                }
                if let u1500 = progress.partialUpload1500KB {
                    liveChip("1.5MB 上行", u1500.succeeded ? String(format: "%.2fs (%.0f KB/s)", u1500.warmTransferSeconds, u1500.pureThroughputKBps) : "失败", tint: u1500.succeeded ? .green : .red)
                }
                if let conc = progress.partialConcurrency {
                    liveChip("4路并发 Max", conc.failedCount == 0 ? String(format: "%.2fs", conc.maxSeconds) : "\(conc.failedCount)路失败", tint: conc.failedCount == 0 ? .teal : .red)
                }
            }
        }
        .card(padding: 15, highlighted: true, tint: .accentColor)
    }

    private func shortStageLabel(_ st: SpeedTestStage) -> String {
        switch st {
        case .environmentGate: return "IP 门禁"
        case .coldHandshake: return "冷握手"
        case .warmUpload150KB: return "150KB"
        case .warmUpload500KB: return "500KB"
        case .warmUpload1500KB: return "1.5MB"
        case .concurrencyBurst: return "4路并发"
        case .downlinkCheck: return "下行验证"
        case .scoring: return "综合评分"
        }
    }

    private func liveChip(_ key: String, _ val: String, tint: Color) -> some View {
        HStack(spacing: 4) {
            Text(key).font(.system(size: 10.5)).foregroundStyle(.secondary)
            Text(val).font(.system(size: 11, weight: .semibold).monospacedDigit()).foregroundStyle(tint)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(tint.opacity(0.1)))
    }

    // MARK: - Hero Summary Card

    private func heroSummaryCard(_ report: GeminiSpeedTestReport) -> some View {
        let gradeColor = colorForGrade(report.grade)
        let latest = report.primaryRound

        return VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .top, spacing: 16) {
                // 评级徽章 + 综合体感分
                VStack(spacing: 4) {
                    Text(report.grade.rawValue)
                        .font(.system(size: 34, weight: .bold, design: .rounded))
                        .foregroundStyle(.white)
                        .frame(width: 64, height: 64)
                        .background(
                            RoundedRectangle(cornerRadius: 16, style: .continuous)
                                .fill(gradeColor.gradient)
                        )
                        .shadow(color: gradeColor.opacity(0.32), radius: 8, y: 3)

                    Text(report.grade.title)
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(gradeColor)
                }

                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        Text(String(format: "%.2fs", report.finalScore))
                            .font(.system(size: 28, weight: .bold, design: .rounded).monospacedDigit())
                        Text("大模型综合体感耗时分（越低越好）")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)

                        if let prev = previousComparableReport {
                            let delta = report.finalScore - prev.finalScore
                            let improved = delta < -0.05
                            let worse = delta > 0.05
                            let text = improved
                                ? String(format: "较上次快 %.2fs", abs(delta))
                                : (worse ? String(format: "较上次慢 %.2fs", delta) : "与上次基本持平")
                            Badge(text: text, color: improved ? .green : (worse ? .red : .secondary), icon: improved ? "arrow.down.right" : (worse ? "arrow.up.right" : "equal"))
                        }

                        if let variance = report.stabilityVariance {
                            Badge(text: String(format: "双轮抖动 Δ%.2fs", variance), color: variance < 0.8 ? .teal : .orange)
                        }

                        Spacer(minLength: 4)

                        OutlineActionButton(title: "复制报告", icon: "doc.on.doc", compact: true) {
                            copyMarkdownReport(report)
                        }
                    }

                    Text(report.diagnosisSummary)
                        .font(.system(size: 13))
                        .foregroundStyle(.primary.opacity(0.9))
                        .fixedSize(horizontal: false, vertical: true)

                    // 4 项核心红线门禁状态
                    HStack(spacing: 8) {
                        gatePill(
                            title: "出口零漂移",
                            passed: !report.environment.ipStatus.isHardFailure,
                            detail: report.environment.primaryExitIP ?? "不可达"
                        )
                        gatePill(
                            title: "500KB 上行",
                            passed: latest?.upload500KB.succeeded ?? false,
                            detail: latest?.upload500KB.succeeded == true
                                ? String(format: "%.2fs", latest!.upload500KB.warmTransferSeconds)
                                : "失败"
                        )
                        gatePill(
                            title: "1.5MB 大包",
                            passed: latest?.upload1500KB.succeeded ?? false,
                            detail: latest?.upload1500KB.succeeded == true
                                ? String(format: "%.2fs", latest!.upload1500KB.warmTransferSeconds)
                                : "失败"
                        )
                        gatePill(
                            title: "4路并发",
                            passed: (latest?.concurrencyBurst.failedCount ?? 1) == 0,
                            detail: latest.map { "\($0.concurrencyBurst.succeededCount)/\($0.concurrencyBurst.concurrency) · Max \(String(format: "%.2fs", $0.concurrencyBurst.maxSeconds))" } ?? "-"
                        )
                    }
                }
            }

            if !report.redLineViolations.isEmpty || !report.warnings.isEmpty || !report.recommendations.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(report.redLineViolations, id: \.self) { v in
                        HStack(alignment: .top, spacing: 6) {
                            Image(systemName: "xmark.octagon.fill").foregroundStyle(.red).font(.system(size: 12))
                            Text(v).font(.system(size: 12, weight: .medium)).foregroundStyle(.red)
                        }
                    }
                    ForEach(report.warnings, id: \.self) { w in
                        HStack(alignment: .top, spacing: 6) {
                            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange).font(.system(size: 11.5))
                            Text(w).font(.system(size: 12)).foregroundStyle(.secondary)
                        }
                    }
                    ForEach(report.recommendations, id: \.self) { rec in
                        HStack(alignment: .top, spacing: 6) {
                            Image(systemName: "lightbulb.fill").foregroundStyle(Color(nsColor: .systemBlue)).font(.system(size: 11.5))
                            Text(rec).font(.system(size: 12)).foregroundStyle(.secondary)
                        }
                    }
                }
                .padding(11)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
            }
        }
        .card(padding: 18, highlighted: true, tint: gradeColor)
    }

    private func gatePill(title: String, passed: Bool, detail: String) -> some View {
        HStack(spacing: 5) {
            Image(systemName: passed ? "checkmark.circle.fill" : "xmark.circle.fill")
                .font(.system(size: 10.5))
                .foregroundStyle(passed ? Color(nsColor: .systemGreen) : Color(nsColor: .systemRed))
            Text(title)
                .font(.system(size: 11, weight: .medium))
            Text(detail)
                .font(.system(size: 11, weight: .semibold).monospacedDigit())
                .foregroundStyle(passed ? .secondary : Color(nsColor: .systemRed))
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(
            RoundedRectangle(cornerRadius: 7, style: .continuous)
                .fill((passed ? Color(nsColor: .systemGreen) : Color(nsColor: .systemRed)).opacity(0.09))
        )
    }

    // MARK: - 2x2 Bento Metrics Grid

    private func bentoMetricsGrid(_ report: GeminiSpeedTestReport) -> some View {
        let latest = report.primaryRound
        return LazyVGrid(
            columns: [GridItem(.flexible(), spacing: 14, alignment: .top), GridItem(.flexible(), spacing: 14, alignment: .top)],
            spacing: 14
        ) {
            environmentCard(report.environment)
            if let latest {
                coldHandshakeCard(latest.coldHandshake)
                warmContextUploadCard(latest)
                concurrencyAndDownlinkCard(latest)
            }
        }
    }

    private func environmentCard(_ env: EnvironmentGateResult) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle(title: "第 1 层 · 出口安全与本机代理", icon: "shield.lefthalf.filled", tint: env.ipStatus.isHardFailure ? .red : .green) {
                Badge(text: env.ipStatus.label, color: env.ipStatus.isHardFailure ? .red : (env.ipStatus == .warningDualStack ? .orange : .green))
            }

            VStack(alignment: .leading, spacing: 6) {
                kvRow("生效网络", env.effectiveNetworkSummary)
                kvRow("IPv4 出口", env.ipv4Samples.isEmpty ? "探测失败" : Set(env.ipv4Samples).sorted().joined(separator: ", "), monospaced: true)
                kvRow("双栈探测", env.dualStackSamples.isEmpty ? "探测失败" : Set(env.dualStackSamples).sorted().joined(separator: ", "), monospaced: true)
                if let exp = env.expectedExitIP {
                    kvRow("预期固定 IP", exp, monospaced: true)
                }
            }
            .padding(10)
            .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))

            if !env.proxyProcesses.isEmpty {
                HStack(spacing: 8) {
                    Text("本机代理内核")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(.secondary)
                    ForEach(env.proxyProcesses.prefix(3), id: \.pid) { p in
                        let warn = p.cpuPercent >= 15.0
                        Text("\(p.processName) CPU \(String(format: "%.1f%%", p.cpuPercent))")
                            .font(.system(size: 10.5, weight: .medium).monospacedDigit())
                            .foregroundStyle(warn ? .orange : .secondary)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2.5)
                            .background(Capsule().fill((warn ? Color.orange : Color.primary).opacity(0.08)))
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, minHeight: 178, alignment: .topLeading)
        .card(padding: 15)
    }

    private func coldHandshakeCard(_ cold: SpeedProbeMetrics) -> some View {
        let good = cold.succeeded && cold.totalSeconds <= 2.5
        return VStack(alignment: .leading, spacing: 10) {
            SectionTitle(title: "冷启动建连（T_cold）", icon: "bolt.horizontal.circle", tint: good ? .blue : .orange) {
                if let proto = cold.protocolName, !proto.isEmpty {
                    Badge(text: proto.uppercased(), color: proto.lowercased().contains("h2") ? .blue : .orange)
                }
            }

            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(cold.succeeded ? String(format: "%.2fs", cold.totalSeconds) : "失败")
                    .font(.system(size: 26, weight: .bold, design: .rounded).monospacedDigit())
                    .foregroundStyle(cold.succeeded ? (good ? Color.primary : Color.orange) : Color.red)
                Text("目标 < 2.5s · 仅影响首轮建连")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
            }

            HStack(spacing: 8) {
                timingChip("DNS", cold.dnsSeconds)
                timingChip("TCP", cold.tcpSeconds)
                timingChip("TLS", cold.tlsSeconds)
                timingChip("首字节", cold.warmTransferSeconds)
            }

            if let err = cold.errorMessage {
                Text(err).font(.system(size: 11.5)).foregroundStyle(.red)
            } else {
                Text("冷连接握手权重为 15%；Antigravity 实际对话会持续复用同一条 HTTP/2 连接。")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.tertiary)
            }
        }
        .frame(maxWidth: .infinity, minHeight: 178, alignment: .topLeading)
        .card(padding: 15)
    }

    private func warmContextUploadCard(_ round: SpeedTestRoundResult) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle(title: "第 2 层 · 长连接大上下文上行（核心）", icon: "arrow.up.circle.fill", tint: .blue) {
                let anyReused = round.upload150KB.reusedConnection || round.upload500KB.reusedConnection || round.upload1500KB.reusedConnection
                Badge(text: anyReused ? "HTTP/2 长连接复用" : "未复用连接", color: anyReused ? .green : .orange)
            }

            VStack(spacing: 9) {
                uploadTierRow(probe: round.upload150KB, title: "150 KB", tokenHint: "~40K token", targetSeconds: 0.8)
                uploadTierRow(probe: round.upload500KB, title: "500 KB", tokenHint: "~120K token", targetSeconds: 2.0)
                uploadTierRow(probe: round.upload1500KB, title: "1.5 MB", tokenHint: "~350K token", targetSeconds: 5.0)
            }
            .padding(10)
            .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
        }
        .frame(maxWidth: .infinity, minHeight: 196, alignment: .topLeading)
        .card(padding: 15)
    }

    private func uploadTierRow(probe: SpeedProbeMetrics, title: String, tokenHint: String, targetSeconds: Double) -> some View {
        let ratio = probe.succeeded ? min(1.0, targetSeconds / max(0.05, probe.warmTransferSeconds)) : 0
        let color: Color = !probe.succeeded ? .red : (probe.warmTransferSeconds <= targetSeconds ? Color(nsColor: .systemGreen) : (probe.warmTransferSeconds <= targetSeconds * 1.8 ? .orange : .red))
        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(title).font(.system(size: 12, weight: .semibold))
                Text(tokenHint).font(.system(size: 10.5)).foregroundStyle(.tertiary)
                if probe.reusedConnection {
                    Text("复用")
                        .font(.system(size: 9.5, weight: .semibold))
                        .foregroundStyle(Color(nsColor: .systemGreen))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Capsule().fill(Color(nsColor: .systemGreen).opacity(0.12)))
                }
                Spacer()
                if probe.succeeded {
                    Text(String(format: "%.2fs", probe.warmTransferSeconds))
                        .font(.system(size: 12, weight: .bold).monospacedDigit())
                        .foregroundStyle(color)
                    Text(String(format: "· %.0f KB/s", probe.pureThroughputKBps))
                        .font(.system(size: 11).monospacedDigit())
                        .foregroundStyle(.secondary)
                } else {
                    Text(probe.timedOut ? "超时 (>15s)" : (probe.errorMessage ?? "失败"))
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.red)
                }
            }
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color.primary.opacity(0.08))
                    Capsule().fill(color).frame(width: max(4, geo.size.width * ratio))
                }
            }
            .frame(height: 5)
        }
    }

    private func concurrencyAndDownlinkCard(_ round: SpeedTestRoundResult) -> some View {
        let burst = round.concurrencyBurst
        let concGood = burst.failedCount == 0 && burst.maxSeconds <= 6.0
        return VStack(alignment: .leading, spacing: 10) {
            SectionTitle(title: "多智能体并发 & SSE 下行", icon: "square.stack.3d.up.fill", tint: concGood ? .teal : .red) {
                Badge(
                    text: burst.failedCount == 0 ? "\(burst.succeededCount)/\(burst.concurrency) 零丢包" : "\(burst.failedCount) 路失败",
                    color: burst.failedCount == 0 ? .green : .red
                )
            }

            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 12) {
                    statBox("并发尾延迟 (Max)", burst.failedCount == 0 ? String(format: "%.2fs", burst.maxSeconds) : "失败", subtitle: "目标 < 6.0s", tint: concGood ? .teal : .red)
                    statBox("中位 / 最快", String(format: "%.2fs / %.2fs", burst.medianSeconds, burst.minSeconds), subtitle: "4 × 300KB 同时上传", tint: .primary)
                    statBox("聚合上行", String(format: "%.0f KB/s", burst.aggregateThroughputKBps), subtitle: String(format: "总耗时 %.2fs", burst.wallSeconds), tint: .blue)
                }

                Divider()

                if let down = round.downlinkCheck {
                    HStack(spacing: 8) {
                        Image(systemName: "arrow.down.circle.fill")
                            .foregroundStyle(down.succeeded && down.pureThroughputKBps >= 300 ? Color(nsColor: .systemGreen) : .orange)
                        Text("SSE 下行验证（512KB）")
                            .font(.system(size: 12, weight: .medium))
                        Spacer()
                        if down.succeeded {
                            Text(String(format: "%.0f KB/s (%.2fs)", down.pureThroughputKBps, down.warmTransferSeconds))
                                .font(.system(size: 12, weight: .semibold).monospacedDigit())
                                .foregroundStyle(down.pureThroughputKBps >= 300 ? Color(nsColor: .systemGreen) : .orange)
                        } else {
                            Text(down.errorMessage ?? "验证失败")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.orange)
                        }
                    }
                } else {
                    Text("未勾选 512KB 下行检查")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.tertiary)
                }
            }
            .padding(10)
            .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
        }
        .frame(maxWidth: .infinity, minHeight: 196, alignment: .topLeading)
        .card(padding: 15)
    }

    // MARK: - Stage Latency Chart

    private struct ChartBarItem: Identifiable {
        let id: String
        let stage: String
        let seconds: Double
        let target: Double
        let failed: Bool
    }

    private func stageLatencyChartCard(_ report: GeminiSpeedTestReport) -> some View {
        guard let latest = report.primaryRound else { return AnyView(EmptyView()) }
        let items: [ChartBarItem] = [
            ChartBarItem(id: "cold", stage: "冷启动握手", seconds: latest.coldHandshake.totalSeconds, target: 2.5, failed: !latest.coldHandshake.succeeded),
            ChartBarItem(id: "u150", stage: "150KB 上行 (~40K)", seconds: latest.upload150KB.succeeded ? latest.upload150KB.warmTransferSeconds : latest.upload150KB.totalSeconds, target: 0.8, failed: !latest.upload150KB.succeeded),
            ChartBarItem(id: "u500", stage: "500KB 上行 (~120K)", seconds: latest.upload500KB.succeeded ? latest.upload500KB.warmTransferSeconds : latest.upload500KB.totalSeconds, target: 2.0, failed: !latest.upload500KB.succeeded),
            ChartBarItem(id: "u1500", stage: "1.5MB 上行 (~350K)", seconds: latest.upload1500KB.succeeded ? latest.upload1500KB.warmTransferSeconds : latest.upload1500KB.totalSeconds, target: 5.0, failed: !latest.upload1500KB.succeeded),
            ChartBarItem(id: "conc", stage: "4×300KB 并发 Max", seconds: latest.concurrencyBurst.maxSeconds, target: 6.0, failed: latest.concurrencyBurst.failedCount > 0)
        ]

        return AnyView(
            VStack(alignment: .leading, spacing: 12) {
                SectionTitle(title: "各阶段真实耗时分布（秒）", icon: "chart.bar.fill", tint: .indigo) {
                    Text("绿色：达标 · 橙色：偏慢 · 红色：失败/超红线")
                        .font(.system(size: 11))
                        .foregroundStyle(.tertiary)
                }

                Chart(items) { item in
                    BarMark(
                        x: .value("耗时 (秒)", item.seconds),
                        y: .value("阶段", item.stage)
                    )
                    .foregroundStyle(barColor(item))
                    .cornerRadius(5)
                    .annotation(position: .trailing, alignment: .leading, spacing: 6) {
                        Text(item.failed ? "失败 (\(String(format: "%.1fs", item.seconds)))" : String(format: "%.2fs / 目标 %.1fs", item.seconds, item.target))
                            .font(.system(size: 11, weight: .medium).monospacedDigit())
                            .foregroundStyle(item.failed ? .red : .secondary)
                    }
                }
                .chartXAxis {
                    AxisMarks(values: .automatic(desiredCount: 5)) { value in
                        AxisGridLine()
                        AxisValueLabel {
                            if let v = value.as(Double.self) {
                                Text(String(format: "%.1fs", v)).font(.system(size: 10.5))
                            }
                        }
                    }
                }
                .frame(height: 175)
            }
            .card(padding: 15)
        )
    }

    private func barColor(_ item: ChartBarItem) -> Color {
        if item.failed { return Color(nsColor: .systemRed) }
        if item.seconds <= item.target { return Color(nsColor: .systemGreen) }
        if item.seconds <= item.target * 1.75 { return Color(nsColor: .systemOrange) }
        return Color(nsColor: .systemRed)
    }

    // MARK: - Layer 3: Long Thinking Idle Keep-Alive Card

    private var idleKeepAliveCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(title: "第 3 层 · 长思考静默保活探测（按需）", icon: "hourglass.badge.plus", tint: .purple) {
                if appState.isRunningIdleKeepAlive {
                    OutlineActionButton(title: "取消探测", icon: "xmark", compact: true) {
                        appState.cancelIdleKeepAlive()
                    }
                } else {
                    OutlineActionButton(title: "开始保活探测 (\(idleDurationSeconds)s)", icon: "waveform.path.ecg", compact: true) {
                        appState.startIdleKeepAlive(idleSeconds: idleDurationSeconds, customURL: customKeepAliveURL)
                    }
                }
            }

            Text("排查深度思考（30–120 秒无下行包）期间是否被中转节点或 NAT 空闲超时静默掐断连接（EOF / Connection Reset）。默认采用零配置 HTTP/2 连接池静默复用验证，也可填入自建延迟回包测试 URL。")
                .font(.system(size: 12))
                .foregroundStyle(.secondary)

            HStack(spacing: 12) {
                HStack(spacing: 6) {
                    Text("静默时长")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.secondary)
                    Picker("", selection: $idleDurationSeconds) {
                        Text("30s").tag(30)
                        Text("65s").tag(65)
                        Text("95s").tag(95)
                        Text("120s").tag(120)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(width: 220)
                    .disabled(appState.isRunningIdleKeepAlive)
                }

                TextField("可选：自建延迟回包 URL（留空则直接测目标域名 HTTP/2 长连接复用保活）", text: $customKeepAliveURL)
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 12))
                    .disabled(appState.isRunningIdleKeepAlive)
            }

            if appState.isRunningIdleKeepAlive {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        ProgressView().controlSize(.small)
                        Text(appState.idleKeepAliveStatusText)
                            .font(.system(size: 12, weight: .medium))
                        Spacer()
                        Text("\(appState.idleKeepAliveElapsed)s / \(appState.idleKeepAliveTotal)s")
                            .font(.system(size: 12, weight: .semibold).monospacedDigit())
                            .foregroundStyle(.purple)
                    }
                    ProgressView(
                        value: Double(appState.idleKeepAliveElapsed),
                        total: Double(max(1, appState.idleKeepAliveTotal))
                    )
                    .tint(.purple)
                }
                .padding(10)
                .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.purple.opacity(0.08)))
            } else if let res = appState.idleKeepAliveResult {
                HStack(spacing: 10) {
                    Image(systemName: res.survived ? "checkmark.shield.fill" : "exclamationmark.triangle.fill")
                        .font(.system(size: 16))
                        .foregroundStyle(res.survived ? Color(nsColor: .systemGreen) : .orange)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 8) {
                            Text(res.survived ? "静默 \(res.idleDurationSeconds)s 保活通过" : "静默 \(res.idleDurationSeconds)s 未保持原连接")
                                .font(.system(size: 12.5, weight: .semibold))
                            Badge(text: res.reusedConnection ? "原连接存活复用" : "连接已重置/重建", color: res.survived ? .green : .orange)
                        }
                        Text(res.detail)
                            .font(.system(size: 11.5))
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                }
                .padding(10)
                .background(
                    RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous)
                        .fill((res.survived ? Color(nsColor: .systemGreen) : Color.orange).opacity(0.09))
                )
            }
        }
        .card(padding: 15)
    }

    // MARK: - History Comparison Table

    private var historyComparisonCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(title: "历史测速与线路对比（最近 \(appState.speedTestHistory.count) 次）", icon: "clock.arrow.circlepath", tint: .secondary) {
                HStack(spacing: 8) {
                    Picker("", selection: $historySortByScore) {
                        Text("按时间").tag(false)
                        Text("按综合分择优").tag(true)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(width: 175)

                    Button("清空历史", role: .destructive) {
                        appState.clearSpeedTestHistory()
                    }
                    .buttonStyle(.link)
                    .font(.system(size: 12))
                }
            }

            VStack(spacing: 4) {
                // Header Row
                HStack(spacing: 10) {
                    Text("时间 / 线路").frame(minWidth: 170, alignment: .leading)
                    Text("出口 IP").frame(width: 118, alignment: .leading)
                    Text("冷握手").frame(width: 62, alignment: .trailing)
                    Text("500KB").frame(width: 72, alignment: .trailing)
                    Text("1.5MB").frame(width: 78, alignment: .trailing)
                    Text("4路并发 Max").frame(width: 82, alignment: .trailing)
                    Text("综合分").frame(width: 68, alignment: .trailing)
                    Text("评级").frame(width: 54, alignment: .center)
                    Spacer().frame(width: 24)
                }
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.tertiary)
                .padding(.horizontal, 10)
                .padding(.bottom, 4)

                ForEach(sortedHistory.prefix(20)) { item in
                    historyRow(item)
                }
            }
        }
        .card(padding: 15)
    }

    private func historyRow(_ item: GeminiSpeedTestReport) -> some View {
        let isSelected = activeReport?.id == item.id
        let isBest = item.id == bestHistoryId
        let latest = item.primaryRound
        let gradeColor = colorForGrade(item.grade)

        let titleText = item.config.routeLabel.isEmpty ? item.config.endpoint.displayName : item.config.routeLabel
        let subText = "\(formatTimestamp(item.createdAt)) · \(item.config.endpoint.host)"
        let exitIPText = item.environment.primaryExitIP ?? "失败"
        let exitIPColor: Color = item.environment.ipStatus.isHardFailure ? .red : .secondary

        let coldText = latest.map { String(format: "%.2fs", $0.coldHandshake.totalSeconds) } ?? "-"

        let u500OK = latest?.upload500KB.succeeded ?? false
        let u500Text = (u500OK && latest != nil) ? String(format: "%.2fs", latest!.upload500KB.warmTransferSeconds) : "失败"
        let u500Color: Color = u500OK ? .primary : .red

        let u1500OK = latest?.upload1500KB.succeeded ?? false
        let u1500Text = (u1500OK && latest != nil) ? String(format: "%.2fs", latest!.upload1500KB.warmTransferSeconds) : "失败"
        let u1500Color: Color = u1500OK ? .primary : .red

        let concOK = (latest?.concurrencyBurst.failedCount ?? 1) == 0
        let concText = (concOK && latest != nil) ? String(format: "%.2fs", latest!.concurrencyBurst.maxSeconds) : "失败"
        let concColor: Color = concOK ? .primary : .red

        let scoreText = String(format: "%.2fs", item.finalScore)

        return HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 5) {
                    Text(titleText)
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                    if isBest {
                        Badge(text: "最优", color: .green, icon: "crown.fill")
                    }
                }
                Text(subText)
                    .font(.system(size: 10))
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
            }
            .frame(minWidth: 170, alignment: .leading)

            Text(exitIPText)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(exitIPColor)
                .lineLimit(1)
                .frame(width: 118, alignment: .leading)

            Text(coldText)
                .font(.system(size: 11.5).monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 62, alignment: .trailing)

            Text(u500Text)
                .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                .foregroundStyle(u500Color)
                .frame(width: 72, alignment: .trailing)

            Text(u1500Text)
                .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                .foregroundStyle(u1500Color)
                .frame(width: 78, alignment: .trailing)

            Text(concText)
                .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                .foregroundStyle(concColor)
                .frame(width: 82, alignment: .trailing)

            Text(scoreText)
                .font(.system(size: 12, weight: .bold).monospacedDigit())
                .foregroundStyle(gradeColor)
                .frame(width: 68, alignment: .trailing)

            Text(item.grade.rawValue)
                .font(.system(size: 11, weight: .bold, design: .rounded))
                .foregroundStyle(.white)
                .frame(width: 26, height: 20)
                .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(gradeColor))
                .frame(width: 54, alignment: .center)

            Button {
                appState.deleteSpeedTestReport(id: item.id)
            } label: {
                Image(systemName: "trash")
                    .font(.system(size: 11))
                    .foregroundStyle(.tertiary)
            }
            .buttonStyle(.plain)
            .frame(width: 24)
            .help("删除此条测速记录")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(isSelected ? Color.accentColor.opacity(0.1) : Color.surfaceWell.opacity(0.55))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(isSelected ? Color.accentColor.opacity(0.45) : .clear, lineWidth: 1)
        )
        .contentShape(Rectangle())
        .onTapGesture {
            appState.currentSpeedTestReport = item
        }
    }

    // MARK: - Helpers

    private func kvRow(_ key: String, _ value: String, monospaced: Bool = false) -> some View {
        HStack(spacing: 8) {
            Text(key)
                .font(.system(size: 11.5))
                .foregroundStyle(.secondary)
                .frame(width: 72, alignment: .leading)
            Text(value)
                .font(monospaced ? .system(size: 11.5, design: .monospaced) : .system(size: 11.5))
                .foregroundStyle(.primary)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 0)
        }
    }

    private func timingChip(_ label: String, _ sec: Double) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.system(size: 10)).foregroundStyle(.tertiary)
            Text(sec >= 1.0 ? String(format: "%.2fs", sec) : String(format: "%.0fms", sec * 1000))
                .font(.system(size: 11.5, weight: .semibold).monospacedDigit())
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.surfaceWell))
    }

    private func statBox(_ title: String, _ value: String, subtitle: String, tint: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.system(size: 10.5)).foregroundStyle(.secondary)
            Text(value).font(.system(size: 15, weight: .bold).monospacedDigit()).foregroundStyle(tint)
            Text(subtitle).font(.system(size: 10)).foregroundStyle(.tertiary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func colorForGrade(_ grade: SpeedTestGrade) -> Color {
        switch grade {
        case .S: return Color(nsColor: .systemGreen)
        case .A: return Color(nsColor: .systemBlue)
        case .B: return Color(nsColor: .systemOrange)
        case .C: return Color(nsColor: .systemOrange)
        case .F: return Color(nsColor: .systemRed)
        }
    }

    private func formatTimestamp(_ unix: Int64) -> String {
        let f = DateFormatter()
        f.dateFormat = "MM-dd HH:mm"
        return f.string(from: Date(timeIntervalSince1970: TimeInterval(unix)))
    }

    private func copyMarkdownReport(_ report: GeminiSpeedTestReport) {
        let latest = report.primaryRound
        var lines: [String] = []
        lines.append("## Gemini 模型服务测速报告（评级 \(report.grade.rawValue) · \(String(format: "%.2fs", report.finalScore))）")
        lines.append("- 目标端点：`\(report.config.endpoint.host)`")
        if !report.config.routeLabel.isEmpty {
            lines.append("- 线路备注：\(report.config.routeLabel)")
        }
        lines.append("- 网络模式：\(report.environment.effectiveNetworkSummary)")
        lines.append("- 出口 IP：`\(report.environment.primaryExitIP ?? "探测失败")`（\(report.environment.ipStatus.label)）")
        if let latest {
            lines.append("- 冷启动握手：\(String(format: "%.2fs", latest.coldHandshake.totalSeconds))（TLS \(String(format: "%.2fs", latest.coldHandshake.tlsSeconds))）")
            lines.append("- 150KB (~40K token) 上行：\(latest.upload150KB.succeeded ? String(format: "%.2fs (%.0f KB/s)", latest.upload150KB.warmTransferSeconds, latest.upload150KB.pureThroughputKBps) : "失败")")
            lines.append("- 500KB (~120K token) 上行：\(latest.upload500KB.succeeded ? String(format: "%.2fs (%.0f KB/s)", latest.upload500KB.warmTransferSeconds, latest.upload500KB.pureThroughputKBps) : "失败")")
            lines.append("- 1.5MB (~350K token) 上行：\(latest.upload1500KB.succeeded ? String(format: "%.2fs (%.0f KB/s)", latest.upload1500KB.warmTransferSeconds, latest.upload1500KB.pureThroughputKBps) : "失败")")
            lines.append("- 4×300KB 多智能体并发：\(latest.concurrencyBurst.succeededCount)/\(latest.concurrencyBurst.concurrency) 成功，尾延迟 Max \(String(format: "%.2fs", latest.concurrencyBurst.maxSeconds))，聚合 \(String(format: "%.0f KB/s", latest.concurrencyBurst.aggregateThroughputKBps))")
            if let down = latest.downlinkCheck {
                lines.append("- 512KB SSE 下行：\(down.succeeded ? String(format: "%.0f KB/s (%.2fs)", down.pureThroughputKBps, down.warmTransferSeconds) : "失败")")
            }
        }
        lines.append("- 诊断结论：\(report.diagnosisSummary)")

        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(lines.joined(separator: "\n"), forType: .string)
        appState.showToast("已复制 Markdown 测速报告到剪贴板")
    }
}
