import AntigravityCore
import Foundation

public struct MailPickupOtpResult: Sendable, Equatable {
    public enum ChangeStatus: String, Sendable {
        case initial, changed, unchanged
    }
    public let code: String?
    public let contextSnippet: String
    public let changeStatus: ChangeStatus
    public let fetchedAt: Int64
}

/// Restricted HTTP fetcher for account mail pickup URLs (12s timeout, max 5 redirects, 512KB cap, 6-digit OTP extraction).
public actor MailPickupOtpService {
    private var lastCodeByAccount: [String: String] = [:]

    public init() {}

    public func fetchOtp(accountId: String, urlString: String) async throws -> MailPickupOtpResult {
        guard let url = URL(string: urlString.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https" else {
            throw NSError(domain: "MailPickupOtpService", code: 1, userInfo: [NSLocalizedDescriptionKey: "仅支持 http / https 取件链接"])
        }

        let delegate = MaxRedirectsDelegate(maxRedirects: 5)
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 12
        config.timeoutIntervalForResource = 12
        let session = URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        var req = URLRequest(url: url)
        req.timeoutInterval = 12
        let (data, _) = try await session.data(for: req)
        let capped = data.prefix(512 * 1024)
        let html = String(decoding: capped, as: UTF8.self)
        let cleaned = Self.stripHTML(html)
        let (code, snippet) = Self.extractSixDigitCode(from: cleaned)

        let status: MailPickupOtpResult.ChangeStatus
        if let prev = lastCodeByAccount[accountId] {
            status = (code != nil && code != prev) ? .changed : .unchanged
        } else {
            status = .initial
        }
        if let code {
            lastCodeByAccount[accountId] = code
        }
        return MailPickupOtpResult(
            code: code,
            contextSnippet: snippet,
            changeStatus: status,
            fetchedAt: Int64(Date().timeIntervalSince1970)
        )
    }

    public static func stripHTML(_ html: String) -> String {
        var text = html.replacingOccurrences(of: "<(script|style)[^>]*>[\\s\\S]*?</\\1>", with: " ", options: [.regularExpression, .caseInsensitive])
        text = text.replacingOccurrences(of: "<[^>]+>", with: " ", options: .regularExpression)
        text = text.replacingOccurrences(of: "&nbsp;", with: " ")
        text = text.replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public static func extractSixDigitCode(from text: String) -> (code: String?, snippet: String) {
        guard let regex = try? NSRegularExpression(pattern: "(?<![0-9])([0-9]{6})(?![0-9])") else {
            return (nil, String(text.prefix(160)))
        }
        let ns = text as NSString
        guard let match = regex.firstMatch(in: text, range: NSRange(location: 0, length: ns.length)) else {
            return (nil, String(text.prefix(160)))
        }
        let code = ns.substring(with: match.range(at: 1))
        let start = max(0, match.range.location - 40)
        let end = min(ns.length, match.range.location + match.range.length + 40)
        let snippet = ns.substring(with: NSRange(location: start, length: end - start))
        return (code, snippet)
    }
}

private final class MaxRedirectsDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let maxRedirects: Int
    private var count = 0

    init(maxRedirects: Int) { self.maxRedirects = maxRedirects }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        count += 1
        if count <= maxRedirects, let scheme = request.url?.scheme?.lowercased(), scheme == "http" || scheme == "https" {
            completionHandler(request)
        } else {
            completionHandler(nil)
        }
    }
}

/// Background local client watcher (starts after 10s, polls every 30s; macOS reads only `state.vscdb` so Keychain never prompts).
public actor LocalAutoImportWatcher {
    private let configStore: ConfigStore
    private let importService: AccountImportService
    private let oauthService: GoogleOAuthService
    private let accountStore: AccountStore
    private var baselineToken: String?
    private var baselineEstablished = false
    private var loopTask: Task<Void, Never>?
    private let onImported: (@Sendable (Account) -> Void)?

    public init(
        configStore: ConfigStore,
        importService: AccountImportService,
        oauthService: GoogleOAuthService,
        accountStore: AccountStore,
        onImported: (@Sendable (Account) -> Void)? = nil
    ) {
        self.configStore = configStore
        self.importService = importService
        self.oauthService = oauthService
        self.accountStore = accountStore
        self.onImported = onImported
    }

    public func start() {
        loopTask?.cancel()
        loopTask = Task {
            try? await Task.sleep(nanoseconds: 10_000_000_000)
            while !Task.isCancelled {
                await pollOnce()
                try? await Task.sleep(nanoseconds: 30_000_000_000)
            }
        }
    }

    public func stop() {
        loopTask?.cancel()
        loopTask = nil
    }

    private func pollOnce() async {
        guard configStore.load().autoImportFromLocalEnabled else { return }
        let home = FileManager.default.homeDirectoryForCurrentUser
        let candidates = [
            home.appendingPathComponent("Library/Application Support/Antigravity IDE/User/globalStorage/state.vscdb"),
            home.appendingPathComponent("Library/Application Support/Antigravity/User/globalStorage/state.vscdb")
        ]
        var detected: String?
        for url in candidates {
            if let rt = importService.readRefreshTokenFromStateVscdb(at: url) {
                detected = rt
                break
            }
        }
        guard let rt = detected else { return }
        if !baselineEstablished {
            baselineToken = rt
            baselineEstablished = true
            return
        }
        guard rt != baselineToken else { return }
        baselineToken = rt
        if let acc = try? await oauthService.authenticateFromRefreshToken(rt),
           let saved = try? accountStore.upsertAccount(acc) {
            onImported?(saved)
        }
    }
}
