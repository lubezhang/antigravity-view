import AntigravityCore
import AppKit
import SwiftUI

// MARK: - Tokens

enum DS {
    enum Radius {
        static let small: CGFloat = 8
        static let button: CGFloat = 8
        static let well: CGFloat = 10
        static let card: CGFloat = 16
        static let large: CGFloat = 20
    }

    enum Space {
        static let xs: CGFloat = 4
        static let s: CGFloat = 8
        static let m: CGFloat = 12
        static let l: CGFloat = 16
        static let xl: CGFloat = 24
    }

    /// 页面内容的最大可读宽度，避免超宽屏下视觉散裂。
    static let pageMaxWidth: CGFloat = 1160
}

extension Color {
    /// 配额健康度语义色：≤20 红、≤55 橙、其余苹果绿；周池健康态支持使用系统蓝。
    static func quota(_ percent: Int, preferBlueWhenHealthy: Bool = false) -> Color {
        if percent <= 20 { return Color(nsColor: .systemRed) }
        if percent <= 55 { return Color(nsColor: .systemOrange) }
        return preferBlueWhenHealthy ? Color(nsColor: .systemBlue) : Color(nsColor: .systemGreen)
    }

    /// 主画布背景（浅色柔和系统灰 #F5F5F7，深色系统窗底）。
    static var canvasBackground: Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
                ? NSColor(calibratedRed: 0.11, green: 0.115, blue: 0.13, alpha: 1.0)
                : NSColor(calibratedRed: 0.96, green: 0.965, blue: 0.975, alpha: 1.0)
        })
    }

    /// 卡片表面（浅色纯白，深色微抬升深灰）。
    static var cardFill: Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
                ? NSColor(calibratedRed: 0.155, green: 0.16, blue: 0.18, alpha: 1.0)
                : NSColor.white
        })
    }

    /// 卡片内部配额井区底色。
    static var surfaceWell: Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
                ? NSColor(calibratedWhite: 1.0, alpha: 0.045)
                : NSColor(calibratedRed: 0.96, green: 0.965, blue: 0.975, alpha: 1.0)
        })
    }

    static var hairline: Color { Color.primary.opacity(0.085) }
}

// MARK: - Card

struct CardStyle: ViewModifier {
    var padding: CGFloat = DS.Space.l
    var highlighted: Bool = false
    var tint: Color = .accentColor
    var interactive: Bool = false
    @State private var hovering = false

    func body(content: Content) -> some View {
        content
            .padding(padding)
            .background(
                RoundedRectangle(cornerRadius: DS.Radius.card, style: .continuous)
                    .fill(Color.cardFill)
            )
            .overlay(
                RoundedRectangle(cornerRadius: DS.Radius.card, style: .continuous)
                    .strokeBorder(
                        highlighted ? tint.opacity(0.75) : (hovering && interactive ? Color.primary.opacity(0.16) : Color.hairline),
                        lineWidth: highlighted ? 1.5 : 1
                    )
            )
            .shadow(
                color: .black.opacity(hovering && interactive ? 0.08 : 0.035),
                radius: hovering && interactive ? 10 : 4,
                y: hovering && interactive ? 4 : 1.5
            )
            .onHover { h in
                guard interactive else { return }
                withAnimation(.easeOut(duration: 0.15)) { hovering = h }
            }
    }
}

extension View {
    func card(padding: CGFloat = DS.Space.l, highlighted: Bool = false, tint: Color = .accentColor, interactive: Bool = false) -> some View {
        modifier(CardStyle(padding: padding, highlighted: highlighted, tint: tint, interactive: interactive))
    }
}

// MARK: - Page scaffold

/// 所有主页面统一的标题区 + 可滚动内容容器。
struct PageScaffold<Actions: View, Content: View>: View {
    let title: String
    var subtitle: String? = nil
    var scrolls: Bool = true
    @ViewBuilder var actions: () -> Actions
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .center, spacing: DS.Space.m) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).font(.system(size: 24, weight: .bold, design: .rounded))
                    if let subtitle {
                        Text(subtitle).font(.system(size: 13)).foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: DS.Space.m)
                actions()
            }
            .frame(maxWidth: DS.pageMaxWidth, alignment: .leading)
            .padding(.horizontal, DS.Space.xl)
            .padding(.top, 20)
            .padding(.bottom, DS.Space.m)
            .frame(maxWidth: .infinity)

            if scrolls {
                ScrollView {
                    content()
                        .frame(maxWidth: DS.pageMaxWidth, alignment: .leading)
                        .padding(.horizontal, DS.Space.xl)
                        .padding(.bottom, DS.Space.xl)
                        .frame(maxWidth: .infinity)
                }
            } else {
                content()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Color.canvasBackground)
    }
}

