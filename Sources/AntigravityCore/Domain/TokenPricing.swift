import Foundation

public struct ModelPricingRate: Sendable, Equatable {
    public let inputPerMillion: Double
    public let outputPerMillion: Double // Thinking tokens billed at output rate
    public let cacheReadPerMillion: Double
    public let cacheWritePerMillion: Double

    public init(input: Double, output: Double, cacheRead: Double, cacheWrite: Double) {
        self.inputPerMillion = input
        self.outputPerMillion = output
        self.cacheReadPerMillion = cacheRead
        self.cacheWritePerMillion = cacheWrite
    }
}

/// Time-aware pricing table & model metadata matching `cockpit-tools/src-tauri/src/modules/antigravity_token_usage/pricing.rs`.
public enum TokenPricing {
    /// 2026-12-01T00:00:00Z — Gemini 4 Argon / Carbon / Pro-Orchestrator 50% promo end
    public static let tsDec1_2026Ms: Int64 = 1_796_083_200_000
    /// 2027-01-01T00:00:00Z — Gemini 3.8 Flash promo end
    public static let tsJan1_2027Ms: Int64 = 1_798_761_600_000
    /// 2027-01-12T00:00:00Z — Gemini 4 Neon / Hydrogen cache write billing start
    public static let tsJan12_2027Ms: Int64 = 1_799_712_000_000

    public static func rate(for modelId: String, timestampMs: Int64?) -> ModelPricingRate {
        let m = modelId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()

        if m.hasPrefix("claude-opus-5-5") {
            return .init(input: 4.00, output: 20.00, cacheRead: 0.20, cacheWrite: 5.00)
        }
        if m.hasPrefix("claude-opus-4-5") || m.hasPrefix("claude-opus-4-6") {
            return .init(input: 5.00, output: 25.00, cacheRead: 0.50, cacheWrite: 6.25)
        }
        if m.hasPrefix("claude-opus-4") {
            return .init(input: 15.00, output: 75.00, cacheRead: 1.50, cacheWrite: 18.75)
        }
        if m.hasPrefix("claude-opus-") {
            return .init(input: 4.00, output: 20.00, cacheRead: 0.20, cacheWrite: 5.00)
        }
        if m.hasPrefix("claude-sonnet-5-5") {
            return .init(input: 2.00, output: 10.00, cacheRead: 0.10, cacheWrite: 2.50)
        }
        if m.hasPrefix("claude-sonnet-") {
            return .init(input: 3.00, output: 15.00, cacheRead: 0.30, cacheWrite: 3.75)
        }
        if m.hasPrefix("claude-haiku-") {
            return .init(input: 1.00, output: 5.00, cacheRead: 0.10, cacheWrite: 1.25)
        }

        if m.contains("argon") || m.contains("carbon") {
            if let ts = timestampMs, ts < tsDec1_2026Ms {
                return .init(input: 2.00, output: 10.00, cacheRead: 0.10, cacheWrite: 0.00)
            }
            return .init(input: 4.00, output: 20.00, cacheRead: 0.20, cacheWrite: 0.00)
        }
        if m.contains("neon") {
            if let ts = timestampMs, ts >= tsJan12_2027Ms {
                return .init(input: 3.00, output: 15.00, cacheRead: 0.15, cacheWrite: 3.75)
            }
            return .init(input: 3.00, output: 15.00, cacheRead: 0.15, cacheWrite: 0.00)
        }
        if m.contains("hydrogen") || m.contains("flash-worker") {
            if let ts = timestampMs, ts >= tsJan12_2027Ms {
                return .init(input: 1.50, output: 7.50, cacheRead: 0.075, cacheWrite: 1.875)
            }
            return .init(input: 1.50, output: 7.50, cacheRead: 0.075, cacheWrite: 0.00)
        }
        if m.contains("pro-orchestrator") {
            if let ts = timestampMs, ts < tsDec1_2026Ms {
                return .init(input: 2.00, output: 10.00, cacheRead: 0.10, cacheWrite: 0.00)
            }
            return .init(input: 4.00, output: 20.00, cacheRead: 0.20, cacheWrite: 0.00)
        }
        if m.contains("3.1-pro") || m.contains("3-pro") {
            return .init(input: 2.00, output: 12.00, cacheRead: 0.20, cacheWrite: 2.00)
        }
        if m.contains("2.5-pro") {
            return .init(input: 1.25, output: 10.00, cacheRead: 0.125, cacheWrite: 1.25)
        }
        if m.contains("2.5-flash-lite") {
            return .init(input: 0.10, output: 0.40, cacheRead: 0.01, cacheWrite: 0.10)
        }
        if m.contains("3.1-flash-lite") || m.contains("3-flash-lite") {
            return .init(input: 0.25, output: 1.50, cacheRead: 0.025, cacheWrite: 0.25)
        }
        if m.contains("3.8-flash") {
            if let ts = timestampMs, ts >= tsJan1_2027Ms {
                return .init(input: 1.50, output: 7.50, cacheRead: 0.15, cacheWrite: 0.00)
            }
            return .init(input: 0.75, output: 3.75, cacheRead: 0.075, cacheWrite: 0.00)
        }
        if m.contains("3.1-flash") || m.contains("3-flash") {
            return .init(input: 0.50, output: 3.00, cacheRead: 0.05, cacheWrite: 0.50)
        }
        if m.hasPrefix("gpt-oss-120b") {
            return .init(input: 0.15, output: 0.60, cacheRead: 0.075, cacheWrite: 0.15)
        }
        if m.hasPrefix("gpt-") {
            return .init(input: 0.50, output: 1.50, cacheRead: 0.05, cacheWrite: 0.50)
        }
        return .init(input: 0.30, output: 2.50, cacheRead: 0.03, cacheWrite: 0.30)
    }

