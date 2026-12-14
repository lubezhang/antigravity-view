import AntigravityCore
import Foundation
import Testing

@Suite("AntigravityCore Foundation Tests")
struct AntigravityCoreTests {

    private func makeTempPaths() throws -> DataPaths {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("agv-test-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return DataPaths(rootDir: dir)
    }

    @Test("AES-256-GCM SecureAccountEnvelope & 30-day rotation")
    func testSecureEnvelopeAndRotation() throws {
        let paths = try makeTempPaths()
        defer { try? FileManager.default.removeItem(at: paths.rootDir) }

        let crypto = try SecureAccountCrypto.loadOrCreate(paths: paths)
        let loaded = try SecureAccountCrypto.loadReadOnly(keyURL: paths.masterKeyFile)
        #expect(crypto.masterKeyData == loaded.masterKeyData)

        let payload = Data("{\"hello\":\"antigravity\"}".utf8)
        let oldTs = Int64(Date().timeIntervalSince1970) - (31 * 86400)
        let env = try crypto.seal(plaintext: payload, kind: "antigravity", now: oldTs)
        #expect(env.algorithm == "AES-256-GCM")
        #expect(env.needsRotation())

        let opened = try loaded.open(env, expectedKind: "antigravity")
        #expect(opened == payload)
    }

    @Test("Electron SafeStorage v10 & v11 decrypt round-trip")
    func testElectronSafeStorage() {
        let secret = Data("{\"signedIn\":true,\"email\":\"alice@example.com\"}".utf8)
        let encrypted = ElectronSafeStorage.encryptForTesting(plaintext: secret, password: "mock-keychain-secret", version: "v10", iterations: 1003)!
        let decrypted = ElectronSafeStorage.decrypt(blob: encrypted, password: "mock-keychain-secret")
        #expect(decrypted == secret)

        let v11 = ElectronSafeStorage.encryptForTesting(plaintext: secret, password: "mock-keychain-secret", version: "v11", iterations: 1)!
        #expect(ElectronSafeStorage.decrypt(blob: v11, password: "mock-keychain-secret") == secret)
    }

    @Test("StateVscdb Protobuf preserves unknown sentinels and encodes OAuthTokenInfo")
    func testStateVscdbProtobuf() {
        let existing = StateVscdbProto.encodeTopic([
            .init(sentinelKey: "customKeepKey", innerBase64: "a2VlcA=="),
            .init(sentinelKey: StateVscdbProto.authStateSentinelKey, innerBase64: "cmVtb3Zl")
        ]).base64EncodedString()

        let info = StateVscdbProto.OAuthTokenInfo(
            accessToken: "ya29.test",
            tokenType: "Bearer",
            refreshToken: "1//refresh-test",
            expirySeconds: 1_800_000_000,
            idToken: "eyJ.id.tok",
            isGcpTos: true
        )
        let updated = StateVscdbProto.buildUpdatedOAuthTopicBase64(existingBase64: existing, info: info)
        let entries = StateVscdbProto.decodeTopic(base64String: updated)
        #expect(entries.contains { $0.sentinelKey == "customKeepKey" })
        #expect(!entries.contains { $0.sentinelKey == StateVscdbProto.authStateSentinelKey })

        let extracted = StateVscdbProto.extractOAuthTokenInfo(fromTopicBase64: updated)
        #expect(extracted == info)

        let us = StateVscdbProto.buildUserStatusTopicBase64(email: "dev@example.com")
        #expect(StateVscdbProto.extractUserStatusEmail(fromTopicBase64: us) == "dev@example.com")
    }

    @Test("TokenUsageProto zero double-counting invariant")
    func testTokenUsageZeroDoubleCounting() {
        var usageBytes = Data()
        ProtobufWire.encodeVarintField(1, value: 1427, into: &usageBytes) // model_enum
        ProtobufWire.encodeVarintField(2, value: 1000, into: &usageBytes) // input
        ProtobufWire.encodeVarintField(3, value: 500, into: &usageBytes)  // raw_combined_output
        ProtobufWire.encodeVarintField(4, value: 100, into: &usageBytes)  // cache_write
        ProtobufWire.encodeVarintField(5, value: 2000, into: &usageBytes) // cache_read
        ProtobufWire.encodeVarintField(9, value: 300, into: &usageBytes)  // thinking
        // No f10 -> output = 500 - 300 = 200
        let decoded = TokenUsageProto.decodeUsage(usageBytes)
        #expect(decoded.outputTokens == 200)
        #expect(decoded.thinkingTokens == 300)
        #expect(decoded.totalTokens == 1000 + 200 + 300 + 2000 + 100)
    }

    @Test("AccountStore upsert dedup, pending_oauth promotion, and recycle bin restore")
    func testAccountStoreAndRecycleBin() throws {
        let paths = try makeTempPaths()
        defer { try? FileManager.default.removeItem(at: paths.rootDir) }

        let store = try AccountStore(paths: paths)
        let recycle = RecycleBinStore(paths: paths, crypto: store.crypto, accountStore: store)

        let draft = Account(email: "User@Example.com", twoFactorSecret: "JBSWY3DPEHPK3PXP", pendingOAuth: true)
        let savedDraft = try store.upsertAccount(draft)
        #expect(savedDraft.pendingOAuth == true)

        let authed = Account(
            email: "user@example.com",
            name: "Alice",
            pendingOAuth: false,
            token: TokenData(accessToken: "ya29.abc", refreshToken: "1//real", expiryTimestamp: 1_900_000_000, email: "user@example.com")
        )
        let promoted = try store.upsertAccount(authed)
        #expect(promoted.id == savedDraft.id)
        #expect(promoted.pendingOAuth == false)
        #expect(promoted.twoFactorSecret == "JBSWY3DPEHPK3PXP")

        let meta = try recycle.moveToRecycleBin(accountId: promoted.id)
        #expect((try store.listAccounts(bypassCache: true)).isEmpty)

        let restored = try recycle.restore(recycleId: meta.recycleId)
        #expect(restored.email == "user@example.com")
        #expect(restored.storageGeneration != promoted.storageGeneration)
    }

    @Test("AccountGroupStore optimistic revision conflict & MfaVaultStore checkpoints")
    func testGroupsAndMfaVault() throws {
        let paths = try makeTempPaths()
        defer { try? FileManager.default.removeItem(at: paths.rootDir) }

        let crypto = try SecureAccountCrypto.loadOrCreate(paths: paths)
        let groupStore = try AccountGroupStore(paths: paths)
        let (rev0, _) = try groupStore.load()
        let rev1 = try groupStore.save(groups: [AccountGroup(name: "Pro Pool", accountIds: ["a1"])], expectedRevision: rev0)
        #expect(rev1 == rev0 + 1)

        #expect(throws: AccountGroupStoreError.self) {
            _ = try groupStore.save(groups: [], expectedRevision: rev0)
        }

        let mfa = try MfaVaultStore(paths: paths, crypto: crypto)
        let entry = MfaVaultEntry(label: "alice@example.com", issuer: "Google", secret: "JBSWY3DPEHPK3PXP")
        try mfa.upsert(entry)
        let cp = try mfa.createCheckpoint(note: "test")
        try mfa.remove(entry)
        #expect((try mfa.listEntries()).isEmpty)
        let count = try mfa.restoreCheckpoint(id: cp.id)
        #expect(count == 1)
        #expect((try mfa.listEntries()).count == 1)
    }

