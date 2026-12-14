import AntigravityCore
import AntigravityServices
import AppKit
import SwiftUI

/// Non-interactive subview overlaying `NSStatusBarButton` for pixel-aligned single or two-line stacked quota rendering.
final class NativeMenuQuotaTitleView: NSView {
    var attributedText: NSAttributedString? {
        didSet { needsDisplay = true }
    }

    override var isFlipped: Bool { true }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func draw(_ dirtyRect: NSRect) {
        guard let attr = attributedText else { return }
        let size = attr.size()
        let y = floor((bounds.height - size.height) / 2.0)
        attr.draw(in: NSRect(x: 0, y: max(0, y), width: bounds.width, height: ceil(size.height)))
    }
}

/// Native macOS Menu Bar controller:
/// - Variable-length `NSStatusItem` with horizontal or 2-line stacked `NSTextTab`-aligned quota readout
/// - Click opens borderless rounded `310pt` `NSPanel` popover with account pager, quota bars, and quick switch
@MainActor
public final class MenuBarController: NSObject {
    private let appState: AppState
    private let onOpenMainWindow: () -> Void

    private var statusItem: NSStatusItem?
    private var titleOverlayView: NativeMenuQuotaTitleView?
    private var panel: NSPanel?
    private var clickOutsideMonitor: Any?

    public init(
        appState: AppState,
        onOpenMainWindow: @escaping () -> Void
    ) {
        self.appState = appState
        self.onOpenMainWindow = onOpenMainWindow
        super.init()
        setupStatusItem()
        refresh()
    }

