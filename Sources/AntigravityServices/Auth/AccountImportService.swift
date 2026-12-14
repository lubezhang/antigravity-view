import AntigravityCore
import Foundation

public struct BatchImportReport: Sendable {
    public var importedCount: Int = 0
    public var updatedCount: Int = 0
    public var pendingDraftCount: Int = 0
    public var skippedCount: Int = 0
    public var errors: [String] = []
}

/// Multi-source account importer:
/// 1. Refresh Token
/// 2. Read-only one-click migration from `~/.cockpit_tools` (accounts, groups, group_settings, 2FA vault, quota history, wakeup rules)
/// 3. Legacy `~/.antigravity_tools`
/// 4. Local Desktop / IDE / CLI (`state.vscdb` / `jetski-standalone-oauth-token` / Keychain)
/// 5. Batch text (`----` 3..5 cols, simplified JSON, full Account JSON) & multi-file JSON with `_at_` filename inference
/// 6. VS Code extension `SecretStorage` (`jlcodes.antigravity-cockpit` / `jlcodes99.antigravity-cockpit`)
public final class AccountImportService: Sendable {
    private let accountStore: AccountStore
    private let groupStore: AccountGroupStore
    private let groupSettingsStore: GroupSettingsStore
    private let mfaStore: MfaVaultStore
    private let quotaHistoryStore: QuotaHistoryStore
    private let oauthService: GoogleOAuthService

    public init(
        accountStore: AccountStore,
        groupStore: AccountGroupStore,
        groupSettingsStore: GroupSettingsStore,
        mfaStore: MfaVaultStore,
        quotaHistoryStore: QuotaHistoryStore,
        oauthService: GoogleOAuthService = GoogleOAuthService()
    ) {
        self.accountStore = accountStore
        self.groupStore = groupStore
        self.groupSettingsStore = groupSettingsStore
        self.mfaStore = mfaStore
        self.quotaHistoryStore = quotaHistoryStore
        self.oauthService = oauthService
    }

