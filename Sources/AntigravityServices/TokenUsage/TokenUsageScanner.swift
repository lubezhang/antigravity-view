import AntigravityCore
import Foundation

/// Read-only, lock-free multi-source Antigravity Token Usage Scanner with WAL-aware fingerprinting,
/// 2.5s coalescing, 128-bit `message_id` dedup, and lazy per-conversation Turn/Context Audit.
public actor TokenUsageScanner {
    private struct FileFingerprint: Equatable {
        let dbSize: UInt64
        let dbMtimeMs: Int64
        let walSize: UInt64
        let walMtimeMs: Int64
        let transcriptSize: UInt64
        let transcriptMtimeMs: Int64
    }

    private struct CachedConversation {
        let fingerprint: FileFingerprint
        let summary: ConversationUsageSummary
        let modelBreakdowns: [String: ModelUsageBreakdown]
        let calls: [TokenCallRecord]
    }

    private let configStore: ConfigStore
    private let quotaHistoryStore: QuotaHistoryStore
    private let accountStore: AccountStore

    private var cacheByKey: [String: CachedConversation] = [:]
    private var lastSnapshot: TokenUsageSnapshot?
    private var lastScanAt: Date = .distantPast
    private var inFlightTask: Task<TokenUsageSnapshot, Never>?

    public init(configStore: ConfigStore, quotaHistoryStore: QuotaHistoryStore, accountStore: AccountStore) {
        self.configStore = configStore
        self.quotaHistoryStore = quotaHistoryStore
        self.accountStore = accountStore
    }

    public func scanRoots() -> [(url: URL, kind: String)] {
        let env = ProcessInfo.processInfo.environment
        let cfg = configStore.load()
        let home = FileManager.default.homeDirectoryForCurrentUser

        let custom = env["ANTIGRAVITY_DATA_DIR"]?.trimmingCharacters(in: .whitespacesAndNewlines)
            ?? cfg.customAntigravityDataDir.trimmingCharacters(in: .whitespacesAndNewlines)
        if !custom.isEmpty {
            let url = URL(fileURLWithPath: NSString(string: custom).expandingTildeInPath, isDirectory: true)
            return [(url, "desktop")]
        }
        var roots: [(URL, String)] = [(home.appendingPathComponent(".gemini/antigravity", isDirectory: true), "desktop")]
        let cliRoot = home.appendingPathComponent(".gemini/antigravity-cli", isDirectory: true)
        if FileManager.default.fileExists(atPath: cliRoot.path) {
            roots.append((cliRoot, "cli"))
        }
        return roots
    }

    /// Coalesced scan (returns cached snapshot within 2.5s unless `force == true`).
    public func scan(force: Bool = false, attributionSpans: [AttributionSpan] = []) async -> TokenUsageSnapshot {
        if !force, let snap = lastSnapshot, Date().timeIntervalSince(lastScanAt) < 2.5 {
            return snap
        }
        if let running = inFlightTask {
            return await running.value
        }
        let task = Task { () -> TokenUsageSnapshot in
            self.performScan(attributionSpans: attributionSpans)
        }
        inFlightTask = task
        let result = await task.value
        inFlightTask = nil
        lastSnapshot = result
        lastScanAt = Date()
        return result
    }

    private func performScan(attributionSpans: [AttributionSpan]) -> TokenUsageSnapshot {
        let startedAt = Date()
        let roots = scanRoots()
        var bestByConvId: [String: (summary: ConversationUsageSummary, breakdowns: [String: ModelUsageBreakdown], calls: [TokenCallRecord])] = [:]

        for (rootURL, sourceKind) in roots {
            let summariesMeta = loadConversationSummariesIndex(rootURL: rootURL)
            let annotationsMeta = loadAnnotationsTitles(rootURL: rootURL)
            let convDir = rootURL.appendingPathComponent("conversations", isDirectory: true)
            let brainDir = rootURL.appendingPathComponent("brain", isDirectory: true)

            var allIds = Set<String>(summariesMeta.keys)
            allIds.formUnion(annotationsMeta.keys)
            if let dbFiles = try? FileManager.default.contentsOfDirectory(at: convDir, includingPropertiesForKeys: nil) {
                for f in dbFiles where f.pathExtension == "db" {
                    allIds.insert(f.deletingPathExtension().lastPathComponent)
                }
            }

            for convId in allIds {
                let dbURL = convDir.appendingPathComponent("\(convId).db")
                let transcriptURL = brainDir.appendingPathComponent("\(convId)/.system_generated/logs/transcript.jsonl")
                let fp = computeFingerprint(dbURL: dbURL, transcriptURL: transcriptURL)
                let cacheKey = "\(sourceKind)|\(convId)"

                let summary: ConversationUsageSummary
                let breakdowns: [String: ModelUsageBreakdown]
                let calls: [TokenCallRecord]

                if let hit = cacheByKey[cacheKey], hit.fingerprint == fp {
                    summary = hit.summary
                    breakdowns = hit.modelBreakdowns
                    calls = hit.calls
                } else {
                    let parsed = scanSingleConversation(
                        convId: convId,
                        sourceKind: sourceKind,
                        rootURL: rootURL,
                        dbURL: dbURL,
                        transcriptURL: transcriptURL,
                        indexMeta: summariesMeta[convId],
                        annotationMeta: annotationsMeta[convId],
                        attributionSpans: attributionSpans
                    )
                    cacheByKey[cacheKey] = CachedConversation(
                        fingerprint: fp,
                        summary: parsed.summary,
                        modelBreakdowns: parsed.breakdowns,
                        calls: parsed.calls
                    )
                    summary = parsed.summary
                    breakdowns = parsed.breakdowns
                    calls = parsed.calls
                }

                // Prefer richer evidence when same conversation exists in Desktop and CLI
                if let existing = bestByConvId[convId] {
                    if summary.exact.totalTokens > existing.summary.exact.totalTokens
                        || (summary.exact.totalTokens == existing.summary.exact.totalTokens && calls.count > existing.calls.count) {
                        bestByConvId[convId] = (summary, breakdowns, calls)
                    }
                } else {
                    bestByConvId[convId] = (summary, breakdowns, calls)
                }
            }
        }

        var convList: [ConversationUsageSummary] = []
        var allCalls: [TokenCallRecord] = []
        var aggByModel: [String: ModelUsageBreakdown] = [:]
        var grandExact = TokenTotals()
        var grandEst: UInt64 = 0
        var grandCost = 0.0
        var grandSavings = 0.0

        for (_, tuple) in bestByConvId {
            convList.append(tuple.summary)
            allCalls.append(contentsOf: tuple.calls)
            grandExact.add(tuple.summary.exact)
            grandEst &+= tuple.summary.estimatedOutputTokens
            grandCost += tuple.summary.totalCostUsd
            grandSavings += tuple.summary.cacheSavingsUsd
            for (mid, br) in tuple.breakdowns {
                var cur = aggByModel[mid] ?? ModelUsageBreakdown(modelId: mid)
                cur.exact.add(br.exact)
                cur.estimatedOutputTokens &+= br.estimatedOutputTokens
                cur.turnCount += br.turnCount
                cur.estimatedCostUsd += br.estimatedCostUsd
                cur.cacheSavingsUsd += br.cacheSavingsUsd
                aggByModel[mid] = cur
            }
        }

        convList.sort { $0.lastModifiedMs > $1.lastModifiedMs }
        allCalls.sort {
            if $0.timestampMs != $1.timestampMs { return $0.timestampMs > $1.timestampMs }
            return $0.stepIndex > $1.stepIndex
        }
        let sortedModels = aggByModel.values.sorted { $0.exact.totalTokens > $1.exact.totalTokens }
        let elapsedMs = max(1, Int(Date().timeIntervalSince(startedAt) * 1000))

        return TokenUsageSnapshot(
            scannedAtMs: Int64(Date().timeIntervalSince1970 * 1000),
            scanDurationMs: elapsedMs,
            scannedRoots: roots.map { $0.url.path },
            conversations: convList,
            calls: allCalls,
            byModel: sortedModels,
            exactTotals: grandExact,
            estimatedOutputTokens: grandEst,
            totalCostUsd: (grandCost * 10_000).rounded() / 10_000,
            totalCacheSavingsUsd: (grandSavings * 10_000).rounded() / 10_000
        )
    }

    /// On-demand lazy audit for a single conversation (turns, peak context, compactions, top tools, active files, swarm children).
    public func loadConversationAudit(conversationId: String) -> ConversationAuditDetail {
        let roots = scanRoots()
        for (rootURL, _) in roots {
            let dbURL = rootURL.appendingPathComponent("conversations/\(conversationId).db")
            let transcriptURL = rootURL.appendingPathComponent("brain/\(conversationId)/.system_generated/logs/transcript.jsonl")
            if FileManager.default.fileExists(atPath: dbURL.path) || FileManager.default.fileExists(atPath: transcriptURL.path) {
                let turns = parseTurns(convId: conversationId, rootURL: rootURL, dbURL: dbURL, transcriptURL: transcriptURL)
                var peakContext: UInt64 = 0
                var primaryModel = "gemini-3.8-flash"
                for t in turns {
                    if let ex = t.exact {
                        let ctx = ex.inputTokens &+ ex.cacheReadTokens &+ ex.cacheWriteTokens
                        if ctx > peakContext { peakContext = ctx }
                    }
                    if t.modelId != "unknown" { primaryModel = t.modelId }
                }
                let audit = parseTranscriptContextAudit(transcriptURL: transcriptURL)
                let children = findChildConversations(parentId: conversationId, rootURL: rootURL)
                return ConversationAuditDetail(
                    conversationId: conversationId,
                    turns: turns,
                    peakContextTokens: peakContext,
                    contextWindowLimit: TokenPricing.contextWindowLimit(for: primaryModel),
                    compactionStepIndices: audit.compactions,
                    topTools: audit.topTools,
                    activeFiles: audit.activeFiles,
                    childConversationIds: children
                )
            }
        }
        return ConversationAuditDetail(
            conversationId: conversationId,
            turns: [],
            peakContextTokens: 0,
            contextWindowLimit: 256_000,
            compactionStepIndices: [],
            topTools: [],
            activeFiles: [],
            childConversationIds: []
        )
    }

    /// Compute Quota Calibration + 14-Day Pro Forecast combining SQLite quota history & scanned token usage.
    /// Aligns token spend strictly to the exact `[obsMinMs, obsMaxMs]` window observed in SQLite quota history
    /// (preventing multi-month cumulative token spend from inflating single-account capacity estimates).
    public func computeCalibrationAndForecast(
        accounts: [Account],
        snapshot: TokenUsageSnapshot,
        attributionSpans: [AttributionSpan],
        windowDays: Int = 14
    ) -> (calibration: QuotaCalibrationResult, forecast: ProQuotaForecastResult) {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        let sinceMs = nowMs - Int64(max(1, min(180, windowDays))) * 24 * 3600 * 1000
        let obs = (try? quotaHistoryStore.query(sinceMs: sinceMs)) ?? []

        // Include all enabled paid accounts (PRO + ULTRA), weighted by their capacity multiplier relative to 1x Pro.
        let paidAccounts = accounts.filter { acc in
            guard !acc.disabled && !acc.pendingOAuth else { return false }
            let tier = TierNormalizer.normalize(acc.quota?.subscriptionTier ?? acc.quota?.tierId)
            return tier.tierClass == .pro || tier.tierClass == .ultra
        }
        let inScopeAccounts = paidAccounts.isEmpty ? accounts : paidAccounts
        let inScopeIds = Set(inScopeAccounts.map(\.id))

        var accountMultipliers: [String: Double] = [:]
        for acc in inScopeAccounts {
            let tier = TierNormalizer.normalize(acc.quota?.subscriptionTier ?? acc.quota?.tierId)
            let m = PaidAccountRunwayEngine.capacityMultiplier(for: tier)
            accountMultipliers[acc.id] = m > 0 ? m : 1.0
        }

        // Determine exact time span covered by quota observations for in-scope paid accounts.
        let relevantMetrics: Set<String> = ["gemini-weekly", "gemini-5h", "3p-weekly", "3p-5h"]
        let inScopeWindowObs = obs.filter { inScopeIds.contains($0.accountId) && relevantMetrics.contains($0.metric) }
        let obsMinMs = inScopeWindowObs.map(\.observedAt).min()
        let obsMaxMs = inScopeWindowObs.map(\.observedAt).max()

        let calWindowStartMs: Int64
        let calWindowEndMs: Int64
        if let lo = obsMinMs, let hi = obsMaxMs, hi > lo {
            calWindowStartMs = max(sinceMs, lo)
            calWindowEndMs = min(nowMs, hi)
        } else {
            calWindowStartMs = sinceMs
            calWindowEndMs = nowMs
        }

        // Aggregate per-model token spend strictly inside `[calWindowStartMs, calWindowEndMs]` for calibration,
        // and inside `[sinceMs, nowMs]` (14d) for forecast.
        let byModelCalibrated = Self.aggregateModels(calls: snapshot.calls, fromMs: calWindowStartMs, toMs: calWindowEndMs)
        let byModel14d = Self.aggregateModels(calls: snapshot.calls, fromMs: sinceMs, toMs: nowMs)

        let windowConvs = snapshot.conversations.filter { $0.lastModifiedMs >= calWindowStartMs && $0.lastModifiedMs <= calWindowEndMs }
        let attributedCount = windowConvs.filter { $0.attributedAccountId != nil }.count
        let coverage = windowConvs.isEmpty ? 0.0 : Double(attributedCount) / Double(windowConvs.count)

        let remSum = inScopeAccounts.reduce(0.0) { accSum, a in
            let effQ = a.quota.map { QuotaProjection.effectiveAt($0, nowMs: nowMs) }
            let wins = (effQ?.quotaSummaryGroups ?? []).flatMap(\.windows)
            let wk = wins.first { $0.id.lowercased().contains("gemini") && $0.period.lowercased().contains("week") }
            let weight = accountMultipliers[a.id] ?? 1.0
            return accSum + (Double(wk?.percentage ?? 0) / 100.0) * weight
        }

        let cal = QuotaCalibrationEngine.calibrate(
            observations: obs,
            inScopeAccountIds: inScopeIds,
            accountMultipliers: accountMultipliers,
            byModel: byModelCalibrated,
            attributionCoverageRatio: coverage,
            windowStartMs: calWindowStartMs,
            windowEndMs: calWindowEndMs,
            currentRemainingFractionSum: remSum,
            nowMs: nowMs
        )

        let forecast = QuotaForecastEngine.forecast14Days(
            accounts: accounts,
            calibration: cal,
            byModel14d: byModel14d,
            nowMs: nowMs
        )
        return (cal, forecast)
    }

    private static func aggregateModels(
        calls: [TokenCallRecord],
        fromMs: Int64,
        toMs: Int64
    ) -> [ModelUsageBreakdown] {
        var agg: [String: ModelUsageBreakdown] = [:]
        for call in calls {
            guard call.timestampMs >= fromMs && call.timestampMs <= toMs else { continue }
            var cur = agg[call.modelId] ?? ModelUsageBreakdown(modelId: call.modelId)
            cur.exact.add(call.exact)
            cur.estimatedOutputTokens &+= call.estimatedOutputTokens
            cur.turnCount += 1
            let cost = call.costUsd > 0
                ? call.costUsd
                : (call.exact.totalTokens > 0
                    ? TokenPricing.calculateCost(totals: call.exact, modelId: call.modelId, timestampMs: call.timestampMs).costUsd
                    : 0)
            cur.estimatedCostUsd += cost
            cur.cacheSavingsUsd += call.cacheSavingsUsd
            agg[call.modelId] = cur
        }
        return agg.values.sorted { $0.exact.totalTokens > $1.exact.totalTokens }
    }

    // MARK: - Private Read-Only Parsers

    private struct SummaryIndexMeta {
        let title: String?
        let stepCount: Int
        let lastModifiedMs: Int64
        let workspaceUri: String?
        let parentId: String?
        let nestingDepth: Int
    }

    private func loadConversationSummariesIndex(rootURL: URL) -> [String: SummaryIndexMeta] {
        let dbURL = rootURL.appendingPathComponent("conversation_summaries.db")
        guard FileManager.default.fileExists(atPath: dbURL.path),
              let ro = try? SQLiteDatabase(url: dbURL, readOnly: true, busyTimeoutMs: 250) else {
            return [:]
        }
        var parents: [String: String] = [:]
        if let pRows = try? ro.query("SELECT conversation_id, parent_id FROM conversation_parents", map: { ($0.string(0) ?? "", $0.string(1) ?? "") }) {
            for (c, p) in pRows where !c.isEmpty && !p.isEmpty { parents[c] = p }
        }

        var map: [String: SummaryIndexMeta] = [:]
        let richRows = try? ro.query(
            "SELECT conversation_id, title, step_count, last_modified_time, workspace_uris, parent_conversation_id, nesting_depth FROM conversation_summaries",
            map: { row in
                (
                    id: row.string(0) ?? "",
                    title: row.string(1),
                    steps: row.int(2),
                    mtime: row.int64(3),
                    ws: row.string(4),
                    parent: row.string(5),
                    depth: row.int(6)
                )
            }
        )
        if let richRows {
            for r in richRows where !r.id.isEmpty {
                let mtimeMs = r.mtime > 10_000_000_000 ? r.mtime : (r.mtime * 1000)
                let parentVal = (r.parent?.isEmpty == false ? r.parent : nil) ?? parents[r.id]
                map[r.id] = SummaryIndexMeta(
                    title: r.title,
                    stepCount: r.steps,
                    lastModifiedMs: mtimeMs,
                    workspaceUri: r.ws,
                    parentId: parentVal,
                    nestingDepth: r.depth
                )
            }
        } else if let legacyRows = try? ro.query(
            "SELECT conversation_id, title, step_count, last_modified_time, workspace_uris, parent_conversation_id FROM conversation_summaries",
            map: { row in
                (
                    id: row.string(0) ?? "",
                    title: row.string(1),
                    steps: row.int(2),
                    mtime: row.int64(3),
                    ws: row.string(4),
                    parent: row.string(5)
                )
            }
        ) {
            for r in legacyRows where !r.id.isEmpty {
                let mtimeMs = r.mtime > 10_000_000_000 ? r.mtime : (r.mtime * 1000)
                let parentVal = (r.parent?.isEmpty == false ? r.parent : nil) ?? parents[r.id]
                map[r.id] = SummaryIndexMeta(
                    title: r.title,
                    stepCount: r.steps,
                    lastModifiedMs: mtimeMs,
                    workspaceUri: r.ws,
                    parentId: parentVal,
                    nestingDepth: 0
                )
            }
        }
        return map
    }

    private func loadAnnotationsTitles(rootURL: URL) -> [String: (title: String?, lastViewMs: Int64?)] {
        let dir = rootURL.appendingPathComponent("annotations", isDirectory: true)
        guard let files = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil) else { return [:] }
        var map: [String: (String?, Int64?)] = [:]
        let titleRegex = try? NSRegularExpression(pattern: #"title\s*:\s*"((?:\\.|[^"\\])*)""#)
        let timeRegex = try? NSRegularExpression(pattern: #"last_user_view_time\s*:\s*\{[^}]*?seconds\s*:\s*(\d+)"#)

        for f in files where f.pathExtension == "pbtxt" {
            let cid = f.deletingPathExtension().lastPathComponent
            guard let text = try? String(contentsOf: f, encoding: .utf8) else { continue }
            let ns = text as NSString
            let range = NSRange(location: 0, length: ns.length)
            var title: String?
            if let m = titleRegex?.firstMatch(in: text, range: range), m.numberOfRanges >= 2 {
                title = unescapePbtxt(ns.substring(with: m.range(at: 1)))
            }
            var ms: Int64?
            if let m = timeRegex?.firstMatch(in: text, range: range), m.numberOfRanges >= 2,
               let sec = Int64(ns.substring(with: m.range(at: 1))) {
                ms = sec * 1000
            }
            map[cid] = (title, ms)
        }
        return map
    }

    private func scanSingleConversation(
        convId: String,
        sourceKind: String,
        rootURL: URL,
        dbURL: URL,
        transcriptURL: URL,
        indexMeta: SummaryIndexMeta?,
        annotationMeta: (title: String?, lastViewMs: Int64?)?,
        attributionSpans: [AttributionSpan]
    ) -> (summary: ConversationUsageSummary, breakdowns: [String: ModelUsageBreakdown], calls: [TokenCallRecord]) {
        let turns = parseTurns(convId: convId, rootURL: rootURL, dbURL: dbURL, transcriptURL: transcriptURL)
        var isSwarm = false
        var stepCount = indexMeta?.stepCount ?? turns.count
        var createdMs: Int64 = turns.first?.timestampMs ?? 0

        if FileManager.default.fileExists(atPath: dbURL.path),
           let ro = try? SQLiteDatabase(url: dbURL, readOnly: true, busyTimeoutMs: 250) {
            if let swarmHit = try? ro.query(
                "SELECT 1 FROM trajectory_metadata_blob WHERE id = 'main' AND instr(data, X'4e617469766520737761726d20776f726b6572') > 0 LIMIT 1",
                map: { $0.int(0) }
            ), !swarmHit.isEmpty {
                isSwarm = true
            }
            if let sc = (try? ro.query("SELECT IFNULL(MAX(idx)+1, 0) FROM steps", map: { $0.int(0) }))?.first, sc > 0 {
                stepCount = sc
            }
            if let firstMeta = (try? ro.query("SELECT metadata FROM steps WHERE idx = 0 LIMIT 1", map: { $0.blob(0) }))?.first ?? nil,
               let ts = TokenUsageProto.decodeStepMetadata(firstMeta).timestampMs {
                createdMs = ts
            }
        }

        let wsInfo = Self.parseWorkspaceInfo(from: indexMeta?.workspaceUri)
        let sessionType: ConversationSessionType
        if isSwarm || (indexMeta?.parentId?.isEmpty == false) || (indexMeta?.nestingDepth ?? 0) > 0 {
            sessionType = .subagent
        } else if sourceKind == "desktop" || sourceKind == "cli" {
            sessionType = .main
        } else {
            sessionType = .other
        }

        let title = (annotationMeta?.title?.isEmpty == false ? annotationMeta!.title! : (indexMeta?.title?.isEmpty == false ? indexMeta!.title! : String(convId.prefix(12))))

        var exact = TokenTotals()
        var estOut: UInt64 = 0
        var totalCost = 0.0
        var totalSavings = 0.0
        var breakdowns: [String: ModelUsageBreakdown] = [:]
        var lastTurnMs: Int64 = 0
        var callRecords: [TokenCallRecord] = []
        callRecords.reserveCapacity(turns.count)

        let fallbackTsMs = max(indexMeta?.lastModifiedMs ?? 0, annotationMeta?.lastViewMs ?? 0)

        for t in turns {
            let effectiveTs = t.timestampMs > 0 ? t.timestampMs : fallbackTsMs
            if effectiveTs > lastTurnMs { lastTurnMs = effectiveTs }
            if let ex = t.exact { exact.add(ex) }
            estOut &+= t.estimatedOutputTokens
            totalCost += t.costUsd
            totalSavings += t.cacheSavingsUsd

            var br = breakdowns[t.modelId] ?? ModelUsageBreakdown(modelId: t.modelId)
            if let ex = t.exact { br.exact.add(ex) }
            br.estimatedOutputTokens &+= t.estimatedOutputTokens
            br.turnCount += 1
            br.estimatedCostUsd += t.costUsd
            br.cacheSavingsUsd += t.cacheSavingsUsd
            breakdowns[t.modelId] = br

            callRecords.append(TokenCallRecord(
                conversationId: convId,
                conversationTitle: title,
                sessionType: sessionType,
                sourceKind: sourceKind,
                workspaceName: wsInfo.name,
                workspacePath: wsInfo.path,
                stepIndex: t.stepIndex,
                timestampMs: effectiveTs,
                modelId: t.modelId,
                exact: t.exact ?? TokenTotals(),
                estimatedOutputTokens: t.estimatedOutputTokens,
                costUsd: t.costUsd,
                cacheSavingsUsd: t.cacheSavingsUsd,
                ttftSeconds: t.ttftSeconds
            ))
        }

        let lastModMs = max(indexMeta?.lastModifiedMs ?? 0, max(annotationMeta?.lastViewMs ?? 0, lastTurnMs))
        let primaryModel = breakdowns.values.max(by: { $0.exact.totalTokens < $1.exact.totalTokens })?.modelId ?? "unknown"

        // Match attribution span
        let attrAccountId = attributionSpans.first { span in
            lastModMs >= span.startMs && lastModMs <= span.endMs
        }?.accountId

        let summary = ConversationUsageSummary(
            id: convId,
            title: title,
            sourceKind: sourceKind,
            workspaceUri: indexMeta?.workspaceUri,
            workspaceName: wsInfo.name,
            workspacePath: wsInfo.path,
            parentConversationId: indexMeta?.parentId,
            isSwarmWorker: isSwarm,
            sessionType: sessionType,
            stepCount: stepCount,
            callCount: callRecords.count,
            createdAtMs: createdMs,
            lastModifiedMs: lastModMs,
            exact: exact,
            estimatedOutputTokens: estOut,
            totalCostUsd: (totalCost * 10_000).rounded() / 10_000,
            cacheSavingsUsd: (totalSavings * 10_000).rounded() / 10_000,
            primaryModelId: primaryModel,
            modelsUsed: Array(breakdowns.keys).sorted(),
            attributedAccountId: attrAccountId
        )
        return (summary, breakdowns, callRecords)
    }

    public static func parseWorkspaceInfo(from raw: String?) -> (name: String, path: String) {
        guard let raw else { return ("未关联工作区", "") }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return ("未关联工作区", "") }

        var firstEntry = trimmed
        if trimmed.hasPrefix("["),
           let data = trimmed.data(using: .utf8),
           let arr = try? JSONSerialization.jsonObject(with: data) as? [String],
           let first = arr.first(where: { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
            firstEntry = first
        } else if trimmed.contains("\n") {
            firstEntry = trimmed.components(separatedBy: .newlines).first(where: { !$0.isEmpty }) ?? trimmed
        }

        let normalizedPath: String
        if firstEntry.lowercased().hasPrefix("file://"), let url = URL(string: firstEntry) {
            normalizedPath = url.path
        } else if firstEntry.lowercased().hasPrefix("file://") {
            let stripped = String(firstEntry.dropFirst("file://".count))
            normalizedPath = stripped.removingPercentEncoding ?? stripped
        } else {
            normalizedPath = firstEntry.removingPercentEncoding ?? firstEntry
        }

        let cleanPath = normalizedPath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanPath.isEmpty else { return ("未关联工作区", "") }
        let name = URL(fileURLWithPath: cleanPath).lastPathComponent
        return (name.isEmpty ? cleanPath : name, cleanPath)
    }

    private func parseTurns(convId: String, rootURL: URL, dbURL: URL, transcriptURL: URL) -> [TurnUsageRecord] {
        var turns: [TurnUsageRecord] = []
        var seenMessageHashes = Set<TokenUsageProto.Hash128>()

        if FileManager.default.fileExists(atPath: dbURL.path),
           let ro = try? SQLiteDatabase(url: dbURL, readOnly: true, busyTimeoutMs: 250) {
            // Query only step_type = 15 (Planner Response) to skip large overflow payloads
            let stepRows = (try? ro.query(
                "SELECT idx, metadata FROM steps WHERE step_type = 15 ORDER BY idx ASC",
                map: { (idx: $0.int(0), meta: $0.blob(1)) }
            )) ?? []

            var genByStep: [Int: TokenUsageProto.GenMetadataRecord] = [:]
            var needsGenMeta = false
            var parsedSteps: [(Int, TokenUsageProto.StepMetadataRecord)] = []
            for row in stepRows {
                let meta = row.meta.map(TokenUsageProto.decodeStepMetadata) ?? TokenUsageProto.StepMetadataRecord()
                if meta.usage == nil || meta.usage?.modelEnum == nil {
                    needsGenMeta = true
                }
                parsedSteps.append((row.idx, meta))
            }

            if needsGenMeta,
               let genRows = try? ro.query("SELECT data FROM gen_metadata", map: { $0.blob(0) }) {
                for blob in genRows.compactMap({ $0 }) {
                    let g = TokenUsageProto.decodeGenMetadata(blob)
                    for stepIdx in g.stepIndices {
                        genByStep[stepIdx] = g
                    }
                }
            }

            for (idx, meta) in parsedSteps {
                let gen = genByStep[idx]
                let usage = meta.usage ?? gen?.usage
                let tsMs = meta.timestampMs ?? 0

                if let u = usage {
                    if let mid = u.messageId {
                        let hash = TokenUsageProto.hashMessageId(mid)
                        guard seenMessageHashes.insert(hash).inserted else { continue }
                    }
                    let modelId = TokenPricing.resolveModelId(
                        friendlyModel: nil,
                        responseModel: gen?.responseModel,
                        modelEnum: u.modelEnum ?? gen?.modelEnumNumeric ?? meta.fallbackModelEnum,
                        placeholder: gen?.modelEnumPlaceholder
                    )
                    let totals = TokenTotals(
                        inputTokens: u.inputTokens,
                        outputTokens: u.outputTokens,
                        thinkingTokens: u.thinkingTokens,
                        cacheReadTokens: u.cacheReadTokens,
                        cacheWriteTokens: u.cacheWriteTokens
                    )
                    let (cost, savings) = TokenPricing.calculateCost(totals: totals, modelId: modelId, timestampMs: tsMs > 0 ? tsMs : nil)
                    turns.append(TurnUsageRecord(
                        stepIndex: idx,
                        timestampMs: tsMs,
                        modelId: modelId,
                        exact: totals,
                        estimatedOutputTokens: 0,
                        ttftSeconds: gen?.ttftSeconds,
                        streamingDurationSeconds: gen?.streamingDurationSeconds,
                        costUsd: cost,
                        cacheSavingsUsd: savings,
                        messageId: u.messageId
                    ))
                } else {
                    // Heuristic fallback on step_payload length (never mixed into Exact)
                    let payloadLen = (try? ro.query("SELECT LENGTH(step_payload) FROM steps WHERE idx = ?", bindings: [.int(Int64(idx))], map: { $0.int64(0) }))?.first ?? 0
                    let est = UInt64(max(1, (payloadLen + 3) / 4))
                    let modelId = TokenPricing.resolveModelId(
                        friendlyModel: nil,
                        responseModel: gen?.responseModel,
                        modelEnum: gen?.modelEnumNumeric ?? meta.fallbackModelEnum,
                        placeholder: gen?.modelEnumPlaceholder
                    )
                    turns.append(TurnUsageRecord(
                        stepIndex: idx,
                        timestampMs: tsMs,
                        modelId: modelId,
                        exact: nil,
                        estimatedOutputTokens: est,
                        ttftSeconds: gen?.ttftSeconds,
                        streamingDurationSeconds: gen?.streamingDurationSeconds
                    ))
                }
            }
        }

        // Fallback to transcript.jsonl if db yielded no turns
        if turns.isEmpty, let content = try? String(contentsOf: transcriptURL, encoding: .utf8) {
            for line in content.components(separatedBy: .newlines) where !line.isEmpty {
                guard let data = line.data(using: .utf8),
                      let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      (obj["type"] as? String) == "PLANNER_RESPONSE" else { continue }
                let idx = obj["step_index"] as? Int ?? turns.count
                let model = (obj["model"] as? String)?.lowercased() ?? "unknown"
                let tsMs: Int64 = (obj["created_at"] as? String).flatMap(QuotaProjection.parseRFC3339Ms) ?? 0
                if let inTok = obj["input_tokens"] as? NSNumber {
                    let outTok = (obj["response_output_tokens"] as? NSNumber ?? obj["output_tokens"] as? NSNumber)?.uint64Value ?? 0
                    let thinkTok = (obj["thinking_tokens"] as? NSNumber)?.uint64Value ?? 0
                    let crTok = (obj["cache_read_tokens"] as? NSNumber)?.uint64Value ?? 0
                    let cwTok = (obj["cache_write_tokens"] as? NSNumber)?.uint64Value ?? 0
                    let totals = TokenTotals(inputTokens: inTok.uint64Value, outputTokens: outTok, thinkingTokens: thinkTok, cacheReadTokens: crTok, cacheWriteTokens: cwTok)
                    let (cost, savings) = TokenPricing.calculateCost(totals: totals, modelId: model, timestampMs: tsMs > 0 ? tsMs : nil)
                    turns.append(TurnUsageRecord(stepIndex: idx, timestampMs: tsMs, modelId: model, exact: totals, costUsd: cost, cacheSavingsUsd: savings))
                }
            }
        }

        return turns
    }

    private func parseTranscriptContextAudit(transcriptURL: URL) -> (compactions: [Int], topTools: [(String, Int)], activeFiles: [String]) {
        guard let content = try? String(contentsOf: transcriptURL, encoding: .utf8) else {
            return ([], [], [])
        }
        var compactions: [Int] = []
        var toolCounts: [String: Int] = [:]
        var files: [String] = []
        var seenFiles = Set<String>()

        for line in content.components(separatedBy: .newlines) where !line.isEmpty {
            guard let data = line.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let type = obj["type"] as? String else { continue }
            let idx = obj["step_index"] as? Int ?? 0
            if type == "CHECKPOINT" || type == "CONTEXT_COMPACTION" {
                compactions.append(idx)
            } else if type == "PLANNER_RESPONSE", let calls = obj["tool_calls"] as? [[String: Any]] {
                for call in calls {
                    if let name = call["name"] as? String ?? (call["function"] as? [String: Any])?["name"] as? String {
                        toolCounts[name, default: 0] += 1
                    }
                    if let args = call["arguments"] as? [String: Any],
                       let p = (args["Path"] as? String ?? args["path"] as? String), !p.isEmpty,
                       seenFiles.insert(p).inserted {
                        files.append(p)
                    }
                }
            }
        }
        let topTools = toolCounts.sorted { $0.value > $1.value }.prefix(12).map { ($0.key, $0.value) }
        return (compactions, topTools, Array(files.suffix(15)))
    }

    private func findChildConversations(parentId: String, rootURL: URL) -> [String] {
        var children = Set<String>()
        let membersURL = rootURL.appendingPathComponent("brain/\(parentId)/.system_generated/swarm/members.json")
        if let data = try? Data(contentsOf: membersURL),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let arr = obj["members"] as? [[String: Any]] {
                for m in arr {
                    if let cid = m["conversation_id"] as? String, cid != parentId { children.insert(cid) }
                }
            } else if let dict = obj["members"] as? [String: [String: Any]] {
                for (_, m) in dict {
                    if let cid = m["conversation_id"] as? String, cid != parentId { children.insert(cid) }
                }
            }
        }
        return Array(children).sorted()
    }

    private func computeFingerprint(dbURL: URL, transcriptURL: URL) -> FileFingerprint {
        func statFile(_ u: URL) -> (UInt64, Int64) {
            guard let attrs = try? FileManager.default.attributesOfItem(atPath: u.path) else { return (0, 0) }
            let size = (attrs[.size] as? NSNumber)?.uint64Value ?? 0
            let mdate = (attrs[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
            return (size, Int64(mdate * 1000))
        }
        let dbS = statFile(dbURL)
        let walS = statFile(URL(fileURLWithPath: dbURL.path + "-wal"))
        let trS = statFile(transcriptURL)
        return FileFingerprint(
            dbSize: dbS.0, dbMtimeMs: dbS.1,
            walSize: walS.0, walMtimeMs: walS.1,
            transcriptSize: trS.0, transcriptMtimeMs: trS.1
        )
    }

    private func unescapePbtxt(_ s: String) -> String {
        s.replacingOccurrences(of: "\\n", with: "\n")
            .replacingOccurrences(of: "\\t", with: "\t")
            .replacingOccurrences(of: "\\\"", with: "\"")
            .replacingOccurrences(of: "\\\\", with: "\\")
    }
}
