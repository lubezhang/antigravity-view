import AntigravityCore
import AntigravityServices
import AppKit
import SwiftUI

// MARK: - Token Usage Page Primary Module: Paid Account Pool Runway Estimator

struct PaidAccountRunwaySection: View {
    let estimate: PaidAccountRunwayEstimate
    let selectedWindow: RunwayBurnRateWindow
    let includeCache: Bool
    let isRefreshing: Bool
    let onSelectWindow: (RunwayBurnRateWindow) -> Void
    let onOpenCalibration: () -> Void

    @State private var showAccountBreakdown = false

    private var accentColor: Color {
        switch estimate.healthLevel {
        case .sustainable: return Color(nsColor: .systemGreen)
        case .healthy: return Color(nsColor: .systemBlue)
        case .warning: return Color(nsColor: .systemOrange)
        case .critical: return Color(nsColor: .systemRed)
        case .unavailable: return Color.secondary
        }
    }

    private var healthBadgeText: String {
        switch estimate.healthLevel {
        case .sustainable: return "可持续循环"
        case .healthy: return "续航充裕"
        case .warning: return "偏紧关注"
        case .critical: return "即将耗尽"
        case .unavailable: return "等待样本"
        }
    }

    private var displayedTokenRate: Double {
        includeCache ? estimate.activeBurnRate.tokensPerHour : estimate.activeBurnRate.nonCacheTokensPerHour
    }

    private var displayedInstant15mRate: Double {
        includeCache ? estimate.instant15mBurnRate.tokensPerHour : estimate.instant15mBurnRate.nonCacheTokensPerHour
    }

