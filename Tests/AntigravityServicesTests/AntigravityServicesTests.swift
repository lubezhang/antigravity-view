import AntigravityCore
import AntigravityServices
import Foundation
import Testing

@Suite("AntigravityServices Phase 1 Tests")
struct AntigravityServicesPhase1Tests {
    @Test("OAuth manual callback URL parsing (full, relative, raw query)")
    func testOAuthManualCallbackParsing() throws {
        let state = "state-123"
        let r1 = try OAuthCallbackServer.parseManualCallbackURL("http://localhost:5555/oauth-callback?code=abc&state=state-123", expectedState: state)
        #expect(r1.code == "abc")
        let r2 = try OAuthCallbackServer.parseManualCallbackURL("/oauth-callback?code=xyz&state=state-123", expectedState: state)
        #expect(r2.code == "xyz")
        let r3 = try OAuthCallbackServer.parseManualCallbackURL("code=raw99&state=state-123", expectedState: state)
        #expect(r3.code == "raw99")
    }

    @Test("MailPickupOtpService strips HTML & extracts 6-digit OTP")
    func testMailPickupHtmlExtraction() {
        let html = "<html><style>.a{color:#123456}</style><body><p>Your verification code is <b>847291</b>. Valid for 5 minutes.</p></body></html>"
        let cleaned = MailPickupOtpService.stripHTML(html)
        let (code, snippet) = MailPickupOtpService.extractSixDigitCode(from: cleaned)
        #expect(code == "847291")
        #expect(snippet.contains("847291"))
    }

    @Test("Chromium Pickle app.asar version parser")
    func testAsarPickleParser() throws {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("agv-asar-\(UUID().uuidString).asar")
        defer { try? FileManager.default.removeItem(at: tmp) }

        let pkgJSON = Data("{\"productName\":\"Antigravity\",\"version\":\"2.36.1\"}".utf8)
        let headerJSON = Data("{\"files\":{\"package.json\":{\"size\":\(pkgJSON.count),\"offset\":\"0\"}}}".utf8)
        let jsonSize = UInt32(headerJSON.count)
        let headerPayloadSize = jsonSize + 4
        let headerSize = headerPayloadSize + 4

        var data = Data()
        func appendLE(_ v: UInt32) {
            var le = v.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }
        appendLE(4)
        appendLE(headerSize)
        appendLE(headerPayloadSize)
        appendLE(jsonSize)
        data.append(headerJSON)
        // dataStart = 8 + headerSize = 16 + jsonSize (exact match here)
        data.append(pkgJSON)
        try data.write(to: tmp)

        let version = ClientDetector.readAntigravityVersionFromAsar(tmp)
        #expect(version == "2.36.1")
    }

    @Test("StateVscdbInjector writes 4 keys atomically and preserves same-email userStatus")
    func testStateVscdbInjector() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("agv-vscdb-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let acc = Account(
            email: "alice@example.com",
            token: TokenData(
                accessToken: "ya29.access",
                refreshToken: "1//refresh",
                expiryTimestamp: 1_900_000_000,
                email: "alice@example.com",
                projectId: "my-gcp-project",
                isGcpTos: true
            )
        )
        try StateVscdbInjector.inject(account: acc, userDataDir: dir.path, checkAuthSyncSecret: false)
        #expect(StateVscdbInjector.isInitialized(userDataDir: dir.path))

