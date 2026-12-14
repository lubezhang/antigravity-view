import Foundation

/// Encrypted 2FA/MFA Vault persisted in `mfa_vault.sqlite` (lists 1=Saved, 2=History) with checkpoint backup/restore.
public final class MfaVaultStore: @unchecked Sendable {
    public static let savedListId: Int64 = 1
    public static let historyListId: Int64 = 2
    public static let savedKind = "mfa-vault-saved"
    public static let historyKind = "mfa-vault-history"

    private let paths: DataPaths
    private let cipher: LocalVaultCipher
    private let db: SQLiteDatabase

    public init(paths: DataPaths, crypto: SecureAccountCrypto) throws {
        self.paths = paths
        self.cipher = LocalVaultCipher(crypto: crypto)
        try paths.ensureDirectoriesExist()
        try FileManager.default.createDirectory(at: paths.mfaCheckpointsDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        self.db = try SQLiteDatabase(
            url: paths.mfaVaultSQLite,
            readOnly: false,
            busyTimeoutMs: 150,
            enableWAL: false,
            foreignKeys: false,
            permissions: 0o600
        )
        try db.execute("""
            CREATE TABLE IF NOT EXISTS vault_progress (
                list INTEGER PRIMARY KEY,
                revision INTEGER NOT NULL DEFAULT 0,
                migration_offset INTEGER NOT NULL DEFAULT 0,
                migration_complete INTEGER NOT NULL DEFAULT 0,
                migration_source TEXT
            );
            INSERT OR IGNORE INTO vault_progress(list) VALUES (1), (2);
            CREATE TABLE IF NOT EXISTS vault_records (
                list INTEGER NOT NULL,
                identity BLOB NOT NULL,
                time INTEGER NOT NULL,
                removed INTEGER NOT NULL DEFAULT 0,
                ciphertext TEXT NOT NULL,
                PRIMARY KEY (list, identity)
            );
            CREATE INDEX IF NOT EXISTS vault_records_order ON vault_records(list, removed, time DESC);
            PRAGMA user_version = 1;
        """)
    }

    public func listEntries(isHistory: Bool = false) throws -> [MfaVaultEntry] {
        let listId = isHistory ? Self.historyListId : Self.savedListId
        let kind = isHistory ? Self.historyKind : Self.savedKind
        let rows = try db.query(
            "SELECT ciphertext FROM vault_records WHERE list = ? AND removed = 0 ORDER BY time DESC",
            bindings: [.int(listId)]
        ) { $0.string(0) }

        return rows.compactMap { ct -> MfaVaultEntry? in
            guard let ct else { return nil }
            return try? cipher.open(MfaVaultEntry.self, ciphertextJSON: ct, kind: kind)
        }
    }

    public func upsert(_ entry: MfaVaultEntry, isHistory: Bool = false) throws {
        let listId = isHistory ? Self.historyListId : Self.savedListId
        let kind = isHistory ? Self.historyKind : Self.savedKind
        let identity = cipher.identityBlob(kind: kind, secretIdentity: entry.secretIdentity)
        let ciphertext = try cipher.seal(entry, kind: kind)
        let now = Int64(Date().timeIntervalSince1970)
        try db.transaction(immediate: true) { tx in
            try tx.run(
                """
                INSERT OR REPLACE INTO vault_records (list, identity, time, removed, ciphertext)
                VALUES (?, ?, ?, 0, ?)
                """,
                bindings: [.int(listId), .blob(identity), .int(now), .text(ciphertext)]
            )
            try tx.run("UPDATE vault_progress SET revision = revision + 1 WHERE list = ?", bindings: [.int(listId)])
        }
    }

    public func remove(_ entry: MfaVaultEntry, isHistory: Bool = false) throws {
        let listId = isHistory ? Self.historyListId : Self.savedListId
        let kind = isHistory ? Self.historyKind : Self.savedKind
        let identity = cipher.identityBlob(kind: kind, secretIdentity: entry.secretIdentity)
        try db.transaction(immediate: true) { tx in
            try tx.run(
                "UPDATE vault_records SET removed = 1 WHERE list = ? AND identity = ?",
                bindings: [.int(listId), .blob(identity)]
            )
            try tx.run("UPDATE vault_progress SET revision = revision + 1 WHERE list = ?", bindings: [.int(listId)])
        }
    }

    public func createCheckpoint(note: String? = nil) throws -> MfaCheckpointMeta {
        let entries = try listEntries(isHistory: false)
        let payload = try JSONEncoder.prettySorted.encode(entries)
        let sealed = try cipher.seal(entries, kind: "mfa-vault-checkpoint")
        let sealedData = Data(sealed.utf8)
        let id = UUID().uuidString.lowercased()
        let meta = MfaCheckpointMeta(
            id: id,
            createdAt: Int64(Date().timeIntervalSince1970),
            entryCount: entries.count,
            sha256: AtomicFileIO.sha256Hex(payload),
            note: note
        )
        struct CheckpointFile: Codable {
            let meta: MfaCheckpointMeta
            let sealedEntries: String
        }
        let fileObj = CheckpointFile(meta: meta, sealedEntries: String(decoding: sealedData, as: UTF8.self))
        let outData = try JSONEncoder.prettySorted.encode(fileObj)
        let dest = paths.mfaCheckpointsDir.appendingPathComponent("\(id).json")
        try AtomicFileIO.writeAtomic(outData, to: dest, permissions: 0o600)
        return meta
    }

    public func listCheckpoints() -> [MfaCheckpointMeta] {
        struct CheckpointFile: Codable { let meta: MfaCheckpointMeta }
        guard let files = try? FileManager.default.contentsOfDirectory(at: paths.mfaCheckpointsDir, includingPropertiesForKeys: nil) else {
            return []
        }
        return files.compactMap { url -> MfaCheckpointMeta? in
            guard url.pathExtension == "json", let data = try? Data(contentsOf: url) else { return nil }
            return (try? JSONDecoder().decode(CheckpointFile.self, from: data))?.meta
        }.sorted { $0.createdAt > $1.createdAt }
    }

    public func restoreCheckpoint(id: String) throws -> Int {
        struct CheckpointFile: Codable {
            let meta: MfaCheckpointMeta
            let sealedEntries: String
        }
        let url = paths.mfaCheckpointsDir.appendingPathComponent("\(id).json")
        let data = try Data(contentsOf: url)
        let fileObj = try JSONDecoder().decode(CheckpointFile.self, from: data)
        let entries = try cipher.open([MfaVaultEntry].self, ciphertextJSON: fileObj.sealedEntries, kind: "mfa-vault-checkpoint")
        let verifiedSha = AtomicFileIO.sha256Hex(try JSONEncoder.prettySorted.encode(entries))
        guard verifiedSha == fileObj.meta.sha256 else {
            throw SecureCryptoError.invalidEnvelope("MFA checkpoint integrity SHA-256 mismatch")
        }
        for entry in entries {
            try upsert(entry, isHistory: false)
        }
        return entries.count
    }
}