    private var controlFill: Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
                ? NSColor(calibratedRed: 0.155, green: 0.18, blue: 0.235, alpha: 1.0)
                : NSColor.white
        })
    }

    private var controlBorder: Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
                ? NSColor(calibratedRed: 0.27, green: 0.32, blue: 0.41, alpha: 0.8)
                : NSColor(calibratedWhite: 0.0, alpha: 0.10)
        })
    }

    private var segmentActive: Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
                ? NSColor(calibratedRed: 0.25, green: 0.295, blue: 0.385, alpha: 1.0)
                : NSColor(calibratedRed: 0.91, green: 0.93, blue: 0.96, alpha: 1.0)
        })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            // Header Row: Title + Paid/Ignored badge + Burn rate window selector
            HStack(alignment: .center, spacing: 10) {
                HStack(spacing: 8) {
                    Image(systemName: "gauge.with.dots.needle.67percent")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(accentColor)
                    Text("付费账号池续航预估")
                        .font(.system(size: 14.5, weight: .semibold))
                        .foregroundStyle(.primary)

                    HStack(spacing: 4) {
                        Circle()
                            .fill(estimate.healthLevel == .unavailable ? Color.secondary.opacity(0.5) : accentColor)
                            .frame(width: 6, height: 6)
                        Text(healthBadgeText)
                            .font(.system(size: 10.5, weight: .semibold))
                            .foregroundStyle(accentColor)
                    }
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2.5)
                    .background(Capsule().fill(accentColor.opacity(0.12)))

                    if estimate.ignoredFreeCount > 0 {
                        Text("已忽略 \(estimate.ignoredFreeCount) 个免费账号")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2.5)
                            .background(Capsule().fill(Color.primary.opacity(0.055)))
                    }

                    if estimate.unavailableReason == nil {
                        Text(estimate.bindingPool.label)
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(Color(nsColor: .systemBlue))
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2.5)
                            .background(Capsule().fill(Color(nsColor: .systemBlue).opacity(0.10)))
                    }
                }

                Spacer(minLength: 12)

                // Real-time burn rate sampling window selector
                HStack(spacing: 2) {
                    ForEach(RunwayBurnRateWindow.allCases) { win in
                        let isSelected = selectedWindow == win
                        Button {
                            onSelectWindow(win)
                        } label: {
                            Text(win.shortLabel)
                                .font(.system(size: 11, weight: isSelected ? .semibold : .regular))
                                .foregroundStyle(isSelected ? .primary : .secondary)
                                .padding(.horizontal, 8)
                                .frame(height: 22)
                                .background(
                                    RoundedRectangle(cornerRadius: 5, style: .continuous)
                                        .fill(isSelected ? segmentActive : Color.clear)
                                )
                        }
                        .buttonStyle(.plain)
                        .help("按「\(win.label)」的 Token 消耗速度预估可用时长")
                    }
                }
                .padding(2)
                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(controlFill))
                .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(controlBorder, lineWidth: 1))
            }

            // Main Content: Left Hero Duration + Right 2x2 Live Metrics Grid
            HStack(alignment: .top, spacing: 18) {
                heroRunwayCard
                    .frame(maxWidth: .infinity, alignment: .leading)

                metricsGrid
                    .frame(minWidth: 416, idealWidth: 460, maxWidth: 560)
            }

            // Expandable Paid Accounts Breakdown
            if !estimate.accountContributions.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Button {
                        withAnimation(.easeInOut(duration: 0.18)) {
                            showAccountBreakdown.toggle()
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: showAccountBreakdown ? "chevron.down" : "chevron.right")
                                .font(.system(size: 10, weight: .semibold))
                                .foregroundStyle(.secondary)
                                .frame(width: 12)
                            Text("参与预估的付费账号明细（\(estimate.eligiblePaidCount) 个付费 · 当前有余量 \(estimate.activeNowPaidCount) 个）")
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(.secondary)
                            if !tierDistributionText.isEmpty {
                                Text("· \(tierDistributionText)")
                                    .font(.system(size: 11))
                                    .foregroundStyle(.tertiary)
                            }
                            Spacer()
                            Text(showAccountBreakdown ? "收起" : "展开")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(Color.accentColor)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)

                    if showAccountBreakdown {
                        VStack(spacing: 0) {
                            ForEach(Array(estimate.accountContributions.enumerated()), id: \.element.id) { idx, item in
                                if idx > 0 {
                                    Rectangle()
                                        .fill(Color.primary.opacity(0.06))
                                        .frame(height: 1)
                                }
                                accountContributionRow(item)
                            }
                        }
                        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(controlFill))
                        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(controlBorder, lineWidth: 1))
                    }
                }
            }

            // Footer Meta: Calibration Source + Ignored Accounts Note + Calibration Sheet Link
            HStack(spacing: 10) {
                HStack(spacing: 5) {
                    Image(systemName: estimate.capacitySource == .calibrated ? "checkmark.seal.fill" : "info.circle")
                        .font(.system(size: 10.5))
                        .foregroundStyle(estimate.capacitySource == .calibrated ? Color(nsColor: .systemGreen) : .secondary)
                    Text(capacityFootnote)
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }

                Spacer(minLength: 8)

                if isRefreshing {
                    Text("实时同步中…")
                        .font(.system(size: 10.5))
                        .foregroundStyle(.tertiary)
                }

                Button("查看配额校准详情") {
                    onOpenCalibration()
                }
                .font(.system(size: 11, weight: .medium))
                .buttonStyle(.link)
            }
        }
    }

    // MARK: - Subviews

    private var heroRunwayCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let reason = estimate.unavailableReason {
                Text("预计连续可用时长")
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(.secondary)

                Text("暂无法预估")
                    .font(.system(size: 28, weight: .bold, design: .rounded))
                    .foregroundStyle(.secondary)

                Text(reason)
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let contHours = estimate.continuousRunwayHours {
                HStack(spacing: 6) {
                    Text("按当前速率预计可用（含 5h / 周自动重置轮切）")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(.secondary)
                    if selectedWindow == .auto && estimate.activeBurnRate.window != .last1Hour {
                        Text("自动回退：\(estimate.activeBurnRate.window.label)")
                            .font(.system(size: 10, weight: .medium))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1.5)
                            .background(Capsule().fill(Color.primary.opacity(0.06)))
                    }
                }

                Text(TokenUsageFormatter.runwayDuration(hours: contHours, isSustainable: estimate.isSustainable, horizonDays: PaidAccountRunwayEngine.horizonDays))
                    .font(.system(size: 32, weight: .bold, design: .rounded).monospacedDigit())
                    .foregroundStyle(estimate.isSustainable ? accentColor : .primary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)

                if estimate.isSustainable {
                    let loadText = estimate.steadyStateLoadRatio.map { String(format: "%.0f%%", $0 * 100) } ?? "—"
                    Text("付费池周再生速率高于当前消耗速度（稳态负载 \(loadText)），多账号自动轮切可长期不断供。")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 8) {
                            if let exhaustedAt = estimate.estimatedExhaustedAtMs {
                                Label("预计耗尽：\(TokenUsageFormatter.exactClock(exhaustedAt))", systemImage: "clock.badge.exclamationmark")
                                    .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                                    .foregroundStyle(accentColor)
                            }
                            Text("·")
                                .foregroundStyle(.tertiary)
                            Text("瓶颈：\(estimate.bottleneck.label)")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
                        }
                        if let recoveryMs = estimate.nextRecoveryAtMs {
                            Text("耗尽后最近一次恢复：\(TokenUsageFormatter.exactClock(recoveryMs))（\(TokenUsageFormatter.countdownFromMs(recoveryMs, nowMs: estimate.generatedAtMs))）")
                                .font(.system(size: 11).monospacedDigit())
                                .foregroundStyle(.tertiary)
                        }
                    }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, minHeight: 126, alignment: .topLeading)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(accentColor.opacity(estimate.healthLevel == .unavailable ? 0.04 : 0.065))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(accentColor.opacity(estimate.healthLevel == .unavailable ? 0.14 : 0.22), lineWidth: 1)
        )
    }

    private var metricsGrid: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                metricCell(
                    icon: "flame.fill",
                    tint: Color(nsColor: .systemOrange),
                    title: includeCache ? "实时 Token 速度" : "实时非缓存速度",
                    value: estimate.activeBurnRate.hasUsage ? TokenUsageFormatter.tokenRatePerHour(displayedTokenRate) : "0 / h",
                    subtitle: instant15mSubtitle
                )
                metricCell(
                    icon: "dollarsign.circle.fill",
                    tint: Color(nsColor: .systemBlue),
                    title: "\(estimate.bindingPool.shortLabel) 配额速率",
                    value: estimate.bindingPoolUsdPerHour > 0 ? TokenUsageFormatter.usdRatePerHour(estimate.bindingPoolUsdPerHour) : "$0.00 / h",
                    subtitle: "\(estimate.activeBurnRate.window.label) · \(estimate.activeBurnRate.callCount) 次调用"
                )
            }
            HStack(spacing: 8) {
                metricCell(
                    icon: "battery.75percent",
                    tint: Color(nsColor: .systemTeal),
                    title: "当前存量直算",
                    value: estimate.stockRunwayHours.map { TokenUsageFormatter.runwayDuration(hours: $0) } ?? "—",
                    subtitle: estimate.pendingLocalDeductionUsd >= 0.01
                        ? String(format: "立即可用 ≈ $%.1f（已预扣 $%.2f）", estimate.totalImmediateAvailableUsd, estimate.pendingLocalDeductionUsd)
                        : String(format: "不计重置 · 立即可用 ≈ $%.1f", estimate.totalImmediateAvailableUsd)
                )
                metricCell(
                    icon: "arrow.triangle.2.circlepath",
                    tint: Color(nsColor: .systemPurple),
                    title: "付费池稳态负载",
                    value: estimate.steadyStateLoadRatio.map { String(format: "%.1f%%", $0 * 100.0) } ?? "—",
                    subtitle: String(format: "周再生 %@ · %d 付费号", TokenUsageFormatter.usdRatePerHour(estimate.weeklyRegenUsdPerHour), estimate.eligiblePaidCount)
                )
            }
        }
    }

    private func metricCell(icon: String, tint: Color, title: String, value: String, subtitle: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 5) {
                Image(systemName: icon)
                    .font(.system(size: 10.5))
                    .foregroundStyle(tint)
                Text(title)
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Text(value)
                .font(.system(size: 15, weight: .bold, design: .rounded).monospacedDigit())
                .foregroundStyle(.primary)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
            Text(subtitle)
                .font(.system(size: 10).monospacedDigit())
                .foregroundStyle(.tertiary)
                .lineLimit(1)
                .truncationMode(.tail)
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 9)
        .frame(maxWidth: .infinity, minHeight: 59, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8.5, style: .continuous).fill(controlFill))
        .overlay(RoundedRectangle(cornerRadius: 8.5, style: .continuous).strokeBorder(controlBorder, lineWidth: 1))
    }

    private func accountContributionRow(_ item: PaidAccountRunwayContribution) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(item.email)
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                        .truncationMode(.middle)
                    TierBadge(tier: NormalizedTier(tierClass: item.tierClass, label: item.tierLabel))
                    Text(multiplierBadge(item.capacityMultiplier))
                        .font(.system(size: 10, weight: .medium).monospacedDigit())
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Capsule().fill(Color.primary.opacity(0.06)))
                }
                HStack(spacing: 8) {
                    if let sr = item.shortResetAtMs {
                        Text("5h 重置：\(TokenUsageFormatter.countdownFromMs(sr, nowMs: estimate.generatedAtMs))")
                            .font(.system(size: 10).monospacedDigit())
                            .foregroundStyle(.tertiary)
                    }
                    if item.hasWeeklyWindow, let wr = item.weeklyResetAtMs {
                        Text("周重置：\(TokenUsageFormatter.countdownFromMs(wr, nowMs: estimate.generatedAtMs))")
                            .font(.system(size: 10).monospacedDigit())
                            .foregroundStyle(.tertiary)
                    }
                }
            }
            .frame(minWidth: 200, maxWidth: .infinity, alignment: .leading)

            // 5h Bar
            VStack(alignment: .leading, spacing: 3) {
                HStack {
                    Text("5h").font(.system(size: 10)).foregroundStyle(.secondary)
                    Spacer()
                    Text("\(item.shortPercent)%")
                        .font(.system(size: 10.5, weight: .semibold).monospacedDigit())
                        .foregroundStyle(Color.quota(item.shortPercent, preferBlueWhenHealthy: true))
                }
                QuotaBar(percent: item.shortPercent, height: 4.5, preferBlue: true)
            }
            .frame(width: 96)

            // Weekly Bar
            VStack(alignment: .leading, spacing: 3) {
                HStack {
                    Text("周限额").font(.system(size: 10)).foregroundStyle(.secondary)
                    Spacer()
                    Text(item.hasWeeklyWindow ? "\(item.weeklyPercent)%" : "—")
                        .font(.system(size: 10.5, weight: .semibold).monospacedDigit())
                        .foregroundStyle(item.hasWeeklyWindow ? Color.quota(item.weeklyPercent, preferBlueWhenHealthy: false) : Color.secondary.opacity(0.6))
                }
                QuotaBar(percent: item.hasWeeklyWindow ? item.weeklyPercent : 100, height: 4.5, preferBlue: false)
                    .opacity(item.hasWeeklyWindow ? 1.0 : 0.35)
            }
            .frame(width: 96)

            // Per-account current stock runway
            VStack(alignment: .trailing, spacing: 2) {
                if item.isWeeklyBlockedNow {
                    Text("周限额耗尽")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Color(nsColor: .systemRed))
                } else if item.isExhaustedNow {
                    Text("5h 冷却中")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Color(nsColor: .systemOrange))
                } else if let h = item.stockRunwayHours {
                    Text("存量约 \(TokenUsageFormatter.compactRunwayDuration(hours: h))")
                        .font(.system(size: 11.5, weight: .semibold).monospacedDigit())
                        .foregroundStyle(.primary)
                } else {
                    Text("待测速")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                Text(String(format: "可用 ≈ $%.1f", item.immediateAvailableUsd))
                    .font(.system(size: 10).monospacedDigit())
                    .foregroundStyle(.tertiary)
            }
            .frame(width: 98, alignment: .trailing)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
    }

    private var instant15mSubtitle: String {
        if estimate.instant15mBurnRate.hasUsage {
            return "近 15m 瞬时：\(TokenUsageFormatter.tokenRatePerHour(displayedInstant15mRate))"
        }
        return "近 15m 暂无新调用"
    }

    private var tierDistributionText: String {
        estimate.tierBreakdown.map { "\($0.count)× \($0.label)" }.joined(separator: " · ")
    }

    private func multiplierBadge(_ m: Double) -> String {
        if m == floor(m) {
            return "\(Int(m))×"
        }
        return String(format: "%.1f×", m)
    }

    private var capacityFootnote: String {
        var parts: [String] = []
        if estimate.capacitySource == .calibrated {
            let spanText = estimate.calibrationSpanHours.map { String(format: "近 %.1fh", $0) } ?? "历史观测"
            parts.append(String(
                format: "容量口径：实测校准（%@ · 5h降幅 %.0f%% / 周降幅 %.0f%% · Pro 5h≈$%.1f / 周≈$%.1f）",
                spanText,
                estimate.calibrationFiveHourDrop,
                estimate.calibrationWeeklyDrop,
                estimate.proFiveHourCapacityUsd,
                estimate.proWeeklyCapacityUsd
            ))
        } else {
            parts.append(String(format: "容量口径：基准经验估算（Pro 5h≈$%.0f / 周≈$%.0f，随使用自动校准）", estimate.proFiveHourCapacityUsd, estimate.proWeeklyCapacityUsd))
        }
        var ignored: [String] = []
        if estimate.ignoredFreeCount > 0 { ignored.append("\(estimate.ignoredFreeCount) 免费") }
        if estimate.unavailablePaidCount > 0 { ignored.append("\(estimate.unavailablePaidCount) 不可用付费") }
        if estimate.ignoredUnknownCount > 0 { ignored.append("\(estimate.ignoredUnknownCount) 未识别套餐") }
        if !ignored.isEmpty {
            parts.append("已过滤：\(ignored.joined(separator: " / "))")
        }
        return parts.joined(separator: " · ")
    }
}

