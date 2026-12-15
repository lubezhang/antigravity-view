import AntigravityCore
import AntigravityServices
import AppKit
import SwiftUI
import UniformTypeIdentifiers

// MARK: - Inline / Card Refresh Token Display Strip

/// 账号卡片与列表行内嵌的 Refresh Token (RT) 展示条：默认脱敏显示，可一键切换明文与复制。
struct AccountRefreshTokenStrip: View {
    let refreshToken: String
    let pendingOAuth: Bool
    var compact: Bool = false
    let onCopy: () -> Void

    @State private var revealed = false
    @State private var copied = false

    private var cleanToken: String {
        refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var hasToken: Bool { !cleanToken.isEmpty }

    private var displayedText: String {
        if !hasToken {
            return pendingOAuth ? "待完成授权" : "暂无 RT"
        }
        return revealed ? cleanToken : RefreshTokenExtractor.mask(cleanToken)
    }

    var body: some View {
        if compact {
            compactStrip
        } else {
            cardStrip
        }
    }

    private var cardStrip: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                HStack(spacing: 3.5) {
                    Image(systemName: "key.horizontal.fill")
                        .font(.system(size: 8.5, weight: .semibold))
                    Text("RT")
                        .font(.system(size: 9.5, weight: .bold, design: .rounded))
                }
                .foregroundStyle(hasToken ? Color(nsColor: .systemPurple) : Color.secondary)
                .padding(.horizontal, 5.5)
                .padding(.vertical, 2)
                .background(
                    Capsule().fill((hasToken ? Color(nsColor: .systemPurple) : Color.secondary).opacity(0.12))
                )

                if !revealed {
                    Text(displayedText)
                        .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(hasToken ? Color.primary.opacity(0.82) : Color.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    Text("完整 Refresh Token")
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 4)
                }

                if hasToken {
                    Button {
                        withAnimation(.easeInOut(duration: 0.16)) {
                            revealed.toggle()
                        }
                    } label: {
                        Image(systemName: revealed ? "eye.slash" : "eye")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(revealed ? Color(nsColor: .systemPurple) : Color.secondary)
                            .frame(width: 20, height: 20)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(revealed ? "隐藏 RT 明文" : "显示完整 RT")

                    Button {
                        triggerCopy()
                    } label: {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(copied ? Color(nsColor: .systemGreen) : Color.secondary)
                            .contentTransition(.symbolEffect(.replace))
                            .frame(width: 20, height: 20)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(copied ? "已复制 RT" : "复制 RT")
                }
            }

            if revealed && hasToken {
                Text(cleanToken)
                    .font(.system(size: 10.5, design: .monospaced))
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(Color.cardFill)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .strokeBorder(Color(nsColor: .systemPurple).opacity(0.24), lineWidth: 0.7)
                    )
                    .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 6)
        .background(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(Color.surfaceWell)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(
                    revealed ? Color(nsColor: .systemPurple).opacity(0.32) : Color.hairline,
                    lineWidth: 0.7
                )
        )
    }

    private var compactStrip: some View {
        HStack(spacing: 5) {
            HStack(spacing: 3) {
                Image(systemName: "key.horizontal.fill")
                    .font(.system(size: 8, weight: .semibold))
                Text("RT")
                    .font(.system(size: 9, weight: .bold, design: .rounded))
            }
            .foregroundStyle(hasToken ? Color(nsColor: .systemPurple) : Color.secondary)

            Text(displayedText)
                .font(.system(size: 10, design: .monospaced))
                .foregroundStyle(hasToken ? Color.primary.opacity(0.8) : Color.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .frame(maxWidth: revealed ? 260 : 150, alignment: .leading)

            if hasToken {
                Button {
                    withAnimation(.easeInOut(duration: 0.14)) {
                        revealed.toggle()
                    }
                } label: {
                    Image(systemName: revealed ? "eye.slash" : "eye")
                        .font(.system(size: 9.5))
                        .foregroundStyle(revealed ? Color(nsColor: .systemPurple) : Color.secondary)
                }
                .buttonStyle(.plain)
                .help(revealed ? "隐藏 RT" : "显示 RT 明文")

                Button {
                    triggerCopy()
                } label: {
                    Image(systemName: copied ? "checkmark" : "doc.on.doc")
                        .font(.system(size: 9.5))
                        .foregroundStyle(copied ? Color(nsColor: .systemGreen) : Color.secondary)
                        .contentTransition(.symbolEffect(.replace))
                }
                .buttonStyle(.plain)
                .help(copied ? "已复制 RT" : "复制 RT")
            }
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 3)
        .background(
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(Color.surfaceWell)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .strokeBorder(Color.hairline, lineWidth: 0.6)
        )
    }

    private func triggerCopy() {
        onCopy()
        copied = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) {
            copied = false
        }
    }
}

