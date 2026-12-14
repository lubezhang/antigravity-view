import Foundation

/// Quota Capacity Calibration engine (spike cleaning, Era clustering, monotonic drop, cross-account contamination guard).
public enum QuotaCalibrationEngine {
    public static func calibrate(
        observations: [QuotaObservation],
        inScopeAccountIds: Set<String>,
        byModel: [ModelUsageBreakdown],
        attributionCoverageRatio: Double,
        windowStartMs: Int64,
        windowEndMs: Int64,
        currentRemainingFractionSum: Double,
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)
    ) -> QuotaCalibrationResult {
        let isAttributed = attributionCoverageRatio >= 0.5
        let attributionMode = isAttributed ? "attributed" : "local_pool"
        let allowShortSlice = (windowEndMs - windowStartMs) <= 24 * 3600 * 1000

        // Separate in-scope vs out-of-scope observations
        let windowObs = observations.filter { $0.observedAt >= windowStartMs && $0.observedAt <= windowEndMs }
        let inScopeObs = windowObs.filter { inScopeAccountIds.contains($0.accountId) }
        let outOfScopeObs = windowObs.filter { !inScopeAccountIds.contains($0.accountId) }

        let totWk = aggregateDrop(observations: inScopeObs, metric: "gemini-weekly", bucketSec: 3600, minPoints: allowShortSlice ? 2 : 4)
        let tot5h = aggregateDrop(observations: inScopeObs, metric: "gemini-5h", bucketSec: 600, minPoints: allowShortSlice ? 2 : 3)

        var contaminated = false
        if !isAttributed && !outOfScopeObs.isEmpty {
            let outWk = aggregateDrop(observations: outOfScopeObs, metric: "gemini-weekly", bucketSec: 3600, minPoints: 2)
            let out5h = aggregateDrop(observations: outOfScopeObs, metric: "gemini-5h", bucketSec: 600, minPoints: 2)
            if outWk > 0 || out5h > 0 {
                contaminated = true
            }
        }

        // Partition spend between Gemini pool and 3P pool
        var geminiCost = 0.0
        var thirdPartyCost = 0.0
        var geminiTotals = TokenTotals()

        for item in byModel {
            let lower = item.modelId.lowercased()
            if lower.hasPrefix("claude-") || lower == "gpt-oss-120b-medium" {
                thirdPartyCost += item.estimatedCostUsd
            } else if lower.hasPrefix("gemini-") || lower.contains("orchestrator") {
                geminiCost += item.estimatedCostUsd
                geminiTotals.add(item.exact)
            }
        }

        let estWeeklyUsd = (totWk > 0 && !contaminated) ? (geminiCost / totWk * 100.0) : nil
        let est5hUsd = (tot5h > 0 && !contaminated) ? (geminiCost / tot5h * 100.0) : nil
        let projWeeklyFrom5h = est5hUsd.map { $0 * 4.0 }

        let bestWeeklyUsd: Double?
        if contaminated {
            bestWeeklyUsd = nil
        } else if totWk >= 10 {
            bestWeeklyUsd = estWeeklyUsd
        } else if tot5h >= 15 {
            bestWeeklyUsd = projWeeklyFrom5h
        } else {
            bestWeeklyUsd = estWeeklyUsd
        }

        let best5hUsd: Double? = contaminated ? nil : (est5hUsd ?? bestWeeklyUsd.map { $0 / 4.0 })

        let mixObserved = geminiTotals.totalTokens >= 500_000
        let tokenMix: (input: Double, output: Double, cacheRead: Double, cacheWrite: Double)
        if mixObserved {
            let denom = Double(geminiTotals.totalTokens)
            tokenMix = (
                Double(geminiTotals.inputTokens) / denom,
                Double(geminiTotals.outputTokens &+ geminiTotals.thinkingTokens) / denom,
                Double(geminiTotals.cacheReadTokens) / denom,
                Double(geminiTotals.cacheWriteTokens) / denom
            )
        } else {
            tokenMix = (0.09, 0.01, 0.90, 0.0)
        }

        let priceTs = windowEndMs >= nowMs - 3600_000 ? nowMs : ((windowStartMs + windowEndMs) / 2)
        let benchmarkSpecs: [(id: String, name: String)] = [
            ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
            ("gemini-4-neon", "Gemini 4 Neon"),
            ("gemini-4-carbon", "Gemini 4 Carbon")
        ]

        let benchmarks: [BenchmarkModelCapacity] = benchmarkSpecs.map { spec in
            let r = TokenPricing.rate(for: spec.id, timestampMs: priceTs)
            let blended = tokenMix.input * r.inputPerMillion
                + tokenMix.output * r.outputPerMillion
                + tokenMix.cacheRead * r.cacheReadPerMillion
                + tokenMix.cacheWrite * r.cacheWritePerMillion
            let fullWeekly = (bestWeeklyUsd != nil && blended > 0) ? (bestWeeklyUsd! / blended * 1_000_000.0) : nil
            let full5h = (best5hUsd != nil && blended > 0) ? (best5hUsd! / blended * 1_000_000.0) : nil
            let remaining = fullWeekly.map { $0 * currentRemainingFractionSum }
            return BenchmarkModelCapacity(
                modelId: spec.id,
                displayName: spec.name,
                blendedUsdPerMillion: blended,
                fullWeeklyTokens: fullWeekly,
                fullFiveHourTokens: full5h,
                remainingTokens: remaining
            )
        }

        let confidence: String
        if contaminated {
            confidence = "low"
        } else if totWk >= 40 {
            confidence = "high"
        } else if totWk >= 10 || tot5h >= 40 {
            confidence = "medium"
        } else {
            confidence = "low"
        }

        return QuotaCalibrationResult(
            attributionMode: attributionMode,
            crossAccountContaminated: contaminated,
            confidence: confidence,
            weeklyDrop: totWk,
            fiveHourDrop: tot5h,
            geminiCostUsd: geminiCost,
            thirdPartyCostUsd: thirdPartyCost,
            bestWeeklyUsd: bestWeeklyUsd,
            bestFiveHourUsd: best5hUsd,
            mixIsObserved: mixObserved,
            tokenMix: tokenMix,
            benchmarks: benchmarks
        )
    }

    /// Clean single-point spikes (`rem >= 99` surrounded by `< 95` within same reset cycle).
    public static func cleanSpikePoints(_ sorted: [QuotaObservation]) -> [QuotaObservation] {
        guard sorted.count >= 5 else { return sorted }
        let sortedRems = sorted.map(\.remaining).sorted()
        let median = sortedRems[sortedRems.count / 2]
        guard median < 95 else { return sorted }

        var out: [QuotaObservation] = []
        let twelveHoursMs: Int64 = 12 * 3600 * 1000
        for i in sorted.indices {
            let cur = sorted[i]
            if i > 0, i + 1 < sorted.count,
               cur.remaining >= 99,
               sorted[i - 1].remaining < 95,
               sorted[i + 1].remaining < 95 {
                let prevRst = sorted[i - 1].resetAt ?? 0
                let curRst = cur.resetAt ?? 0
                if abs(curRst - prevRst) <= twelveHoursMs {
                    continue
                }
            }
            out.append(cur)
        }
        return out
    }

    /// Monotonic floor drop calculation grouped by `(accountId, resetBucket)`.
    public static func aggregateDrop(
        observations: [QuotaObservation],
        metric: String,
        bucketSec: Int64,
        minPoints: Int
    ) -> Double {
        let filtered = observations.filter { $0.metric == metric }
        let byAccount = Dictionary(grouping: filtered, by: \.accountId)
        var totalDrop = 0.0

        for (_, accPoints) in byAccount {
            let byBucket = Dictionary(grouping: accPoints) { obs -> Int64 in
                guard let rst = obs.resetAt else { return 0 }
                let sec = rst / 1000
                return Int64((Double(sec) / Double(bucketSec)).rounded()) * bucketSec
            }
            for (_, bucketPoints) in byBucket {
                let sorted = bucketPoints.sorted { $0.observedAt < $1.observedAt }
                let cleaned = cleanSpikePoints(sorted)
                guard cleaned.count >= minPoints else { continue }
                var floorVal = cleaned[0].remaining
                for pt in cleaned.dropFirst() {
                    if pt.remaining < floorVal {
                        let diff = floorVal - pt.remaining
                        if diff >= 1 {
                            totalDrop += Double(diff)
                        }
                        floorVal = pt.remaining
                    }
                }
            }
        }
        return totalDrop
    }
}
