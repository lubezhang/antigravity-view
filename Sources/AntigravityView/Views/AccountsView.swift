import AntigravityCore
import AntigravityServices
import AppKit
import SwiftUI
import UniformTypeIdentifiers

private enum AccountTierFilter: String, CaseIterable, Identifiable {
    case ultra = "ULTRA"
    case pro = "PRO"
    case plus = "PLUS"
    case free = "FREE"

    var id: String { rawValue }

    func matches(_ tier: NormalizedTier) -> Bool {
        switch self {
        case .ultra: return tier.tierClass == .ultra
        case .pro: return tier.tierClass == .pro && !tier.isPlus
        case .plus: return tier.isPlus
        case .free: return tier.tierClass == .free
        }
    }
}

struct AccountsView: View {
    @Bindable var appState: AppState

    @State private var searchText = ""
    @State private var selectedTierFilter: AccountTierFilter? = nil
    @State private var selectedTagFilter: String? = nil
    @State private var sortMode: String = "tier" // tier | quota | created | switched
    @State private var selectedIds: Set<String> = []

    @State private var showAddModal = false
    @State private var showExtractRTSheet = false
    @State private var extractRTTargetIds: Set<String>? = nil
    @State private var showRecycleBin = false
    @State private var showSwitchHistory = false
    @State private var switchTargetAccount: Account?
    @State private var notesTargetAccount: Account?
    @State private var errorTargetAccount: Account?
    @State private var showExportSensitive = false
    @State private var activeBatchDeleteJob: BatchDeleteJob?

    private var healthyCount: Int {
        appState.accounts.filter { !$0.disabled && !$0.pendingOAuth }.count
    }

    private func normalizedTier(for acc: Account) -> NormalizedTier {
        TierNormalizer.normalize(acc.quota.map(QuotaProjection.effectiveNow)?.subscriptionTier ?? acc.quota?.subscriptionTier)
    }

    private var filteredAccounts: [Account] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        var list = appState.accounts.filter { acc in
            if !query.isEmpty {
                let matchEmail = acc.email.lowercased().contains(query)
                let matchName = (acc.name ?? "").lowercased().contains(query)
                let matchTag = acc.tags.contains { $0.contains(query) }
                if !matchEmail && !matchName && !matchTag { return false }
            }
            if let tierFilter = selectedTierFilter {
                if !tierFilter.matches(normalizedTier(for: acc)) { return false }
            }
            if let tag = selectedTagFilter, !acc.tags.contains(tag) {
                return false
            }
            return true
        }

