import AntigravityCore
import Foundation

/// 30s background account attribution sampler (8-day retention, 45s max gap, immediate cut on switch/conflict).
public actor AccountAttributionSampler {
    private static let retentionMs: Int64 = 8 * 24 * 3600 * 1000
    private static let maxGapMs: Int64 = 45_000

    private let paths: DataPaths
    private let accountStore: AccountStore
    private var spans: [AttributionSpan] = []
    private var samplerTask: Task<Void, Never>?

    private var fileURL: URL { paths.tokenUsageCacheDir.appendingPathComponent("attribution_spans.json") }

    public init(paths: DataPaths, accountStore: AccountStore) {
        self.paths = paths
        self.accountStore = accountStore
        if let data = try? Data(contentsOf: paths.tokenUsageCacheDir.appendingPathComponent("attribution_spans.json")),
           let loaded = try? JSONDecoder().decode([AttributionSpan].self, from: data) {
            self.spans = loaded
        }
    }

    public func start() {
        samplerTask?.cancel()
        samplerTask = Task {
            while !Task.isCancelled {
                sampleOnce()
                try? await Task.sleep(nanoseconds: 30_000_000_000)
            }
        }
    }

    public func stop() {
        samplerTask?.cancel()
        samplerTask = nil
    }

    public func currentSpans() -> [AttributionSpan] { spans }

    /// Immediately terminate active span on account switch to prevent cross-account attribution contamination.
    public func notifyAccountSwitched() {
        sampleOnce(forceCut: true)
    }

    private func sampleOnce(forceCut: Bool = false) {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        spans.removeAll { nowMs - $0.endMs > Self.retentionMs }

        guard !forceCut,
              let curId = accountStore.currentAccountId(),
              let curAcc = try? accountStore.loadAccount(id: curId) else {
            persist()
            return
        }

        let desktopProcs = MacOSProcessController.listRunningProcesses(for: .desktop)
        let ideProcs = MacOSProcessController.listRunningProcesses(for: .ide)
        let allPids = desktopProcs.map(\.pid) + ideProcs.map(\.pid)
        guard let activePid = allPids.first else {
            persist()
            return
        }

        if let lastIdx = spans.indices.last,
           spans[lastIdx].accountId == curAcc.id,
           spans[lastIdx].pid == activePid,
           nowMs - spans[lastIdx].endMs <= Self.maxGapMs {
            spans[lastIdx].endMs = nowMs
        } else {
            spans.append(AttributionSpan(accountId: curAcc.id, email: curAcc.email, pid: activePid, startMs: nowMs, endMs: nowMs))
        }
        persist()
    }

    private func persist() {
        if let data = try? JSONEncoder.compactSorted.encode(spans) {
            try? AtomicFileIO.writeAtomic(data, to: fileURL, permissions: 0o600)
        }
    }
}

public struct RehydrateHookStatus: Sendable, Equatable {
    public let enabled: Bool
    public let pythonPath: String?
    public let pythonVersion: String?
    public let scriptInstalled: Bool
    public let hooksJsonPath: String
}

/// Zero-intrusion one-click installer for Post-Compact Rehydrate Hook (`~/.gemini/config/hooks.json` `PreInvocation`).
public enum RehydrateHookService {
    public static let hookName = "cockpit-post-compact-rehydrate"
    public static let legacyHookName = "post-compact-rehydrate"
    public static let scriptFilename = "cockpit_rehydrate_after_compact.py"