    private func setupStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let btn = item.button {
            btn.image = MenuBarBrandIcon.makeTemplateImage()
            btn.image?.accessibilityDescription = "Antigravity View"
            btn.imagePosition = .imageLeading
            btn.target = self
            btn.action = #selector(togglePanel)

            let overlay = NativeMenuQuotaTitleView(frame: btn.bounds)
            overlay.autoresizingMask = [.width, .height]
            btn.addSubview(overlay)
            self.titleOverlayView = overlay
        }
        self.statusItem = item
    }

    public func refresh() {
        guard let item = statusItem, let btn = item.button else { return }
        let cfg = appState.config
        guard cfg.menuBarQuotaEnabled else {
            btn.attributedTitle = NSAttributedString(string: "")
            titleOverlayView?.attributedText = nil
            return
        }

        let current = appState.currentAccount
        let prefix: String
        if cfg.menuBarShowAccountPrefix, let email = current?.email {
            let local = email.split(separator: "@").first.map(String.init) ?? email
            prefix = String(local.prefix(4)) + " "
        } else {
            prefix = ""
        }

        let metrics = computeStatusBarMetrics(account: current, metricFilter: cfg.menuBarAntigravityMetric)
        if cfg.menuBarQuotaLayout == .stacked && metrics.count == 2 {
            let rendered = buildStackedAttributedString(prefix: prefix, first: metrics[0], second: metrics[1], buttonHeight: btn.bounds.height)
            // Transparent attributedTitle preserves AppKit native variable-width calculation
            let transparent = NSMutableAttributedString(attributedString: rendered)
            transparent.addAttribute(.foregroundColor, value: NSColor.clear, range: NSRange(location: 0, length: transparent.length))
            btn.attributedTitle = transparent
            titleOverlayView?.attributedText = rendered
            let iconOffset: CGFloat = (btn.image?.size.width ?? 18) + 6
            titleOverlayView?.frame = NSRect(x: iconOffset, y: 0, width: max(0, btn.bounds.width - iconOffset), height: btn.bounds.height)
        } else {
            titleOverlayView?.attributedText = nil
            let single = buildHorizontalAttributedString(prefix: prefix, metrics: metrics)
            btn.attributedTitle = single
        }
    }

    private func computeStatusBarMetrics(account: Account?, metricFilter: String) -> [(label: String, pct: Int)] {
        guard let acc = account, let rawQ = acc.quota else { return [("AG", -1)] }
        let q = QuotaProjection.effectiveNow(rawQ)
        let windows = (q.quotaSummaryGroups ?? []).flatMap(\.windows)

        if !metricFilter.isEmpty {
            if let hit = windows.first(where: { $0.id.caseInsensitiveCompare(metricFilter) == .orderedSame }) {
                return [(shortLabel(hit.id), hit.percentage)]
            }
            if let hit = q.models.first(where: { $0.name.caseInsensitiveCompare(metricFilter) == .orderedSame }) {
                return [(shortLabel(hit.name), hit.percentage)]
            }
        }

        // Default: Gemini 5h & Claude 5h for stacked, or lowest overall
        let gem5 = windows.first { $0.id.lowercased() == "gemini:5h" }
        let claude5 = windows.first { $0.id.lowercased() == "claude:5h" }
        if appState.config.menuBarQuotaLayout == .stacked, let g = gem5, let c = claude5 {
            return [("G5", g.percentage), ("C5", c.percentage)]
        }
        if let minWin = windows.min(by: { $0.percentage < $1.percentage }) {
            return [(shortLabel(minWin.id), minWin.percentage)]
        }
        if let minMod = q.models.min(by: { $0.percentage < $1.percentage }) {
            return [(shortLabel(minMod.name), minMod.percentage)]
        }
        return [("AG", -1)]
    }

    private func shortLabel(_ id: String) -> String {
        switch id.lowercased() {
        case "gemini:5h": return "G5"
        case "gemini:weekly": return "GW"
        case "claude:5h": return "C5"
        case "claude:weekly": return "CW"
        case "carbon:weekly": return "CB"
        default: return String(id.prefix(3)).uppercased()
        }
    }

    private func colorForPercent(_ pct: Int) -> NSColor {
        if pct < 0 { return .secondaryLabelColor }
        if pct <= 30 { return .systemRed }
        if pct <= 60 { return .systemOrange }
        return .systemGreen
    }

    private func buildHorizontalAttributedString(prefix: String, metrics: [(label: String, pct: Int)]) -> NSAttributedString {
        let font = NSFont.monospacedDigitSystemFont(ofSize: NSFont.systemFontSize - 1, weight: .medium)
        let out = NSMutableAttributedString()
        if !prefix.isEmpty {
            out.append(NSAttributedString(string: prefix, attributes: [.font: font, .foregroundColor: NSColor.labelColor]))
        }
        for (idx, m) in metrics.enumerated() {
            if idx > 0 {
                out.append(NSAttributedString(string: " · ", attributes: [.font: font, .foregroundColor: NSColor.secondaryLabelColor]))
            }
            let valText = m.pct < 0 ? "—" : "\(m.pct)%"
            out.append(NSAttributedString(string: "\(m.label) ", attributes: [.font: font, .foregroundColor: NSColor.secondaryLabelColor]))
            out.append(NSAttributedString(string: valText, attributes: [.font: font, .foregroundColor: colorForPercent(m.pct)]))
        }
        return out
    }

    private func buildStackedAttributedString(
        prefix: String,
        first: (label: String, pct: Int),
        second: (label: String, pct: Int),
        buttonHeight: CGFloat
    ) -> NSAttributedString {
        let availH = max(22, buttonHeight)
        let compactSize = max(9.5, min(10.5, floor((availH - 2) / 2.0) - 1.0))
        let font = NSFont.monospacedDigitSystemFont(ofSize: compactSize, weight: .medium)

        let prefixWidth = ceil((prefix as NSString).size(withAttributes: [.font: font]).width)
        let maxLabelW = max(
            ceil((first.label as NSString).size(withAttributes: [.font: font]).width),
            ceil((second.label as NSString).size(withAttributes: [.font: font]).width)
        )
        let maxAmtW = ceil(("100%" as NSString).size(withAttributes: [.font: font]).width)
        let tabStopPos = ceil(prefixWidth + maxLabelW + 4 + maxAmtW)
        let rightTab = NSTextTab(textAlignment: .right, location: tabStopPos)

        let p1 = NSMutableParagraphStyle()
        p1.minimumLineHeight = compactSize + 1
        p1.maximumLineHeight = compactSize + 1
        p1.tabStops = [rightTab]

        let p2 = NSMutableParagraphStyle()
        p2.minimumLineHeight = compactSize + 1
        p2.maximumLineHeight = compactSize + 1
        p2.firstLineHeadIndent = prefixWidth
        p2.tabStops = [rightTab]

        let out = NSMutableAttributedString()
        if !prefix.isEmpty {
            out.append(NSAttributedString(string: prefix, attributes: [.font: font, .foregroundColor: NSColor.labelColor, .paragraphStyle: p1]))
        }
        let v1 = first.pct < 0 ? "—" : "\(first.pct)%"
        out.append(NSAttributedString(string: "\(first.label)\t", attributes: [.font: font, .foregroundColor: NSColor.secondaryLabelColor, .paragraphStyle: p1]))
        out.append(NSAttributedString(string: "\(v1)\n", attributes: [.font: font, .foregroundColor: colorForPercent(first.pct), .paragraphStyle: p1]))

        let v2 = second.pct < 0 ? "—" : "\(second.pct)%"
        out.append(NSAttributedString(string: "\(second.label)\t", attributes: [.font: font, .foregroundColor: NSColor.secondaryLabelColor, .paragraphStyle: p2]))
        out.append(NSAttributedString(string: v2, attributes: [.font: font, .foregroundColor: colorForPercent(second.pct), .paragraphStyle: p2]))
        return out
    }

    @objc private func togglePanel() {
        if let p = panel, p.isVisible {
            closePanel()
        } else {
            showPanel()
        }
    }

    private func showPanel() {
        guard let btn = statusItem?.button, let btnWin = btn.window else { return }
        let width: CGFloat = 330
        let height: CGFloat = 440
        let panel = self.panel ?? makePanel(size: NSSize(width: width, height: height))
        self.panel = panel

        let rootView = NativeMenuPopoverView(
            appState: appState,
            onOpenMainWindow: { [weak self] in
                self?.closePanel()
                self?.onOpenMainWindow()
            },
            onQuit: { NSApp.terminate(nil) }
        )
        panel.contentView = NSHostingView(rootView: rootView)

        let btnRect = btnWin.convertToScreen(btn.convert(btn.bounds, to: nil))
        let screen = btnWin.screen ?? NSScreen.main ?? NSScreen.screens.first!
        let vis = screen.visibleFrame
        let x = min(max(vis.minX + 6, btnRect.midX - width / 2), vis.maxX - width - 6)
        let y = max(vis.minY + 6, btnRect.minY - height - 4)
        panel.setFrame(NSRect(x: x, y: y, width: width, height: height), display: true)
        panel.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        clickOutsideMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            Task { @MainActor in self?.closePanel() }
        }
    }

    private func closePanel() {
        panel?.orderOut(nil)
        if let mon = clickOutsideMonitor {
            NSEvent.removeMonitor(mon)
            clickOutsideMonitor = nil
        }
    }

    private func makePanel(size: NSSize) -> NSPanel {
        let p = NSPanel(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.nonactivatingPanel, .borderless],
            backing: .buffered,
            defer: false
        )
        p.level = .statusBar
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        return p
    }
}