// MARK: - Batch Refresh Token Extractor Sheet

/// 集中提取、展示、补提、复制与导出每个账号 Refresh Token (RT) 的专用面板。
struct RefreshTokenExtractorSheetView: View {
    @Bindable var appState: AppState
    let targetAccountIds: Set<String>?
    @Environment(\.dismiss) private var dismiss

    @State private var items: [ExtractedRefreshToken] = []
    @State private var searchText = ""
    @State private var onlyWithToken = false
    @State private var revealAll = false
    @State private var revealedIds: Set<String> = []
    @State private var copiedId: String? = nil
    @State private var copiedAll = false
    @State private var exportFormat: RefreshTokenExportFormat = .emailAndToken
    @State private var scanningLocal = false
    @State private var usedKeychainScan = false

    private var sourceAccounts: [Account] {
        let base: [Account]
        if let ids = targetAccountIds, !ids.isEmpty {
            base = appState.accounts.filter { ids.contains($0.id) }
        } else {
            base = appState.accounts
        }
        let currentId = appState.currentAccountId
        return base.sorted { a, b in
            let aCur = a.id == currentId
            let bCur = b.id == currentId
            if aCur != bCur { return aCur }
            let ta = TierNormalizer.normalize(a.quota.map(QuotaProjection.effectiveNow)?.subscriptionTier ?? a.quota?.subscriptionTier).sortRank
            let tb = TierNormalizer.normalize(b.quota.map(QuotaProjection.effectiveNow)?.subscriptionTier ?? b.quota?.subscriptionTier).sortRank
            if ta != tb { return ta < tb }
            return a.email.localizedCaseInsensitiveCompare(b.email) == .orderedAscending
        }
    }

