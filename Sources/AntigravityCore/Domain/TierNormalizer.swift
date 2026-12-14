import Foundation

public enum NormalizedTierClass: String, Codable, Sendable, CaseIterable {
    case free = "FREE"
    case pro = "PRO"
    case ultra = "ULTRA"
    case unknown = "UNKNOWN"
}

public struct NormalizedTier: Sendable, Equatable {
    public let tierClass: NormalizedTierClass
    public let label: String

    public init(tierClass: NormalizedTierClass, label: String) {
        self.tierClass = tierClass
        self.label = label
    }

    public var isPlus: Bool {
        label.caseInsensitiveCompare("PLUS") == .orderedSame
    }

    /// 套餐排序优先级：Ultra (0) > Pro (1) > Plus (2) > Free (3) > Unknown (4)。
    public var sortRank: Int {
        switch tierClass {
        case .ultra: return 0
        case .pro: return isPlus ? 2 : 1
        case .free: return 3
        case .unknown: return 4
        }
    }
}

/// Exact tier normalization rules matching `cockpit-tools/src/utils/account.ts`.
public enum TierNormalizer {
    private static let exactMap: [String: NormalizedTier] = [
        "g1-ultra-lite-tier": .init(tierClass: .ultra, label: "ULTRA 5X"),
        "g1-ultra-lite": .init(tierClass: .ultra, label: "ULTRA 5X"),
        "ultra-lite": .init(tierClass: .ultra, label: "ULTRA 5X"),
        "g1-ultra-tier": .init(tierClass: .ultra, label: "ULTRA 20X"),
        "g1-ultra": .init(tierClass: .ultra, label: "ULTRA 20X"),
        "gcp-ge-ultra-tier": .init(tierClass: .ultra, label: "ULTRA"),
        "ws-ai-ultra-business-tier": .init(tierClass: .ultra, label: "ULTRA"),
        "ultra-tier": .init(tierClass: .ultra, label: "ULTRA"),
        "ultra": .init(tierClass: .ultra, label: "ULTRA"),

        "gcp-ge-edu-pro-tier": .init(tierClass: .pro, label: "EDU PRO"),
        "gcp-ge-edu-pro-emerging-tier": .init(tierClass: .pro, label: "EDU PRO"),
        "edu-pro": .init(tierClass: .pro, label: "EDU PRO"),
        "gdp-premium-tier": .init(tierClass: .pro, label: "PREMIUM"),
        "gdp-premium": .init(tierClass: .pro, label: "PREMIUM"),
        "premium": .init(tierClass: .pro, label: "PREMIUM"),
        "g1-pro-tier": .init(tierClass: .pro, label: "PRO"),
        "g1-pro": .init(tierClass: .pro, label: "PRO"),
        "pro-tier": .init(tierClass: .pro, label: "PRO"),
        "pro": .init(tierClass: .pro, label: "PRO"),
        "g1-plus-tier": .init(tierClass: .pro, label: "PLUS"),
        "g1-plus": .init(tierClass: .pro, label: "PLUS"),
        "gcp-ge-plus-tier": .init(tierClass: .pro, label: "PLUS"),
        "plus-tier": .init(tierClass: .pro, label: "PLUS"),
        "plus": .init(tierClass: .pro, label: "PLUS"),

        "free-tier": .init(tierClass: .free, label: "FREE"),
        "free": .init(tierClass: .free, label: "FREE"),
        "standard-tier": .init(tierClass: .free, label: "FREE"),
        "standard": .init(tierClass: .free, label: "FREE"),
        "cs-standard-tier": .init(tierClass: .free, label: "FREE"),
        "gcp-standard-tier": .init(tierClass: .free, label: "FREE"),
        "gcp-ge-standard-tier": .init(tierClass: .free, label: "FREE"),
        "gcp-ge-standard-emerging-tier": .init(tierClass: .free, label: "FREE"),
        "legacy-tier": .init(tierClass: .free, label: "FREE"),
        "legacy": .init(tierClass: .free, label: "FREE"),
        "unlicensed-tier": .init(tierClass: .free, label: "FREE"),
        "unlicensed": .init(tierClass: .free, label: "FREE"),

        "gcp-enterprise-tier": .init(tierClass: .pro, label: "ENTERPRISE"),
        "enterprise-agent-tier": .init(tierClass: .pro, label: "ENTERPRISE"),
        "enterprise-tier": .init(tierClass: .pro, label: "ENTERPRISE"),
        "enterprise": .init(tierClass: .pro, label: "ENTERPRISE"),
        "ge-business-tier": .init(tierClass: .pro, label: "BUSINESS"),
        "business-tier": .init(tierClass: .pro, label: "BUSINESS"),
        "business": .init(tierClass: .pro, label: "BUSINESS"),
        "ge-business-trial-tier": .init(tierClass: .pro, label: "TRIAL"),
        "trial-tier": .init(tierClass: .pro, label: "TRIAL"),
        "trial": .init(tierClass: .pro, label: "TRIAL"),
        "agy-business-paygo-tier": .init(tierClass: .pro, label: "PAYGO"),
        "gcp-ge-paygo-tier": .init(tierClass: .pro, label: "PAYGO"),
        "paygo-tier": .init(tierClass: .pro, label: "PAYGO"),
        "paygo": .init(tierClass: .pro, label: "PAYGO"),
        "gcp-ge-edu-tier": .init(tierClass: .pro, label: "EDU"),
        "gcp-ge-edu-emerging-tier": .init(tierClass: .pro, label: "EDU"),
        "edu-tier": .init(tierClass: .pro, label: "EDU"),
        "edu": .init(tierClass: .pro, label: "EDU"),
        "gcp-ge-frontline-worker-tier": .init(tierClass: .pro, label: "FRONTLINE"),
        "gcp-ge-frontline-starter-tier": .init(tierClass: .pro, label: "FRONTLINE"),
        "googler-tier": .init(tierClass: .pro, label: "GOOGLER"),
        "googler-dogfood-tier": .init(tierClass: .pro, label: "GOOGLER"),
        "aida-tier": .init(tierClass: .free, label: "AIDA")
    ]