struct NativeMenuPopoverView: View {
    @Bindable var appState: AppState
    let onOpenMainWindow: () -> Void
    let onQuit: () -> Void

    private var others: [Account] {
        let recId = appState.recommendedAccount?.id
        return appState.accounts
            .filter { $0.id != appState.currentAccount?.id }
            .sorted { a, b in
                if a.id == recId { return true }
                if b.id == recId { return false }
                return (a.overallQuotaPercent ?? -1) > (b.overallQuotaPercent ?? -1)
            }
    }

    var body: some View {
        VStack(spacing: 0) {
            currentSection
            Divider().opacity(0.55)

            if appState.accounts.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "person.crop.circle.badge.plus").font(.system(size: 28, weight: .light)).foregroundStyle(.tertiary)
                    Text("尚未添加账号").font(.callout).foregroundStyle(.secondary)
                    PillButton(title: "打开主窗口添加", icon: "plus", action: onOpenMainWindow)
                }
                .frame(maxWidth: .infinity, minHeight: 150)
            } else if others.isEmpty {
                Text("没有其他账号可切换").font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 80)
            } else {
                HStack {
                    Text("切换至")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(.secondary)
                    Spacer()
                    if let rec = appState.recommendedAccount {
                        HStack(spacing: 3) {
                            Image(systemName: "star.fill").font(.system(size: 8.5))
                            Text("推荐 · \(appState.displayEmail(for: rec))").font(.system(size: 10.5)).lineLimit(1)
                        }
                        .foregroundStyle(.green)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.top, 10)
                .padding(.bottom, 4)

                ScrollView {
                    VStack(spacing: 2) {
                        ForEach(others) { acc in
                            MenuSwitchRow(
                                email: appState.displayEmail(for: acc),
                                rawEmail: acc.email,
                                percent: acc.overallQuotaPercent,
                                recommended: acc.id == appState.recommendedAccount?.id,
                                switching: appState.switchingAccountId == acc.id,
                                disabled: acc.pendingOAuth || acc.disabled
                            ) { appState.quickSwitchFromMenuBar(acc) }
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                }
            }

            Divider().opacity(0.55)
            footer
        }
        .frame(width: 330, height: 440)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Color.primary.opacity(0.14), lineWidth: 0.7))
    }

    private var currentSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let acc = appState.currentAccount {
                let q = acc.quota.map(QuotaProjection.effectiveNow)
                let tier = TierNormalizer.normalize(q?.subscriptionTier)
                let items = acc.heroQuotaItems

                HStack(spacing: 10) {
                    AccountAvatar(email: acc.email, size: 40)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(appState.displayEmail(for: acc))
                            .font(.system(size: 13.5, weight: .semibold))
                            .lineLimit(1)
                        HStack(spacing: 6) {
                            HStack(spacing: 4) {
                                StatusDot(color: .green)
                                Text("当前").font(.system(size: 11)).foregroundStyle(.secondary)
                            }
                            TierBadge(tier: tier)
                            if let creds = q?.totalAvailableCredits, creds > 0 {
                                Badge(text: "积分 \(Int(creds))", color: .teal)
                            }
                        }
                    }
                    Spacer(minLength: 4)
                    QuotaRing(percent: acc.overallQuotaPercent, size: 46, lineWidth: 4.5, showPercentSign: true)
                }

                if !items.isEmpty {
                    HStack(spacing: 10) {
                        ForEach(items) { item in
                            VStack(alignment: .leading, spacing: 4) {
                                Text(item.title)
                                    .font(.system(size: 10.5, weight: .medium))
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                HStack(spacing: 5) {
                                    QuotaBar(percent: item.percent, height: 4.5, preferBlue: item.isWeekly)
                                    Text("\(item.percent)%")
                                        .font(.system(size: 10.5, weight: .semibold).monospacedDigit())
                                        .foregroundStyle(Color.quota(item.percent, preferBlueWhenHealthy: item.isWeekly))
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                } else {
                    Text("暂无配额快照，点击下方刷新")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var footer: some View {
        HStack(spacing: 4) {
            OutlineActionButton(title: "主窗口", compact: true, action: onOpenMainWindow)
            Spacer()
            Button { appState.refreshAllQuotas() } label: { Image(systemName: "arrow.clockwise") }
                .buttonStyle(.icon(size: 26)).help("刷新全部配额").disabled(appState.isRefreshingAll)
            Button(action: onQuit) { Image(systemName: "power") }
                .buttonStyle(.icon(size: 26, tint: .red)).help("退出")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }
}

struct MenuSwitchRow: View {
    let email: String
    let rawEmail: String
    let percent: Int?
    let recommended: Bool
    let switching: Bool
    let disabled: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Text(email)
                    .font(.system(size: 12.5, weight: recommended ? .medium : .regular))
                    .lineLimit(1)
                if recommended {
                    Image(systemName: "star.fill")
                        .font(.system(size: 9.5))
                        .foregroundStyle(.green)
                }
                Spacer(minLength: 8)
                if switching {
                    ProgressView().controlSize(.small).scaleEffect(0.7)
                } else if hovering && !disabled {
                    Text("切换")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(Color.accentColor)
                        .frame(width: 92, alignment: .trailing)
                } else if let p = percent {
                    QuotaBar(percent: p, height: 5).frame(width: 56)
                    Text("\(p)%")
                        .font(.system(size: 11.5, weight: .semibold).monospacedDigit())
                        .foregroundStyle(Color.quota(p))
                        .frame(width: 34, alignment: .trailing)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 7)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(hovering ? Color.primary.opacity(0.08) : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .opacity(disabled ? 0.5 : 1)
        .onHover { hovering = $0 }
    }
}
