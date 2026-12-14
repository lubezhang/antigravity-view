import Foundation

/// Shared model group settings (`group_settings.json`), compatible with `cockpit-tools` and IDE extension.
public struct ModelGroupSettings: Codable, Sendable, Equatable {
    public var groupMappings: [String: String]
    public var groupNames: [String: String]
    public var groupOrder: [String]
    public var updatedAt: Int64
    public var updatedBy: String

    public init(
        groupMappings: [String: String],
        groupNames: [String: String],
        groupOrder: [String],
        updatedAt: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        updatedBy: String = "desktop"
    ) {
        self.groupMappings = groupMappings
        self.groupNames = groupNames
        self.groupOrder = groupOrder
        self.updatedAt = updatedAt
        self.updatedBy = updatedBy
    }

    public static let retiredGroupIds: Set<String> = ["g3_image", "g4_argon"]
    public static let retiredModelIds: Set<String> = [
        "gemini-3-pro-image", "argon:weekly", "argon:5h",
        "gemini-argon-wtu-weekly", "gemini-argon-5h",
        "gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.5-flash-lite"
    ]

    public static func defaultSettings() -> ModelGroupSettings {
        let mappings: [String: String] = [
            // g4_carbon
            "gemini-4-carbon": "g4_carbon",
            "gemini-4-carbon-low": "g4_carbon",
            "gemini-4-carbon-medium": "g4_carbon",
            "gemini-4-carbon-high": "g4_carbon",
            "carbon:weekly": "g4_carbon",
            "gemini-carbon-wtu-weekly": "g4_carbon",
            // claude_45
            "claude-opus-5-5": "claude_45",
            "claude-opus-5-5-medium": "claude_45",
            "claude-opus-5-5-high": "claude_45",
            "claude-sonnet-5-5": "claude_45",
            "claude-sonnet-5-5-medium": "claude_45",
            "claude-sonnet-5-5-high": "claude_45",
            "claude-opus-4-6-thinking": "claude_45",
            "claude-opus-4-6": "claude_45",
            "claude-opus-4-5-thinking": "claude_45",
            "claude-sonnet-4-6": "claude_45",
            "claude-sonnet-4-6-thinking": "claude_45",
            "claude-sonnet-4-5": "claude_45",
            "claude-sonnet-4-5-thinking": "claude_45",
            "gpt-oss-120b-medium": "claude_45",
            "claude:5h": "claude_45",
            "claude:weekly": "claude_45",
            "3p-5h": "claude_45",
            "3p-weekly": "claude_45",
            "MODEL_PLACEHOLDER_M12": "claude_45",
            "MODEL_PLACEHOLDER_M26": "claude_45",
            "MODEL_PLACEHOLDER_M35": "claude_45",
            "MODEL_CLAUDE_4_5_SONNET": "claude_45",
            "MODEL_CLAUDE_4_5_SONNET_THINKING": "claude_45",
            "MODEL_OPENAI_GPT_OSS_120B_MEDIUM": "claude_45",
            // g3_pro
            "gemini-3.1-pro-high": "g3_pro",
            "gemini-3.1-pro-low": "g3_pro",
            "gemini-3-pro-high": "g3_pro",
            "gemini-3-pro-low": "g3_pro",
            "gemini:5h": "g3_pro",
            "gemini:weekly": "g3_pro",
            "gemini-5h": "g3_pro",
            "gemini-weekly": "g3_pro",
            "MODEL_PLACEHOLDER_M7": "g3_pro",
            "MODEL_PLACEHOLDER_M8": "g3_pro",
            "MODEL_PLACEHOLDER_M9": "g3_pro",
            "MODEL_PLACEHOLDER_M36": "g3_pro",
            "MODEL_PLACEHOLDER_M37": "g3_pro",
            // g3_flash
            "gemini-3.8-flash": "g3_flash",
            "gemini-3.8-flash-low": "g3_flash",
            "gemini-3.8-flash-medium": "g3_flash",
            "gemini-3.8-flash-high": "g3_flash",
            "MODEL_PLACEHOLDER_M318": "g3_flash",
            "gemini-4-hydrogen": "g3_flash",
            "gemini-4-hydrogen-low": "g3_flash",
            "gemini-4-hydrogen-medium": "g3_flash",
            "gemini-4-hydrogen-high": "g3_flash",
            "gemini-4-hydrogen-xhigh": "g3_flash",
            "MODEL_PLACEHOLDER_M525": "g3_flash",
            "MODEL_PLACEHOLDER_M526": "g3_flash",
            "MODEL_PLACEHOLDER_M527": "g3_flash",
            "MODEL_PLACEHOLDER_M528": "g3_flash",
            "gemini-3-flash": "g3_flash",
            "gemini-3.1-flash": "g3_flash",
            "gemini-3-flash-image": "g3_flash",
            "gemini-3.1-flash-image": "g3_flash",
            "gemini-3-flash-lite": "g3_flash",
            "gemini-3.1-flash-lite": "g3_flash",
            "MODEL_PLACEHOLDER_M18": "g3_flash"
        ]
        return ModelGroupSettings(
            groupMappings: mappings,
            groupNames: [
                "g4_carbon": "Gemini 4 Carbon",
                "claude_45": "Claude 4.5",
                "g3_pro": "Gemini Pro",
                "g3_flash": "Gemini Flash"
            ],
            groupOrder: ["g4_carbon", "claude_45", "g3_pro", "g3_flash"]
        )
    }