        let currentId = appState.currentAccountId
        list.sort { a, b in
            // 1. 当前生效账号永远置顶在列表最上面
            let aCur = a.id == currentId
            let bCur = b.id == currentId
            if aCur != bCur { return aCur }

            // 2. 次级排序规则
            switch sortMode {
            case "quota":
                let qa = averageQuota(a), qb = averageQuota(b)
                if qa != qb { return qa > qb }
            case "created":
                if a.createdAt != b.createdAt { return a.createdAt > b.createdAt }
            case "switched":
                let sa = a.lastSwitchedAt ?? 0, sb = b.lastSwitchedAt ?? 0
                if sa != sb { return sa > sb }
            default:
                break
            }

            // 3. 默认排序：Ultra > Pro > Plus > Free > Unknown，同级按配额降序、邮箱升序
            let ra = normalizedTier(for: a).sortRank
            let rb = normalizedTier(for: b).sortRank
            if ra != rb { return ra < rb }

            let qa = averageQuota(a), qb = averageQuota(b)
            if qa != qb { return qa > qb }

            return a.email.localizedCaseInsensitiveCompare(b.email) == .orderedAscending
        }
        return list
    }

    private var hasActiveFilter: Bool {
        selectedTierFilter != nil || selectedTagFilter != nil || !searchText.isEmpty
    }

    private var activeSelectedInFilter: [Account] {
        filteredAccounts.filter { selectedIds.contains($0.id) }
    }

    private var isAnyAccountRefreshing: Bool {
        appState.isRefreshingAll || !appState.refreshingAccountIds.isEmpty
    }

    var body: some View {
        ZStack(alignment: .bottom) {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    header

                    if appState.config.showDesktopQuickBar {
                        desktopQuickBar
                    }

                    if let job = activeBatchDeleteJob, job.status != .completed {
                        batchDeleteProgressBanner(job)
                    }

                    if appState.accounts.isEmpty {
                        EmptyStateView(
                            icon: "person.crop.circle.badge.plus",
                            title: "还没有托管账号",
                            message: "通过 OAuth 登录、Token、批量文本或从本机客户端 / ~/.cockpit_tools 导入你的 Antigravity 账号。",
                            actionTitle: "添加账号"
                        ) {
                            showAddModal = true
                        }
                        .card()
                    } else {
                        filterBar

                        if filteredAccounts.isEmpty {
                            EmptyStateView(
                                icon: "magnifyingglass",
                                title: "没有符合条件的账号",
                                message: "试试清除筛选条件或更换关键词。",
                                actionTitle: "清除筛选"
                            ) {
                                searchText = ""
                                selectedTierFilter = nil
                                selectedTagFilter = nil
                            }
                            .card()
                        } else {
                            Group {
                                switch appState.config.accountsViewMode {
                                case .grid: gridView
                                case .list: listView
                                case .compact: compactView
                                }
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, DS.Space.xl)
                .padding(.top, 20)
                .padding(.bottom, activeSelectedInFilter.isEmpty ? DS.Space.xl : 84)
            }
            .background(Color.canvasBackground)

            if !activeSelectedInFilter.isEmpty {
                batchActionBar
                    .padding(.bottom, 18)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .animation(.spring(duration: 0.3), value: activeSelectedInFilter.isEmpty)
        .animation(.easeInOut(duration: 0.22), value: isAnyAccountRefreshing)
        .onChange(of: appState.addAccountRequested) { _, v in
            if v { showAddModal = true; appState.addAccountRequested = false }
        }
        .onChange(of: appState.extractRefreshTokensRequested) { _, v in
            if v {
                extractRTTargetIds = nil
                showExtractRTSheet = true
                appState.extractRefreshTokensRequested = false
            }
        }
        .onAppear {
            if appState.addAccountRequested { showAddModal = true; appState.addAccountRequested = false }
            if appState.extractRefreshTokensRequested {
                extractRTTargetIds = nil
                showExtractRTSheet = true
                appState.extractRefreshTokensRequested = false
            }
        }
        .sheet(isPresented: $showAddModal) { AddAccountSheetView(appState: appState) }
        .sheet(isPresented: $showExtractRTSheet) {
            RefreshTokenExtractorSheetView(appState: appState, targetAccountIds: extractRTTargetIds)
        }
        .sheet(isPresented: $showRecycleBin) { RecycleBinSheetView(appState: appState) }
        .sheet(isPresented: $showSwitchHistory) { SwitchHistorySheetView(appState: appState) }
        .sheet(item: $switchTargetAccount) { acc in LaunchSwitchSheetView(appState: appState, account: acc) }
        .sheet(item: $notesTargetAccount) { acc in AccountNotesAnd2FASheetView(appState: appState, account: acc) }
        .sheet(item: $errorTargetAccount) { acc in AccountErrorDetailSheetView(account: acc) }
    }

    // MARK: - Header & Filter Bar

    private var header: some View {
        HStack(alignment: .center, spacing: 8) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 10) {
                    Text("账号总览")
                        .font(.system(size: 24, weight: .bold, design: .rounded))
                    if isAnyAccountRefreshing {
                        HStack(spacing: 5) {
                            ContinuousSpinningIcon(
                                symbol: "arrow.clockwise",
                                fontSize: 10,
                                weight: .semibold,
                                color: Color(nsColor: .systemBlue)
                            )
                            Text(appState.isRefreshingAll
                                 ? "正在刷新全部配额…"
                                 : "正在刷新 \(appState.refreshingAccountIds.count) 个账号…")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(Color(nsColor: .systemBlue))
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(Capsule().fill(Color(nsColor: .systemBlue).opacity(0.11)))
                        .transition(.opacity.combined(with: .scale(scale: 0.92)))
                    }
                }
                HStack(spacing: 10) {
                    Text(hasActiveFilter
                         ? "匹配 \(filteredAccounts.count) / \(appState.accounts.count) 个账号"
                         : "\(appState.accounts.count) 个账号 · \(healthyCount) 个健康可用")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)

                    AccountsHeaderRunwayPill(estimate: appState.paidRunwayEstimate) {
                        appState.selectedSection = .tokenUsage
                    }
                }
            }
            Spacer(minLength: DS.Space.m)

            if DataPaths.resolveCockpitToolsReadOnly() != nil && appState.accounts.isEmpty {
                OutlineActionButton(title: "导入 ~/.cockpit_tools", icon: "square.and.arrow.down") {
                    if let report = try? appState.importService.importFromCockpitToolsReadOnly() {
                        appState.reloadAllData()
                        appState.showToast("已只读导入 \(report.importedCount) 个账号及分组/2FA/历史数据")
                    }
                }
            }

            Button { showSwitchHistory = true } label: { Image(systemName: "clock.arrow.circlepath") }
                .buttonStyle(.icon(size: 30, bordered: true))
                .help("切号历史审计 (最近 200 条)")

            Button { showRecycleBin = true } label: { Image(systemName: "trash") }
                .buttonStyle(.icon(size: 30, bordered: true))
                .help("回收站")

            PillButton(title: "添加账号", icon: "plus") { showAddModal = true }
        }
    }

    private var filterBar: some View {
        HStack(spacing: 8) {
            // Compact search box
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                TextField("筛选账号…", text: $searchText)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12.5))
                if !searchText.isEmpty {
                    Button { searchText = "" } label: {
                        Image(systemName: "xmark.circle.fill").foregroundStyle(.tertiary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 10)
            .frame(width: 210, height: 30)
            .background(RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous).fill(Color.cardFill))
            .overlay(RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous).strokeBorder(Color.primary.opacity(0.11), lineWidth: 1))

            // Tier dropdown pill
            Menu {
                Picker("", selection: $selectedTierFilter) {
                    Text("全部套餐").tag(Optional<AccountTierFilter>.none)
                    Text("ULTRA").tag(Optional(AccountTierFilter.ultra))
                    Text("PRO").tag(Optional(AccountTierFilter.pro))
                    Text("PLUS").tag(Optional(AccountTierFilter.plus))
                    Text("FREE").tag(Optional(AccountTierFilter.free))
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } label: {
                dropdownChip(selectedTierFilter.map { $0.rawValue } ?? "全部套餐", active: selectedTierFilter != nil)
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .fixedSize()

            // Sort dropdown pill
            Menu {
                Picker("", selection: $sortMode) {
                    Text("按套餐等级").tag("tier")
                    Text("按配额排序").tag("quota")
                    Text("创建时间").tag("created")
                    Text("最近切换").tag("switched")
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } label: {
                dropdownChip(sortLabel, active: sortMode != "tier")
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .fixedSize()

            Spacer(minLength: 8)

            Picker("", selection: Binding(
                get: { appState.config.accountsViewMode },
                set: { v in appState.updateConfig { $0.accountsViewMode = v } }
            )) {
                Image(systemName: "square.grid.2x2").tag(AccountViewMode.grid)
                Image(systemName: "list.bullet").tag(AccountViewMode.list)
                Image(systemName: "line.3.horizontal").tag(AccountViewMode.compact)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .frame(width: 102)
        }
    }

    private var sortLabel: String {
        switch sortMode {
        case "quota": return "排序: 配额"
        case "created": return "排序: 创建"
        case "switched": return "排序: 切换"
        default: return "排序: 套餐"
        }
    }

    private func dropdownChip(_ text: String, active: Bool) -> some View {
        HStack(spacing: 5) {
            Text(text)
                .font(.system(size: 12, weight: active ? .semibold : .regular))
            Image(systemName: "chevron.down")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(.secondary)
        }
        .foregroundStyle(active ? Color.accentColor : Color.primary.opacity(0.85))
        .padding(.horizontal, 10)
        .frame(height: 30)
        .background(RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous).fill(Color.cardFill))
        .overlay(RoundedRectangle(cornerRadius: DS.Radius.button, style: .continuous)
            .strokeBorder(active ? Color.accentColor.opacity(0.4) : Color.primary.opacity(0.11), lineWidth: 1))
    }

    private var desktopQuickBar: some View {
        HStack(spacing: 12) {
            Label("桌面增强", systemImage: "sparkles").font(.caption.bold()).foregroundStyle(.secondary)
            Toggle("中文化", isOn: Binding(get: { appState.config.desktopChineseEnabled }, set: { v in appState.updateConfig { $0.desktopChineseEnabled = v } }))
                .toggleStyle(.checkbox).font(.caption)
            Toggle("额度胶囊", isOn: Binding(get: { appState.config.desktopQuotaCapsuleEnabled }, set: { v in appState.updateConfig { $0.desktopQuotaCapsuleEnabled = v } }))
                .toggleStyle(.checkbox).font(.caption)
            Picker("布局", selection: Binding(get: { appState.config.desktopLayout }, set: { v in appState.updateConfig { $0.desktopLayout = v } })) {
                Text("软件工程").tag(DesktopLayoutPreset.softwareEngineering)
                Text("知识工作").tag(DesktopLayoutPreset.knowledgeWork)
            }.frame(width: 125).controlSize(.small)
            Picker("权限", selection: Binding(get: { appState.config.desktopPermission }, set: { v in appState.updateConfig { $0.desktopPermission = v } })) {
                Text("请求审核").tag(DesktopPermissionPreset.requestReview)
                Text("默认").tag(DesktopPermissionPreset.default)
                Text("自动").tag(DesktopPermissionPreset.auto)
                Text("Turbo").tag(DesktopPermissionPreset.turbo)
            }.frame(width: 125).controlSize(.small)
            Spacer()
            Button("隐藏") { appState.updateConfig { $0.showDesktopQuickBar = false } }
                .font(.caption).buttonStyle(.link)
        }
        .padding(.horizontal, 12).padding(.vertical, 7)
        .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.accentColor.opacity(0.06)))
    }

    private var batchActionBar: some View {
        HStack(spacing: 12) {
            Text("已选 \(activeSelectedInFilter.count) 项").font(.system(size: 13, weight: .semibold))
            Button("全选当前") { selectedIds.formUnion(filteredAccounts.map(\.id)) }.buttonStyle(.link)
            Button("取消选择") { selectedIds.removeAll() }.buttonStyle(.link)
            Divider().frame(height: 16)
            Toggle("含敏感备注", isOn: $showExportSensitive).toggleStyle(.checkbox).font(.caption)
            OutlineActionButton(title: "提取 RT", icon: "key.horizontal", compact: true) {
                extractRTTargetIds = Set(activeSelectedInFilter.map(\.id))
                showExtractRTSheet = true
            }
            OutlineActionButton(title: "导出", icon: "square.and.arrow.up", compact: true) { exportSelectedAccounts() }
            PillButton(title: "移入回收站", icon: "trash", prominent: false, tint: .red) {
                let ids = activeSelectedInFilter.map(\.id)
                selectedIds.subtract(ids)
                Task {
                    if let job = try? await appState.batchDeleteRunner.startJob(accountIds: ids) {
                        await MainActor.run { activeBatchDeleteJob = job }
                        await pollBatchDelete(jobId: job.id)
                    }
                }
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.hairline, lineWidth: 1))
        .shadow(color: .black.opacity(0.18), radius: 16, y: 6)
    }

    private func batchDeleteProgressBanner(_ job: BatchDeleteJob) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "trash").foregroundStyle(.red)
            Text("批量删除 \(job.completedIds.count)/\(job.accountIds.count)（失败 \(job.failed.count)）").font(.caption)
            ProgressView(value: Double(job.completedIds.count), total: Double(max(1, job.accountIds.count))).frame(width: 160)
            if job.status == .running {
                Button("暂停") { Task { try? await appState.batchDeleteRunner.pause(jobId: job.id) } }.controlSize(.mini)
            } else if job.status == .paused {
                Button("恢复") {
                    Task {
                        try? await appState.batchDeleteRunner.resume(jobId: job.id)
                        await pollBatchDelete(jobId: job.id)
                    }
                }.controlSize(.mini)
            }
            if !job.failed.isEmpty {
                Button("重试失败") {
                    Task {
                        try? await appState.batchDeleteRunner.retryFailed(jobId: job.id)
                        await pollBatchDelete(jobId: job.id)
                    }
                }.controlSize(.mini)
            }
            Spacer()
            Button("关闭") {
                Task { await appState.batchDeleteRunner.clearJob(jobId: job.id) }
                activeBatchDeleteJob = nil
            }.controlSize(.mini)
        }
        .padding(.horizontal, 12).padding(.vertical, 7)
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.red.opacity(0.08)))
    }

    // MARK: - Views

    private func makeCard(_ acc: Account, layout: AccountRowLayout) -> some View {
        AccountEntryView(
            layout: layout,
            account: acc,
            displayEmail: appState.displayEmail(for: acc),
            defaultClientName: appState.config.lastLaunchClient.displayName,
            isCurrent: acc.id == appState.currentAccountId,
            isSwitching: appState.switchingAccountId == acc.id,
            isRefreshing: appState.isRefreshingAccount(acc.id),
            justRefreshed: appState.isRecentlyRefreshedAccount(acc.id),
            isSelected: selectedIds.contains(acc.id),
            selectionActive: !selectedIds.isEmpty,
            onToggleSelect: {
                if selectedIds.contains(acc.id) { selectedIds.remove(acc.id) } else { selectedIds.insert(acc.id) }
            },
            onSwitch: { appState.quickSwitch(acc) },
            onAdvancedSwitch: { switchTargetAccount = acc },
            onRefresh: { appState.refreshQuota(accountId: acc.id) },
            onNotes: { notesTargetAccount = acc },
            onError: { errorTargetAccount = acc },
            onCopyEmail: {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(acc.email, forType: .string)
                appState.showToast("已复制邮箱 \(acc.email)")
            },
            onCopyRefreshToken: {
                appState.copyRefreshToken(for: acc)
            },
            onCopyValidation: { url in
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(url, forType: .string)
                appState.showToast("已复制验证链接")
            },
            onDelete: {
                if (try? appState.recycleBinStore.moveToRecycleBin(accountId: acc.id)) != nil {
                    appState.accountGroupStore.removeAccountFromAllGroups(accountId: acc.id)
                    appState.reloadAllData()
                    appState.showToast("已移入回收站")
                }
            }
        )
    }

    private var gridView: some View {
        LazyVGrid(
            columns: [GridItem(.adaptive(minimum: 295, maximum: 400), spacing: 14, alignment: .top)],
            spacing: 14
        ) {
            ForEach(filteredAccounts) { acc in makeCard(acc, layout: .card) }
        }
        .animation(.spring(duration: 0.36, bounce: 0.14), value: filteredAccounts.map(\.id))
    }

    private var listView: some View {
        VStack(spacing: 8) {
            ForEach(filteredAccounts) { acc in makeCard(acc, layout: .row) }
        }
        .animation(.spring(duration: 0.36, bounce: 0.14), value: filteredAccounts.map(\.id))
    }

    private var compactView: some View {
        VStack(spacing: 2) {
            ForEach(filteredAccounts) { acc in makeCard(acc, layout: .dense) }
        }
        .animation(.spring(duration: 0.36, bounce: 0.14), value: filteredAccounts.map(\.id))
    }

    private func averageQuota(_ acc: Account) -> Double {
        Double(acc.overallQuotaPercent ?? -1)
    }

    private func exportSelectedAccounts() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "antigravity-accounts-export.json"
        if panel.runModal() == .OK, let url = panel.url {
            let exported = activeSelectedInFilter.map { $0.sanitizedForExport(includeSensitiveNotes: showExportSensitive) }
            if let data = try? JSONEncoder.prettySorted.encode(exported) {
                try? AtomicFileIO.writeAtomic(data, to: url, permissions: 0o600)
                appState.showToast("已导出 \(exported.count) 个账号")
            }
        }
    }

    private func pollBatchDelete(jobId: String) async {
        while true {
            try? await Task.sleep(nanoseconds: 250_000_000)
            let jobs = await appState.batchDeleteRunner.listJobs()
            guard let cur = jobs.first(where: { $0.id == jobId }) else { break }
            await MainActor.run {
                activeBatchDeleteJob = cur
                appState.reloadAllData()
            }
            if cur.status == .completed || cur.status == .paused || cur.status == .cancelled {
                break
            }
        }
    }
}