extension PageScaffold where Actions == EmptyView {
    init(title: String, subtitle: String? = nil, scrolls: Bool = true, @ViewBuilder content: @escaping () -> Content) {
        self.title = title
        self.subtitle = subtitle
        self.scrolls = scrolls
        self.actions = { EmptyView() }
        self.content = content
    }
}

/// 区块标题：图标 + 标题 + 右侧附加内容。
struct SectionTitle<Trailing: View>: View {
    let title: String
    var icon: String? = nil
    var tint: Color = .secondary
    @ViewBuilder var trailing: () -> Trailing

    var body: some View {
        HStack(spacing: 6) {
            if let icon {
                Image(systemName: icon).font(.system(size: 12, weight: .semibold)).foregroundStyle(tint)
            }
            Text(title).font(.system(size: 15, weight: .semibold))
            Spacer(minLength: 8)
            trailing()
        }
    }
}

extension SectionTitle where Trailing == EmptyView {
    init(_ title: String, icon: String? = nil, tint: Color = .secondary) {
        self.title = title
        self.icon = icon
        self.tint = tint
        self.trailing = { EmptyView() }
    }
}

// MARK: - Buttons

/// 图标按钮：悬停时出现圆角底色。
struct IconButtonStyle: ButtonStyle {
    var size: CGFloat = 28
    var tint: Color? = nil
    var bordered: Bool = false
    @State private var hovering = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .medium))
            .foregroundStyle(tint ?? Color.primary.opacity(0.78))
            .frame(width: size, height: size)
            .background(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(bordered
                          ? Color.cardFill
                          : Color.primary.opacity(configuration.isPressed ? 0.14 : (hovering ? 0.08 : 0)))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .strokeBorder(bordered ? Color.primary.opacity(hovering ? 0.2 : 0.12) : .clear, lineWidth: 1)
            )
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
    }
}

extension ButtonStyle where Self == IconButtonStyle {
    static var icon: IconButtonStyle { IconButtonStyle() }
    static func icon(size: CGFloat = 28, tint: Color? = nil, bordered: Bool = false) -> IconButtonStyle {
        IconButtonStyle(size: size, tint: tint, bordered: bordered)
    }
}

/// 原生 macOS 圆角按钮（8pt 圆角，支持实心主按钮与浅底次级按钮，保持向后兼容）。
struct PillButton: View {
    let title: String
    var icon: String? = nil
    var loading: Bool = false
    var prominent: Bool = true
    var tint: Color = .accentColor
    var fullWidth: Bool = false
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if loading {
                    ProgressView().controlSize(.small).scaleEffect(0.7).frame(width: 14, height: 14)
                } else if let icon {
                    Image(systemName: icon).font(.system(size: 11.5, weight: .semibold))
                }
                Text(title).font(.system(size: 12.5, weight: .semibold))
            }
            .frame(maxWidth: fullWidth ? .infinity : nil)
            .padding(.horizontal, 13)
            .padding(.vertical, 6.5)
            .foregroundStyle(prominent ? Color.white : (tint == .secondary ? Color.primary : tint))
            .background(
                RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous)
                    .fill(
                        prominent
                            ? tint.opacity(hovering ? 0.88 : 1.0)
                            : (tint == .secondary ? Color.cardFill : tint.opacity(hovering ? 0.18 : 0.11))
                    )
            )
            .overlay(
                RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous)
                    .strokeBorder(
                        prominent ? .clear : Color.primary.opacity(hovering ? 0.18 : 0.11),
                        lineWidth: 1
                    )
            )
        }
        .buttonStyle(.plain)
        .disabled(loading)
        .onHover { hovering = $0 }
    }
}