    public static func calculateCost(totals: TokenTotals, modelId: String, timestampMs: Int64?) -> (costUsd: Double, cacheSavingsUsd: Double) {
        let r = rate(for: modelId, timestampMs: timestampMs)
        let combinedOutput = Double(totals.outputTokens &+ totals.thinkingTokens)
        let rawCost = (
            Double(totals.inputTokens) * r.inputPerMillion
            + combinedOutput * r.outputPerMillion
            + Double(totals.cacheReadTokens) * r.cacheReadPerMillion
            + Double(totals.cacheWriteTokens) * r.cacheWritePerMillion
        ) / 1_000_000.0
        let rawSavings = Double(totals.cacheReadTokens) * max(0.0, r.inputPerMillion - r.cacheReadPerMillion) / 1_000_000.0
        return (round4(rawCost), round4(rawSavings))
    }

    public static func contextWindowLimit(for modelId: String) -> UInt64 {
        let lower = modelId.lowercased()
        if lower.hasPrefix("claude-") { return 200_000 }
        if lower.hasPrefix("gpt-") { return 128_000 }
        return 256_000
    }

    public static func providerName(for modelId: String) -> String {
        let m = modelId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if m.isEmpty || m == "unknown" { return "Unknown" }
        if m.contains("gemini") || m.contains("neon") || m.contains("hydrogen") || m.contains("carbon") || m.contains("argon") {
            return "Google / Gemini"
        }
        if m.contains("claude") {
            return "Anthropic / Claude"
        }
        if m.contains("gpt") || m.contains("o1") || m.contains("o3") {
            return "OpenAI"
        }
        return "Other"
    }

    public static func displayName(for modelId: String) -> String {
        let clean = modelId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return "Unknown" }
        let m = clean.lowercased()
        if m == "unknown" { return "Unknown" }

        let exactMap: [String: String] = [
            "gemini-4-neon": "Gemini 4 Neon",
            "gemini-4-carbon": "Gemini 4 Carbon",
            "gemini-4-hydrogen": "Gemini 4 Hydrogen",
            "gemini-4-hydrogen-medium": "Gemini 4 Hydrogen (Medium)",
            "gemini-4-hydrogen-high": "Gemini 4 Hydrogen (High)",
            "gemini-4-hydrogen-xhigh": "Gemini 4 Hydrogen (XHigh)",
            "gemini-3.8-flash": "Gemini 3.8 Flash",
            "gemini-3.1-pro-low": "Gemini 3.1 Pro (Low)",
            "gemini-3.1-pro-high": "Gemini 3.1 Pro (High)",
            "gemini-3-pro-low": "Gemini 3 Pro (Low)",
            "gemini-3-pro-high": "Gemini 3 Pro (High)",
            "gemini-3-flash": "Gemini 3 Flash",
            "claude-sonnet-4-5": "Claude Sonnet 4.5",
            "claude-sonnet-4-6": "Claude Sonnet 4.6",
            "claude-opus-4-5-thinking": "Claude Opus 4.5 (Thinking)",
            "claude-opus-4-6": "Claude Opus 4.6",
            "gpt-oss-120b-medium": "GPT-OSS 120B (Medium)"
        ]
        if let hit = exactMap[m] { return hit }

