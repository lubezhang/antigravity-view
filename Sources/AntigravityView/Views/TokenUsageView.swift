import AntigravityCore
import AntigravityServices
import AppKit
import SwiftUI

// MARK: - Stable Cached Theme Palette (Zero Per-Render NSColor Allocation)

private enum TokenPalette {
    static let canvasBackground = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.11, green: 0.13, blue: 0.175, alpha: 1.0)
            : NSColor(calibratedRed: 0.965, green: 0.97, blue: 0.98, alpha: 1.0)
    })

    static let divider = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.22, green: 0.26, blue: 0.34, alpha: 0.72)
            : NSColor(calibratedWhite: 0.0, alpha: 0.08)
    })

    static let rowDivider = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.22, green: 0.26, blue: 0.34, alpha: 0.38)
            : NSColor(calibratedWhite: 0.0, alpha: 0.05)
    })

    static let controlFill = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.155, green: 0.18, blue: 0.235, alpha: 1.0)
            : NSColor.white
    })

    static let controlBorder = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.27, green: 0.32, blue: 0.41, alpha: 0.8)
            : NSColor(calibratedWhite: 0.0, alpha: 0.11)
    })

    static let segmentActive = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.25, green: 0.295, blue: 0.385, alpha: 1.0)
            : NSColor(calibratedRed: 0.91, green: 0.93, blue: 0.96, alpha: 1.0)
    })

    static let trackFill = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.18, green: 0.21, blue: 0.275, alpha: 1.0)
            : NSColor(calibratedWhite: 0.0, alpha: 0.07)
    })

    static let rowHighlight = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.20, green: 0.24, blue: 0.32, alpha: 0.9)
            : NSColor.controlAccentColor.withAlphaComponent(0.08)
    })

    static let chartStroke = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(calibratedRed: 0.85, green: 0.90, blue: 0.97, alpha: 0.95)
            : NSColor.systemBlue
    })

    static let inputColor = Color(nsColor: .systemBlue)
    static let thinkingColor = Color(nsColor: .systemPurple)
    static let outputColor = Color(nsColor: .systemGreen)
    static let cacheColor = Color(nsColor: .systemTeal)

    static let modelPalette: [Color] = [
        Color(nsColor: .systemBlue),
        Color(nsColor: .systemTeal),
        Color(nsColor: .systemPurple),
        Color(nsColor: .systemOrange),
        Color(nsColor: .systemGreen),
        Color(nsColor: .systemPink)
    ]

    static let heatmapLevels: [Color] = (0...4).map { level in
        Color(nsColor: NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            if isDark {
                switch level {
                case 0: return NSColor(calibratedRed: 0.165, green: 0.195, blue: 0.255, alpha: 1.0)
                case 1: return NSColor(calibratedRed: 0.29, green: 0.34, blue: 0.43, alpha: 1.0)
                case 2: return NSColor(calibratedRed: 0.48, green: 0.54, blue: 0.64, alpha: 1.0)
                case 3: return NSColor(calibratedRed: 0.72, green: 0.77, blue: 0.85, alpha: 1.0)
                default: return NSColor(calibratedRed: 0.94, green: 0.96, blue: 0.99, alpha: 1.0)
                }
            } else {
                switch level {
                case 0: return NSColor(calibratedRed: 0.90, green: 0.92, blue: 0.95, alpha: 1.0)
                case 1: return NSColor(calibratedRed: 0.68, green: 0.79, blue: 0.95, alpha: 1.0)
                case 2: return NSColor(calibratedRed: 0.42, green: 0.63, blue: 0.93, alpha: 1.0)
                case 3: return NSColor(calibratedRed: 0.18, green: 0.46, blue: 0.89, alpha: 1.0)
                default: return NSColor(calibratedRed: 0.08, green: 0.31, blue: 0.76, alpha: 1.0)
                }
            }
        })
    }

    static func heatmapColor(level: Int) -> Color {
        heatmapLevels[min(max(0, level), 4)]
    }
}

// MARK: - Main Token Usage Page

struct TokenUsageView: View {
    @Bindable var appState: AppState

    @State private var filter = TokenUsageFilterState()
    @State private var cachedReport: TokenUsageReport = .empty
    @State private var isComputingReport = false
    @State private var filterTask: Task<Void, Never>? = nil

    @State private var scanning = false
    @State private var auditTargetId: String?
    @State private var auditTargetTitle: String = ""
    @State private var auditDetail: ConversationAuditDetail?
    @State private var showForecastAndHookSheet = false
    @State private var selectedForecastDayOffset: Int? = nil

