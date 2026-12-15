import AntigravityCore
import AntigravityServices
import SwiftUI

extension SidebarTint {
    var color: Color {
        switch self {
        case .blue: return .blue
        case .indigo: return .indigo
        case .purple: return .purple
        case .teal: return .teal
        case .orange: return .orange
        case .green: return .green
        case .cyan: return .cyan
        case .pink: return .pink
        case .gray: return Color(nsColor: .systemGray)
        case .brown: return .brown
        }
    }
}

struct SidebarShellView: View {
    @Bindable var appState: AppState

    var body: some View {
        ZStack {
            ZStack(alignment: .bottom) {
                detailContent
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .clipped()
                    .background(Color.canvasBackground)
                    .id(appState.selectedSection)
                    .transition(.opacity)

                if let toast = appState.toastMessage {
                    ToastView(message: toast)
                        .padding(.bottom, 22)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                }
            }
            .animation(.easeOut(duration: 0.16), value: appState.selectedSection)
            .animation(.spring(duration: 0.35), value: appState.toastMessage)
            .toolbar { toolbarContent }
            .toolbarBackground(.visible, for: .windowToolbar)

            if appState.showCommandPalette {
                Color.black.opacity(0.28)
                    .ignoresSafeArea()
                    .onTapGesture { appState.showCommandPalette = false }
                    .transition(.opacity)
                VStack {
                    CommandPaletteView(
                        appState: appState,
                        extraActions: [
                            PaletteItem(
                                id: "act-settings",
                                icon: "gearshape.fill",
                                iconTint: .secondary,
                                title: "打开设置",
                                trailing: "⌘,",
                                group: "操作",
                                keywords: "settings preferences 设置 偏好 快捷",
                                run: { appState.showSettings = true }
                            )
                        ],
                        onDismiss: { appState.showCommandPalette = false }
                    )
                    .padding(.top, 90)
                    Spacer()
                }
                .transition(.scale(scale: 0.97, anchor: .top).combined(with: .opacity))
            }
        }
        .animation(.spring(duration: 0.25), value: appState.showCommandPalette)
        .background(shortcutLayer)
        .onChange(of: appState.selectedSection) { _, newValue in
            if ProcessInfo.processInfo.environment["ANTIGRAVITY_VIEW_DEV_RELOAD"] == "1" {
                UserDefaults.standard.set(newValue.rawValue, forKey: "dev.lastSelectedSection")
            }
        }
        .sheet(isPresented: $appState.showSettings) {
            SettingsView(appState: appState)
        }
        .alert(
            "确认切换账号？",
            isPresented: Binding(
                get: { appState.pendingSwitchConfirmationAccount != nil },
                set: { if !$0 { appState.pendingSwitchConfirmationAccount = nil } }
            ),
            presenting: appState.pendingSwitchConfirmationAccount
        ) { target in
            Button("取消", role: .cancel) {
                appState.pendingSwitchConfirmationAccount = nil
            }
            Button("确认切换") {
                appState.performQuickSwitch(target)
            }
        } message: { target in
            Text(appState.switchConfirmationMessage(for: target))
        }
    }

    // MARK: Unified Top Toolbar

