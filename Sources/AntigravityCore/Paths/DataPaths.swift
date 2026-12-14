import Foundation

public struct DataRootPreference: Codable, Sendable {
    public var dataDir: String
    public var updatedAt: Int64

    public init(dataDir: String, updatedAt: Int64 = Int64(Date().timeIntervalSince1970)) {
        self.dataDir = dataDir
        self.updatedAt = updatedAt
    }

    enum CodingKeys: String, CodingKey {
        case dataDir = "data_dir"
        case updatedAt = "updated_at"
    }
}

public struct DataPaths: Sendable, Hashable {
    public let rootDir: URL
    public let backupDir: URL

    public init(rootDir: URL, backupDir: URL? = nil) {
        self.rootDir = rootDir.standardizedFileURL
        self.backupDir = (backupDir ?? rootDir.appendingPathComponent("backups", isDirectory: true)).standardizedFileURL
    }

    /// Resolve active data root:
    /// 1. `ANTIGRAVITY_VIEW_TEST_DATA_DIR` / `ANTIGRAVITY_VIEW_DATA_DIR`
    /// 2. `~/.antigravity_view-data-root.json`
    /// 3. `~/.antigravity_view`
    public static func resolve(environment: [String: String] = ProcessInfo.processInfo.environment) -> DataPaths {
        let home = FileManager.default.homeDirectoryForCurrentUser
        for key in ["ANTIGRAVITY_VIEW_TEST_DATA_DIR", "ANTIGRAVITY_VIEW_DATA_DIR"] {
            if let raw = environment[key]?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
                let expanded = NSString(string: raw).expandingTildeInPath
                return DataPaths(rootDir: URL(fileURLWithPath: expanded, isDirectory: true))
            }
        }