    public static func isRetiredModel(_ modelId: String) -> Bool {
        let lower = modelId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if retiredModelIds.contains(lower) { return true }
        if lower == "argon" || lower.hasPrefix("argon:") || lower.contains("gemini-argon") { return true }
        if lower.hasPrefix("gemini-2.5") || lower.hasPrefix("gemini-2.0") { return true }
        return false
    }

    public static func normalizeModelForGroupMatch(_ raw: String) -> String {
        let lower = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.hasPrefix("gemini-4-carbon") || lower == "carbon:weekly" || lower == "gemini-carbon-wtu-weekly" {
            return "gemini-4-carbon"
        }
        if lower.hasPrefix("gemini-4-argon") { return "gemini-4-argon" }
        if lower.hasPrefix("gemini-3.8-flash") { return "gemini-3.8-flash" }
        if lower.hasPrefix("gemini-4-hydrogen") { return "gemini-4-hydrogen" }
        if lower.hasPrefix("claude-sonnet-5-5") { return "claude-sonnet-5-5" }
        if lower.hasPrefix("claude-opus-5-5") { return "claude-opus-5-5" }
        switch lower {
        case "gemini-3-pro-high": return "gemini-3.1-pro-high"
        case "gemini-3-pro-low": return "gemini-3.1-pro-low"
        case "claude-sonnet-4-5", "claude-sonnet-4-5-thinking": return "claude-sonnet-4-6"
        case "claude-opus-4-5-thinking": return "claude-opus-4-6-thinking"
        default: return lower
        }
    }

    public static func modelMatches(_ lhs: String, _ rhs: String) -> Bool {
        let a = normalizeModelForGroupMatch(lhs)
        let b = normalizeModelForGroupMatch(rhs)
        return a == b || a.hasPrefix(b + "-") || b.hasPrefix(a + "-")
    }

    public func migrated() -> ModelGroupSettings {
        var copy = self
        let defaults = Self.defaultSettings()

        // Rename legacy names
        if copy.groupNames["g3_pro"] == "G3-Pro" { copy.groupNames["g3_pro"] = "Gemini Pro" }
        if copy.groupNames["g3_flash"] == "G3-Flash" { copy.groupNames["g3_flash"] = "Gemini Flash" }

        // Remove retired groups and models
        for gid in Self.retiredGroupIds {
            copy.groupNames.removeValue(forKey: gid)
            copy.groupOrder.removeAll { $0 == gid }
        }
        copy.groupMappings = copy.groupMappings.filter { key, val in
            !Self.retiredGroupIds.contains(val) && !Self.isRetiredModel(key)
        }

        // Fill missing defaults
        for (k, v) in defaults.groupMappings where copy.groupMappings[k] == nil {
            copy.groupMappings[k] = v
        }
        for (k, v) in defaults.groupNames where copy.groupNames[k] == nil {
            copy.groupNames[k] = v
        }
        for gid in defaults.groupOrder where !copy.groupOrder.contains(gid) {
            copy.groupOrder.append(gid)
        }
        return copy
    }

    public func resolveGroupId(forModel modelId: String) -> String {
        if let direct = groupMappings[modelId] { return direct }
        let norm = Self.normalizeModelForGroupMatch(modelId)
        if let direct = groupMappings[norm] { return direct }
        for (mappedModel, gid) in groupMappings {
            if Self.modelMatches(norm, mappedModel) {
                return gid
            }
        }
        return "other"
    }
}

public final class GroupSettingsStore: @unchecked Sendable {
    private let paths: DataPaths

    public init(paths: DataPaths) {
        self.paths = paths
    }

    public func load() -> ModelGroupSettings {
        guard FileManager.default.fileExists(atPath: paths.groupSettingsFile.path) else {
            return .defaultSettings()
        }
        do {
            let data = try Data(contentsOf: paths.groupSettingsFile)
            let decoded = try JSONDecoder().decode(ModelGroupSettings.self, from: data)
            return decoded.migrated()
        } catch {
            AtomicFileIO.quarantineCorruptedFile(paths.groupSettingsFile)
            return .defaultSettings()
        }
    }

    public func save(_ settings: ModelGroupSettings) throws {
        var copy = settings.migrated()
        copy.updatedAt = Int64(Date().timeIntervalSince1970 * 1000)
        copy.updatedBy = "desktop"
        let data = try JSONEncoder.prettySorted.encode(copy)
        try AtomicFileIO.writeAtomic(data, to: paths.groupSettingsFile, permissions: 0o600, keepBackup: true)
    }
}
