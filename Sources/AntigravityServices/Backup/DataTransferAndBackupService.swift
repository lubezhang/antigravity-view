import AntigravityCore
import Foundation

public struct SemanticAccountRef: Codable, Sendable, Equatable {
    public var platform: String
    public var email: String

    public init(platform: String = "antigravity", email: String) {
        self.platform = platform
        self.email = email
    }
}

public struct FullDataTransferBundle: Codable, Sendable {
    public var version: Int
    public var exportedAt: Int64
    public var accounts: [Account]?
    public var config: AppConfig?
    public var modelGroups: ModelGroupSettings?
    public var accountGroups: [AccountGroup]?
    public var groupMemberEmails: [String: [SemanticAccountRef]]?
    public var wakeupRules: WakeupRulesDocument?
    public var mfaEntries: [MfaVaultEntry]?

    public init(
        version: Int = 1,
        exportedAt: Int64 = Int64(Date().timeIntervalSince1970),
        accounts: [Account]? = nil,
        config: AppConfig? = nil,
        modelGroups: ModelGroupSettings? = nil,
        accountGroups: [AccountGroup]? = nil,
        groupMemberEmails: [String: [SemanticAccountRef]]? = nil,
        wakeupRules: WakeupRulesDocument? = nil,
        mfaEntries: [MfaVaultEntry]? = nil
    ) {
        self.version = version
        self.exportedAt = exportedAt
        self.accounts = accounts
        self.config = config
        self.modelGroups = modelGroups
        self.accountGroups = accountGroups
        self.groupMemberEmails = groupMemberEmails
        self.wakeupRules = wakeupRules
        self.mfaEntries = mfaEntries
    }
}

public enum BackupMigrationStage: String, Sendable {
    case scanning, copying, verifying, switching, cleaning, completed, cancelled
}

public struct BackupMigrationProgress: Sendable {
    public let stage: BackupMigrationStage
    public let processedFiles: Int
    public let totalFiles: Int
    public let totalBytes: Int64
}

public struct WebDavRemoteBackupItem: Identifiable, Sendable, Equatable {
    public var id: String { filename }
    public let filename: String
    public let sizeBytes: Int64?
    public let modifiedAt: String?
}

