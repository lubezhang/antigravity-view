import Foundation

public final class ConfigStore: @unchecked Sendable {
    private let paths: DataPaths
    private let lock = NSLock()
    private var cached: AppConfig?

    public init(paths: DataPaths) {
        self.paths = paths
    }

    public func load() -> AppConfig {
        lock.lock()
        defer { lock.unlock() }
        if let cached { return cached }
        guard FileManager.default.fileExists(atPath: paths.configFile.path) else {
            let def = AppConfig()
            cached = def
            return def
        }
        do {
            let data = try Data(contentsOf: paths.configFile)
            let decoded = try JSONDecoder().decode(AppConfig.self, from: data)
            cached = decoded
            return decoded
        } catch {
            // Quarantine corrupted config & try .bak before resetting
            AtomicFileIO.quarantineCorruptedFile(paths.configFile)
            let bakURL = paths.configFile.appendingPathExtension("bak")
            if let bakData = try? Data(contentsOf: bakURL),
               let recovered = try? JSONDecoder().decode(AppConfig.self, from: bakData) {
                cached = recovered
                return recovered
            }
            let def = AppConfig()
            cached = def
            return def
        }
    }

    public func save(_ config: AppConfig) throws {
        lock.lock()
        defer { lock.unlock() }
        try paths.ensureDirectoriesExist()
        let data = try JSONEncoder.prettySorted.encode(config)
        try AtomicFileIO.writeAtomic(data, to: paths.configFile, permissions: 0o600, keepBackup: true)
        cached = config
    }

    @discardableResult
    public func update(_ mutate: (inout AppConfig) -> Void) throws -> AppConfig {
        var current = load()
        mutate(&current)
        try save(current)
        return current
    }

    public func invalidateCache() {
        lock.lock()
        cached = nil
        lock.unlock()
    }
}