        let prefURL = home.appendingPathComponent(".antigravity_view-data-root.json")
        if let data = try? Data(contentsOf: prefURL),
           let pref = try? JSONDecoder().decode(DataRootPreference.self, from: data),
           !pref.dataDir.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let expanded = NSString(string: pref.dataDir).expandingTildeInPath
            return DataPaths(rootDir: URL(fileURLWithPath: expanded, isDirectory: true))
        }

        return DataPaths(rootDir: home.appendingPathComponent(".antigravity_view", isDirectory: true))
    }

    /// Read-only locator for an existing Cockpit Tools data directory (`~/.cockpit_tools` or legacy `~/.antigravity_cockpit`).
    public static func resolveCockpitToolsReadOnly(environment: [String: String] = ProcessInfo.processInfo.environment) -> URL? {
        let fm = FileManager.default
        let home = fm.homeDirectoryForCurrentUser
        if let raw = environment["COCKPIT_TOOLS_DATA_DIR"]?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
            let url = URL(fileURLWithPath: NSString(string: raw).expandingTildeInPath, isDirectory: true)
            if fm.fileExists(atPath: url.path) { return url }
        }
        let prefURL = home.appendingPathComponent(".cockpit_tools-data-root.json")
        if let data = try? Data(contentsOf: prefURL),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let dir = (obj["data_dir"] as? String ?? obj["dataDir"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !dir.isEmpty {
            let url = URL(fileURLWithPath: NSString(string: dir).expandingTildeInPath, isDirectory: true)
            if fm.fileExists(atPath: url.path) { return url }
        }
        for candidate in [".cockpit_tools", ".antigravity_cockpit"] {
            let url = home.appendingPathComponent(candidate, isDirectory: true)
            if fm.fileExists(atPath: url.path) { return url }
        }
        return nil
    }

    public static func resolveLegacyAntigravityToolsDir() -> URL? {
        let url = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".antigravity_tools", isDirectory: true)
        return FileManager.default.fileExists(atPath: url.path) ? url : nil
    }

    public static func saveCustomDataRoot(_ newRoot: URL) throws {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let prefURL = home.appendingPathComponent(".antigravity_view-data-root.json")
        let pref = DataRootPreference(dataDir: newRoot.standardizedFileURL.path)
        let data = try JSONEncoder.prettySorted.encode(pref)
        try AtomicFileIO.writeAtomic(data, to: prefURL, permissions: 0o600)
    }

    public func ensureDirectoriesExist() throws {
        let fm = FileManager.default
        for dir in [
            rootDir,
            accountsDir,
            recycleBinDir,
            batchDeleteJobsDir,
            cliQuotaInstallationsDir,
            oauthPendingDir,
            instancesDir,
            desktopInstancesDir,
            ideInstancesDir,
            logsDir,
            backupDir,
            tokenUsageCacheDir
        ] {
            if !fm.fileExists(atPath: dir.path) {
                try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            }
        }
    }

    // Core files
    public var masterKeyFile: URL { rootDir.appendingPathComponent("secure-account-storage.key") }
    public var masterKeyLockFile: URL { rootDir.appendingPathComponent("secure-account-storage.key.lock") }
    public var legacyTokenKeyFile: URL { rootDir.appendingPathComponent("account-token.key") }

    public var accountsDir: URL { rootDir.appendingPathComponent("accounts", isDirectory: true) }
    public var accountsSQLite: URL { rootDir.appendingPathComponent("antigravity_accounts.sqlite") }
    public var accountIndexLock: URL { rootDir.appendingPathComponent("antigravity_account_index.lock") }
    public var currentAccountFile: URL { rootDir.appendingPathComponent("current_account.json") }
    public var switchHistoryFile: URL { rootDir.appendingPathComponent("antigravity_switch_history.json") }

    public var recycleBinDir: URL { rootDir.appendingPathComponent("antigravity_account_recycle_bin", isDirectory: true) }
    public var batchDeleteJobsDir: URL { rootDir.appendingPathComponent("antigravity_batch_delete_jobs", isDirectory: true) }

    public var accountGroupsSQLite: URL { rootDir.appendingPathComponent("account_groups.sqlite") }
    public var groupSettingsFile: URL { rootDir.appendingPathComponent("group_settings.json") }

    public var instanceRegistrySQLite: URL { rootDir.appendingPathComponent("instance_registry.sqlite") }
    public var instanceRegistryLock: URL { rootDir.appendingPathComponent("instance_registry.lock") }
    public var instancesDir: URL { rootDir.appendingPathComponent("instances", isDirectory: true) }
    public var desktopInstancesDir: URL { instancesDir.appendingPathComponent("antigravity-legacy", isDirectory: true) }
    public var ideInstancesDir: URL { instancesDir.appendingPathComponent("antigravity", isDirectory: true) }

    public var mfaVaultSQLite: URL { rootDir.appendingPathComponent("mfa_vault.sqlite") }
    public var mfaCheckpointsDir: URL { rootDir.appendingPathComponent("mfa_checkpoints", isDirectory: true) }

    public var quotaHistorySQLite: URL { rootDir.appendingPathComponent("platform-quota-history-v1.sqlite") }

    public var wakeupRulesFile: URL { rootDir.appendingPathComponent("wakeup_tasks.rules.json") }
    public var wakeupStateSQLite: URL { rootDir.appendingPathComponent("antigravity_wakeup_state.sqlite") }
    public var wakeupHistoryFile: URL { rootDir.appendingPathComponent("antigravity_wakeup_history.json") }
    public var wakeupVerificationFile: URL { rootDir.appendingPathComponent("wakeup_verification_state.json") }

    public var proxyRoutesFile: URL { rootDir.appendingPathComponent("antigravity-proxy-routes.json") }
    public var proxyRoutesLock: URL { rootDir.appendingPathComponent("antigravity-proxy-routes.lock") }
    public var proxyCatalogFile: URL { rootDir.appendingPathComponent("proxy-catalog.json") }
    public var proxyPortsFile: URL { rootDir.appendingPathComponent("codex-proxy-desktop-ports.json") }
    public var unifiedProxyFile: URL { rootDir.appendingPathComponent("codex-unified-proxy.json") }
    public var mihomoBinaryFile: URL { rootDir.appendingPathComponent("bin/mihomo") }

    public var cliQuotaInstallationsDir: URL { rootDir.appendingPathComponent("antigravity_cli_quota_installations", isDirectory: true) }
    public var oauthPendingDir: URL { rootDir.appendingPathComponent("oauth_pending", isDirectory: true) }
    public var tokenUsageCacheDir: URL { rootDir.appendingPathComponent("antigravity_token_usage", isDirectory: true) }
    public var logsDir: URL { rootDir.appendingPathComponent("logs", isDirectory: true) }

    public var configFile: URL { rootDir.appendingPathComponent("config.json") }
    public var serverStatusFile: URL { rootDir.appendingPathComponent("server.json") }
    public var speedTestHistoryFile: URL { rootDir.appendingPathComponent("gemini_speedtest_history.json") }
    public var t3CodeBindingsFile: URL { rootDir.appendingPathComponent("t3code_cockpit_bindings.json") }
    public var orcaBindingsFile: URL { rootDir.appendingPathComponent("orca_cockpit_bindings.json") }

    public func accountFile(id: String) -> URL {
        accountsDir.appendingPathComponent("\(id).json")
    }

    public func accountBackupFile(id: String) -> URL {
        accountsDir.appendingPathComponent("\(id).json.bak")
    }

    public func accountLockFile(id: String) -> URL {
        accountsDir.appendingPathComponent("\(id).json.lock")
    }

    /// macOS user-private temp dir via `confstr(_CS_DARWIN_USER_TEMP_DIR)` with fallback to `FileManager.default.temporaryDirectory`.
    public static func darwinUserTempDirectory() -> URL {
        let len = confstr(_CS_DARWIN_USER_TEMP_DIR, nil, 0)
        if len > 0 {
            var buf = [CChar](repeating: 0, count: len)
            if confstr(_CS_DARWIN_USER_TEMP_DIR, &buf, len) == len {
                let bytes = buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }
                let path = String(decoding: bytes, as: UTF8.self)
                if !path.isEmpty {
                    return URL(fileURLWithPath: path, isDirectory: true)
                }
            }
        }
        return FileManager.default.temporaryDirectory
    }
}

public extension JSONEncoder {
    static var prettySorted: JSONEncoder {
        let enc = JSONEncoder()
        enc.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return enc
    }

    static var compactSorted: JSONEncoder {
        let enc = JSONEncoder()
        enc.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return enc
    }
}