// MARK: - Account entry (card / row / dense)

enum AccountRowLayout { case card, row, dense }

struct AccountEntryView: View {
    let layout: AccountRowLayout
    let account: Account
    let displayEmail: String
    let defaultClientName: String
    let isCurrent: Bool
    let isSwitching: Bool
    let isRefreshing: Bool
    let justRefreshed: Bool
    let isSelected: Bool
    let selectionActive: Bool
    let onToggleSelect: () -> Void
    let onSwitch: () -> Void
    let onAdvancedSwitch: () -> Void
    let onRefresh: () -> Void
    let onNotes: () -> Void
    let onError: () -> Void
    let onCopyEmail: () -> Void
    let onCopyRefreshToken: () -> Void
    let onCopyValidation: (String) -> Void
    let onDelete: () -> Void

    @State private var hovering = false

    private var q: QuotaData? { account.quota.map(QuotaProjection.effectiveNow) }
    private var tier: NormalizedTier { TierNormalizer.normalize(q?.subscriptionTier) }
    private var hasRefreshToken: Bool {
        !account.token.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var hasError: Bool { account.quotaError != nil || account.agyQuotaCheck?.error != nil }
    private var hasVaultMeta: Bool {
        !(account.notes ?? "").isEmpty
            || !(account.twoFactorSecret ?? "").isEmpty
            || !(account.phoneNumber ?? "").isEmpty
    }

    var body: some View {
        switch layout {
        case .card: card
        case .row: row
        case .dense: dense
        }
    }

    // MARK: Shared bits

    private var statusBadges: some View {
        HStack(spacing: 5) {
            TierBadge(tier: tier)
            if account.token.isGcpTos { Badge(text: "GCP ToS", color: .indigo) }
            if account.pendingOAuth { Badge(text: "待授权", color: .orange, icon: "hourglass") }
            if account.disabled { Badge(text: account.disabledReason ?? "已禁用", color: .red, icon: "slash.circle") }
            if let creds = q?.totalAvailableCredits, creds > 0 { Badge(text: "积分 \(Int(creds))", color: .teal) }
        }
    }

    private var selectionControl: some View {
        Button(action: onToggleSelect) {
            Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                .font(.system(size: 15))
                .foregroundStyle(isSelected ? Color.accentColor : Color.primary.opacity(0.32))
        }
        .buttonStyle(.plain)
        .opacity(isSelected || hovering || selectionActive ? 1 : 0)
        .help(isSelected ? "取消选择" : "多选")
    }

    private var contextItems: some View {
        Group {
            if isCurrent {
                Button("重启 / 选择客户端…") { onAdvancedSwitch() }
            } else {
                Button("一键切换（\(defaultClientName)）") { onSwitch() }.disabled(account.pendingOAuth)
                Button("选择客户端切换…") { onAdvancedSwitch() }.disabled(account.pendingOAuth)
            }
            Button("刷新配额") { onRefresh() }
            Divider()
            Button("备注 / 2FA / 凭据") { onNotes() }
            Button("复制邮箱") { onCopyEmail() }
            Button("复制 Refresh Token (RT)") { onCopyRefreshToken() }.disabled(!hasRefreshToken)
            if hasError { Button("错误与诊断详情") { onError() } }
            Divider()
            Button("移入回收站", role: .destructive) { onDelete() }
        }
    }

    // MARK: Bento 3-Section Card (Matches Design 2)

    private var cardHighlightActive: Bool {
        isCurrent || isSelected || isRefreshing || justRefreshed
    }

    private var cardHighlightTint: Color {
        if isSelected { return .accentColor }
        if isRefreshing { return Color(nsColor: .systemBlue) }
        return Color(nsColor: .systemGreen)
    }

    private var refreshingPill: some View {
        HStack(spacing: 4) {
            ContinuousSpinningIcon(
                symbol: "arrow.clockwise",
                fontSize: 9,
                weight: .semibold,
                color: Color(nsColor: .systemBlue)
            )
            Text("刷新中")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(Color(nsColor: .systemBlue))
                .lineLimit(1)
                .fixedSize()
        }
        .padding(.horizontal, 6.5)
        .padding(.vertical, 2.5)
        .background(Capsule().fill(Color(nsColor: .systemBlue).opacity(0.12)))
        .transition(.opacity.combined(with: .scale(scale: 0.9)))
    }

    private var card: some View {
        VStack(alignment: .leading, spacing: 12) {
            // Section 1: Identity Header
            HStack(alignment: .top, spacing: 10) {
                AccountAvatar(email: account.email, size: 38)
                VStack(alignment: .leading, spacing: 4) {
                    Text(displayEmail)
                        .font(.system(size: 13.5, weight: .semibold))
                        .lineLimit(1)
                    statusBadges
                }
                Spacer(minLength: 4)
                HStack(spacing: 5) {
                    if isRefreshing {
                        refreshingPill
                    } else if isCurrent {
                        Badge(text: "当前", color: .green)
                    }
                    if selectionActive || hovering || isSelected {
                        selectionControl
                    }
                }
                .animation(.easeInOut(duration: 0.18), value: isRefreshing)
            }

            if let valUrl = account.quotaError?.validationUrl, let url = URL(string: valUrl) {
                HStack(spacing: 8) {
                    Image(systemName: "exclamationmark.shield.fill").foregroundStyle(.orange)
                    Link("打开网页验证", destination: url).font(.caption)
                    Button("复制链接") { onCopyValidation(valUrl) }.font(.caption).buttonStyle(.link)
                }
                .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 8).fill(Color.orange.opacity(0.1)))
            }

            // Section 2: Recessed 2x2 Quota Well
            quotaWellSection

            // Section 2.5: Refresh Token (RT) Strip
            AccountRefreshTokenStrip(
                refreshToken: account.token.refreshToken,
                pendingOAuth: account.pendingOAuth,
                compact: false,
                onCopy: onCopyRefreshToken
            )

            if let note = account.notes, !note.isEmpty {
                Text(note)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            // Section 3: Focused Action Footer
            HStack(spacing: 6) {
                AccountPrimaryActionIconButton(
                    isCurrent: isCurrent,
                    defaultClientName: defaultClientName,
                    isSwitching: isSwitching,
                    disabled: !isCurrent && account.pendingOAuth,
                    size: 27,
                    onQuickSwitch: onSwitch,
                    onChooseClient: onAdvancedSwitch
                )
                Spacer(minLength: 4)
                AccountActionDock(
                    hasError: hasError,
                    hasVaultMeta: hasVaultMeta,
                    isRefreshing: isRefreshing,
                    justRefreshed: justRefreshed,
                    buttonSize: 27,
                    spacing: 5,
                    onError: onError,
                    onRefresh: onRefresh,
                    onNotes: onNotes,
                    onCopyEmail: onCopyEmail,
                    onDelete: onDelete
                )
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(padding: 15, highlighted: cardHighlightActive, tint: cardHighlightTint, interactive: true)
        .animation(.easeInOut(duration: 0.24), value: isRefreshing)
        .animation(.easeInOut(duration: 0.30), value: justRefreshed)
        .onHover { hovering = $0 }
        .contextMenu { contextItems }
    }

    @ViewBuilder
    private var quotaWellSection: some View {
        let families = account.effectiveQuotaFamilySections
        if !families.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(families) { family in
                    VStack(alignment: .leading, spacing: 7) {
                        HStack {
                            Spacer(minLength: 0)
                            HStack(spacing: 4) {
                                ModelFamilyGlyph(familyId: family.id, color: family.accentColor, size: 9.5)
                                Text(family.title)
                                    .font(.system(size: 10.5, weight: .semibold))
                                    .foregroundStyle(family.accentColor)
                                    .lineLimit(1)
                                    .fixedSize()
                            }
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(Capsule().fill(family.accentColor.opacity(0.12)))
                        }

                        LazyVGrid(
                            columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)],
                            spacing: 8
                        ) {
                            ForEach(Array(family.windows.prefix(4).enumerated()), id: \.offset) { _, w in
                                let isWk = WindowLabel.isWeekly(w)
                                let resetText = ResetFormatter.compact(w.resetTime)
                                let tooltip = ResetFormatter.exactTooltip(w.resetTime) ?? ""
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack(spacing: 4) {
                                        Text(WindowLabel.period(w))
                                            .font(.system(size: 11, weight: .medium))
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                        Spacer(minLength: 2)
                                        Text("\(w.percentage)%")
                                            .font(.system(size: 11.5, weight: .semibold).monospacedDigit())
                                            .foregroundStyle(Color.quota(w.percentage, preferBlueWhenHealthy: isWk))
                                            .contentTransition(.numericText())
                                            .animation(.snappy(duration: 0.35), value: w.percentage)
                                    }
                                    QuotaBar(percent: w.percentage, height: 5, preferBlue: isWk)
                                    if let resetText {
                                        HStack(spacing: 3) {
                                            Image(systemName: "clock")
                                                .font(.system(size: 8.5))
                                            Text(resetText)
                                                .font(.system(size: 10).monospacedDigit())
                                                .lineLimit(1)
                                        }
                                        .foregroundStyle(.tertiary)
                                    }
                                }
                                .help(tooltip)
                            }
                        }
                    }
                    .padding(.horizontal, 11)
                    .padding(.vertical, 9)
                    .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
                    .overlay(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.7))
                    .refreshShimmer(active: isRefreshing, cornerRadius: DS.Radius.well)
                }
            }
            .frame(minHeight: 146, alignment: .top)
        } else if let models = q?.models, !models.isEmpty {
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 10) {
                ForEach(models.prefix(4), id: \.name) { m in
                    let resetText = ResetFormatter.compact(m.resetTime)
                    let tooltip = ResetFormatter.exactTooltip(m.resetTime) ?? ""
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 4) {
                            Text(m.displayName ?? m.name)
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                            Spacer(minLength: 2)
                            Text("\(m.percentage)%")
                                .font(.system(size: 11.5, weight: .semibold).monospacedDigit())
                                .foregroundStyle(Color.quota(m.percentage))
                        }
                        QuotaBar(percent: m.percentage, height: 5)
                        if let resetText {
                            HStack(spacing: 3) {
                                Image(systemName: "clock")
                                    .font(.system(size: 8.5))
                                Text(resetText)
                                    .font(.system(size: 10).monospacedDigit())
                                    .lineLimit(1)
                            }
                            .foregroundStyle(.tertiary)
                        }
                    }
                    .help(tooltip)
                }
            }
            .padding(11)
            .frame(minHeight: 146, alignment: .top)
            .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
            .refreshShimmer(active: isRefreshing, cornerRadius: DS.Radius.well)
        } else {
            HStack(spacing: 6) {
                Image(systemName: "chart.bar").foregroundStyle(.tertiary)
                Text(isRefreshing ? "正在获取最新配额…" : "暂无配额数据").font(.system(size: 12)).foregroundStyle(.secondary)
                Spacer()
                if !isRefreshing {
                    Button("立即获取", action: onRefresh).buttonStyle(.link).font(.system(size: 12))
                }
            }
            .padding(12)
            .frame(minHeight: 146)
            .background(RoundedRectangle(cornerRadius: DS.Radius.well, style: .continuous).fill(Color.surfaceWell))
            .refreshShimmer(active: isRefreshing, cornerRadius: DS.Radius.well)
        }
    }

    // MARK: List Row

    private var row: some View {
        HStack(spacing: 12) {
            selectionControl.frame(width: 18)
            AccountAvatar(email: account.email, size: 32)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(displayEmail).font(.system(size: 13, weight: .medium)).lineLimit(1)
                    if isRefreshing {
                        refreshingPill
                    } else if isCurrent {
                        Badge(text: "当前", color: .green, icon: "checkmark")
                    }
                }
                .animation(.easeInOut(duration: 0.18), value: isRefreshing)
                statusBadges
                AccountRefreshTokenStrip(
                    refreshToken: account.token.refreshToken,
                    pendingOAuth: account.pendingOAuth,
                    compact: true,
                    onCopy: onCopyRefreshToken
                )
            }
            .frame(minWidth: 210, idealWidth: 250, maxWidth: 300, alignment: .leading)

            let families = account.effectiveQuotaFamilySections
            let geminiFamily = families.first { $0.id == "gemini" }
            let claudeFamily = families.first { $0.id == "claude" }
            let extraFamilies = families.filter { $0.id != "gemini" && $0.id != "claude" }

            HStack(spacing: 8) {
                if families.isEmpty {
                    if let p = account.overallQuotaPercent {
                        miniQuota(title: "综合", percent: p, preferBlue: false, resetTime: nil)
                    } else {
                        Text("无配额数据")
                            .font(.caption)
                            .foregroundStyle(.tertiary)
                            .frame(maxWidth: .infinity, alignment: .trailing)
                    }
                } else {
                    rowFamilyColumn(geminiFamily)
                    rowFamilyColumn(claudeFamily)
                    ForEach(extraFamilies) { extra in
                        rowFamilyColumn(extra)
                    }
                }
            }
            .frame(minWidth: 320, maxWidth: .infinity, alignment: .leading)

            AccountPrimaryActionIconButton(
                isCurrent: isCurrent,
                defaultClientName: defaultClientName,
                isSwitching: isSwitching,
                disabled: !isCurrent && account.pendingOAuth,
                size: 25,
                onQuickSwitch: onSwitch,
                onChooseClient: onAdvancedSwitch
            )
            AccountActionDock(
                hasError: hasError,
                hasVaultMeta: hasVaultMeta,
                isRefreshing: isRefreshing,
                justRefreshed: justRefreshed,
                buttonSize: 25,
                spacing: 4,
                onError: onError,
                onRefresh: onRefresh,
                onNotes: onNotes,
                onCopyEmail: onCopyEmail,
                onDelete: onDelete
            )
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .card(padding: 0, highlighted: cardHighlightActive, tint: cardHighlightTint, interactive: true)
        .animation(.easeInOut(duration: 0.24), value: isRefreshing)
        .animation(.easeInOut(duration: 0.30), value: justRefreshed)
        .onHover { hovering = $0 }
        .contextMenu { contextItems }
    }

    @ViewBuilder
    private func rowFamilyColumn(_ family: QuotaFamilySection?) -> some View {
        if let family {
            VStack(alignment: .leading, spacing: 5) {
                HStack {
                    Spacer(minLength: 0)
                    HStack(spacing: 4) {
                        ModelFamilyGlyph(familyId: family.id, color: family.accentColor, size: 9)
                        Text(family.title)
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(family.accentColor)
                            .lineLimit(1)
                            .fixedSize()
                    }
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1.5)
                    .background(Capsule().fill(family.accentColor.opacity(0.12)))
                }
                HStack(spacing: 12) {
                    ForEach(Array(family.windows.prefix(2).enumerated()), id: \.offset) { _, w in
                        miniQuota(
                            title: WindowLabel.period(w),
                            percent: w.percentage,
                            preferBlue: WindowLabel.isWeekly(w),
                            resetTime: w.resetTime
                        )
                    }
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .frame(minWidth: 156, maxWidth: .infinity, minHeight: 66, maxHeight: 66, alignment: .topLeading)
            .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(Color.surfaceWell))
            .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.7))
            .refreshShimmer(active: isRefreshing, cornerRadius: 9)
        } else {
            Color.clear.frame(minWidth: 156, maxWidth: .infinity, minHeight: 66, maxHeight: 66)
        }
    }

    private func miniQuota(title: String, percent: Int, preferBlue: Bool, resetTime: String?) -> some View {
        let resetText = resetTime.flatMap(ResetFormatter.compact)
        let tooltip = resetTime.flatMap(ResetFormatter.exactTooltip) ?? ""
        return VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(title).font(.system(size: 10.5)).foregroundStyle(.secondary).lineLimit(1)
                Spacer(minLength: 4)
                Text("\(percent)%").font(.system(size: 11, weight: .semibold).monospacedDigit())
                    .foregroundStyle(Color.quota(percent, preferBlueWhenHealthy: preferBlue))
                    .contentTransition(.numericText())
                    .animation(.snappy(duration: 0.35), value: percent)
            }
            QuotaBar(percent: percent, height: 4.5, preferBlue: preferBlue)
            if let resetText {
                HStack(spacing: 3) {
                    Image(systemName: "clock")
                        .font(.system(size: 8.5))
                    Text(resetText)
                        .font(.system(size: 9.5).monospacedDigit())
                        .lineLimit(1)
                }
                .foregroundStyle(.tertiary)
            }
        }
        .frame(minWidth: 66, maxWidth: .infinity, alignment: .leading)
        .help(tooltip)
    }

    // MARK: Compact Row

    private var dense: some View {
        HStack(spacing: 10) {
            selectionControl.frame(width: 18)
            StatusDot(color: isCurrent ? .green : (account.disabled ? .red : Color.secondary.opacity(0.35)), pulsing: isCurrent)
            Text(displayEmail).font(.system(size: 12.5, weight: .medium)).lineLimit(1)
                .frame(minWidth: 190, maxWidth: 230, alignment: .leading)
            Text(tier.label).font(.system(size: 11)).foregroundStyle(.secondary).frame(width: 50, alignment: .leading)
            Button {
                if hasRefreshToken { onCopyRefreshToken() }
            } label: {
                HStack(spacing: 3) {
                    Image(systemName: "key.horizontal.fill")
                        .font(.system(size: 8.5))
                    Text(hasRefreshToken ? RefreshTokenExtractor.mask(account.token.refreshToken) : "无 RT")
                        .font(.system(size: 10, design: .monospaced))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .foregroundStyle(hasRefreshToken ? Color(nsColor: .systemPurple) : Color.secondary)
                .padding(.horizontal, 6)
                .padding(.vertical, 2.5)
                .background(
                    RoundedRectangle(cornerRadius: 5, style: .continuous)
                        .fill((hasRefreshToken ? Color(nsColor: .systemPurple) : Color.secondary).opacity(0.09))
                )
            }
            .buttonStyle(.plain)
            .disabled(!hasRefreshToken)
            .frame(maxWidth: 155, alignment: .leading)
            .help(hasRefreshToken ? "点击复制 RT：\(RefreshTokenExtractor.mask(account.token.refreshToken))" : "该账号暂无 RT")
            HStack(spacing: 8) {
                ForEach(account.effectiveQuotaFamilySections) { family in
                    HStack(spacing: 6) {
                        HStack(spacing: 3.5) {
                            ModelFamilyGlyph(familyId: family.id, color: family.accentColor, size: 9)
                            Text(family.title)
                                .font(.system(size: 10.5, weight: .semibold))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .fixedSize()
                        }
                        ForEach(Array(family.windows.prefix(2).enumerated()), id: \.offset) { _, w in
                            let resetText = ResetFormatter.compact(w.resetTime)
                            let tooltip = ResetFormatter.exactTooltip(w.resetTime) ?? ""
                            HStack(spacing: 2.5) {
                                Text("\(WindowLabel.period(w)) \(w.percentage)%")
                                    .font(.system(size: 11, weight: .medium).monospacedDigit())
                                    .foregroundStyle(Color.quota(w.percentage, preferBlueWhenHealthy: WindowLabel.isWeekly(w)))
                                    .contentTransition(.numericText())
                                    .animation(.snappy(duration: 0.35), value: w.percentage)
                                if let resetText {
                                    Text("· \(resetText)")
                                        .font(.system(size: 9.5).monospacedDigit())
                                        .foregroundStyle(.tertiary)
                                }
                            }
                            .lineLimit(1)
                            .fixedSize()
                            .help(tooltip)
                        }
                    }
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Color.surfaceWell))
                    .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.6))
                    .refreshShimmer(active: isRefreshing, cornerRadius: 6)
                }
            }
            Spacer()
            if hovering || isSwitching || isRefreshing || justRefreshed {
                AccountPrimaryActionIconButton(
                    isCurrent: isCurrent,
                    defaultClientName: defaultClientName,
                    isSwitching: isSwitching,
                    disabled: !isCurrent && account.pendingOAuth,
                    size: 23,
                    onQuickSwitch: onSwitch,
                    onChooseClient: onAdvancedSwitch
                )
                AccountActionDock(
                    hasError: hasError,
                    hasVaultMeta: hasVaultMeta,
                    isRefreshing: isRefreshing,
                    justRefreshed: justRefreshed,
                    buttonSize: 23,
                    spacing: 4,
                    onError: onError,
                    onRefresh: onRefresh,
                    onNotes: onNotes,
                    onCopyEmail: onCopyEmail,
                    onDelete: onDelete
                )
            } else if isCurrent {
                Badge(text: "当前", color: .green)
            }
        }
        .padding(.horizontal, 10).padding(.vertical, 5)
        .frame(minHeight: 34)
        .background(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(
                    isRefreshing
                        ? Color(nsColor: .systemBlue).opacity(0.08)
                        : (justRefreshed
                            ? Color(nsColor: .systemGreen).opacity(0.08)
                            : (hovering ? Color.cardFill : (isSelected ? Color.accentColor.opacity(0.1) : Color.clear)))
                )
        )
        .animation(.easeInOut(duration: 0.22), value: isRefreshing)
        .animation(.easeInOut(duration: 0.28), value: justRefreshed)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .onTapGesture(count: 2) { if !isCurrent { onSwitch() } }
        .contextMenu { contextItems }
    }
}

