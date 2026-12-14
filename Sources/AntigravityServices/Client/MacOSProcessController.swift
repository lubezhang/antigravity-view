import AntigravityCore
import AppKit
import Darwin
import Foundation

public struct RunningClientProcess: Sendable, Equatable {
    public let pid: Int32
    public let executablePath: String
    public let argv: [String]
    public let userDataDir: String?
    public let preservedDebugArgs: [String]
}

/// macOS process inspector & controller using `ps`, `proc_pidpath`, and `sysctl(KERN_PROCARGS2)` (zero TCC prompts, space-safe argv).
public enum MacOSProcessController {
    private static let helperMarkers: [String] = [
        "--type=", "helper", "plugin", "renderer", "gpu", "crashpad",
        "utility", "audio", "sandbox", "--node-ipc", "--clientprocessid=",
        "/resources/app/extensions/", "\\resources\\app\\extensions\\"
    ]

    public static func defaultUserDataDir(for kind: InstanceRegistryKind) -> String {
        let appSupport = "\(NSHomeDirectory())/Library/Application Support"
        switch kind {
        case .desktop: return "\(appSupport)/Antigravity"
        case .ide: return "\(appSupport)/Antigravity IDE"
        }
    }

    public static func listRunningProcesses(for kind: InstanceRegistryKind) -> [RunningClientProcess] {
        let euid = geteuid()
        guard let output = runCapture("/bin/ps", ["-axww", "-o", "uid=,pid=,command="]) else { return [] }

        let ideMarker = "antigravity ide.app/contents/"
        let desktopMarker = "antigravity.app/contents/macos/"
        var results: [RunningClientProcess] = []

        for line in output.components(separatedBy: .newlines) {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard !trimmed.isEmpty else { continue }
            let parts = trimmed.split(maxSplits: 2, omittingEmptySubsequences: true, whereSeparator: \.isWhitespace)
            guard parts.count == 3,
                  let uid = UInt32(parts[0]), uid == euid,
                  let pid = Int32(parts[1]) else { continue }

            let cmdLine = String(parts[2])
            let lower = cmdLine.lowercased()

            // Exclude unrelated tools / crashpad / helpers
            if lower.contains("antigravity tools.app/contents/") || lower.contains("antigravity view.app/contents/") {
                continue
            }
            if helperMarkers.contains(where: { lower.contains($0) }) { continue }

            switch kind {
            case .ide:
                guard lower.contains(ideMarker) else { continue }
            case .desktop:
                guard lower.contains(desktopMarker) && !lower.contains(ideMarker) else { continue }
            }

            let exePath = executablePath(for: pid) ?? ""
            let argv = readExactArgv(pid: pid) ?? cmdLine.split(separator: " ").map(String.init)
            let userDataDir = extractUserDataDir(from: argv)
            let debugArgs = extractPreservedDebugArgs(from: argv)

            results.append(RunningClientProcess(
                pid: pid,
                executablePath: exePath,
                argv: argv,
                userDataDir: userDataDir,
                preservedDebugArgs: debugArgs
            ))
        }
        return results
    }

    public static func matchingProcesses(kind: InstanceRegistryKind, userDataDir: String?, isDefault: Bool) -> [RunningClientProcess] {
        let all = listRunningProcesses(for: kind)
        let defaultDir = URL(fileURLWithPath: defaultUserDataDir(for: kind)).standardizedFileURL.path
        let targetDir = userDataDir.map { URL(fileURLWithPath: $0).standardizedFileURL.path }

        return all.filter { proc in
            let procDir = proc.userDataDir.map { URL(fileURLWithPath: $0).standardizedFileURL.path }
            if isDefault {
                return procDir == nil || procDir == defaultDir
            }
            guard let targetDir else { return false }
            return procDir == targetDir
        }
    }

    /// 列出指定 `.app` 包下当前用户全部存活进程（含主进程、language_server、Helper、Sidecar 等），排除自身进程。
    public static func listAllBundleProcesses(appBundlePath: String) -> [Int32] {
        let trimmed = appBundlePath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }

