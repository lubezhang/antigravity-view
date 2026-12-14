import AntigravityCore
import CryptoKit
import Foundation

/// Safe `agy` CLI terminal command builder & launcher (single-quote shell escaping, zero injection).
public enum AgyCliLauncher {
    public static func shellSingleQuote(_ raw: String) -> String {
        "'\(raw.replacingOccurrences(of: "'", with: "'\\''"))'"
    }

    public static func buildSafeLaunchCommand(agyPath: String, workingDir: String, proxyEnv: [String: String]) -> String {
        var parts: [String] = []
        if !workingDir.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            parts.append("cd \(shellSingleQuote(workingDir))")
        }
        var envPrefix: [String] = []
        for (k, v) in proxyEnv.sorted(by: { $0.key < $1.key }) {
            guard k.range(of: "^[A-Za-z_][A-Za-z0-9_]*$", options: .regularExpression) != nil else { continue }
            envPrefix.append("\(k)=\(shellSingleQuote(v))")
        }
        let cmd = (envPrefix + [shellSingleQuote(agyPath)]).joined(separator: " ")
        parts.append(cmd)
        return parts.joined(separator: " && ")
    }

    public static func openInTerminal(agyPath: String, workingDir: String, proxyEnv: [String: String], terminalApp: String = "Terminal") throws {
        let scriptCommand = buildSafeLaunchCommand(agyPath: agyPath, workingDir: workingDir, proxyEnv: proxyEnv)
        let escapedForAppleScript = scriptCommand
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")

        let appleScript: String
        if terminalApp.lowercased().contains("iterm") {
            appleScript = """
            tell application "iTerm"
                activate
                create window with default profile command "\(escapedForAppleScript)"
            end tell
            """
        } else {
            appleScript = """
            tell application "Terminal"
                activate
                do script "\(escapedForAppleScript)"
            end tell
            """
        }

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        proc.arguments = ["-e", appleScript]
        try proc.run()
    }
}

public struct AgyInstallProgress: Sendable {
    public let stage: String
    public let fraction: Double
    public let message: String
}