/// Full data transfer (with cross-device `{platform, email}` rebinding), 24h dual `.json` + `.zip` backups,
/// 7-stage backup directory migration, and allowlisted WebDAV cloud sync.
public actor BackupAndWebDavService {
    private let paths: DataPaths
    private let configStore: ConfigStore
    private let accountStore: AccountStore
    private let accountGroupStore: AccountGroupStore
    private let groupSettingsStore: GroupSettingsStore
    private let mfaStore: MfaVaultStore
    private let wakeupStore: WakeupAndHistoryStore
    private var schedulerTask: Task<Void, Never>?
    private var migrationCancelled = false

    public init(
        paths: DataPaths,
        configStore: ConfigStore,
        accountStore: AccountStore,
        accountGroupStore: AccountGroupStore,
        groupSettingsStore: GroupSettingsStore,
        mfaStore: MfaVaultStore,
        wakeupStore: WakeupAndHistoryStore
    ) {
        self.paths = paths
        self.configStore = configStore
        self.accountStore = accountStore
        self.accountGroupStore = accountGroupStore
        self.groupSettingsStore = groupSettingsStore
        self.mfaStore = mfaStore
        self.wakeupStore = wakeupStore
    }

    // MARK: - Full Data Transfer Bundle
    public func buildTransferBundle(includeAccounts: Bool, includeConfig: Bool, includeSensitiveNotes: Bool) throws -> FullDataTransferBundle {
        let allAccounts = (try? accountStore.listAccounts(bypassCache: true)) ?? []
        let emailById = Dictionary(uniqueKeysWithValues: allAccounts.map { ($0.id, $0.email) })

        var bundle = FullDataTransferBundle()
        if includeAccounts {
            bundle.accounts = allAccounts.map { $0.sanitizedForExport(includeSensitiveNotes: includeSensitiveNotes) }
        }
        if includeConfig {
            bundle.config = configStore.load().sanitizedForTransfer()
            bundle.modelGroups = groupSettingsStore.load()
            let (_, groups) = (try? accountGroupStore.load()) ?? (0, [])
            bundle.accountGroups = groups
            var refs: [String: [SemanticAccountRef]] = [:]
            for g in groups {
                refs[g.id] = g.accountIds.compactMap { emailById[$0].map { SemanticAccountRef(email: $0) } }
            }
            bundle.groupMemberEmails = refs
            bundle.wakeupRules = wakeupStore.loadRules()
            if includeSensitiveNotes {
                bundle.mfaEntries = try? mfaStore.listEntries(isHistory: false)
            }
        }
        return bundle
    }

    public func restoreTransferBundle(_ bundle: FullDataTransferBundle) throws -> Int {
        var restoredAccounts = 0
        if let accounts = bundle.accounts {
            for acc in accounts {
                _ = try accountStore.upsertAccount(acc, clearErrorsOnAuthUpdate: false)
                restoredAccounts += 1
            }
        }
        let currentAccounts = (try? accountStore.listAccounts(bypassCache: true)) ?? []
        let idByEmail = Dictionary(uniqueKeysWithValues: currentAccounts.map { ($0.email.lowercased(), $0.id) })

        if let cfg = bundle.config {
            let existing = configStore.load()
            var merged = cfg
            merged.webdav.password = existing.webdav.password
            merged.scheduledBackup.customBackupDir = existing.scheduledBackup.customBackupDir
            try configStore.save(merged)
        }
        if let mg = bundle.modelGroups {
            try groupSettingsStore.save(mg)
        }
        if let groups = bundle.accountGroups {
            let rebound = groups.map { grp -> AccountGroup in
                var copy = grp
                if let refs = bundle.groupMemberEmails?[grp.id], !refs.isEmpty {
                    copy.accountIds = refs.compactMap { idByEmail[$0.email.lowercased()] }
                }
                return copy
            }
            let (rev, _) = (try? accountGroupStore.load()) ?? (0, [])
            _ = try accountGroupStore.save(groups: rebound, expectedRevision: rev)
        }
        if let rules = bundle.wakeupRules {
            _ = try wakeupStore.saveRules(rules)
        }
        if let mfa = bundle.mfaEntries {
            for entry in mfa {
                try? mfaStore.upsert(entry, isHistory: false)
            }
        }
        return restoredAccounts
    }

    // MARK: - Scheduled Dual-Format (.json + .zip) Local Backup
    public func activeBackupDirectory() -> URL {
        if let custom = configStore.load().scheduledBackup.customBackupDir?.trimmingCharacters(in: .whitespacesAndNewlines),
           !custom.isEmpty {
            return URL(fileURLWithPath: NSString(string: custom).expandingTildeInPath, isDirectory: true)
        }
        return paths.backupDir
    }

    public func startScheduler() {
        schedulerTask?.cancel()
        schedulerTask = Task {
            // Initial check 5 minutes after launch, then hourly patrol
            try? await Task.sleep(nanoseconds: 300_000_000_000)
            while !Task.isCancelled {
                await runScheduledBackupIfDue()
                try? await Task.sleep(nanoseconds: 3_600_000_000_000)
            }
        }
    }

    public func stopScheduler() {
        schedulerTask?.cancel()
        schedulerTask = nil
    }

    public func runScheduledBackupIfDue() async {
        let cfg = configStore.load()
        guard cfg.scheduledBackup.enabled else { return }
        let now = Int64(Date().timeIntervalSince1970)
        let intervalSec = Int64(max(1, cfg.scheduledBackup.intervalHours)) * 3600
        if let last = cfg.scheduledBackup.lastBackupAt, now - last < intervalSec {
            return
        }
        if let zipURL = try? createDualFormatBackup(
            includeAccounts: cfg.scheduledBackup.includeAccounts,
            includeConfig: cfg.scheduledBackup.includeConfig
        ) {
            _ = try? configStore.update { $0.scheduledBackup.lastBackupAt = now }
            pruneExpiredLocalBackups(retentionDays: cfg.scheduledBackup.retentionDays)
            if cfg.globalOutboundEnabled && cfg.webdav.enabled {
                try? await uploadWebDavBackup(zipURL: zipURL)
            }
        }
    }

    /// Creates both `<dir>/backup-<ts>.json` and companion `<dir>/backup-<ts>.zip` (containing `backup.json`, `manifest.json`, `accounts/antigravity.json`).
    @discardableResult
    public func createDualFormatBackup(includeAccounts: Bool = true, includeConfig: Bool = true) throws -> URL {
        let dir = activeBackupDirectory()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let ts = Int64(Date().timeIntervalSince1970)
        let stem = "antigravity-backup-\(ts)"

        let bundle = try buildTransferBundle(includeAccounts: includeAccounts, includeConfig: includeConfig, includeSensitiveNotes: true)
        let bundleData = try JSONEncoder.prettySorted.encode(bundle)

        let jsonURL = dir.appendingPathComponent("\(stem).json")
        try AtomicFileIO.writeAtomic(bundleData, to: jsonURL, permissions: 0o600)

        // Stage companion zip layout
        let stagingDir = DataPaths.darwinUserTempDirectory().appendingPathComponent("agv-backup-\(UUID().uuidString)", isDirectory: true)
        let accountsSub = stagingDir.appendingPathComponent("accounts", isDirectory: true)
        try FileManager.default.createDirectory(at: accountsSub, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: stagingDir) }

        try bundleData.write(to: stagingDir.appendingPathComponent("backup.json"))
        let manifest: [String: Any] = [
            "version": 1,
            "created_at": ts,
            "account_count": bundle.accounts?.count ?? 0,
            "sha256": AtomicFileIO.sha256Hex(bundleData)
        ]
        try JSONSerialization.data(withJSONObject: manifest, options: [.prettyPrinted, .sortedKeys])
            .write(to: stagingDir.appendingPathComponent("manifest.json"))
        if let accs = bundle.accounts {
            try JSONEncoder.prettySorted.encode(accs).write(to: accountsSub.appendingPathComponent("antigravity.json"))
        }

        let zipURL = dir.appendingPathComponent("\(stem).zip")
        let ditto = Process()
        ditto.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        ditto.arguments = ["-c", "-k", "--norsrc", stagingDir.path, zipURL.path]
        try ditto.run()
        ditto.waitUntilExit()
        guard ditto.terminationStatus == 0 else {
            throw NSError(domain: "BackupService", code: Int(ditto.terminationStatus), userInfo: [NSLocalizedDescriptionKey: "ZIP 归档失败"])
        }
        return zipURL
    }

    public func restoreFromBackup(fileURL: URL) throws -> Int {
        if fileURL.pathExtension.lowercased() == "json",
           let data = try? Data(contentsOf: fileURL),
           let bundle = try? JSONDecoder().decode(FullDataTransferBundle.self, from: data) {
            return try restoreTransferBundle(bundle)
        }
        // Fallback to companion .zip if .json was corrupted or user picked .zip directly
        let zipURL = fileURL.pathExtension.lowercased() == "zip"
            ? fileURL
            : fileURL.deletingPathExtension().appendingPathExtension("zip")
        let unpackDir = DataPaths.darwinUserTempDirectory().appendingPathComponent("agv-restore-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: unpackDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: unpackDir) }

        let unzip = Process()
        unzip.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        unzip.arguments = ["-x", "-k", zipURL.path, unpackDir.path]
        try unzip.run()
        unzip.waitUntilExit()
        guard unzip.terminationStatus == 0 else {
            throw NSError(domain: "BackupService", code: 2, userInfo: [NSLocalizedDescriptionKey: "解压备份 ZIP 失败"])
        }
        let backupJSON = unpackDir.appendingPathComponent("backup.json")
        let data = try Data(contentsOf: backupJSON)
        let bundle = try JSONDecoder().decode(FullDataTransferBundle.self, from: data)
        return try restoreTransferBundle(bundle)
    }

    public func pruneExpiredLocalBackups(retentionDays: Int) {
        let clamped = max(1, min(365, retentionDays))
        let cutoff = Date().addingTimeInterval(-Double(clamped) * 86400)
        let dir = activeBackupDirectory()
        guard let files = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey]) else { return }
        for f in files where f.lastPathComponent.hasPrefix("antigravity-backup-") {
            if let mdate = try? f.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate, mdate < cutoff {
                try? FileManager.default.removeItem(at: f)
            }
        }
    }

    // MARK: - 7-Stage Backup Directory Migration (no nesting, ignores symlinks, cancellable)
    public func cancelMigration() {
        migrationCancelled = true
    }

    public func migrateBackupDirectory(
        to targetDir: URL,
        onProgress: @Sendable (BackupMigrationProgress) -> Void
    ) throws {
        migrationCancelled = false
        let src = activeBackupDirectory().standardizedFileURL
        let dst = targetDir.standardizedFileURL
        guard src.path != dst.path,
              !dst.path.hasPrefix(src.path + "/"),
              !src.path.hasPrefix(dst.path + "/") else {
            throw NSError(domain: "BackupService", code: 3, userInfo: [NSLocalizedDescriptionKey: "目标备份目录不可与原目录相同或互相嵌套"])
        }

        let fm = FileManager.default
        onProgress(.init(stage: .scanning, processedFiles: 0, totalFiles: 0, totalBytes: 0))
        let entries = (try? fm.contentsOfDirectory(at: src, includingPropertiesForKeys: [.isSymbolicLinkKey, .fileSizeKey])) ?? []
        let regularFiles = entries.filter { url in
            let vals = try? url.resourceValues(forKeys: [.isSymbolicLinkKey, .isRegularFileKey])
            return vals?.isSymbolicLink != true && vals?.isRegularFile == true
        }
        let totalBytes = regularFiles.reduce(Int64(0)) { $0 + Int64((try? $1.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0) }

        try fm.createDirectory(at: dst, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        var copiedPairs: [(URL, URL)] = []

        for (i, file) in regularFiles.enumerated() {
            if migrationCancelled {
                onProgress(.init(stage: .cancelled, processedFiles: i, totalFiles: regularFiles.count, totalBytes: totalBytes))
                return
            }
            let destFile = dst.appendingPathComponent(file.lastPathComponent)
            let data = try Data(contentsOf: file)
            try AtomicFileIO.writeAtomic(data, to: destFile, permissions: 0o600)
            copiedPairs.append((file, destFile))
            onProgress(.init(stage: .copying, processedFiles: i + 1, totalFiles: regularFiles.count, totalBytes: totalBytes))
        }

        onProgress(.init(stage: .verifying, processedFiles: copiedPairs.count, totalFiles: regularFiles.count, totalBytes: totalBytes))
        for (srcFile, dstFile) in copiedPairs {
            let sHash = AtomicFileIO.sha256Hex(try Data(contentsOf: srcFile))
            let dHash = AtomicFileIO.sha256Hex(try Data(contentsOf: dstFile))
            guard sHash == dHash else {
                throw NSError(domain: "BackupService", code: 4, userInfo: [NSLocalizedDescriptionKey: "校验失败: \(srcFile.lastPathComponent)"])
            }
        }

        onProgress(.init(stage: .switching, processedFiles: copiedPairs.count, totalFiles: regularFiles.count, totalBytes: totalBytes))
        _ = try configStore.update { $0.scheduledBackup.customBackupDir = dst.path }

        onProgress(.init(stage: .cleaning, processedFiles: copiedPairs.count, totalFiles: regularFiles.count, totalBytes: totalBytes))
        for (srcFile, _) in copiedPairs {
            try? fm.removeItem(at: srcFile)
        }
        onProgress(.init(stage: .completed, processedFiles: copiedPairs.count, totalFiles: regularFiles.count, totalBytes: totalBytes))
    }

    // MARK: - WebDAV Sync (allowlisted domains + path traversal guard)
    public func validateWebDavURL(_ cfg: WebDavConfig, filename: String? = nil) throws -> URL {
        guard configStore.load().globalOutboundEnabled else {
            throw NSError(domain: "WebDAV", code: 10, userInfo: [NSLocalizedDescriptionKey: "全局外连总开关已关闭"])
        }
        guard let base = URL(string: cfg.serverUrl.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = base.scheme?.lowercased(), scheme == "https" || scheme == "http",
              let host = base.host?.lowercased() else {
            throw NSError(domain: "WebDAV", code: 11, userInfo: [NSLocalizedDescriptionKey: "无效的 WebDAV 服务器地址"])
        }
        if !cfg.allowedDomains.isEmpty {
            let allowed = cfg.allowedDomains.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }.filter { !$0.isEmpty }
            let ok = allowed.contains { host == $0 || host.hasSuffix("." + $0) }
            guard ok else {
                throw NSError(domain: "WebDAV", code: 12, userInfo: [NSLocalizedDescriptionKey: "域名 \(host) 不在 WebDAV 白名单中"])
            }
        }
        let cleanDir = cfg.remoteDir.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanDir.contains("..") && !cleanDir.contains("\\") else {
            throw NSError(domain: "WebDAV", code: 13, userInfo: [NSLocalizedDescriptionKey: "远端目录存在非法路径穿越字符"])
        }
        var target = base.appendingPathComponent(cleanDir.trimmingCharacters(in: CharacterSet(charactersIn: "/")))
        if let filename {
            guard filename.range(of: "^antigravity-backup-[0-9]+\\.zip$", options: .regularExpression) != nil else {
                throw NSError(domain: "WebDAV", code: 14, userInfo: [NSLocalizedDescriptionKey: "非法备份文件名: \(filename)"])
            }
            target = target.appendingPathComponent(filename)
        }
        return target
    }

    public func uploadWebDavBackup(zipURL: URL) async throws {
        let cfg = configStore.load().webdav
        let targetURL = try validateWebDavURL(cfg, filename: zipURL.lastPathComponent)
        let data = try Data(contentsOf: zipURL)
        var req = URLRequest(url: targetURL)
        req.httpMethod = "PUT"
        req.timeoutInterval = 60
        applyBasicAuth(&req, username: cfg.username, password: cfg.password)
        req.httpBody = data
        let (_, resp) = try await URLSession.shared.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw NSError(domain: "WebDAV", code: status, userInfo: [NSLocalizedDescriptionKey: "WebDAV 上传失败 (HTTP \(status))"])
        }
    }

    public func listWebDavBackups() async throws -> [WebDavRemoteBackupItem] {
        let cfg = configStore.load().webdav
        let dirURL = try validateWebDavURL(cfg)
        var req = URLRequest(url: dirURL)
        req.httpMethod = "PROPFIND"
        req.setValue("1", forHTTPHeaderField: "Depth")
        req.timeoutInterval = 30
        applyBasicAuth(&req, username: cfg.username, password: cfg.password)
        let (data, resp) = try await URLSession.shared.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw NSError(domain: "WebDAV", code: status, userInfo: [NSLocalizedDescriptionKey: "WebDAV 列表请求失败 (HTTP \(status))"])
        }
        let xml = String(decoding: data, as: UTF8.self)
        let regex = try NSRegularExpression(pattern: "antigravity-backup-[0-9]+\\.zip")
        let matches = regex.matches(in: xml, range: NSRange(location: 0, length: (xml as NSString).length))
        let names = Array(Set(matches.map { (xml as NSString).substring(with: $0.range) })).sorted(by: >)
        return names.map { WebDavRemoteBackupItem(filename: $0, sizeBytes: nil, modifiedAt: nil) }
    }

    public func downloadAndRestoreWebDav(filename: String) async throws -> Int {
        let cfg = configStore.load().webdav
        let fileURL = try validateWebDavURL(cfg, filename: filename)
        var req = URLRequest(url: fileURL)
        req.httpMethod = "GET"
        req.timeoutInterval = 60
        applyBasicAuth(&req, username: cfg.username, password: cfg.password)
        let (data, resp) = try await URLSession.shared.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw NSError(domain: "WebDAV", code: status, userInfo: [NSLocalizedDescriptionKey: "WebDAV 下载失败 (HTTP \(status))"])
        }
        let tmpZip = DataPaths.darwinUserTempDirectory().appendingPathComponent(filename)
        try AtomicFileIO.writeAtomic(data, to: tmpZip, permissions: 0o600)
        defer { try? FileManager.default.removeItem(at: tmpZip) }
        return try restoreFromBackup(fileURL: tmpZip)
    }

    public func deleteWebDavBackup(filename: String) async throws {
        let cfg = configStore.load().webdav
        let fileURL = try validateWebDavURL(cfg, filename: filename)
        var req = URLRequest(url: fileURL)
        req.httpMethod = "DELETE"
        req.timeoutInterval = 30
        applyBasicAuth(&req, username: cfg.username, password: cfg.password)
        let (_, resp) = try await URLSession.shared.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) || status == 404 else {
            throw NSError(domain: "WebDAV", code: status, userInfo: [NSLocalizedDescriptionKey: "WebDAV 删除失败 (HTTP \(status))"])
        }
    }

    private func applyBasicAuth(_ req: inout URLRequest, username: String, password: String) {
        if !username.isEmpty || !password.isEmpty {
            let token = Data("\(username):\(password)".utf8).base64EncodedString()
            req.setValue("Basic \(token)", forHTTPHeaderField: "Authorization")
        }
    }
}