        let selfPid = getpid()
        let euid = geteuid()
        guard let output = runCapture("/bin/ps", ["-ax", "-o", "uid=,pid=,comm="]) else { return [] }

        var prefixes = Set<String>()
        let normalized = URL(fileURLWithPath: trimmed).standardizedFileURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        if !normalized.isEmpty {
            prefixes.insert("/\(normalized)/contents/".lowercased())
        }
        let resolved = URL(fileURLWithPath: trimmed).resolvingSymlinksInPath().path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        if !resolved.isEmpty {
            prefixes.insert("/\(resolved)/contents/".lowercased())
        }
        guard !prefixes.isEmpty else { return [] }

        var pids: [Int32] = []
        for line in output.components(separatedBy: .newlines) {
            let clean = line.trimmingCharacters(in: .whitespaces)
            guard !clean.isEmpty else { continue }
            let parts = clean.split(maxSplits: 2, omittingEmptySubsequences: true, whereSeparator: \.isWhitespace)
            guard parts.count == 3,
                  let uid = UInt32(parts[0]), uid == euid,
                  let pid = Int32(parts[1]), pid != selfPid else { continue }

            let cmdLower = String(parts[2]).lowercased()
            let exeLower = (executablePath(for: pid) ?? "").lowercased()
            let matched = prefixes.contains { prefix in
                if !exeLower.isEmpty {
                    return exeLower.hasPrefix(prefix)
                }
                return cmdLower.hasPrefix(prefix)
            }
            if matched {
                pids.append(pid)
            }
        }
        return pids
    }

    /// 彻底关闭指定 `.app` 的全部进程树（主进程 + `language_server` + Helper/Sidecar）：
    /// 1) 先向主进程发优雅退出（`NSRunningApplication.terminate` / `SIGTERM`），等待最多 4s 让客户端与 `language_server` 正常释放锁与状态；
    /// 2) 若仍有残留进程（含孤儿 `language_server`），对其发 `SIGTERM` 等 2s；
    /// 3) 最后对顽固残留发 `SIGKILL` 并轮询确认整个 `.app/Contents/` 下 0 存活进程。
    @discardableResult
    public static func stopAppBundleCompletely(appBundlePath: String, mainPids: [Int32]) -> Bool {
        let initialAll = listAllBundleProcesses(appBundlePath: appBundlePath)
        guard !mainPids.isEmpty || !initialAll.isEmpty else { return true }

        // Phase 1: Graceful quit main processes so Electron & language_server shut down cleanly
        let gracefulTargets = mainPids.isEmpty ? initialAll : mainPids
        for pid in gracefulTargets {
            if let app = NSRunningApplication(processIdentifier: pid) {
                _ = app.terminate()
            } else {
                _ = kill(pid, SIGTERM)
            }
        }
        if waitForBundleProcessesExit(appBundlePath: appBundlePath, timeoutSeconds: 4.0) {
            Thread.sleep(forTimeInterval: 0.25)
            return true
        }

        // Phase 2: SIGTERM any remaining processes inside the bundle (including orphaned language_server)
        let afterGraceful = listAllBundleProcesses(appBundlePath: appBundlePath)
        for pid in afterGraceful where isProcessAlive(pid) {
            _ = kill(pid, SIGTERM)
        }
        if waitForBundleProcessesExit(appBundlePath: appBundlePath, timeoutSeconds: 2.5) {
            Thread.sleep(forTimeInterval: 0.25)
            return true
        }

        // Phase 3: SIGKILL stubborn leftovers and verify 0 writers remain
        let stubborn = listAllBundleProcesses(appBundlePath: appBundlePath)
        for pid in stubborn where isProcessAlive(pid) {
            _ = kill(pid, SIGKILL)
        }
        let clean = waitForBundleProcessesExit(appBundlePath: appBundlePath, timeoutSeconds: 6.0)
        if clean {
            Thread.sleep(forTimeInterval: 0.25)
        }
        return clean
    }

    private static func waitForBundleProcessesExit(appBundlePath: String, timeoutSeconds: TimeInterval) -> Bool {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            if listAllBundleProcesses(appBundlePath: appBundlePath).isEmpty {
                return true
            }
            Thread.sleep(forTimeInterval: 0.12)
        }
        return listAllBundleProcesses(appBundlePath: appBundlePath).isEmpty
    }

    /// Graceful stop (`NSRunningApplication.terminate` / `SIGTERM`, wait 2s), or force kill (`SIGKILL`, wait 20s + 6s retry).
    @discardableResult
    public static func stopProcesses(_ pids: [Int32], forceForRestart: Bool) -> Bool {
        guard !pids.isEmpty else { return true }
        if !forceForRestart {
            for pid in pids {
                if let app = NSRunningApplication(processIdentifier: pid) {
                    _ = app.terminate()
                } else {
                    _ = kill(pid, SIGTERM)
                }
            }
            if waitForExit(pids: pids, timeoutSeconds: 2.0) { return true }
        }

        for pid in pids where isProcessAlive(pid) {
            _ = kill(pid, SIGKILL)
        }
        if waitForExit(pids: pids, timeoutSeconds: 20.0) { return true }

        // Secondary retry for lingering processes
        for pid in pids where isProcessAlive(pid) {
            _ = kill(pid, SIGKILL)
        }
        return waitForExit(pids: pids, timeoutSeconds: 6.0)
    }

    @discardableResult
    public static func focusProcess(pid: Int32) -> Bool {
        guard let app = NSRunningApplication(processIdentifier: pid) else { return false }
        return app.activate(options: [.activateAllWindows])
    }

    /// Launch Desktop or IDE on macOS with sanitized environment, proxy env pairs, and Electron args.
    public static func launchApp(
        appBundlePath: String,
        isIDE: Bool,
        userDataDir: String?,
        isDefaultInstance: Bool,
        extraArgs: [String],
        proxyEnv: [String: String] = [:],
        proxyElectronArgs: [String] = [],
        cdpArgs: [String] = []
    ) throws -> Int32? {
        let appURL = URL(fileURLWithPath: appBundlePath)
        var electronArgs: [String] = []
        if !isDefaultInstance, let dir = userDataDir, !dir.isEmpty {
            electronArgs.append("--user-data-dir=\(dir)")
        }
        electronArgs.append(contentsOf: stripManagedProxyFlags(extraArgs))
        electronArgs.append(contentsOf: proxyElectronArgs)
        electronArgs.append(contentsOf: cdpArgs)

        if isDefaultInstance {
            let kind: InstanceRegistryKind = isIDE ? .ide : .desktop
            // 参考 cockpit-tools macOS 启动策略：先干净执行 `open -a`，若 4s 内未拉起新主进程则回退 `open -n -a`
            let attempts: [(forceNew: Bool, waitSeconds: TimeInterval)] = [
                (false, 4.0),
                (true, 6.0)
            ]
            for attempt in attempts {
                var openArgs: [String] = []
                for (k, v) in proxyEnv.sorted(by: { $0.key < $1.key }) {
                    openArgs.append(contentsOf: ["--env", "\(k)=\(v)"])
                }
                if attempt.forceNew {
                    openArgs.append("-n")
                }
                openArgs.append(contentsOf: ["-a", appURL.path])
                if !electronArgs.isEmpty {
                    openArgs.append("--args")
                    openArgs.append(contentsOf: electronArgs)
                }

                let proc = Process()
                proc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
                proc.arguments = openArgs
                proc.environment = sanitizeMacOSGuiLaunchEnv(ProcessInfo.processInfo.environment, stripJetskiToken: false)
                try proc.run()
                proc.waitUntilExit()

                let deadline = Date().addingTimeInterval(attempt.waitSeconds)
                while Date() < deadline {
                    if let hit = matchingProcesses(kind: kind, userDataDir: userDataDir, isDefault: true).first {
                        _ = focusProcess(pid: hit.pid)
                        return hit.pid
                    }
                    Thread.sleep(forTimeInterval: 0.2)
                }
            }
            return nil
        } else {
            guard let exeURL = ClientDetector.resolveExecutableInsideBundle(appURL, isIDE: isIDE) else {
                throw NSError(domain: "MacOSProcessController", code: 1, userInfo: [NSLocalizedDescriptionKey: "未找到可执行文件: \(appBundlePath)"])
            }
            let proc = Process()
            proc.executableURL = exeURL
            proc.arguments = electronArgs
            var env = sanitizeMacOSGuiLaunchEnv(ProcessInfo.processInfo.environment, stripJetskiToken: true)
            for (k, v) in proxyEnv { env[k] = v }
            proc.environment = env
            proc.standardInput = FileHandle.nullDevice
            proc.standardOutput = FileHandle.nullDevice
            proc.standardError = FileHandle.nullDevice
            try proc.run()
            return proc.processIdentifier
        }
    }

    public static func sanitizeMacOSGuiLaunchEnv(_ base: [String: String], stripJetskiToken: Bool) -> [String: String] {
        var env = base
        env.removeValue(forKey: "__CFBundleIdentifier")
        env.removeValue(forKey: "XPC_SERVICE_NAME")
        env.removeValue(forKey: "NODE_OPTIONS")
        if stripJetskiToken {
            env.removeValue(forKey: "JETSKI_OAUTH_TOKEN")
        }
        return env
    }

    public static func stripManagedProxyFlags(_ args: [String]) -> [String] {
        let managedPrefixes = [
            "--proxy-server", "--proxy-pac-url", "--proxy-bypass-list", "--no-proxy-server", "--proxy-auto-detect"
        ]
        var result: [String] = []
        var skipNext = false
        for arg in args {
            if skipNext {
                skipNext = false
                continue
            }
            let lower = arg.lowercased()
            if managedPrefixes.contains(lower) {
                if lower != "--no-proxy-server" && lower != "--proxy-auto-detect" {
                    skipNext = true
                }
                continue
            }
            if managedPrefixes.contains(where: { lower.hasPrefix($0 + "=") }) {
                continue
            }
            result.append(arg)
        }
        return result
    }

    /// Extract `--user-data-dir` (taking the last occurrence before `--`).
    public static func extractUserDataDir(from argv: [String]) -> String? {
        var found: String?
        var i = 1
        while i < argv.count {
            let arg = argv[i]
            if arg == "--" { break }
            if arg == "--user-data-dir", i + 1 < argv.count, !argv[i + 1].hasPrefix("--") {
                let v = argv[i + 1].trimmingCharacters(in: .whitespacesAndNewlines)
                if !v.isEmpty { found = v }
                i += 2
                continue
            }
            if arg.hasPrefix("--user-data-dir=") {
                let v = String(arg.dropFirst("--user-data-dir=".count)).trimmingCharacters(in: .whitespacesAndNewlines)
                if !v.isEmpty { found = v }
            }
            i += 1
        }
        return found
    }

    /// Preserve user's legitimate loopback `--remote-debugging-*` args while stripping cockpit's auto-injected pair.
    public static func extractPreservedDebugArgs(from argv: [String]) -> [String] {
        var out: [String] = []
        var i = 1
        while i < argv.count {
            let arg = argv[i]
            if arg == "--" { break }
            // Recognize our own temporary adjacent pair and skip it
            if arg == "--remote-debugging-address=127.0.0.1",
               i + 1 < argv.count,
               argv[i + 1].hasPrefix("--remote-debugging-port=") {
                i += 2
                continue
            }
            if arg.hasPrefix("--remote-debugging-port=") || arg.hasPrefix("--remote-debugging-address=") || arg == "--remote-debugging-pipe" {
                out.append(arg)
            } else if (arg == "--remote-debugging-port" || arg == "--remote-debugging-address"), i + 1 < argv.count {
                out.append(arg)
                out.append(argv[i + 1])
                i += 2
                continue
            }
            i += 1
        }
        return out
    }

    /// Exact space-safe `argv` via macOS `sysctl` `KERN_PROCARGS2`.
    public static func readExactArgv(pid: Int32) -> [String]? {
        var mib: [Int32] = [CTL_KERN, KERN_PROCARGS2, pid]
        var size: size_t = 0
        guard sysctl(&mib, 3, nil, &size, nil, 0) == 0, size > MemoryLayout<Int32>.size else { return nil }
        var buf = [UInt8](repeating: 0, count: size)
        guard sysctl(&mib, 3, &buf, &size, nil, 0) == 0 else { return nil }

        let argc = buf.withUnsafeBytes { $0.load(as: Int32.self) }
        guard argc > 0 else { return nil }
        var idx = MemoryLayout<Int32>.size
        // Skip exec_path string
        while idx < size && buf[idx] != 0 { idx += 1 }
        // Skip trailing NUL padding
        while idx < size && buf[idx] == 0 { idx += 1 }

        var args: [String] = []
        args.reserveCapacity(Int(argc))
        while idx < size && args.count < Int(argc) {
            let start = idx
            while idx < size && buf[idx] != 0 { idx += 1 }
            args.append(String(decoding: buf[start..<idx], as: UTF8.self))
            idx += 1
        }
        return args.isEmpty ? nil : args
    }

    public static func executablePath(for pid: Int32) -> String? {
        var buf = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)
        let len = proc_pidpath(pid, &buf, UInt32(buf.count))
        guard len > 0 else { return nil }
        let bytes = buf.prefix(Int(len)).map { UInt8(bitPattern: $0) }
        return String(decoding: bytes, as: UTF8.self)
    }

    public static func isProcessAlive(_ pid: Int32) -> Bool {
        if kill(pid, 0) == 0 { return true }
        return errno == EPERM
    }

    public static func waitForExit(pids: [Int32], timeoutSeconds: TimeInterval) -> Bool {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            if pids.allSatisfy({ !isProcessAlive($0) }) { return true }
            Thread.sleep(forTimeInterval: 0.1)
        }
        return pids.allSatisfy { !isProcessAlive($0) }
    }

    private final class LockedDataBox: @unchecked Sendable {
        private let lock = NSLock()
        private var storage = Data()
        func set(_ data: Data) {
            lock.lock(); storage = data; lock.unlock()
        }
        func get() -> Data {
            lock.lock(); defer { lock.unlock() }; return storage
        }
    }

    public static func runCapture(_ executable: String, _ arguments: [String], timeoutSeconds: TimeInterval = 5.0) -> String? {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: executable)
        proc.arguments = arguments
        let pipe = Pipe()
        proc.standardOutput = pipe
        proc.standardError = FileHandle.nullDevice
        proc.standardInput = FileHandle.nullDevice

        let readHandle = pipe.fileHandleForReading
        let writeHandle = pipe.fileHandleForWriting
        do {
            try proc.run()
        } catch {
            try? readHandle.close()
            try? writeHandle.close()
            return nil
        }
        // 立刻关闭父进程侧写端，让子进程退出后读端收到 EOF
        try? writeHandle.close()

        // 后台线程持续排空 stdout，彻底避免 >64KB 输出填满 POSIX Pipe 缓冲导致死锁
        let box = LockedDataBox()
        let readDone = DispatchSemaphore(value: 0)
        DispatchQueue.global(qos: .userInitiated).async {
            let data = readHandle.readDataToEndOfFile()
            box.set(data)
            readDone.signal()
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.02)
        }
        if proc.isRunning {
            proc.terminate()
            let killDeadline = Date().addingTimeInterval(0.4)
            while proc.isRunning && Date() < killDeadline {
                Thread.sleep(forTimeInterval: 0.02)
            }
            if proc.isRunning {
                kill(proc.processIdentifier, SIGKILL)
            }
            _ = readDone.wait(timeout: .now() + 0.5)
            try? readHandle.close()
            return nil
        }

        _ = readDone.wait(timeout: .now() + 2.0)
        try? readHandle.close()
        return String(decoding: box.get(), as: UTF8.self)
    }
}
