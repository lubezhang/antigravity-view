import AntigravityCore
import AntigravityServices
import SwiftUI

struct TokenUsageView: View {
    @Bindable var appState: AppState
    @State private var scanning = false
    @State private var auditTargetId: String?
    @State private var auditDetail: ConversationAuditDetail?
    @State private var search = ""
    @State private var selectedForecastDayOffset: Int? = nil

    var body: some View {
        PageScaffold(title: "Token 用量", subtitle: "只读无锁扫描本机会话数据,严格区分精确值与估算值") {
            PillButton(title: scanning ? "扫描中" : "重新扫描", icon: "arrow.triangle.2.circlepath", loading: scanning) {
                scanning = true
                Task {
                    await appState.refreshTokenUsageAndForecast(force: true)
                    await MainActor.run { scanning = false }
                }
            }
        } content: {
            VStack(alignment: .leading, spacing: 16) {

                // KPI Strip
                HStack(spacing: 12) {
                    statBox("精确总 Token", formatTokens(appState.tokenSnapshot.exactTotals.totalTokens), "输入 \(formatTokens(appState.tokenSnapshot.exactTotals.inputTokens)) / 缓存读 \(formatTokens(appState.tokenSnapshot.exactTotals.cacheReadTokens))")
                    statBox("输出 + 思考", formatTokens(appState.tokenSnapshot.exactTotals.outputTokens &+ appState.tokenSnapshot.exactTotals.thinkingTokens), "估算补充 \(formatTokens(appState.tokenSnapshot.estimatedOutputTokens))")
                    statBox("参考美元成本", String(format: "$%.4f", appState.tokenSnapshot.totalCostUsd), String(format: "缓存节省 $%.4f", appState.tokenSnapshot.totalCacheSavingsUsd))
                    statBox("已扫描会话", "\(appState.tokenSnapshot.conversations.count)", "含 Desktop & CLI")
                }

                // 14-Day Pro Pool Coverage Forecast (moved from Dashboard)
                forecastCard

                // Post-Compact Rehydrate Hook One-Click Toggle
                FormCard(title: "压缩后自动重水合 Hook", icon: "arrow.counterclockwise.circle") {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(appState.rehydrateStatus.enabled ? "已启用（零侵入注册在 ~/.gemini/config/hooks.json）" : "未启用")
                                .font(.callout.weight(.medium))
                            Text("Python 环境：\(appState.rehydrateStatus.pythonVersion ?? "未检测到 3.10+") · 常规轮次 <2ms 跳过，压缩后自动脱敏注入最近请求/文件/工具序列")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { appState.rehydrateStatus.enabled },
                            set: { on in
                                do {
                                    appState.rehydrateStatus = try RehydrateHookService.setEnabled(on)
                                    appState.showToast(on ? "已启用 Rehydrate Hook" : "已关闭 Rehydrate Hook")
                                } catch {
                                    appState.showToast("操作失败：\(error.localizedDescription)")
                                }
                            }
                        ))
                        .labelsHidden()
                        .toggleStyle(.switch)
                    }
                    .padding(6)
                }