/// 细描边轻量次级操作按钮（对应设计图中的「刷新全部」「刷新」「切换」按钮）。
struct OutlineActionButton: View {
    let title: String
    var icon: String? = nil
    var loading: Bool = false
    var compact: Bool = false
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if loading {
                    ProgressView().controlSize(.small).scaleEffect(0.65).frame(width: 12, height: 12)
                } else if let icon {
                    Image(systemName: icon).font(.system(size: compact ? 10.5 : 11.5, weight: .medium))
                }
                Text(title).font(.system(size: compact ? 12 : 12.5, weight: .medium))
            }
            .foregroundStyle(Color.primary.opacity(0.88))
            .padding(.horizontal, compact ? 10 : 12)
            .padding(.vertical, compact ? 4.5 : 6.5)
            .background(
                RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous)
                    .fill(hovering ? Color.primary.opacity(0.06) : Color.cardFill)
            )
            .overlay(
                RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous)
                    .strokeBorder(Color.primary.opacity(hovering ? 0.22 : 0.13), lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
        .disabled(loading)
        .onHover { hovering = $0 }
    }
}

// MARK: - Badges & Chips

struct Badge: View {
    let text: String
    var color: Color = .secondary
    var icon: String? = nil

    var body: some View {
        HStack(spacing: 3) {
            if let icon { Image(systemName: icon).font(.system(size: 8.5, weight: .bold)) }
            Text(text).font(.system(size: 10.5, weight: .semibold))
        }
        .padding(.horizontal, 7).padding(.vertical, 2.5)
        .background(color.opacity(0.13), in: Capsule())
        .foregroundStyle(color)
    }
}

struct TierBadge: View {
    let tier: NormalizedTier

    var body: some View {
        Badge(text: tier.label, color: color, icon: tier.tierClass == .ultra ? "sparkles" : nil)
    }

    private var color: Color {
        switch tier.tierClass {
        case .ultra: return .purple
        case .pro: return .blue
        default: return .secondary
        }
    }
}

struct FilterChip: View {
    let title: String
    let active: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 12, weight: active ? .semibold : .regular))
                .padding(.horizontal, 11).padding(.vertical, 5)
                .foregroundStyle(active ? Color.accentColor : Color.primary.opacity(0.82))
                .background(
                    Capsule().fill(active ? Color.accentColor.opacity(0.14) : Color.cardFill)
                )
                .overlay(
                    Capsule().strokeBorder(
                        active ? Color.accentColor.opacity(0.35) : Color.primary.opacity(hovering ? 0.18 : 0.10),
                        lineWidth: 1
                    )
                )
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
    }
}

struct StatusDot: View {
    let color: Color
    var pulsing: Bool = false
    @State private var pulse = false

    var body: some View {
        Circle().fill(color)
            .frame(width: 7.5, height: 7.5)
            .overlay(
                Circle().stroke(color.opacity(0.5), lineWidth: 2)
                    .scaleEffect(pulse ? 1.9 : 1).opacity(pulse ? 0 : (pulsing ? 0.8 : 0))
            )
            .onAppear {
                guard pulsing else { return }
                withAnimation(.easeOut(duration: 1.5).repeatForever(autoreverses: false)) { pulse = true }
            }
    }
}

// MARK: - Avatar

struct AccountAvatar: View {
    let email: String
    var size: CGFloat = 36
    var masked: Bool = false

    var body: some View {
        let seed = abs(email.lowercased().unicodeScalars.reduce(0) { ($0 &* 31) &+ Int($1.value) })
        let hue = Double(seed % 360) / 360.0
        let initial = masked ? "•" : String(email.first(where: { $0.isLetter || $0.isNumber }) ?? "?").uppercased()
        Text(initial)
            .font(.system(size: size * 0.42, weight: .bold, design: .rounded))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(
                LinearGradient(
                    colors: [
                        Color(hue: hue, saturation: 0.56, brightness: 0.88),
                        Color(hue: (hue + 0.07).truncatingRemainder(dividingBy: 1), saturation: 0.72, brightness: 0.68)
                    ],
                    startPoint: .topLeading, endPoint: .bottomTrailing
                ),
                in: Circle()
            )
            .overlay(Circle().strokeBorder(.white.opacity(0.22), lineWidth: 0.5))
    }
}

// MARK: - Quota visuals

struct QuotaBar: View {
    let percent: Int
    var height: CGFloat = 6
    var preferBlue: Bool = false