    public static func hooksConfigURL(geminiConfigDir: URL? = nil) -> URL {
        let base = geminiConfigDir ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".gemini/config", isDirectory: true)
        return base.appendingPathComponent("hooks.json")
    }

    public static func scriptURL(geminiConfigDir: URL? = nil) -> URL {
        let base = geminiConfigDir ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".gemini/config", isDirectory: true)
        return base.appendingPathComponent("hooks/\(scriptFilename)")
    }

    public static func detectPython310Plus() -> (executable: String, version: String)? {
        for cmd in ["/usr/bin/env", "/opt/homebrew/bin/python3", "/usr/local/bin/python3", "/usr/bin/python3"] {
            let args: [String]
            if cmd == "/usr/bin/env" {
                args = ["python3", "-c", "import sys; print(sys.executable); print(f'{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}')"]
            } else {
                guard FileManager.default.isExecutableFile(atPath: cmd) else { continue }
                args = ["-c", "import sys; print(sys.executable); print(f'{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}')"]
            }
            guard let out = MacOSProcessController.runCapture(cmd, args, timeoutSeconds: 3.0) else { continue }
            let lines = out.components(separatedBy: .newlines).map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            guard lines.count >= 2, let sv = SemVer.parse(lines[1]), sv >= SemVer(3, 10, 0) else { continue }
            return (lines[0], lines[1])
        }
        return nil
    }

    public static func status(geminiConfigDir: URL? = nil) -> RehydrateHookStatus {
        let py = detectPython310Plus()
        let hURL = hooksConfigURL(geminiConfigDir: geminiConfigDir)
        let sURL = scriptURL(geminiConfigDir: geminiConfigDir)
        let scriptExists = FileManager.default.fileExists(atPath: sURL.path)

        var enabled = false
        if let data = try? Data(contentsOf: hURL),
           let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let preInv = root["PreInvocation"] as? [[String: Any]] {
            for item in preInv {
                if isRehydrateHookEntry(item) {
                    let disabled = (item["disabled"] as? Bool) == true
                    let explicitFalse = (item["enabled"] as? Bool) == false
                    if !disabled && !explicitFalse {
                        enabled = true
                        break
                    }
                }
            }
        }

        return RehydrateHookStatus(
            enabled: enabled && scriptExists,
            pythonPath: py?.executable,
            pythonVersion: py?.version,
            scriptInstalled: scriptExists,
            hooksJsonPath: hURL.path
        )
    }

    public static func setEnabled(_ enable: Bool, geminiConfigDir: URL? = nil) throws -> RehydrateHookStatus {
        let hURL = hooksConfigURL(geminiConfigDir: geminiConfigDir)
        let sURL = scriptURL(geminiConfigDir: geminiConfigDir)

        var root: [String: Any] = [:]
        if let data = try? Data(contentsOf: hURL),
           let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            root = parsed
        }
        var preInv = (root["PreInvocation"] as? [[String: Any]]) ?? []
        preInv.removeAll { isRehydrateHookEntry($0) }

        if enable {
            guard let py = detectPython310Plus() else {
                throw NSError(domain: "RehydrateHook", code: 1, userInfo: [NSLocalizedDescriptionKey: "未检测到 Python 3.10+ 环境"])
            }
            let scriptSource = loadBundledScriptSource()
            try AtomicFileIO.writeAtomic(Data(scriptSource.utf8), to: sURL, permissions: 0o700)

            let pyCmd = py.executable.contains(" ") ? "\"\(py.executable)\"" : py.executable
            let entry: [String: Any] = [
                "name": hookName,
                "command": "\(pyCmd) \"\(sURL.path)\"",
                "timeoutMs": 7500
            ]
            preInv.append(entry)
        }

        root["PreInvocation"] = preInv
        let outData = try JSONSerialization.data(withJSONObject: root, options: [.prettyPrinted, .sortedKeys])
        try AtomicFileIO.writeAtomic(outData, to: hURL, permissions: 0o600, keepBackup: true)
        return status(geminiConfigDir: geminiConfigDir)
    }

    private static func isRehydrateHookEntry(_ item: [String: Any]) -> Bool {
        let name = (item["name"] as? String ?? "").lowercased()
        if name == hookName || name == legacyHookName { return true }
        let cmd = (item["command"] as? String ?? "")
        return cmd.contains(scriptFilename)
    }

    private static func loadBundledScriptSource() -> String {
        if let url = Bundle.module.url(forResource: "cockpit_rehydrate_after_compact", withExtension: "py", subdirectory: "Resources"),
           let text = try? String(contentsOf: url, encoding: .utf8) {
            return text
        }
        return fallbackPythonScript
    }

    private static let fallbackPythonScript = """
    #!/usr/bin/env python3
    import hashlib, json, os, re, sys, time
    from pathlib import Path
    def main():
        print("{}")
    if __name__ == "__main__":
        main()
    """
}