    var body: some View {
        let rep = cachedReport
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                // Module 1: Top Filter Toolbar & Data Source Meta
                filterAndMetaSection(rep)
                    .padding(.bottom, 18)

                sectionDivider

                // Module 2: Core KPI Overview
                kpiOverviewSection(rep)
                    .padding(.vertical, 20)

                sectionDivider

                // Module 2.5: Paid Account Pool Real-time Runway Estimator (excludes free accounts)
                PaidAccountRunwaySection(
                    estimate: appState.paidRunwayEstimate,
                    selectedWindow: appState.runwayWindowSelection,
                    includeCache: filter.includeCache,
                    isRefreshing: scanning,
                    onSelectWindow: { appState.setRunwayWindow($0) },
                    onOpenCalibration: { showForecastAndHookSheet = true }
                )
                .padding(.vertical, 18)

                sectionDivider

                // Module 3: Dual Horizontal Ratio Bars
                dualRatioSection(rep)
                    .padding(.vertical, 18)

                sectionDivider

                // Module 4: Daily Trend Area-Line Chart (Canvas + Equatable O(1) Diff)
                TokenDailyTrendChartSection(
                    revision: rep.revision,
                    points: rep.dailyTrend,
                    includeCache: filter.includeCache,
                    totalTokens: rep.totalTokens,
                    inputTokens: rep.inputTokens,
                    thinkingTokens: rep.thinkingTokens,
                    outputTokens: rep.outputTokens,
                    cacheTokens: rep.cacheTokens,
                    callCount: rep.callCount,
                    cacheHitRate: rep.cacheHitRate
                )
                .equatable()
                .padding(.vertical, 20)

                sectionDivider

                // Module 5: Individual Call Detail Table (Equatable O(1) Diff + Pagination)
                TokenCallsTableSection(
                    revision: rep.revision,
                    calls: rep.filteredCalls,
                    includeCache: filter.includeCache,
                    onOpenAudit: openAudit
                )
                .equatable()
                .padding(.vertical, 20)

                sectionDivider

                // Module 6: 365-Day Activity Heatmap (Single Canvas + Equatable O(1) Diff)
                TokenHeatmap365Section(
                    revision: rep.revision,
                    cells: rep.heatmap365,
                    startDate: rep.heatmapStartDate,
                    endDate: rep.heatmapEndDate
                )
                .equatable()
                .padding(.vertical, 20)

                sectionDivider

                // Module 7: Dual Side-by-Side Paginated Tables (Models & Workspaces)
                TokenDualBreakdownSection(
                    revision: rep.revision,
                    modelRows: rep.modelRows,
                    workspaceRows: rep.workspaceRows,
                    selectedModelId: filter.modelId,
                    selectedWorkspaceName: filter.workspaceName,
                    onSelectModel: { mid in filter.modelId = mid },
                    onSelectWorkspace: { ws in filter.workspaceName = ws }
                )
                .equatable()
                .padding(.vertical, 20)

                sectionDivider

                // Module 8: Session Type Distribution Table
                sessionTypeTableSection(rep)
                    .padding(.vertical, 20)

                sectionDivider

                // Module 9: Conversations Detail List (Paginated + Equatable O(1) Diff)
                TokenConversationsTableSection(
                    revision: rep.revision,
                    rows: rep.conversationRows,
                    onOpenAudit: openAudit
                )
                .equatable()
                .padding(.top, 20)
                .padding(.bottom, 28)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, DS.Space.xl)
            .padding(.top, 18)
        }
        .clipped()
        .background(TokenPalette.canvasBackground)
        .onAppear {
            syncOrScheduleReport(debounceSearch: false)
        }
        .onDisappear {
            filterTask?.cancel()
            filterTask = nil
        }
        .onChange(of: appState.tokenSnapshot.scannedAtMs) { _, _ in
            syncOrScheduleReport(debounceSearch: false)
        }
        .onChange(of: appState.precomputedTokenReport.revision) { _, _ in
            if filter.isDefault && appState.precomputedTokenReport.revision > 0 {
                cachedReport = appState.precomputedTokenReport
                isComputingReport = false
            }
        }
        .onChange(of: filter) { oldVal, newVal in
            let isSearchTyping = oldVal.searchText != newVal.searchText
                && oldVal.timeRange == newVal.timeRange
                && oldVal.sessionType == newVal.sessionType
                && oldVal.modelId == newVal.modelId
                && oldVal.workspaceName == newVal.workspaceName
                && oldVal.includeCache == newVal.includeCache
            syncOrScheduleReport(debounceSearch: isSearchTyping)
        }
        .sheet(isPresented: Binding(get: { auditTargetId != nil }, set: { if !$0 { auditTargetId = nil; auditDetail = nil } })) {
            conversationAuditSheet
        }
        .sheet(isPresented: $showForecastAndHookSheet) {
            forecastAndHookSheet
        }
    }

    private func syncOrScheduleReport(debounceSearch: Bool) {
        filterTask?.cancel()

        // Fast-path: 0ms instant hit from AppState's precomputed default report
        if filter.isDefault
            && appState.precomputedTokenReport.revision > 0
            && appState.precomputedTokenReportScannedAtMs == appState.tokenSnapshot.scannedAtMs {
            cachedReport = appState.precomputedTokenReport
            isComputingReport = false
            return
        }

        let snapshot = appState.tokenSnapshot
        let currentFilter = filter
        isComputingReport = true

        filterTask = Task {
            if debounceSearch {
                try? await Task.sleep(nanoseconds: 150_000_000)
                if Task.isCancelled { return }
            }
            let built = await Task.detached(priority: .userInitiated) {
                TokenUsageAnalytics.buildReport(snapshot: snapshot, filter: currentFilter)
            }.value
            if Task.isCancelled { return }
            await MainActor.run {
                self.cachedReport = built
                self.isComputingReport = false
            }
        }
    }

    // MARK: - Section Divider

    private var sectionDivider: some View {
        Rectangle()
            .fill(TokenPalette.divider)
            .frame(height: 1)
    }

    // MARK: - Module 1: Top Filter Toolbar & Data Source Meta

    private func filterAndMetaSection(_ rep: TokenUsageReport) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .bottom, spacing: 8) {
                filterDropdownField(label: "时间范围", value: filter.timeRange.label, width: 106) {
                    ForEach(TokenTimeRange.allCases) { r in
                        Button { filter.timeRange = r } label: {
                            HStack {
                                Text(r.label)
                                if filter.timeRange == r { Image(systemName: "checkmark") }
                            }
                        }
                    }
                }

                filterDropdownField(label: "会话类型", value: filter.sessionType.label, width: 108) {
                    ForEach(TokenSessionTypeFilter.allCases) { st in
                        Button { filter.sessionType = st } label: {
                            HStack {
                                Text(st.label)
                                if filter.sessionType == st { Image(systemName: "checkmark") }
                            }
                        }
                    }
                }

                filterDropdownField(
                    label: "模型",
                    value: filter.modelId.map { TokenPricing.displayName(for: $0) } ?? "全部模型",
                    width: 148
                ) {
                    Button { filter.modelId = nil } label: {
                        HStack {
                            Text("全部模型")
                            if filter.modelId == nil { Image(systemName: "checkmark") }
                        }
                    }
                    if !rep.availableModels.isEmpty {
                        Divider()
                        ForEach(rep.availableModels, id: \.self) { mid in
                            Button { filter.modelId = mid } label: {
                                HStack {
                                    Text(TokenPricing.displayName(for: mid))
                                    if filter.modelId == mid { Image(systemName: "checkmark") }
                                }
                            }
                        }
                    }
                }

                filterDropdownField(
                    label: "工作区",
                    value: filter.workspaceName ?? "全部工作区",
                    width: 148
                ) {
                    Button { filter.workspaceName = nil } label: {
                        HStack {
                            Text("全部工作区")
                            if filter.workspaceName == nil { Image(systemName: "checkmark") }
                        }
                    }
                    if !rep.availableWorkspaces.isEmpty {
                        Divider()
                        ForEach(rep.availableWorkspaces, id: \.self) { ws in
                            Button { filter.workspaceName = ws } label: {
                                HStack {
                                    Text(ws)
                                    if filter.workspaceName == ws { Image(systemName: "checkmark") }
                                }
                            }
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    Text("统计口径")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(.secondary)
                    HStack(spacing: 8) {
                        Text("包含缓存")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(.primary)
                            .fixedSize()
                        Toggle("", isOn: $filter.includeCache)
                            .labelsHidden()
                            .toggleStyle(.switch)
                            .controlSize(.mini)
                    }
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(TokenPalette.controlFill))
                    .overlay(
                        RoundedRectangle(cornerRadius: 7, style: .continuous)
                            .strokeBorder(filter.includeCache ? Color.accentColor.opacity(0.35) : TokenPalette.controlBorder, lineWidth: 1)
                    )
                }

                VStack(alignment: .leading, spacing: 4) {
                    Text("关键词搜索")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(.secondary)
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.secondary)
                        TextField("搜索会话、工作区、模型、路径...", text: $filter.searchText)
                            .textFieldStyle(.plain)
                            .font(.system(size: 12))
                        if !filter.searchText.isEmpty {
                            Button { filter.searchText = "" } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .font(.system(size: 11))
                                    .foregroundStyle(.tertiary)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .frame(maxWidth: .infinity)
                    .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(TokenPalette.controlFill))
                    .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(TokenPalette.controlBorder, lineWidth: 1))
                }
            }

            HStack(spacing: 8) {
                Spacer()

                toolbarActionButton(
                    title: "配额预测与 Hook",
                    icon: "calendar.badge.clock",
                    badgeDot: appState.rehydrateStatus.enabled
                ) {
                    showForecastAndHookSheet = true
                }

                toolbarActionButton(
                    title: scanning ? "刷新中…" : "刷新",
                    icon: "arrow.clockwise",
                    spinning: scanning
                ) {
                    triggerRescan()
                }
                .disabled(scanning)

                toolbarActionButton(
                    title: "重置筛选",
                    icon: "arrow.counterclockwise"
                ) {
                    filter = TokenUsageFilterState()
                }
                .disabled(filter.isDefault)
            }

            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 12) {
                    Text("数据源：Antigravity Local DB (\(appState.tokenSnapshot.scannedRoots.count) 个目录)")
                    Text("·")
                    Text("时间范围：\(filter.timeRange.label)")
                    Text("·")
                    Text("扫描耗时：\(appState.tokenSnapshot.scanDurationMs) ms · 共 \(appState.tokenSnapshot.conversations.count) 个会话 / \(appState.tokenSnapshot.calls.count) 次调用")
                }
                .font(.system(size: 11).monospacedDigit())
                .foregroundStyle(.secondary)

                Text("只读无锁扫描本地 Antigravity 会话库（steps.metadata / gen_metadata / transcript），严格按 128-bit message_id 去重并分离精确值与估算值。总 Token = 输入 + 思考 + 输出\(filter.includeCache ? " + 缓存读/写" : "（当前已排除缓存）")；主会话与 Subagent 子代理按父子关系与 Swarm 标记自动归类。")
                    .font(.system(size: 11))
                    .foregroundStyle(.tertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.top, 2)
        }
    }

    private func filterDropdownField<MenuContent: View>(
        label: String,
        value: String,
        width: CGFloat,
        @ViewBuilder menuContent: () -> MenuContent
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.system(size: 10.5, weight: .medium))
                .foregroundStyle(.secondary)
            Menu {
                menuContent()
            } label: {
                HStack(spacing: 6) {
                    Text(value)
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Spacer(minLength: 2)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 10)
                .frame(width: width, height: 30)
                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(TokenPalette.controlFill))
                .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(TokenPalette.controlBorder, lineWidth: 1))
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
        }
    }

    private func toolbarActionButton(
        title: String,
        icon: String,
        spinning: Bool = false,
        badgeDot: Bool = false,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if spinning {
                    ContinuousSpinningIcon(symbol: icon, fontSize: 11, weight: .medium, color: Color.accentColor)
                } else {
                    Image(systemName: icon)
                        .font(.system(size: 11, weight: .medium))
                }
                Text(title)
                    .font(.system(size: 11.5, weight: .medium))
                if badgeDot {
                    Circle()
                        .fill(Color(nsColor: .systemGreen))
                        .frame(width: 5.5, height: 5.5)
                }
            }
            .foregroundStyle(.primary.opacity(0.88))
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(TokenPalette.controlFill))
            .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(TokenPalette.controlBorder, lineWidth: 1))
        }
        .buttonStyle(.plain)
    }

    // MARK: - Module 2: Core KPI Overview

    private func kpiOverviewSection(_ rep: TokenUsageReport) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(alignment: .center, spacing: 24) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(filter.includeCache ? "总 Token 用量" : "非缓存总 Token 用量")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.secondary)
                    Text(TokenUsageFormatter.compactChinese(rep.totalTokens))
                        .font(.system(size: 38, weight: .bold, design: .rounded).monospacedDigit())
                        .foregroundStyle(.primary)
                    Text("\(TokenUsageFormatter.groupedInt(rep.totalTokens)) tokens")
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(.tertiary)
                }

                Spacer(minLength: 24)

                VStack(alignment: .leading, spacing: 6) {
                    auxStatRow(icon: "bubble.left.and.bubble.right", label: "会话数", value: TokenUsageFormatter.groupedInt(UInt64(rep.conversationCount)))
                    auxStatRow(icon: "bolt.horizontal", label: "调用数", value: TokenUsageFormatter.groupedInt(UInt64(rep.callCount)))
                    auxStatRow(icon: "chart.bar.xaxis", label: "单次均值", value: TokenUsageFormatter.compactK(rep.avgTokensPerCall))
                    auxStatRow(icon: "memorychip", label: "缓存命中率", value: TokenUsageFormatter.percent(rep.cacheHitRate))
                    auxStatRow(icon: "flame", label: "非缓存消耗", value: TokenUsageFormatter.compactChinese(rep.nonCacheTokens))
                    auxStatRow(icon: "dollarsign.circle", label: "预估费用", value: TokenUsageFormatter.usd(rep.totalCostUsd))
                }
                .frame(width: 240)
            }

            Rectangle()
                .fill(TokenPalette.divider.opacity(0.75))
                .frame(height: 1)

            let denom = max(1, rep.allExactTotalTokens)
            HStack(spacing: 16) {
                kpiBreakdownColumn(
                    icon: "arrow.down.right.circle",
                    tint: TokenPalette.inputColor,
                    title: "输入 Token",
                    compactValue: TokenUsageFormatter.compactChinese(rep.inputTokens),
                    exactValue: TokenUsageFormatter.groupedInt(rep.inputTokens),
                    ratio: Double(rep.inputTokens) / Double(denom)
                )
                kpiBreakdownColumn(
                    icon: "brain",
                    tint: TokenPalette.thinkingColor,
                    title: "思考 Token",
                    compactValue: TokenUsageFormatter.compactChinese(rep.thinkingTokens),
                    exactValue: TokenUsageFormatter.groupedInt(rep.thinkingTokens),
                    ratio: Double(rep.thinkingTokens) / Double(denom)
                )
                kpiBreakdownColumn(
                    icon: "arrow.up.right.circle",
                    tint: TokenPalette.outputColor,
                    title: "输出 Token",
                    compactValue: TokenUsageFormatter.compactChinese(rep.outputTokens),
                    exactValue: TokenUsageFormatter.groupedInt(rep.outputTokens),
                    ratio: Double(rep.outputTokens) / Double(denom)
                )
                kpiBreakdownColumn(
                    icon: "externaldrive.badge.checkmark",
                    tint: TokenPalette.cacheColor,
                    title: "缓存 Token",
                    compactValue: TokenUsageFormatter.compactChinese(rep.cacheTokens),
                    exactValue: TokenUsageFormatter.groupedInt(rep.cacheTokens),
                    ratio: Double(rep.cacheTokens) / Double(denom)
                )
            }
        }
    }

    private func auxStatRow(icon: String, label: String, value: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon)
                .font(.system(size: 11))
                .foregroundStyle(.tertiary)
                .frame(width: 14)
            Text(label)
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
            Spacer()
            Text(value)
                .font(.system(size: 12.5, weight: .semibold).monospacedDigit())
                .foregroundStyle(.primary)
        }
    }

    private func kpiBreakdownColumn(
        icon: String,
        tint: Color,
        title: String,
        compactValue: String,
        exactValue: String,
        ratio: Double
    ) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 5) {
                Image(systemName: icon)
                    .font(.system(size: 11))
                    .foregroundStyle(tint)
                Text(title)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(.secondary)
            }
            Text(compactValue)
                .font(.system(size: 20, weight: .bold, design: .rounded).monospacedDigit())
                .foregroundStyle(.primary)
            HStack(spacing: 6) {
                Text(exactValue)
                    .font(.system(size: 10.5, design: .monospaced))
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
                Text("·")
                    .font(.system(size: 10))
                    .foregroundStyle(.quaternary)
                Text(TokenUsageFormatter.percent(ratio))
                    .font(.system(size: 10.5, weight: .medium).monospacedDigit())
                    .foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: - Module 3: Dual Horizontal Ratio Bars

    private func dualRatioSection(_ rep: TokenUsageReport) -> some View {
        HStack(alignment: .top, spacing: 28) {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("构成比例")
                        .font(.system(size: 13.5, weight: .semibold))
                    Spacer()
                    Text("共 \(TokenUsageFormatter.compactChinese(rep.allExactTotalTokens))")
                        .font(.system(size: 11).monospacedDigit())
                        .foregroundStyle(.secondary)
                }

                segmentedBarCanvas(segments: [
                    (Double(rep.inputTokens), TokenPalette.inputColor),
                    (Double(rep.cacheTokens), TokenPalette.cacheColor),
                    (Double(rep.thinkingTokens), TokenPalette.thinkingColor),
                    (Double(rep.outputTokens), TokenPalette.outputColor)
                ])

                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 14) {
                        legendDotItem(color: TokenPalette.inputColor, label: "输入 Token", value: TokenUsageFormatter.compactChinese(rep.inputTokens))
                        legendDotItem(color: TokenPalette.cacheColor, label: "缓存 Token", value: TokenUsageFormatter.compactChinese(rep.cacheTokens))
                        legendDotItem(color: TokenPalette.thinkingColor, label: "思考 Token", value: TokenUsageFormatter.compactChinese(rep.thinkingTokens))
                    }
                    HStack(spacing: 14) {
                        legendDotItem(color: TokenPalette.outputColor, label: "输出 Token", value: TokenUsageFormatter.compactChinese(rep.outputTokens))
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("模型分布")
                        .font(.system(size: 13.5, weight: .semibold))
                    Spacer()
                    Text("\(rep.modelRows.count) 个模型")
                        .font(.system(size: 11).monospacedDigit())
                        .foregroundStyle(.secondary)
                }

                let topModels = Array(rep.modelRows.prefix(6))
                segmentedBarCanvas(
                    segments: topModels.enumerated().map { idx, row in
                        (Double(row.totalTokens), TokenPalette.modelPalette[idx % TokenPalette.modelPalette.count])
                    }
                )

                if topModels.isEmpty {
                    Text("暂无模型调用记录")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.tertiary)
                } else {
                    LazyVGrid(
                        columns: [GridItem(.adaptive(minimum: 185, maximum: 280), spacing: 12, alignment: .leading)],
                        alignment: .leading,
                        spacing: 6
                    ) {
                        ForEach(Array(topModels.enumerated()), id: \.element.id) { idx, row in
                            legendDotItem(
                                color: TokenPalette.modelPalette[idx % TokenPalette.modelPalette.count],
                                label: row.displayName,
                                value: TokenUsageFormatter.compactChinese(row.totalTokens)
                            )
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func segmentedBarCanvas(segments: [(value: Double, color: Color)]) -> some View {
        Canvas { ctx, size in
            let fullRect = CGRect(origin: .zero, size: size)
            ctx.fill(Path(roundedRect: fullRect, cornerRadius: 3.5), with: .color(TokenPalette.trackFill))
            let total = segments.reduce(0.0) { $0 + max(0, $1.value) }
            guard total > 0 else { return }
            let nonZero = segments.filter { $0.value > 0 }
            let gap: CGFloat = 1.5
            let usableW = max(0, size.width - gap * CGFloat(max(0, nonZero.count - 1)))
            var x: CGFloat = 0
            for seg in nonZero {
                let w = max(3, usableW * CGFloat(seg.value / total))
                let clampedW = min(w, size.width - x)
                if clampedW > 0 {
                    let rect = CGRect(x: x, y: 0, width: clampedW, height: size.height)
                    ctx.fill(Path(roundedRect: rect, cornerRadius: 3), with: .color(seg.color))
                }
                x += w + gap
            }
        }
        .frame(height: 7)
    }

    private func legendDotItem(color: Color, label: String, value: String) -> some View {
        HStack(spacing: 5) {
            Circle().fill(color).frame(width: 6.5, height: 6.5)
            Text(label).font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
            Text(value).font(.system(size: 11.5, weight: .semibold).monospacedDigit()).foregroundStyle(.primary).lineLimit(1)
        }
    }

    // MARK: - Module 8: Session Type Distribution Table

    private func sessionTypeTableSection(_ rep: TokenUsageReport) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("按会话类型分布（主会话 / Subagent 子代理）")
                .font(.system(size: 14, weight: .semibold))

            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    TokenTablePrimitives.header("会话类型", width: 150, alignment: .leading)
                    Spacer(minLength: 8)
                    TokenTablePrimitives.header("会话", width: 54, alignment: .trailing)
                    TokenTablePrimitives.header("调用", width: 64, alignment: .trailing)
                    TokenTablePrimitives.header("Input", width: 88, alignment: .trailing)
                    TokenTablePrimitives.header("Thinking", width: 82, alignment: .trailing)
                    TokenTablePrimitives.header("Output", width: 82, alignment: .trailing)
                    TokenTablePrimitives.header("Cache", width: 92, alignment: .trailing)
                    TokenTablePrimitives.header("总计", width: 92, alignment: .trailing)
                    TokenTablePrimitives.header("%", width: 66, alignment: .trailing)
                }
                .padding(.vertical, 8)
                .padding(.horizontal, 6)

                sectionDivider

                ForEach(rep.sessionTypeRows) { row in
                    HStack(spacing: 10) {
                        HStack {
                            TokenTablePrimitives.sessionTypeBadge(row.sessionType)
                            Spacer(minLength: 0)
                        }
                        .frame(width: 150, alignment: .leading)

                        Spacer(minLength: 8)
                        TokenTablePrimitives.numeric("\(row.conversationCount)", width: 54, secondary: row.conversationCount == 0)
                        TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(UInt64(row.callCount)), width: 64, secondary: row.callCount == 0)
                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.inputTokens), width: 88, secondary: row.inputTokens == 0)
                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.thinkingTokens), width: 82, secondary: row.thinkingTokens == 0)
                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.outputTokens), width: 82, secondary: row.outputTokens == 0)
                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.cacheTokens), width: 92, secondary: row.cacheTokens == 0)
                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.totalTokens), width: 92, bold: row.totalTokens > 0, secondary: row.totalTokens == 0)
                        TokenTablePrimitives.numeric(TokenUsageFormatter.percent(row.share), width: 66, secondary: row.share == 0)
                    }
                    .padding(.vertical, 8)
                    .padding(.horizontal, 6)

                    Rectangle().fill(TokenPalette.rowDivider).frame(height: 1)
                }
            }
        }
    }

    // MARK: - Actions & Sheets

    private func triggerRescan() {
        scanning = true
        Task {
            await appState.refreshTokenUsageAndForecast(force: true)
            await MainActor.run {
                scanning = false
                syncOrScheduleReport(debounceSearch: false)
            }
        }
    }

    private func openAudit(conversationId: String, title: String) {
        auditTargetId = conversationId
        auditTargetTitle = title
        auditDetail = nil
        Task {
            let detail = await appState.tokenScanner.loadConversationAudit(conversationId: conversationId)
            await MainActor.run { auditDetail = detail }
        }
    }

    private var conversationAuditSheet: some View {
        Group {
            if let detail = auditDetail {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(auditTargetTitle.isEmpty ? "会话审计" : auditTargetTitle)
                                .font(.headline)
                                .lineLimit(1)
                            Text("ID: \(detail.conversationId)")
                                .font(.caption2.monospaced())
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("关闭") { auditTargetId = nil; auditDetail = nil }
                    }

                    HStack(spacing: 16) {
                        Text("峰值上下文：\(TokenUsageFormatter.compactChinese(detail.peakContextTokens)) / \(TokenUsageFormatter.compactChinese(detail.contextWindowLimit))")
                        Text("压缩次数：\(detail.compactionStepIndices.count)")
                        Text("子会话数：\(detail.childConversationIds.count)")
                    }
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)

                    if !detail.topTools.isEmpty {
                        Text("Top 工具：" + detail.topTools.prefix(6).map { "\($0.name)(\($0.count))" }.joined(separator: " · "))
                            .font(.caption)
                    }
                    if !detail.activeFiles.isEmpty {
                        Text("活跃文件：" + detail.activeFiles.prefix(5).map { URL(fileURLWithPath: $0).lastPathComponent }.joined(separator: ", "))
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }

                    List(detail.turns) { t in
                        HStack {
                            Text("#\(t.stepIndex)").font(.caption.monospacedDigit()).frame(width: 40, alignment: .leading)
                            Text(TokenPricing.displayName(for: t.modelId)).font(.caption).frame(width: 170, alignment: .leading).lineLimit(1)
                            if let ex = t.exact {
                                Text("in \(TokenUsageFormatter.groupedInt(ex.inputTokens)) · out \(TokenUsageFormatter.groupedInt(ex.outputTokens)) · think \(TokenUsageFormatter.groupedInt(ex.thinkingTokens)) · cr \(TokenUsageFormatter.groupedInt(ex.cacheReadTokens))")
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
                .frame(width: 780, height: 520)
            } else {
                ProgressView("正在加载逐轮审计数据…")
                    .frame(width: 320, height: 140)
            }
        }
    }

    private var forecastAndHookSheet: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("配额覆盖预测、容量校准与 Rehydrate Hook").font(.headline)
                Spacer()
                Button("重算") {
                    Task { await appState.refreshTokenUsageAndForecast(force: true) }
                }
                .controlSize(.small)
                Button("关闭") { showForecastAndHookSheet = false }
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    forecastCard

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

                    if let cal = appState.calibrationResult {
                        FormCard(title: "配额容量校准 · 置信度 \(cal.confidence) · \(cal.attributionMode)\(cal.crossAccountContaminated ? " · 已保护跨账号污染" : "")", icon: "scope") {
                            HStack(spacing: 12) {
                                ForEach(cal.benchmarks) { b in
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(b.displayName).font(.caption.bold())
                                        Text(String(format: "混合费率 $%.2f / 1M", b.blendedUsdPerMillion)).font(.caption2).foregroundStyle(.secondary)
                                        Text("100% 周容量：\(b.fullWeeklyTokens.map { TokenUsageFormatter.compactChinese(UInt64(max(0, $0))) } ?? "样本不足")").font(.caption2)
                                        Text("预估剩余：\(b.remainingTokens.map { TokenUsageFormatter.compactChinese(UInt64(max(0, $0))) } ?? "—")").font(.caption2).foregroundStyle(.blue)
                                    }
                                    .padding(8)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.05)))
                                }
                            }
                            .padding(4)
                        }
                    }
                }
            }
        }
        .padding(20)
        .frame(width: 760, height: 540)
    }

    private var forecastCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("未来 14 天配额覆盖预测", systemImage: "calendar.badge.clock")
                .font(.system(size: 14, weight: .semibold))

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
                                Button { selectedForecastDayOffset = nil } label: {
                                    Image(systemName: "xmark").font(.system(size: 9.5, weight: .semibold))
                                }
                                .buttonStyle(.icon(size: 18))
                            }
                            Text("需求 \(TokenUsageFormatter.compactChinese(UInt64(max(0, day.demandTokens)))) / 可覆盖 \(TokenUsageFormatter.compactChinese(UInt64(max(0, day.coveredTokens))))")
                                .font(.system(size: 11).monospacedDigit())
                                .foregroundStyle(.secondary)
                            ForEach(day.contributions.prefix(5)) { c in
                                HStack {
                                    Text(c.email).font(.system(size: 11)).lineLimit(1)
                                    Spacer()
                                    Text(TokenUsageFormatter.compactChinese(UInt64(max(0, c.tokensProvided))))
                                        .font(.system(size: 11).monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                        .padding(10)
                        .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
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
    }
}

// MARK: - Isolated High-FPS Subview: Module 4 (Canvas Area-Line Chart)

private struct TokenDailyTrendChartSection: View, Equatable {
    let revision: UInt64
    let points: [DailyTrendPoint]
    let includeCache: Bool
    let totalTokens: UInt64
    let inputTokens: UInt64
    let thinkingTokens: UInt64
    let outputTokens: UInt64
    let cacheTokens: UInt64
    let callCount: Int
    let cacheHitRate: Double

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.revision == rhs.revision && lhs.includeCache == rhs.includeCache
    }

    @State private var selectedMetric: TokenTrendMetric = .total
    @State private var hoveredIndex: Int? = nil

    private var summaryText: String {
        switch selectedMetric {
        case .total: return TokenUsageFormatter.compactChinese(totalTokens)
        case .input: return TokenUsageFormatter.compactChinese(inputTokens)
        case .thinking: return TokenUsageFormatter.compactChinese(thinkingTokens)
        case .output: return TokenUsageFormatter.compactChinese(outputTokens)
        case .cache: return TokenUsageFormatter.compactChinese(cacheTokens)
        case .calls: return "\(TokenUsageFormatter.groupedInt(UInt64(callCount))) 次"
        case .cacheHitRate: return TokenUsageFormatter.percent(cacheHitRate)
        }
    }

    var body: some View {
        let values = points.map { $0.value(for: selectedMetric, includeCache: includeCache) }
        let maxVal = max(1.0, values.max() ?? 1.0)
        let peakIndices = topPeakIndices(values: values)

        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .center, spacing: 10) {
                Text("按天趋势")
                    .font(.system(size: 14, weight: .semibold))

                if let hi = hoveredIndex, hi >= 0, hi < points.count {
                    let pt = points[hi]
                    Text("\(pt.id) · \(pt.formattedValue(for: selectedMetric, includeCache: includeCache))")
                        .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                        .foregroundStyle(Color.accentColor)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 2.5)
                        .background(Capsule().fill(Color.accentColor.opacity(0.12)))
                }

                Spacer(minLength: 8)

                Text(summaryText)
                    .font(.system(size: 13.5, weight: .bold).monospacedDigit())
                    .foregroundStyle(.primary)

                HStack(spacing: 2) {
                    ForEach(TokenTrendMetric.allCases) { metric in
                        let active = selectedMetric == metric
                        Button {
                            selectedMetric = metric
                        } label: {
                            Text(metric.label)
                                .font(.system(size: 11, weight: active ? .semibold : .regular))
                                .foregroundStyle(active ? Color.primary : Color.secondary)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 4)
                                .background(
                                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                                        .fill(active ? TokenPalette.segmentActive : Color.clear)
                                )
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(2.5)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(TokenPalette.controlFill))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(TokenPalette.controlBorder, lineWidth: 1))
            }

            if points.isEmpty {
                TokenTablePrimitives.emptyPlaceholder("暂无趋势数据")
            } else {
                GeometryReader { geo in
                    let plotW = geo.size.width
                    let plotH = geo.size.height
                    let padL: CGFloat = 18
                    let padR: CGFloat = 18
                    let padT: CGFloat = 24
                    let padB: CGFloat = 8
                    let innerW = max(1, plotW - padL - padR)
                    let innerH = max(1, plotH - padT - padB)

                    Canvas { ctx, _ in
                        // 1. Horizontal guide lines
                        for step in 0...2 {
                            let y = padT + innerH * CGFloat(step) / 2.0
                            var line = Path()
                            line.move(to: CGPoint(x: padL, y: y))
                            line.addLine(to: CGPoint(x: padL + innerW, y: y))
                            ctx.stroke(line, with: .color(TokenPalette.divider.opacity(0.65)), lineWidth: 0.7)
                        }

                        let count = points.count
                        guard count > 0 else { return }

                        var coords: [CGPoint] = []
                        coords.reserveCapacity(count)
                        for i in 0..<count {
                            let x: CGFloat = count == 1
                                ? padL + innerW * 0.5
                                : padL + innerW * CGFloat(i) / CGFloat(count - 1)
                            let ratio = min(1.0, max(0.0, values[i] / (maxVal * 1.12)))
                            let y = padT + innerH * CGFloat(1.0 - ratio)
                            coords.append(CGPoint(x: x, y: y))
                        }

                        // 2. Smooth cubic path
                        let linePath = smoothLinePath(points: coords)
                        var areaPath = linePath
                        if let last = coords.last, let first = coords.first {
                            areaPath.addLine(to: CGPoint(x: last.x, y: padT + innerH))
                            areaPath.addLine(to: CGPoint(x: first.x, y: padT + innerH))
                            areaPath.closeSubpath()
                        }

                        ctx.fill(
                            areaPath,
                            with: .linearGradient(
                                Gradient(colors: [TokenPalette.chartStroke.opacity(0.22), TokenPalette.chartStroke.opacity(0.01)]),
                                startPoint: CGPoint(x: 0, y: padT),
                                endPoint: CGPoint(x: 0, y: padT + innerH)
                            )
                        )
                        ctx.stroke(
                            linePath,
                            with: .color(TokenPalette.chartStroke),
                            style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round)
                        )

                        // 3. Hover guide line
                        if let hi = hoveredIndex, hi >= 0, hi < coords.count {
                            let pt = coords[hi]
                            var guide = Path()
                            guide.move(to: CGPoint(x: pt.x, y: padT))
                            guide.addLine(to: CGPoint(x: pt.x, y: padT + innerH))
                            ctx.stroke(
                                guide,
                                with: .color(Color.accentColor.opacity(0.45)),
                                style: StrokeStyle(lineWidth: 1, dash: [3, 3])
                            )
                        }

                        // 4. Hollow dots & peak/hover annotations
                        for i in 0..<coords.count {
                            let pt = coords[i]
                            let isHover = hoveredIndex == i
                            let isPeak = peakIndices.contains(i)
                            if values[i] > 0 || isHover {
                                let r: CGFloat = isHover ? 4.5 : 3.2
                                let dotRect = CGRect(x: pt.x - r, y: pt.y - r, width: r * 2, height: r * 2)
                                ctx.fill(Path(ellipseIn: dotRect), with: .color(TokenPalette.canvasBackground))
                                ctx.stroke(
                                    Path(ellipseIn: dotRect),
                                    with: .color(isHover ? Color.accentColor : TokenPalette.chartStroke),
                                    lineWidth: isHover ? 2.0 : 1.6
                                )
                            }

                            if (isPeak && values[i] > 0) || isHover {
                                let labelText = points[i].formattedValue(for: selectedMetric, includeCache: includeCache)
                                let resolved = ctx.resolve(
                                    Text(labelText)
                                        .font(.system(size: 10, weight: .semibold).monospacedDigit())
                                        .foregroundStyle(isHover ? Color.accentColor : Color.primary.opacity(0.9))
                                )
                                let labelY = max(10, pt.y - 12)
                                let clampedX = min(max(padL + 26, pt.x), padL + innerW - 26)
                                ctx.draw(resolved, at: CGPoint(x: clampedX, y: labelY), anchor: .center)
                            }
                        }
                    }
                    .contentShape(Rectangle())
                    .onContinuousHover { phase in
                        switch phase {
                        case .active(let loc):
                            guard points.count > 1 else {
                                hoveredIndex = points.isEmpty ? nil : 0
                                return
                            }
                            let norm = (loc.x - padL) / innerW
                            let idx = Int(round(norm * CGFloat(points.count - 1)))
                            let clamped = min(max(0, idx), points.count - 1)
                            if hoveredIndex != clamped {
                                hoveredIndex = clamped
                            }
                        case .ended:
                            hoveredIndex = nil
                        }
                    }
                }
                .frame(height: 175)

                // Dual-line X-axis ticks
                let tickIndices = evenlySpacedIndices(count: points.count, maxTicks: min(10, points.count))
                HStack(spacing: 0) {
                    ForEach(tickIndices, id: \.self) { idx in
                        let pt = points[idx]
                        VStack(spacing: 2) {
                            Text(pt.shortDateLabel)
                                .font(.system(size: 10.5).monospacedDigit())
                                .foregroundStyle(.secondary)
                            Text(pt.formattedValue(for: selectedMetric, includeCache: includeCache))
                                .font(.system(size: 10).monospacedDigit())
                                .foregroundStyle(.tertiary)
                                .lineLimit(1)
                        }
                        .frame(maxWidth: .infinity)
                    }
                }
            }
        }
    }

    private func smoothLinePath(points: [CGPoint]) -> Path {
        var path = Path()
        guard let first = points.first else { return path }
        path.move(to: first)
        guard points.count > 1 else { return path }
        for i in 1..<points.count {
            let p0 = points[i - 1]
            let p1 = points[i]
            let midX = (p0.x + p1.x) * 0.5
            path.addCurve(
                to: p1,
                control1: CGPoint(x: midX, y: p0.y),
                control2: CGPoint(x: midX, y: p1.y)
            )
        }
        return path
    }

    private func topPeakIndices(values: [Double]) -> Set<Int> {
        let nonZero = values.enumerated().filter { $0.element > 0 }
        guard !nonZero.isEmpty else { return [] }
        if nonZero.count <= 4 { return Set(nonZero.map(\.offset)) }
        let sorted = nonZero.sorted { $0.element > $1.element }
        var picked: [Int] = []
        let minGap = max(2, values.count / 10)
        for item in sorted {
            if picked.allSatisfy({ abs($0 - item.offset) >= minGap }) {
                picked.append(item.offset)
                if picked.count >= 4 { break }
            }
        }
        return Set(picked)
    }

    private func evenlySpacedIndices(count: Int, maxTicks: Int) -> [Int] {
        guard count > 0, maxTicks > 0 else { return [] }
        if count <= maxTicks { return Array(0..<count) }
        if maxTicks == 1 { return [count - 1] }
        var out: [Int] = []
        for i in 0..<maxTicks {
            let idx = Int(round(Double(i) * Double(count - 1) / Double(maxTicks - 1)))
            if out.last != idx { out.append(idx) }
        }
        return out
    }
}

