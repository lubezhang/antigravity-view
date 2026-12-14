import AntigravityCore
import Foundation

/// Atomic `state.vscdb` injector supporting both legacy (<2.0 Desktop / <2.6 IDE) Protobuf injection
/// and IDE >= 2.6 `antigravity.authSync` SafeStorage check + synchronized credential commit.
public enum StateVscdbInjector {
    public static func stateDbURL(forUserDataDir userDataDir: String) -> URL {
        URL(fileURLWithPath: userDataDir, isDirectory: true)
            .appendingPathComponent("User/globalStorage/state.vscdb")
    }

    public static func isInitialized(userDataDir: String) -> Bool {
        let dbURL = stateDbURL(forUserDataDir: userDataDir)
        guard FileManager.default.fileExists(atPath: dbURL.path),
              let ro = try? SQLiteDatabase(url: dbURL, readOnly: true, busyTimeoutMs: 200),
              let rows = try? ro.query("SELECT name FROM sqlite_master WHERE type='table' AND name='ItemTable'", map: { $0.string(0) }) else {
            return false
        }
        return !rows.isEmpty
    }

    /// Wait up to 25s for IDE first-time initialization to create `ItemTable`.
    public static func waitForInitialization(
        userDataDir: String,
        timeoutSeconds: TimeInterval = 25.0,
        onProgress: (@Sendable (Double) -> Void)? = nil
    ) async -> Bool {
        let start = Date()
        while Date().timeIntervalSince(start) < timeoutSeconds {
            if isInitialized(userDataDir: userDataDir) {
                onProgress?(1.0)
                return true
            }
            onProgress?(min(0.95, Date().timeIntervalSince(start) / timeoutSeconds))
            try? await Task.sleep(nanoseconds: 500_000_000)
        }
        return isInitialized(userDataDir: userDataDir)
    }

    /// Inject account credentials into `state.vscdb` inside a `BEGIN IMMEDIATE` transaction.
    /// When `syncCredentialsBeforeCommit` is provided (IDE >= 2.6), it executes before SQLite commit.
    public static func inject(
        account: Account,
        userDataDir: String,
        checkAuthSyncSecret: Bool,
        syncCredentialsBeforeCommit: (() throws -> Void)? = nil
    ) throws {
        let dbURL = stateDbURL(forUserDataDir: userDataDir)
        let db = try SQLiteDatabase(url: dbURL, readOnly: false, busyTimeoutMs: 500)

        // Pre-read authSync secret outside transaction (so Keychain read never holds SQLite lock)
        var authSyncSnapshot: String?
        var shouldDeleteAuthSync = false
        if checkAuthSyncSecret,
           let rows = try? db.query("SELECT value FROM ItemTable WHERE key = ?", bindings: [.text(StateVscdbProto.authSyncSecretKey)], map: { $0.string(0) }),
           let rawSecret = rows.first ?? nil {
            authSyncSnapshot = rawSecret
            shouldDeleteAuthSync = !authSyncMatchesEmail(rawSecret: rawSecret, targetEmail: account.email)
        }

        try db.transaction(immediate: true) { tx in
            try tx.execute("CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)")

            // 1. oauthToken
            let existingOAuth = (try? tx.query("SELECT value FROM ItemTable WHERE key = ?", bindings: [.text(StateVscdbProto.oauthTokenKey)]) { $0.string(0) })?.first ?? nil
            let info = StateVscdbProto.OAuthTokenInfo(
                accessToken: account.token.accessToken,
                tokenType: account.token.tokenType,
                refreshToken: account.token.refreshToken,
                expirySeconds: account.token.expiryTimestamp,
                idToken: account.token.idToken,
                isGcpTos: account.token.isGcpTos
            )
            let updatedOAuth = StateVscdbProto.buildUpdatedOAuthTopicBase64(existingBase64: existingOAuth, info: info)
            try tx.run(
                "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?, ?)",
                bindings: [.text(StateVscdbProto.oauthTokenKey), .text(updatedOAuth)]
            )

            // 2. userStatus (preserve cached status if same email)
            let existingUserStatus = (try? tx.query("SELECT value FROM ItemTable WHERE key = ?", bindings: [.text(StateVscdbProto.userStatusKey)]) { $0.string(0) })?.first ?? nil
            let existingEmail = existingUserStatus.flatMap(StateVscdbProto.extractUserStatusEmail)
            if existingEmail?.caseInsensitiveCompare(account.email) != .orderedSame {
                let minimalStatus = StateVscdbProto.buildUserStatusTopicBase64(email: account.email)
                try tx.run(
                    "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?, ?)",
                    bindings: [.text(StateVscdbProto.userStatusKey), .text(minimalStatus)]
                )
            }

            // 3. enterprisePreferences
            if let projectId = TokenData.sanitizeProjectId(account.token.projectId) {
                let ent = StateVscdbProto.buildEnterprisePreferencesTopicBase64(projectId: projectId)
                try tx.run(
                    "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?, ?)",
                    bindings: [.text(StateVscdbProto.enterprisePreferencesKey), .text(ent)]
                )
            } else {
                try tx.run("DELETE FROM ItemTable WHERE key = ?", bindings: [.text(StateVscdbProto.enterprisePreferencesKey)])
            }

            // 4. antigravityOnboarding
            try tx.run(
                "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?, ?)",
                bindings: [.text(StateVscdbProto.onboardingKey), .text("true")]
            )

            // 5. IDE >= 2.6 authSync cleanup if snapshot unchanged and mismatched
            if checkAuthSyncSecret, shouldDeleteAuthSync, let snapshot = authSyncSnapshot {
                let currentSecret = (try? tx.query("SELECT value FROM ItemTable WHERE key = ?", bindings: [.text(StateVscdbProto.authSyncSecretKey)]) { $0.string(0) })?.first ?? nil
                if currentSecret == snapshot {
                    try tx.run("DELETE FROM ItemTable WHERE key = ?", bindings: [.text(StateVscdbProto.authSyncSecretKey)])
                }
            }

            // 6. Synchronize system Keychain + fallback files before committing SQLite transaction
            if let syncCredentialsBeforeCommit {
                try syncCredentialsBeforeCommit()
            }
        }
    }

    private static func authSyncMatchesEmail(rawSecret: String, targetEmail: String) -> Bool {
        guard let blob = ElectronSafeStorage.decodeStoredBlob(rawSecret) else { return false }
        for cand in ElectronSafeStorage.antigravityIdeCandidates {
            guard let pass = MacOSCredentialService.readKeychainGenericPassword(service: cand.service, account: cand.account),
                  let decrypted = ElectronSafeStorage.decrypt(blob: blob, password: pass),
                  let obj = try? JSONSerialization.jsonObject(with: decrypted) as? [String: Any],
                  let signedIn = obj["signedIn"] as? Bool, signedIn,
                  let email = obj["email"] as? String else {
                continue
            }
            return email.caseInsensitiveCompare(targetEmail) == .orderedSame
        }
        return false
    }
}
