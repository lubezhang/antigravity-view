import AntigravityCore
import Foundation

public struct SemVer: Comparable, Sendable, Equatable, CustomStringConvertible {
    public let major: Int
    public let minor: Int
    public let patch: Int

    public init(_ major: Int, _ minor: Int, _ patch: Int) {
        self.major = major
        self.minor = minor
        self.patch = patch
    }

    public static func parse(_ raw: String) -> SemVer? {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.lowercased().hasPrefix("agy ") {
            s = String(s.dropFirst(4)).trimmingCharacters(in: .whitespaces)
        }
        if s.lowercased().hasPrefix("v") {
            s = String(s.dropFirst())
        }
        if let cut = s.firstIndex(where: { $0 == "-" || $0 == "+" || $0 == " " || $0 == "\n" }) {
            s = String(s[..<cut])
        }
        let parts = s.split(separator: ".").compactMap { Int($0) }
        guard parts.count >= 2 else { return nil }
        return SemVer(parts[0], parts[1], parts.count >= 3 ? parts[2] : 0)
    }

    public static func < (lhs: SemVer, rhs: SemVer) -> Bool {
        if lhs.major != rhs.major { return lhs.major < rhs.major }
        if lhs.minor != rhs.minor { return lhs.minor < rhs.minor }
        return lhs.patch < rhs.patch
    }

    public var description: String { "\(major).\(minor).\(patch)" }
}

public enum ClientAuthStorageMode: String, Sendable {
    case systemCredential
    case legacyStateDb
}

public struct InstalledClientInfo: Sendable, Equatable {
    public let client: AntigravityLaunchClient
    public let installed: Bool
    public let path: String?
    public let version: String?
    public let semVer: SemVer?
    public let authMode: ClientAuthStorageMode
    public let source: String
}

/// Detects installed Antigravity Desktop (`app.asar` Chromium Pickle priority), Antigravity IDE (`product.json` `ideVersion >= 2.6`),
/// and `agy` CLI (`--version >= 1.5.22` in isolated temp dir).
public enum ClientDetector {
    public static let minAgyCliVersion = SemVer(1, 5, 22)
    public static let desktopSharedCredentialThreshold = SemVer(2, 0, 0)
    public static let ideSharedCredentialThreshold = SemVer(2, 6, 0)

    public static func detectDesktop(configuredPath: String? = nil) -> InstalledClientInfo {
        let appRoot = resolveAppBundle(
            configured: configuredPath,
            defaults: ["/Applications/Antigravity.app", "\(NSHomeDirectory())/Applications/Antigravity.app"]
        )
        guard let root = appRoot else {
            return InstalledClientInfo(client: .antigravity, installed: false, path: nil, version: nil, semVer: nil, authMode: .systemCredential, source: "none")
        }

        // Priority 1: Electron app.asar Chromium Pickle header (avoids stale product.json from 1.x upgrades)
        for asarRel in ["Contents/Resources/app.asar", "resources/app.asar"] {
            let asarURL = root.appendingPathComponent(asarRel)
            if let ver = readAntigravityVersionFromAsar(asarURL) {
                let sv = SemVer.parse(ver)
                let mode: ClientAuthStorageMode = (sv != nil && sv! < desktopSharedCredentialThreshold) ? .legacyStateDb : .systemCredential
                return InstalledClientInfo(client: .antigravity, installed: true, path: root.path, version: ver, semVer: sv, authMode: mode, source: "app.asar")
            }
        }
        // Priority 2: product.json
        if let ver = readProductJSONVersion(appRoot: root, preferIdeVersion: false) {
            let sv = SemVer.parse(ver)
            let mode: ClientAuthStorageMode = (sv != nil && sv! < desktopSharedCredentialThreshold) ? .legacyStateDb : .systemCredential
            return InstalledClientInfo(client: .antigravity, installed: true, path: root.path, version: ver, semVer: sv, authMode: mode, source: "product.json")
        }
        // Priority 3: Info.plist
        if let ver = readInfoPlistVersion(appRoot: root) {
            let sv = SemVer.parse(ver)
            let mode: ClientAuthStorageMode = (sv != nil && sv! < desktopSharedCredentialThreshold) ? .legacyStateDb : .systemCredential
            return InstalledClientInfo(client: .antigravity, installed: true, path: root.path, version: ver, semVer: sv, authMode: mode, source: "Info.plist")
        }
        // Unknown version defaults safely to systemCredential (>= 2.0)
        return InstalledClientInfo(client: .antigravity, installed: true, path: root.path, version: nil, semVer: nil, authMode: .systemCredential, source: "bundle")
    }