        // Generic readable formatting: replace separators and capitalize segments
        let tokens = m.split(whereSeparator: { $0 == "-" || $0 == "_" }).map(String.init)
        var out: [String] = []
        var suffix: String?
        for (idx, tok) in tokens.enumerated() {
            if idx == tokens.count - 1 && ["high", "medium", "low", "xhigh", "thinking"].contains(tok) {
                suffix = tok == "xhigh" ? "XHigh" : tok.capitalized
            } else if tok == "gpt" {
                out.append("GPT")
            } else if tok == "oss" {
                out.append("OSS")
            } else if tok == "pro" {
                out.append("Pro")
            } else if tok.first?.isNumber == true {
                out.append(tok.uppercased())
            } else {
                out.append(tok.capitalized)
            }
        }
        let base = out.joined(separator: " ")
        if let suffix, !base.isEmpty {
            return "\(base) (\(suffix))"
        }
        return base.isEmpty ? clean : base
    }

    public static func resolveModelId(
        friendlyModel: String?,
        responseModel: String?,
        modelEnum: UInt64?,
        placeholder: String?,
        dynamicMap: [UInt64: String] = [:]
    ) -> String {
        if let f = friendlyModel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !f.isEmpty, !f.hasPrefix("MODEL_PLACEHOLDER_") {
            return f.lowercased()
        }
        if let num = modelEnum, let mapped = dynamicMap[num] {
            return mapped.lowercased()
        }
        if let num = modelEnum, let builtIn = builtinEnumMap[num] {
            return builtIn
        }
        if let r = responseModel?.trimmingCharacters(in: .whitespacesAndNewlines), !r.isEmpty {
            return r.lowercased()
        }
        if let p = placeholder?.trimmingCharacters(in: .whitespacesAndNewlines), !p.isEmpty {
            if let mapped = placeholderMap[p] { return mapped }
            return p.lowercased()
        }
        if let num = modelEnum, num >= 1000 {
            return "model-m\(num - 1000)"
        }
        return "unknown"
    }

    private static let builtinEnumMap: [UInt64: String] = [
        342: "gpt-oss-120b-medium",
        1007: "gemini-3-pro-low",
        1008: "gemini-3-pro-high",
        1012: "claude-sonnet-4-5",
        1018: "gemini-3-flash",
        1026: "claude-opus-4-5-thinking",
        1035: "claude-sonnet-4-6",
        1036: "gemini-3.1-pro-low",
        1037: "gemini-3.1-pro-high",
        1318: "gemini-3.8-flash",
        1427: "gemini-4-carbon",
        1525: "gemini-4-hydrogen",
        1526: "gemini-4-hydrogen-medium",
        1527: "gemini-4-hydrogen-high",
        1528: "gemini-4-hydrogen-xhigh",
        1600: "gemini-4-neon"
    ]

    private static let placeholderMap: [String: String] = [
        "MODEL_PLACEHOLDER_M12": "claude-sonnet-4-5",
        "MODEL_PLACEHOLDER_M18": "gemini-3-flash",
        "MODEL_PLACEHOLDER_M26": "claude-opus-4-5-thinking",
        "MODEL_PLACEHOLDER_M35": "claude-sonnet-4-6",
        "MODEL_PLACEHOLDER_M36": "gemini-3.1-pro-low",
        "MODEL_PLACEHOLDER_M37": "gemini-3.1-pro-high",
        "MODEL_PLACEHOLDER_M318": "gemini-3.8-flash",
        "MODEL_PLACEHOLDER_M427": "gemini-4-carbon",
        "MODEL_PLACEHOLDER_M525": "gemini-4-hydrogen",
        "MODEL_OPENAI_GPT_OSS_120B_MEDIUM": "gpt-oss-120b-medium"
    ]

    private static func round4(_ val: Double) -> Double {
        guard val.isFinite, val > 0 else { return 0.0 }
        return (val * 10_000.0).rounded() / 10_000.0
    }
}
