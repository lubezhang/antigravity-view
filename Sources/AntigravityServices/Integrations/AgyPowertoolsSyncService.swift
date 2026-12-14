import AntigravityCore
import CryptoKit
import Foundation

public struct AgyPowertoolsSyncReport: Sendable, Equatable {
    public let accountsJsonUpdated: Bool
    public let appStorageUpdated: Bool
    public let activePowertoolsId: String?

    public init(accountsJsonUpdated: Bool, appStorageUpdated: Bool, activePowertoolsId: String?) {
        self.accountsJsonUpdated = accountsJsonUpdated
        self.appStorageUpdated = appStorageUpdated
        self.activePowertoolsId = activePowertoolsId
    }
}

/// 同步更新 `WhiteBr1ck/agy-powertools` 插件的当前生效账号配置：
/// 1. `~/.gemini/antigravity/plugin_data/agy-powertools/accounts.json`（`activeId`、`pendingSwitch`、目标账号指纹与配额组）
/// 2. `~/Library/Application Support/Antigravity/app_storage.json`（`agy.onboarding.lastLoginUsername` 与 `agy.onboarding.lastLoginIsGcpTos`）
///
/// 仅在目标目录/文件已存在时原地无损原子更新，保留插件原有全部自定义字段与账号备注/别名/头像。
public enum AgyPowertoolsSyncService {
    public static var defaultPluginDataDir: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".gemini/antigravity/plugin_data/agy-powertools", isDirectory: true)
    }

    public static var defaultAppStorageURL: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Antigravity/app_storage.json")
    }

    /// 计算与 `agy-powertools/lib/credential-vault.mjs` `shortHash()` 一致的 12 位大写 SHA-256 指纹。
    public static func credentialShortHash(_ rawValue: String) -> String {
        let trimmed = rawValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        let digest = SHA256.hash(data: Data(trimmed.utf8))
        return digest.map { String(format: "%02X", $0) }.joined().prefix(12).uppercased()
    }

    /// 计算与 `agy-powertools/lib/credential-vault.mjs` `hashSecretLower()` 一致的 12 位小写 SHA-256 指纹。
    public static func refreshTokenShortHash(_ refreshToken: String) -> String {
        let trimmed = refreshToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        let digest = SHA256.hash(data: Data(trimmed.utf8))
        return digest.map { String(format: "%02x", $0) }.joined().prefix(12).lowercased()
    }

    /// 切号完成后同步更新 `agy-powertools` 当前生效账号配置及桌面端 onboarding 用户名记录。
    @discardableResult
    public static func syncActiveAccount(
        account: Account,
        encodedKeychainValue: String? = nil,
        pluginDataDir: URL = defaultPluginDataDir,
        appStorageURL: URL = defaultAppStorageURL,
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)
    ) throws -> AgyPowertoolsSyncReport {
        let appStorageUpdated = try syncAppStorageIfPresent(account: account, appStorageURL: appStorageURL)
        let activeId = try syncAccountsJsonIfInstalled(
            account: account,
            encodedKeychainValue: encodedKeychainValue,
            pluginDataDir: pluginDataDir,
            nowMs: nowMs
        )
        return AgyPowertoolsSyncReport(
            accountsJsonUpdated: activeId != nil,
            appStorageUpdated: appStorageUpdated,
            activePowertoolsId: activeId
        )
    }

    // MARK: - app_storage.json

    private static func syncAppStorageIfPresent(account: Account, appStorageURL: URL) throws -> Bool {
        let fm = FileManager.default
        var isDir: ObjCBool = false
        guard fm.fileExists(atPath: appStorageURL.path, isDirectory: &isDir), !isDir.boolValue else {
            return false
        }
        let rawData = try Data(contentsOf: appStorageURL)
        let cleaned = stripUtf8Bom(rawData)
        guard var obj = (try JSONSerialization.jsonObject(with: cleaned)) as? [String: Any] else {
            return false
        }
        let cleanEmail = account.email.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanEmail.isEmpty else { return false }

        obj["agy.onboarding.lastLoginUsername"] = cleanEmail
        obj["agy.onboarding.lastLoginIsGcpTos"] = account.token.isGcpTos ? "true" : "false"

        let outData = try JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys])
        let existingPerms = (try? fm.attributesOfItem(atPath: appStorageURL.path)[.posixPermissions] as? NSNumber)?.uint16Value ?? 0o600
        try AtomicFileIO.writeAtomic(outData, to: appStorageURL, permissions: mode_t(existingPerms & 0o777), keepBackup: false)
        return true
    }

    // MARK: - agy-powertools/accounts.json

    private static func syncAccountsJsonIfInstalled(
        account: Account,
        encodedKeychainValue: String?,
        pluginDataDir: URL,
        nowMs: Int64
    ) throws -> String? {
        let fm = FileManager.default
        let accountsFileURL = pluginDataDir.appendingPathComponent("accounts.json")
        var dirIsDir: ObjCBool = false
        let dirExists = fm.fileExists(atPath: pluginDataDir.path, isDirectory: &dirIsDir) && dirIsDir.boolValue
        let fileExists = fm.fileExists(atPath: accountsFileURL.path)
        guard dirExists || fileExists else {
            return nil
        }

        let cleanEmail = account.email.trimmingCharacters(in: .whitespacesAndNewlines)
        let normEmail = cleanEmail.lowercased()
        guard !normEmail.isEmpty else { return nil }

        var root: [String: Any]
        if fileExists,
           let data = try? Data(contentsOf: accountsFileURL),
           let parsed = (try? JSONSerialization.jsonObject(with: stripUtf8Bom(data))) as? [String: Any] {
            root = parsed
        } else {
            root = [
                "version": 2,
                "activeId": "",
                "recoverySlot": NSNull(),
                "pendingAlias": "",
                "pendingSwitch": NSNull(),
                "lastAutoSwitchAtMs": 0,
                "accounts": []
            ]
        }

        var accounts = (root["accounts"] as? [[String: Any]]) ?? []
        let credHash = encodedKeychainValue.map(credentialShortHash) ?? ""
        let refreshHash = refreshTokenShortHash(account.token.refreshToken)
        let mappedGroups = buildPowertoolsGroups(from: account.quota)
        let mappedTier = buildPowertoolsTier(from: account.quota?.subscriptionTier)
        let currentActiveId = (root["activeId"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

        // 找到当前生效账号所在槽位（优先匹配 activeId；若未命中但列表非空则替换第 0 条），原地替换而非追加新条目
        let activeSlotIndex: Int? = {
            if !currentActiveId.isEmpty,
               let idx = accounts.firstIndex(where: { (($0["id"] as? String) ?? "") == currentActiveId }) {
                return idx
            }
            return accounts.isEmpty ? nil : 0
        }()

        // 若列表中已有与目标邮箱一致的条目，提取其可保留元数据（别名/备注/头像/套餐富化等）
        let sameEmailIndex = accounts.firstIndex { entry in
            let email = (entry["email"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
            return email == normEmail
        }
        let sameEmailEntry: [String: Any]? = sameEmailIndex.map { accounts[$0] }

        let targetId: String
        let replacementEntry: [String: Any]

        if var existingSameEmail = sameEmailEntry {
            let existingId = (existingSameEmail["id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            targetId = existingId.isEmpty ? "acct-\(UUID().uuidString.prefix(8).lowercased())" : existingId
            existingSameEmail["id"] = targetId
            existingSameEmail["email"] = cleanEmail
            if let name = account.name?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty {
                existingSameEmail["name"] = name
            } else if ((existingSameEmail["name"] as? String) ?? "").isEmpty {
                existingSameEmail["name"] = cleanEmail.split(separator: "@").first.map(String.init) ?? cleanEmail
            }
            if let mappedTier {
                existingSameEmail["tier"] = mergeTier(existing: existingSameEmail["tier"] as? [String: Any], incoming: mappedTier)
            }
            if !mappedGroups.isEmpty {
                existingSameEmail["groups"] = mappedGroups
                existingSameEmail["syncedAtMs"] = nowMs
                existingSameEmail["quotaObservedAtMs"] = nowMs
            }
            existingSameEmail["disabled"] = false
            existingSameEmail["hasCredential"] = true
            if !credHash.isEmpty { existingSameEmail["credHash"] = credHash }
            if !refreshHash.isEmpty { existingSameEmail["refreshHash"] = refreshHash }
            existingSameEmail["invalidCredHash"] = ""
            existingSameEmail["invalidRefreshHash"] = ""
            existingSameEmail["quarantined"] = false
            existingSameEmail["onboardingAccepted"] = true
            existingSameEmail["isGcpTos"] = account.token.isGcpTos
            existingSameEmail["lastUsedAtMs"] = nowMs
            replacementEntry = existingSameEmail
        } else {
            // 切换到不同邮箱：生成新 id（避免复用旧账号在 agy-powertools-account Keychain 里的旧邮箱槽位）并构造全新条目
            targetId = "acct-\(UUID().uuidString.prefix(8).lowercased())"
            let displayName = account.name?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                ? account.name!.trimmingCharacters(in: .whitespacesAndNewlines)
                : (cleanEmail.split(separator: "@").first.map(String.init) ?? cleanEmail)
            var entry: [String: Any] = [
                "id": targetId,
                "email": cleanEmail,
                "name": displayName,
                "alias": "",
                "avatarUrl": "",
                "tier": mappedTier ?? ["id": "", "name": ""],
                "groups": mappedGroups,
                "disabled": false,
                "hasCredential": true,
                "credHash": credHash,
                "refreshHash": refreshHash,
                "invalidCredHash": "",
                "invalidRefreshHash": "",
                "quarantined": false,
                "onboardingAccepted": true,
                "isGcpTos": account.token.isGcpTos,
                "syncedAtMs": mappedGroups.isEmpty ? NSNull() : nowMs,
                "quotaObservedAtMs": mappedGroups.isEmpty ? NSNull() : nowMs,
                "lastUsedAtMs": nowMs
            ]
            if let note = account.notes?.trimmingCharacters(in: .whitespacesAndNewlines), !note.isEmpty {
                entry["note"] = String(note.prefix(80))
            }
            replacementEntry = entry
        }

        if let slotIdx = activeSlotIndex {
            // 原地替换当前生效槽位
            accounts[slotIdx] = replacementEntry
            // 如果列表中其他位置原本有同邮箱条目（避免重复），移除旧副本
            if let dupIdx = sameEmailIndex, dupIdx != slotIdx {
                accounts.remove(at: dupIdx)
            }
        } else {
            accounts = [replacementEntry]
        }

        // 防止其他账号残留与当前目标冲突的凭据指纹导致 agy-powertools 判定 conflictingOwner
        if !credHash.isEmpty || !refreshHash.isEmpty {
            for i in accounts.indices {
                let entryId = (accounts[i]["id"] as? String) ?? ""
                if entryId == targetId { continue }
                let otherCred = (accounts[i]["credHash"] as? String) ?? ""
                let otherRefresh = ((accounts[i]["refreshHash"] as? String) ?? "").lowercased()
                let collides = (!credHash.isEmpty && !otherCred.isEmpty && otherCred.caseInsensitiveCompare(credHash) == .orderedSame)
                    || (!refreshHash.isEmpty && !otherRefresh.isEmpty && otherRefresh == refreshHash)
                if collides {
                    accounts[i]["hasCredential"] = false
                    accounts[i]["credHash"] = ""
                    accounts[i]["refreshHash"] = ""
                }
            }
        }

        root["version"] = 2
        root["activeId"] = targetId
        root["pendingSwitch"] = NSNull()
        if sameEmailIndex != activeSlotIndex {
            // 原生效账号已被替换，清除指向旧槽位的 recoverySlot
            root["recoverySlot"] = NSNull()
        }
        root["accounts"] = accounts

        let outData = try JSONSerialization.data(withJSONObject: root, options: [.prettyPrinted, .sortedKeys])
        try AtomicFileIO.writeAtomic(outData, to: accountsFileURL, permissions: 0o600, keepBackup: false)
        return targetId
    }

    // MARK: - Helpers

    private static func stripUtf8Bom(_ data: Data) -> Data {
        let bom: [UInt8] = [0xEF, 0xBB, 0xBF]
        if data.count >= 3 && Array(data.prefix(3)) == bom {
            return data.dropFirst(3)
        }
        return data
    }

    private static func buildPowertoolsTier(from rawTier: String?) -> [String: Any]? {
        guard let raw = rawTier?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else { return nil }
        let norm = TierNormalizer.normalize(raw)
        let friendlyName: String
        switch norm.tierClass {
        case .ultra: friendlyName = "Google AI Ultra"
        case .pro: friendlyName = norm.isPlus ? "Google AI Plus" : "Google AI Pro"
        case .free: friendlyName = "Free"
        case .unknown: friendlyName = raw
        }
        return [
            "id": raw,
            "name": friendlyName
        ]
    }

    private static func mergeTier(existing: [String: Any]?, incoming: [String: Any]) -> [String: Any] {
        guard let existing else { return incoming }
        let prevId = (existing["id"] as? String) ?? ""
        let nextId = (incoming["id"] as? String) ?? ""
        let prevName = (existing["name"] as? String) ?? ""
        let nextName = (incoming["name"] as? String) ?? ""
        let sameIdentity = (!prevId.isEmpty && !nextId.isEmpty && prevId.caseInsensitiveCompare(nextId) == .orderedSame)
            || (!prevName.isEmpty && !nextName.isEmpty && prevName.caseInsensitiveCompare(nextName) == .orderedSame)
        guard sameIdentity else { return incoming }

        var merged = existing
        if !nextId.isEmpty { merged["id"] = nextId }
        if !nextName.isEmpty { merged["name"] = nextName }
        return merged
    }

    private static func buildPowertoolsGroups(from quota: QuotaData?) -> [[String: Any]] {
        guard let q = quota.map(QuotaProjection.effectiveNow),
              let summaryGroups = q.quotaSummaryGroups,
              !summaryGroups.isEmpty else {
            return []
        }

        return summaryGroups.compactMap { grp in
            guard !grp.windows.isEmpty else { return nil }
            let buckets: [[String: Any]] = grp.windows.map { w in
                let isWeekly = w.period.lowercased().contains("week") || w.id.lowercased().contains("week")
                let frac = max(0.0, min(1.0, Double(w.percentage) / 100.0))
                let resetMs = QuotaProjection.parseRFC3339Ms(w.resetTime)
                return [
                    "bucketId": w.id,
                    "window": isWeekly ? "weekly" : "5h",
                    "remainingFraction": frac,
                    "resetTimeMs": (frac >= 1.0 && resetMs == nil) ? NSNull() : (resetMs.map { $0 as Any } ?? NSNull())
                ]
            }
            return [
                "displayName": grp.name,
                "buckets": buckets
            ]
        }
    }
}