    public static func detectIDE(configuredPath: String? = nil) -> InstalledClientInfo {
        let appRoot = resolveAppBundle(
            configured: configuredPath,
            defaults: ["/Applications/Antigravity IDE.app", "\(NSHomeDirectory())/Applications/Antigravity IDE.app"]
        )
        guard let root = appRoot else {
            return InstalledClientInfo(client: .antigravityIDE, installed: false, path: nil, version: nil, semVer: nil, authMode: .legacyStateDb, source: "none")
        }
        if let ver = readProductJSONVersion(appRoot: root, preferIdeVersion: true) {
            let sv = SemVer.parse(ver)
            let mode: ClientAuthStorageMode = (sv != nil && sv! >= ideSharedCredentialThreshold) ? .systemCredential : .legacyStateDb
            return InstalledClientInfo(client: .antigravityIDE, installed: true, path: root.path, version: ver, semVer: sv, authMode: mode, source: "product.json")
        }
        let ver = readInfoPlistVersion(appRoot: root)
        let sv = ver.flatMap(SemVer.parse)
        let mode: ClientAuthStorageMode = (sv != nil && sv! >= ideSharedCredentialThreshold) ? .systemCredential : .legacyStateDb
        return InstalledClientInfo(client: .antigravityIDE, installed: true, path: root.path, version: ver, semVer: sv, authMode: mode, source: "Info.plist")
    }

    public static func resolveAgyExecutablePath(configuredPath: String? = nil) -> String? {
        let fm = FileManager.default
        let home = NSHomeDirectory()
        var candidates: [String] = []
        if let c = configuredPath?.trimmingCharacters(in: .whitespacesAndNewlines), !c.isEmpty {
            candidates.append(NSString(string: c).expandingTildeInPath)
        }
        candidates.append(contentsOf: [
            "\(home)/.local/bin/agy",
            "\(home)/.gemini/bin/agy",
            "/usr/local/bin/agy",
            "/opt/homebrew/bin/agy"
        ])
        for path in candidates where fm.isExecutableFile(atPath: path) {
            return path
        }
        // Fallback PATH lookup
        if let pathEnv = ProcessInfo.processInfo.environment["PATH"] {
            for dir in pathEnv.split(separator: ":") {
                let candidate = "\(dir)/agy"
                if fm.isExecutableFile(atPath: candidate) { return candidate }
            }
        }
        return nil
    }

    public static func detectAgyCLI(configuredPath: String? = nil) -> InstalledClientInfo {
        guard let exe = resolveAgyExecutablePath(configuredPath: configuredPath) else {
            return InstalledClientInfo(client: .cli, installed: false, path: nil, version: nil, semVer: nil, authMode: .systemCredential, source: "none")
        }
        let ver = probeAgyVersion(executablePath: exe)
        let sv = ver.flatMap(SemVer.parse)
        return InstalledClientInfo(client: .cli, installed: true, path: exe, version: ver, semVer: sv, authMode: .systemCredential, source: "cli")
    }

