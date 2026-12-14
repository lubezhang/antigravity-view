import Foundation

/// Gemini 模型测速历史记录持久化存储（默认保存最近 50 条，原子写入）。
public final class SpeedTestHistoryStore: @unchecked Sendable {
    public let paths: DataPaths
    public let maxEntries: Int
    private let lock = NSLock()

    public init(paths: DataPaths, maxEntries: Int = 50) {
        self.paths = paths
        self.maxEntries = max(1, maxEntries)
    }

    public func loadAll() -> [GeminiSpeedTestReport] {
        lock.lock()
        defer { lock.unlock() }
        return readUnlocked()
    }

    @discardableResult
    public func append(_ report: GeminiSpeedTestReport) throws -> [GeminiSpeedTestReport] {
        lock.lock()
        defer { lock.unlock() }
        var list = readUnlocked()
        list.removeAll { $0.id == report.id }
        list.insert(report, at: 0)
        if list.count > maxEntries {
            list = Array(list.prefix(maxEntries))
        }
        try writeUnlocked(list)
        return list
    }

    @discardableResult
    public func delete(id: String) throws -> [GeminiSpeedTestReport] {
        lock.lock()
        defer { lock.unlock() }
        var list = readUnlocked()
        list.removeAll { $0.id == id }
        try writeUnlocked(list)
        return list
    }

    public func clear() throws {
        lock.lock()
        defer { lock.unlock() }
        try writeUnlocked([])
    }

    private func readUnlocked() -> [GeminiSpeedTestReport] {
        guard let data = try? Data(contentsOf: paths.speedTestHistoryFile),
              let decoded = try? JSONDecoder().decode([GeminiSpeedTestReport].self, from: data) else {
            return []
        }
        return decoded.sorted { $0.createdAt > $1.createdAt }
    }

    private func writeUnlocked(_ list: [GeminiSpeedTestReport]) throws {
        let data = try JSONEncoder.prettySorted.encode(list)
        try AtomicFileIO.writeAtomic(data, to: paths.speedTestHistoryFile, permissions: 0o600)
    }
}