// MARK: - Core Business Modals

struct LaunchSwitchSheetView: View {
    @Bindable var appState: AppState
    let account: Account
    @Environment(\.dismiss) private var dismiss

    @State private var selectedClient: AntigravityLaunchClient
    @State private var launchAfterSwitch: Bool
    @State private var cliWorkingDir: String
    @State private var isSwitching = false
    @State private var errorMsg: String?
    @State private var launchOnlyRetry = false

    init(appState: AppState, account: Account) {
        self.appState = appState
        self.account = account
        _selectedClient = State(initialValue: appState.config.lastLaunchClient)
        _launchAfterSwitch = State(initialValue: appState.config.launchOnSwitch)
        _cliWorkingDir = State(initialValue: appState.config.lastCliWorkingDir.isEmpty ? NSHomeDirectory() : appState.config.lastCliWorkingDir)
    }

    private var isCurrentAccount: Bool {
        account.id == appState.currentAccountId
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(isCurrentAccount ? "重启 / 切换客户端" : "切换账号并启动客户端").font(.headline)
            Text("目标账号：\(appState.displayEmail(for: account))").font(.subheadline).foregroundStyle(.secondary)

            Picker("目标客户端", selection: $selectedClient) {
                ForEach(AntigravityLaunchClient.allCases, id: \.self) { c in
                    Text(c.displayName).tag(c)
                }
            }
            .pickerStyle(.segmented)

            if selectedClient == .cli {
                HStack {
                    TextField("CLI 工作目录", text: $cliWorkingDir).textFieldStyle(.roundedBorder)
                    Button("复制命令") {
                        let agy = ClientDetector.resolveAgyExecutablePath(configuredPath: appState.config.antigravityCliPath) ?? "agy"
                        let cmd = AgyCliLauncher.buildSafeLaunchCommand(agyPath: agy, workingDir: cliWorkingDir, proxyEnv: [:])
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(cmd, forType: .string)
                        appState.showToast("已复制安全 CLI 启动命令")
                    }
                }
            }

            Toggle("切换凭据后立即启动 / 重启客户端", isOn: $launchAfterSwitch)

            if let errorMsg {
                Text(errorMsg).font(.caption).foregroundStyle(.red)
            }

            HStack {
                Button("取消") { dismiss() }
                Spacer()
                if launchOnlyRetry {
                    Button("仅重试启动") {
                        isSwitching = true
                        Task {
                            do {
                                _ = try await appState.switchCoordinator.launchCurrentClient(client: selectedClient, cliWorkingDir: cliWorkingDir)
                                await MainActor.run { isSwitching = false; dismiss() }
                            } catch {
                                await MainActor.run { isSwitching = false; errorMsg = error.localizedDescription }
                            }
                        }
                    }.buttonStyle(.borderedProminent)
                } else {
                    Button(isSwitching
                        ? (isCurrentAccount ? "处理中..." : "切换中...")
                        : (isCurrentAccount
                            ? (launchAfterSwitch ? "重新应用并重启" : "仅重新写入凭据")
                            : (launchAfterSwitch ? "切号并启动" : "仅切号"))) {
                        isSwitching = true
                        errorMsg = nil
                        Task {
                            do {
                                let res = try await appState.switchCoordinator.switchAccount(SwitchRequest(
                                    accountId: account.id,
                                    client: selectedClient,
                                    launchAfterSwitch: launchAfterSwitch,
                                    cliWorkingDir: cliWorkingDir
                                ))
                                await MainActor.run {
                                    isSwitching = false
                                    appState.reloadAllData()
                                    if res.launchOnlyRetryAvailable {
                                        launchOnlyRetry = true
                                        errorMsg = res.warnings.joined(separator: "\n")
                                    } else {
                                        appState.showToast("已切换至 \(res.account.email)")
                                        dismiss()
                                    }
                                }
                            } catch {
                                await MainActor.run { isSwitching = false; errorMsg = error.localizedDescription }
                            }
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(isSwitching)
                }
            }
        }
        .padding(20)
        .frame(width: 460)
    }
}

struct AddAccountSheetView: View {
    @Bindable var appState: AppState
    @Environment(\.dismiss) private var dismiss