// MARK: - Accounts View Compact Runway Pill

struct AccountsHeaderRunwayPill: View {
    let estimate: PaidAccountRunwayEstimate
    let onTap: () -> Void

    @State private var hovering = false

    private var tint: Color {
        switch estimate.healthLevel {
        case .sustainable: return Color(nsColor: .systemGreen)
        case .healthy: return Color(nsColor: .systemBlue)
        case .warning: return Color(nsColor: .systemOrange)
        case .critical: return Color(nsColor: .systemRed)
        case .unavailable: return .secondary
        }
    }

    var body: some View {
        if estimate.eligiblePaidCount > 0 {
            Button(action: onTap) {
                HStack(spacing: 5) {
                    Image(systemName: "gauge.with.dots.needle.67percent")
                        .font(.system(size: 10.5, weight: .semibold))
                        .foregroundStyle(tint)
                    if let h = estimate.continuousRunwayHours, estimate.unavailableReason == nil {
                        Text("付费续航 \(TokenUsageFormatter.compactRunwayDuration(hours: h, isSustainable: estimate.isSustainable, horizonDays: PaidAccountRunwayEngine.horizonDays))")
                            .font(.system(size: 11, weight: .semibold).monospacedDigit())
                            .foregroundStyle(tint)
                        Text("·")
                            .foregroundStyle(tint.opacity(0.45))
                        Text(TokenUsageFormatter.tokenRatePerHour(estimate.activeBurnRate.tokensPerHour))
                            .font(.system(size: 10.5, weight: .medium).monospacedDigit())
                            .foregroundStyle(.secondary)
                    } else {
                        Text("\(estimate.eligiblePaidCount) 个付费池待测速")
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(.secondary)
                    }
                    Image(systemName: "chevron.right")
                        .font(.system(size: 8.5, weight: .semibold))
                        .foregroundStyle(.tertiary)
                }
                .padding(.horizontal, 8.5)
                .padding(.vertical, 3.5)
                .background(
                    Capsule().fill(tint.opacity(hovering ? 0.16 : 0.10))
                )
                .overlay(
                    Capsule().strokeBorder(tint.opacity(hovering ? 0.32 : 0.18), lineWidth: 0.8)
                )
            }
            .buttonStyle(.plain)
            .onHover { hovering = $0 }
            .help("基于 \(estimate.eligiblePaidCount) 个付费账号（已忽略 \(estimate.ignoredFreeCount) 个免费账号）与实时消耗速度预估，点击前往 Token 用量页查看详情")
        }
    }
}
