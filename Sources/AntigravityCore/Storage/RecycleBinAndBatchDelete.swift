import Foundation

public struct RecycleBinItemMeta: Codable, Identifiable, Sendable, Equatable {
    public var recycleId: String
    public var id: String { recycleId }
    public var accountId: String
    public var email: String
    public var name: String?
    public var subscriptionTier: String?
    public var deletedAt: Int64
    public var originalStorageGeneration: String?
}

public struct RecycleBinSnapshot: Codable, Sendable {
    public var meta: RecycleBinItemMeta
    public var account: Account
}

public enum BatchDeleteJobStatus: String, Codable, Sendable {
    case running, paused, completed, cancelled
}

public struct BatchDeleteJob: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var status: BatchDeleteJobStatus
    public var accountIds: [String]
    public var completedIds: [String]
    public var failed: [String: String]
    public var createdAt: Int64
    public var updatedAt: Int64

    public init(id: String = UUID().uuidString.lowercased(), accountIds: [String]) {
        self.id = id
        self.status = .running
        self.accountIds = accountIds
        self.completedIds = []
        self.failed = [:]
        let now = Int64(Date().timeIntervalSince1970)
        self.createdAt = now
        self.updatedAt = now
    }

    public var pendingIds: [String] {
        let done = Set(completedIds).union(failed.keys)
        return accountIds.filter { !done.contains($0) }
    }
}

public final class RecycleBinStore: @unchecked Sendable {
    private let paths: DataPaths
    private let crypto: SecureAccountCrypto
    private let accountStore: AccountStore

    public init(paths: DataPaths, crypto: SecureAccountCrypto, accountStore: AccountStore) {
        self.paths = paths
        self.crypto = crypto
        self.accountStore = accountStore
    }

    /// Safe soft delete: encrypt snapshot -> remove active files & index (with rollback on index failure) -> invoke cleanup hook.
    @discardableResult
    public func moveToRecycleBin(
        accountId: String,
        onCleanupBindings: ((String) -> Void)? = nil
    ) throws -> RecycleBinItemMeta {
        let account = try accountStore.loadAccount(id: accountId)
        let recycleId = UUID().uuidString.lowercased()
        let meta = RecycleBinItemMeta(
            recycleId: recycleId,
            accountId: account.id,
            email: account.email,
            name: account.name,
            subscriptionTier: account.quota?.subscriptionTier,
            deletedAt: Int64(Date().timeIntervalSince1970),
            originalStorageGeneration: account.storageGeneration
        )
        let snapshot = RecycleBinSnapshot(meta: meta, account: account)
        let snapURL = paths.recycleBinDir.appendingPathComponent("\(recycleId).json")
        let sealed = try crypto.sealJSON(snapshot, kind: "antigravity-recycle-bin")
        try AtomicFileIO.writeAtomic(sealed, to: snapURL, permissions: 0o600, keepBackup: false)

        do {
            try accountStore.removeActiveAccountFilesAndIndex(id: accountId)
            onCleanupBindings?(accountId)
            return meta
        } catch {
            try? FileManager.default.removeItem(at: snapURL)
            throw error
        }
    }

    public func listItems() -> [RecycleBinSnapshot] {
        let fm = FileManager.default
        guard let files = try? fm.contentsOfDirectory(at: paths.recycleBinDir, includingPropertiesForKeys: nil) else {
            return []
        }
        var items: [RecycleBinSnapshot] = []
        for file in files where file.pathExtension == "json" {
            guard let raw = try? Data(contentsOf: file),
                  let (plain, _) = try? crypto.openPayload(rawData: raw, expectedKind: "antigravity-recycle-bin"),
                  let snap = try? JSONDecoder().decode(RecycleBinSnapshot.self, from: plain) else {
                continue
            }
            items.append(snap)
        }
        return items.sorted { $0.meta.deletedAt > $1.meta.deletedAt }
    }

    /// Restore from recycle bin: rejects active email conflict and refreshes `storageGeneration`.
    public func restore(recycleId: String) throws -> Account {
        let snapURL = paths.recycleBinDir.appendingPathComponent("\(recycleId).json")
        let raw = try Data(contentsOf: snapURL)
        let (plain, _) = try crypto.openPayload(rawData: raw, expectedKind: "antigravity-recycle-bin")
        let snap = try JSONDecoder().decode(RecycleBinSnapshot.self, from: plain)

        let active = (try? accountStore.listAccounts(bypassCache: true)) ?? []
        if active.contains(where: { $0.email.lowercased() == snap.account.email.lowercased() }) {
            throw AccountStoreError.duplicateEmailConflict(snap.account.email)
        }

        var restored = snap.account
        restored.storageGeneration = UUID().uuidString.lowercased()
        let saved = try accountStore.saveAccount(restored)
        try? FileManager.default.removeItem(at: snapURL)
        return saved
    }

    public func permanentlyDelete(recycleIds: [String]) {
        for id in recycleIds {
            let url = paths.recycleBinDir.appendingPathComponent("\(id).json")
            try? FileManager.default.removeItem(at: url)
        }
    }