    private var filteredItems: [ExtractedRefreshToken] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return items.filter { item in
            if onlyWithToken && !item.hasToken { return false }
            guard !query.isEmpty else { return true }
            return item.email.lowercased().contains(query)
                || (item.name ?? "").lowercased().contains(query)
                || item.tags.contains(where: { $0.lowercased().contains(query) })
                || item.refreshToken.lowercased().contains(query)
        }
    }

    private var validCount: Int { items.filter(\.hasToken).count }
    private var missingCount: Int { items.count - validCount }
    private var recoveredCount: Int { items.filter(\.isRecoveredFromLocalFallback).count }
    private var filteredValidItems: [ExtractedRefreshToken] { filteredItems.filter(\.hasToken) }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            headerSection
            controlBar

            if filteredItems.isEmpty {
                EmptyStateView(
                    icon: "key.horizontal",
                    title: items.isEmpty ? "没有可提取的账号" : "没有匹配的账号",
                    message: items.isEmpty ? "请先添加至少一个 Antigravity 账号。" : "试试清除搜索关键词或关闭「仅看有效 RT」筛选。"
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color.surfaceWell))
            } else {
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(filteredItems) { item in
                            tokenRow(item)
                        }
                    }
                    .padding(.vertical, 2)
                }
            }

            Divider()
            footerSection
        }
        .padding(20)
        .frame(width: 780, height: 560)
        .onAppear {
            runExtraction(includeLocalFallback: true, includeKeychain: false)
        }
        .onChange(of: appState.accounts) { _, _ in
            runExtraction(includeLocalFallback: true, includeKeychain: usedKeychainScan)
        }
    }

    // MARK: - Subviews

    private var headerSection: some View {
        HStack(alignment: .top, spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(Color(nsColor: .systemPurple).opacity(0.14))
                    .frame(width: 38, height: 38)
                Image(systemName: "key.horizontal.fill")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(Color(nsColor: .systemPurple))
            }

            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text(targetAccountIds == nil ? "提取全部账号 Refresh Token (RT)" : "提取已选账号 Refresh Token (RT)")
                        .font(.system(size: 16, weight: .bold))
                    Badge(text: "已提取 \(validCount)/\(items.count)", color: validCount == items.count ? .green : .blue)
                    if missingCount > 0 {
                        Badge(text: "缺失 \(missingCount)", color: .orange)
                    }
                    if recoveredCount > 0 {
                        Badge(text: "本机补提 \(recoveredCount)", color: .purple)
                    }
                }
                Text("默认脱敏展示以防旁窥；支持单条/全量明文查看、一键复制与按格式导出。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Spacer()

            Button {
                dismiss()
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 26, height: 26)
                    .background(Circle().fill(Color.primary.opacity(0.06)))
            }
            .buttonStyle(.plain)
            .help("关闭")
        }
    }

    private var controlBar: some View {
        HStack(spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                TextField("搜索邮箱、标签或 RT 片段…", text: $searchText)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12.5))
                if !searchText.isEmpty {
                    Button { searchText = "" } label: {
                        Image(systemName: "xmark.circle.fill").foregroundStyle(.tertiary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 9)
            .frame(height: 28)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.cardFill))
            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.11), lineWidth: 1))

            Toggle("仅看有效 RT", isOn: $onlyWithToken)
                .toggleStyle(.checkbox)
                .font(.caption)
                .fixedSize()

            OutlineActionButton(
                title: revealAll ? "全部脱敏" : "全部显示明文",
                icon: revealAll ? "eye.slash" : "eye",
                compact: true
            ) {
                withAnimation(.easeInOut(duration: 0.16)) {
                    revealAll.toggle()
                    if !revealAll {
                        revealedIds.removeAll()
                    }
                }
            }

            if missingCount > 0 {
                OutlineActionButton(
                    title: scanningLocal ? "补提中…" : "从本机补提",
                    icon: "arrow.triangle.2.circlepath",
                    compact: true
                ) {
                    scanLocalWithKeychain()
                }
                .disabled(scanningLocal)
                .help("尝试从本机回退文件、agy CLI、IDE state.vscdb 及 macOS Keychain 精准补提缺失的 RT")
            }
        }
    }

    private func tokenRow(_ item: ExtractedRefreshToken) -> some View {
        let isRevealed = revealAll || revealedIds.contains(item.accountId)
        let isCopied = copiedId == item.accountId

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                AccountAvatar(email: item.email, size: 30)

                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(item.email)
                            .font(.system(size: 13, weight: .semibold))
                            .lineLimit(1)
                        TierBadge(tier: item.tier)
                        if item.isCurrent {
                            Badge(text: "当前", color: .green)
                        }
                        Badge(text: item.source.displayName, color: sourceColor(item.source))
                        if item.isDisabled {
                            Badge(text: "已禁用", color: .red)
                        }
                    }
                    if let name = item.name, !name.isEmpty {
                        Text(name)
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }

                Spacer(minLength: 6)

                if item.isRecoveredFromLocalFallback {
                    Button {
                        if appState.persistRecoveredRefreshToken(accountId: item.accountId, refreshToken: item.refreshToken) {
                            runExtraction(includeLocalFallback: true, includeKeychain: usedKeychainScan)
                        }
                    } label: {
                        Label("写回账号库", systemImage: "square.and.arrow.down")
                            .font(.system(size: 11, weight: .medium))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("将本机补提到的 RT 加密保存回该账号记录")
                }

                if item.hasToken {
                    Button {
                        withAnimation(.easeInOut(duration: 0.14)) {
                            if revealedIds.contains(item.accountId) {
                                revealedIds.remove(item.accountId)
                            } else {
                                revealedIds.insert(item.accountId)
                            }
                        }
                    } label: {
                        Image(systemName: isRevealed ? "eye.slash" : "eye")
                            .font(.system(size: 12))
                    }
                    .buttonStyle(.icon(size: 26, bordered: true))
                    .disabled(revealAll)
                    .help(isRevealed ? "隐藏明文" : "显示完整明文")

                    Button {
                        copySingle(item)
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                                .font(.system(size: 11, weight: .semibold))
                            Text(isCopied ? "已复制" : "复制 RT")
                                .font(.system(size: 11.5, weight: .medium))
                        }
                        .foregroundStyle(isCopied ? Color(nsColor: .systemGreen) : Color.primary)
                        .padding(.horizontal, 9)
                        .frame(height: 26)
                        .background(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .fill(isCopied ? Color(nsColor: .systemGreen).opacity(0.12) : Color.primary.opacity(0.05))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .strokeBorder(isCopied ? Color(nsColor: .systemGreen).opacity(0.35) : Color.hairline, lineWidth: 0.8)
                        )
                    }
                    .buttonStyle(.plain)
                }
            }

            HStack(spacing: 8) {
                if item.hasToken {
                    Text(isRevealed ? item.refreshToken : item.maskedToken)
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(isRevealed ? Color.primary : Color.primary.opacity(0.78))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    HStack(spacing: 5) {
                        Image(systemName: "exclamationmark.circle")
                            .font(.system(size: 11))
                            .foregroundStyle(.orange)
                        Text(item.pendingOAuth ? "该账号处于待授权状态，完成 OAuth 后即可提取 RT。" : "该账号记录中未包含 Refresh Token。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(Color.surfaceWell)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(isRevealed && item.hasToken ? Color(nsColor: .systemPurple).opacity(0.28) : Color.hairline, lineWidth: 0.7)
            )
        }
        .padding(12)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(Color.cardFill)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(item.isCurrent ? Color(nsColor: .systemGreen).opacity(0.42) : Color.hairline, lineWidth: 0.9)
        )
    }

    private var footerSection: some View {
        HStack(spacing: 10) {
            Text("导出格式")
                .font(.caption)
                .foregroundStyle(.secondary)

            Picker("", selection: $exportFormat) {
                ForEach(RefreshTokenExportFormat.allCases) { fmt in
                    Text(fmt.displayName).tag(fmt)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .frame(width: 280)

            Spacer()

            OutlineActionButton(title: "导出文件…", icon: "square.and.arrow.up", compact: true) {
                exportToFile()
            }
            .disabled(filteredValidItems.isEmpty)

            PillButton(
                title: copiedAll ? "已复制 \(filteredValidItems.count) 条 RT" : "复制全部 RT (\(filteredValidItems.count))",
                icon: copiedAll ? "checkmark" : "doc.on.doc",
                prominent: true,
                tint: copiedAll ? .green : .accentColor
            ) {
                copyAllFiltered()
            }
            .disabled(filteredValidItems.isEmpty)
        }
    }

    // MARK: - Actions

    private func runExtraction(includeLocalFallback: Bool, includeKeychain: Bool) {
        items = RefreshTokenExtractor.extractAll(
            accounts: sourceAccounts,
            currentAccountId: appState.currentAccountId,
            includeLocalFallback: includeLocalFallback,
            includeKeychain: includeKeychain
        )
    }

    private func scanLocalWithKeychain() {
        scanningLocal = true
        usedKeychainScan = true
        let accountsSnapshot = sourceAccounts
        let currentId = appState.currentAccountId
        Task.detached(priority: .userInitiated) {
            let extracted = RefreshTokenExtractor.extractAll(
                accounts: accountsSnapshot,
                currentAccountId: currentId,
                includeLocalFallback: true,
                includeKeychain: true
            )
            await MainActor.run {
                items = extracted
                scanningLocal = false
                let recovered = extracted.filter(\.isRecoveredFromLocalFallback).count
                if recovered > 0 {
                    appState.showToast("已从本机凭据补提到 \(recovered) 个账号的 RT")
                } else {
                    appState.showToast("未在本机凭据中找到可匹配缺失账号的 RT")
                }
            }
        }
    }

    private func copySingle(_ item: ExtractedRefreshToken) {
        guard item.hasToken else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(item.refreshToken, forType: .string)
        copiedId = item.accountId
        appState.showToast("已复制 \(item.email) 的 RT")
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) {
            if copiedId == item.accountId {
                copiedId = nil
            }
        }
    }

    private func copyAllFiltered() {
        let text = RefreshTokenExtractor.formatExport(filteredValidItems, format: exportFormat)
        guard !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        copiedAll = true
        appState.showToast("已按「\(exportFormat.displayName)」格式复制 \(filteredValidItems.count) 条 RT")
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.6) {
            copiedAll = false
        }
    }

    private func exportToFile() {
        let text = RefreshTokenExtractor.formatExport(filteredValidItems, format: exportFormat)
        guard !text.isEmpty else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = exportFormat == .json ? [.json] : [.plainText]
        panel.nameFieldStringValue = "antigravity-refresh-tokens.\(exportFormat.fileExtension)"
        if panel.runModal() == .OK, let url = panel.url {
            if let data = text.data(using: .utf8) {
                try? AtomicFileIO.writeAtomic(data, to: url, permissions: 0o600)
                appState.showToast("已导出 \(filteredValidItems.count) 条 RT（权限 0600）")
            }
        }
    }

    private func sourceColor(_ source: RefreshTokenSource) -> Color {
        switch source {
        case .accountStore: return .blue
        case .localStandaloneFallback, .localCliFallback, .localIdeStateDb, .localKeychain: return .purple
        case .missing: return .orange
        }
    }
}
