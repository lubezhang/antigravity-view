import AntigravityCore
import Foundation

public enum SwitchErrorCode: String, Error, LocalizedError, Sendable {
    case busy = "ANTIGRAVITY_SWITCH_BUSY"
    case proxyRestartRequired = "ANTIGRAVITY_PROXY_RESTART_REQUIRED"
    case targetInvalid = "WS_SWITCH_TARGET_INVALID"
    case pendingOAuth = "ANTIGRAVITY_ACCOUNT_PENDING_OAUTH"
    case stateSaveFailed = "ANTIGRAVITY_SWITCH_STATE_SAVE_FAILED"
    case launchFailed = "ANTIGRAVITY_LAUNCH_FAILED"
    case credentialWriteFailed = "ANTIGRAVITY_CREDENTIAL_WRITE_FAILED"
    case clientNotInstalled = "ANTIGRAVITY_CLIENT_NOT_INSTALLED"

    public var errorDescription: String? { rawValue }
}

public struct SwitchExecutionResult: Sendable {
    public let account: Account
    public let client: AntigravityLaunchClient
    public let localWriteSucceeded: Bool
    public let seamlessSwitchUsed: Bool
    public let launchedPid: Int32?
    public let launchOnlyRetryAvailable: Bool
    public let warnings: [String]
}

public struct SwitchRequest: Sendable {
    public let accountId: String
    public let client: AntigravityLaunchClient
    public let launchAfterSwitch: Bool
    public let triggerType: String
    public let triggerSource: String
    public let userDataDirOverride: String?
    public let cliWorkingDir: String?
    public let autoSwitchMeta: (reason: String, threshold: Int?, hitGroup: String?, credits: Double?, candidateCount: Int)?

    public init(
        accountId: String,
        client: AntigravityLaunchClient,
        launchAfterSwitch: Bool = true,
        triggerType: String = "manual",
        triggerSource: String = "ui",
        userDataDirOverride: String? = nil,
        cliWorkingDir: String? = nil,
        autoSwitchMeta: (reason: String, threshold: Int?, hitGroup: String?, credits: Double?, candidateCount: Int)? = nil
    ) {
        self.accountId = accountId
        self.client = client
        self.launchAfterSwitch = launchAfterSwitch
        self.triggerType = triggerType
        self.triggerSource = triggerSource
        self.userDataDirOverride = userDataDirOverride
        self.cliWorkingDir = cliWorkingDir
        self.autoSwitchMeta = autoSwitchMeta
    }
}

