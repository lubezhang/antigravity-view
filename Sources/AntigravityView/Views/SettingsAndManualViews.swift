import AntigravityCore
import AntigravityServices
import AppKit
import SwiftUI

struct SettingsView: View {
    @Bindable var appState: AppState
    @Environment(\.dismiss) private var dismiss
    @State private var tab = 0
    @State private var webdavBackups: [WebDavRemoteBackupItem] = []

    var body: some View {
        VStack(spacing: 0) {
            // 顶部原生弹窗标题与分段标签
            HStack(spacing: 14) {
                Text("设置")
                    .font(.system(size: 17, weight: .bold, design: .rounded))

                Spacer(minLength: 8)

                Picker("", selection: $tab) {
                    Text("常用").tag(0)
                    Text("配额与切号").tag(1)
                    Text("数据与备份").tag(2)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 320)

                Spacer(minLength: 8)

                OutlineActionButton(title: "完成", compact: true) {
                    dismiss()
                }
                .keyboardShortcut(.escape, modifiers: [])
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 14)
            .background(Color.cardFill)

            Divider().opacity(0.65)

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    switch tab {
                    case 0: generalSettingsTab
                    case 1: quotaAndAutoSwitchTab
                    default: dataAndBackupTab
                    }
                }
                .padding(20)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(Color.canvasBackground)
        }
        .frame(width: 760, height: 600)
    }

    private var hasAnyClientInfo: Bool {
        appState.desktopClientInfo?.installed == true
            || appState.ideClientInfo?.installed == true
            || appState.cliClientInfo?.installed == true
    }

    private var generalSettingsTab: some View {
        VStack(alignment: .leading, spacing: 14) {
            FormCard(title: "常用开关与外观") {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Text("外观主题").font(.system(size: 13))
                        Spacer()
                        Picker("", selection: binding(\.themeMode)) {
                            Label("跟随系统", systemImage: "circle.lefthalf.filled").tag(AppThemeMode.system)
                            Label("浅色", systemImage: "sun.max").tag(AppThemeMode.light)
                            Label("深色", systemImage: "moon").tag(AppThemeMode.dark)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .frame(width: 260)
                    }

                    Divider().opacity(0.6)

                    SettingsForm {
                        Toggle("智能自动切号", isOn: binding(\.autoSwitch.enabled))
                        Toggle("切号后自动启动 / 重启客户端", isOn: binding(\.launchOnSwitch))
                        Toggle("菜单栏配额直显", isOn: binding(\.menuBarQuotaEnabled))
                        Toggle("Composer 状态栏额度胶囊（CDP 90s 回传）", isOn: binding(\.desktopQuotaCapsuleEnabled))
                        Toggle("桌面端中文化注入（CDP 词典 + 模板）", isOn: binding(\.desktopChineseEnabled))
                        Divider()
                        Toggle("开机自启动", isOn: binding(\.launchAtLogin))
                        Toggle("后台自动发现本机登录账号（仅读 state.vscdb，无 Keychain 弹窗）", isOn: binding(\.autoImportFromLocalEnabled))
                    }

                    if hasAnyClientInfo {
                        Divider().opacity(0.6)
                        HStack(spacing: 8) {
                            Text("本机已检测客户端")
                                .font(.system(size: 12))
                                .foregroundStyle(.secondary)
                            Spacer()
                            if let desk = appState.desktopClientInfo, desk.installed {
                                Badge(text: "App \(desk.version ?? "已安装")", color: .blue)
                            }
                            if let ide = appState.ideClientInfo, ide.installed {
                                Badge(text: "IDE \(ide.version ?? "已安装")", color: .purple)
                            }
                            if let cli = appState.cliClientInfo, cli.installed {
                                Badge(text: "agy \(cli.version ?? "OK")", color: .green)
                            }
                        }
                    }
                }
                .padding(6)
            }

            FormCard(title: "macOS 菜单栏细节") {
                SettingsForm {
                    Picker("菜单栏布局", selection: binding(\.menuBarQuotaLayout)) {
                        Text("横向单行").tag(MenuBarQuotaLayout.horizontal)
                        Text("紧凑双行").tag(MenuBarQuotaLayout.stacked)
                    }
                    Toggle("显示邮箱前 4 位前缀", isOn: binding(\.menuBarShowAccountPrefix))
                    Picker("监控指标", selection: binding(\.menuBarAntigravityMetric)) {
                        Text("自动（最低剩余%）").tag("")
                        Text("Claude 5h").tag("claude:5h")
                        Text("Claude Weekly").tag("claude:weekly")
                        Text("Gemini 5h").tag("gemini:5h")
                        Text("Gemini Weekly").tag("gemini:weekly")
                        Text("Carbon Weekly").tag("carbon:weekly")
                    }
                }.padding(6)
            }

            FormCard(title: "客户端路径配置") {
                SettingsForm {
                    TextField("Antigravity Desktop 路径", text: binding(\.antigravityLegacyAppPath))
                    TextField("Antigravity IDE 路径", text: binding(\.antigravityAppPath))
                    TextField("agy CLI 路径（留空自动探测）", text: binding(\.antigravityCliPath))
                    TextField("默认终端程序（Terminal / iTerm）", text: binding(\.defaultTerminalApp))
                }.padding(6)
            }
        }
    }

    private var quotaAndAutoSwitchTab: some View {
        VStack(alignment: .leading, spacing: 14) {
            FormCard(title: "定时刷新与预警") {
                SettingsForm {
                    Stepper("全量自动刷新间隔：\(appState.config.autoRefreshMinutes) 分钟", value: binding(\.autoRefreshMinutes), in: 0...1440)
                    Stepper("当前账号高频刷新间隔：\(appState.config.currentAccountRefreshMinutes) 分钟", value: binding(\.currentAccountRefreshMinutes), in: 0...999)
                    Toggle("IDE < 2.6 扩展无感双通道切号", isOn: binding(\.dualSwitchNoRestartEnabled))
                    Toggle("启用低配额系统通知预警", isOn: binding(\.quotaAlertEnabled))
                    Stepper("预警阈值：\(appState.config.quotaAlertThreshold)%", value: binding(\.quotaAlertThreshold), in: 1...90)
                }.padding(6)
            }

            FormCard(title: "智能自动切号策略（族级 > 5h/Weekly 分窗口 > 全局阈值）") {
                SettingsForm {
                    Stepper("全局统一阈值：\(appState.config.autoSwitch.threshold)%", value: binding(\.autoSwitch.threshold), in: 0...95)
                    Toggle("启用 5h / Weekly 分窗口双阈值", isOn: binding(\.autoSwitch.windowThresholdsEnabled))
                    if appState.config.autoSwitch.windowThresholdsEnabled {
                        Stepper("5h 窗口阈值：\(appState.config.autoSwitch.fiveHourThreshold)%", value: binding(\.autoSwitch.fiveHourThreshold), in: 0...95)
                        Stepper("Weekly 窗口阈值：\(appState.config.autoSwitch.weeklyThreshold)%", value: binding(\.autoSwitch.weeklyThreshold), in: 0...95)
                    }
                    Toggle("监控 Claude 族", isOn: binding(\.autoSwitch.claudeEnabled))
                    Toggle("监控 Antigravity (Gemini/Carbon) 族", isOn: binding(\.autoSwitch.antigravityEnabled))
                    Toggle("启用 AI Credits 积分监控", isOn: binding(\.autoSwitch.creditsEnabled))
                    if appState.config.autoSwitch.creditsEnabled {
                        Stepper("Credits 阈值：\(appState.config.autoSwitch.creditsThreshold)", value: binding(\.autoSwitch.creditsThreshold), in: 0...500)
                    }
                }.padding(6)
            }

            FormCard(title: "桌面端 CDP 默认预设") {
                SettingsForm {
                    Picker("默认布局预设", selection: binding(\.desktopLayout)) {
                        Text("Software Engineering").tag(DesktopLayoutPreset.softwareEngineering)
                        Text("Knowledge Work").tag(DesktopLayoutPreset.knowledgeWork)
                    }
                    Picker("默认权限预设", selection: binding(\.desktopPermission)) {
                        Text("Request Review").tag(DesktopPermissionPreset.requestReview)
                        Text("Default").tag(DesktopPermissionPreset.default)
                        Text("Auto").tag(DesktopPermissionPreset.auto)
                        Text("Turbo").tag(DesktopPermissionPreset.turbo)
                    }
                }.padding(6)
            }
        }
    }

    private var dataAndBackupTab: some View {
        VStack(alignment: .leading, spacing: 14) {
            FormCard(title: "数据目录与定时本地备份（.json + .zip 双格式）") {
                VStack(alignment: .leading, spacing: 10) {
                    LabeledContent("当前数据目录", value: appState.paths.rootDir.path)
                    Toggle("启用 24 小时定时本地自动备份", isOn: binding(\.scheduledBackup.enabled))
                    Stepper("保留天数：\(appState.config.scheduledBackup.retentionDays) 天", value: binding(\.scheduledBackup.retentionDays), in: 1...365)
                    HStack {
                        Button("立即创建双格式备份") {
                            Task {
                                if let zip = try? await appState.backupService.createDualFormatBackup() {
                                    await MainActor.run { appState.showToast("备份完成：\(zip.lastPathComponent)") }
                                }
                            }
                        }.buttonStyle(.borderedProminent)
                        Button("打开数据目录") {
                            NSWorkspace.shared.open(appState.paths.rootDir)
                        }
                    }
                }.padding(6)
            }

            FormCard(title: "WebDAV 云同步（域名白名单 + 路径穿越防呆）") {
                SettingsForm {
                    Toggle("全局外连总开关", isOn: binding(\.globalOutboundEnabled))
                    Toggle("启用 WebDAV 自动同步", isOn: binding(\.webdav.enabled))
                    TextField("服务器地址 (https://...)", text: binding(\.webdav.serverUrl))
                    TextField("远端目录", text: binding(\.webdav.remoteDir))
                    TextField("用户名", text: binding(\.webdav.username))
                    SecureField("密码（永不导出）", text: binding(\.webdav.password))
                    HStack {
                        Button("拉取远端备份列表") {
                            Task {
                                do {
                                    let list = try await appState.backupService.listWebDavBackups()
                                    await MainActor.run { webdavBackups = list }
                                } catch {
                                    await MainActor.run { appState.showToast(error.localizedDescription) }
                                }
                            }
                        }
                    }
                    ForEach(webdavBackups) { item in
                        HStack {
                            Text(item.filename).font(.caption)
                            Spacer()
                            Button("还原") {
                                Task {
                                    if let cnt = try? await appState.backupService.downloadAndRestoreWebDav(filename: item.filename) {
                                        await MainActor.run { appState.reloadAllData(); appState.showToast("已从 WebDAV 还原 \(cnt) 个账号") }
                                    }
                                }
                            }.controlSize(.mini)
                        }
                    }
                }.padding(6)
            }
        }
    }

    private func binding<T>(_ keyPath: WritableKeyPath<AppConfig, T>) -> Binding<T> {
        Binding(
            get: { appState.config[keyPath: keyPath] },
            set: { newVal in appState.updateConfig { $0[keyPath: keyPath] = newVal } }
        )
    }
}
