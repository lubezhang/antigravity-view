import AntigravityCore
import AntigravityServices
import SwiftUI

struct PaletteItem: Identifiable {
    let id: String
    let icon: String
    var iconTint: Color = .accentColor
    let title: String
    var subtitle: String? = nil
    var trailing: String? = nil
    var badge: String? = nil
    var badgeColor: Color = .secondary
    var percent: Int? = nil
    let group: String
    var keywords: String = ""
    let run: () -> Void
}

/// ⌘K 命令面板:搜索账号即切、跳转页面、执行常用操作。
struct CommandPaletteView: View {
    @Bindable var appState: AppState
    let extraActions: [PaletteItem]
    let onDismiss: () -> Void

    @State private var query = ""
    @State private var selection: String?
    @FocusState private var focused: Bool

    private var allItems: [PaletteItem] {
        var items: [PaletteItem] = []

        // 账号(当前账号排最前,其余按综合配额降序)
        let sorted = appState.accounts.sorted { a, b in
            if a.id == appState.currentAccountId { return true }
            if b.id == appState.currentAccountId { return false }
            return (a.overallQuotaPercent ?? -1) > (b.overallQuotaPercent ?? -1)
        }
        for acc in sorted {
            let tier = TierNormalizer.normalize(acc.quota.map(QuotaProjection.effectiveNow)?.subscriptionTier)
            let isCurrent = acc.id == appState.currentAccountId
            items.append(PaletteItem(
                id: "acc-\(acc.id)",
                icon: "person.crop.circle.fill",
                title: appState.displayEmail(for: acc),
                subtitle: isCurrent ? "当前账号" : (acc.name?.isEmpty == false ? acc.name : "切换到此账号"),
                badge: tier.label,
                badgeColor: tier.tierClass == .ultra ? .purple : (tier.tierClass == .pro ? .blue : .secondary),
                percent: acc.overallQuotaPercent,
                group: "账号",
                keywords: ([acc.email, acc.name ?? ""] + acc.tags).joined(separator: " "),
                run: { if !isCurrent { appState.quickSwitch(acc) } else { appState.showToast("已是当前账号") } }
            ))
        }

        // 操作
        items.append(PaletteItem(id: "act-recommend", icon: "wand.and.stars", iconTint: .green, title: "切换到推荐账号",
                                 subtitle: appState.recommendedAccount.map { appState.displayEmail(for: $0) } ?? "暂无推荐",
                                 trailing: "⇧⌘S", group: "操作", keywords: "recommend switch 推荐 智能",
                                 run: { appState.switchToRecommended() }))
        items.append(PaletteItem(id: "act-refresh", icon: "arrow.clockwise", title: "刷新全部配额", trailing: "⌘R",
                                 group: "操作", keywords: "refresh quota 刷新", run: { appState.refreshAllQuotas() }))
        items.append(PaletteItem(id: "act-speedtest", icon: "gauge.with.dots.needle.67percent", iconTint: .teal, title: "开始 Gemini 模型服务测速",
                                 subtitle: appState.speedTestConfig.endpoint.host,
                                 group: "操作", keywords: "speed test latency upload gemini 测速 延迟 上行",
                                 run: { appState.selectedSection = .speedTest; appState.startSpeedTest() }))
        items.append(PaletteItem(id: "act-add", icon: "plus.circle.fill", iconTint: .blue, title: "添加账号…", trailing: "⌘N",
                                 group: "操作", keywords: "add oauth import 添加 导入",
                                 run: { appState.selectedSection = .accounts; appState.addAccountRequested = true }))
        items.append(PaletteItem(id: "act-extract-rt", icon: "key.horizontal.fill", iconTint: .purple, title: "提取全部账号 Refresh Token (RT)…",
                                 subtitle: "查看、复制或导出每个账号的 RT",
                                 group: "操作", keywords: "rt refresh token extract copy export 提取 刷新令牌",
                                 run: { appState.selectedSection = .accounts; appState.extractRefreshTokensRequested = true }))
        items.append(PaletteItem(id: "act-autoswitch", icon: "arrow.triangle.2.circlepath",
                                 title: appState.config.autoSwitch.enabled ? "关闭自动切号" : "开启自动切号",
                                 group: "操作", keywords: "auto switch 自动切号",
                                 run: { appState.updateConfig { $0.autoSwitch.enabled.toggle() } }))
        items.append(contentsOf: extraActions)

        // 页面
        for sec in SidebarSection.allCases {
            items.append(PaletteItem(id: "nav-\(sec.rawValue)", icon: sec.icon, title: "前往 \(sec.title)",
                                     trailing: sec.shortcutDigit.map { "⌘\($0)" }, group: "页面",
                                     keywords: sec.rawValue, run: { appState.selectedSection = sec }))
        }
        return items
    }