    @State private var tab = 0
    @State private var authURL: URL?
    @State private var manualCallback = ""
    @State private var oauthStatus = ""
    @State private var isWaitingOAuth = false
    @State private var batchInput = ""
    @State private var importMessage = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("添加 / 导入 Antigravity 账号").font(.headline)
            Picker("", selection: $tab) {
                Text("OAuth 授权").tag(0)
                Text("Token / 批量文本").tag(1)
                Text("多源迁移导入").tag(2)
            }
            .pickerStyle(.segmented)

            if tab == 0 {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Button(isWaitingOAuth ? "监听回调中..." : "一键拉起浏览器授权") {
                            startOAuthFlow(openBrowser: true)
                        }.buttonStyle(.borderedProminent).disabled(isWaitingOAuth)

                        Button("生成授权链接并复制") {
                            startOAuthFlow(openBrowser: false)
                        }.disabled(isWaitingOAuth)

                        if isWaitingOAuth {
                            Button("取消") {
                                Task { await appState.oauthServer.cancel() }
                                isWaitingOAuth = false
                                oauthStatus = "已取消"
                            }
                        }
                    }
                    if !oauthStatus.isEmpty {
                        Text(oauthStatus).font(.caption).foregroundStyle(.secondary)
                    }
                    Divider()
                    Text("手动提交回调 URL（可选）").font(.caption.bold())
                    HStack {
                        TextField("粘贴 http://localhost:.../oauth-callback?code=...&state=...", text: $manualCallback)
                            .textFieldStyle(.roundedBorder)
                        Button("提交") {
                            Task {
                                do {
                                    _ = try await appState.oauthServer.submitManualCallback(manualCallback)
                                } catch {
                                    await MainActor.run { oauthStatus = "提交失败：\(error.localizedDescription)" }
                                }
                            }
                        }
                    }
                }
            } else if tab == 1 {
                VStack(alignment: .leading, spacing: 8) {
                    Text("支持 Refresh Token (`1//...`)、`----` 3~5 列批量文本、简化或完整 Account JSON").font(.caption).foregroundStyle(.secondary)
                    TextEditor(text: $batchInput)
                        .font(.system(.caption, design: .monospaced))
                        .frame(height: 180)
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(.separator))
                    HStack {
                        Button("选择多文件 JSON 导入") { importMultipleFiles() }
                        Spacer()
                        Button("开始解析导入") {
                            Task {
                                let report = await appState.importService.importFromText(batchInput)
                                await MainActor.run {
                                    appState.reloadAllData()
                                    importMessage = "成功 \(report.importedCount)，待授权草稿 \(report.pendingDraftCount)，错误 \(report.errors.count)"
                                }
                            }
                        }.buttonStyle(.borderedProminent)
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    Button("从 ~/.cockpit_tools 一键只读迁移（账号 / 分组 / 2FA / 配额历史）") {
                        if let report = try? appState.importService.importFromCockpitToolsReadOnly() {
                            appState.reloadAllData()
                            importMessage = "只读迁移完成：导入 \(report.importedCount) 个账号（原目录零修改）"
                        }
                    }.buttonStyle(.borderedProminent)

                    Button("从本机 Antigravity 客户端当前登录导入") {
                        importFromLocalClient()
                    }

                    Button("从旧版 ~/.antigravity_tools 迁移导入") {
                        if let report = try? appState.importService.importFromLegacyAntigravityTools() {
                            appState.reloadAllData()
                            importMessage = "旧版工具导入完成：\(report.importedCount) 个账号"
                        }
                    }
                }
            }

            if !importMessage.isEmpty {
                Text(importMessage).font(.caption).foregroundStyle(.blue)
            }

            HStack {
                Spacer()
                Button("完成") { dismiss() }
            }
        }
        .padding(20)
        .frame(width: 560)
    }

    private func startOAuthFlow(openBrowser: Bool) {
        isWaitingOAuth = true
        oauthStatus = "正在启动双栈本地回调服务..."
        Task {
            do {
                let (redirectURI, state) = try await appState.oauthServer.start()
                let url = appState.oauthService.buildAuthorizationURL(redirectURI: redirectURI, state: state)
                await MainActor.run {
                    self.authURL = url
                    if openBrowser {
                        OAuthCallbackServer.openInBrowser(
                            url: url,
                            preferredBrowser: appState.config.preferredBrowser,
                            customBrowserPath: appState.config.customBrowserPath
                        )
                        oauthStatus = "已在浏览器打开授权页，等待回调（10 分钟超时）..."
                    } else {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(url.absoluteString, forType: .string)
                        oauthStatus = "授权链接已复制，请粘贴至浏览器完成授权..."
                    }
                }
                let callback = try await appState.oauthServer.waitForCallback()
                let exchanged = try await appState.oauthService.exchangeCode(code: callback.code, redirectURI: redirectURI)
                let userInfo = try await appState.oauthService.fetchUserInfo(accessToken: exchanged.accessToken)
                let now = Int64(Date().timeIntervalSince1970)
                let token = TokenData(
                    accessToken: exchanged.accessToken,
                    refreshToken: exchanged.refreshToken ?? "",
                    expiresIn: exchanged.expiresIn,
                    expiryTimestamp: now + exchanged.expiresIn,
                    tokenType: exchanged.tokenType ?? "Bearer",
                    idToken: exchanged.idToken,
                    email: userInfo.email,
                    sessionId: userInfo.id,
                    oauthClientKey: GoogleOAuthService.clientKey,
                    grantedScopes: exchanged.scope
                )
                let acc = Account(email: userInfo.email, name: userInfo.resolvedDisplayName, pendingOAuth: false, token: token)
                let saved = try appState.accountStore.upsertAccount(acc)
                await appState.quotaScheduler.enqueueFollowUpRefresh(accountId: saved.id)
                await MainActor.run {
                    isWaitingOAuth = false
                    appState.reloadAllData()
                    appState.showToast("OAuth 授权成功：\(saved.email)")
                    dismiss()
                }
            } catch {
                await MainActor.run {
                    isWaitingOAuth = false
                    oauthStatus = "授权未完成：\(error.localizedDescription)"
                }
            }
        }
    }

    private func importMultipleFiles() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = [.json, .plainText]
        if panel.runModal() == .OK {
            let urls = panel.urls
            Task {
                let report = await appState.importService.importFromFiles(urls)
                await MainActor.run {
                    appState.reloadAllData()
                    importMessage = "多文件导入完成：新增 \(report.importedCount)，草稿 \(report.pendingDraftCount)"
                }
            }
        }
    }

    private func importFromLocalClient() {
        Task {
            let rt = MacOSCredentialService.readKeychainSharedPayload()?.token.refreshToken
                ?? appState.importService.readRefreshTokenFromFallbackFile(at: MacOSCredentialService.standaloneFallbackURL)
                ?? appState.importService.readRefreshTokenFromStateVscdb(at: StateVscdbInjector.stateDbURL(forUserDataDir: MacOSProcessController.defaultUserDataDir(for: .ide)))
            guard let refreshToken = rt, !refreshToken.isEmpty else {
                await MainActor.run { importMessage = "未在本机客户端检测到有效 Refresh Token" }
                return
            }
            do {
                let acc = try await appState.oauthService.authenticateFromRefreshToken(refreshToken)
                _ = try appState.accountStore.upsertAccount(acc)
                await MainActor.run {
                    appState.reloadAllData()
                    importMessage = "已成功导入本机账号：\(acc.email)"
                }
            } catch {
                await MainActor.run { importMessage = "本机导入失败：\(error.localizedDescription)" }
            }
        }
    }
}