    @Test("TierNormalizer exact & regex rules")
    func testTierNormalizer() {
        #expect(TierNormalizer.normalize("G1_ULTRA_LITE_TIER") == .init(tierClass: .ultra, label: "ULTRA 5X"))
        #expect(TierNormalizer.normalize("G1_ULTRA_TIER") == .init(tierClass: .ultra, label: "ULTRA 20X"))
        #expect(TierNormalizer.normalize("Google AI Ultra 5x") == .init(tierClass: .ultra, label: "ULTRA 5X"))
        #expect(TierNormalizer.normalize("g1-pro-tier") == .init(tierClass: .pro, label: "PRO"))
        #expect(TierNormalizer.normalize("standard-tier") == .init(tierClass: .free, label: "FREE"))
    }

    @Test("QuotaProjection weekly gating suppresses expired 5h window")
    func testQuotaProjectionWeeklyGating() {
        let nowMs: Int64 = 1_800_000_000_000
        let pastISO = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: Double(nowMs - 60_000) / 1000.0))
        let futureISO = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: Double(nowMs + 3_600_000) / 1000.0))

        let quota = QuotaData(
            models: [],
            quotaSummaryGroups: [
                QuotaSummaryGroup(id: "gemini", name: "Gemini", models: [], windows: [
                    QuotaSummaryWindow(id: "gemini:5h", period: "5h", percentage: 0, resetTime: pastISO, summaryExhausted: true),
                    QuotaSummaryWindow(id: "gemini:weekly", period: "weekly", percentage: 0, resetTime: futureISO, summaryExhausted: true)
                ])
            ]
        )

        let projected = QuotaProjection.effectiveAt(quota, nowMs: nowMs)
        let h5 = projected.quotaSummaryGroups?.first?.windows.first { $0.id == "gemini:5h" }
        #expect(h5?.percentage == 0)
        #expect(h5?.summaryExhausted == true)

        // When weekly expires too, both restore to 100%
        let quota2 = QuotaData(
            models: [],
            quotaSummaryGroups: [
                QuotaSummaryGroup(id: "gemini", name: "Gemini", models: [], windows: [
                    QuotaSummaryWindow(id: "gemini:5h", period: "5h", percentage: 0, resetTime: pastISO, summaryExhausted: true),
                    QuotaSummaryWindow(id: "gemini:weekly", period: "weekly", percentage: 0, resetTime: pastISO, summaryExhausted: true)
                ])
            ]
        )
        let projected2 = QuotaProjection.effectiveAt(quota2, nowMs: nowMs)
        #expect(projected2.quotaSummaryGroups?.first?.windows.allSatisfy { $0.percentage == 100 } == true)
    }

    @Test("AutoSwitchEngine threshold hierarchy & anti-pingpong strict >")
    func testAutoSwitchEngine() {
        let futureISO = ISO8601DateFormatter().string(from: Date().addingTimeInterval(3600))
        func makeAcc(email: String, gemini5h: Int, claude5h: Int, lastUsed: Int64) -> Account {
            Account(
                email: email,
                lastUsed: lastUsed,
                quota: QuotaData(
                    models: [
                        ModelQuota(name: "gemini-3.1-pro-high", percentage: gemini5h, resetTime: futureISO),
                        ModelQuota(name: "claude-sonnet-4-6", percentage: claude5h, resetTime: futureISO)
                    ],
                    quotaSummaryGroups: [
                        QuotaSummaryGroup(id: "gemini", name: "Gemini", windows: [
                            QuotaSummaryWindow(id: "gemini:5h", period: "5h", percentage: gemini5h, resetTime: futureISO)
                        ]),
                        QuotaSummaryGroup(id: "claude", name: "Claude", windows: [
                            QuotaSummaryWindow(id: "claude:5h", period: "5h", percentage: claude5h, resetTime: futureISO)
                        ])
                    ]
                )
            )
        }

        let current = makeAcc(email: "cur@example.com", gemini5h: 5, claude5h: 80, lastUsed: 100)
        let boundary = makeAcc(email: "boundary@example.com", gemini5h: 10, claude5h: 90, lastUsed: 50) // == family threshold 10 -> rejected!
        let good = makeAcc(email: "good@example.com", gemini5h: 60, claude5h: 70, lastUsed: 80)

        var cfg = AutoSwitchConfig()
        cfg.enabled = true
        cfg.threshold = 5
        cfg.antigravityThreshold = 10 // family override takes precedence

        let decision = AutoSwitchEngine.evaluate(
            current: current,
            allAccounts: [current, boundary, good],
            config: cfg,
            groupSettings: .defaultSettings(),
            accountGroups: []
        )
        #expect(decision.shouldSwitch == true)
        #expect(decision.candidateAccount?.email == "good@example.com")
        #expect(decision.eligibleCandidateCount == 1)
    }

    @Test("TokenPricing promotional cutoff dates & TOTP generation")
    func testPricingAndTotp() {
        let beforeDec = TokenPricing.rate(for: "gemini-4-carbon", timestampMs: TokenPricing.tsDec1_2026Ms - 1)
        let afterDec = TokenPricing.rate(for: "gemini-4-carbon", timestampMs: TokenPricing.tsDec1_2026Ms)
        #expect(beforeDec.inputPerMillion == 2.00)
        #expect(afterDec.inputPerMillion == 4.00)

        let totp = TotpGenerator.generate(secret: "JBSWY3DPEHPK3PXP", now: Date(timeIntervalSince1970: 1_700_000_000))
        #expect(totp?.code.count == 6)
        #expect((totp?.remainingSeconds ?? 0) >= 1 && (totp?.remainingSeconds ?? 0) <= 30)
    }
}
