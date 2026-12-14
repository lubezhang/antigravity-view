import Foundation

public struct AutoSwitchDecision: Sendable, Equatable {
    public let shouldSwitch: Bool
    public let triggerReason: String?
    public let hitGroupId: String?
    public let effectiveThreshold: Int?
    public let currentCredits: Double?
    public let candidateAccount: Account?
    public let eligibleCandidateCount: Int
}

public struct QuotaAlertDecision: Sendable, Equatable {
    public let shouldAlert: Bool
    public let lowModels: [(name: String, percentage: Int)]
    public let recommendedAccount: Account?

    public static func == (lhs: QuotaAlertDecision, rhs: QuotaAlertDecision) -> Bool {
        lhs.shouldAlert == rhs.shouldAlert
            && lhs.recommendedAccount?.id == rhs.recommendedAccount?.id
            && lhs.lowModels.count == rhs.lowModels.count
    }
}

/// Smart Auto-Switch & Quota Alert evaluator with exact threshold hierarchy, anti-pingpong strict `>`, and sorting comparator.
public enum AutoSwitchEngine {
    public struct GroupMetric: Sendable {
        public let groupId: String
        public let family: QuotaFamily
        public let percentage: Int
        public let fiveHour: Int?
        public let weekly: Int?
        public let other: Int?
    }