struct AccountNotesAnd2FASheetView: View {
    @Bindable var appState: AppState
    let account: Account
    @Environment(\.dismiss) private var dismiss

    @State private var notes: String
    @State private var tagsText: String
    @State private var twoFactorSecret: String
    @State private var phone: String
    @State private var revealRT = false
    @State private var copiedRT = false

    init(appState: AppState, account: Account) {
        self.appState = appState
        self.account = account
        _notes = State(initialValue: account.notes ?? "")
        _tagsText = State(initialValue: account.tags.joined(separator: ", "))
        _twoFactorSecret = State(initialValue: account.twoFactorSecret ?? "")
        _phone = State(initialValue: account.phoneNumber ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("账号备注与加密凭据 — \(account.email)").font(.headline)
            let cleanRT = account.token.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Label("Refresh Token (RT)", systemImage: "key.horizontal.fill")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Color(nsColor: .systemPurple))
                    Spacer()
                    if !cleanRT.isEmpty {
                        Button(revealRT ? "隐藏明文" : "显示明文") {
                            revealRT.toggle()
                        }
                        .controlSize(.small)
                        Button(copiedRT ? "已复制" : "复制 RT") {
                            appState.copyRefreshToken(for: account)
                            copiedRT = true
                            DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { copiedRT = false }
                        }
                        .controlSize(.small)
                    }
                }
                Text(cleanRT.isEmpty ? "该账号暂无 Refresh Token" : (revealRT ? cleanRT : RefreshTokenExtractor.mask(cleanRT)))
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(cleanRT.isEmpty ? .secondary : .primary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.surfaceWell))
                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.7))
            }
            Form {
                TextField("标签（逗号分隔，最多 10 个）", text: $tagsText)
                TextField("自由备注（上限 200 字）", text: $notes)
                TextField("2FA TOTP Base32 密钥", text: $twoFactorSecret)
                if !twoFactorSecret.isEmpty, let totp = TotpGenerator.generate(secret: twoFactorSecret) {
                    HStack {
                        Text("实时验证码：\(totp.code)").font(.title3.monospacedDigit().bold()).foregroundStyle(.green)
                        Text("（剩余 \(totp.remainingSeconds)s）").font(.caption).foregroundStyle(.secondary)
                        Button("复制") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(totp.code, forType: .string)
                        }.controlSize(.small)
                    }
                }
                TextField("绑定手机号", text: $phone)
            }
            HStack {
                Button("取消") { dismiss() }
                Spacer()
                Button("保存（本地 AES-256-GCM 加密）") {
                    var updated = account
                    updated.notes = notes.isEmpty ? nil : String(notes.prefix(200))
                    updated.tags = Account.normalizeTags(tagsText.split(separator: ",").map(String.init))
                    updated.twoFactorSecret = twoFactorSecret.isEmpty ? nil : twoFactorSecret
                    updated.phoneNumber = phone.isEmpty ? nil : phone
                    _ = try? appState.accountStore.saveAccount(updated)
                    if !twoFactorSecret.isEmpty {
                        try? appState.mfaStore.upsert(MfaVaultEntry(label: account.email, issuer: "Antigravity", accountEmail: account.email, secret: twoFactorSecret))
                    }
                    appState.reloadAllData()
                    dismiss()
                }.buttonStyle(.borderedProminent)
            }
        }
        .padding(20)
        .frame(width: 540)
    }
}

