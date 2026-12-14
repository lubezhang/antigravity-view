import Foundation

public enum InstanceRegistryKind: String, Codable, CaseIterable, Sendable {
    case desktop = "antigravity_legacy_instances.json"
    case ide = "instances.json"

    public var displayName: String {
        switch self {
        case .desktop: return "Antigravity Desktop"
        case .ide: return "Antigravity IDE"
        }
    }
}

public enum InstanceLaunchMode: String, Codable, CaseIterable, Sendable {
    case app
    case cli
}

public enum InstanceInitMode: String, Codable, CaseIterable, Sendable {
    case copy
    case empty
    case existingDir = "existing_dir"
}

public struct DefaultInstanceConfig: Codable, Sendable, Equatable {
    public var bindAccountId: String?
    public var extraArgs: String
    public var launchMode: InstanceLaunchMode
    public var followLocalAccount: Bool
    public var lastPid: Int32?

    enum CodingKeys: String, CodingKey {
        case bindAccountId = "bind_account_id"
        case extraArgs = "extra_args"
        case launchMode = "launch_mode"
        case followLocalAccount = "follow_local_account"
        case lastPid = "last_pid"
    }

    public init(
        bindAccountId: String? = nil,
        extraArgs: String = "",
        launchMode: InstanceLaunchMode = .app,
        followLocalAccount: Bool = true,
        lastPid: Int32? = nil
    ) {
        self.bindAccountId = bindAccountId
        self.extraArgs = extraArgs
        self.launchMode = launchMode
        self.followLocalAccount = followLocalAccount
        self.lastPid = lastPid
    }
}

public struct InstanceProfile: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var name: String
    public var userDataDir: String
    public var workingDir: String?
    public var extraArgs: String
    public var bindAccountId: String?
    public var launchMode: InstanceLaunchMode
    public var managedDirectory: Bool
    public var createdAt: Int64
    public var lastLaunchedAt: Int64?
    public var lastPid: Int32?

    enum CodingKeys: String, CodingKey {
        case id, name
        case userDataDir = "user_data_dir"
        case workingDir = "working_dir"
        case extraArgs = "extra_args"
        case bindAccountId = "bind_account_id"
        case launchMode = "launch_mode"
        case managedDirectory = "managed_directory"
        case createdAt = "created_at"
        case lastLaunchedAt = "last_launched_at"
        case lastPid = "last_pid"
    }

    public init(
        id: String = UUID().uuidString.lowercased(),
        name: String,
        userDataDir: String,
        workingDir: String? = nil,
        extraArgs: String = "",
        bindAccountId: String? = nil,
        launchMode: InstanceLaunchMode = .app,
        managedDirectory: Bool = true,
        createdAt: Int64 = Int64(Date().timeIntervalSince1970),
        lastLaunchedAt: Int64? = nil,
        lastPid: Int32? = nil
    ) {
        self.id = id
        self.name = name
        self.userDataDir = userDataDir
        self.workingDir = workingDir
        self.extraArgs = extraArgs
        self.bindAccountId = bindAccountId
        self.launchMode = launchMode
        self.managedDirectory = managedDirectory
        self.createdAt = createdAt
        self.lastLaunchedAt = lastLaunchedAt
        self.lastPid = lastPid
    }
}

public struct InstanceViewItem: Identifiable, Sendable, Equatable {
    public var id: String
    public var kind: InstanceRegistryKind
    public var isDefault: Bool
    public var name: String
    public var userDataDir: String
    public var workingDir: String?
    public var extraArgs: String
    public var bindAccountId: String?
    public var launchMode: InstanceLaunchMode
    public var managedDirectory: Bool
    public var running: Bool
    public var initialized: Bool
    public var activePid: Int32?

    public init(
        id: String,
        kind: InstanceRegistryKind,
        isDefault: Bool,
        name: String,
        userDataDir: String,
        workingDir: String? = nil,
        extraArgs: String = "",
        bindAccountId: String? = nil,
        launchMode: InstanceLaunchMode = .app,
        managedDirectory: Bool = false,
        running: Bool = false,
        initialized: Bool = false,
        activePid: Int32? = nil
    ) {
        self.id = id
        self.kind = kind
        self.isDefault = isDefault
        self.name = name
        self.userDataDir = userDataDir
        self.workingDir = workingDir
        self.extraArgs = extraArgs
        self.bindAccountId = bindAccountId
        self.launchMode = launchMode
        self.managedDirectory = managedDirectory
        self.running = running
        self.initialized = initialized
        self.activePid = activePid
    }
}

public struct SwitchHistoryEntry: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var timestamp: Int64
    public var targetAccountId: String
    public var targetEmail: String
    public var client: AntigravityLaunchClient
    public var triggerType: String // "manual" | "auto"
    public var triggerSource: String // "ui" | "menu_bar" | "floating_card" | "auto_switch" | "ws" | "cli" | "mcp"
    public var localWriteSucceeded: Bool
    public var localWriteDurationMs: Int64
    public var seamlessSwitchAttempted: Bool
    public var seamlessSwitchSucceeded: Bool?
    public var totalDurationMs: Int64
    public var errorStage: String?
    public var errorCode: String?
    public var errorMessage: String?
    public var autoSwitchReason: String?
    public var autoSwitchThreshold: Int?
    public var autoSwitchHitGroup: String?
    public var autoSwitchCredits: Double?
    public var autoSwitchCandidateCount: Int?

    public init(
        id: String = UUID().uuidString.lowercased(),
        timestamp: Int64 = Int64(Date().timeIntervalSince1970),
        targetAccountId: String,
        targetEmail: String,
        client: AntigravityLaunchClient,
        triggerType: String,
        triggerSource: String,
        localWriteSucceeded: Bool,
        localWriteDurationMs: Int64 = 0,
        seamlessSwitchAttempted: Bool = false,
        seamlessSwitchSucceeded: Bool? = nil,
        totalDurationMs: Int64 = 0,
        errorStage: String? = nil,
        errorCode: String? = nil,
        errorMessage: String? = nil,
        autoSwitchReason: String? = nil,
        autoSwitchThreshold: Int? = nil,
        autoSwitchHitGroup: String? = nil,
        autoSwitchCredits: Double? = nil,
        autoSwitchCandidateCount: Int? = nil
    ) {
        self.id = id
        self.timestamp = timestamp
        self.targetAccountId = targetAccountId
        self.targetEmail = targetEmail
        self.client = client
        self.triggerType = triggerType
        self.triggerSource = triggerSource
        self.localWriteSucceeded = localWriteSucceeded
        self.localWriteDurationMs = localWriteDurationMs
        self.seamlessSwitchAttempted = seamlessSwitchAttempted
        self.seamlessSwitchSucceeded = seamlessSwitchSucceeded
        self.totalDurationMs = totalDurationMs
        self.errorStage = errorStage
        self.errorCode = errorCode
        self.errorMessage = errorMessage
        self.autoSwitchReason = autoSwitchReason
        self.autoSwitchThreshold = autoSwitchThreshold
        self.autoSwitchHitGroup = autoSwitchHitGroup
        self.autoSwitchCredits = autoSwitchCredits
        self.autoSwitchCandidateCount = autoSwitchCandidateCount
    }
}
