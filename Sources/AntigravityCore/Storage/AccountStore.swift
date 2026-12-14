import Foundation

public enum AccountStoreError: Error, LocalizedError, Sendable {
    case allAccountFilesUnreadable(Int)
    case accountNotFound(String)
    case duplicateEmailConflict(String)
    case storageGenerationMismatch(String)

    public var errorDescription: String? {
        switch self {
        case .allAccountFilesUnreadable(let count):
            return "Index lists \(count) account(s) but none could be decrypted or loaded. Refusing to overwrite state."
        case .accountNotFound(let id):
            return "Account not found: \(id)"
        case .duplicateEmailConflict(let email):
            return "Active account with email \(email) already exists."
        case .storageGenerationMismatch(let id):
            return "Account \(id) was replaced (storage_generation mismatch); discarding stale write."
        }
    }
}

/// Manages `antigravity_accounts.sqlite` (schema v4, 0o600), encrypted per-account JSON files (`accounts/<id>.json`),
/// 800ms versioned list cache, 30-day AES-256-GCM rotation, self-healing `.bak` recovery, and `upsert_account` dedup.
public final class AccountStore: @unchecked Sendable {
    public let paths: DataPaths
    public let crypto: SecureAccountCrypto
    private let legacyTokenCrypto: SecureAccountCrypto?
    private let db: SQLiteDatabase

    private let cacheLock = NSLock()
    private var cachedAccounts: [Account]?
    private var cacheTimestamp: Date = .distantPast
    private var cacheVersion: UInt64 = 0
    private let cacheTTLSeconds: TimeInterval = 0.8

    public init(paths: DataPaths, crypto: SecureAccountCrypto? = nil) throws {
        self.paths = paths
        try paths.ensureDirectoriesExist()
        self.crypto = try crypto ?? SecureAccountCrypto.loadOrCreate(paths: paths)
        self.legacyTokenCrypto = try? SecureAccountCrypto.loadReadOnly(keyURL: paths.legacyTokenKeyFile)
        self.db = try SQLiteDatabase(
            url: paths.accountsSQLite,
            readOnly: false,
            busyTimeoutMs: 100,
            enableWAL: false,
            foreignKeys: false,
            permissions: 0o600
        )
        try initializeSchema()
    }

    private func initializeSchema() throws {
        try AtomicFileIO.withFileLock(paths.accountIndexLock) {
            try db.execute("""
                CREATE TABLE IF NOT EXISTS summaries (
                    source INTEGER NOT NULL,
                    position INTEGER NOT NULL,
                    account_id TEXT NOT NULL,
                    email TEXT NOT NULL,
                    name TEXT,
                    created_at INTEGER NOT NULL,
                    last_used INTEGER NOT NULL,
                    plan_type TEXT,
                    subscription_active_until TEXT,
                    provider_login TEXT,
                    provider_user_id TEXT,
                    payload TEXT,
                    PRIMARY KEY(source, position)
                );
                CREATE TABLE IF NOT EXISTS account_index_state (
                    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                    state TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS summary_by_id ON summaries(source, account_id);
                CREATE INDEX IF NOT EXISTS summary_by_email ON summaries(source, email);
                CREATE INDEX IF NOT EXISTS summary_by_provider_login ON summaries(source, provider_login);
                CREATE INDEX IF NOT EXISTS summary_by_provider_user ON summaries(source, provider_user_id);
                CREATE INDEX IF NOT EXISTS summary_missing_identity ON summaries(source, position)
                    WHERE payload IS NOT NULL
                      AND json_extract(payload, '$.query_identity.version') IS NOT 1;
                PRAGMA user_version = 4;
            """)
        }
    }

    public func invalidateCache() {
        cacheLock.lock()
        cachedAccounts = nil
        cacheVersion &+= 1
        cacheLock.unlock()
    }

    public func loadIndex() throws -> AccountIndex {
        try AtomicFileIO.withFileLock(paths.accountIndexLock) {
            try loadIndexUnlocked()
        }
    }