struct AccountErrorDetailSheetView: View {
    let account: Account
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("账号错误与 agy 诊断详情").font(.headline)
            GroupBox("账号信息") {
                LabeledContent("邮箱", value: account.email)
                LabeledContent("禁用状态", value: account.disabled ? (account.disabledReason ?? "已禁用") : "正常")
            }
            if let qErr = account.quotaError {
                GroupBox("配额 / 风控错误") {
                    LabeledContent("原因", value: qErr.reason ?? "—")
                    Text(qErr.message).font(.caption).textSelection(.enabled)
                    if let v = qErr.validationUrl { LabeledContent("验证链接", value: v) }
                    if let a = qErr.appealUrl { LabeledContent("申诉链接", value: a) }
                    if let t = qErr.trajectoryId { LabeledContent("Trajectory ID", value: t) }
                }
            }
            if let agy = account.agyQuotaCheck, let err = agy.error {
                GroupBox("agy CLI 诊断（回退\(agy.fallbackSucceeded ? "已成功" : "失败")）") {
                    LabeledContent("错误类型", value: err.reason)
                    LabeledContent("CLI 路径", value: err.cli ?? "—")
                    LabeledContent("退出码", value: err.exitCode.map(String.init) ?? "—")
                    ScrollView { Text(err.detail).font(.system(.caption2, design: .monospaced)).textSelection(.enabled) }.frame(maxHeight: 120)
                }
            }
            HStack {
                Spacer()
                Button("关闭") { dismiss() }
            }
        }
        .padding(20)
        .frame(width: 520)
    }
}