    /// Strict read-only one-click migration from `~/.cockpit_tools` into `~/.antigravity_view`.
    public func importFromCockpitToolsReadOnly(sourceDir: URL? = DataPaths.resolveCockpitToolsReadOnly()) throws -> BatchImportReport {
        var report = BatchImportReport()
        guard let srcRoot = sourceDir else {
            report.errors.append("未找到 ~/.cockpit_tools 数据目录")
            return report
        }

        let srcPaths = DataPaths(rootDir: srcRoot)
        let srcCrypto = try? SecureAccountCrypto.loadReadOnly(keyURL: srcPaths.masterKeyFile)
        let srcLegacyCrypto = try? SecureAccountCrypto.loadReadOnly(keyURL: srcPaths.legacyTokenKeyFile)

        // 1. Accounts
        let fm = FileManager.default
        if let files = try? fm.contentsOfDirectory(at: srcPaths.accountsDir, includingPropertiesForKeys: nil) {
            for file in files where file.pathExtension == "json" {
                do {
                    let raw = try Data(contentsOf: file)
                    let plaintext: Data
                    if let c = srcCrypto, let opened = try? c.openPayload(rawData: raw, expectedKind: "antigravity", legacyTokenCrypto: srcLegacyCrypto) {
                        plaintext = opened.plaintext
                    } else {
                        plaintext = raw
                    }
                    let acc = try JSONDecoder().decode(Account.self, from: plaintext)
                    guard !acc.email.isEmpty else { continue }
                    _ = try accountStore.upsertAccount(acc, clearErrorsOnAuthUpdate: false)
                    report.importedCount += 1
                } catch {
                    report.errors.append("\(file.lastPathComponent): \(error.localizedDescription)")
                }
            }
        }

        // 2. Model group_settings.json
        if let data = try? Data(contentsOf: srcPaths.groupSettingsFile),
           let gs = try? JSONDecoder().decode(ModelGroupSettings.self, from: data) {
            try? groupSettingsStore.save(gs)
        }

        // 3. Account groups (read-only SQLite)
        if fm.fileExists(atPath: srcPaths.accountGroupsSQLite.path),
           let roDb = try? SQLiteDatabase(url: srcPaths.accountGroupsSQLite, readOnly: true, busyTimeoutMs: 200) {
            let groupRows = (try? roDb.query(
                "SELECT position, group_id, metadata, sort_order FROM account_groups WHERE scope = 'account_groups.json' AND source = 0 ORDER BY sort_order ASC, position ASC"
            ) { (pos: $0.int(0), id: $0.string(1) ?? "", meta: $0.string(2) ?? "{}", sortOrder: $0.int(3)) }) ?? []
            var importedGroups: [AccountGroup] = []
            for g in groupRows {
                let members = (try? roDb.query(
                    "SELECT account_key FROM group_members WHERE scope = 'account_groups.json' AND source = 0 AND position = ? ORDER BY member_position ASC",
                    bindings: [.int(Int64(g.pos))]
                ) { $0.string(0) ?? "" }.filter { !$0.isEmpty }) ?? []
                var name = g.id
                if let dict = try? JSONSerialization.jsonObject(with: Data(g.meta.utf8)) as? [String: Any],
                   let n = dict["name"] as? String {
                    name = n
                }
                importedGroups.append(AccountGroup(id: g.id, name: name, sortOrder: g.sortOrder, accountIds: members))
            }
            if !importedGroups.isEmpty {
                let (rev, existing) = (try? groupStore.load()) ?? (0, [])
                var merged = existing
                let existingIds = Set(existing.map(\.id))
                for g in importedGroups where !existingIds.contains(g.id) {
                    merged.append(g)
                }
                _ = try? groupStore.save(groups: merged, expectedRevision: rev)
            }
        }

        // 4. 2FA Vault (read-only SQLite + LocalVaultCipher decrypt)
        if let srcCrypto, fm.fileExists(atPath: srcPaths.mfaVaultSQLite.path),
           let roMfa = try? SQLiteDatabase(url: srcPaths.mfaVaultSQLite, readOnly: true, busyTimeoutMs: 200) {
            let srcVaultCipher = LocalVaultCipher(crypto: srcCrypto)
            let rows = (try? roMfa.query("SELECT ciphertext FROM vault_records WHERE list = 1 AND removed = 0") { $0.string(0) }) ?? []
            for ct in rows.compactMap({ $0 }) {
                if let entry = try? srcVaultCipher.open(MfaVaultEntry.self, ciphertextJSON: ct, kind: MfaVaultStore.savedKind) {
                    try? mfaStore.upsert(entry, isHistory: false)
                }
            }
        }

        // 5. Quota history observations (read-only SQLite)
        if fm.fileExists(atPath: srcPaths.quotaHistorySQLite.path),
           let roHist = try? SQLiteDatabase(url: srcPaths.quotaHistorySQLite, readOnly: true, busyTimeoutMs: 200) {
            let obs = (try? roHist.query(
                "SELECT platform, account_id, account_created_at, metric, label, observed_at, remaining, reset_at FROM quota_observations WHERE platform = 'antigravity' ORDER BY observed_at DESC LIMIT 50000"
            ) { row in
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
            }) ?? []
            if !obs.isEmpty {
                try? quotaHistoryStore.insertBatch(obs)
            }
        }

        // 6. Current account pointer
        if let curData = try? Data(contentsOf: srcPaths.currentAccountFile),
           let ptr = try? JSONDecoder().decode(CurrentAccountPointer.self, from: curData),
           let cid = ptr.accountId {
            try? accountStore.setCurrentAccount(id: cid)
        }

        return report
    }

    /// Import from legacy `~/.antigravity_tools/`.
    public func importFromLegacyAntigravityTools(sourceDir: URL? = DataPaths.resolveLegacyAntigravityToolsDir()) throws -> BatchImportReport {
        var report = BatchImportReport()
        guard let dir = sourceDir else {
            report.errors.append("未找到 ~/.antigravity_tools 目录")
            return report
        }
        let accDir = dir.appendingPathComponent("accounts", isDirectory: true)
        guard let files = try? FileManager.default.contentsOfDirectory(at: accDir, includingPropertiesForKeys: nil) else {
            return report
        }
        for file in files where file.pathExtension == "json" {
            if let data = try? Data(contentsOf: file),
               let acc = try? JSONDecoder().decode(Account.self, from: data),
               !acc.email.isEmpty {
                _ = try? accountStore.upsertAccount(acc, clearErrorsOnAuthUpdate: false)
                report.importedCount += 1
            }
        }
        return report
    }