// MARK: - Isolated High-FPS Subview: Module 5 (Paginated 12-Column Call Table)

private struct TokenCallsTableSection: View, Equatable {
    let revision: UInt64
    let calls: [TokenCallRecord]
    let includeCache: Bool
    let onOpenAudit: (String, String) -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.revision == rhs.revision && lhs.includeCache == rhs.includeCache
    }

    @State private var pageIndex: Int = 0
    private let pageSize = 20

    var body: some View {
        let totalRecords = calls.count
        let totalPages = max(1, Int(ceil(Double(totalRecords) / Double(pageSize))))
        let safePage = min(max(0, pageIndex), totalPages - 1)
        let pageStart = safePage * pageSize
        let pageEnd = min(totalRecords, pageStart + pageSize)
        let pageItems: ArraySlice<TokenCallRecord> = totalRecords > 0 ? calls[pageStart..<pageEnd] : []

        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("单次调用明细")
                        .font(.system(size: 14, weight: .semibold))
                    Text("按时间倒序展示每轮模型请求的 Token 消耗与缓存命中详情；点击蓝色会话名可查看逐轮上下文审计。")
                        .font(.system(size: 11))
                        .foregroundStyle(.tertiary)
                }
                Spacer()
                Text("\(TokenUsageFormatter.groupedInt(UInt64(totalRecords))) 条记录")
                    .font(.system(size: 11.5).monospacedDigit())
                    .foregroundStyle(.secondary)
            }

            if pageItems.isEmpty {
                TokenTablePrimitives.emptyPlaceholder("当前筛选条件下暂无单次调用记录")
            } else {
                ScrollView(.horizontal, showsIndicators: true) {
                    VStack(spacing: 0) {
                        HStack(spacing: 10) {
                            TokenTablePrimitives.header("时间", width: 92, alignment: .leading)
                            TokenTablePrimitives.header("会话", width: nil, minWidth: 155, alignment: .leading)
                            TokenTablePrimitives.header("类型", width: 76, alignment: .leading)
                            TokenTablePrimitives.header("模型 / 提供商", width: 165, alignment: .leading)
                            TokenTablePrimitives.header("步数", width: 42, alignment: .trailing)
                            TokenTablePrimitives.header("输入 Token", width: 82, alignment: .trailing)
                            TokenTablePrimitives.header("思考 Token", width: 76, alignment: .trailing)
                            TokenTablePrimitives.header("输出 Token", width: 76, alignment: .trailing)
                            TokenTablePrimitives.header("缓存读", width: 86, alignment: .trailing)
                            TokenTablePrimitives.header("缓存写", width: 66, alignment: .trailing)
                            TokenTablePrimitives.header("缓存命中率", width: 72, alignment: .trailing)
                            TokenTablePrimitives.header("总计 Token", width: 90, alignment: .trailing)
                        }
                        .padding(.vertical, 8)
                        .padding(.horizontal, 6)

                        Rectangle().fill(TokenPalette.divider).frame(height: 1)

                        ForEach(pageItems) { call in
                            let callTotal = includeCache
                                ? call.exact.totalTokens
                                : (call.exact.inputTokens &+ call.exact.thinkingTokens &+ call.exact.outputTokens)
                            HStack(spacing: 10) {
                                Text(TokenUsageFormatter.callTimestamp(call.timestampMs))
                                    .font(.system(size: 11.5, design: .monospaced))
                                    .foregroundStyle(.secondary)
                                    .frame(width: 92, alignment: .leading)

                                Button {
                                    onOpenAudit(call.conversationId, call.conversationTitle)
                                } label: {
                                    Text(call.conversationTitle)
                                        .font(.system(size: 11.5, weight: .medium))
                                        .foregroundStyle(Color(nsColor: .systemBlue))
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                        .frame(minWidth: 155, maxWidth: .infinity, alignment: .leading)
                                }
                                .buttonStyle(.plain)

                                Text(call.sessionType.callSourceLabel)
                                    .font(.system(size: 11))
                                    .foregroundStyle(.secondary)
                                    .frame(width: 76, alignment: .leading)
                                    .lineLimit(1)

                                VStack(alignment: .leading, spacing: 1) {
                                    Text(TokenPricing.displayName(for: call.modelId))
                                        .font(.system(size: 11.5, weight: .medium))
                                        .foregroundStyle(.primary)
                                        .lineLimit(1)
                                    Text(TokenPricing.providerName(for: call.modelId))
                                        .font(.system(size: 10))
                                        .foregroundStyle(.tertiary)
                                        .lineLimit(1)
                                }
                                .frame(width: 165, alignment: .leading)

                                TokenTablePrimitives.numeric("\(call.stepIndex)", width: 42, secondary: true)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(call.exact.inputTokens), width: 82)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(call.exact.thinkingTokens), width: 76)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(call.exact.outputTokens), width: 76)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(call.exact.cacheReadTokens), width: 86)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(call.exact.cacheWriteTokens), width: 66, secondary: call.exact.cacheWriteTokens == 0)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.percent(call.cacheHitRate, zeroAsInt: true), width: 72)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(callTotal), width: 90, bold: true)
                            }
                            .padding(.vertical, 7)
                            .padding(.horizontal, 6)

                            Rectangle().fill(TokenPalette.rowDivider).frame(height: 1)
                        }
                    }
                    .containerRelativeFrame(.horizontal, alignment: .leading) { len, _ in
                        max(1140, len)
                    }
                }

                TokenTablePrimitives.paginationBar(
                    currentPage: safePage,
                    totalPages: totalPages,
                    onPrev: { if safePage > 0 { pageIndex = safePage - 1 } },
                    onNext: { if safePage < totalPages - 1 { pageIndex = safePage + 1 } }
                )
            }
        }
        .onChange(of: revision) { _, _ in
            pageIndex = 0
        }
    }
}