    public static func probeAgyVersion(executablePath: String, timeoutSeconds: TimeInterval = 4.0) -> String? {
        let tmp = DataPaths.darwinUserTempDirectory().appendingPathComponent("agv-ver-\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: tmp) }

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: executablePath)
        proc.arguments = ["--version"]
        proc.currentDirectoryURL = tmp
        var env = ProcessInfo.processInfo.environment
        env["HOME"] = tmp.path
        env["GEMINI_HOME"] = tmp.appendingPathComponent(".gemini").path
        env["AGY_CLI_DISABLE_AUTO_UPDATE"] = "true"
        env["AGY_CLI_NONINTERACTIVE_HEADLESS"] = "1"
        proc.environment = env

        let pipe = Pipe()
        proc.standardOutput = pipe
        proc.standardError = pipe
        proc.standardInput = FileHandle.nullDevice

        do {
            try proc.run()
        } catch {
            return nil
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.05)
        }
        if proc.isRunning {
            proc.terminate()
            return nil
        }
        guard proc.terminationStatus == 0 else { return nil }
        let out = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return out.isEmpty ? nil : out.components(separatedBy: .newlines).first
    }

    /// Zero-dependency Chromium Pickle parser for Electron `app.asar` (`package.json` version extraction).
    public static func readAntigravityVersionFromAsar(_ asarURL: URL) -> String? {
        guard let fh = try? FileHandle(forReadingFrom: asarURL) else { return nil }
        defer { try? fh.close() }

        guard let fileLen = (try? FileManager.default.attributesOfItem(atPath: asarURL.path)[.size] as? NSNumber)?.uint64Value,
              fileLen >= 16 else { return nil }

        guard let head = try? fh.read(upToCount: 16), head.count == 16 else { return nil }
        let w0 = readUInt32LE(head, 0)
        let headerSize = readUInt32LE(head, 4)
        let headerPayloadSize = readUInt32LE(head, 8)
        let jsonSize = readUInt32LE(head, 12)

        guard w0 == 4,
              headerSize <= 4 * 1024 * 1024,
              headerPayloadSize + 4 == headerSize,
              jsonSize + 4 <= headerPayloadSize else {
            return nil
        }
        let dataStart = UInt64(8) + UInt64(headerSize)
        guard dataStart <= fileLen else { return nil }

        guard let headerJSONData = try? fh.read(upToCount: Int(jsonSize)), headerJSONData.count == Int(jsonSize),
              let headerObj = try? JSONSerialization.jsonObject(with: headerJSONData) as? [String: Any],
              let files = headerObj["files"] as? [String: Any],
              let pkg = files["package.json"] as? [String: Any],
              let sizeNum = pkg["size"] as? NSNumber,
              let offsetStr = pkg["offset"] as? String,
              let offset = UInt64(offsetStr) else {
            return nil
        }
        let pkgSize = sizeNum.uint64Value
        guard pkgSize > 0, pkgSize <= 64 * 1024, dataStart + offset + pkgSize <= fileLen else { return nil }

        try? fh.seek(toOffset: dataStart + offset)
        guard let pkgData = try? fh.read(upToCount: Int(pkgSize)), pkgData.count == Int(pkgSize),
              let pkgObj = try? JSONSerialization.jsonObject(with: pkgData) as? [String: Any] else {
            return nil
        }
        let productName = (pkgObj["productName"] as? String ?? pkgObj["name"] as? String ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard productName.caseInsensitiveCompare("Antigravity") == .orderedSame else { return nil }
        let version = (pkgObj["version"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return version.isEmpty ? nil : version
    }

    public static func readProductJSONVersion(appRoot: URL, preferIdeVersion: Bool) -> String? {
        for rel in ["Contents/Resources/app/product.json", "resources/app/product.json", "app/product.json"] {
            let url = appRoot.appendingPathComponent(rel)
            if let data = try? Data(contentsOf: url),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                if preferIdeVersion, let iv = obj["ideVersion"] as? String, !iv.trimmingCharacters(in: .whitespaces).isEmpty {
                    return iv.trimmingCharacters(in: .whitespaces)
                }
                if let v = obj["version"] as? String, !v.trimmingCharacters(in: .whitespaces).isEmpty {
                    return v.trimmingCharacters(in: .whitespaces)
                }
            }
        }
        return nil
    }

    public static func readInfoPlistVersion(appRoot: URL) -> String? {
        let plistURL = appRoot.appendingPathComponent("Contents/Info.plist")
        guard let data = try? Data(contentsOf: plistURL),
              let dict = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else {
            return nil
        }
        if let short = dict["CFBundleShortVersionString"] as? String, !short.isEmpty { return short }
        if let bundle = dict["CFBundleVersion"] as? String, !bundle.isEmpty { return bundle }
        return nil
    }

    public static func resolveExecutableInsideBundle(_ appRoot: URL, isIDE: Bool) -> URL? {
        let plistURL = appRoot.appendingPathComponent("Contents/Info.plist")
        var candidates: [String] = []
        if let data = try? Data(contentsOf: plistURL),
           let dict = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
           let exec = dict["CFBundleExecutable"] as? String, !exec.isEmpty {
            candidates.append(exec)
        }
        candidates.append(contentsOf: isIDE ? ["Electron", "Antigravity IDE"] : ["Antigravity", "Electron"])
        for name in candidates {
            let url = appRoot.appendingPathComponent("Contents/MacOS/\(name)")
            if FileManager.default.isExecutableFile(atPath: url.path) { return url }
        }
        return nil
    }

    private static func resolveAppBundle(configured: String?, defaults: [String]) -> URL? {
        let fm = FileManager.default
        var list: [String] = []
        if let c = configured?.trimmingCharacters(in: .whitespacesAndNewlines), !c.isEmpty {
            list.append(NSString(string: c).expandingTildeInPath)
        }
        list.append(contentsOf: defaults)
        for p in list {
            var url = URL(fileURLWithPath: p)
            if !url.pathExtension.lowercased().elementsEqual("app") {
                // Walk upward to .app if pointed at inner binary
                while url.path != "/" && url.pathExtension.lowercased() != "app" {
                    url = url.deletingLastPathComponent()
                }
            }
            if url.pathExtension.lowercased() == "app" && fm.fileExists(atPath: url.path) {
                return url
            }
        }
        return nil
    }

    private static func readUInt32LE(_ data: Data, _ offset: Int) -> UInt32 {
        UInt32(data[offset])
            | (UInt32(data[offset + 1]) << 8)
            | (UInt32(data[offset + 2]) << 16)
            | (UInt32(data[offset + 3]) << 24)
    }
}