    private func loadIndexUnlocked() throws -> AccountIndex {
        let rows = try db.query(
            "SELECT account_id, email, name, created_at, last_used FROM summaries WHERE source = 0 ORDER BY position ASC"
        ) { row in
            AccountSummary(
                id: row.string(0) ?? "",
                email: row.string(1) ?? "",
                name: row.string(2),
                createdAt: row.int64(3),
                lastUsed: row.int64(4)
            )
        }
        let stateRows = try db.query("SELECT state FROM account_index_state WHERE singleton = 1") { $0.string(0) }
        var currentId: String?
        if let jsonStr = stateRows.first ?? nil,
           let obj = try? JSONSerialization.jsonObject(with: Data(jsonStr.utf8)) as? [String: Any] {
            currentId = obj["current_account_id"] as? String
        }
        return AccountIndex(version: "2.0", accounts: rows, currentAccountId: currentId)
    }

    private func saveIndexUnlocked(_ index: AccountIndex) throws {
        try db.transaction(immediate: true) { tx in
            try tx.run("DELETE FROM summaries WHERE source = 0")
            for (pos, summary) in index.accounts.enumerated() {
                try tx.run(
                    """
                    INSERT INTO summaries
                    (source, position, account_id, email, name, created_at, last_used, plan_type, subscription_active_until, provider_login, provider_user_id, payload)
                    VALUES (0, ?, ?, ?, ?, ?, ?, NULL, NULL, NULL, NULL, NULL)
                    """,
                    bindings: [
                        .int(Int64(pos)),
                        .text(summary.id),
                        .text(summary.email),
                        summary.name.map(SQLiteValue.text) ?? .null,
                        .int(summary.createdAt),
                        .int(summary.lastUsed)
                    ]
                )
            }
            var stateDict: [String: Any] = ["version": index.version]
            if let cur = index.currentAccountId {
                stateDict["current_account_id"] = cur
            }
            let stateData = try JSONSerialization.data(withJSONObject: stateDict, options: [.sortedKeys])
            let stateJSON = String(decoding: stateData, as: UTF8.self)
            try tx.run(
                "INSERT OR REPLACE INTO account_index_state (singleton, state) VALUES (1, ?)",
                bindings: [.text(stateJSON)]
            )
        }
        invalidateCache()
    }

    /// List all accounts using the 800ms versioned cache; rebuilds index from disk if index is empty but files exist.
    public func listAccounts(bypassCache: Bool = false) throws -> [Account] {
        if !bypassCache {
            cacheLock.lock()
            if let cached = cachedAccounts, Date().timeIntervalSince(cacheTimestamp) < cacheTTLSeconds {
                cacheLock.unlock()
                return cached
            }
            cacheLock.unlock()
        }

        let index = try loadIndex()
        var summaries = index.accounts
        if summaries.isEmpty {
            let rebuilt = try rebuildIndexFromFilesIfNeeded()
            summaries = rebuilt.accounts
        }

        var loaded: [Account] = []
        var rotationQueue: [(Account, String)] = []

        for summary in summaries {
            if let (account, rawSha, needsRotate) = try? loadAccountWithMeta(id: summary.id) {
                loaded.append(account)
                if needsRotate {
                    rotationQueue.append((account, rawSha))
                }
            }
        }

        if !summaries.isEmpty && loaded.isEmpty {
            throw AccountStoreError.allAccountFilesUnreadable(summaries.count)
        }

        if !rotationQueue.isEmpty {
            let cryptoCopy = self.crypto
            let pathsCopy = self.paths
            Task.detached(priority: .utility) {
                for (acc, expectedSha) in rotationQueue {
                    _ = try? AtomicFileIO.withFileLock(pathsCopy.accountLockFile(id: acc.id)) {
                        let sealed = try cryptoCopy.sealJSON(acc, kind: "antigravity")
                        try AtomicFileIO.writeCAS(sealed, to: pathsCopy.accountFile(id: acc.id), expectedSHA256: expectedSha, permissions: 0o600, keepBackup: true)
                    }
                }
            }
        }

        cacheLock.lock()
        cachedAccounts = loaded
        cacheTimestamp = Date()
        cacheLock.unlock()
        return loaded
    }