struct RecycleBinSheetView: View {
    @Bindable var appState: AppState
    @Environment(\.dismiss) private var dismiss
    @State private var items: [RecycleBinSnapshot] = []
    @State private var search = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("账号回收站 (\(items.count))").font(.headline)
                Spacer()
                TextField("搜索邮箱...", text: $search).textFieldStyle(.roundedBorder).frame(width: 180)
                Button("导出并清空") {
                    let panel = NSSavePanel()
                    panel.allowedContentTypes = [.json]
                    panel.nameFieldStringValue = "recycle-bin-export.json"
                    if panel.runModal() == .OK, let url = panel.url {
                        _ = try? appState.recycleBinStore.exportToFile(destination: url, includeSensitiveNotes: false, emptyAfterExport: true)
                        items = appState.recycleBinStore.listItems()
                    }
                }
            }
            List(items.filter { search.isEmpty || $0.meta.email.localizedCaseInsensitiveContains(search) }, id: \.meta.recycleId) { snap in
                HStack {
                    VStack(alignment: .leading) {
                        Text(snap.meta.email).font(.callout)
                        Text("套餐：\(TierNormalizer.normalize(snap.meta.subscriptionTier).label)").font(.caption2).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("还原") {
                        do {
                            _ = try appState.recycleBinStore.restore(recycleId: snap.meta.recycleId)
                            items = appState.recycleBinStore.listItems()
                            appState.reloadAllData()
                        } catch {
                            appState.showToast("还原失败：\(error.localizedDescription)")
                        }
                    }.controlSize(.small)
                    Button("彻底删除", role: .destructive) {
                        appState.recycleBinStore.permanentlyDelete(recycleIds: [snap.meta.recycleId])
                        items = appState.recycleBinStore.listItems()
                    }.controlSize(.small)
                }
            }
            HStack {
                Spacer()
                Button("关闭") { dismiss() }
            }
        }
        .padding(20)
        .frame(width: 600, height: 420)
        .onAppear { items = appState.recycleBinStore.listItems() }
    }
}

struct SwitchHistorySheetView: View {
    @Bindable var appState: AppState
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("切号审计记录（最近 \(appState.switchHistory.count) / 200 条）").font(.headline)
                Spacer()
                Button("清空记录", role: .destructive) {
                    try? appState.wakeupStore.clearSwitchHistory()
                    appState.reloadAllData()
                }
            }
            List(appState.switchHistory) { item in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(item.targetEmail) → \(item.client.displayName)").font(.callout.weight(.medium))
                        Text("触发：\(item.triggerType) (\(item.triggerSource)) · 耗时 \(item.totalDurationMs)ms")
                            .font(.caption2).foregroundStyle(.secondary)
                        if let err = item.errorMessage {
                            Text("错误 [\(item.errorStage ?? "")]: \(err)").font(.caption2).foregroundStyle(.red)
                        }
                    }
                    Spacer()
                    Image(systemName: item.errorMessage == nil ? "checkmark.circle.fill" : "xmark.circle.fill")
                        .foregroundStyle(item.errorMessage == nil ? .green : .red)
                }
            }
            HStack { Spacer(); Button("关闭") { dismiss() } }
        }
        .padding(20)
        .frame(width: 640, height: 440)
    }
}
