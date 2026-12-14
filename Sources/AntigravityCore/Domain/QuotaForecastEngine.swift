import Foundation

/// Event-driven 14-day Pro Quota Coverage Forecast engine matching `src/utils/antigravityQuotaForecast.ts`.
public enum QuotaForecastEngine {
    private static let tokenEpsilon = 0.0001
    private static let dayMs: Int64 = 24 * 3600 * 1000
    private static let fiveHoursMs: Int64 = 5 * 3600 * 1000

    private struct AccountBudget {
        let accountId: String
        let email: String
        var weeklyRem: Double
        var weeklyResetAt: Int64?
        var shortRem: Double
        var shortResetAt: Int64?

        func nextBindingReset() -> Int64 {
            if weeklyRem < shortRem {
                return weeklyResetAt ?? Int64.max
            } else if abs(weeklyRem - shortRem) <= tokenEpsilon {
                return min(weeklyResetAt ?? Int64.max, shortResetAt ?? Int64.max)
            } else {
                return shortResetAt ?? Int64.max
            }
        }
    }

    private struct ResetEvent {
        let atMs: Int64
        let accountIndex: Int
        let isWeekly: Bool
    }

    public static func forecast14Days(
        accounts: [Account],
        calibration: QuotaCalibrationResult,
        byModel14d: [ModelUsageBreakdown],
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        calendar: Calendar = .current
    ) -> ProQuotaForecastResult {
        let startOfToday = calendar.startOfDay(for: Date(timeIntervalSince1970: Double(nowMs) / 1000.0))
        let startOfTodayMs = Int64(startOfToday.timeIntervalSince1970 * 1000)
        let nextMidnightMs = startOfTodayMs + dayMs

        func unavailable(_ reason: String) -> ProQuotaForecastResult {
            ProQuotaForecastResult(
                generatedAtMs: nowMs,
                nextRefreshAtMs: nextMidnightMs,
                dailyDemandTokens: 0,
                estimatedWeeklyPoolTokens: 0,
                estimatedShortPoolTokens: 0,
                eligibleAccountCount: 0,
                days: [],
                unavailableReason: reason
            )
        }

        // Preconditions from historical 14d calibration
        guard calibration.attributionMode == "attributed",
              calibration.mixIsObserved,
              calibration.weeklyDrop >= 10,
              calibration.fiveHourDrop >= 15 else {
            return unavailable("需要更多归因历史配额与 Token 样本（近 14 天周降幅 ≥10%、5h 降幅 ≥15%、≥50 万 Token）")
        }

        // Exclude standalone Carbon pool
        var sharedSpend = 0.0
        var sharedTokens: UInt64 = 0
        for m in byModel14d {
            let lower = m.modelId.lowercased()
            if lower.hasPrefix("gemini-") && !lower.contains("carbon") {
                sharedSpend += m.estimatedCostUsd
                sharedTokens &+= m.exact.totalTokens
            }
        }
        guard sharedTokens >= 500_000,
              let hydrogenBench = calibration.benchmarks.first(where: { $0.modelId == "gemini-4-hydrogen" }),
              hydrogenBench.blendedUsdPerMillion > 0 else {
            return unavailable("近 14 天非 Carbon Gemini 共享池消费不足 50 万 Token")
        }

        let equivalentTokens = sharedSpend / hydrogenBench.blendedUsdPerMillion * 1_000_000.0
        let dailyDemand = equivalentTokens / 14.0
        let estWeeklyPool = equivalentTokens * 100.0 / calibration.weeklyDrop
        let estShortPool = equivalentTokens * 100.0 / calibration.fiveHourDrop

        // Read eligible Pro non-GCP-ToS accounts with fresh (<5h) windows
        var budgets: [AccountBudget] = []
        var unconfirmedFound = false

        for acc in accounts {
            if acc.disabled || acc.pendingOAuth { continue }
            guard let q = acc.quota, !q.isForbidden, !q.quotaDataStale, acc.quotaError == nil else { continue }
            let tier = TierNormalizer.normalize(q.subscriptionTier)
            guard tier.tierClass == .pro, !q.isGcpTos, !acc.token.isGcpTos else { continue }

            let observedMs = (q.quotaSummaryUpdatedAt ?? q.lastUpdated) * 1000
            if observedMs < nowMs - fiveHoursMs || observedMs > nowMs + 60_000 {
                unconfirmedFound = true
                continue
            }

            let windows = (q.quotaSummaryGroups ?? []).flatMap(\.windows)
            let wkWin = windows.first { $0.id.lowercased() == "gemini:weekly" || $0.id.lowercased() == "gemini-weekly" }
            let h5Win = windows.first { $0.id.lowercased() == "gemini:5h" || $0.id.lowercased() == "gemini-5h" }
            guard let wk = wkWin, let h5 = h5Win else {
                unconfirmedFound = true
                continue
            }

            let wkRst = QuotaProjection.parseRFC3339Ms(wk.resetTime)
            let h5Rst = QuotaProjection.parseRFC3339Ms(h5.resetTime)
            if let r = wkRst, r <= nowMs { unconfirmedFound = true; continue }
            if let r = h5Rst, r <= nowMs { unconfirmedFound = true; continue }

            let wkFrac = (wk.summaryExhausted == true) ? 0.0 : Double(wk.percentage) / 100.0
            let h5Frac = (h5.summaryExhausted == true) ? 0.0 : Double(h5.percentage) / 100.0

            budgets.append(AccountBudget(
                accountId: acc.id,
                email: acc.email,
                weeklyRem: wkFrac * estWeeklyPool,
                weeklyResetAt: wkRst,
                shortRem: h5Frac * estShortPool,
                shortResetAt: h5Rst
            ))
        }

        guard !budgets.isEmpty else {
            return unavailable("没有近期刷新过（5 小时内）的可用 Pro 账号")
        }

        // Collect all known reset events sorted ascending
        var events: [ResetEvent] = []
        for (idx, b) in budgets.enumerated() {
            if let r = b.weeklyResetAt { events.append(ResetEvent(atMs: r, accountIndex: idx, isWeekly: true)) }
            if let r = b.shortResetAt { events.append(ResetEvent(atMs: r, accountIndex: idx, isWeekly: false)) }
        }
        events.sort { $0.atMs < $1.atMs }

        var eventCursor = 0
        var laterQuotaUnknown = unconfirmedFound || budgets.contains { $0.weeklyResetAt == nil || $0.shortResetAt == nil }

        func allocate(demand: Double, dayContribs: inout [String: Double]) -> Double {
            var remainingNeed = demand
            var order = Array(budgets.indices)
            order.sort { lhs, rhs in
                let la = budgets[lhs].nextBindingReset()
                let ra = budgets[rhs].nextBindingReset()
                if la != ra { return la < ra }
                return budgets[lhs].accountId < budgets[rhs].accountId
            }
            for idx in order {
                if remainingNeed <= tokenEpsilon { break }
                let avail = min(budgets[idx].weeklyRem, budgets[idx].shortRem)
                if avail <= tokenEpsilon { continue }
                let take = min(remainingNeed, avail)
                budgets[idx].weeklyRem -= take
                budgets[idx].shortRem -= take
                remainingNeed -= take
                dayContribs[budgets[idx].accountId, default: 0] += take
            }
            return demand - remainingNeed
        }

        var days: [ForecastDay] = []
        var nextRefreshAt = nextMidnightMs

        for dayOffset in 0..<14 {
            let dStart = startOfTodayMs + Int64(dayOffset) * dayMs
            let dEnd = dStart + dayMs
            let slotBounds: [(label: String, start: Int64, end: Int64)]
            if dayOffset == 0 {
                let hours: [(String, Int64, Int64)] = [
                    ("00:00–05:00", 0, 5),
                    ("05:00–10:00", 5, 10),
                    ("10:00–15:00", 10, 15),
                    ("15:00–20:00", 15, 20),
                    ("20:00–24:00", 20, 24)
                ]
                slotBounds = hours.map { ($0.0, dStart + $0.1 * 3600_000, dStart + $0.2 * 3600_000) }
            } else {
                slotBounds = [("全天", dStart, dEnd)]
            }

            var dayDemand = 0.0
            var dayCovered = 0.0
            var dayStatus: ForecastCoverageStatus = .covered
            var dayResets: [Int64] = []
            var dayContribs: [String: Double] = [:]
            var accountResets: [String: [Int64]] = [:]
            var todaySlots: [ForecastSlot] = []

            for slot in slotBounds {
                let effStart = max(nowMs, slot.start)
                if effStart >= slot.end { continue }
                if dayOffset == 0 && slot.end < nextRefreshAt {
                    nextRefreshAt = slot.end
                }

                var cursor = effStart
                var slotDemand = 0.0
                var slotCovered = 0.0
                var slotHadGapWhenKnown = false
                var slotHadGapWhenUnknown = false

                while eventCursor < events.count && events[eventCursor].atMs < slot.end {
                    let ev = events[eventCursor]
                    eventCursor += 1
                    if ev.atMs > cursor {
                        let segDemand = dailyDemand * Double(ev.atMs - cursor) / Double(dayMs)
                        let segCovered = allocate(demand: segDemand, dayContribs: &dayContribs)
                        slotDemand += segDemand
                        slotCovered += segCovered
                        if segDemand - segCovered > tokenEpsilon {
                            if laterQuotaUnknown { slotHadGapWhenUnknown = true } else { slotHadGapWhenKnown = true }
                        }
                        cursor = ev.atMs
                    }
                    // Apply reset refill
                    if ev.isWeekly {
                        budgets[ev.accountIndex].weeklyRem = estWeeklyPool
                        budgets[ev.accountIndex].weeklyResetAt = nil
                    } else {
                        budgets[ev.accountIndex].shortRem = estShortPool
                        budgets[ev.accountIndex].shortResetAt = nil
                    }
                    laterQuotaUnknown = true
                    dayResets.append(ev.atMs)
                    accountResets[budgets[ev.accountIndex].accountId, default: []].append(ev.atMs)
                }

                if slot.end > cursor {
                    let segDemand = dailyDemand * Double(slot.end - cursor) / Double(dayMs)
                    let segCovered = allocate(demand: segDemand, dayContribs: &dayContribs)
                    slotDemand += segDemand
                    slotCovered += segCovered
                    if segDemand - segCovered > tokenEpsilon {
                        if laterQuotaUnknown { slotHadGapWhenUnknown = true } else { slotHadGapWhenKnown = true }
                    }
                }

                let slotStatus: ForecastCoverageStatus = slotHadGapWhenKnown ? .gap : (slotHadGapWhenUnknown ? .unknown : .covered)
                if dayOffset == 0 {
                    todaySlots.append(ForecastSlot(
                        label: slot.label,
                        startMs: effStart,
                        endMs: slot.end,
                        demandTokens: slotDemand,
                        coveredTokens: slotCovered,
                        status: slotStatus
                    ))
                }
                dayDemand += slotDemand
                dayCovered += slotCovered
                if slotStatus == .gap { dayStatus = .gap }
                else if slotStatus == .unknown && dayStatus != .gap { dayStatus = .unknown }
            }

            let contributions: [ForecastAccountContribution] = budgets.compactMap { b in
                let prov = dayContribs[b.accountId] ?? 0
                let rsts = accountResets[b.accountId] ?? []
                guard prov > tokenEpsilon || !rsts.isEmpty else { return nil }
                return ForecastAccountContribution(accountId: b.accountId, email: b.email, tokensProvided: prov, resetEventsMs: rsts)
            }.sorted { $0.tokensProvided > $1.tokensProvided }

            days.append(ForecastDay(
                dayOffset: dayOffset,
                dayStartMs: dStart,
                dayEndMs: dEnd,
                status: dayStatus,
                demandTokens: dayDemand,
                coveredTokens: dayCovered,
                resetTimestampsMs: dayResets,
                contributions: contributions,
                todaySlots: todaySlots
            ))
        }

        return ProQuotaForecastResult(
            generatedAtMs: nowMs,
            nextRefreshAtMs: nextRefreshAt,
            dailyDemandTokens: dailyDemand,
            estimatedWeeklyPoolTokens: estWeeklyPool,
            estimatedShortPoolTokens: estShortPool,
            eligibleAccountCount: budgets.count,
            days: days,
            unavailableReason: nil
        )
    }
}
