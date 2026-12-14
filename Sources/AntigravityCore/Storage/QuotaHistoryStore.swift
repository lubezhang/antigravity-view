import Foundation

public struct QuotaObservation: Codable, Sendable, Equatable, Identifiable {
    public var id: String { "\(accountId)|\(metric)|\(observedAt)" }
    public var platform: String
    public var accountId: String
    public var accountCreatedAt: Int64
    public var metric: String
    public var label: String
    public var observedAt: Int64 // UTC ms
    public var remaining: Int    // 0..100
    public var resetAt: Int64?   // UTC ms

    public init(
        platform: String = "antigravity",
        accountId: String,
        accountCreatedAt: Int64,
        metric: String,
        label: String,
        observedAt: Int64,
        remaining: Int,
        resetAt: Int64?
    ) {
        self.platform = platform
        self.accountId = accountId
        self.accountCreatedAt = accountCreatedAt
        self.metric = metric
        self.label = label
        self.observedAt = observedAt
        self.remaining = max(0, min(100, remaining))
        self.resetAt = resetAt
    }
}

/// Manages `platform-quota-history-v1.sqlite` (WAL + `WITHOUT ROWID`).
public final class QuotaHistoryStore: @unchecked Sendable {
    private let db: SQLiteDatabase

    public init(paths: DataPaths) throws {
        try paths.ensureDirectoriesExist()
        self.db = try SQLiteDatabase(
            url: paths.quotaHistorySQLite,
            readOnly: false,
            busyTimeoutMs: 500,
            enableWAL: true,
            foreignKeys: false,
            permissions: 0o600
        )
        try db.execute("""
            CREATE TABLE IF NOT EXISTS quota_observations (
                platform TEXT NOT NULL,
                account_id TEXT NOT NULL,
                account_created_at INTEGER NOT NULL,
                metric TEXT NOT NULL,
                label TEXT NOT NULL,
                observed_at INTEGER NOT NULL,
                remaining INTEGER NOT NULL,
                reset_at INTEGER,
                PRIMARY KEY(platform, account_id, account_created_at, metric, observed_at)
            ) WITHOUT ROWID;
        """)
    }

    public func record(account: Account, observedAtMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) throws {
        guard let quota = account.quota, !quota.isForbidden else { return }
        var points: [QuotaObservation] = []

        if let groups = quota.quotaSummaryGroups {
            for group in groups {
                for window in group.windows where !ModelGroupSettings.isRetiredModel(window.id) {
                    points.append(QuotaObservation(
                        accountId: account.id,
                        accountCreatedAt: account.createdAt,
                        metric: canonicalHistoryMetric(window.id),
                        label: "\(group.name) (\(window.period))",
                        observedAt: observedAtMs,
                        remaining: window.percentage,
                        resetAt: parseRFC3339Ms(window.resetTime)
                    ))
                }
            }
        }
        for model in quota.models where !ModelGroupSettings.isRetiredModel(model.name) {
            let metric = canonicalHistoryMetric(model.name)
            if !points.contains(where: { $0.metric == metric }) {
                points.append(QuotaObservation(
                    accountId: account.id,
                    accountCreatedAt: account.createdAt,
                    metric: metric,
                    label: model.displayName ?? model.name,
                    observedAt: observedAtMs,
                    remaining: model.percentage,
                    resetAt: parseRFC3339Ms(model.resetTime)
                ))
            }
        }

        try insertBatch(points)
    }

    public func insertBatch(_ observations: [QuotaObservation]) throws {
        guard !observations.isEmpty else { return }
        try db.transaction(immediate: true) { tx in
            for obs in observations {
                try tx.run(
                    """
                    INSERT OR REPLACE INTO quota_observations
                    (platform, account_id, account_created_at, metric, label, observed_at, remaining, reset_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    bindings: [
                        .text(obs.platform),
                        .text(obs.accountId),
                        .int(obs.accountCreatedAt),
                        .text(obs.metric),
                        .text(obs.label),
                        .int(obs.observedAt),
                        .int(Int64(obs.remaining)),
                        obs.resetAt.map(SQLiteValue.int) ?? .null
                    ]
                )
            }
        }
    }

    public func query(
        accountId: String? = nil,
        metric: String? = nil,
        sinceMs: Int64,
        untilMs: Int64? = nil,
        limit: Int = 25_000
    ) throws -> [QuotaObservation] {
        var clauses = ["platform = 'antigravity'", "observed_at >= ?"]
        var bindings: [SQLiteValue] = [.int(sinceMs)]
        if let untilMs {
            clauses.append("observed_at <= ?")
            bindings.append(.int(untilMs))
        }
        if let accountId {
            clauses.append("account_id = ?")
            bindings.append(.text(accountId))
        }
        if let metric {
            clauses.append("metric = ?")
            bindings.append(.text(metric))
        }
        bindings.append(.int(Int64(limit)))
        let sql = """
            SELECT platform, account_id, account_created_at, metric, label, observed_at, remaining, reset_at
            FROM quota_observations
            WHERE \(clauses.joined(separator: " AND "))
            ORDER BY observed_at ASC
            LIMIT ?
        """
        return try db.query(sql, bindings: bindings) { row in
            QuotaObservation(
                platform: row.string(0) ?? "antigravity",
                accountId: row.string(1) ?? "",
                accountCreatedAt: row.int64(2),
                metric: row.string(3) ?? "",
                label: row.string(4) ?? "",
                observedAt: row.int64(5),
                remaining: row.int(6),
                resetAt: row.optionalInt64(7)
            )
        }
    }

    public func availableMetrics(accountId: String) throws -> [(metric: String, label: String)] {
        try db.query(
            """
            SELECT metric, MAX(label)
            FROM quota_observations
            WHERE platform = 'antigravity' AND account_id = ?
            GROUP BY metric
            ORDER BY metric ASC
            """,
            bindings: [.text(accountId)]
        ) { row in
            (metric: row.string(0) ?? "", label: row.string(1) ?? "")
        }
    }

    private func canonicalHistoryMetric(_ raw: String) -> String {
        switch raw.lowercased() {
        case "gemini:weekly", "gemini-weekly": return "gemini-weekly"
        case "gemini:5h", "gemini-5h": return "gemini-5h"
        case "claude:weekly", "3p-weekly": return "3p-weekly"
        case "claude:5h", "3p-5h": return "3p-5h"
        case "carbon:weekly", "gemini-carbon-wtu-weekly": return "carbon-weekly"
        default: return raw.lowercased()
        }
    }

    public func parseRFC3339Ms(_ raw: String) -> Int64? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let fmtFrac = ISO8601DateFormatter()
        fmtFrac.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = fmtFrac.date(from: trimmed) {
            return Int64(d.timeIntervalSince1970 * 1000)
        }
        let fmt = ISO8601DateFormatter()
        fmt.formatOptions = [.withInternetDateTime]
        if let d = fmt.date(from: trimmed) {
            return Int64(d.timeIntervalSince1970 * 1000)
        }
        return nil
    }
}