// MARK: - Isolated High-FPS Subview: Module 6 (Single-Layer Canvas 365-Day Heatmap)

private struct TokenHeatmap365Section: View, Equatable {
    let revision: UInt64
    let cells: [HeatmapDayCell]
    let startDate: String
    let endDate: String

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.revision == rhs.revision
    }

    @State private var selectedCell: HeatmapDayCell? = nil
    @State private var hoveredCell: HeatmapDayCell? = nil

    var body: some View {
        let weekCount = max(1, (cells.map(\.weekIndex).max() ?? 52) + 1)
        let activeCell = hoveredCell ?? selectedCell

        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Image(systemName: "square.grid.3x3.fill")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Color(nsColor: .systemBlue))
                Text("365 天活跃热力图")
                    .font(.system(size: 14, weight: .semibold))
                Text("/")
                    .foregroundStyle(.quaternary)
                Text("\(startDate) ~ \(endDate)")
                    .font(.system(size: 11.5).monospacedDigit())
                    .foregroundStyle(.secondary)

                if let active = activeCell {
                    Text("\(active.id) · \(TokenUsageFormatter.compactChinese(active.totalTokens)) (\(active.callCount) 次调用)")
                        .font(.system(size: 11, weight: .medium).monospacedDigit())
                        .foregroundStyle(Color(nsColor: .systemBlue))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 2)
                        .background(Capsule().fill(Color(nsColor: .systemBlue).opacity(0.14)))
                }

                Spacer()

                HStack(spacing: 4) {
                    Text("少").font(.system(size: 10)).foregroundStyle(.tertiary)
                    ForEach(0..<5, id: \.self) { level in
                        RoundedRectangle(cornerRadius: 2.5, style: .continuous)
                            .fill(TokenPalette.heatmapColor(level: level))
                            .frame(width: 10, height: 10)
                    }
                    Text("多").font(.system(size: 10)).foregroundStyle(.tertiary)
                }
            }

            GeometryReader { geo in
                let gap: CGFloat = geo.size.width >= 760 ? 3 : 2
                let rawCell = (geo.size.width - CGFloat(max(1, weekCount - 1)) * gap) / CGFloat(weekCount)
                let cellSize = max(6, min(15, floor(rawCell)))
                let step = cellSize + gap
                let totalW = CGFloat(weekCount) * step - gap
                let totalH = 7 * step - gap

                Canvas { ctx, _ in
                    for cell in cells {
                        let x = CGFloat(cell.weekIndex) * step
                        let y = CGFloat(cell.weekdayIndex) * step
                        let rect = CGRect(x: x, y: y, width: cellSize, height: cellSize)
                        let path = Path(roundedRect: rect, cornerRadius: 2.5)
                        ctx.fill(path, with: .color(TokenPalette.heatmapColor(level: cell.level)))

                        if selectedCell?.id == cell.id || hoveredCell?.id == cell.id {
                            ctx.stroke(path, with: .color(Color(nsColor: .systemBlue)), lineWidth: 1.5)
                        } else if cell.isToday {
                            ctx.stroke(path, with: .color(Color(nsColor: .systemBlue).opacity(0.75)), lineWidth: 1.0)
                        }
                    }
                }
                .frame(width: totalW, height: totalH)
                .contentShape(Rectangle())
                .onContinuousHover { phase in
                    switch phase {
                    case .active(let loc):
                        hoveredCell = hitTestCell(at: loc, step: step, cellSize: cellSize)
                    case .ended:
                        hoveredCell = nil
                    }
                }
                .gesture(
                    SpatialTapGesture().onEnded { value in
                        if let hit = hitTestCell(at: value.location, step: step, cellSize: cellSize) {
                            selectedCell = (selectedCell?.id == hit.id) ? nil : hit
                        }
                    }
                )
            }
            .frame(height: 118)
        }
    }

    private func hitTestCell(at point: CGPoint, step: CGFloat, cellSize: CGFloat) -> HeatmapDayCell? {
        guard point.x >= 0, point.y >= 0, step > 0 else { return nil }
        let week = Int(point.x / step)
        let wd = Int(point.y / step)
        guard wd >= 0, wd < 7 else { return nil }
        let localX = point.x - CGFloat(week) * step
        let localY = point.y - CGFloat(wd) * step
        guard localX <= cellSize, localY <= cellSize else { return nil }
        let idx = week * 7 + wd
        guard idx >= 0, idx < cells.count else { return nil }
        return cells[idx]
    }
}