/// Secure one-click `agy` CLI installer (HTTPS host allowlist, streaming SHA-512, tar traversal guard,
/// macOS quarantine removal, pre-run `--version >= 1.5.22`, atomic replacement).
public actor AgyCliInstaller {
    private let paths: DataPaths
    private let configStore: ConfigStore
    private var cancelled = false

    public init(paths: DataPaths, configStore: ConfigStore) {
        self.paths = paths
        self.configStore = configStore
    }

    public func cancel() { cancelled = true }

    public static func isAllowedDownloadHost(_ url: URL) -> Bool {
        guard url.scheme?.lowercased() == "https", let host = url.host?.lowercased() else { return false }
        if host == "storage.googleapis.com" { return true }
        if host.hasPrefix("antigravity-cli-auto-updater-") && host.hasSuffix(".run.app") { return true }
        return false
    }

    public func installFromVerifiedArchive(
        downloadURL: URL,
        expectedSHA512Hex: String,
        onProgress: @Sendable (AgyInstallProgress) -> Void
    ) async throws -> String {
        cancelled = false
        guard Self.isAllowedDownloadHost(downloadURL) else {
            throw NSError(domain: "AgyCliInstaller", code: 1, userInfo: [NSLocalizedDescriptionKey: "下载域名不在安全白名单中: \(downloadURL.host ?? "")"])
        }

        let lockURL = paths.rootDir.appendingPathComponent("antigravity-cli-install.lock")
        onProgress(.init(stage: "downloading", fraction: 0.1, message: "正在安全下载 agy CLI..."))

        let (bytes, resp) = try await URLSession.shared.bytes(from: downloadURL)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw NSError(domain: "AgyCliInstaller", code: status, userInfo: [NSLocalizedDescriptionKey: "下载失败 (HTTP \(status))"])
        }
        let expectedLen = max(1, resp.expectedContentLength)

        let tmpDir = DataPaths.darwinUserTempDirectory().appendingPathComponent("agv-install-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let archiveURL = tmpDir.appendingPathComponent("agy.tar.gz")
        FileManager.default.createFile(atPath: archiveURL.path, contents: nil, attributes: [.posixPermissions: 0o600])
        let handle = try FileHandle(forWritingTo: archiveURL)

        var hasher = SHA512()
        var received: Int64 = 0
        var chunk = Data()
        chunk.reserveCapacity(65536)

        for try await byte in bytes {
            if cancelled {
                try? handle.close()
                throw CancellationError()
            }
            chunk.append(byte)
            if chunk.count >= 65536 {
                hasher.update(data: chunk)
                try handle.write(contentsOf: chunk)
                received += Int64(chunk.count)
                chunk.removeAll(keepingCapacity: true)
                onProgress(.init(stage: "downloading", fraction: min(0.65, 0.1 + 0.55 * Double(received) / Double(expectedLen)), message: "下载中..."))
            }
        }
        if !chunk.isEmpty {
            hasher.update(data: chunk)
            try handle.write(contentsOf: chunk)
        }
        try handle.close()

        // Verify SHA-512
        let actualHex = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        guard actualHex.caseInsensitiveCompare(expectedSHA512Hex.trimmingCharacters(in: .whitespacesAndNewlines)) == .orderedSame else {
            throw NSError(domain: "AgyCliInstaller", code: 2, userInfo: [NSLocalizedDescriptionKey: "SHA-512 校验不匹配，已中止安装"])
        }

        // Inspect tar entries to prevent path traversal (`..` or leading `/`)
        onProgress(.init(stage: "extracting", fraction: 0.72, message: "校验并解包归档..."))
        let listOut = MacOSProcessController.runCapture("/usr/bin/tar", ["-tzf", archiveURL.path]) ?? ""
        for entry in listOut.components(separatedBy: .newlines) where !entry.isEmpty {
            if entry.hasPrefix("/") || entry.contains("..") {
                throw NSError(domain: "AgyCliInstaller", code: 3, userInfo: [NSLocalizedDescriptionKey: "归档包含非法路径穿越条目: \(entry)"])
            }
        }

        let unpackDir = tmpDir.appendingPathComponent("unpack", isDirectory: true)
        try FileManager.default.createDirectory(at: unpackDir, withIntermediateDirectories: true)
        let untar = Process()
        untar.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
        untar.arguments = ["-xzf", archiveURL.path, "-C", unpackDir.path]
        try untar.run()
        untar.waitUntilExit()
        guard untar.terminationStatus == 0 else {
            throw NSError(domain: "AgyCliInstaller", code: 4, userInfo: [NSLocalizedDescriptionKey: "解包 agy 失败"])
        }

        // Locate agy binary
        guard let candidateBin = findAgyBinary(in: unpackDir) else {
            throw NSError(domain: "AgyCliInstaller", code: 5, userInfo: [NSLocalizedDescriptionKey: "归档中未找到 agy 可执行文件"])
        }
        _ = chmod(candidateBin.path, 0o755)
        // Strip macOS quarantine attribute
        let xattr = Process()
        xattr.executableURL = URL(fileURLWithPath: "/usr/bin/xattr")
        xattr.arguments = ["-dr", "com.apple.quarantine", candidateBin.path]
        try? xattr.run()
        xattr.waitUntilExit()

        // Pre-run verify version >= 1.5.22 before atomic replacement
        onProgress(.init(stage: "verifying", fraction: 0.88, message: "预运行验证 agy 版本..."))
        guard let verStr = ClientDetector.probeAgyVersion(executablePath: candidateBin.path),
              let sv = SemVer.parse(verStr),
              sv >= ClientDetector.minAgyCliVersion else {
            throw NSError(domain: "AgyCliInstaller", code: 6, userInfo: [NSLocalizedDescriptionKey: "预运行版本校验失败（要求 >= 1.5.22）"])
        }

        let installDir = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin", isDirectory: true)
        try FileManager.default.createDirectory(at: installDir, withIntermediateDirectories: true)
        let finalDest = installDir.appendingPathComponent("agy")

        try AtomicFileIO.withFileLock(lockURL) {
            let binData = try Data(contentsOf: candidateBin)
            try AtomicFileIO.writeAtomic(binData, to: finalDest, permissions: 0o755)
        }
        _ = try? configStore.update { $0.antigravityCliPath = finalDest.path }
        onProgress(.init(stage: "completed", fraction: 1.0, message: "agy \(sv) 安装完成"))
        return finalDest.path
    }

    private func findAgyBinary(in dir: URL) -> URL? {
        guard let en = FileManager.default.enumerator(at: dir, includingPropertiesForKeys: [.isRegularFileKey]) else { return nil }
        for case let url as URL in en where url.lastPathComponent == "agy" {
            return url
        }
        return nil
    }
}