    var body: some View {
        let tint = Color.quota(percent, preferBlueWhenHealthy: preferBlue)
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(Color.primary.opacity(0.09))
                Capsule()
                    .fill(tint)
                    .frame(width: max(percent > 0 ? height : 0, geo.size.width * CGFloat(percent) / 100))
            }
        }
        .frame(height: height)
        .animation(.smooth(duration: 0.45), value: percent)
    }
}

struct QuotaRing: View {
    let percent: Int?
    var size: CGFloat = 56
    var lineWidth: CGFloat = 6
    var showLabel: Bool = true
    var showPercentSign: Bool = false
    var preferBlue: Bool = false

    var body: some View {
        ZStack {
            Circle().stroke(Color.primary.opacity(0.10), lineWidth: lineWidth)
            if let p = percent {
                Circle()
                    .trim(from: 0, to: CGFloat(p) / 100)
                    .stroke(
                        Color.quota(p, preferBlueWhenHealthy: preferBlue),
                        style: StrokeStyle(lineWidth: lineWidth, lineCap: .round)
                    )
                    .rotationEffect(.degrees(-90))
                    .animation(.smooth(duration: 0.6), value: p)
            }
            if showLabel {
                Text(percent.map { showPercentSign ? "\($0)%" : "\($0)" } ?? "—")
                    .font(.system(size: size * (showPercentSign ? 0.25 : 0.30), weight: .bold, design: .rounded).monospacedDigit())
                    .contentTransition(.numericText())
            }
        }
        .frame(width: size, height: size)
    }
}

/// 仪表盘 Hero 卡片专用大号环形配额表盘（84pt 环 + 主标题 + 重置倒计时）。
struct HeroQuotaRing: View {
    let title: String
    let percent: Int
    var resetTime: String = ""
    var preferBlue: Bool = false
    var size: CGFloat = 82