// MARK: - Isolated High-FPS Subview: Module 7 (Paginated Dual Tables)

private struct TokenDualBreakdownSection: View, Equatable {
    let revision: UInt64
    let modelRows: [ModelDistributionRow]
    let workspaceRows: [WorkspaceDistributionRow]
    let selectedModelId: String?
    let selectedWorkspaceName: String?
    let onSelectModel: (String?) -> Void
    let onSelectWorkspace: (String?) -> Void

    @State private var modelPage = 0
    @State private var wsPage = 0
    private let pageSize = 8

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.revision == rhs.revision
            && lhs.selectedModelId == rhs.selectedModelId
            && lhs.selectedWorkspaceName == rhs.selectedWorkspaceName
    }

    var body: some View {
        let modelTotalPages = max(1, Int(ceil(Double(modelRows.count) / Double(pageSize))))
        let safeModelPage = min(max(0, modelPage), modelTotalPages - 1)
        let modelSlice: ArraySlice<ModelDistributionRow> = modelRows.isEmpty
            ? []
            : modelRows[(safeModelPage * pageSize)..<min(modelRows.count, (safeModelPage + 1) * pageSize)]

        let wsTotalPages = max(1, Int(ceil(Double(workspaceRows.count) / Double(pageSize))))
        let safeWsPage = min(max(0, wsPage), wsTotalPages - 1)
        let wsSlice: ArraySlice<WorkspaceDistributionRow> = workspaceRows.isEmpty
            ? []
            : workspaceRows[(safeWsPage * pageSize)..<min(workspaceRows.count, (safeWsPage + 1) * pageSize)]

        HStack(alignment: .top, spacing: 24) {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("模型分布 (\(modelRows.count))").font(.system(size: 14, weight: .semibold))
                    Spacer()
                    if selectedModelId != nil {
                        Button("清除模型筛选") { onSelectModel(nil) }
                            .font(.system(size: 11))
                            .buttonStyle(.link)
                    }
                }

                if modelSlice.isEmpty {
                    TokenTablePrimitives.emptyPlaceholder("暂无模型统计")
                } else {
                    ScrollView(.horizontal, showsIndicators: true) {
                        VStack(spacing: 0) {
                            HStack(spacing: 10) {
                                TokenTablePrimitives.header("模型", width: nil, minWidth: 165, alignment: .leading)
                                TokenTablePrimitives.header("调用", width: 48, alignment: .trailing)
                                TokenTablePrimitives.header("Input", width: 72, alignment: .trailing)
                                TokenTablePrimitives.header("Thinking", width: 70, alignment: .trailing)
                                TokenTablePrimitives.header("Output", width: 70, alignment: .trailing)
                                TokenTablePrimitives.header("Cache", width: 74, alignment: .trailing)
                                TokenTablePrimitives.header("总计", width: 76, alignment: .trailing)
                            }
                            .padding(.vertical, 7)
                            .padding(.horizontal, 6)

                            Rectangle().fill(TokenPalette.divider).frame(height: 1)

                            ForEach(modelSlice) { row in
                                let isSelected = selectedModelId == row.modelId
                                Button {
                                    onSelectModel(isSelected ? nil : row.modelId)
                                } label: {
                                    HStack(spacing: 10) {
                                        VStack(alignment: .leading, spacing: 1.5) {
                                            Text(row.displayName).font(.system(size: 12, weight: .semibold)).foregroundStyle(.primary).lineLimit(1)
                                            Text(row.providerName).font(.system(size: 10)).foregroundStyle(.tertiary).lineLimit(1)
                                        }
                                        .frame(minWidth: 165, maxWidth: .infinity, alignment: .leading)

                                        TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(UInt64(row.callCount)), width: 48, secondary: true)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.inputTokens), width: 72)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.thinkingTokens), width: 70)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.outputTokens), width: 70)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.cacheTokens), width: 74)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.totalTokens), width: 76, bold: true)
                                    }
                                    .padding(.vertical, 8)
                                    .padding(.horizontal, 6)
                                    .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(isSelected ? TokenPalette.rowHighlight : Color.clear))
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)

                                Rectangle().fill(TokenPalette.rowDivider).frame(height: 1)
                            }
                        }
                        .containerRelativeFrame(.horizontal, alignment: .leading) { len, _ in
                            max(625, len)
                        }
                    }

                    if modelTotalPages > 1 {
                        TokenTablePrimitives.paginationBar(
                            currentPage: safeModelPage,
                            totalPages: modelTotalPages,
                            onPrev: { if safeModelPage > 0 { modelPage = safeModelPage - 1 } },
                            onNext: { if safeModelPage < modelTotalPages - 1 { modelPage = safeModelPage + 1 } }
                        )
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("按工作区分布 (\(workspaceRows.count))").font(.system(size: 14, weight: .semibold))
                    Spacer()
                    if selectedWorkspaceName != nil {
                        Button("清除工作区筛选") { onSelectWorkspace(nil) }
                            .font(.system(size: 11))
                            .buttonStyle(.link)
                    }
                }

                if wsSlice.isEmpty {
                    TokenTablePrimitives.emptyPlaceholder("暂无工作区统计")
                } else {
                    ScrollView(.horizontal, showsIndicators: true) {
                        VStack(spacing: 0) {
                            HStack(spacing: 10) {
                                TokenTablePrimitives.header("工作区", width: nil, minWidth: 185, alignment: .leading)
                                TokenTablePrimitives.header("会话", width: 42, alignment: .trailing)
                                TokenTablePrimitives.header("调用", width: 48, alignment: .trailing)
                                TokenTablePrimitives.header("Input", width: 72, alignment: .trailing)
                                TokenTablePrimitives.header("Thinking", width: 70, alignment: .trailing)
                                TokenTablePrimitives.header("Output", width: 70, alignment: .trailing)
                                TokenTablePrimitives.header("Cache", width: 74, alignment: .trailing)
                                TokenTablePrimitives.header("总计", width: 76, alignment: .trailing)
                            }
                            .padding(.vertical, 7)
                            .padding(.horizontal, 6)

                            Rectangle().fill(TokenPalette.divider).frame(height: 1)

                            ForEach(wsSlice) { row in
                                let isSelected = selectedWorkspaceName == row.workspaceName
                                Button {
                                    onSelectWorkspace(isSelected ? nil : row.workspaceName)
                                } label: {
                                    HStack(spacing: 10) {
                                        VStack(alignment: .leading, spacing: 1.5) {
                                            Text(row.workspaceName).font(.system(size: 12, weight: .semibold)).foregroundStyle(.primary).lineLimit(1)
                                            Text(row.workspacePath.isEmpty ? "—" : row.workspacePath)
                                                .font(.system(size: 10))
                                                .foregroundStyle(.tertiary)
                                                .lineLimit(1)
                                                .truncationMode(.middle)
                                        }
                                        .frame(minWidth: 185, maxWidth: .infinity, alignment: .leading)

                                        TokenTablePrimitives.numeric("\(row.conversationCount)", width: 42, secondary: true)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(UInt64(row.callCount)), width: 48, secondary: true)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.inputTokens), width: 72)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.thinkingTokens), width: 70)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.outputTokens), width: 70)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.cacheTokens), width: 74)
                                        TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.totalTokens), width: 76, bold: true)
                                    }
                                    .padding(.vertical, 8)
                                    .padding(.horizontal, 6)
                                    .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(isSelected ? TokenPalette.rowHighlight : Color.clear))
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)

                                Rectangle().fill(TokenPalette.rowDivider).frame(height: 1)
                            }
                        }
                        .containerRelativeFrame(.horizontal, alignment: .leading) { len, _ in
                            max(685, len)
                        }
                    }

                    if wsTotalPages > 1 {
                        TokenTablePrimitives.paginationBar(
                            currentPage: safeWsPage,
                            totalPages: wsTotalPages,
                            onPrev: { if safeWsPage > 0 { wsPage = safeWsPage - 1 } },
                            onNext: { if safeWsPage < wsTotalPages - 1 { wsPage = safeWsPage + 1 } }
                        )
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .onChange(of: revision) { _, _ in
            modelPage = 0
            wsPage = 0
        }
    }
}

