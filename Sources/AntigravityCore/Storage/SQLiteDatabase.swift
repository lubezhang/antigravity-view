import Darwin
import Foundation
import SQLite3

public enum SQLiteError: Error, LocalizedError, Sendable {
    case openFailed(String, Int32, String)
    case prepareFailed(String, Int32, String)
    case stepFailed(String, Int32, String)
    case execFailed(String, Int32, String)

    public var errorDescription: String? {
        switch self {
        case .openFailed(let p, let c, let m): return "SQLite open failed (\(p)) [\(c)]: \(m)"
        case .prepareFailed(let sql, let c, let m): return "SQLite prepare failed [\(c)]: \(m) | SQL: \(sql.prefix(120))"
        case .stepFailed(let sql, let c, let m): return "SQLite step failed [\(c)]: \(m) | SQL: \(sql.prefix(120))"
        case .execFailed(let sql, let c, let m): return "SQLite exec failed [\(c)]: \(m) | SQL: \(sql.prefix(120))"
        }
    }
}

public enum SQLiteValue: Sendable {
    case null
    case int(Int64)
    case double(Double)
    case text(String)
    case blob(Data)
}

/// Lightweight, deterministic SQLite3 wrapper supporting read-only no-mutex mode, WAL, busy_timeout, and IMMEDIATE transactions.
public final class SQLiteDatabase: @unchecked Sendable {
    private var handle: OpaquePointer?
    private let lock = NSLock()
    public let path: String

    public init(
        url: URL,
        readOnly: Bool = false,
        busyTimeoutMs: Int32 = 150,
        enableWAL: Bool = false,
        foreignKeys: Bool = false,
        permissions: mode_t? = nil
    ) throws {
        self.path = url.path
        if !readOnly {
            let dir = url.deletingLastPathComponent()
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            if let permissions, !FileManager.default.fileExists(atPath: url.path) {
                let fd = open(url.path, O_CREAT | O_RDWR, permissions)
                if fd >= 0 {
                    _ = fchmod(fd, permissions)
                    Darwin.close(fd)
                }
            }
        }

        let flags: Int32 = readOnly
            ? (SQLITE_OPEN_READONLY | SQLITE_OPEN_NOMUTEX)
            : (SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX)

        var db: OpaquePointer?
        let rc = sqlite3_open_v2(url.path, &db, flags, nil)
        guard rc == SQLITE_OK, let opened = db else {
            let msg = db.flatMap { String(cString: sqlite3_errmsg($0)) } ?? "unknown"
            if let db { sqlite3_close(db) }
            throw SQLiteError.openFailed(url.path, rc, msg)
        }
        self.handle = opened
        sqlite3_busy_timeout(opened, busyTimeoutMs)

        if readOnly {
            try? execute("PRAGMA query_only = ON; PRAGMA temp_store = MEMORY; PRAGMA mmap_size = 67108864;")
        } else {
            if let permissions {
                _ = chmod(url.path, permissions)
            }
            if enableWAL {
                try? execute("PRAGMA journal_mode = WAL;")
            }
            if foreignKeys {
                try? execute("PRAGMA foreign_keys = ON;")
            }
        }
    }

    deinit {
        close()
    }

    public func close() {
        lock.lock()
        defer { lock.unlock() }
        if let db = handle {
            sqlite3_close_v2(db)
            handle = nil
        }
    }

    public func execute(_ sql: String) throws {
        lock.lock()
        defer { lock.unlock() }
        try executeUnlocked(sql)
    }

    private func executeUnlocked(_ sql: String) throws {
        guard let db = handle else { throw SQLiteError.execFailed(sql, SQLITE_MISUSE, "Database closed") }
        var errPtr: UnsafeMutablePointer<CChar>?
        let rc = sqlite3_exec(db, sql, nil, nil, &errPtr)
        if rc != SQLITE_OK {
            let msg = errPtr.map { String(cString: $0) } ?? String(cString: sqlite3_errmsg(db))
            if let errPtr { sqlite3_free(errPtr) }
            throw SQLiteError.execFailed(sql, rc, msg)
        }
    }

    @discardableResult
    public func run(_ sql: String, bindings: [SQLiteValue] = []) throws -> Int {
        lock.lock()
        defer { lock.unlock() }
        return try runUnlocked(sql, bindings: bindings)
    }

    private func runUnlocked(_ sql: String, bindings: [SQLiteValue]) throws -> Int {
        guard let db = handle else { throw SQLiteError.prepareFailed(sql, SQLITE_MISUSE, "Database closed") }
        var stmt: OpaquePointer?
        let rc = sqlite3_prepare_v2(db, sql, -1, &stmt, nil)
        guard rc == SQLITE_OK, let statement = stmt else {
            throw SQLiteError.prepareFailed(sql, rc, String(cString: sqlite3_errmsg(db)))
        }
        defer { sqlite3_finalize(statement) }
        try bind(statement, bindings: bindings, db: db, sql: sql)

        let stepRC = sqlite3_step(statement)
        guard stepRC == SQLITE_DONE || stepRC == SQLITE_ROW else {
            throw SQLiteError.stepFailed(sql, stepRC, String(cString: sqlite3_errmsg(db)))
        }
        return Int(sqlite3_changes(db))
    }