    var body: some View {
        VStack(spacing: 8) {
            QuotaRing(
                percent: percent,
                size: size,
                lineWidth: 7.5,
                showLabel: true,
                showPercentSign: true,
                preferBlue: preferBlue
            )
            VStack(spacing: 2) {
                Text(title)
                    .font(.system(size: 12.5, weight: .semibold))
                    .lineLimit(1)
                Text(ResetFormatter.remaining(resetTime) ?? "周期配额")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .frame(minWidth: 96)
    }
}

/// 单个配额窗口行：名称 + 百分比 + 进度条 + 重置倒计时。
struct QuotaWindowRow: View {
    let title: String
    let percent: Int
    var resetTime: String = ""
    var compact: Bool = false
    var preferBlue: Bool = false

    var body: some View {
        VStack(alignment: .leading, spacing: compact ? 3 : 4) {
            HStack(spacing: 6) {
                Text(title).font(.system(size: compact ? 11 : 12)).foregroundStyle(.secondary).lineLimit(1)
                Spacer(minLength: 4)
                if let reset = ResetFormatter.remaining(resetTime), !compact {
                    Text(reset).font(.system(size: 10.5)).foregroundStyle(.tertiary)
                }
                Text("\(percent)%")
                    .font(.system(size: compact ? 11 : 12, weight: .semibold).monospacedDigit())
                    .foregroundStyle(Color.quota(percent, preferBlueWhenHealthy: preferBlue))
            }
            QuotaBar(percent: percent, height: compact ? 4.5 : 5.5, preferBlue: preferBlue)
        }
    }
}

enum ResetFormatter {
    /// "2小时15分后重置" / "3天后重置" / "已重置"
    static func remaining(_ raw: String) -> String? {
        guard let ms = QuotaProjection.parseRFC3339Ms(raw) else { return nil }
        let secs = Int((Double(ms) / 1000.0) - Date().timeIntervalSince1970)
        if secs <= 0 { return "已重置" }
        let d = secs / 86_400, h = (secs % 86_400) / 3600, m = (secs % 3600) / 60
        if d >= 1 { return h > 0 ? "\(d)天\(h)小时后重置" : "\(d)天后重置" }
        if h >= 1 { return "\(h)小时\(m)分后重置" }
        return "\(max(1, m))分钟后重置"
    }

    /// 紧凑倒计时，适合列表与卡片小格展示："3时42分后" / "6天23时后" / "已刷新"
    static func compact(_ raw: String) -> String? {
        guard let ms = QuotaProjection.parseRFC3339Ms(raw) else { return nil }
        let secs = Int((Double(ms) / 1000.0) - Date().timeIntervalSince1970)
        if secs <= 0 { return "已刷新" }
        let d = secs / 86_400, h = (secs % 86_400) / 3600, m = (secs % 3600) / 60
        if d >= 1 { return h > 0 ? "\(d)天\(h)时后" : "\(d)天后" }
        if h >= 1 { return m > 0 ? "\(h)时\(m)分后" : "\(h)小时后" }
        return "\(max(1, m))分钟后"
    }

    /// 悬停精确时刻提示："预计 今天 18:15 刷新（3小时42分后重置）"
    static func exactTooltip(_ raw: String) -> String? {
        guard let ms = QuotaProjection.parseRFC3339Ms(raw) else { return nil }
        let target = Date(timeIntervalSince1970: Double(ms) / 1000.0)
        let fmt = DateFormatter()
        fmt.locale = Locale(identifier: "zh_CN")
        fmt.dateFormat = Calendar.current.isDateInToday(target) ? "今天 HH:mm" : "MM-dd HH:mm"
        let exact = fmt.string(from: target)
        if let rem = remaining(raw) {
            return "预计 \(exact) 刷新（\(rem)）"
        }
        return "预计 \(exact) 刷新"
    }
}

enum WindowLabel {
    static func period(_ w: QuotaSummaryWindow) -> String {
        let p = w.period.lowercased()
        if p.contains("5h") { return "5h" }
        if p.contains("week") { return "周" }
        if p.contains("day") { return "日" }
        return w.period.isEmpty ? w.id : w.period
    }

    static func isFiveHour(_ w: QuotaSummaryWindow) -> Bool {
        w.period.lowercased().contains("5h") || w.id.lowercased().contains("5h")
    }

    static func isWeekly(_ w: QuotaSummaryWindow) -> Bool {
        w.period.lowercased().contains("week") || w.id.lowercased().contains("week")
    }

    /// 窗口周期排序优先级：5 小时限额 (0) > 其他短周期 (1) > 周限额 (2)。
    static func periodSortRank(_ w: QuotaSummaryWindow) -> Int {
        if isFiveHour(w) { return 0 }
        if isWeekly(w) { return 2 }
        return 1
    }

    static func shortTitle(group: String, window: QuotaSummaryWindow) -> String {
        let g = group.trimmingCharacters(in: .whitespacesAndNewlines)
        let base: String
        let lower = (g + " " + window.id).lowercased()
        if lower.contains("claude") { base = "Claude" }
        else if lower.contains("gemini") { base = "Gemini" }
        else if lower.contains("carbon") { base = "Carbon" }
        else { base = g.isEmpty ? window.id : g }
        return "\(base) \(period(window))"
    }
}

struct HeroQuotaItem: Identifiable {
    let id: String
    let title: String
    let percent: Int
    let resetTime: String
    let isWeekly: Bool
}

/// 按模型家族归类的配额分组（Gemini / Claude / Carbon 等），组内已按 5h 优先排序。
struct QuotaFamilySection: Identifiable {
    let id: String
    let title: String
    let accentColor: Color
    let windows: [QuotaSummaryWindow]
}

extension Account {
    /// 摘要窗口列表（附所属组名），优先将 5 小时限额排在周限额前面。
    var effectiveQuotaWindows: [(group: String, window: QuotaSummaryWindow)] {
        guard let q = quota.map(QuotaProjection.effectiveNow) else { return [] }
        let raw = (q.quotaSummaryGroups ?? []).flatMap { g in g.windows.map { (group: g.name, window: $0) } }
        return raw.enumerated()
            .sorted { a, b in
                let ra = WindowLabel.periodSortRank(a.element.window)
                let rb = WindowLabel.periodSortRank(b.element.window)
                if ra != rb { return ra < rb }
                return a.offset < b.offset
            }
            .map(\.element)
    }

    /// 按家族（Gemini → Claude → Carbon → 其他）分组的配额结构，组内按 5h 优先 → 周限额排序。
    var effectiveQuotaFamilySections: [QuotaFamilySection] {
        guard let q = quota.map(QuotaProjection.effectiveNow) else { return [] }
        let raw = (q.quotaSummaryGroups ?? []).flatMap { g in g.windows.map { (group: g.name, window: $0) } }
        guard !raw.isEmpty else { return [] }

        var buckets: [String: (title: String, rank: Int, color: Color, windows: [QuotaSummaryWindow])] = [:]
        var orderKeys: [String] = []

        for item in raw {
            let lower = (item.group + " " + item.window.id).lowercased()
            let key: String
            let title: String
            let rank: Int
            let color: Color
            if lower.contains("gemini") {
                key = "gemini"; title = "Gemini"; rank = 0; color = Color(nsColor: .systemBlue)
            } else if lower.contains("claude") {
                key = "claude"; title = "Claude"; rank = 1; color = Color(nsColor: .systemOrange)
            } else if lower.contains("carbon") {
                key = "carbon"; title = "Carbon"; rank = 2; color = Color(nsColor: .systemTeal)
            } else {
                let fallback = item.group.trimmingCharacters(in: .whitespacesAndNewlines)
                let label = fallback.isEmpty ? "其他" : fallback
                key = "other-\(label.lowercased())"; title = label; rank = 3; color = .secondary
            }

            if buckets[key] == nil {
                buckets[key] = (title, rank, color, [])
                orderKeys.append(key)
            }
            buckets[key]?.windows.append(item.window)
        }

        return orderKeys.compactMap { key -> (rank: Int, idx: Int, section: QuotaFamilySection)? in
            guard let b = buckets[key], let idx = orderKeys.firstIndex(of: key) else { return nil }
            let sortedWindows = b.windows.enumerated()
                .sorted { a, c in
                    let ra = WindowLabel.periodSortRank(a.element)
                    let rc = WindowLabel.periodSortRank(c.element)
                    if ra != rc { return ra < rc }
                    return a.offset < c.offset
                }
                .map(\.element)
            return (b.rank, idx, QuotaFamilySection(id: key, title: b.title, accentColor: b.color, windows: sortedWindows))
        }
        .sorted { a, b in
            if a.rank != b.rank { return a.rank < b.rank }
            return a.idx < b.idx
        }
        .map(\.section)
    }

    /// 仪表盘 Hero 主卡最具代表性的最多 3 枚环形配额（优先 Claude 5h / Gemini 5h / Weekly）。
    var heroQuotaItems: [HeroQuotaItem] {
        let ws = effectiveQuotaWindows
        if !ws.isEmpty {
            var picked: [HeroQuotaItem] = []
            var usedIds = Set<String>()

            func appendFirst(where pred: ((group: String, window: QuotaSummaryWindow)) -> Bool, customTitle: String? = nil) {
                if let match = ws.first(where: { !usedIds.contains($0.window.id) && pred($0) }) {
                    usedIds.insert(match.window.id)
                    picked.append(HeroQuotaItem(
                        id: match.window.id,
                        title: customTitle ?? WindowLabel.shortTitle(group: match.group, window: match.window),
                        percent: match.window.percentage,
                        resetTime: match.window.resetTime,
                        isWeekly: WindowLabel.isWeekly(match.window)
                    ))
                }
            }

            appendFirst(where: { ($0.group + $0.window.id).lowercased().contains("claude") && !WindowLabel.isWeekly($0.window) }, customTitle: "Claude 5h")
            appendFirst(where: { ($0.group + $0.window.id).lowercased().contains("gemini") && !WindowLabel.isWeekly($0.window) }, customTitle: "Gemini 5h")
            appendFirst(where: { WindowLabel.isWeekly($0.window) })

            for item in ws where picked.count < 3 && !usedIds.contains(item.window.id) {
                usedIds.insert(item.window.id)
                picked.append(HeroQuotaItem(
                    id: item.window.id,
                    title: WindowLabel.shortTitle(group: item.group, window: item.window),
                    percent: item.window.percentage,
                    resetTime: item.window.resetTime,
                    isWeekly: WindowLabel.isWeekly(item.window)
                ))
            }
            return picked
        }

        guard let q = quota.map(QuotaProjection.effectiveNow), !q.models.isEmpty else { return [] }
        return q.models.prefix(3).map { m in
            HeroQuotaItem(
                id: m.name,
                title: m.displayName ?? m.name,
                percent: m.percentage,
                resetTime: m.resetTime,
                isWeekly: m.name.lowercased().contains("week")
            )
        }
    }

    /// 综合可用度：有摘要窗口取其均值，否则取模型均值；无数据返回 nil。
    var overallQuotaPercent: Int? {
        let ws = effectiveQuotaWindows
        if !ws.isEmpty { return ws.map(\.window.percentage).reduce(0, +) / ws.count }
        guard let q = quota.map(QuotaProjection.effectiveNow), !q.models.isEmpty else { return nil }
        return q.models.map(\.percentage).reduce(0, +) / q.models.count
    }
}

// MARK: - Empty state

struct EmptyStateView: View {
    let icon: String
    let title: String
    var message: String? = nil
    var actionTitle: String? = nil
    var action: (() -> Void)? = nil

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: icon)
                .font(.system(size: 34, weight: .light))
                .foregroundStyle(.tertiary)
                .padding(.bottom, 2)
            Text(title).font(.headline)
            if let message {
                Text(message).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 360)
            }
            if let actionTitle, let action {
                PillButton(title: actionTitle, action: action).padding(.top, 6)
            }
        }
        .frame(maxWidth: .infinity, minHeight: 240)
        .padding(DS.Space.xl)
    }
}