    /// Parse & import text containing either:
    /// 1. Full Account JSON / array
    /// 2. Simplified JSON object / array (camelCase or snake_case aliases)
    /// 3. `----` delimited lines (3..5 columns: email, password, auxEmail/2FA/1//Token/mailUrl)
    public func importFromText(
        _ text: String,
        fallbackFilename: String? = nil,
        progress: (@Sendable (Int, Int, String) -> Void)? = nil
    ) async -> BatchImportReport {
        var report = BatchImportReport()
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return report }

        if trimmed.hasPrefix("{") || trimmed.hasPrefix("[") {
            let data = Data(trimmed.utf8)
            // Try full Account array/single
            if let arr = try? JSONDecoder().decode([Account].self, from: data), !arr.isEmpty {
                for (i, acc) in arr.enumerated() {
                    progress?(i + 1, arr.count, acc.email)
                    if (try? accountStore.upsertAccount(acc, clearErrorsOnAuthUpdate: false)) != nil {
                        report.importedCount += 1
                    }
                }
                return report
            }
            if let single = try? JSONDecoder().decode(Account.self, from: data), !single.email.isEmpty {
                progress?(1, 1, single.email)
                if (try? accountStore.upsertAccount(single, clearErrorsOnAuthUpdate: false)) != nil {
                    report.importedCount += 1
                }
                return report
            }
            // Simplified JSON array/object
            if let rawObj = try? JSONSerialization.jsonObject(with: data) {
                let dicts: [[String: Any]]
                if let arr = rawObj as? [[String: Any]] { dicts = arr }
                else if let one = rawObj as? [String: Any] { dicts = [one] }
                else { dicts = [] }

                for (i, d) in dicts.enumerated() {
                    let rt = (d["refresh_token"] as? String ?? d["refreshToken"] as? String ?? (d["token"] as? [String: Any])?["refresh_token"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    var email = (d["email"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    if email.isEmpty, let fn = fallbackFilename {
                        email = Self.inferEmailFromFilename(fn) ?? ""
                    }
                    progress?(i + 1, dicts.count, email.isEmpty ? "item \(i + 1)" : email)

                    if !rt.isEmpty {
                        do {
                            var acc = try await oauthService.authenticateFromRefreshToken(rt)
                            applyExtraFields(from: d, to: &acc)
                            _ = try accountStore.upsertAccount(acc)
                            report.importedCount += 1
                        } catch {
                            if !email.isEmpty {
                                var draft = Account(email: email, pendingOAuth: true, token: TokenData(refreshToken: rt, email: email))
                                applyExtraFields(from: d, to: &draft)
                                _ = try? accountStore.upsertAccount(draft, clearErrorsOnAuthUpdate: false)
                                report.pendingDraftCount += 1
                            } else {
                                report.errors.append("Row \(i + 1): \(error.localizedDescription)")
                            }
                        }
                    } else if !email.isEmpty {
                        var draft = Account(email: email, pendingOAuth: true)
                        applyExtraFields(from: d, to: &draft)
                        _ = try? accountStore.upsertAccount(draft, clearErrorsOnAuthUpdate: false)
                        report.pendingDraftCount += 1
                    } else {
                        report.skippedCount += 1
                    }
                }
                return report
            }
        }

        // Line-based `----` or raw refresh_token lines
        let lines = trimmed.components(separatedBy: .newlines).map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        for (i, line) in lines.enumerated() {
            if line.contains("----") {
                let cols = line.components(separatedBy: "----").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                guard cols.count >= 2, cols[0].contains("@") else {
                    report.skippedCount += 1
                    continue
                }
                let email = cols[0]
                progress?(i + 1, lines.count, email)
                var password: String?
                var auxEmail: String?
                var totp: String?
                var refreshToken: String?
                var mailUrl: String?

                for col in cols.dropFirst() where !col.isEmpty {
                    if col.hasPrefix("1//") {
                        refreshToken = col
                    } else if col.lowercased().hasPrefix("http://") || col.lowercased().hasPrefix("https://") {
                        mailUrl = col
                    } else if col.contains("@") && auxEmail == nil {
                        auxEmail = col
                    } else if password == nil {
                        password = col
                    } else if totp == nil {
                        totp = col
                    }
                }

                if let rt = refreshToken {
                    do {
                        var acc = try await oauthService.authenticateFromRefreshToken(rt)
                        acc.accountPassword = password
                        acc.auxEmail = auxEmail
                        acc.twoFactorSecret = totp
                        acc.mailUrl = mailUrl
                        _ = try accountStore.upsertAccount(acc)
                        report.importedCount += 1
                        continue
                    } catch {
                        // Degrade gracefully to pending_oauth draft card
                        report.errors.append("\(email): Token 刷新失败，已降级保存为待授权资料卡")
                    }
                }
                let draft = Account(
                    email: email,
                    twoFactorSecret: totp,
                    accountPassword: password,
                    mailUrl: mailUrl,
                    auxEmail: auxEmail,
                    pendingOAuth: true
                )
                _ = try? accountStore.upsertAccount(draft, clearErrorsOnAuthUpdate: false)
                report.pendingDraftCount += 1
            } else if line.hasPrefix("1//") {
                progress?(i + 1, lines.count, "Refresh Token #\(i + 1)")
                do {
                    let acc = try await oauthService.authenticateFromRefreshToken(line)
                    _ = try accountStore.upsertAccount(acc)
                    report.importedCount += 1
                } catch {
                    report.errors.append("Line \(i + 1): \(error.localizedDescription)")
                }
            } else {
                report.skippedCount += 1
            }
        }
        return report
    }

    public func importFromFiles(
        _ urls: [URL],
        progress: (@Sendable (Int, Int, String) -> Void)? = nil
    ) async -> BatchImportReport {
        var combined = BatchImportReport()
        for (i, url) in urls.enumerated() {
            progress?(i + 1, urls.count, url.lastPathComponent)
            guard let text = try? String(contentsOf: url, encoding: .utf8) else {
                combined.errors.append("\(url.lastPathComponent): 无法读取文件")
                continue
            }
            let sub = await importFromText(text, fallbackFilename: url.lastPathComponent)
            combined.importedCount += sub.importedCount
            combined.updatedCount += sub.updatedCount
            combined.pendingDraftCount += sub.pendingDraftCount
            combined.skippedCount += sub.skippedCount
            combined.errors.append(contentsOf: sub.errors)
        }
        return combined
    }

    /// Read refresh_token from a local `state.vscdb` (safe for background watcher on macOS: never touches Keychain).
    public func readRefreshTokenFromStateVscdb(at dbURL: URL) -> String? {
        guard FileManager.default.fileExists(atPath: dbURL.path),
              let roDb = try? SQLiteDatabase(url: dbURL, readOnly: true, busyTimeoutMs: 200),
              let rows = try? roDb.query(
                "SELECT value FROM ItemTable WHERE key = ?",
                bindings: [.text(StateVscdbProto.oauthTokenKey)]
              ) { $0.string(0) },
              let base64 = rows.first ?? nil,
              let info = StateVscdbProto.extractOAuthTokenInfo(fromTopicBase64: base64),
              !info.refreshToken.isEmpty else {
            return nil
        }
        return info.refreshToken
    }

    /// Read refresh_token from `~/.gemini/jetski-standalone-oauth-token` or `~/.gemini/antigravity-cli/antigravity-oauth-token`.
    public func readRefreshTokenFromFallbackFile(at url: URL) -> String? {
        guard let data = try? Data(contentsOf: url),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let tok = dict["token"] as? [String: Any],
              let rt = tok["refresh_token"] as? String, !rt.isEmpty else {
            return nil
        }
        return rt
    }

    public static func inferEmailFromFilename(_ filename: String) -> String? {
        let stem = URL(fileURLWithPath: filename).deletingPathExtension().lastPathComponent
        let candidate = stem.replacingOccurrences(of: "_at_", with: "@")
        return candidate.contains("@") ? candidate : nil
    }

    private func applyExtraFields(from dict: [String: Any], to account: inout Account) {
        if let n = dict["notes"] as? String { account.notes = String(n.prefix(200)) }
        if let t = dict["two_factor_secret"] as? String ?? dict["twoFactorSecret"] as? String ?? dict["totp"] as? String {
            account.twoFactorSecret = t
        }
        if let p = dict["account_password"] as? String ?? dict["password"] as? String { account.accountPassword = p }
        if let ph = dict["phone_number"] as? String ?? dict["phone"] as? String { account.phoneNumber = ph }
        if let mu = dict["mail_url"] as? String ?? dict["mailUrl"] as? String { account.mailUrl = mu }
        if let aux = dict["aux_email"] as? String ?? dict["auxEmail"] as? String { account.auxEmail = aux }
        if let tags = dict["tags"] as? [String] { account.tags = Account.normalizeTags(tags) }
    }
}
