import Foundation

public struct InstanceRegistrySnapshot: Codable, Sendable, Equatable {
    public var revision: Int64
    public var defaultInstance: DefaultInstanceConfig
    public var profiles: [InstanceProfile]

    public init(revision: Int64 = 0, defaultInstance: DefaultInstanceConfig = DefaultInstanceConfig(), profiles: [InstanceProfile] = []) {
        self.revision = revision
        self.defaultInstance = defaultInstance
        self.profiles = profiles
    }
}

/// Manages `instance_registry.sqlite` for both Antigravity Desktop and Antigravity IDE multi-instance profiles.
public final class InstanceRegistryStore: @unchecked Sendable {
    private let paths: DataPaths
    private let db: SQLiteDatabase

    public init(paths: DataPaths) throws {
        self.paths = paths
        try paths.ensureDirectoriesExist()
        self.db = try SQLiteDatabase(
            url: paths.instanceRegistrySQLite,
            readOnly: false,
            busyTimeoutMs: 80,
            enableWAL: false,
            foreignKeys: false,
            permissions: 0o600
        )
        try AtomicFileIO.withFileLock(paths.instanceRegistryLock) {
            try db.execute("""
                CREATE TABLE IF NOT EXISTS instance_registry (
                    registry TEXT PRIMARY KEY,
                    active INTEGER NOT NULL,
                    state TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS instance_profiles (
                    registry TEXT NOT NULL,
                    position INTEGER NOT NULL,
                    instance_id TEXT NOT NULL,
                    user_data_dir TEXT NOT NULL,
                    account_id TEXT,
                    profile TEXT NOT NULL,
                    PRIMARY KEY(registry, position)
                );
                CREATE INDEX IF NOT EXISTS instance_profiles_id ON instance_profiles(registry, instance_id);
                CREATE INDEX IF NOT EXISTS instance_profiles_account ON instance_profiles(registry, account_id);
                PRAGMA user_version = 1;
            """)
        }
    }

    public func load(kind: InstanceRegistryKind) throws -> InstanceRegistrySnapshot {
        try AtomicFileIO.withFileLock(paths.instanceRegistryLock) {
            try loadUnlocked(kind: kind)
        }
    }

    private func loadUnlocked(kind: InstanceRegistryKind) throws -> InstanceRegistrySnapshot {
        let regName = kind.rawValue
        let stateRows = try db.query("SELECT state FROM instance_registry WHERE registry = ?", bindings: [.text(regName)]) { $0.string(0) }
        var revision: Int64 = 0
        var defaultInst = DefaultInstanceConfig()
        if let jsonStr = stateRows.first ?? nil,
           let data = jsonStr.data(using: .utf8) {
            struct RegState: Codable {
                var revision: Int64?
                var defaultInstance: DefaultInstanceConfig?
            }
            if let decoded = try? JSONDecoder().decode(RegState.self, from: data) {
                revision = decoded.revision ?? 0
                defaultInst = decoded.defaultInstance ?? DefaultInstanceConfig()
            }
        }

        let profileRows = try db.query(
            "SELECT profile FROM instance_profiles WHERE registry = ? ORDER BY position ASC",
            bindings: [.text(regName)]
        ) { $0.string(0) }

        let profiles = profileRows.compactMap { json -> InstanceProfile? in
            guard let json, let data = json.data(using: .utf8) else { return nil }
            return try? JSONDecoder().decode(InstanceProfile.self, from: data)
        }
        return InstanceRegistrySnapshot(revision: revision, defaultInstance: defaultInst, profiles: profiles)
    }

    @discardableResult
    public func save(_ snapshot: InstanceRegistrySnapshot, kind: InstanceRegistryKind) throws -> InstanceRegistrySnapshot {
        try AtomicFileIO.withFileLock(paths.instanceRegistryLock) {
            var updated = snapshot
            updated.revision += 1
            let regName = kind.rawValue

            struct RegState: Codable {
                var revision: Int64
                var defaultInstance: DefaultInstanceConfig
            }
            let stateData = try JSONEncoder.compactSorted.encode(RegState(revision: updated.revision, defaultInstance: updated.defaultInstance))
            let stateJSON = String(decoding: stateData, as: UTF8.self)

            try db.transaction(immediate: true) { tx in
                try tx.run(
                    "INSERT OR REPLACE INTO instance_registry (registry, active, state) VALUES (?, 1, ?)",
                    bindings: [.text(regName), .text(stateJSON)]
                )
                try tx.run("DELETE FROM instance_profiles WHERE registry = ?", bindings: [.text(regName)])
                for (pos, profile) in updated.profiles.enumerated() {
                    let pData = try JSONEncoder.compactSorted.encode(profile)
                    let pJSON = String(decoding: pData, as: UTF8.self)
                    try tx.run(
                        """
                        INSERT INTO instance_profiles (registry, position, instance_id, user_data_dir, account_id, profile)
                        VALUES (?, ?, ?, ?, ?, ?)
                        """,
                        bindings: [
                            .text(regName),
                            .int(Int64(pos)),
                            .text(profile.id),
                            .text(profile.userDataDir),
                            profile.bindAccountId.map(SQLiteValue.text) ?? .null,
                            .text(pJSON)
                        ]
                    )
                }
            }
            return updated
        }
    }

    public func allRegisteredDirectories() -> Set<String> {
        var dirs = Set<String>()
        for kind in InstanceRegistryKind.allCases {
            if let snap = try? load(kind: kind) {
                for p in snap.profiles {
                    dirs.insert(URL(fileURLWithPath: p.userDataDir).standardizedFileURL.path)
                }
            }
        }
        return dirs
    }
}
