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

    @Test("PaidAccountRunwayEngine strictly ignores free, unknown, and disabled accounts")
    func testPaidAccountRunwayIgnoresFreeAccounts() {
        let nowMs: Int64 = 1_797_300_000_000
        let iso = ISO8601DateFormatter()
        let reset5h = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 3 * 3600_000) / 1000.0))
        let resetWk = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 5 * 86_400_000) / 1000.0))

        func makeAccount(email: String, tier: String?, disabled: Bool = false, pct5h: Int = 100, pctWk: Int = 100) -> Account {
            Account(
                email: email,
                disabled: disabled,
                quota: QuotaData(
                    quotaSummaryGroups: [
                        QuotaSummaryGroup(id: "gemini", name: "Gemini", windows: [
                            QuotaSummaryWindow(id: "gemini:5h", period: "5h", percentage: pct5h, resetTime: reset5h),
                            QuotaSummaryWindow(id: "gemini:weekly", period: "weekly", percentage: pctWk, resetTime: resetWk)
                        ])
                    ],
                    subscriptionTier: tier
                )
            )
        }

        let call = TokenCallRecord(
            conversationId: "c1",
            conversationTitle: "test",
            stepIndex: 1,
            timestampMs: nowMs - 10 * 60_000,
            modelId: "gemini-4-neon",
            exact: TokenTotals(inputTokens: 100_000, outputTokens: 20_000),
            costUsd: 2.0
        )

        // Only free accounts -> unavailable
        let freeOnly = PaidAccountRunwayEngine.estimate(
            accounts: [
                makeAccount(email: "f1@example.com", tier: "free-tier"),
                makeAccount(email: "f2@example.com", tier: "standard-tier"),
                makeAccount(email: "f3@example.com", tier: "aida-tier")
            ],
            calls: [call],
            nowMs: nowMs
        )
        #expect(freeOnly.eligiblePaidCount == 0)
        #expect(freeOnly.ignoredFreeCount == 3)
        #expect(freeOnly.healthLevel == .unavailable)
        #expect(freeOnly.unavailableReason != nil)

        // Mixed accounts -> only enabled Pro & Ultra included
        let mixed = PaidAccountRunwayEngine.estimate(
            accounts: [
                makeAccount(email: "free@example.com", tier: "free-tier"),
                makeAccount(email: "unknown@example.com", tier: nil),
                makeAccount(email: "disabled-pro@example.com", tier: "g1-pro-tier", disabled: true),
                makeAccount(email: "pro@example.com", tier: "g1-pro-tier", pct5h: 50, pctWk: 100),
                makeAccount(email: "ultra5x@example.com", tier: "g1-ultra-lite-tier", pct5h: 100, pctWk: 100)
            ],
            calls: [call],
            nowMs: nowMs
        )
        #expect(mixed.eligiblePaidCount == 2)
        #expect(mixed.ignoredFreeCount == 1)
        #expect(mixed.ignoredUnknownCount == 1)
        #expect(mixed.unavailablePaidCount == 1)
        // Pro 50% of $12 = $6; Ultra 5x 100% of $60 = $60 -> total immediate = $66
        #expect(abs(mixed.totalImmediateAvailableUsd - 66.0) < 0.01)
        // At $2/h burn rate, stock runway = 33h
        #expect(abs((mixed.stockRunwayHours ?? 0) - 33.0) < 0.01)
    }

    @Test("PaidAccountRunwayEngine event-driven reset simulation & sustainability")
    func testPaidAccountRunwayResetSimulationAndSustainability() {
        let nowMs: Int64 = 1_797_300_000_000
        let iso = ISO8601DateFormatter()
        let reset5hIn4h = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 4 * 3600_000) / 1000.0))
        let resetWkIn6d = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 6 * 86_400_000) / 1000.0))

        let singlePro = Account(
            email: "pro@example.com",
            quota: QuotaData(
                quotaSummaryGroups: [
                    QuotaSummaryGroup(id: "gemini", name: "Gemini", windows: [
                        QuotaSummaryWindow(id: "gemini:5h", period: "5h", percentage: 100, resetTime: reset5hIn4h),
                        QuotaSummaryWindow(id: "gemini:weekly", period: "weekly", percentage: 100, resetTime: resetWkIn6d)
                    ])
                ],
                subscriptionTier: "g1-pro-tier"
            )
        )

        // Heavy burn: $6/h -> single Pro 5h cap ($12) runs out in 2h before the 4h reset -> 5h bottleneck!
        let heavyCall = TokenCallRecord(
            conversationId: "c-heavy",
            conversationTitle: "heavy",
            stepIndex: 1,
            timestampMs: nowMs - 15 * 60_000,
            modelId: "gemini-4-neon",
            exact: TokenTotals(inputTokens: 500_000, outputTokens: 100_000),
            costUsd: 6.0
        )
        let heavy = PaidAccountRunwayEngine.estimate(
            accounts: [singlePro],
            calls: [heavyCall],
            windowSelection: .last1Hour,
            nowMs: nowMs
        )
        #expect(heavy.isSustainable == false)
        #expect(abs((heavy.continuousRunwayHours ?? 0) - 2.0) < 0.05)
        #expect(heavy.bottleneck == .fiveHourRateLimited)
        #expect(heavy.nextRecoveryAtMs == nowMs + 4 * 3600_000)

        // Light burn: $0.20/h < Pro weekly regen ($48/168 = $0.2857/h) -> sustainable (> 30 days)
        let lightCall = TokenCallRecord(
            conversationId: "c-light",
            conversationTitle: "light",
            stepIndex: 1,
            timestampMs: nowMs - 15 * 60_000,
            modelId: "gemini-4-hydrogen",
            exact: TokenTotals(inputTokens: 50_000, outputTokens: 5_000),
            costUsd: 0.20
        )
        let light = PaidAccountRunwayEngine.estimate(
            accounts: [singlePro],
            calls: [lightCall],
            windowSelection: .last1Hour,
            nowMs: nowMs
        )
        #expect(light.isSustainable == true)
        #expect(light.healthLevel == .sustainable)
        #expect((light.steadyStateLoadRatio ?? 99) < 1.0)
    }

    @Test("PaidAccountRunwayEngine auto window fallback & calibrated capacity baseline")
    func testPaidAccountRunwayAutoWindowFallbackAndCalibration() {
        let nowMs: Int64 = 1_797_300_000_000
        let iso = ISO8601DateFormatter()
        let reset5h = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 5 * 3600_000) / 1000.0))
        let resetWk = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 7 * 86_400_000) / 1000.0))

        let pro = Account(
            email: "pro@example.com",
            quota: QuotaData(
                quotaSummaryGroups: [
                    QuotaSummaryGroup(id: "gemini", name: "Gemini", windows: [
                        QuotaSummaryWindow(id: "gemini:5h", period: "5h", percentage: 100, resetTime: reset5h),
                        QuotaSummaryWindow(id: "gemini:weekly", period: "weekly", percentage: 100, resetTime: resetWk)
                    ])
                ],
                subscriptionTier: "g1-pro-tier"
            )
        )

        // Call occurred 2 days ago -> auto should fall back to last7Days
        let oldCall = TokenCallRecord(
            conversationId: "c-old",
            conversationTitle: "old",
            stepIndex: 1,
            timestampMs: nowMs - 48 * 3600_000,
            modelId: "gemini-4-neon",
            exact: TokenTotals(inputTokens: 1_000_000, outputTokens: 200_000),
            costUsd: 16.8
        )

        let cal = QuotaCalibrationResult(
            attributionMode: "attributed",
            crossAccountContaminated: false,
            confidence: "high",
            weeklyDrop: 45,
            fiveHourDrop: 50,
            geminiCostUsd: 36,
            thirdPartyCostUsd: 0,
            bestWeeklyUsd: 80.0,
            bestFiveHourUsd: 20.0,
            mixIsObserved: true,
            tokenMix: (0.1, 0.02, 0.88, 0.0),
            benchmarks: []
        )

        let est = PaidAccountRunwayEngine.estimate(
            accounts: [pro],
            calls: [oldCall],
            calibration: cal,
            windowSelection: .auto,
            nowMs: nowMs
        )
        #expect(est.activeBurnRate.window == .last7Days)
        #expect(est.capacitySource == .calibrated)
        #expect(abs(est.proFiveHourCapacityUsd - 20.0) < 0.01)
        #expect(abs(est.proWeeklyCapacityUsd - 80.0) < 0.01)
        // $16.8 / 168h = $0.10/h; stock $20 / $0.10/h = 200h
        #expect(abs((est.stockRunwayHours ?? 0) - 200.0) < 0.1)
        #expect(est.isSustainable == true)
    }

    @Test("PaidAccountRunwayEngine dual-pool bottleneck & active-account post-refresh deduction")
    func testPaidAccountRunwayDualPoolAndPostRefreshDeduction() {
        let nowMs: Int64 = 1_797_300_000_000
        let iso = ISO8601DateFormatter()
        let reset5h = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 4 * 3600_000) / 1000.0))
        let resetWk = iso.string(from: Date(timeIntervalSince1970: Double(nowMs + 6 * 86_400_000) / 1000.0))
        let updatedSec = (nowMs - 20 * 60_000) / 1000 // refreshed 20m ago

        let acc = Account(
            id: "acc-active",
            email: "active-pro@example.com",
            quota: QuotaData(
                quotaSummaryGroups: [
                    QuotaSummaryGroup(id: "gemini", name: "Gemini", windows: [
                        QuotaSummaryWindow(id: "gemini:5h", period: "5h", percentage: 100, resetTime: reset5h),
                        QuotaSummaryWindow(id: "gemini:weekly", period: "weekly", percentage: 100, resetTime: resetWk)
                    ]),
                    QuotaSummaryGroup(id: "claude", name: "Claude", windows: [
                        QuotaSummaryWindow(id: "claude:5h", period: "5h", percentage: 25, resetTime: reset5h),
                        QuotaSummaryWindow(id: "claude:weekly", period: "weekly", percentage: 100, resetTime: resetWk)
                    ])
                ],
                subscriptionTier: "g1-pro-tier",
                quotaSummaryUpdatedAt: updatedSec,
                lastUpdated: updatedSec
            )
        )

        // 1. Mixed Gemini ($2/h) + Claude ($3/h): Claude has only 25% of $12 = $3 left (and $1 spent after refresh -> $2 left),
        // so Claude pool is binding and runs out much earlier than Gemini (100% full).
        let calls: [TokenCallRecord] = [
            TokenCallRecord(
                conversationId: "c1", conversationTitle: "t1", stepIndex: 1,
                timestampMs: nowMs - 40 * 60_000, modelId: "gemini-4-neon",
                exact: TokenTotals(inputTokens: 100_000), costUsd: 2.0
            ),
            TokenCallRecord(
                conversationId: "c2", conversationTitle: "t2", stepIndex: 2,
                timestampMs: nowMs - 30 * 60_000, modelId: "claude-sonnet-4-6",
                exact: TokenTotals(inputTokens: 100_000), costUsd: 2.0
            ),
            // Occurs AFTER quota refresh (10m ago) -> deducted from active account!
            TokenCallRecord(
                conversationId: "c3", conversationTitle: "t3", stepIndex: 3,
                timestampMs: nowMs - 10 * 60_000, modelId: "claude-sonnet-4-6",
                exact: TokenTotals(inputTokens: 50_000), costUsd: 1.0
            )
        ]

        let est = PaidAccountRunwayEngine.estimate(
            accounts: [acc],
            calls: calls,
            windowSelection: .last1Hour,
            currentAccountId: "acc-active",
            nowMs: nowMs
        )
        #expect(est.bindingPool == .claude)
        #expect(abs(est.pendingLocalDeductionUsd - 1.0) < 0.01)
        // Claude 25% of $12 = $3, minus $1 post-refresh = $2 left; burn rate = $3/h -> 0.667h
        #expect(abs(est.totalImmediateAvailableUsd - 2.0) < 0.01)
        #expect(abs((est.stockRunwayHours ?? 0) - (2.0 / 3.0)) < 0.02)
    }

    @Test("QuotaCalibrationEngine excludes Carbon from Gemini shared pool and weights tier multipliers")
    func testQuotaCalibrationTierWeightingAndCarbonExclusion() {
        let nowMs: Int64 = 1_797_300_000_000
        let startMs = nowMs - 24 * 3600_000
        let rst5h = nowMs + 2 * 3600_000

        // Pro (1x) drops 50% + Ultra 5x (5x) drops 10% -> weighted 1x Pro equivalent drop = 50*1 + 10*5 = 100%
        let obs: [QuotaObservation] = [
            QuotaObservation(accountId: "pro1", accountCreatedAt: 1, metric: "gemini-5h", label: "5h", observedAt: startMs + 1000, remaining: 100, resetAt: rst5h),
            QuotaObservation(accountId: "pro1", accountCreatedAt: 1, metric: "gemini-5h", label: "5h", observedAt: startMs + 5000, remaining: 50, resetAt: rst5h),
            QuotaObservation(accountId: "ultra1", accountCreatedAt: 1, metric: "gemini-5h", label: "5h", observedAt: startMs + 1000, remaining: 100, resetAt: rst5h),
            QuotaObservation(accountId: "ultra1", accountCreatedAt: 1, metric: "gemini-5h", label: "5h", observedAt: startMs + 5000, remaining: 90, resetAt: rst5h)
        ]

        let byModel: [ModelUsageBreakdown] = [
            ModelUsageBreakdown(modelId: "gemini-4-neon", exact: TokenTotals(inputTokens: 600_000), estimatedCostUsd: 15.0),
            // Carbon must be excluded from Gemini shared pool calibration!
            ModelUsageBreakdown(modelId: "gemini-4-carbon", exact: TokenTotals(inputTokens: 500_000), estimatedCostUsd: 50.0)
        ]

        let cal = QuotaCalibrationEngine.calibrate(
            observations: obs,
            inScopeAccountIds: ["pro1", "ultra1"],
            accountMultipliers: ["pro1": 1.0, "ultra1": 5.0],
            byModel: byModel,
            attributionCoverageRatio: 1.0,
            windowStartMs: startMs,
            windowEndMs: nowMs,
            currentRemainingFractionSum: 1.0,
            nowMs: nowMs
        )
        #expect(abs(cal.fiveHourDrop - 100.0) < 0.01)
        #expect(abs(cal.geminiCostUsd - 15.0) < 0.01)
        #expect(abs((cal.bestFiveHourUsd ?? 0) - 15.0) < 0.01)
        #expect(abs(cal.calibrationSpanHours - 24.0) < 0.01)
    }
}