// MARK: - Toast

struct ToastView: View {
    let message: String

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
            Text(message).font(.system(size: 13, weight: .medium))
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.hairline, lineWidth: 1))
        .shadow(color: .black.opacity(0.15), radius: 14, y: 6)
    }
}

// MARK: - Keyboard hint

struct KeyCap: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(.system(size: 10.5, weight: .medium, design: .rounded))
            .foregroundStyle(.secondary)
            .padding(.horizontal, 5).padding(.vertical, 1.5)
            .background(RoundedRectangle(cornerRadius: 4, style: .continuous).fill(Color.primary.opacity(0.07)))
            .overlay(RoundedRectangle(cornerRadius: 4, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.5))
    }
}

// MARK: - Segmented-style form row

/// 设置类页面的分组卡片：标题 + 若干行。
struct FormCard<Content: View>: View {
    var title: String? = nil
    var icon: String? = nil
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.m) {
            if let title { SectionTitle(title, icon: icon) }
            VStack(alignment: .leading, spacing: DS.Space.m) { content() }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card()
    }
}

/// 设置页内使用的列式表单（标签在左、控件在右）。
struct SettingsForm<Content: View>: View {
    @ViewBuilder var content: () -> Content
    var body: some View {
        Form { content() }.formStyle(.columns)
    }
}