    public func loadAccount(id: String) throws -> Account {
        let (acc, _, _) = try loadAccountWithMeta(id: id)
        return acc
    }

    private func loadAccountWithMeta(id: String) throws -> (Account, String, Bool) {
        let fileURL = paths.accountFile(id: id)
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            throw AccountStoreError.accountNotFound(id)
        }
        let rawData = try Data(contentsOf: fileURL)
        let rawSha = AtomicFileIO.sha256Hex(rawData)
        do {
            let (plain, needsRotate) = try crypto.openPayload(
                rawData: rawData,
                expectedKind: "antigravity",
                legacyTokenCrypto: legacyTokenCrypto
            )
            let acc = try JSONDecoder().decode(Account.self, from: plain)
            return (acc, rawSha, needsRotate)
        } catch {
            // Self-heal from .bak with ID verification + CAS replacement
            let bakURL = paths.accountBackupFile(id: id)
            if let bakData = try? Data(contentsOf: bakURL),
               let (bakPlain, _) = try? crypto.openPayload(rawData: bakData, expectedKind: "antigravity", legacyTokenCrypto: legacyTokenCrypto),
               let recovered = try? JSONDecoder().decode(Account.self, from: bakPlain),
               recovered.id == id {
                _ = try? AtomicFileIO.withFileLock(paths.accountLockFile(id: id)) {
                    let reEncrypted = try crypto.sealJSON(recovered, kind: "antigravity")
                    try AtomicFileIO.writeCAS(reEncrypted, to: fileURL, expectedSHA256: rawSha, permissions: 0o600, keepBackup: false)
                }
                return (recovered, rawSha, false)
            }
            throw error
        }
    }

    /// Persist a single account (enforcing monotonic `lastSwitchedAt` and optional `storageGeneration` guard).
    public func saveAccount(_ account: Account, expectedGeneration: String? = nil) throws -> Account {
        var toWrite = account
        let fileURL = paths.accountFile(id: account.id)
        try AtomicFileIO.withFileLock(paths.accountLockFile(id: account.id)) {
            if FileManager.default.fileExists(atPath: fileURL.path),
               let existing = try? loadAccount(id: account.id) {
                if let expectedGeneration,
                   let currentGen = existing.storageGeneration,
                   currentGen != expectedGeneration {
                    throw AccountStoreError.storageGenerationMismatch(account.id)
                }
                // Monotonic lastSwitchedAt
                if let oldSwitched = existing.lastSwitchedAt {
                    toWrite.lastSwitchedAt = max(oldSwitched, toWrite.lastSwitchedAt ?? oldSwitched)
                }
            }
            let sealed = try crypto.sealJSON(toWrite, kind: "antigravity")
            try AtomicFileIO.writeAtomic(sealed, to: fileURL, permissions: 0o600, keepBackup: true)
        }

        try AtomicFileIO.withFileLock(paths.accountIndexLock) {
            var idx = try loadIndexUnlocked()
            let summary = AccountSummary(from: toWrite)
            if let existingPos = idx.accounts.firstIndex(where: { $0.id == toWrite.id }) {
                idx.accounts[existingPos] = summary
            } else {
                idx.accounts.append(summary)
            }
            try saveIndexUnlocked(idx)
        }
        return toWrite
    }

    /// Unified dedup & upsert following the 6-level priority chain from PRD §3.2.
    public func upsertAccount(_ incoming: Account, clearErrorsOnAuthUpdate: Bool = true) throws -> Account {
        let existingList = (try? listAccounts(bypassCache: true)) ?? []
        let normEmail = incoming.email.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let deterministic = Account.deterministicId(forEmail: normEmail)

        func matchTarget() -> Account? {
            // 1. pending_oauth == true && same email
            if let hit = existingList.first(where: { $0.pendingOAuth && $0.email.lowercased() == normEmail }) {
                return hit
            }
            // 2. deterministic id
            if let hit = existingList.first(where: { $0.id == deterministic || $0.id == incoming.id }) {
                return hit
            }
            // 3. strict identity (session_id / refresh_token / email + project_id)
            if let sid = incoming.token.sessionId, !sid.isEmpty,
               let hit = existingList.first(where: { $0.token.sessionId == sid }) {
                return hit
            }
            if !incoming.token.refreshToken.isEmpty,
               let hit = existingList.first(where: { $0.token.refreshToken == incoming.token.refreshToken }) {
                return hit
            }
            if let pid = incoming.token.projectId,
               let hit = existingList.first(where: { $0.email.lowercased() == normEmail && $0.token.projectId == pid }) {
                return hit
            }
            // 4 & 5. same email (unique or conflict resolution: pending_oauth -> same project_id -> disabled ASC, last_used DESC)
            let sameEmail = existingList.filter { $0.email.lowercased() == normEmail }
            if sameEmail.count == 1 { return sameEmail[0] }
            if sameEmail.count > 1 {
                return sameEmail.sorted { lhs, rhs in
                    if lhs.pendingOAuth != rhs.pendingOAuth { return lhs.pendingOAuth }
                    let lProj = lhs.token.projectId == incoming.token.projectId
                    let rProj = rhs.token.projectId == incoming.token.projectId
                    if lProj != rProj { return lProj }
                    if lhs.disabled != rhs.disabled { return !lhs.disabled }
                    return lhs.lastUsed > rhs.lastUsed
                }.first
            }
            return nil
        }

        var merged = incoming
        if let existing = matchTarget() {
            merged.id = existing.id
            merged.createdAt = existing.createdAt
            merged.storageGeneration = existing.storageGeneration ?? UUID().uuidString.lowercased()
            merged.lastSwitchedAt = max(existing.lastSwitchedAt ?? 0, incoming.lastSwitchedAt ?? 0) == 0
                ? nil
                : max(existing.lastSwitchedAt ?? 0, incoming.lastSwitchedAt ?? 0)

            // Inherit missing metadata & token attributes
            if merged.name == nil || merged.name?.isEmpty == true { merged.name = existing.name }
            if merged.tags.isEmpty { merged.tags = existing.tags }
            if merged.notes == nil { merged.notes = existing.notes }
            if merged.twoFactorSecret == nil { merged.twoFactorSecret = existing.twoFactorSecret }
            if merged.accountPassword == nil { merged.accountPassword = existing.accountPassword }
            if merged.phoneNumber == nil { merged.phoneNumber = existing.phoneNumber }
            if merged.mailUrl == nil { merged.mailUrl = existing.mailUrl }
            if merged.auxEmail == nil { merged.auxEmail = existing.auxEmail }
            if merged.egressProxyUrl == nil { merged.egressProxyUrl = existing.egressProxyUrl }
            if merged.quota == nil { merged.quota = existing.quota }

            if merged.token.projectId == nil { merged.token.projectId = existing.token.projectId }
            if !merged.token.isGcpTos && merged.token.projectId != nil {
                merged.token.isGcpTos = existing.token.isGcpTos
            }
            if merged.token.idToken == nil { merged.token.idToken = existing.token.idToken }
            if merged.token.sessionId == nil { merged.token.sessionId = existing.token.sessionId }
            if merged.token.refreshToken.isEmpty { merged.token.refreshToken = existing.token.refreshToken }

            // Promote pending_oauth when real refresh_token arrives
            if !merged.token.refreshToken.isEmpty {
                merged.pendingOAuth = false
            }
            if clearErrorsOnAuthUpdate && !merged.pendingOAuth {
                merged.disabled = false
                merged.disabledReason = nil
                merged.disabledAt = nil
                merged.quotaError = nil
            }
        } else {
            merged.id = incoming.id.isEmpty ? deterministic : incoming.id
            merged.storageGeneration = UUID().uuidString.lowercased()
        }

        return try saveAccount(merged)
    }

    public func setCurrentAccount(id: String?) throws {
        var resolvedEmail: String?
        if let id, let acc = try? loadAccount(id: id) {
            resolvedEmail = acc.email
        }
        try AtomicFileIO.withFileLock(paths.accountIndexLock) {
            var idx = try loadIndexUnlocked()
            idx.currentAccountId = id
            try saveIndexUnlocked(idx)
        }
        let ptr = CurrentAccountPointer(accountId: id, email: resolvedEmail)
        let data = try JSONEncoder.prettySorted.encode(ptr)
        try AtomicFileIO.writeAtomic(data, to: paths.currentAccountFile, permissions: 0o600, keepBackup: false)
    }

    public func currentAccountId() -> String? {
        (try? loadIndex().currentAccountId) ?? nil
    }

    public func reorderAccounts(orderedIds: [String]) throws {
        try AtomicFileIO.withFileLock(paths.accountIndexLock) {
            var idx = try loadIndexUnlocked()
            let byId = Dictionary(uniqueKeysWithValues: idx.accounts.map { ($0.id, $0) })
            var newOrder: [AccountSummary] = []
            var seen = Set<String>()
            for id in orderedIds where seen.insert(id).inserted {
                if let summary = byId[id] {
                    newOrder.append(summary)
                }
            }
            for summary in idx.accounts where !seen.contains(summary.id) {
                newOrder.append(summary)
            }
            idx.accounts = newOrder
            try saveIndexUnlocked(idx)
        }
    }

    /// Removes account from active files & SQLite index (caller should snapshot to recycle bin first).
    public func removeActiveAccountFilesAndIndex(id: String) throws {
        let fileURL = paths.accountFile(id: id)
        let bakURL = paths.accountBackupFile(id: id)
        let originalFileData = try? Data(contentsOf: fileURL)
        let originalBakData = try? Data(contentsOf: bakURL)

        let fm = FileManager.default
        if fm.fileExists(atPath: fileURL.path) { try fm.removeItem(at: fileURL) }
        if fm.fileExists(atPath: bakURL.path) { try? fm.removeItem(at: bakURL) }

        do {
            try AtomicFileIO.withFileLock(paths.accountIndexLock) {
                var idx = try loadIndexUnlocked()
                idx.accounts.removeAll { $0.id == id }
                if idx.currentAccountId == id {
                    idx.currentAccountId = nil
                }
                try saveIndexUnlocked(idx)
            }
        } catch {
            // Rollback active files if index commit fails
            if let originalFileData {
                try? AtomicFileIO.writeAtomic(originalFileData, to: fileURL, permissions: 0o600)
            }
            if let originalBakData {
                try? AtomicFileIO.writeAtomic(originalBakData, to: bakURL, permissions: 0o600)
            }
            throw error
        }
    }

    public func rebuildIndexFromFilesIfNeeded() throws -> AccountIndex {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(at: paths.accountsDir, includingPropertiesForKeys: nil) else {
            return AccountIndex()
        }
        let jsonFiles = entries.filter { $0.pathExtension == "json" }
        guard !jsonFiles.isEmpty else { return AccountIndex() }

        var summaries: [AccountSummary] = []
        for file in jsonFiles.sorted(by: { $0.lastPathComponent < $1.lastPathComponent }) {
            let id = file.deletingPathExtension().lastPathComponent
            if let acc = try? loadAccount(id: id) {
                summaries.append(AccountSummary(from: acc))
            }
        }
        let rebuilt = AccountIndex(version: "2.0", accounts: summaries, currentAccountId: nil)
        try AtomicFileIO.withFileLock(paths.accountIndexLock) {
            try saveIndexUnlocked(rebuilt)
        }
        return rebuilt
    }
}