    public static func normalize(_ rawTier: String?) -> NormalizedTier {
        guard let raw = rawTier?.trimmingCharacters(in: .whitespacesAndNewlines),
              !raw.isEmpty,
              raw.caseInsensitiveCompare("unknown") != .orderedSame else {
            return NormalizedTier(tierClass: .unknown, label: "—")
        }

        let lower = raw.lowercased()
        let slug = lower
            .replacingOccurrences(of: "[^a-z0-9]+", with: "-", options: .regularExpression)
            .trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        let stripped = slug
            .replacingOccurrences(of: "^(?:antigravity|google-one-ai|google-one|google-ai|g1)-", with: "", options: .regularExpression)
            .replacingOccurrences(of: "-tier$", with: "", options: .regularExpression)

        if let hit = exactMap[slug] { return hit }
        if let hit = exactMap[stripped] { return hit }

        let targets = [slug, stripped]
        if targets.contains(where: { $0.range(of: "(?:^|-)ultra-(?:lite|5x)(?:-|$)", options: .regularExpression) != nil }) {
            return .init(tierClass: .ultra, label: "ULTRA 5X")
        }
        if targets.contains(where: { $0.range(of: "(?:^|-)ultra-20x(?:-|$)", options: .regularExpression) != nil }) {
            return .init(tierClass: .ultra, label: "ULTRA 20X")
        }
        if targets.contains(where: { $0.range(of: "(?:^|-)ultra(?:-|$)", options: .regularExpression) != nil }) {
            return .init(tierClass: .ultra, label: "ULTRA")
        }
        if targets.contains(where: { $0.range(of: "(?:^|-)pro(?:-|$)", options: .regularExpression) != nil }) {
            return .init(tierClass: .pro, label: "PRO")
        }
        if targets.contains(where: { $0.range(of: "(?:^|-)plus(?:-|$)", options: .regularExpression) != nil }) {
            return .init(tierClass: .pro, label: "PLUS")
        }
        if targets.contains(where: { $0.range(of: "(?:^|-)(?:free|standard|legacy|unlicensed)(?:-|$)", options: .regularExpression) != nil }) {
            return .init(tierClass: .free, label: "FREE")
        }
        return .init(tierClass: .unknown, label: raw)
    }

    public static func isValidTierString(_ raw: String?) -> Bool {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty,
              trimmed.caseInsensitiveCompare("unknown") != .orderedSame else {
            return false
        }
        return true
    }
}
