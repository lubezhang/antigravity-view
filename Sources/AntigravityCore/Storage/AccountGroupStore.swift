import Foundation

public struct AccountGroup: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var name: String
    public var sortOrder: Int
    public var accountIds: [String]
    public var createdAt: Int64

    public init(
        id: String = UUID().uuidString.lowercased(),
        name: String,
        sortOrder: Int = 0,
        accountIds: [String] = [],
        createdAt: Int64 = Int64(Date().timeIntervalSince1970)
    ) {
        self.id = id
        self.name = name
        self.sortOrder = sortOrder
        self.accountIds = accountIds
        self.createdAt = createdAt
    }
}

public enum AccountGroupStoreError: Error, LocalizedError, Sendable {
    case revisionConflict(expected: Int64, actual: Int64)

    public var errorDescription: String? {
        switch self {
        case .revisionConflict(let e, let a):
            return "Account groups revision conflict: expected \(e), actual \(a)"
        }
    }
}

/// Manages `account_groups.sqlite` with optimistic locking (`revision`) and foreign-key cascade.
public final class AccountGroupStore: @unchecked Sendable {
    public static let antigravityScope = "account_groups.json"
    private let db: SQLiteDatabase

    public init(paths: DataPaths) throws {
        try paths.ensureDirectoriesExist()
        self.db = try SQLiteDatabase(
            url: paths.accountGroupsSQLite,
            readOnly: false,
            busyTimeoutMs: 120,
            enableWAL: false,
            foreignKeys: true,
            permissions: 0o600
        )
        try db.execute("""
            CREATE TABLE IF NOT EXISTS collections (
                scope TEXT PRIMARY KEY,
                state TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS account_groups (
                scope TEXT NOT NULL,
                source INTEGER NOT NULL,
                position INTEGER NOT NULL,
                group_id TEXT,
                name_key TEXT,
                sort_order INTEGER,
                metadata TEXT NOT NULL,
                has_members INTEGER NOT NULL,
                PRIMARY KEY(scope, source, position)
            );
            CREATE INDEX IF NOT EXISTS group_by_id ON account_groups(scope, source, group_id);
            CREATE INDEX IF NOT EXISTS group_by_name ON account_groups(scope, source, name_key);
            CREATE TABLE IF NOT EXISTS group_members (
                scope TEXT NOT NULL,
                source INTEGER NOT NULL,
                position INTEGER NOT NULL,
                member_position INTEGER NOT NULL,
                account_key TEXT,
                payload TEXT NOT NULL,
                PRIMARY KEY(scope, source, position, member_position),
                FOREIGN KEY(scope, source, position)
                    REFERENCES account_groups(scope, source, position) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS group_by_account ON group_members(scope, source, account_key);
            PRAGMA user_version = 1;
        """)
    }

    public func load(scope: String = antigravityScope) throws -> (revision: Int64, groups: [AccountGroup]) {
        let stateRows = try db.query("SELECT state FROM collections WHERE scope = ?", bindings: [.text(scope)]) { $0.string(0) }
        var revision: Int64 = 0
        if let json = stateRows.first ?? nil,
           let dict = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
           let rev = dict["revision"] as? Int64 {
            revision = rev
        } else if let json = stateRows.first ?? nil,
                  let dict = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
                  let rev = dict["revision"] as? Int {
            revision = Int64(rev)
        }

        let groupRows = try db.query(
            "SELECT position, group_id, metadata, sort_order FROM account_groups WHERE scope = ? AND source = 0 ORDER BY sort_order ASC, position ASC",
            bindings: [.text(scope)]
        ) { row in
            (pos: row.int(0), id: row.string(1) ?? "", meta: row.string(2) ?? "{}", sortOrder: row.int(3))
        }

        var groups: [AccountGroup] = []
        for g in groupRows {
            let memberIds = try db.query(
                "SELECT account_key FROM group_members WHERE scope = ? AND source = 0 AND position = ? ORDER BY member_position ASC",
                bindings: [.text(scope), .int(Int64(g.pos))]
            ) { $0.string(0) ?? "" }.filter { !$0.isEmpty }

            var name = g.id
            var createdAt = Int64(Date().timeIntervalSince1970)
            if let dict = try? JSONSerialization.jsonObject(with: Data(g.meta.utf8)) as? [String: Any] {
                if let n = dict["name"] as? String { name = n }
                if let c = dict["created_at"] as? Int64 { createdAt = c }
                else if let c = dict["created_at"] as? Int { createdAt = Int64(c) }
            }
            groups.append(AccountGroup(id: g.id, name: name, sortOrder: g.sortOrder, accountIds: memberIds, createdAt: createdAt))
        }
        return (revision, groups)
    }

    @discardableResult
    public func save(groups: [AccountGroup], expectedRevision: Int64? = nil, scope: String = antigravityScope) throws -> Int64 {
        try db.transaction(immediate: true) { tx in
            let currentRows = try tx.query("SELECT state FROM collections WHERE scope = ?", bindings: [.text(scope)]) { $0.string(0) }
            var currentRev: Int64 = 0
            if let json = currentRows.first ?? nil,
               let dict = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
               let rev = dict["revision"] as? Int {
                currentRev = Int64(rev)
            }
            if let expectedRevision, expectedRevision != currentRev {
                throw AccountGroupStoreError.revisionConflict(expected: expectedRevision, actual: currentRev)
            }

            let nextRev = currentRev + 1
            try tx.run("DELETE FROM account_groups WHERE scope = ? AND source = 0", bindings: [.text(scope)])

            for (pos, group) in groups.enumerated() {
                let metaDict: [String: Any] = ["name": group.name, "created_at": group.createdAt]
                let metaData = try JSONSerialization.data(withJSONObject: metaDict)
                let metaJSON = String(decoding: metaData, as: UTF8.self)
                try tx.run(
                    """
                    INSERT INTO account_groups (scope, source, position, group_id, name_key, sort_order, metadata, has_members)
                    VALUES (?, 0, ?, ?, ?, ?, ?, ?)
                    """,
                    bindings: [
                        .text(scope),
                        .int(Int64(pos)),
                        .text(group.id),
                        .text(group.name.lowercased()),
                        .int(Int64(group.sortOrder)),
                        .text(metaJSON),
                        .int(group.accountIds.isEmpty ? 0 : 1)
                    ]
                )
                for (mPos, accountId) in group.accountIds.enumerated() {
                    try tx.run(
                        """
                        INSERT INTO group_members (scope, source, position, member_position, account_key, payload)
                        VALUES (?, 0, ?, ?, ?, ?)
                        """,
                        bindings: [
                            .text(scope),
                            .int(Int64(pos)),
                            .int(Int64(mPos)),
                            .text(accountId),
                            .text(accountId)
                        ]
                    )
                }
            }

            let stateData = try JSONSerialization.data(withJSONObject: ["revision": nextRev])
            try tx.run(
                "INSERT OR REPLACE INTO collections (scope, state) VALUES (?, ?)",
                bindings: [.text(scope), .text(String(decoding: stateData, as: UTF8.self))]
            )
            return nextRev
        }
    }

    public func removeAccountFromAllGroups(accountId: String, scope: String = antigravityScope) {
        guard let (rev, groups) = try? load(scope: scope) else { return }
        var changed = false
        let updated = groups.map { g -> AccountGroup in
            var copy = g
            let before = copy.accountIds.count
            copy.accountIds.removeAll { $0 == accountId }
            if copy.accountIds.count != before { changed = true }
            return copy
        }
        if changed {
            _ = try? save(groups: updated, expectedRevision: rev, scope: scope)
        }
    }
}