/// Global single-flight Antigravity switch coordinator supporting Desktop (<2.0 & >=2.0), IDE (<2.6 & >=2.6),
/// `agy` CLI, IDE `<2.6` DualNoRestart via WebSocket hook, proxy-restart guard, failure recovery, and 200-entry audit history.
public actor AccountSwitchCoordinator {
    private let accountStore: AccountStore
    private let configStore: ConfigStore
    private let instanceStore: InstanceRegistryStore
    private let historyStore: WakeupAndHistoryStore
    private let oauthService: GoogleOAuthService

    private var switchInProgress = false

    // Injectable hooks for later phases (Proxy, CDP, WebSocket DualNoRestart)
    public var resolveProxyLaunchParams: (@Sendable (String, AntigravityLaunchClient) async -> (env: [String: String], electronArgs: [String], hasManagedProxy: Bool))?
    public var allocateDesktopCdpArgs: (@Sendable (String, String?) async -> [String])?
    public var dispatchSeamlessPluginSwitch: (@Sendable (Account, String, String) async -> Bool)?
    public var onAccountSwitched: (@Sendable (Account, AntigravityLaunchClient) -> Void)?

    public init(
        accountStore: AccountStore,
        configStore: ConfigStore,
        instanceStore: InstanceRegistryStore,
        historyStore: WakeupAndHistoryStore,
        oauthService: GoogleOAuthService = GoogleOAuthService()
    ) {
        self.accountStore = accountStore
        self.configStore = configStore
        self.instanceStore = instanceStore
        self.historyStore = historyStore
        self.oauthService = oauthService
    }

    public func setHooks(
        proxyResolver: (@Sendable (String, AntigravityLaunchClient) async -> (env: [String: String], electronArgs: [String], hasManagedProxy: Bool))? = nil,
        cdpAllocator: (@Sendable (String, String?) async -> [String])? = nil,
        seamlessDispatcher: (@Sendable (Account, String, String) async -> Bool)? = nil,
        onSwitched: (@Sendable (Account, AntigravityLaunchClient) -> Void)? = nil
    ) {
        if let proxyResolver { self.resolveProxyLaunchParams = proxyResolver }
        if let cdpAllocator { self.allocateDesktopCdpArgs = cdpAllocator }
        if let seamlessDispatcher { self.dispatchSeamlessPluginSwitch = seamlessDispatcher }
        if let onSwitched { self.onAccountSwitched = onSwitched }
    }

    public func switchAccount(_ request: SwitchRequest) async throws -> SwitchExecutionResult {
        guard !switchInProgress else { throw SwitchErrorCode.busy }
        switchInProgress = true
        defer { switchInProgress = false }

        let totalStart = Date()
        let config = configStore.load()
        var targetAccount = try accountStore.loadAccount(id: request.accountId)
        guard !targetAccount.pendingOAuth else {
            throw SwitchErrorCode.pendingOAuth
        }

        let sourceAccountId = accountStore.currentAccountId()
        var warnings: [String] = []
        if targetAccount.token.lacksAicodeScope() {
            warnings.append("该账号缺少 aicode 授权范围，新版 Antigravity 客户端可能会自动登出，建议重新 OAuth 授权。")
        }

        // Step 1: Prepare fresh token (60s timeout guard)
        let tokenToRefresh = targetAccount.token
        let oauth = self.oauthService
        let freshToken = try await withTimeout(seconds: 60) {
            try await oauth.ensureFreshToken(tokenToRefresh)
        }
        targetAccount.token = freshToken
        let nowSec = Int64(Date().timeIntervalSince1970)
        targetAccount.lastUsed = nowSec

        let clientInfo: InstalledClientInfo
        switch request.client {
        case .antigravity: clientInfo = ClientDetector.detectDesktop(configuredPath: config.antigravityLegacyAppPath)
        case .antigravityIDE: clientInfo = ClientDetector.detectIDE(configuredPath: config.antigravityAppPath)
        case .cli: clientInfo = ClientDetector.detectAgyCLI(configuredPath: config.antigravityCliPath)
        }

        // Resolve proxy settings for source & target
        let emptyProxy: (env: [String: String], electronArgs: [String], hasManagedProxy: Bool) = (env: [:], electronArgs: [], hasManagedProxy: false)
        let targetProxy = await resolveProxyLaunchParams?(targetAccount.id, request.client) ?? emptyProxy
        let sourceProxy = sourceAccountId != nil
            ? (await resolveProxyLaunchParams?(sourceAccountId!, request.client) ?? emptyProxy)
            : emptyProxy

        // Check IDE < 2.6 DualNoRestart eligibility
        let isIdeLegacy = (request.client == .antigravityIDE && clientInfo.authMode == .legacyStateDb)
        let wantsDualNoRestart = isIdeLegacy && request.launchAfterSwitch && config.launchOnSwitch && config.dualSwitchNoRestartEnabled
        if wantsDualNoRestart && (targetProxy.hasManagedProxy || sourceProxy.hasManagedProxy) {
            recordHistory(request: request, account: targetAccount, localWriteOk: false, localWriteMs: 0, seamlessAttempted: true, seamlessOk: false, totalStart: totalStart, errorStage: "proxy_guard", errorCode: SwitchErrorCode.proxyRestartRequired.rawValue, errorMsg: "存在托管代理绑定，严禁无感热切，请关闭无感切号或重启客户端生效。")
            throw SwitchErrorCode.proxyRestartRequired
        }

        // Snapshot running processes & hubs before stopping (matching cockpit-tools antigravity_shared_switch.rs)
        let registryKind: InstanceRegistryKind = (request.client == .antigravityIDE) ? .ide : .desktop
        let userDataDir = request.userDataDirOverride ?? MacOSProcessController.defaultUserDataDir(for: registryKind)
        let isDefault = (request.userDataDirOverride == nil)
        let runningBefore = (request.client == .cli) ? [] : MacOSProcessController.matchingProcesses(kind: registryKind, userDataDir: userDataDir, isDefault: isDefault)
        let preservedDebugArgs = runningBefore.first?.preservedDebugArgs ?? []

        // Detect companion shared-credential client (Desktop <-> IDE >= 2.6 share the same macOS Keychain)
        let ideInfo = ClientDetector.detectIDE(configuredPath: config.antigravityAppPath)
        let desktopInfo = ClientDetector.detectDesktop(configuredPath: config.antigravityLegacyAppPath)
        let ideDefaultDir = MacOSProcessController.defaultUserDataDir(for: .ide)
        let desktopDefaultDir = MacOSProcessController.defaultUserDataDir(for: .desktop)

        let ideIsShared = isDefault && clientInfo.authMode == .systemCredential && ideInfo.installed && ideInfo.authMode == .systemCredential
        let desktopIsShared = isDefault && clientInfo.authMode == .systemCredential && desktopInfo.installed && desktopInfo.authMode == .systemCredential

        let companionIdeBefore: [RunningClientProcess] = (request.client == .antigravity && ideIsShared)
            ? MacOSProcessController.matchingProcesses(kind: .ide, userDataDir: ideDefaultDir, isDefault: true)
            : []
        let companionDesktopBefore: [RunningClientProcess] = (request.client == .antigravityIDE && desktopIsShared)
            ? MacOSProcessController.matchingProcesses(kind: .desktop, userDataDir: desktopDefaultDir, isDefault: true)
            : []
        let companionIdeDebugArgs = companionIdeBefore.first?.preservedDebugArgs ?? []
        let companionDesktopDebugArgs = companionDesktopBefore.first?.preservedDebugArgs ?? []

        let hubsToStop: [AgyHubProcessSnapshot] = (clientInfo.authMode == .systemCredential)
            ? AgyHubController.snapshotHubs(
                targetClient: request.client,
                restartIde: request.client == .antigravityIDE || !companionIdeBefore.isEmpty
            )
            : []

        // Stop target app (and any running shared-credential companion) completely BEFORE writing credentials
        var stoppedForRestart = false
        var companionIdeStopped = false
        var companionDesktopStopped = false

        if request.client != .cli && !wantsDualNoRestart {
            if isDefault, let appPath = clientInfo.path {
                let runningBundlePids = MacOSProcessController.listAllBundleProcesses(appBundlePath: appPath)
                if !runningBefore.isEmpty || !runningBundlePids.isEmpty {
                    let cleanStopped = MacOSProcessController.stopAppBundleCompletely(
                        appBundlePath: appPath,
                        mainPids: runningBefore.map(\.pid)
                    )
                    stoppedForRestart = true
                    if !cleanStopped {
                        warnings.append("部分 Antigravity 后台进程未能及时退出，若新账号未生效请手动重启客户端。")
                    }
                }
            } else if !runningBefore.isEmpty {
                _ = MacOSProcessController.stopProcesses(runningBefore.map(\.pid), forceForRestart: false)
                stoppedForRestart = true
            }

            // Close running shared-credential companion IDE before writing shared Keychain + IDE state.vscdb
            if request.client == .antigravity && ideIsShared, let idePath = ideInfo.path {
                let idePids = MacOSProcessController.listAllBundleProcesses(appBundlePath: idePath)
                if !companionIdeBefore.isEmpty || !idePids.isEmpty {
                    _ = MacOSProcessController.stopAppBundleCompletely(
                        appBundlePath: idePath,
                        mainPids: companionIdeBefore.map(\.pid)
                    )
                    companionIdeStopped = true
                }
            }

            // Close running shared-credential companion Desktop before writing shared Keychain
            if request.client == .antigravityIDE && desktopIsShared, let deskPath = desktopInfo.path {
                let deskPids = MacOSProcessController.listAllBundleProcesses(appBundlePath: deskPath)
                if !companionDesktopBefore.isEmpty || !deskPids.isEmpty {
                    _ = MacOSProcessController.stopAppBundleCompletely(
                        appBundlePath: deskPath,
                        mainPids: companionDesktopBefore.map(\.pid)
                    )
                    companionDesktopStopped = true
                }
            }
        }
        var hubsToRestart: [AgyHubProcessSnapshot] = []
        for hub in hubsToStop {
            if AgyHubController.stop(hub) {
                hubsToRestart.append(hub)
            }
        }

        // Step 2: Write credentials (aligned with cockpit-tools sync_ide_profile + shared Keychain)
        let writeStart = Date()
        var writtenKeychainValue: String?
        do {
            switch request.client {
            case .cli:
                writtenKeychainValue = try MacOSCredentialService.writeSharedCredentials(token: targetAccount.token, email: targetAccount.email, cliPolicy: .always)
            case .antigravity:
                if clientInfo.authMode == .systemCredential {
                    let ideStateDb = URL(fileURLWithPath: ideDefaultDir).appendingPathComponent("User/globalStorage/state.vscdb").path
                    if ideIsShared && FileManager.default.fileExists(atPath: ideStateDb) {
                        try StateVscdbInjector.inject(
                            account: targetAccount,
                            userDataDir: ideDefaultDir,
                            checkAuthSyncSecret: true,
                            syncCredentialsBeforeCommit: {
                                writtenKeychainValue = try MacOSCredentialService.writeSharedCredentials(token: targetAccount.token, email: targetAccount.email, cliPolicy: .ifInitialized)
                            }
                        )
                    } else {
                        writtenKeychainValue = try MacOSCredentialService.writeSharedCredentials(token: targetAccount.token, email: targetAccount.email, cliPolicy: .ifInitialized)
                    }
                } else {
                    try StateVscdbInjector.inject(account: targetAccount, userDataDir: userDataDir, checkAuthSyncSecret: false)
                }
            case .antigravityIDE:
                if clientInfo.authMode == .systemCredential {
                    try StateVscdbInjector.inject(
                        account: targetAccount,
                        userDataDir: userDataDir,
                        checkAuthSyncSecret: true,
                        syncCredentialsBeforeCommit: {
                            writtenKeychainValue = try MacOSCredentialService.writeSharedCredentials(token: targetAccount.token, email: targetAccount.email, cliPolicy: .ifInitialized)
                        }
                    )
                } else {
                    try StateVscdbInjector.inject(account: targetAccount, userDataDir: userDataDir, checkAuthSyncSecret: false)
                }
            }
        } catch {
            // Best-effort recovery: restart hubs and previously running clients if credential write failed
            try? AgyHubController.restart(hubsToRestart)
            if stoppedForRestart, let appPath = clientInfo.path {
                _ = try? MacOSProcessController.launchApp(
                    appBundlePath: appPath,
                    isIDE: request.client == .antigravityIDE,
                    userDataDir: userDataDir,
                    isDefaultInstance: isDefault,
                    extraArgs: preservedDebugArgs
                )
            }
            if companionIdeStopped, let idePath = ideInfo.path {
                _ = try? MacOSProcessController.launchApp(
                    appBundlePath: idePath,
                    isIDE: true,
                    userDataDir: ideDefaultDir,
                    isDefaultInstance: true,
                    extraArgs: companionIdeDebugArgs
                )
            }
            if companionDesktopStopped, let deskPath = desktopInfo.path {
                _ = try? MacOSProcessController.launchApp(
                    appBundlePath: deskPath,
                    isIDE: false,
                    userDataDir: desktopDefaultDir,
                    isDefaultInstance: true,
                    extraArgs: companionDesktopDebugArgs
                )
            }
            let writeMs = Int64(Date().timeIntervalSince(writeStart) * 1000)
            recordHistory(request: request, account: targetAccount, localWriteOk: false, localWriteMs: writeMs, seamlessAttempted: false, seamlessOk: nil, totalStart: totalStart, errorStage: "credential_write", errorCode: SwitchErrorCode.credentialWriteFailed.rawValue, errorMsg: error.localizedDescription)
            throw error
        }
        let localWriteMs = Int64(Date().timeIntervalSince(writeStart) * 1000)

        // Step 3: Commit local current account & default instance binding
        targetAccount.lastSwitchedAt = nowSec
        let savedAccount = try accountStore.saveAccount(targetAccount)
        try accountStore.setCurrentAccount(id: savedAccount.id)
        if isDefault && request.client != .cli {
            if var snap = try? instanceStore.load(kind: registryKind) {
                snap.defaultInstance.bindAccountId = savedAccount.id
                _ = try? instanceStore.save(snap, kind: registryKind)
            }
            if desktopIsShared && registryKind != .desktop,
               var snap = try? instanceStore.load(kind: .desktop) {
                snap.defaultInstance.bindAccountId = savedAccount.id
                _ = try? instanceStore.save(snap, kind: .desktop)
            }
            if ideIsShared && registryKind != .ide,
               var snap = try? instanceStore.load(kind: .ide) {
                snap.defaultInstance.bindAccountId = savedAccount.id
                _ = try? instanceStore.save(snap, kind: .ide)
            }
        }
        _ = try? configStore.update {
            $0.lastLaunchClient = request.client
            if let cwd = request.cliWorkingDir, !cwd.isEmpty {
                $0.lastCliWorkingDir = cwd
            }
        }

        // Step 3.5: Sync agy-powertools active account config (replace active entry in place) & Desktop onboarding state
        do {
            _ = try AgyPowertoolsSyncService.syncActiveAccount(
                account: savedAccount,
                encodedKeychainValue: writtenKeychainValue
            )
        } catch {
            warnings.append("同步 agy-powertools 生效账号失败: \(error.localizedDescription)")
        }

        // Restart non-IDE agy hubs
        if !hubsToRestart.isEmpty {
            do {
                try AgyHubController.restart(hubsToRestart)
            } catch {
                warnings.append("agy --hub 重启未就绪: \(error.localizedDescription)")
            }
        }

        // Step 4: Seamless hot switch OR launch/restart target & stopped companion clients
        var seamlessOk: Bool?
        var launchedPid: Int32?
        var launchOnlyRetry = false

        if wantsDualNoRestart, let dispatcher = dispatchSeamlessPluginSwitch {
            let ok = await dispatcher(savedAccount, request.triggerType, request.triggerSource)
            seamlessOk = ok
            if !ok {
                warnings.append("扩展无感切号超时或未连接，本地凭据已写入，可重启 IDE 生效。")
            }
        } else if request.launchAfterSwitch || stoppedForRestart {
            do {
                launchedPid = try await launchClientInternal(
                    account: savedAccount,
                    client: request.client,
                    clientInfo: clientInfo,
                    userDataDir: userDataDir,
                    isDefault: isDefault,
                    extraArgs: preservedDebugArgs,
                    proxyEnv: targetProxy.env,
                    proxyElectronArgs: targetProxy.electronArgs,
                    cliWorkingDir: request.cliWorkingDir
                )
            } catch {
                launchOnlyRetry = true
                recordHistory(request: request, account: savedAccount, localWriteOk: true, localWriteMs: localWriteMs, seamlessAttempted: wantsDualNoRestart, seamlessOk: seamlessOk, totalStart: totalStart, errorStage: "launch", errorCode: SwitchErrorCode.launchFailed.rawValue, errorMsg: error.localizedDescription)
                onAccountSwitched?(savedAccount, request.client)
                return SwitchExecutionResult(
                    account: savedAccount,
                    client: request.client,
                    localWriteSucceeded: true,
                    seamlessSwitchUsed: false,
                    launchedPid: nil,
                    launchOnlyRetryAvailable: true,
                    warnings: warnings + ["凭据切换成功但启动客户端失败：\(error.localizedDescription)"]
                )
            }
        }

        // Restore any shared-credential companion client that was stopped before switching
        if companionIdeStopped {
            _ = try? await launchClientInternal(
                account: savedAccount,
                client: .antigravityIDE,
                clientInfo: ideInfo,
                userDataDir: ideDefaultDir,
                isDefault: true,
                extraArgs: companionIdeDebugArgs,
                proxyEnv: targetProxy.env,
                proxyElectronArgs: targetProxy.electronArgs,
                cliWorkingDir: nil
            )
        }
        if companionDesktopStopped {
            _ = try? await launchClientInternal(
                account: savedAccount,
                client: .antigravity,
                clientInfo: desktopInfo,
                userDataDir: desktopDefaultDir,
                isDefault: true,
                extraArgs: companionDesktopDebugArgs,
                proxyEnv: targetProxy.env,
                proxyElectronArgs: targetProxy.electronArgs,
                cliWorkingDir: nil
            )
        }

        recordHistory(
            request: request,
            account: savedAccount,
            localWriteOk: true,
            localWriteMs: localWriteMs,
            seamlessAttempted: wantsDualNoRestart,
            seamlessOk: seamlessOk,
            totalStart: totalStart,
            errorStage: nil,
            errorCode: nil,
            errorMsg: nil
        )
        onAccountSwitched?(savedAccount, request.client)

        return SwitchExecutionResult(
            account: savedAccount,
            client: request.client,
            localWriteSucceeded: true,
            seamlessSwitchUsed: seamlessOk == true,
            launchedPid: launchedPid,
            launchOnlyRetryAvailable: launchOnlyRetry,
            warnings: warnings
        )
    }

    /// `launchOnly` retry mode: launches the current client without re-running credential switch.
    public func launchCurrentClient(
        client: AntigravityLaunchClient,
        userDataDirOverride: String? = nil,
        cliWorkingDir: String? = nil
    ) async throws -> Int32? {
        let config = configStore.load()
        let curId = accountStore.currentAccountId()
        let account = curId.flatMap { try? accountStore.loadAccount(id: $0) }
        let clientInfo: InstalledClientInfo
        switch client {
        case .antigravity: clientInfo = ClientDetector.detectDesktop(configuredPath: config.antigravityLegacyAppPath)
        case .antigravityIDE: clientInfo = ClientDetector.detectIDE(configuredPath: config.antigravityAppPath)
        case .cli: clientInfo = ClientDetector.detectAgyCLI(configuredPath: config.antigravityCliPath)
        }
        let kind: InstanceRegistryKind = (client == .antigravityIDE) ? .ide : .desktop
        let userDataDir = userDataDirOverride ?? MacOSProcessController.defaultUserDataDir(for: kind)
        let emptyProxy: (env: [String: String], electronArgs: [String], hasManagedProxy: Bool) = (env: [:], electronArgs: [], hasManagedProxy: false)
        let proxy = account != nil
            ? (await resolveProxyLaunchParams?(account!.id, client) ?? emptyProxy)
            : emptyProxy
        return try await launchClientInternal(
            account: account,
            client: client,
            clientInfo: clientInfo,
            userDataDir: userDataDir,
            isDefault: userDataDirOverride == nil,
            extraArgs: [],
            proxyEnv: proxy.env,
            proxyElectronArgs: proxy.electronArgs,
            cliWorkingDir: cliWorkingDir
        )
    }

    private func launchClientInternal(
        account: Account?,
        client: AntigravityLaunchClient,
        clientInfo: InstalledClientInfo,
        userDataDir: String,
        isDefault: Bool,
        extraArgs: [String],
        proxyEnv: [String: String],
        proxyElectronArgs: [String],
        cliWorkingDir: String?
    ) async throws -> Int32? {
        guard clientInfo.installed, let path = clientInfo.path else {
            throw SwitchErrorCode.clientNotInstalled
        }
        if client == .cli {
            let cwd = cliWorkingDir?.isEmpty == false ? cliWorkingDir! : (configStore.load().lastCliWorkingDir.isEmpty ? NSHomeDirectory() : configStore.load().lastCliWorkingDir)
            try AgyCliLauncher.openInTerminal(
                agyPath: path,
                workingDir: cwd,
                proxyEnv: proxyEnv,
                terminalApp: configStore.load().defaultTerminalApp
            )
            return nil
        }

        let cdpArgs: [String]
        if client == .antigravity, let allocator = allocateDesktopCdpArgs {
            cdpArgs = await allocator(userDataDir, account?.email)
        } else {
            cdpArgs = []
        }

        return try MacOSProcessController.launchApp(
            appBundlePath: path,
            isIDE: client == .antigravityIDE,
            userDataDir: userDataDir,
            isDefaultInstance: isDefault,
            extraArgs: extraArgs,
            proxyEnv: proxyEnv,
            proxyElectronArgs: proxyElectronArgs,
            cdpArgs: cdpArgs
        )
    }

    private func recordHistory(
        request: SwitchRequest,
        account: Account,
        localWriteOk: Bool,
        localWriteMs: Int64,
        seamlessAttempted: Bool,
        seamlessOk: Bool?,
        totalStart: Date,
        errorStage: String?,
        errorCode: String?,
        errorMsg: String?
    ) {
        let entry = SwitchHistoryEntry(
            targetAccountId: account.id,
            targetEmail: account.email,
            client: request.client,
            triggerType: request.triggerType,
            triggerSource: request.triggerSource,
            localWriteSucceeded: localWriteOk,
            localWriteDurationMs: localWriteMs,
            seamlessSwitchAttempted: seamlessAttempted,
            seamlessSwitchSucceeded: seamlessOk,
            totalDurationMs: Int64(Date().timeIntervalSince(totalStart) * 1000),
            errorStage: errorStage,
            errorCode: errorCode,
            errorMessage: errorMsg,
            autoSwitchReason: request.autoSwitchMeta?.reason,
            autoSwitchThreshold: request.autoSwitchMeta?.threshold,
            autoSwitchHitGroup: request.autoSwitchMeta?.hitGroup,
            autoSwitchCredits: request.autoSwitchMeta?.credits,
            autoSwitchCandidateCount: request.autoSwitchMeta?.candidateCount
        )
        try? historyStore.appendSwitchHistory(entry)
    }

    private func withTimeout<T: Sendable>(seconds: TimeInterval, operation: @escaping @Sendable () async throws -> T) async throws -> T {
        try await withThrowingTaskGroup(of: T.self) { group in
            group.addTask { try await operation() }
            group.addTask {
                try await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
                throw NSError(domain: "AccountSwitchCoordinator", code: -1001, userInfo: [NSLocalizedDescriptionKey: "账号准备超时 (\(Int(seconds))s)"])
            }
            let first = try await group.next()!
            group.cancelAll()
            return first
        }
    }
}
