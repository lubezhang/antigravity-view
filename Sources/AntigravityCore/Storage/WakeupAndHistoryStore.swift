import Foundation

public struct WakeupTaskRuntimeState: Codable, Sendable, Equatable {
    public var taskId: String
    public var lastRunAt: Int64?
    public var lastClaimAt: Int64?
    public var resetBoundaryJSON: String?
}

/// Manages `wakeup_tasks.rules.json` (optimistic revision), `antigravity_wakeup_state.sqlite` (transactional claim/finish),
/// `antigravity_wakeup_history.json` (max 100), `wakeup_verification_state.json` (max 100 batches), and `antigravity_switch_history.json` (max 200).
public final class WakeupAndHistoryStore: @unchecked Sendable {
    private let paths: DataPaths
    private let db: SQLiteDatabase

    public init(paths: DataPaths) throws {
        self.paths = paths
        try paths.ensureDirectoriesExist()
        self.db = try SQLiteDatabase(
            url: paths.wakeupStateSQLite,
            readOnly: false,
            busyTimeoutMs: 100,
            enableWAL: false,
            foreignKeys: false,
            permissions: 0o600
        )
        try db.execute("""
            CREATE TABLE IF NOT EXISTS task_runtime (
                task_id TEXT PRIMARY KEY,
                last_run_at INTEGER,
                last_claim_at INTEGER,
                reset TEXT
            );
            CREATE TABLE IF NOT EXISTS migration (
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                stamp TEXT NOT NULL,
                cursor TEXT NOT NULL,
                complete INTEGER NOT NULL
            );
            PRAGMA user_version = 1;
        """)
    }

    // MARK: - Wakeup Rules
    public func loadRules() -> WakeupRulesDocument {
        guard let data = try? Data(contentsOf: paths.wakeupRulesFile),
              let doc = try? JSONDecoder().decode(WakeupRulesDocument.self, from: data) else {
            return WakeupRulesDocument()
        }
        return doc
    }

    @discardableResult
    public func saveRules(_ doc: WakeupRulesDocument) throws -> WakeupRulesDocument {
        var next = doc
        next.rulesRevision += 1
        let data = try JSONEncoder.prettySorted.encode(next)
        try AtomicFileIO.writeAtomic(data, to: paths.wakeupRulesFile, permissions: 0o600, keepBackup: true)
        return next
    }

    // MARK: - Transactional Claim / Finish (anti-reentry)
    public func claim(taskId: String, nowSec: Int64 = Int64(Date().timeIntervalSince1970), minGapSeconds: Int64 = 55) throws -> Bool {
        try db.transaction(immediate: true) { tx in
            let rows = try tx.query(
                "SELECT last_run_at, last_claim_at FROM task_runtime WHERE task_id = ?",
                bindings: [.text(taskId)]
            ) { (lastRun: $0.optionalInt64(0), lastClaim: $0.optionalInt64(1)) }

            if let existing = rows.first {
                if let lc = existing.lastClaim, nowSec - lc < minGapSeconds {
                    return false
                }
                if let lr = existing.lastRun, nowSec - lr < minGapSeconds {
                    return false
                }
                try tx.run(
                    "UPDATE task_runtime SET last_claim_at = ? WHERE task_id = ?",
                    bindings: [.int(nowSec), .text(taskId)]
                )
            } else {
                try tx.run(
                    "INSERT INTO task_runtime (task_id, last_run_at, last_claim_at, reset) VALUES (?, NULL, ?, NULL)",
                    bindings: [.text(taskId), .int(nowSec)]
                )
            }
            return true
        }
    }

    public func finish(taskId: String, nowSec: Int64 = Int64(Date().timeIntervalSince1970), resetBoundaryJSON: String? = nil) throws {
        try db.transaction(immediate: true) { tx in
            if let resetBoundaryJSON {
                try tx.run(
                    """
                    INSERT INTO task_runtime (task_id, last_run_at, last_claim_at, reset)
                    VALUES (?, ?, ?, ?)
                    ON CONFLICT(task_id) DO UPDATE SET last_run_at = excluded.last_run_at, reset = excluded.reset
                    """,
                    bindings: [.text(taskId), .int(nowSec), .int(nowSec), .text(resetBoundaryJSON)]
                )
            } else {
                try tx.run(
                    """
                    INSERT INTO task_runtime (task_id, last_run_at, last_claim_at, reset)
                    VALUES (?, ?, ?, NULL)
                    ON CONFLICT(task_id) DO UPDATE SET last_run_at = excluded.last_run_at
                    """,
                    bindings: [.text(taskId), .int(nowSec), .int(nowSec)]
                )
            }
        }
    }