                // Quota Calibration Benchmarks
                if let cal = appState.calibrationResult {
                    FormCard(title: "配额容量校准 · 置信度 \(cal.confidence) · \(cal.attributionMode)\(cal.crossAccountContaminated ? " · 已保护跨账号污染" : "")", icon: "scope") {
                        HStack(spacing: 12) {
                            ForEach(cal.benchmarks) { b in
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(b.displayName).font(.caption.bold())
                                    Text(String(format: "混合费率 $%.2f / 1M", b.blendedUsdPerMillion)).font(.caption2).foregroundStyle(.secondary)
                                    Text("100% 周容量：\(b.fullWeeklyTokens.map { formatTokens(UInt64(max(0, $0))) } ?? "样本不足")").font(.caption2)
                                    Text("预估剩余：\(b.remainingTokens.map { formatTokens(UInt64(max(0, $0))) } ?? "—")").font(.caption2).foregroundStyle(.blue)
                                }
                                .padding(8)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.05)))
                            }
                        }
                        .padding(4)
                    }
                }

                // Model Breakdown
                if !appState.tokenSnapshot.byModel.isEmpty {
                    FormCard(title: "模型分布与成本", icon: "cpu") {
                        VStack(spacing: 6) {
                            ForEach(appState.tokenSnapshot.byModel.prefix(12)) { m in
                                HStack {
                                    Text(m.modelId).font(.caption.weight(.medium)).frame(width: 200, alignment: .leading).lineLimit(1)
                                    Text("\(m.turnCount) 轮").font(.caption2).foregroundStyle(.secondary).frame(width: 55)
                                    Text(formatTokens(m.exact.totalTokens)).font(.caption.monospacedDigit()).frame(width: 85, alignment: .trailing)
                                    Spacer()
                                    Text(String(format: "$%.4f", m.estimatedCostUsd)).font(.caption.monospacedDigit().bold())
                                }
                            }
                        }
                        .padding(4)
                    }
                }

                // Conversations Table (click for lazy Turn & Context Audit)
                FormCard(title: "会话明细(点击查看逐轮审计)", icon: "list.bullet.rectangle") {
                    VStack(alignment: .leading, spacing: 8) {
                        TextField("过滤会话标题或模型…", text: $search).textFieldStyle(.roundedBorder).frame(maxWidth: 300)
                        ForEach(filteredConversations.prefix(60)) { conv in
                            Button {
                                auditTargetId = conv.id
                                Task {
                                    let detail = await appState.tokenScanner.loadConversationAudit(conversationId: conv.id)
                                    await MainActor.run { auditDetail = detail }
                                }
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(conv.title).font(.callout).lineLimit(1)
                                            if conv.isSwarmWorker {
                                                Text("Swarm").font(.caption2).padding(.horizontal, 5).background(Color.purple.opacity(0.15), in: Capsule())
                                            }
                                            Text(conv.sourceKind.uppercased()).font(.caption2).foregroundStyle(.secondary)
                                        }
                                        Text("\(conv.primaryModelId) · \(conv.stepCount) 步").font(.caption2).foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    Text(formatTokens(conv.exact.totalTokens)).font(.caption.monospacedDigit())
                                    Text(String(format: "$%.4f", conv.totalCostUsd)).font(.caption.monospacedDigit()).frame(width: 70, alignment: .trailing)
                                }
                                .padding(.vertical, 4)
                            }
                            .buttonStyle(.plain)
                            Divider()
                        }
                    }
                    .padding(4)
                }
            }
        }
        .sheet(isPresented: Binding(get: { auditTargetId != nil }, set: { if !$0 { auditTargetId = nil; auditDetail = nil } })) {
            if let detail = auditDetail {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        Text("会话审计 — \(detail.conversationId.prefix(16))").font(.headline)
                        Spacer()
                        Button("关闭") { auditTargetId = nil; auditDetail = nil }
                    }
                    HStack(spacing: 16) {
                        Text("峰值上下文：\(formatTokens(detail.peakContextTokens)) / \(formatTokens(detail.contextWindowLimit))")
                        Text("压缩次数：\(detail.compactionStepIndices.count)")
                        Text("子会话数：\(detail.childConversationIds.count)")
                    }.font(.caption).foregroundStyle(.secondary)

                    if !detail.topTools.isEmpty {
                        Text("Top 工具：" + detail.topTools.prefix(6).map { "\($0.name)(\($0.count))" }.joined(separator: " · "))
                            .font(.caption)
                    }
                    if !detail.activeFiles.isEmpty {
                        Text("活跃文件：" + detail.activeFiles.prefix(5).map { URL(fileURLWithPath: $0).lastPathComponent }.joined(separator: ", "))
                            .font(.caption2).foregroundStyle(.secondary)
                    }

                    List(detail.turns) { t in
                        HStack {
                            Text("#\(t.stepIndex)").font(.caption.monospacedDigit()).frame(width: 40, alignment: .leading)
                            Text(t.modelId).font(.caption).frame(width: 160, alignment: .leading).lineLimit(1)
                            if let ex = t.exact {
                                Text("in \(formatTokens(ex.inputTokens)) · out \(formatTokens(ex.outputTokens)) · think \(formatTokens(ex.thinkingTokens)) · cr \(formatTokens(ex.cacheReadTokens))")
                                    .font(.caption2.monospacedDigit())
                            } else {
                                Text("估算输出 \(t.estimatedOutputTokens)").font(.caption2).foregroundStyle(.orange)
                            }
                            Spacer()
                            if let ttft = t.ttftSeconds {
                                Text(String(format: "TTFT %.2fs", ttft)).font(.caption2).foregroundStyle(.secondary)
                            }
                            Text(String(format: "$%.4f", t.costUsd)).font(.caption2.monospacedDigit())
                        }
                    }
                }
                .padding(18)
                .frame(width: 760, height: 520)
            } else {
                ProgressView("正在加载逐轮审计数据...").frame(width: 300, height: 140)
            }
        }
    }

    private var filteredConversations: [ConversationUsageSummary] {
        let q = search.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return appState.tokenSnapshot.conversations }
        return appState.tokenSnapshot.conversations.filter {
            $0.title.lowercased().contains(q) || $0.primaryModelId.lowercased().contains(q)
        }
    }

    private var forecastCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Label("未来 14 天配额覆盖预测", systemImage: "calendar.badge.clock")
                    .font(.system(size: 14, weight: .semibold))
                Spacer()
                Button("重算") {
                    Task { await appState.refreshTokenUsageAndForecast(force: true) }
                }
                .buttonStyle(.link)
                .font(.system(size: 12))
            }

            if let f = appState.forecastResult {
                if let reason = f.unavailableReason {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(spacing: 5) {
                            ForEach(0..<14, id: \.self) { _ in
                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                    .fill(Color.primary.opacity(0.08))
                                    .frame(maxWidth: .infinity)
                                    .frame(height: 36)
                            }
                        }
                        HStack(spacing: 5) {
                            Image(systemName: "info.circle").foregroundStyle(.secondary)
                            Text(reason).font(.system(size: 11.5)).foregroundStyle(.secondary)
                        }
                    }
                } else {
                    let gaps = f.days.filter { $0.status == .gap }.count
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 5) {
                            ForEach(f.days.prefix(14)) { day in
                                let color: Color = day.status == .covered
                                    ? Color(nsColor: .systemGreen)
                                    : (day.status == .gap ? Color(nsColor: .systemOrange) : Color.secondary.opacity(0.35))
                                let isSelected = selectedForecastDayOffset == day.dayOffset
                                Button {
                                    selectedForecastDayOffset = isSelected ? nil : day.dayOffset
                                } label: {
                                    RoundedRectangle(cornerRadius: 4.5, style: .continuous)
                                        .fill(color.opacity(isSelected ? 1.0 : 0.72))
                                        .frame(maxWidth: .infinity)
                                        .frame(height: 38)
                                        .overlay(
                                            RoundedRectangle(cornerRadius: 4.5, style: .continuous)
                                                .strokeBorder(isSelected ? Color.primary.opacity(0.5) : .clear, lineWidth: 1.5)
                                        )
                                }
                                .buttonStyle(.plain)
                                .help(day.dayOffset == 0 ? "今天（点击查看详情）" : "+\(day.dayOffset) 天（点击查看详情）")
                            }
                        }

                        HStack(spacing: 6) {
                            Image(systemName: gaps == 0 ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                                .font(.system(size: 12))
                                .foregroundStyle(gaps == 0 ? .green : .orange)
                            Text(gaps == 0 ? "未来 14 天预计全部覆盖（点击柱条查看每日明细）" : "检测到 \(gaps) 天潜在配额缺口（点击柱条查看每日明细）")
                                .font(.system(size: 12))
                                .foregroundStyle(.secondary)
                            Spacer()
                            Text("\(f.eligibleAccountCount) 个 Pro 池")
                                .font(.system(size: 11))
                                .foregroundStyle(.tertiary)
                        }
                    }

                    if let sel = selectedForecastDayOffset,
                       let day = f.days.first(where: { $0.dayOffset == sel }) {
                        VStack(alignment: .leading, spacing: 6) {
                            HStack {
                                Text(day.dayOffset == 0 ? "今日分时段覆盖" : "第 +\(day.dayOffset) 天预测详情")
                                    .font(.system(size: 12, weight: .semibold))
                                Spacer()
                                Button {
                                    selectedForecastDayOffset = nil
                                } label: {
                                    Image(systemName: "xmark").font(.system(size: 9.5, weight: .semibold))
                                }
                                .buttonStyle(.icon(size: 18))
                            }
                            Text("需求 \(formatTokens(UInt64(max(0, day.demandTokens)))) / 可覆盖 \(formatTokens(UInt64(max(0, day.coveredTokens))))")
                                .font(.system(size: 11).monospacedDigit())
                                .foregroundStyle(.secondary)
                            ForEach(day.contributions.prefix(5)) { c in
                                HStack {
                                    Text(c.email).font(.system(size: 11)).lineLimit(1)
                                    Spacer()
                                    Text(formatTokens(UInt64(max(0, c.tokensProvided))))
                                        .font(.system(size: 11).monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                        .padding(10)
                        .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
                        .transition(.opacity)
                    }
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("正在计算 14 天覆盖预测…")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                }
                .frame(minHeight: 44)
            }
        }
        .card(padding: 16)
        .animation(.easeOut(duration: 0.16), value: selectedForecastDayOffset)
    }

    private func statBox(_ title: String, _ val: String, _ sub: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.system(size: 11.5)).foregroundStyle(.secondary)
            Text(val).font(.system(size: 22, weight: .bold, design: .rounded).monospacedDigit())
            Text(sub).font(.system(size: 10.5)).foregroundStyle(.tertiary).lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(padding: 14)
    }

    private func formatTokens(_ count: UInt64) -> String {
        if count >= 1_000_000 { return String(format: "%.2fM", Double(count) / 1_000_000.0) }
        if count >= 1_000 { return String(format: "%.1fK", Double(count) / 1_000.0) }
        return "\(count)"
    }
}