    private var results: [PaletteItem] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return allItems }
        let tokens = q.split(separator: " ").map(String.init)
        return allItems.filter { item in
            let hay = (item.title + " " + (item.subtitle ?? "") + " " + item.keywords).lowercased()
            return tokens.allSatisfy { hay.contains($0) }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").font(.system(size: 16, weight: .medium)).foregroundStyle(.secondary)
                TextField("搜索账号、页面或操作…", text: $query)
                    .textFieldStyle(.plain)
                    .font(.system(size: 17))
                    .focused($focused)
                    .onSubmit { runSelected() }
                KeyCap("esc")
            }
            .padding(.horizontal, 16).padding(.vertical, 14)

            Divider()

            if results.isEmpty {
                Text("没有匹配的结果").font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 120)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 2) {
                            ForEach(groupedKeys, id: \.self) { key in
                                Text(key).font(.system(size: 11, weight: .semibold)).foregroundStyle(.tertiary)
                                    .padding(.horizontal, 10).padding(.top, 8).padding(.bottom, 2)
                                ForEach(results.filter { $0.group == key }) { item in
                                    row(item).id(item.id)
                                }
                            }
                        }
                        .padding(8)
                    }
                    .frame(maxHeight: 380)
                    .onChange(of: selection) { _, new in
                        if let new { proxy.scrollTo(new) }
                    }
                }
            }

            Divider()
            HStack(spacing: 14) {
                hint("↑↓", "选择"); hint("↵", "执行"); hint("esc", "关闭")
                Spacer()
                Text("\(results.count) 项").font(.caption).foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 14).padding(.vertical, 8)
        }
        .frame(width: 600)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Color.primary.opacity(0.12), lineWidth: 1))
        .shadow(color: .black.opacity(0.3), radius: 30, y: 12)
        .onAppear { focused = true; selection = results.first?.id }
        .onChange(of: query) { _, _ in selection = results.first?.id }
        .onKeyPress(.downArrow) { move(1); return .handled }
        .onKeyPress(.upArrow) { move(-1); return .handled }
        .onKeyPress(.escape) { onDismiss(); return .handled }
    }

    private var groupedKeys: [String] {
        var seen: [String] = []
        for r in results where !seen.contains(r.group) { seen.append(r.group) }
        return seen
    }

    private func hint(_ key: String, _ text: String) -> some View {
        HStack(spacing: 4) { KeyCap(key); Text(text).font(.caption).foregroundStyle(.tertiary) }
    }

    private func row(_ item: PaletteItem) -> some View {
        let selected = selection == item.id
        return HStack(spacing: 10) {
            Image(systemName: item.icon)
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(selected ? Color.white : item.iconTint)
                .frame(width: 28, height: 28)
                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(selected ? Color.white.opacity(0.2) : item.iconTint.opacity(0.13)))
            VStack(alignment: .leading, spacing: 1) {
                Text(item.title).font(.system(size: 13.5, weight: .medium)).lineLimit(1)
                if let sub = item.subtitle {
                    Text(sub).font(.system(size: 11.5)).foregroundStyle(selected ? Color.white.opacity(0.8) : Color.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            if let badge = item.badge {
                Text(badge).font(.system(size: 10, weight: .bold))
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background((selected ? Color.white : item.badgeColor).opacity(selected ? 0.22 : 0.14), in: Capsule())
                    .foregroundStyle(selected ? Color.white : item.badgeColor)
            }
            if let p = item.percent {
                Text("\(p)%").font(.system(size: 12, weight: .semibold).monospacedDigit())
                    .foregroundStyle(selected ? Color.white : Color.quota(p))
                    .frame(width: 38, alignment: .trailing)
            }
            if let t = item.trailing {
                Text(t).font(.system(size: 11, design: .rounded)).foregroundStyle(selected ? Color.white.opacity(0.8) : Color.secondary)
            }
        }
        .foregroundStyle(selected ? Color.white : Color.primary)
        .padding(.horizontal, 10).padding(.vertical, 6)
        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(selected ? Color.accentColor : Color.clear))
        .contentShape(Rectangle())
        .onTapGesture { selection = item.id; runSelected() }
        .onHover { if $0 { selection = item.id } }
    }

    private func move(_ delta: Int) {
        let ids = results.map(\.id)
        guard !ids.isEmpty else { return }
        let cur = ids.firstIndex(where: { $0 == selection }) ?? 0
        selection = ids[(cur + delta + ids.count) % ids.count]
    }

    private func runSelected() {
        guard let item = results.first(where: { $0.id == selection }) ?? results.first else { return }
        onDismiss()
        DispatchQueue.main.async { item.run() }
    }
}