// MARK: - Isolated High-FPS Subview: Module 9 (Paginated Conversations Table)

private struct TokenConversationsTableSection: View, Equatable {
    let revision: UInt64
    let rows: [ConversationDetailRow]
    let onOpenAudit: (String, String) -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.revision == rhs.revision
    }

    @State private var pageIndex: Int = 0
    private let pageSize = 25

    var body: some View {
        let total = rows.count
        let totalPages = max(1, Int(ceil(Double(total) / Double(pageSize))))
        let safePage = min(max(0, pageIndex), totalPages - 1)
        let start = safePage * pageSize
        let end = min(total, start + pageSize)
        let pageRows: ArraySlice<ConversationDetailRow> = total > 0 ? rows[start..<end] : []

        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("按会话明细 (\(total))")
                    .font(.system(size: 14, weight: .semibold))
                Spacer()
                Text("点击任意会话查看逐轮上下文与工具审计")
                    .font(.system(size: 11))
                    .foregroundStyle(.tertiary)
            }

            if pageRows.isEmpty {
                TokenTablePrimitives.emptyPlaceholder("当前筛选条件下暂无会话")
            } else {
                VStack(spacing: 0) {
                    HStack(spacing: 10) {
                        TokenTablePrimitives.header("会话", width: nil, alignment: .leading)
                        TokenTablePrimitives.header("会话类型", width: 104, alignment: .leading)
                        TokenTablePrimitives.header("模型", width: 155, alignment: .leading)
                        TokenTablePrimitives.header("调用", width: 52, alignment: .trailing)
                        TokenTablePrimitives.header("Input", width: 80, alignment: .trailing)
                        TokenTablePrimitives.header("Thinking", width: 74, alignment: .trailing)
                        TokenTablePrimitives.header("Output", width: 74, alignment: .trailing)
                        TokenTablePrimitives.header("Cache", width: 84, alignment: .trailing)
                        TokenTablePrimitives.header("总计", width: 86, alignment: .trailing)
                    }
                    .padding(.vertical, 8)
                    .padding(.horizontal, 6)

                    Rectangle().fill(TokenPalette.divider).frame(height: 1)

                    ForEach(pageRows) { row in
                        Button {
                            onOpenAudit(row.id, row.title)
                        } label: {
                            HStack(spacing: 10) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(row.title)
                                        .font(.system(size: 12.5, weight: .semibold))
                                        .foregroundStyle(.primary)
                                        .lineLimit(1)
                                    HStack(spacing: 6) {
                                        Text(TokenUsageFormatter.callTimestamp(row.lastModifiedMs))
                                        Text("·")
                                        Text(row.workspaceName).lineLimit(1)
                                    }
                                    .font(.system(size: 10.5))
                                    .foregroundStyle(.tertiary)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)

                                HStack(spacing: 4) {
                                    TokenTablePrimitives.sessionTypeBadge(row.sessionType)
                                    if row.isEmptyCalls {
                                        Text("空")
                                            .font(.system(size: 9.5, weight: .semibold))
                                            .foregroundStyle(Color(nsColor: .systemOrange))
                                            .padding(.horizontal, 5.5)
                                            .padding(.vertical, 2)
                                            .background(Capsule().fill(Color(nsColor: .systemOrange).opacity(0.16)))
                                    }
                                }
                                .frame(width: 104, alignment: .leading)

                                Text(row.primaryModelDisplayName)
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .frame(width: 155, alignment: .leading)

                                TokenTablePrimitives.numeric(TokenUsageFormatter.groupedInt(UInt64(row.callCount)), width: 52, secondary: row.callCount == 0)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.inputTokens), width: 80, secondary: row.inputTokens == 0)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.thinkingTokens), width: 74, secondary: row.thinkingTokens == 0)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.outputTokens), width: 74, secondary: row.outputTokens == 0)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.cacheTokens), width: 84, secondary: row.cacheTokens == 0)
                                TokenTablePrimitives.numeric(TokenUsageFormatter.compactChinese(row.totalTokens), width: 86, bold: row.totalTokens > 0, secondary: row.totalTokens == 0)
                            }
                            .padding(.vertical, 9)
                            .padding(.horizontal, 6)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)

                        Rectangle().fill(TokenPalette.rowDivider).frame(height: 1)
                    }
                }

                if totalPages > 1 {
                    TokenTablePrimitives.paginationBar(
                        currentPage: safePage,
                        totalPages: totalPages,
                        onPrev: { if safePage > 0 { pageIndex = safePage - 1 } },
                        onNext: { if safePage < totalPages - 1 { pageIndex = safePage + 1 } }
                    )
                }
            }
        }
        .onChange(of: revision) { _, _ in
            pageIndex = 0
        }
    }
}