    @ToolbarContentBuilder
    private var toolbarContent: some ToolbarContent {
        // 左侧：品牌图标 + 名称 + 本地 WS 在线状态点
        ToolbarItem(placement: .navigation) {
            Button {
                appState.selectedSection = .accounts
            } label: {
                HStack(spacing: 8) {
                    AppBrandIconView(size: 20)
                    Text("Antigravity View")
                        .font(.system(size: 13.5, weight: .semibold, design: .rounded))
                        .lineLimit(1)
                    StatusDot(color: appState.activeWsPort != nil ? .green : .secondary)
                        .padding(.leading, 1)
                }
                .frame(height: 28)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .fixedSize()
            .frame(height: 28)
            .help(appState.activeWsPort.map { "本地 WS :\($0) 运行中 · 点击返回账号总览" } ?? "本地 WS 未启动 · 点击返回账号总览")
        }

        // 居中：⌘K 命令面板搜索触发条
        ToolbarItem(placement: .principal) {
            Button {
                appState.showCommandPalette = true
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                    Text("搜索账号或命令…")
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 12)
                    KeyCap("⌘K")
                }
                .padding(.horizontal, 10)
                .frame(width: 240, height: 28)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.primary.opacity(0.06)))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.8))
            }
            .buttonStyle(.plain)
            .frame(width: 240, height: 28)
        }

        // 右上角：功能页面入口 + 刷新全部 + 设置
        ToolbarItemGroup(placement: .primaryAction) {
            topSectionSwitcher

            Button { appState.refreshAllQuotas() } label: {
                if appState.isRefreshingAll {
                    ContinuousSpinningIcon(
                        symbol: "arrow.clockwise",
                        fontSize: 13.5,
                        weight: .semibold,
                        color: Color(nsColor: .systemBlue)
                    )
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .help(appState.isRefreshingAll ? "正在刷新全部配额…" : "刷新全部配额 (⌘R)")
            .disabled(appState.isRefreshingAll)

            Button { appState.showSettings = true } label: { Image(systemName: "gearshape") }
                .help("设置 (⌘,)")
        }
    }

    private var topSectionSwitcher: some View {
        HStack(spacing: 2) {
            ForEach(SidebarSection.allCases) { section in
                TopNavTabButton(
                    section: section,
                    isSelected: appState.selectedSection == section,
                    count: section == .accounts ? appState.accounts.count : nil
                ) {
                    appState.selectedSection = section
                }
            }
        }
        .padding(2)
        .frame(height: 28)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.primary.opacity(0.06)))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.hairline, lineWidth: 0.7))
        .fixedSize()
    }

    /// 全局快捷键（隐藏按钮承载）。
    private var shortcutLayer: some View {
        ZStack {
            Button("") { appState.showCommandPalette.toggle() }.keyboardShortcut("k", modifiers: .command)
            Button("") { appState.refreshAllQuotas() }.keyboardShortcut("r", modifiers: .command)
            Button("") { appState.selectedSection = .accounts; appState.addAccountRequested = true }.keyboardShortcut("n", modifiers: .command)
            Button("") { appState.switchToRecommended() }.keyboardShortcut("s", modifiers: [.command, .shift])
            Button("") { appState.showSettings.toggle() }.keyboardShortcut(",", modifiers: .command)
            ForEach(Array(SidebarSection.allCases.enumerated()), id: \.element) { idx, sec in
                if idx < 9 {
                    Button("") { appState.selectedSection = sec }
                        .keyboardShortcut(KeyEquivalent(Character(String(idx + 1))), modifiers: .command)
                } else if idx == 9 {
                    Button("") { appState.selectedSection = sec }
                        .keyboardShortcut("0", modifiers: .command)
                }
            }
        }
        .opacity(0).frame(width: 0, height: 0).allowsHitTesting(false)
    }

    @ViewBuilder
    private var detailContent: some View {
        switch appState.selectedSection {
        case .accounts:
            AccountsView(appState: appState)
        case .tokenUsage:
            TokenUsageView(appState: appState)
        case .speedTest:
            SpeedTestView(appState: appState)
        case .mfaVault:
            MfaVaultView(appState: appState)
        }
    }
}

/// 顶部一体化工具栏右侧的紧凑分段导航项。
private struct TopNavTabButton: View {
    let section: SidebarSection
    let isSelected: Bool
    let count: Int?
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: section.icon)
                    .font(.system(size: 11.5, weight: isSelected ? .semibold : .regular))
                    .foregroundStyle(isSelected ? Color.accentColor : .secondary)
                Text(section.title)
                    .font(.system(size: 12, weight: isSelected ? .semibold : .regular))
                    .foregroundStyle(isSelected ? Color.primary : Color.secondary)
                    .lineLimit(1)
                if let count, count > 0 {
                    Text("\(count)")
                        .font(.system(size: 10, weight: .semibold).monospacedDigit())
                        .foregroundStyle(isSelected ? Color.accentColor : Color.secondary.opacity(0.8))
                        .padding(.horizontal, 4.5)
                        .padding(.vertical, 1)
                        .background(
                            Capsule().fill(isSelected ? Color.accentColor.opacity(0.12) : Color.primary.opacity(0.06))
                        )
                }
            }
            .padding(.horizontal, 9)
            .frame(height: 24)
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(isSelected ? Color.cardFill : (hovering ? Color.primary.opacity(0.04) : Color.clear))
                    .shadow(color: isSelected ? Color.black.opacity(0.08) : .clear, radius: 1.5, y: 0.5)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .help(section.shortcutDigit.map { "\(section.title) (⌘\($0))" } ?? section.title)
    }
}
