import Foundation

public enum QuotaFamily: String, Sendable, CaseIterable {
    case claude
    case gemini
    case carbon
    case other

    public static func from(identifier: String) -> QuotaFamily {
        let lower = identifier.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.contains("argon") { return .other }
        if lower.contains("carbon") { return .carbon }
        if lower.hasPrefix("3p") || lower.contains("claude") || lower.contains("gpt-oss") { return .claude }
        if lower.contains("gemini") || lower.contains("hydrogen") || lower.contains("neon") || lower.contains("orchestrator") {
            return .gemini
        }
        return .other
    }
}

/// Non-destructive local quota projection (`effective_now` / `effective_at`) implementing reset recovery & weekly gating.
public enum QuotaProjection {
    private struct FamilyWeeklyState {
        var activeExhausted = false
        var expiredAndRestored = false
    }

    public static func effectiveNow(_ quota: QuotaData) -> QuotaData {
        effectiveAt(quota, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
    }

    public static func effectiveAt(_ quota: QuotaData, nowMs: Int64) -> QuotaData {
        if quota.isForbidden || quota.quotaDataStale {
            return quota
        }

        // Phase 1: gather weekly window state per family
        var weeklyByFamily: [QuotaFamily: FamilyWeeklyState] = [:]

        func observeWeekly(family: QuotaFamily, percentage: Int, resetTime: String, summaryExhausted: Bool?) {
            guard family != .other else { return }
            var st = weeklyByFamily[family] ?? FamilyWeeklyState()
            if let resetMs = parseRFC3339Ms(resetTime), resetMs <= nowMs {
                st.expiredAndRestored = true
            } else if percentage <= 0 || summaryExhausted == true {
                st.activeExhausted = true
            }
            weeklyByFamily[family] = st
        }

        if let groups = quota.quotaSummaryGroups {
            for group in groups where !ModelGroupSettings.isRetiredModel(group.id) {
                for w in group.windows where !ModelGroupSettings.isRetiredModel(w.id) && isWeeklyPeriod(w.period, id: w.id) {
                    observeWeekly(
                        family: QuotaFamily.from(identifier: w.id),
                        percentage: w.percentage,
                        resetTime: w.resetTime,
                        summaryExhausted: w.summaryExhausted
                    )
                }
            }
        }
        for model in quota.models where !ModelGroupSettings.isRetiredModel(model.name) && isSummaryWeeklyModel(model.name) {
            observeWeekly(
                family: QuotaFamily.from(identifier: model.name),
                percentage: model.percentage,
                resetTime: model.resetTime,
                summaryExhausted: model.summaryExhausted
            )
        }

        // Phase 2: project summary groups & models
        func projectBucket(
            family: QuotaFamily,
            isWeekly: Bool,
            percentage: Int,
            resetTime: String,
            summaryExhausted: Bool?
        ) -> (Int, Bool?) {
            let resetMs = parseRFC3339Ms(resetTime)
            let isExpired = resetMs.map { $0 <= nowMs } ?? false
            let weeklyState = weeklyByFamily[family] ?? FamilyWeeklyState()

            if isWeekly {
                if isExpired {
                    return (100, false)
                }
                return (percentage, summaryExhausted)
            } else {
                if weeklyState.activeExhausted {
                    if isExpired {
                        return (0, true)
                    }
                    return (percentage, summaryExhausted)
                } else {
                    let wasExhaustedWithoutReset = weeklyState.expiredAndRestored
                        && resetMs == nil
                        && (percentage <= 0 || summaryExhausted == true)
                    if isExpired || wasExhaustedWithoutReset {
                        return (100, false)
                    }
                    return (percentage, summaryExhausted)
                }
            }
        }

        var copy = quota
        if let groups = quota.quotaSummaryGroups {
            copy.quotaSummaryGroups = groups
                .filter { !ModelGroupSettings.isRetiredModel($0.id) }
                .map { group in
                    var g = group
                    g.windows = group.windows
                        .filter { !ModelGroupSettings.isRetiredModel($0.id) }
                        .map { w in
                            let fam = QuotaFamily.from(identifier: w.id)
                            let isWeekly = isWeeklyPeriod(w.period, id: w.id)
                            let (pct, exh) = projectBucket(
                                family: fam,
                                isWeekly: isWeekly,
                                percentage: w.percentage,
                                resetTime: w.resetTime,
                                summaryExhausted: w.summaryExhausted
                            )
                            var nw = w
                            nw.percentage = pct
                            nw.summaryExhausted = exh
                            return nw
                        }
                    return g
                }
        }

        copy.models = quota.models
            .filter { !ModelGroupSettings.isRetiredModel($0.name) }
            .map { m in
                let fam = QuotaFamily.from(identifier: m.name)
                let isWeekly = isSummaryWeeklyModel(m.name)
                let (pct, exh) = projectBucket(
                    family: fam,
                    isWeekly: isWeekly,
                    percentage: m.percentage,
                    resetTime: m.resetTime,
                    summaryExhausted: m.summaryExhausted
                )
                var nm = m
                nm.percentage = pct
                nm.summaryExhausted = exh
                return nm
            }

        return copy
    }

    public static func isWeeklyBlocked(family: QuotaFamily, quota: QuotaData, nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) -> Bool {
        if let groups = quota.quotaSummaryGroups {
            for g in groups {
                for w in g.windows where QuotaFamily.from(identifier: w.id) == family && isWeeklyPeriod(w.period, id: w.id) {
                    if let rms = parseRFC3339Ms(w.resetTime), rms <= nowMs { continue }
                    if w.percentage <= 0 || w.summaryExhausted == true { return true }
                }
            }
        }
        return false
    }

    public static func parseRFC3339Ms(_ raw: String) -> Int64? {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return nil }
        let f1 = ISO8601DateFormatter()
        f1.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f1.date(from: s) { return Int64(d.timeIntervalSince1970 * 1000) }
        let f2 = ISO8601DateFormatter()
        f2.formatOptions = [.withInternetDateTime]
        if let d = f2.date(from: s) { return Int64(d.timeIntervalSince1970 * 1000) }
        return nil
    }

    private static func isWeeklyPeriod(_ period: String, id: String) -> Bool {
        let p = period.lowercased()
        let i = id.lowercased()
        return p.contains("week") || p == "7d" || i.contains("weekly")
    }

    private static func isSummaryWeeklyModel(_ name: String) -> Bool {
        let l = name.lowercased()
        return l.contains(":weekly") || l.hasSuffix("-weekly")
    }
}