        let dbURL = StateVscdbInjector.stateDbURL(forUserDataDir: dir.path)
        let ro = try SQLiteDatabase(url: dbURL, readOnly: true)
        let rows = try ro.query("SELECT key, value FROM ItemTable") { ($0.string(0) ?? "", $0.string(1) ?? "") }
        let dict = Dictionary(uniqueKeysWithValues: rows)
        #expect(dict[StateVscdbProto.onboardingKey] == "true")
        #expect(dict[StateVscdbProto.enterprisePreferencesKey] != nil)
        let extracted = dict[StateVscdbProto.oauthTokenKey].flatMap(StateVscdbProto.extractOAuthTokenInfo)
        #expect(extracted?.refreshToken == "1//refresh")
        #expect(extracted?.isGcpTos == true)
    }

    @Test("MacOSProcessController preserves user debug args & strips cockpit temporary pair")
    func testProcessArgParsing() {
        let argv = [
            "/Applications/Antigravity.app/Contents/MacOS/Antigravity",
            "--user-data-dir", "/tmp/my profile",
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=54321",
            "--remote-debugging-port=9222"
        ]
        #expect(MacOSProcessController.extractUserDataDir(from: argv) == "/tmp/my profile")
        let preserved = MacOSProcessController.extractPreservedDebugArgs(from: argv)
        #expect(preserved == ["--remote-debugging-port=9222"])

        let safeCmd = AgyCliLauncher.buildSafeLaunchCommand(
            agyPath: "/usr/local/bin/agy",
            workingDir: "/tmp/dir'with;quote",
            proxyEnv: ["HTTP_PROXY": "http://127.0.0.1:41234"]
        )
        #expect(safeCmd.contains("'\\''"))
        #expect(safeCmd.contains("HTTP_PROXY='http://127.0.0.1:41234'"))
    }

    @Test("InstanceManagerService Fail-Closed orphan directory scan & cleanup")
    func testOrphanDirectoryCleanup() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("agv-inst-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let paths = DataPaths(rootDir: root)
        let instStore = try InstanceRegistryStore(paths: paths)
        let cfgStore = ConfigStore(paths: paths)
        let mgr = InstanceManagerService(paths: paths, instanceStore: instStore, configStore: cfgStore)

        // Create one registered instance & one orphan directory
        _ = try await mgr.createInstance(kind: .desktop, name: "Work", initMode: .empty)
        let orphan = paths.desktopInstancesDir.appendingPathComponent("stale-orphan-dir", isDirectory: true)
        try FileManager.default.createDirectory(at: orphan, withIntermediateDirectories: true)
        try Data(repeating: 0x41, count: 1024).write(to: orphan.appendingPathComponent("blob.bin"))

        let found = try await mgr.scanOrphanDirectories()
        #expect(found.count == 1)
        #expect(found[0].name == "stale-orphan-dir")
        #expect(found[0].sizeBytes == 1024)

        let (deleted, freed) = try await mgr.cleanupOrphanDirectories([found[0].path])
        #expect(deleted == 1)
        #expect(freed == 1024)
        #expect(!FileManager.default.fileExists(atPath: orphan.path))
    }

    @Test("Agy CLI JSON parsing, token redaction & Google validation URL enrichment")
    func testQuotaParsingAndRedaction() {
        let usageJSON = """
        {"status":"SUCCESS","command":{"name":"/usage","data":{"groups":[{"name":"Gemini","description":"Models within this group: gemini-3.1-pro-high, gemini-3.8-flash","buckets":[{"id":"gemini-5h","name":"Gemini 5h","window":"5h","remaining_fraction":0.72,"reset_time":"2026-12-20T00:00:00Z","disabled":false},{"id":"gemini-argon-wtu-weekly","name":"Argon","window":"weekly","remaining_fraction":0.5,"reset_time":"2026-12-25T00:00:00Z","disabled":false}]}]}},"error":null}
        """
        let parsed = AgyCliQuotaFetcher.parseUsageCommandJSON(usageJSON)
        #expect(parsed?.groups.count == 1)
        #expect(parsed?.groups[0].windows.count == 1) // retired argon filtered out
        #expect(parsed?.groups[0].windows[0].id == "gemini:5h")
        #expect(parsed?.groups[0].windows[0].percentage == 72)

        let creditsJSON = #"{"status":"SUCCESS","command":{"name":"credits","data":{"remaining_credits":250}},"error":null}"#
        #expect(AgyCliQuotaFetcher.parseCreditsCommandJSON(creditsJSON) == 250)

        let acc = Account(email: "a@b.com", token: TokenData(accessToken: "ya29.secret_tok", refreshToken: "1//super_secret"))
        let redacted = AgyCliQuotaFetcher.redactSensitive("err ya29.secret_tok and 1//super_secret", account: acc, proxyEnv: ["HTTP_PROXY": "http://u:p@1.2.3.4:8080"])
        #expect(!redacted.contains("ya29.secret_tok"))
        #expect(!redacted.contains("1//super_secret"))

        let enriched = CloudCodeHttpClient.formatGoogleValidationURL("https://accounts.google.com/verify?authuser=0", email: "user@gmail.com")
        #expect(enriched.contains("authuser=user@gmail.com"))
        #expect(enriched.contains("login_hint=user@gmail.com"))
        #expect(enriched.contains("Email=user@gmail.com"))
    }

    @Test("WakeupErrorClassifier, Clientless SSE thought filter & Crontab matcher")
    func testWakeupAndCron() {
        let tos = WakeupErrorClassifier.classify(rawMessage: "Error: TOS_VIOLATION appeal_url=https://support.google.com/appeal/123", email: "a@b.com")
        #expect(tos.status == .tosViolation)
        #expect(tos.appealUrl == "https://support.google.com/appeal/123")

        let sse = """
        data: {"response":{"candidates":[{"content":{"parts":[{"text":"internal thinking","thought":true},{"text":"Hello "}]}}]}}
        data: {"response":{"candidates":[{"content":{"parts":[{"text":"world!"}]}}]}}
        data: [DONE]
        """
        #expect(WakeupTransportCoordinator.parseSseResponseText(data: Data(sse.utf8)) == "Hello world!")

        #expect(SimpleCronMatcher.validate("*/15 8-22 * * 1-5"))
        #expect(!SimpleCronMatcher.validate("invalid cron"))
    }

    @Test("RehydrateHookService preserves existing user hooks during toggle")
    func testRehydrateHookToggle() throws {
        let tmpCfg = FileManager.default.temporaryDirectory.appendingPathComponent("agv-rehyd-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tmpCfg) }
        try FileManager.default.createDirectory(at: tmpCfg, withIntermediateDirectories: true)

        let hooksURL = tmpCfg.appendingPathComponent("hooks.json")
        let initial = Data(#"{"PreInvocation":[{"name":"user-custom-hook","command":"/bin/true"}],"OtherSection":{"k":1}}"#.utf8)
        try initial.write(to: hooksURL)

        let enabledStatus = try RehydrateHookService.setEnabled(true, geminiConfigDir: tmpCfg)
        #expect(enabledStatus.enabled == true)
        #expect(enabledStatus.scriptInstalled == true)

        let afterOn = try JSONSerialization.jsonObject(with: Data(contentsOf: hooksURL)) as? [String: Any]
        let preInv = afterOn?["PreInvocation"] as? [[String: Any]]
        #expect(preInv?.count == 2)
        #expect(preInv?.contains { ($0["name"] as? String) == "user-custom-hook" } == true)
        #expect((afterOn?["OtherSection"] as? [String: Any])?["k"] as? Int == 1)

        let offStatus = try RehydrateHookService.setEnabled(false, geminiConfigDir: tmpCfg)
        #expect(offStatus.enabled == false)
        let afterOff = try JSONSerialization.jsonObject(with: Data(contentsOf: hooksURL)) as? [String: Any]
        #expect((afterOff?["PreInvocation"] as? [[String: Any]])?.count == 1)
    }

    @Test("ProxyManagement 4 modes, password-requires-user invariant & Desktop vs CLI flags")
    func testProxyModesAndInjection() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("agv-proxy-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let paths = DataPaths(rootDir: root)
        let store = try AccountStore(paths: paths)
        let cfgStore = ConfigStore(paths: paths)
        let acc = try store.upsertAccount(Account(email: "proxy@example.com"))
        let svc = ProxyManagementService(paths: paths, crypto: store.crypto, configStore: cfgStore, accountStore: store)

        // Password without username rejected
        #expect(UpstreamProxyTarget.parse("http://:secret@1.2.3.4:8080") == nil)
        #expect(UpstreamProxyTarget.parse("socks5h://user:secret@1.2.3.4:1080")?.port == 1080)

        // Force direct mode
        try await svc.setAccountForceDirect(accountId: acc.id)
        let directDesk = await svc.buildLaunchInjection(accountId: acc.id, client: .antigravity)
        #expect(directDesk.env["NO_PROXY"] == "*")
        #expect(directDesk.electronArgs == ["--no-proxy-server"])

        // Direct upstream -> loopback dual-protocol listener, zero credentials in client env
        try await svc.setAccountDirectUpstream(accountId: acc.id, rawURL: "http://alice:topsecret@127.0.0.1:65432")
        let deskInj = await svc.buildLaunchInjection(accountId: acc.id, client: .antigravity)
        let cliInj = await svc.buildLaunchInjection(accountId: acc.id, client: .cli)
        #expect(deskInj.env["HTTP_PROXY"]?.hasPrefix("socks5h://127.0.0.1:") == true)
        #expect(deskInj.env["HTTPS_PROXY"]?.hasPrefix("http://127.0.0.1:") == true)
        #expect(cliInj.env["HTTP_PROXY"]?.hasPrefix("http://127.0.0.1:") == true)
        #expect(deskInj.env.values.allSatisfy { !$0.contains("topsecret") })

        let view = await svc.viewForAccount(accountId: acc.id)
        #expect(view.hasAuthentication == true)
        #expect(!view.displayLabel.contains("topsecret"))

        await svc.router.stopAll()
    }

    @Test("DesktopCdpManager WebSocket URL loopback guard")
    func testCdpWebSocketGuard() {
        #expect(DesktopCdpManager.isSafeCdpWebSocketURL(URL(string: "ws://127.0.0.1:9222/devtools/page/1")!, expectedPort: 9222))
        #expect(!DesktopCdpManager.isSafeCdpWebSocketURL(URL(string: "ws://192.168.1.5:9222/devtools/page/1")!, expectedPort: 9222))
        #expect(!DesktopCdpManager.isSafeCdpWebSocketURL(URL(string: "ws://127.0.0.1:9999/devtools/page/1")!, expectedPort: 9222))
    }

    @Test("DeepLinkRouter parsing & mutually exclusive payload/import_url")
    func testDeepLinkRouter() {
        let ok = DeepLinkRouter.parse("antigravity-view://import?provider=antigravity&token=1//abc&auto_submit=1")
        #expect(ok?.provider == "antigravity")
        #expect(ok?.payload == "1//abc")
        #expect(ok?.autoSubmit == true)

        let compat = DeepLinkRouter.parse("cockpit-tools://account-import?platform=antigravity&import_url=https://example.com/a.json")
        #expect(compat?.importURL == "https://example.com/a.json")

        // Mutually exclusive violation rejected
        #expect(DeepLinkRouter.parse("antigravity-view://import?token=a&import_url=https://example.com") == nil)
    }

    @Test("WebReportHttpServer renders Markdown, YAML, and HTML formats")
    func testWebReportRendering() {
        let acc = Account(
            email: "rep@example.com",
            quota: QuotaData(models: [ModelQuota(name: "gemini-3.1-pro-high", percentage: 80)], subscriptionTier: "G1_PRO_TIER")
        )
        let now = Date()
        let md = WebReportHttpServer.renderMarkdownReport(accounts: [acc], generatedAt: now, collectedAt: now)
        #expect(md.contains("rep@example.com") && md.contains("PRO") && md.contains("80%"))

        let yaml = WebReportHttpServer.renderYAMLReport(accounts: [acc], generatedAt: now, collectedAt: now)
        #expect(yaml.contains("remaining: 80") && yaml.contains("used: 20"))

        let html = WebReportHttpServer.renderHTMLReport(accounts: [acc], generatedAt: now, collectedAt: now)
        #expect(html.contains("<table>") && html.contains("rep@example.com"))
    }

    @Test("AgyPowertoolsSyncService updates activeId, hashes, quota groups, app_storage, and skips when uninstalled")
    func testAgyPowertoolsSyncService() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("agv-powertools-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        let pluginDir = root.appendingPathComponent("agy-powertools", isDirectory: true)
        let appStorageURL = root.appendingPathComponent("app_storage.json")

        let token = TokenData(
            accessToken: "ya29.test",
            refreshToken: "1//refresh-secret-abc",
            expiresIn: 3600,
            expiryTimestamp: Int64(Date().timeIntervalSince1970) + 3600,
            email: "alice@example.com",
            projectId: "my-gcp-project",
            isGcpTos: true
        )
        let quota = QuotaData(
            models: [],
            quotaSummaryGroups: [
                QuotaSummaryGroup(
                    id: "gemini",
                    name: "Gemini Models",
                    windows: [
                        QuotaSummaryWindow(id: "gemini-5h", period: "5h", percentage: 75, resetTime: "2026-12-20T10:00:00Z")
                    ]
                )
            ],
            subscriptionTier: "g1-pro-tier"
        )
        let alice = Account(email: "alice@example.com", name: "Alice", token: token, quota: quota)
        let fakeKeychain = "go-keyring-base64:eyJ0ZXN0IjoxfQ=="

        // 1. Uninstalled plugin dir & missing app_storage -> gracefully skipped without creating dirs
        let skipped = try AgyPowertoolsSyncService.syncActiveAccount(
            account: alice,
            encodedKeychainValue: fakeKeychain,
            pluginDataDir: pluginDir,
            appStorageURL: appStorageURL
        )
        #expect(skipped.accountsJsonUpdated == false)
        #expect(skipped.appStorageUpdated == false)
        #expect(!FileManager.default.fileExists(atPath: pluginDir.path))

        // 2. Installed plugin with existing accounts.json & app_storage.json
        try FileManager.default.createDirectory(at: pluginDir, withIntermediateDirectories: true)
        let initialAccountsJson: [String: Any] = [
            "version": 2,
            "activeId": "acct-old00001",
            "recoverySlot": ["id": "acct-old00001", "hash": "AABBCCDDEEFF"],
            "pendingAlias": "",
            "pendingSwitch": ["targetId": "acct-old00001", "targetEmail": "bob@example.com", "atMs": 12345],
            "lastAutoSwitchAtMs": 999,
            "accounts": [
                [
                    "id": "acct-old00001",
                    "email": "bob@example.com",
                    "name": "Bob",
                    "hasCredential": true,
                    "credHash": AgyPowertoolsSyncService.credentialShortHash(fakeKeychain),
                    "refreshHash": AgyPowertoolsSyncService.refreshTokenShortHash(token.refreshToken)
                ],
                [
                    "id": "acct-alice001",
                    "email": "ALICE@example.com",
                    "name": "Old Alice",
                    "alias": "主力",
                    "note": "保留备注",
                    "avatarUrl": "https://example.com/a.png",
                    "tier": ["id": "g1-pro-tier", "name": "Google AI Pro", "upgradeSubscriptionUri": "https://antigravity.google/g1-upgrade"],
                    "groups": [],
                    "hasCredential": false,
                    "quarantined": true
                ]
            ]
        ]
        let accountsURL = pluginDir.appendingPathComponent("accounts.json")
        try JSONSerialization.data(withJSONObject: initialAccountsJson, options: [.prettyPrinted]).write(to: accountsURL)
        try JSONSerialization.data(withJSONObject: [
            "sidebarWidth": 240,
            "agy.onboarding.lastLoginUsername": "bob@example.com",
            "agy.onboarding.lastLoginIsGcpTos": "false"
        ]).write(to: appStorageURL)

        let report = try AgyPowertoolsSyncService.syncActiveAccount(
            account: alice,
            encodedKeychainValue: fakeKeychain,
            pluginDataDir: pluginDir,
            appStorageURL: appStorageURL,
            nowMs: 1_797_300_000_000
        )
        #expect(report.accountsJsonUpdated == true)
        #expect(report.appStorageUpdated == true)
        #expect(report.activePowertoolsId == "acct-alice001")

        // Verify accounts.json replaced the active slot in place (deduped old bob slot -> only alice remains)
        let updatedRoot = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: accountsURL)) as? [String: Any])
        #expect(updatedRoot["activeId"] as? String == "acct-alice001")
        #expect(updatedRoot["pendingSwitch"] is NSNull)
        #expect(updatedRoot["recoverySlot"] is NSNull)

        let updatedAccounts = try #require(updatedRoot["accounts"] as? [[String: Any]])
        #expect(updatedAccounts.count == 1)
        let updatedAlice = try #require(updatedAccounts.first { ($0["id"] as? String) == "acct-alice001" })
        #expect(updatedAlice["alias"] as? String == "主力")
        #expect(updatedAlice["note"] as? String == "保留备注")
        #expect(updatedAlice["avatarUrl"] as? String == "https://example.com/a.png")
        #expect(updatedAlice["quarantined"] as? Bool == false)
        #expect(updatedAlice["hasCredential"] as? Bool == true)
        #expect(updatedAlice["isGcpTos"] as? Bool == true)
        #expect(updatedAlice["credHash"] as? String == AgyPowertoolsSyncService.credentialShortHash(fakeKeychain))
        #expect(updatedAlice["refreshHash"] as? String == AgyPowertoolsSyncService.refreshTokenShortHash(token.refreshToken))
        #expect((updatedAlice["tier"] as? [String: Any])?["upgradeSubscriptionUri"] as? String == "https://antigravity.google/g1-upgrade")
        #expect((updatedAlice["groups"] as? [[String: Any]])?.count == 1)

        // Verify app_storage.json preserved sidebarWidth and updated onboarding keys
        let updatedStorage = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: appStorageURL)) as? [String: Any])
        #expect(updatedStorage["sidebarWidth"] as? Int == 240)
        #expect(updatedStorage["agy.onboarding.lastLoginUsername"] as? String == "alice@example.com")
        #expect(updatedStorage["agy.onboarding.lastLoginIsGcpTos"] as? String == "true")

        // 3. Switching to a brand-new email REPLACES the active entry in place (count stays 1, does not append!)
        let carol = Account(email: "carol@example.com", name: "Carol", token: TokenData(refreshToken: "1//carol-tok"))
        let report2 = try AgyPowertoolsSyncService.syncActiveAccount(
            account: carol,
            encodedKeychainValue: "go-keyring-base64:Y2Fyb2w=",
            pluginDataDir: pluginDir,
            appStorageURL: appStorageURL
        )
        #expect(report2.activePowertoolsId?.hasPrefix("acct-") == true)
        #expect(report2.activePowertoolsId != "acct-alice001")
        let root2 = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: accountsURL)) as? [String: Any])
        #expect(root2["activeId"] as? String == report2.activePowertoolsId)
        let accounts2 = try #require(root2["accounts"] as? [[String: Any]])
        #expect(accounts2.count == 1)
        #expect(accounts2[0]["email"] as? String == "carol@example.com")
        #expect((accounts2[0]["avatarUrl"] as? String)?.isEmpty == true)
    }

    @Test("MacOSProcessController.runCapture handles >200KB stdout without POSIX pipe deadlock")
    func testRunCaptureLargeStdoutNoDeadlock() {
        let start = Date()
        let out = MacOSProcessController.runCapture("/usr/bin/python3", ["-c", "print('A' * 220000)"], timeoutSeconds: 5.0)
        let elapsed = Date().timeIntervalSince(start)
        #expect(out != nil)
        #expect((out?.count ?? 0) >= 220_000)
        #expect(elapsed < 4.0)
    }

    @Test("GeminiSpeedTest payload builder, weighted scoring formula, stability penalty & red-line gates")
    func testGeminiSpeedTestPayloadAndScoringFormula() throws {
        // 1. Payload builder exact size & valid JSON
        let payload = GeminiSpeedTestPayloadBuilder.makeJsonPayload(targetBytes: 153_600)
        #expect(payload.count == 153_600)
        let jsonObj = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(jsonObj["contents"] != nil)
        // Ensure non-trivial entropy (not repeated single byte)
        #expect(Set(payload).count > 30)

        // 2. Weighted round score formula:
        // 0.15 * 1.0 + 0.35 * 1.2 + 0.30 * (3.0 / 3.0) + 0.20 * (2.0 / 2.0) = 0.15 + 0.42 + 0.30 + 0.20 = 1.07
        let s1 = GeminiSpeedTestScorer.computeRoundScore(
            coldHandshakeSeconds: 1.0,
            warm500KBSeconds: 1.2,
            warm1500KBSeconds: 3.0,
            concurrencyMaxSeconds: 2.0
        )
        #expect(abs(s1 - 1.07) < 0.0001)

        // 3. Double-round stability variance penalty: mean(1.07, 1.47) + 0.5 * |1.47 - 1.07| = 1.27 + 0.20 = 1.47 -> Grade S
        let passEnv = EnvironmentGateResult(
            detectedSystemProxy: "HTTPS 127.0.0.1:7897",
            effectiveNetworkSummary: "系统代理 · HTTPS 127.0.0.1:7897",
            ipv4Samples: ["43.173.1.1", "43.173.1.1", "43.173.1.1"],
            dualStackSamples: ["43.173.1.1", "43.173.1.1", "43.173.1.1"],
            primaryExitIP: "43.173.1.1",
            expectedExitIP: "43.173.1.1",
            ipStatus: .pass,
            ipDetail: "ok"
        )
        let r1 = SpeedTestRoundResult(
            roundIndex: 1,
            coldHandshake: SpeedProbeMetrics(label: "cold", payloadBytes: 0, succeeded: true, handshakeSeconds: 1.0, totalSeconds: 1.1),
            upload150KB: SpeedProbeMetrics(label: "150k", payloadBytes: 153_600, succeeded: true, reusedConnection: true, warmTransferSeconds: 0.5, pureThroughputKBps: 300),
            upload500KB: SpeedProbeMetrics(label: "500k", payloadBytes: 512_000, succeeded: true, reusedConnection: true, warmTransferSeconds: 1.2, pureThroughputKBps: 416),
            upload1500KB: SpeedProbeMetrics(label: "1.5m", payloadBytes: 1_572_864, succeeded: true, reusedConnection: true, warmTransferSeconds: 3.0, pureThroughputKBps: 512),
            concurrencyBurst: ConcurrencyBurstResult(concurrency: 4, succeededCount: 4, failedCount: 0, minSeconds: 1.2, medianSeconds: 1.6, maxSeconds: 2.0, wallSeconds: 2.1, aggregateThroughputKBps: 571),
            roundScore: 1.07
        )
        var r2 = r1
        r2.roundIndex = 2
        r2.roundScore = 1.47

        let goodReport = GeminiSpeedTestScorer.evaluate(
            config: GeminiSpeedTestConfig(stabilityDoubleRound: true),
            environment: passEnv,
            rounds: [r1, r2],
            durationSeconds: 14.0
        )
        #expect(goodReport.redLineViolations.isEmpty)
        #expect(abs(goodReport.finalScore - 1.47) < 0.0001)
        #expect(abs((goodReport.stabilityVariance ?? 0) - 0.40) < 0.0001)
        #expect(goodReport.grade == .S)

        // 4. Hard red-line rejection (IP drift + 1.5MB timeout + concurrency failure -> Grade F)
        var badEnv = passEnv
        badEnv.ipStatus = .failDrift
        badEnv.ipDetail = "出口跳变"
        var badRound = r1
        badRound.upload1500KB.succeeded = false
        badRound.upload1500KB.timedOut = true
        badRound.concurrencyBurst.failedCount = 1
        badRound.concurrencyBurst.succeededCount = 3

        let badReport = GeminiSpeedTestScorer.evaluate(
            config: GeminiSpeedTestConfig(),
            environment: badEnv,
            rounds: [badRound],
            durationSeconds: 18.0
        )
        #expect(badReport.grade == .F)
        #expect(badReport.redLineViolations.count == 3)
    }

    @Test("GeminiSpeedTestService proxy parser & SpeedTestHistoryStore atomic persistence")
    func testSpeedTestProxyParserAndHistoryStore() throws {
        let httpProxy = GeminiSpeedTestService.parseCustomProxyDictionary("127.0.0.1:7897")
        #expect(httpProxy?[kCFNetworkProxiesHTTPSPort as String] as? Int == 7897)
        #expect(httpProxy?[kCFNetworkProxiesHTTPSProxy as String] as? String == "127.0.0.1")

        let socksProxy = GeminiSpeedTestService.parseCustomProxyDictionary("socks5://127.0.0.1:1080")
        #expect(socksProxy?[kCFNetworkProxiesSOCKSPort as String] as? Int == 1080)
        #expect(socksProxy?[kCFNetworkProxiesSOCKSProxy as String] as? String == "127.0.0.1")

        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("agv-speedtest-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let paths = DataPaths(rootDir: tmpDir)
        try paths.ensureDirectoriesExist()

        let store = SpeedTestHistoryStore(paths: paths, maxEntries: 2)
        for i in 1...3 {
            let report = GeminiSpeedTestReport(
                id: "rep-\(i)",
                createdAt: Int64(1_700_000_000 + i * 60),
                durationSeconds: 10,
                config: GeminiSpeedTestConfig(routeLabel: "node-\(i)"),
                environment: EnvironmentGateResult(),
                rounds: [],
                redLineViolations: [],
                warnings: [],
                finalScore: Double(i),
                grade: .A,
                diagnosisSummary: "ok",
                recommendations: []
            )
            try store.append(report)
        }
        let loaded = store.loadAll()
        #expect(loaded.count == 2)
        #expect(loaded[0].id == "rep-3")
        #expect(loaded[1].id == "rep-2")

        let afterDel = try store.delete(id: "rep-3")
        #expect(afterDel.count == 1)
        #expect(afterDel[0].id == "rep-2")
    }

    @Test("RefreshTokenExtractor masking, local fallback matching, and export formats")
    func testRefreshTokenExtractor() throws {
        // 1. Masking edge cases
        #expect(RefreshTokenExtractor.mask("") == "")
        #expect(RefreshTokenExtractor.mask("abc") == "••••")
        #expect(RefreshTokenExtractor.mask("12345678") == "12••••")
        #expect(RefreshTokenExtractor.mask("1//0g1234567890") == "1//0••••7890")
        #expect(RefreshTokenExtractor.mask("1//0gABCDEFGHIJKLMNOPQRSTUV") == "1//0gABCDE••••••QRSTUV")

        // 2. JWT id_token email decoding
        let jwtPayload = Data(#"{"sub":"123","email":"Recover@Example.com"}"#.utf8)
            .base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        let fakeJwt = "eyJhbGciOiJub25lIn0.\(jwtPayload).sig"
        #expect(RefreshTokenExtractor.extractEmailFromIdToken(fakeJwt) == "recover@example.com")

        // 3. Extract from account store + local fallback file with strict email match
        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("agv-rt-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let fallbackURL = tmpDir.appendingPathComponent("jetski-standalone-oauth-token")
        let fallbackJSON = """
        {
          "token": {
            "access_token": "ya29.test",
            "token_type": "Bearer",
            "refresh_token": "1//0gRECOVERED_TOKEN_XYZ999",
            "expiry": "2030-01-01T00:00:00.000000Z"
          },
          "auth_method": "consumer",
          "id_token": "\(fakeJwt)"
        }
        """
        try Data(fallbackJSON.utf8).write(to: fallbackURL)

        let accWithRT = Account(
            id: "acc-1",
            email: "alice@example.com",
            name: "Alice",
            token: TokenData(refreshToken: "1//0gALICE_STORED_TOKEN_111111")
        )
        let accRecoverable = Account(
            id: "acc-2",
            email: "recover@example.com",
            token: TokenData(refreshToken: "")
        )
        let accUnmatchedMissing = Account(
            id: "acc-3",
            email: "other@example.com",
            token: TokenData(refreshToken: "")
        )

        let extracted = RefreshTokenExtractor.extractAll(
            accounts: [accWithRT, accRecoverable, accUnmatchedMissing],
            currentAccountId: "acc-3",
            includeLocalFallback: true,
            includeKeychain: false,
            standaloneFallbackURL: fallbackURL,
            cliTokenFileURL: tmpDir.appendingPathComponent("missing-cli-token"),
            ideStateDbURL: tmpDir.appendingPathComponent("missing-state.vscdb")
        )

        #expect(extracted.count == 3)
        #expect(extracted[0].source == .accountStore)
        #expect(extracted[0].refreshToken == "1//0gALICE_STORED_TOKEN_111111")
        #expect(extracted[1].source == .localStandaloneFallback)
        #expect(extracted[1].refreshToken == "1//0gRECOVERED_TOKEN_XYZ999")
        #expect(extracted[1].isRecoveredFromLocalFallback == true)
        // acc-3 is currentAccount, but fallback has email recover@example.com, so it MUST NOT bleed into acc-3!
        #expect(extracted[2].source == .missing)
        #expect(extracted[2].hasToken == false)

        // 4. Export formats
        let emailAndToken = RefreshTokenExtractor.formatExport(extracted, format: .emailAndToken)
        #expect(emailAndToken == "alice@example.com----1//0gALICE_STORED_TOKEN_111111\nrecover@example.com----1//0gRECOVERED_TOKEN_XYZ999")

        let tokenOnly = RefreshTokenExtractor.formatExport(extracted, format: .tokenOnly)
        #expect(tokenOnly == "1//0gALICE_STORED_TOKEN_111111\n1//0gRECOVERED_TOKEN_XYZ999")

        let jsonText = RefreshTokenExtractor.formatExport(extracted, format: .json)
        let parsed = try JSONSerialization.jsonObject(with: Data(jsonText.utf8)) as? [[String: Any]]
        #expect(parsed?.count == 2)
        #expect(parsed?.first?["email"] as? String == "alice@example.com")
        #expect(parsed?.first?["refresh_token"] as? String == "1//0gALICE_STORED_TOKEN_111111")
    }

    @Test("TokenUsageScanner workspace URI parser, model display names, and cache hit rate")
    func testTokenUsageHelpers() {
        let ws1 = TokenUsageScanner.parseWorkspaceInfo(from: #"["file:///Users/zhangqh/develop/project/antigravity-view"]"#)
        #expect(ws1.name == "antigravity-view")
        #expect(ws1.path == "/Users/zhangqh/develop/project/antigravity-view")

        let wsEmpty = TokenUsageScanner.parseWorkspaceInfo(from: nil)
        #expect(wsEmpty.name == "未关联工作区")
        #expect(wsEmpty.path == "")

        #expect(TokenPricing.displayName(for: "gemini-4-neon") == "Gemini 4 Neon")
        #expect(TokenPricing.displayName(for: "gemini-4-hydrogen-high") == "Gemini 4 Hydrogen (High)")
        #expect(TokenPricing.providerName(for: "gemini-4-neon") == "Google / Gemini")
        #expect(TokenPricing.providerName(for: "claude-sonnet-4-6") == "Anthropic / Claude")

        let call = TokenCallRecord(
            conversationId: "c1",
            conversationTitle: "Test",
            stepIndex: 1,
            timestampMs: 1_700_000_000_000,
            modelId: "gemini-4-neon",
            exact: TokenTotals(inputTokens: 5_000, outputTokens: 1_000, thinkingTokens: 200, cacheReadTokens: 195_000, cacheWriteTokens: 0)
        )
        #expect(abs(call.cacheHitRate - 0.975) < 0.0001)
    }

    @Test("CloudCodeHttpClient parses loadCodeAssist tiers and AgyCliQuotaFetcher updates changed tiers on refresh")
    func testSubscriptionTierRefreshUpdates() {
        // 1. Upgraded from FREE -> PRO via paidTier
        let proJSON = Data("""
        {
          "cloudaicompanionProject": "proj-pro-123",
          "paidTier": {
            "id": "g1-pro-tier",
            "name": "Google AI Pro",
            "availableCredits": [{"creditType": "AI_CREDITS", "creditAmount": "120"}]
          },
          "currentTier": {
            "id": "free-tier",
            "name": "Free",
            "usesGcpTos": false
          }
        }
        """.utf8)
        let proAssist = CloudCodeHttpClient.parseLoadCodeAssistResponse(
            data: proJSON,
            fallbackProjectId: nil,
            fallbackIsGcpTos: false
        )
        #expect(proAssist.subscriptionTier == "g1-pro-tier")
        #expect(proAssist.tierId == "g1-pro-tier")
        #expect(proAssist.projectId == "proj-pro-123")
        #expect(proAssist.credits.first?.creditAmount == "120")

        let existingFreeQuota = QuotaData(
            models: [],
            credits: [CreditInfo(creditType: "AI_CREDITS", creditAmount: "10")],
            subscriptionTier: "free-tier",
            tierId: "free-tier"
        )
        let token = TokenData(accessToken: "ya29.test", refreshToken: "1//rt")
        let upgraded = AgyCliQuotaFetcher.mergeSubscriptionMetadata(
            existingQuota: existingFreeQuota,
            effectiveToken: token,
            cliCredits: nil,
            assist: proAssist
        )
        #expect(upgraded.subscriptionTier == "g1-pro-tier")
        #expect(TierNormalizer.normalize(upgraded.subscriptionTier).tierClass == .pro)
        #expect(upgraded.tierId == "g1-pro-tier")
        #expect(upgraded.updatedProjectId == "proj-pro-123")
        #expect(upgraded.credits.first?.creditAmount == "120")

        // 2. Upgraded from PRO -> ULTRA when id is opaque but name carries known Ultra tier
        let ultraJSON = Data("""
        {
          "cloudaicompanionProject": {"id": "proj-ultra-456"},
          "paidTier": {
            "id": "opaque-internal-sku-99",
            "name": "Google AI Ultra 20x"
          },
          "currentTier": {
            "id": "standard-tier",
            "usesGcpTos": true
          }
        }
        """.utf8)
        let ultraAssist = CloudCodeHttpClient.parseLoadCodeAssistResponse(
            data: ultraJSON,
            fallbackProjectId: nil,
            fallbackIsGcpTos: false
        )
        #expect(ultraAssist.subscriptionTier == "Google AI Ultra 20x")
        #expect(TierNormalizer.normalize(ultraAssist.subscriptionTier) == .init(tierClass: .ultra, label: "ULTRA 20X"))
        #expect(ultraAssist.isGcpTos == true)

        let existingProQuota = QuotaData(subscriptionTier: "g1-pro-tier", tierId: "g1-pro-tier")
        let toUltra = AgyCliQuotaFetcher.mergeSubscriptionMetadata(
            existingQuota: existingProQuota,
            effectiveToken: token,
            cliCredits: [CreditInfo(creditType: "AI_CREDITS", creditAmount: "500")],
            assist: ultraAssist
        )
        #expect(toUltra.subscriptionTier == "Google AI Ultra 20x")
        #expect(TierNormalizer.normalize(toUltra.subscriptionTier).tierClass == .ultra)
        #expect(toUltra.credits.first?.creditAmount == "500") // CLI credits take precedence over assist credits
        #expect(toUltra.updatedIsGcpTos == true)

        // 3. Downgraded from PRO -> FREE when paidTier is absent
        let freeJSON = Data("""
        {
          "currentTier": {
            "id": "free-tier",
            "name": "Free"
          }
        }
        """.utf8)
        let freeAssist = CloudCodeHttpClient.parseLoadCodeAssistResponse(
            data: freeJSON,
            fallbackProjectId: nil,
            fallbackIsGcpTos: false
        )
        let downgraded = AgyCliQuotaFetcher.mergeSubscriptionMetadata(
            existingQuota: existingProQuota,
            effectiveToken: token,
            cliCredits: nil,
            assist: freeAssist
        )
        #expect(downgraded.subscriptionTier == "free-tier")
        #expect(TierNormalizer.normalize(downgraded.subscriptionTier).tierClass == .free)
        #expect(downgraded.tierId == "free-tier")

        // 4. Preserves existing valid tier when loadCodeAssist fails or returns unknown
        let preservedOnNil = AgyCliQuotaFetcher.mergeSubscriptionMetadata(
            existingQuota: existingProQuota,
            effectiveToken: token,
            cliCredits: nil,
            assist: nil
        )
        #expect(preservedOnNil.subscriptionTier == "g1-pro-tier")
        #expect(preservedOnNil.tierId == "g1-pro-tier")

        let unknownAssist = LoadCodeAssistResult(subscriptionTier: "unknown", tierId: nil)
        let preservedOnUnknown = AgyCliQuotaFetcher.mergeSubscriptionMetadata(
            existingQuota: existingProQuota,
            effectiveToken: token,
            cliCredits: nil,
            assist: unknownAssist
        )
        #expect(preservedOnUnknown.subscriptionTier == "g1-pro-tier")
        #expect(preservedOnUnknown.tierId == "g1-pro-tier")
    }
}