    public func query<T>(_ sql: String, bindings: [SQLiteValue] = [], map: (SQLiteRow) throws -> T) throws -> [T] {
        lock.lock()
        defer { lock.unlock() }
        return try queryUnlocked(sql, bindings: bindings, map: map)
    }

    private func queryUnlocked<T>(_ sql: String, bindings: [SQLiteValue], map: (SQLiteRow) throws -> T) throws -> [T] {
        guard let db = handle else { throw SQLiteError.prepareFailed(sql, SQLITE_MISUSE, "Database closed") }
        var stmt: OpaquePointer?
        let rc = sqlite3_prepare_v2(db, sql, -1, &stmt, nil)
        guard rc == SQLITE_OK, let statement = stmt else {
            throw SQLiteError.prepareFailed(sql, rc, String(cString: sqlite3_errmsg(db)))
        }
        defer { sqlite3_finalize(statement) }
        try bind(statement, bindings: bindings, db: db, sql: sql)

        var results: [T] = []
        while true {
            let stepRC = sqlite3_step(statement)
            if stepRC == SQLITE_ROW {
                results.append(try map(SQLiteRow(stmt: statement)))
            } else if stepRC == SQLITE_DONE {
                break
            } else {
                throw SQLiteError.stepFailed(sql, stepRC, String(cString: sqlite3_errmsg(db)))
            }
        }
        return results
    }

    @discardableResult
    public func transaction<T>(immediate: Bool = true, _ body: (SQLiteTransactionContext) throws -> T) throws -> T {
        lock.lock()
        defer { lock.unlock() }
        try executeUnlocked(immediate ? "BEGIN IMMEDIATE TRANSACTION;" : "BEGIN TRANSACTION;")
        let ctx = SQLiteTransactionContext(db: self)
        do {
            let value = try body(ctx)
            try executeUnlocked("COMMIT;")
            return value
        } catch {
            try? executeUnlocked("ROLLBACK;")
            throw error
        }
    }

    fileprivate func runInTx(_ sql: String, bindings: [SQLiteValue]) throws -> Int {
        try runUnlocked(sql, bindings: bindings)
    }

    fileprivate func queryInTx<T>(_ sql: String, bindings: [SQLiteValue], map: (SQLiteRow) throws -> T) throws -> [T] {
        try queryUnlocked(sql, bindings: bindings, map: map)
    }

    fileprivate func execInTx(_ sql: String) throws {
        try executeUnlocked(sql)
    }

    private func bind(_ stmt: OpaquePointer, bindings: [SQLiteValue], db: OpaquePointer, sql: String) throws {
        let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
        for (idx, val) in bindings.enumerated() {
            let col = Int32(idx + 1)
            let rc: Int32
            switch val {
            case .null:
                rc = sqlite3_bind_null(stmt, col)
            case .int(let v):
                rc = sqlite3_bind_int64(stmt, col, v)
            case .double(let v):
                rc = sqlite3_bind_double(stmt, col, v)
            case .text(let s):
                rc = sqlite3_bind_text(stmt, col, s, -1, transient)
            case .blob(let data):
                if data.isEmpty {
                    rc = sqlite3_bind_blob(stmt, col, "", 0, transient)
                } else {
                    rc = data.withUnsafeBytes { ptr in
                        sqlite3_bind_blob(stmt, col, ptr.baseAddress, Int32(data.count), transient)
                    }
                }
            }
            if rc != SQLITE_OK {
                throw SQLiteError.prepareFailed(sql, rc, String(cString: sqlite3_errmsg(db)))
            }
        }
    }
}

public struct SQLiteTransactionContext {
    private let db: SQLiteDatabase
    fileprivate init(db: SQLiteDatabase) { self.db = db }

    @discardableResult
    public func run(_ sql: String, bindings: [SQLiteValue] = []) throws -> Int {
        try db.runInTx(sql, bindings: bindings)
    }

    public func query<T>(_ sql: String, bindings: [SQLiteValue] = [], map: (SQLiteRow) throws -> T) throws -> [T] {
        try db.queryInTx(sql, bindings: bindings, map: map)
    }

    public func execute(_ sql: String) throws {
        try db.execInTx(sql)
    }
}

public struct SQLiteRow {
    private let stmt: OpaquePointer
    fileprivate init(stmt: OpaquePointer) { self.stmt = stmt }

    public func isNull(_ col: Int32) -> Bool {
        sqlite3_column_type(stmt, col) == SQLITE_NULL
    }

    public func int64(_ col: Int32) -> Int64 {
        sqlite3_column_int64(stmt, col)
    }

    public func optionalInt64(_ col: Int32) -> Int64? {
        isNull(col) ? nil : sqlite3_column_int64(stmt, col)
    }

    public func int(_ col: Int32) -> Int {
        Int(sqlite3_column_int64(stmt, col))
    }

    public func double(_ col: Int32) -> Double {
        sqlite3_column_double(stmt, col)
    }

    public func string(_ col: Int32) -> String? {
        guard let cstr = sqlite3_column_text(stmt, col) else { return nil }
        return String(cString: cstr)
    }

    public func blob(_ col: Int32) -> Data? {
        guard !isNull(col) else { return nil }
        let len = Int(sqlite3_column_bytes(stmt, col))
        guard len > 0, let ptr = sqlite3_column_blob(stmt, col) else { return Data() }
        return Data(bytes: ptr, count: len)
    }
}