// MARK: - Shared Lightweight Table Primitives

@MainActor
private enum TokenTablePrimitives {
    @ViewBuilder
    static func header(_ title: String, width: CGFloat?, minWidth: CGFloat? = nil, alignment: Alignment) -> some View {
        if let width {
            Text(title)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.secondary)
                .frame(width: width, alignment: alignment)
        } else {
            Text(title)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.secondary)
                .frame(minWidth: minWidth, maxWidth: .infinity, alignment: alignment)
        }
    }

    static func numeric(_ text: String, width: CGFloat, bold: Bool = false, secondary: Bool = false) -> some View {
        Text(text)
            .font(.system(size: 11.5, weight: bold ? .semibold : .regular).monospacedDigit())
            .foregroundStyle(secondary ? Color.secondary : Color.primary)
            .lineLimit(1)
            .frame(width: width, alignment: .trailing)
    }

    static func sessionTypeBadge(_ type: ConversationSessionType) -> some View {
        let fg: Color
        let bg: Color
        switch type {
        case .main:
            fg = Color.primary.opacity(0.82)
            bg = Color.primary.opacity(0.11)
        case .subagent:
            fg = Color(nsColor: .systemTeal)
            bg = Color(nsColor: .systemTeal).opacity(0.16)
        case .other:
            fg = Color.secondary
            bg = Color.secondary.opacity(0.14)
        }
        return Text(type.displayName)
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(fg)
            .padding(.horizontal, 7)
            .padding(.vertical, 2.5)
            .background(RoundedRectangle(cornerRadius: 5, style: .continuous).fill(bg))
    }

    static func emptyPlaceholder(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12))
            .foregroundStyle(.tertiary)
            .frame(maxWidth: .infinity, minHeight: 68)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(TokenPalette.controlFill.opacity(0.5)))
    }

    static func paginationBar(
        currentPage: Int,
        totalPages: Int,
        onPrev: @escaping () -> Void,
        onNext: @escaping () -> Void
    ) -> some View {
        HStack {
            Text("第 \(currentPage + 1) / \(totalPages) 页")
                .font(.system(size: 11.5).monospacedDigit())
                .foregroundStyle(.secondary)
            Spacer()
            HStack(spacing: 6) {
                Button(action: onPrev) {
                    Image(systemName: "chevron.left")
                        .font(.system(size: 11, weight: .semibold))
                        .frame(width: 26, height: 24)
                        .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(TokenPalette.controlFill))
                        .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(TokenPalette.controlBorder, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .disabled(currentPage <= 0)
                .opacity(currentPage <= 0 ? 0.4 : 1)

                Button(action: onNext) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 11, weight: .semibold))
                        .frame(width: 26, height: 24)
                        .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(TokenPalette.controlFill))
                        .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(TokenPalette.controlBorder, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .disabled(currentPage >= totalPages - 1)
                .opacity(currentPage >= totalPages - 1 ? 0.4 : 1)
            }
        }
        .padding(.top, 4)
    }
}