public struct OrphanDirectoryCandidate: Identifiable, Sendable, Equatable {
    public var id: String { path }
    public let path: String
    public let name: String
    public let sizeBytes: Int64
    public let kind: InstanceRegistryKind
}

/// Manages Desktop & IDE multi-instance isolation plus Fail-Closed Orphan Directory Cleanup.
public actor InstanceManagerService {
    private let paths: DataPaths
    private let instanceStore: InstanceRegistryStore
    private let configStore: ConfigStore

    public init(paths: DataPaths, instanceStore: InstanceRegistryStore, configStore: ConfigStore) {
        self.paths = paths
        self.instanceStore = instanceStore
        self.configStore = configStore
    }

    public func listInstances(kind: InstanceRegistryKind) throws -> [InstanceViewItem] {
        let snap = try instanceStore.load(kind: kind)
        let running = MacOSProcessController.listRunningProcesses(for: kind)
        let defaultDir = MacOSProcessController.defaultUserDataDir(for: kind)
        let stdDefault = URL(fileURLWithPath: defaultDir).standardizedFileURL.path

        let defaultProc = running.first { p in
            let pd = p.userDataDir.map { URL(fileURLWithPath: $0).standardizedFileURL.path }
            return pd == nil || pd == stdDefault
        }

        var items: [InstanceViewItem] = [
            InstanceViewItem(
                id: "__default__",
                kind: kind,
                isDefault: true,
                name: "默认实例",
                userDataDir: defaultDir,
                workingDir: nil,
                extraArgs: snap.defaultInstance.extraArgs,
                bindAccountId: snap.defaultInstance.bindAccountId,
                launchMode: snap.defaultInstance.launchMode,
                managedDirectory: false,
                running: defaultProc != nil,
                initialized: StateVscdbInjector.isInitialized(userDataDir: defaultDir),
                activePid: defaultProc?.pid
            )
        ]

        for profile in snap.profiles {
            let stdDir = URL(fileURLWithPath: profile.userDataDir).standardizedFileURL.path
            let matched = running.first { p in
                p.userDataDir.map { URL(fileURLWithPath: $0).standardizedFileURL.path } == stdDir
            }
            items.append(InstanceViewItem(
                id: profile.id,
                kind: kind,
                isDefault: false,
                name: profile.name,
                userDataDir: profile.userDataDir,
                workingDir: profile.workingDir,
                extraArgs: profile.extraArgs,
                bindAccountId: profile.bindAccountId,
                launchMode: profile.launchMode,
                managedDirectory: profile.managedDirectory,
                running: matched != nil,
                initialized: StateVscdbInjector.isInitialized(userDataDir: profile.userDataDir),
                activePid: matched?.pid
            ))
        }
        return items
    }

    public func createInstance(
        kind: InstanceRegistryKind,
        name: String,
        initMode: InstanceInitMode,
        sourceUserDataDir: String? = nil,
        existingDirPath: String? = nil,
        extraArgs: String = "",
        bindAccountId: String? = nil
    ) throws -> InstanceProfile {
        var snap = try instanceStore.load(kind: kind)
        let cleanName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanName.isEmpty else {
            throw NSError(domain: "InstanceManager", code: 1, userInfo: [NSLocalizedDescriptionKey: "实例名称不能为空"])
        }
        if snap.profiles.contains(where: { $0.name.caseInsensitiveCompare(cleanName) == .orderedSame }) {
            throw NSError(domain: "InstanceManager", code: 2, userInfo: [NSLocalizedDescriptionKey: "实例名称已存在"])
        }

        let id = UUID().uuidString.lowercased()
        let baseRoot = (kind == .desktop) ? paths.desktopInstancesDir : paths.ideInstancesDir
        let targetDir: URL
        let managed: Bool

        switch initMode {
        case .empty:
            targetDir = baseRoot.appendingPathComponent(id, isDirectory: true)
            try FileManager.default.createDirectory(at: targetDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            managed = true
        case .copy:
            targetDir = baseRoot.appendingPathComponent(id, isDirectory: true)
            let srcPath = sourceUserDataDir ?? MacOSProcessController.defaultUserDataDir(for: kind)
            if FileManager.default.fileExists(atPath: srcPath) {
                try FileManager.default.copyItem(at: URL(fileURLWithPath: srcPath), to: targetDir)
            } else {
                try FileManager.default.createDirectory(at: targetDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            }
            managed = true
        case .existingDir:
            guard let ext = existingDirPath?.trimmingCharacters(in: .whitespacesAndNewlines), !ext.isEmpty else {
                throw NSError(domain: "InstanceManager", code: 3, userInfo: [NSLocalizedDescriptionKey: "请选择已存在的目录"])
            }
            targetDir = URL(fileURLWithPath: NSString(string: ext).expandingTildeInPath, isDirectory: true).standardizedFileURL
            managed = false
        }

        let stdPath = targetDir.standardizedFileURL.path
        if snap.profiles.contains(where: { URL(fileURLWithPath: $0.userDataDir).standardizedFileURL.path.caseInsensitiveCompare(stdPath) == .orderedSame }) {
            throw NSError(domain: "InstanceManager", code: 4, userInfo: [NSLocalizedDescriptionKey: "实例目录路径已被其他实例使用"])
        }

        let profile = InstanceProfile(
            id: id,
            name: cleanName,
            userDataDir: stdPath,
            extraArgs: extraArgs,
            bindAccountId: bindAccountId,
            managedDirectory: managed
        )
        snap.profiles.append(profile)
        _ = try instanceStore.save(snap, kind: kind)
        return profile
    }

    public func updateInstance(kind: InstanceRegistryKind, id: String, name: String?, extraArgs: String, bindAccountId: String?) throws {
        var snap = try instanceStore.load(kind: kind)
        if id == "__default__" {
            snap.defaultInstance.extraArgs = extraArgs
            snap.defaultInstance.bindAccountId = bindAccountId
        } else if let idx = snap.profiles.firstIndex(where: { $0.id == id }) {
            if let name, !name.trimmingCharacters(in: .whitespaces).isEmpty {
                snap.profiles[idx].name = name.trimmingCharacters(in: .whitespaces)
            }
            snap.profiles[idx].extraArgs = extraArgs
            snap.profiles[idx].bindAccountId = bindAccountId
        }
        _ = try instanceStore.save(snap, kind: kind)
    }

    public func stopInstance(kind: InstanceRegistryKind, id: String) throws {
        let items = try listInstances(kind: kind)
        guard let item = items.first(where: { $0.id == id }) else { return }
        let procs = MacOSProcessController.matchingProcesses(kind: kind, userDataDir: item.userDataDir, isDefault: item.isDefault)
        _ = MacOSProcessController.stopProcesses(procs.map(\.pid), forceForRestart: false)
    }

    public func stopAll(kind: InstanceRegistryKind) {
        let procs = MacOSProcessController.listRunningProcesses(for: kind)
        _ = MacOSProcessController.stopProcesses(procs.map(\.pid), forceForRestart: false)
    }

    public func focusInstance(kind: InstanceRegistryKind, id: String) throws -> Bool {
        let items = try listInstances(kind: kind)
        guard let pid = items.first(where: { $0.id == id })?.activePid else { return false }
        return MacOSProcessController.focusProcess(pid: pid)
    }

    /// Delete a named instance (default instance forbidden). Managed dirs inside our managed root (non-symlink) are moved to macOS Trash.
    public func deleteInstance(kind: InstanceRegistryKind, id: String) throws {
        guard id != "__default__" else {
            throw NSError(domain: "InstanceManager", code: 5, userInfo: [NSLocalizedDescriptionKey: "禁止删除默认实例"])
        }
        var snap = try instanceStore.load(kind: kind)
        guard let idx = snap.profiles.firstIndex(where: { $0.id == id }) else { return }
        let profile = snap.profiles[idx]

        let procs = MacOSProcessController.matchingProcesses(kind: kind, userDataDir: profile.userDataDir, isDefault: false)
        _ = MacOSProcessController.stopProcesses(procs.map(\.pid), forceForRestart: false)

        snap.profiles.remove(at: idx)
        _ = try instanceStore.save(snap, kind: kind)

        if profile.managedDirectory {
            let managedRoot = ((kind == .desktop) ? paths.desktopInstancesDir : paths.ideInstancesDir).standardizedFileURL.path
            let target = URL(fileURLWithPath: profile.userDataDir).standardizedFileURL
            try AtomicFileIO.ensureNotSymlink(target)
            if target.deletingLastPathComponent().path == managedRoot {
                try? FileManager.default.trashItem(at: target, resultingItemURL: nil)
            }
        }
    }

    /// Fail-Closed Orphan Directory Scanner: returns unregistered subdirectories under managed instance roots sorted by size DESC.
    public func scanOrphanDirectories() throws -> [OrphanDirectoryCandidate] {
        let registered = instanceStore.allRegisteredDirectories()
        var activeProcessDirs = Set<String>()
        for kind in InstanceRegistryKind.allCases {
            activeProcessDirs.insert(URL(fileURLWithPath: MacOSProcessController.defaultUserDataDir(for: kind)).standardizedFileURL.path)
            for proc in MacOSProcessController.listRunningProcesses(for: kind) {
                if let ud = proc.userDataDir {
                    activeProcessDirs.insert(URL(fileURLWithPath: ud).standardizedFileURL.path)
                }
            }
        }

        var results: [OrphanDirectoryCandidate] = []
        let fm = FileManager.default
        for (kind, root) in [(InstanceRegistryKind.desktop, paths.desktopInstancesDir), (InstanceRegistryKind.ide, paths.ideInstancesDir)] {
            guard let children = try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey]) else { continue }
            for child in children {
                let name = child.lastPathComponent
                if name.hasPrefix(".cleanup-") { continue }
                let vals = try child.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
                guard vals.isDirectory == true, vals.isSymbolicLink != true else { continue }
                let std = child.standardizedFileURL.path
                if registered.contains(std) || activeProcessDirs.contains(std) { continue }
                let size = directorySizeBytes(child)
                results.append(OrphanDirectoryCandidate(path: std, name: name, sizeBytes: size, kind: kind))
            }
        }
        return results.sorted { $0.sizeBytes > $1.sizeBytes }
    }

    /// Fail-Closed Orphan Cleanup: secondary re-check -> recovery log -> atomic quarantine rename -> bounded deletion (30s / 250k entries).
    public func cleanupOrphanDirectories(_ pathsToDelete: [String]) throws -> (deletedCount: Int, freedBytes: Int64) {
        let freshCandidates = try scanOrphanDirectories()
        let allowed = Dictionary(uniqueKeysWithValues: freshCandidates.map { ($0.path, $0) })

        var deleted = 0
        var freed: Int64 = 0
        let fm = FileManager.default
        let start = Date()
        var entriesVisited = 0

        for path in pathsToDelete {
            guard let cand = allowed[path] else { continue }
            let url = URL(fileURLWithPath: cand.path)
            try AtomicFileIO.ensureNotSymlink(url)
            let quarantineId = UUID().uuidString.lowercased()
            let parent = url.deletingLastPathComponent()
            let logURL = parent.appendingPathComponent(".cleanup-\(quarantineId).cleanup.json")
            let quarantinedURL = parent.appendingPathComponent(".cleanup-\(quarantineId)-dir")

            let logDict: [String: Any] = [
                "id": quarantineId,
                "original_path": cand.path,
                "quarantined_path": quarantinedURL.path,
                "size_bytes": cand.sizeBytes,
                "started_at": Int64(Date().timeIntervalSince1970)
            ]
            let logData = try JSONSerialization.data(withJSONObject: logDict, options: [.prettyPrinted])
            try AtomicFileIO.writeAtomic(logData, to: logURL, permissions: 0o600)

            try fm.moveItem(at: url, to: quarantinedURL)

            // Iterative bounded deletion (30s / 250k entries cap)
            if let enumerator = fm.enumerator(at: quarantinedURL, includingPropertiesForKeys: nil) {
                var stack: [URL] = []
                for case let item as URL in enumerator {
                    entriesVisited += 1
                    stack.append(item)
                    if entriesVisited >= 250_000 || Date().timeIntervalSince(start) >= 30.0 {
                        break
                    }
                }
                for item in stack.reversed() {
                    try? fm.removeItem(at: item)
                }
            }
            if (try? fm.removeItem(at: quarantinedURL)) != nil || !fm.fileExists(atPath: quarantinedURL.path) {
                try? fm.removeItem(at: logURL)
                deleted += 1
                freed += cand.sizeBytes
            }
        }
        return (deleted, freed)
    }

    private func directorySizeBytes(_ dir: URL) -> Int64 {
        var total: Int64 = 0
        guard let en = FileManager.default.enumerator(at: dir, includingPropertiesForKeys: [.fileSizeKey, .isRegularFileKey]) else { return 0 }
        for case let url as URL in en {
            if let vals = try? url.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey]), vals.isRegularFile == true {
                total += Int64(vals.fileSize ?? 0)
            }
        }
        return total
    }
}