    /// Export recycle bin accounts to JSON (guarding against writing inside `paths.rootDir`).
    public func exportToFile(destination: URL, includeSensitiveNotes: Bool, emptyAfterExport: Bool) throws -> Int {
        let stdDest = destination.standardizedFileURL.path
        let stdRoot = paths.rootDir.standardizedFileURL.path
        if stdDest == stdRoot || stdDest.hasPrefix(stdRoot + "/") {
            throw NSError(domain: "RecycleBinStore", code: 1, userInfo: [NSLocalizedDescriptionKey: "Export destination cannot be inside data directory"])
        }
        let items = listItems()
        let exported = items.map { $0.account.sanitizedForExport(includeSensitiveNotes: includeSensitiveNotes) }
        let data = try JSONEncoder.prettySorted.encode(exported)
        try AtomicFileIO.writeAtomic(data, to: destination, permissions: 0o600, keepBackup: false)
        if emptyAfterExport {
            permanentlyDelete(recycleIds: items.map { $0.meta.recycleId })
        }
        return exported.count
    }
}

public actor BatchDeleteJobRunner {
    private let paths: DataPaths
    private let recycleBin: RecycleBinStore
    private var pausedJobIds: Set<String> = []
    private var runningTasks: [String: Task<Void, Never>] = [:]
    private let onCleanupBindings: (@Sendable (String) -> Void)?

    public init(paths: DataPaths, recycleBin: RecycleBinStore, onCleanupBindings: (@Sendable (String) -> Void)? = nil) {
        self.paths = paths
        self.recycleBin = recycleBin
        self.onCleanupBindings = onCleanupBindings
        // Recover any previously running jobs as paused after app crash/restart
        let fm = FileManager.default
        if let files = try? fm.contentsOfDirectory(at: paths.batchDeleteJobsDir, includingPropertiesForKeys: nil) {
            for f in files where f.pathExtension == "json" {
                if let data = try? Data(contentsOf: f),
                   var job = try? JSONDecoder().decode(BatchDeleteJob.self, from: data),
                   job.status == .running {
                    job.status = .paused
                    job.updatedAt = Int64(Date().timeIntervalSince1970)
                    if let updated = try? JSONEncoder.prettySorted.encode(job) {
                        try? AtomicFileIO.writeAtomic(updated, to: f, permissions: 0o600)
                    }
                }
            }
        }
    }

    public func listJobs() -> [BatchDeleteJob] {
        let fm = FileManager.default
        guard let files = try? fm.contentsOfDirectory(at: paths.batchDeleteJobsDir, includingPropertiesForKeys: nil) else { return [] }
        return files.compactMap { url -> BatchDeleteJob? in
            guard url.pathExtension == "json", let data = try? Data(contentsOf: url) else { return nil }
            return try? JSONDecoder().decode(BatchDeleteJob.self, from: data)
        }.sorted { $0.createdAt > $1.createdAt }
    }

    public func startJob(accountIds: [String]) throws -> BatchDeleteJob {
        let job = BatchDeleteJob(accountIds: accountIds)
        try persist(job)
        launchExecution(jobId: job.id)
        return job
    }

    public func pause(jobId: String) throws {
        pausedJobIds.insert(jobId)
        if var job = load(jobId: jobId), job.status == .running {
            job.status = .paused
            job.updatedAt = Int64(Date().timeIntervalSince1970)
            try persist(job)
        }
    }

    public func resume(jobId: String) throws {
        pausedJobIds.remove(jobId)
        if var job = load(jobId: jobId), job.status == .paused {
            job.status = .running
            job.updatedAt = Int64(Date().timeIntervalSince1970)
            try persist(job)
            launchExecution(jobId: jobId)
        }
    }

    public func retryFailed(jobId: String) throws {
        guard var job = load(jobId: jobId) else { return }
        job.failed.removeAll()
        job.status = .running
        job.updatedAt = Int64(Date().timeIntervalSince1970)
        pausedJobIds.remove(jobId)
        try persist(job)
        launchExecution(jobId: jobId)
    }

    public func clearJob(jobId: String) {
        pausedJobIds.insert(jobId)
        runningTasks[jobId]?.cancel()
        runningTasks[jobId] = nil
        try? FileManager.default.removeItem(at: jobFile(jobId))
    }

    private func launchExecution(jobId: String) {
        runningTasks[jobId]?.cancel()
        runningTasks[jobId] = Task {
            await self.runLoop(jobId: jobId)
        }
    }

    private func runLoop(jobId: String) async {
        while let current = load(jobId: jobId) {
            if pausedJobIds.contains(jobId) || Task.isCancelled { break }
            guard let nextId = current.pendingIds.first else {
                var done = current
                done.status = .completed
                done.updatedAt = Int64(Date().timeIntervalSince1970)
                try? persist(done)
                break
            }
            var updated = current
            do {
                _ = try recycleBin.moveToRecycleBin(accountId: nextId, onCleanupBindings: onCleanupBindings)
                updated.completedIds.append(nextId)
            } catch {
                updated.failed[nextId] = error.localizedDescription
            }
            updated.updatedAt = Int64(Date().timeIntervalSince1970)
            try? persist(updated)
            await Task.yield()
        }
        runningTasks[jobId] = nil
    }

    private func jobFile(_ id: String) -> URL {
        paths.batchDeleteJobsDir.appendingPathComponent("\(id).json")
    }

    private func load(jobId: String) -> BatchDeleteJob? {
        guard let data = try? Data(contentsOf: jobFile(jobId)) else { return nil }
        return try? JSONDecoder().decode(BatchDeleteJob.self, from: data)
    }

    private func persist(_ job: BatchDeleteJob) throws {
        let data = try JSONEncoder.prettySorted.encode(job)
        try AtomicFileIO.writeAtomic(data, to: jobFile(job.id), permissions: 0o600)
    }
}