// MARK: - Refresh Motion & Shimmer Effects

/// 列表/配额区刷新时的柔和斜向流光扫过与轻呼吸动效。
struct RefreshShimmerModifier: ViewModifier {
    let active: Bool
    var cornerRadius: CGFloat = DS.Radius.well
    var tint: Color = Color(nsColor: .systemBlue)

    @State private var sweepPhase: CGFloat = -0.85
    @State private var pulseOpacity: Double = 1.0

    func body(content: Content) -> some View {
        content
            .opacity(active ? pulseOpacity : 1.0)
            .overlay {
                if active {
                    GeometryReader { geo in
                        let bandWidth = max(70, geo.size.width * 0.42)
                        LinearGradient(
                            colors: [
                                .clear,
                                tint.opacity(0.08),
                                Color.white.opacity(0.22),
                                tint.opacity(0.10),
                                .clear
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                        .frame(width: bandWidth)
                        .offset(x: sweepPhase * (geo.size.width + bandWidth))
                    }
                    .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
                    .allowsHitTesting(false)
                    .transition(.opacity)
                }
            }
            .onAppear {
                if active { startAnimations() }
            }
            .onChange(of: active) { _, isActive in
                if isActive {
                    startAnimations()
                } else {
                    withAnimation(.easeOut(duration: 0.22)) {
                        pulseOpacity = 1.0
                    }
                    sweepPhase = -0.85
                }
            }
    }

    private func startAnimations() {
        sweepPhase = -0.85
        pulseOpacity = 1.0
        withAnimation(.linear(duration: 1.35).repeatForever(autoreverses: false)) {
            sweepPhase = 1.25
        }
        withAnimation(.easeInOut(duration: 0.9).repeatForever(autoreverses: true)) {
            pulseOpacity = 0.80
        }
    }
}

extension View {
    func refreshShimmer(active: Bool, cornerRadius: CGFloat = DS.Radius.well, tint: Color = Color(nsColor: .systemBlue)) -> some View {
        modifier(RefreshShimmerModifier(active: active, cornerRadius: cornerRadius, tint: tint))
    }
}
