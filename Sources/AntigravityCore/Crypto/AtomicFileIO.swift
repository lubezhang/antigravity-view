import CryptoKit
import Darwin
import Foundation

public enum AtomicFileError: Error, LocalizedError, Sendable {
    case symlinkRejected(String)
    case lockFailed(String, Int32)
    case openFailed(String, Int32)
    case writeFailed(String, Int32)
    case casMismatch(String)
    case renameFailed(String, Int32)

    public var errorDescription: String? {
        switch self {
        case .symlinkRejected(let p): return "Refusing to operate on symlink: \(p)"
        case .lockFailed(let p, let e): return "File lock failed for \(p): errno=\(e)"
        case .openFailed(let p, let e): return "Open failed for \(p): errno=\(e)"
        case .writeFailed(let p, let e): return "Write failed for \(p): errno=\(e)"
        case .casMismatch(let p): return "Concurrent modification detected (SHA-256 CAS mismatch) for \(p)"
        case .renameFailed(let p, let e): return "Atomic rename failed for \(p): errno=\(e)"
        }
    }
}

public enum AtomicFileIO {
    /// Reject symlinks at the target path (lstat check).
    public static func ensureNotSymlink(_ url: URL) throws {
        var st = stat()
        if lstat(url.path, &st) == 0 {
            if (st.st_mode & S_IFMT) == S_IFLNK {
                throw AtomicFileError.symlinkRejected(url.path)
            }
        }
    }

    /// Execute closure while holding an exclusive advisory `flock` on `lockURL`.
    public static func withFileLock<T>(_ lockURL: URL, body: () throws -> T) throws -> T {
        let dir = lockURL.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try ensureNotSymlink(lockURL)

        let fd = open(lockURL.path, O_CREAT | O_RDWR, 0o600)
        guard fd >= 0 else {
            throw AtomicFileError.openFailed(lockURL.path, errno)
        }
        defer { close(fd) }

        if flock(fd, LOCK_EX) != 0 {
            throw AtomicFileError.lockFailed(lockURL.path, errno)
        }
        defer { _ = flock(fd, LOCK_UN) }

        return try body()
    }

    public static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    /// Write data atomically using `O_CREAT | O_EXCL` temp file + `0o600` (or custom mode) + `fsync` + optional `.bak` + `rename`.
    public static func writeAtomic(
        _ data: Data,
        to destination: URL,
        permissions: mode_t = 0o600,
        keepBackup: Bool = false
    ) throws {
        let fm = FileManager.default
        let dir = destination.deletingLastPathComponent()
        try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        try ensureNotSymlink(destination)

        if keepBackup, fm.fileExists(atPath: destination.path) {
            let bakURL = destination.appendingPathExtension("bak")
            if let existing = try? Data(contentsOf: destination) {
                try? writeTempAndRename(existing, to: bakURL, permissions: permissions)
            }
        }
        try writeTempAndRename(data, to: destination, permissions: permissions)
    }

    /// Compare-And-Swap atomic write verifying current file SHA-256 equals `expectedSHA256` before replacing.
    public static func writeCAS(
        _ data: Data,
        to destination: URL,
        expectedSHA256: String,
        permissions: mode_t = 0o600,
        keepBackup: Bool = true
    ) throws {
        try ensureNotSymlink(destination)
        guard let current = try? Data(contentsOf: destination), sha256Hex(current) == expectedSHA256 else {
            throw AtomicFileError.casMismatch(destination.path)
        }
        try writeAtomic(data, to: destination, permissions: permissions, keepBackup: keepBackup)
    }

    /// Quarantine a corrupted JSON file as `<file>.invalid-json.<ts>-<uuid>`, keeping at most 5 quarantined copies.
    @discardableResult
    public static func quarantineCorruptedFile(_ url: URL, maxRetained: Int = 5) -> URL? {
        let fm = FileManager.default
        guard fm.fileExists(atPath: url.path) else { return nil }
        let ts = Int64(Date().timeIntervalSince1970)
        let shortId = UUID().uuidString.prefix(8).lowercased()
        let dir = url.deletingLastPathComponent()
        let prefix = "\(url.lastPathComponent).invalid-json."
        let target = dir.appendingPathComponent("\(prefix)\(ts)-\(shortId)")
        do {
            try fm.moveItem(at: url, to: target)
            if let entries = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey]) {
                let matching = entries
                    .filter { $0.lastPathComponent.hasPrefix(prefix) }
                    .sorted { lhs, rhs in
                        let lDate = (try? lhs.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
                        let rDate = (try? rhs.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
                        return lDate > rDate
                    }
                if matching.count > maxRetained {
                    for stale in matching.dropFirst(maxRetained) {
                        try? fm.removeItem(at: stale)
                    }
                }
            }
            return target
        } catch {
            return nil
        }
    }

    private static func writeTempAndRename(_ data: Data, to destination: URL, permissions: mode_t) throws {
        let dir = destination.deletingLastPathComponent()
        let tmpName = ".\(destination.lastPathComponent).tmp-\(getpid())-\(UUID().uuidString.prefix(8))"
        let tmpURL = dir.appendingPathComponent(tmpName)

        let fd = open(tmpURL.path, O_CREAT | O_EXCL | O_WRONLY, permissions)
        guard fd >= 0 else {
            throw AtomicFileError.openFailed(tmpURL.path, errno)
        }

        var cleanupTmp = true
        defer {
            if cleanupTmp {
                unlink(tmpURL.path)
            }
        }

        try data.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return }
            var written = 0
            while written < rawBuf.count {
                let n = Darwin.write(fd, base.advanced(by: written), rawBuf.count - written)
                if n < 0 {
                    if errno == EINTR { continue }
                    let err = errno
                    close(fd)
                    throw AtomicFileError.writeFailed(tmpURL.path, err)
                }
                written += n
            }
        }

        _ = fchmod(fd, permissions)
        _ = fsync(fd)
        close(fd)

        if rename(tmpURL.path, destination.path) != 0 {
            throw AtomicFileError.renameFailed(destination.path, errno)
        }
        cleanupTmp = false
    }
}
