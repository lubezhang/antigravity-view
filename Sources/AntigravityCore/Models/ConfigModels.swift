import Foundation

public enum AppThemeMode: String, Codable, CaseIterable, Sendable {
    case system, light, dark
}

public enum WindowCloseBehavior: String, Codable, CaseIterable, Sendable {
    case ask, minimizeToTray, quit
}

public enum MenuBarQuotaLayout: String, Codable, CaseIterable, Sendable {
    case horizontal, stacked
}

public enum DesktopLayoutPreset: String, Codable, CaseIterable, Sendable {
    case softwareEngineering = "software_engineering"
    case knowledgeWork = "knowledge_work"
}

public enum DesktopPermissionPreset: String, Codable, CaseIterable, Sendable {
    case requestReview = "request_review"
    case `default` = "default"
    case auto = "auto"
    case turbo = "turbo"
}

public enum AutoSwitchScopeMode: String, Codable, CaseIterable, Sendable {
    case anyGroup = "any_group"
    case selectedGroups = "selected_groups"
}

public enum AutoSwitchAccountScopeMode: String, Codable, CaseIterable, Sendable {
    case allAccounts = "all_accounts"
    case selectedAccounts = "selected_accounts"
}

public enum AccountViewMode: String, Codable, CaseIterable, Sendable {
    case grid, list, compact
}

public struct WebDavConfig: Codable, Sendable, Equatable {
    public var enabled: Bool = false
    public var serverUrl: String = ""
    public var remoteDir: String = "/antigravity-view-backups"
    public var username: String = ""
    public var password: String = ""
    public var retentionDays: Int = 15
    public var allowedDomains: [String] = []

    public init() {}
}

public struct ScheduledBackupConfig: Codable, Sendable, Equatable {
    public var enabled: Bool = true
    public var includeAccounts: Bool = true
    public var includeConfig: Bool = true
    public var intervalHours: Int = 24
    public var retentionDays: Int = 15
    public var customBackupDir: String? = nil
    public var lastBackupAt: Int64? = nil

    public init() {}
}

public struct AutoSwitchConfig: Codable, Sendable, Equatable {
    public var enabled: Bool = false
    public var threshold: Int = 5
    public var claudeEnabled: Bool = true
    public var claudeThreshold: Int? = nil
    public var antigravityEnabled: Bool = true
    public var antigravityThreshold: Int? = nil
    public var windowThresholdsEnabled: Bool = false
    public var fiveHourThreshold: Int = 5
    public var weeklyThreshold: Int = 5
    public var creditsEnabled: Bool = false
    public var creditsThreshold: Int = 5
    public var scopeMode: AutoSwitchScopeMode = .anyGroup
    public var selectedGroupIds: [String] = []
    public var accountScopeMode: AutoSwitchAccountScopeMode = .allAccounts
    public var selectedAccountIds: [String] = []
    public var selectedTags: [String] = []
    public var selectedAccountGroupIds: [String] = []

    public init() {}
}

public struct AppConfig: Codable, Sendable, Equatable {
    // Paths & clients
    public var antigravityLegacyAppPath: String = "/Applications/Antigravity.app"
    public var antigravityAppPath: String = "/Applications/Antigravity IDE.app"
    public var antigravityCliPath: String = ""
    public var lastLaunchClient: AntigravityLaunchClient = .antigravity
    public var lastCliWorkingDir: String = ""
    public var defaultTerminalApp: String = "Terminal"
    public var customBrowserPath: String = ""
    public var preferredBrowser: String = "system"

    // Network & Integrations
    public var globalOutboundEnabled: Bool = true
    public var globalProxyEnabled: Bool = false
    public var globalProxyUrl: String = ""
    public var platformProxyUrl: String = ""
    public var wsEnabled: Bool = true
    public var wsPort: Int = 19528
    public var reportEnabled: Bool = false
    public var reportPort: Int = 18081
    public var reportToken: String = ""

    // Quota & Switch
    public var autoRefreshMinutes: Int = 15
    public var currentAccountRefreshMinutes: Int = 1
    public var currentAccountRefreshOverrides: [String: Int] = [:] // email -> minutes (-1 disables)
    public var launchOnSwitch: Bool = true
    public var dualSwitchNoRestartEnabled: Bool = false
    public var quotaAlertEnabled: Bool = false
    public var quotaAlertThreshold: Int = 20
    public var autoSwitch: AutoSwitchConfig = AutoSwitchConfig()

    // Desktop Enhancements (CDP)
    public var desktopChineseEnabled: Bool = false
    public var desktopQuotaCapsuleEnabled: Bool = false
    public var desktopLayout: DesktopLayoutPreset = .softwareEngineering
    public var desktopPermission: DesktopPermissionPreset = .requestReview
    public var showDesktopQuickBar: Bool = true

    // Wakeup
    public var wakeupOnStartupEnabled: Bool = false
    public var wakeupOnStartupDelaySeconds: Int = 30
    public var wakeupOverridePlugin: Bool = true
    public var wakeupTransportMode: String = "acp" // acp | client_gateway | clientless

    // Menu Bar & Floating Card
    public var menuBarQuotaEnabled: Bool = true
    public var menuBarQuotaLayout: MenuBarQuotaLayout = .horizontal
    public var menuBarShowAccountPrefix: Bool = true
    public var menuBarAntigravityMetric: String = "" // "" = lowest
    public var floatingCardShowOnStartup: Bool = false
    public var floatingCardAlwaysOnTop: Bool = true
    public var floatingCardMinimal: Bool = false
    public var floatingCardBackgroundOpacity: Double = 0.96
    public var floatingCardConfirmOnClose: Bool = false
    public var floatingCardPositionX: Double? = nil
    public var floatingCardPositionY: Double? = nil

    // Data & Backup
    public var autoImportFromLocalEnabled: Bool = false
    public var scheduledBackup: ScheduledBackupConfig = ScheduledBackupConfig()
    public var webdav: WebDavConfig = WebDavConfig()
    public var customAntigravityDataDir: String = ""

    // General & Appearance
    public var language: String = "zh-Hans"
    public var themeMode: AppThemeMode = .system
    public var accentColorHex: String = "#0A84FF"
    public var uiScale: Double = 1.0
    public var reduceMotion: Bool = false
    public var privacyMode: Bool = false
    public var launchAtLogin: Bool = false
    public var startMinimized: Bool = false
    public var defaultPage: String = "dashboard"
    public var closeBehavior: WindowCloseBehavior = .minimizeToTray
    public var accountsViewMode: AccountViewMode = .grid
    public var mainWindowFrame: [Double]? = nil // [x, y, w, h]

    public init() {}

    /// Copy safe for Data Transfer export (strips WebDAV password & local machine paths).
    public func sanitizedForTransfer() -> AppConfig {
        var copy = self
        copy.webdav.password = ""
        copy.scheduledBackup.customBackupDir = nil
        copy.mainWindowFrame = nil
        return copy
    }
}