    public static func evaluate(
        current: Account,
        allAccounts: [Account],
        config: AutoSwitchConfig,
        groupSettings: ModelGroupSettings,
        accountGroups: [AccountGroup],
        excludedAccountIds: Set<String> = [],
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)
    ) -> AutoSwitchDecision {
        guard config.enabled else {
            return AutoSwitchDecision(shouldSwitch: false, triggerReason: nil, hitGroupId: nil, effectiveThreshold: nil, currentCredits: nil, candidateAccount: nil, eligibleCandidateCount: 0)
        }

        let monitoredPoolIds = resolveMonitoredAccountIds(allAccounts: allAccounts, config: config, accountGroups: accountGroups)
        guard monitoredPoolIds.contains(current.id) else {
            return AutoSwitchDecision(shouldSwitch: false, triggerReason: nil, hitGroupId: nil, effectiveThreshold: nil, currentCredits: nil, candidateAccount: nil, eligibleCandidateCount: 0)
        }

        let projectedCurrent = current.disabled ? current : projectAccount(current, nowMs: nowMs)
        let monitoredGroups = resolveMonitoredGroups(for: projectedCurrent, config: config, groupSettings: groupSettings)

        // Check hard faults first
        var triggerReason: String?
        var hitGroupId: String?
        var hitThreshold: Int?
        let curCredits = projectedCurrent.quota?.totalAvailableCredits

        if projectedCurrent.disabled {
            triggerReason = "current_disabled"
        } else if projectedCurrent.quota?.isForbidden == true {
            triggerReason = "current_quota_forbidden"
        } else if let curQuota = projectedCurrent.quota, !curQuota.quotaDataStale {
            var groupHit: (String, Int)?
            for gm in monitoredGroups {
                if let limit = checkGroupTriggered(gm, config: config) {
                    groupHit = (gm.groupId, limit)
                    break
                }
            }
            let creditsHit = config.creditsEnabled && (curCredits.map { $0 <= Double(max(0, config.creditsThreshold)) } ?? false)

            if let (gid, limit) = groupHit, creditsHit {
                triggerReason = "group_and_credits_below_threshold"
                hitGroupId = gid
                hitThreshold = limit
            } else if let (gid, limit) = groupHit {
                triggerReason = "group_below_threshold"
                hitGroupId = gid
                hitThreshold = limit
            } else if creditsHit {
                triggerReason = "credits_below_threshold"
                hitThreshold = max(0, config.creditsThreshold)
            }
        }

        guard let reason = triggerReason else {
            return AutoSwitchDecision(shouldSwitch: false, triggerReason: nil, hitGroupId: nil, effectiveThreshold: nil, currentCredits: curCredits, candidateAccount: nil, eligibleCandidateCount: 0)
        }

        let allowsCreditsOnly = config.creditsEnabled && !config.claudeEnabled && !config.antigravityEnabled
        let monitoredIds = monitoredGroups.map(\.groupId)

        let candidates: [(account: Account, rankPct: Double, credits: Double)] = allAccounts.compactMap { raw in
            guard raw.id != current.id,
                  monitoredPoolIds.contains(raw.id),
                  !excludedAccountIds.contains(raw.id),
                  !raw.disabled,
                  !raw.pendingOAuth,
                  !raw.isVerificationRequired,
                  !raw.isSubscriptionRequired,
                  !raw.isTosViolation else {
                return nil
            }
            if let qerr = raw.quotaError, isExplicitQuotaDenial(qerr) { return nil }

            let acc = projectAccount(raw, nowMs: nowMs)
            guard let q = acc.quota, !q.isForbidden, !q.quotaDataStale else { return nil }
            if q.models.isEmpty && !(allowsCreditsOnly) { return nil }

            let accMetrics = resolveMonitoredGroups(for: acc, config: config, groupSettings: groupSettings)
            if !allowsCreditsOnly {
                let byId = Dictionary(uniqueKeysWithValues: accMetrics.map { ($0.groupId, $0) })
                guard !monitoredIds.isEmpty else { return nil }
                for reqId in monitoredIds {
                    guard let m = byId[reqId], isGroupSwitchReady(m, config: config) else { return nil }
                }
            }

            let accCredits = q.totalAvailableCredits
            if config.creditsEnabled {
                guard let c = accCredits, c > Double(max(0, config.creditsThreshold)) else { return nil }
            }

            let rankPct: Double
            let hasFamilyCustomization = !config.claudeEnabled || !config.antigravityEnabled || config.claudeThreshold != nil || config.antigravityThreshold != nil
            if !hasFamilyCustomization, !q.models.isEmpty {
                rankPct = Double(q.models.reduce(0) { $0 + $1.percentage }) / Double(q.models.count)
            } else if !accMetrics.isEmpty {
                rankPct = Double(accMetrics.reduce(0) { $0 + $1.percentage }) / Double(accMetrics.count)
            } else {
                rankPct = 0
            }

            return (acc, rankPct, accCredits ?? -1.0)
        }

        let sorted = candidates.sorted { lhs, rhs in
            if abs(lhs.rankPct - rhs.rankPct) > 0.0001 { return lhs.rankPct > rhs.rankPct }
            if abs(lhs.credits - rhs.credits) > 0.0001 { return lhs.credits > rhs.credits }
            return lhs.account.lastUsed < rhs.account.lastUsed
        }

        return AutoSwitchDecision(
            shouldSwitch: true,
            triggerReason: reason,
            hitGroupId: hitGroupId,
            effectiveThreshold: hitThreshold,
            currentCredits: curCredits,
            candidateAccount: sorted.first?.account,
            eligibleCandidateCount: sorted.count
        )
    }

    public static func evaluateQuotaAlert(
        current: Account,
        allAccounts: [Account],
        threshold: Int,
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)
    ) -> QuotaAlertDecision {
        guard !current.disabled, let rawQuota = current.quota else {
            return QuotaAlertDecision(shouldAlert: false, lowModels: [], recommendedAccount: nil)
        }
        let q = QuotaProjection.effectiveAt(rawQuota, nowMs: nowMs)
        let lowModels: [(String, Int)]
        if q.isForbidden {
            lowModels = [("all", 0)]
        } else {
            lowModels = q.models
                .filter { $0.percentage <= threshold }
                .map { ($0.displayName ?? $0.name, $0.percentage) }
        }
        guard !lowModels.isEmpty else {
            return QuotaAlertDecision(shouldAlert: false, lowModels: [], recommendedAccount: nil)
        }

        let recommendation = pickRecommendedAccount(excluding: current.id, allAccounts: allAccounts, nowMs: nowMs)
        return QuotaAlertDecision(shouldAlert: true, lowModels: lowModels, recommendedAccount: recommendation)
    }

    public static func pickRecommendedAccount(
        excluding currentId: String?,
        allAccounts: [Account],
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)
    ) -> Account? {
        allAccounts
            .filter { $0.id != currentId && !$0.disabled && !$0.pendingOAuth }
            .compactMap { raw -> (Account, Double)? in
                let acc = projectAccount(raw, nowMs: nowMs)
                guard let q = acc.quota, !q.isForbidden, !q.models.isEmpty else { return nil }
                let avg = Double(q.models.reduce(0) { $0 + $1.percentage }) / Double(q.models.count)
                return (acc, avg)
            }
            .sorted { lhs, rhs in
                if abs(lhs.1 - rhs.1) > 0.0001 { return lhs.1 > rhs.1 }
                return lhs.0.lastUsed < rhs.0.lastUsed
            }
            .first?.0
    }

    public static func isExplicitQuotaDenial(_ error: QuotaErrorInfo) -> Bool {
        let reason = (error.reason ?? "").uppercased()
        if reason == "VALIDATION_REQUIRED" || reason == "SUBSCRIPTION_REQUIRED" || reason == "TOS_VIOLATION" {
            return true
        }
        if let v = error.validationUrl, !v.isEmpty { return true }
        return false
    }

    // MARK: - Internal Helpers

    private static func projectAccount(_ acc: Account, nowMs: Int64) -> Account {
        var copy = acc
        if let q = acc.quota {
            copy.quota = QuotaProjection.effectiveAt(q, nowMs: nowMs)
        }
        return copy
    }

    private static func resolveMonitoredAccountIds(
        allAccounts: [Account],
        config: AutoSwitchConfig,
        accountGroups: [AccountGroup]
    ) -> Set<String> {
        if config.accountScopeMode == .allAccounts {
            return Set(allAccounts.map(\.id))
        }
        var allowed = Set(config.selectedAccountIds)
        if !config.selectedTags.isEmpty {
            let tagSet = Set(config.selectedTags.map { $0.lowercased() })
            for acc in allAccounts where !Set(acc.tags).isDisjoint(with: tagSet) {
                allowed.insert(acc.id)
            }
        }
        if !config.selectedAccountGroupIds.isEmpty {
            let gidSet = Set(config.selectedAccountGroupIds)
            for grp in accountGroups where gidSet.contains(grp.id) {
                allowed.formUnion(grp.accountIds)
            }
        }
        return allowed
    }

    private static func isFamilyEnabled(_ family: QuotaFamily, config: AutoSwitchConfig) -> Bool {
        switch family {
        case .claude: return config.claudeEnabled
        case .gemini, .carbon: return config.antigravityEnabled
        case .other: return true
        }
    }

    private static func familyOverrideThreshold(_ family: QuotaFamily, config: AutoSwitchConfig) -> Int? {
        switch family {
        case .claude: return config.claudeThreshold.map { max(0, min(100, $0)) }
        case .gemini, .carbon: return config.antigravityThreshold.map { max(0, min(100, $0)) }
        case .other: return nil
        }
    }

    /// Strict priority: family override > 5h/weekly window thresholds > global threshold.
    private static func checkGroupTriggered(_ group: GroupMetric, config: AutoSwitchConfig) -> Int? {
        let globalLimit = max(0, min(100, config.threshold))
        if let famLimit = familyOverrideThreshold(group.family, config: config) {
            return group.percentage <= famLimit ? famLimit : nil
        }
        if config.windowThresholdsEnabled {
            let h5Limit = max(0, min(100, config.fiveHourThreshold))
            let wkLimit = max(0, min(100, config.weeklyThreshold))
            if let h5 = group.fiveHour, h5 <= h5Limit { return h5Limit }
            if let wk = group.weekly, wk <= wkLimit { return wkLimit }
            if let ot = group.other, ot <= globalLimit { return globalLimit }
            if group.fiveHour == nil && group.weekly == nil && group.percentage <= globalLimit {
                return globalLimit
            }
            return nil
        }
        return group.percentage <= globalLimit ? globalLimit : nil
    }

    /// Anti-pingpong strict `>`: candidate must be > 0 AND strictly greater than effective threshold.
    private static func isGroupSwitchReady(_ group: GroupMetric, config: AutoSwitchConfig) -> Bool {
        let globalLimit = max(0, min(100, config.threshold))
        if let famLimit = familyOverrideThreshold(group.family, config: config) {
            return group.percentage > 0 && group.percentage > famLimit
        }
        if config.windowThresholdsEnabled {
            let h5Limit = max(0, min(100, config.fiveHourThreshold))
            let wkLimit = max(0, min(100, config.weeklyThreshold))
            var checked = false
            if let h5 = group.fiveHour {
                checked = true
                if !(h5 > 0 && h5 > h5Limit) { return false }
            }
            if let wk = group.weekly {
                checked = true
                if !(wk > 0 && wk > wkLimit) { return false }
            }
            if let ot = group.other {
                checked = true
                if !(ot > 0 && ot > globalLimit) { return false }
            }
            return checked ? true : (group.percentage > 0 && group.percentage > globalLimit)
        }
        return group.percentage > 0 && group.percentage > globalLimit
    }

    public static func resolveMonitoredGroups(
        for account: Account,
        config: AutoSwitchConfig,
        groupSettings: ModelGroupSettings
    ) -> [GroupMetric] {
        guard let quota = account.quota else { return [] }
        var metrics: [GroupMetric] = []

        if config.scopeMode == .anyGroup,
           !quota.quotaSummaryStale,
           let summaryGroups = quota.quotaSummaryGroups,
           !summaryGroups.isEmpty {
            for sg in summaryGroups where !ModelGroupSettings.isRetiredModel(sg.id) {
                let family = QuotaFamily.from(identifier: sg.id)
                guard isFamilyEnabled(family, config: config) else { continue }
                let h5Vals = sg.windows.filter { $0.period.lowercased() == "5h" }.map(\.percentage)
                let wkVals = sg.windows.filter { $0.period.lowercased().contains("week") }.map(\.percentage)
                let otherVals = sg.windows.filter { $0.period.lowercased() != "5h" && !$0.period.lowercased().contains("week") }.map(\.percentage)
                let allVals = sg.windows.map(\.percentage)
                guard let minAll = allVals.min() else { continue }
                metrics.append(GroupMetric(
                    groupId: sg.id,
                    family: family,
                    percentage: minAll,
                    fiveHour: h5Vals.min(),
                    weekly: wkVals.min(),
                    other: otherVals.min()
                ))
            }
            return metrics
        }

        // Legacy / selected_groups aggregation via group_settings
        let targetIds = config.scopeMode == .selectedGroups && !config.selectedGroupIds.isEmpty
            ? config.selectedGroupIds
            : groupSettings.groupOrder

        for gid in targetIds {
            let fam: QuotaFamily
            switch gid {
            case "g4_carbon": fam = .carbon
            case "claude_45": fam = .claude
            case "g3_pro", "g3_flash": fam = .gemini
            default: fam = QuotaFamily.from(identifier: gid)
            }
            guard isFamilyEnabled(fam, config: config) else { continue }
            let matched = quota.models.filter { groupSettings.resolveGroupId(forModel: $0.name) == gid }
            guard !matched.isEmpty else { continue }
            let avg = Int((Double(matched.reduce(0) { $0 + $1.percentage }) / Double(matched.count)).rounded())
            metrics.append(GroupMetric(groupId: gid, family: fam, percentage: avg, fiveHour: nil, weekly: nil, other: nil))
        }
        return metrics
    }
}