    public func loadRuntimeState(taskId: String) -> WakeupTaskRuntimeState? {
        let rows = try? db.query(
            "SELECT task_id, last_run_at, last_claim_at, reset FROM task_runtime WHERE task_id = ?",
            bindings: [.text(taskId)]
        ) { row in
            WakeupTaskRuntimeState(
                taskId: row.string(0) ?? taskId,
                lastRunAt: row.optionalInt64(1),
                lastClaimAt: row.optionalInt64(2),
                resetBoundaryJSON: row.string(3)
            )
        }
        return rows?.first
    }

    // MARK: - Wakeup History (max 100)
    public func loadWakeupHistory() -> [WakeupHistoryRecord] {
        guard let data = try? Data(contentsOf: paths.wakeupHistoryFile),
              let arr = try? JSONDecoder().decode([WakeupHistoryRecord].self, from: data) else {
            return []
        }
        return arr
    }

    public func appendWakeupHistory(_ record: WakeupHistoryRecord) throws {
        var list = loadWakeupHistory()
        list.insert(record, at: 0)
        if list.count > 100 { list = Array(list.prefix(100)) }
        let data = try JSONEncoder.prettySorted.encode(list)
        try AtomicFileIO.writeAtomic(data, to: paths.wakeupHistoryFile, permissions: 0o600)
    }

    public func clearWakeupHistory() throws {
        try AtomicFileIO.writeAtomic(Data("[]".utf8), to: paths.wakeupHistoryFile, permissions: 0o600)
    }

    // MARK: - Verification State (max 100 batches)
    public func loadVerificationState() -> WakeupVerificationState {
        guard let data = try? Data(contentsOf: paths.wakeupVerificationFile),
              let state = try? JSONDecoder().decode(WakeupVerificationState.self, from: data) else {
            return WakeupVerificationState()
        }
        return state
    }

    public func recordVerificationBatch(_ batch: VerificationBatchRecord) throws {
        var state = loadVerificationState()
        for res in batch.results {
            state.latestByAccount[res.accountId] = res
        }
        state.batches.insert(batch, at: 0)
        if state.batches.count > 100 {
            state.batches = Array(state.batches.prefix(100))
        }
        let data = try JSONEncoder.prettySorted.encode(state)
        try AtomicFileIO.writeAtomic(data, to: paths.wakeupVerificationFile, permissions: 0o600, keepBackup: true)
    }

    public func deleteVerificationBatches(ids: Set<String>) throws {
        var state = loadVerificationState()
        state.batches.removeAll { ids.contains($0.id) }
        let data = try JSONEncoder.prettySorted.encode(state)
        try AtomicFileIO.writeAtomic(data, to: paths.wakeupVerificationFile, permissions: 0o600, keepBackup: true)
    }

    // MARK: - Switch History (max 200)
    public func loadSwitchHistory() -> [SwitchHistoryEntry] {
        guard let data = try? Data(contentsOf: paths.switchHistoryFile),
              let arr = try? JSONDecoder().decode([SwitchHistoryEntry].self, from: data) else {
            return []
        }
        return arr
    }

    public func appendSwitchHistory(_ entry: SwitchHistoryEntry) throws {
        var list = loadSwitchHistory()
        list.insert(entry, at: 0)
        if list.count > 200 { list = Array(list.prefix(200)) }
        let data = try JSONEncoder.prettySorted.encode(list)
        try AtomicFileIO.writeAtomic(data, to: paths.switchHistoryFile, permissions: 0o600)
    }

    public func clearSwitchHistory() throws {
        try AtomicFileIO.writeAtomic(Data("[]".utf8), to: paths.switchHistoryFile, permissions: 0o600)
    }
}
