import Foundation

public struct ProxyRouteReference: Codable, Sendable, Equatable {
    public var sourceId: String
    public var sourceName: String
    public var itemId: String
    public var groupId: String?
    public var name: String
    public var selections: [String: String]?

    public init(
        sourceId: String,
        sourceName: String,
        itemId: String,
        groupId: String? = nil,
        name: String,
        selections: [String: String]? = nil
    ) {
        self.sourceId = sourceId
        self.sourceName = sourceName
        self.itemId = itemId
        self.groupId = groupId
        self.name = name
        self.selections = selections
    }
}

public struct AccountProxyRouteEntry: Codable, Sendable, Equatable {
    public var snapshot: String?
    public var reference: ProxyRouteReference?
    public var direct: String?
    public var disabled: Bool
    public var error: String?
    public var revision: Int64

    public init(
        snapshot: String? = nil,
        reference: ProxyRouteReference? = nil,
        direct: String? = nil,
        disabled: Bool = false,
        error: String? = nil,
        revision: Int64 = 1
    ) {
        self.snapshot = snapshot
        self.reference = reference
        self.direct = direct
        self.disabled = disabled
        self.error = error
        self.revision = revision
    }
}

public struct ProxyRoutesDocument: Codable, Sendable, Equatable {
    public var version: Int
    public var targets: [String: AccountProxyRouteEntry]

    public init(version: Int = 2, targets: [String: AccountProxyRouteEntry] = [:]) {
        self.version = version
        self.targets = targets
    }
}

public enum LaunchProxy: Sendable, Equatable {
    case follow
    case direct
    case entry(port: UInt16)
    case legacy(url: String)
}

/// Safe UI projection of an account's proxy route (never leaks credentials or raw URL).
public struct AccountProxyRouteView: Sendable, Equatable {
    public enum Mode: String, Sendable {
        case follow, direct, catalogNode, directUpstream, legacy
    }

    public var accountId: String
    public var mode: Mode
    public var displayLabel: String
    public var hasAuthentication: Bool
    public var isStale: Bool
    public var errorCode: String?
    public var loopbackPort: UInt16?
    public var directHostPort: String?
    public var directScheme: String?
    public var reference: ProxyRouteReference?

    public init(
        accountId: String,
        mode: Mode,
        displayLabel: String,
        hasAuthentication: Bool = false,
        isStale: Bool = false,
        errorCode: String? = nil,
        loopbackPort: UInt16? = nil,
        directHostPort: String? = nil,
        directScheme: String? = nil,
        reference: ProxyRouteReference? = nil
    ) {
        self.accountId = accountId
        self.mode = mode
        self.displayLabel = displayLabel
        self.hasAuthentication = hasAuthentication
        self.isStale = isStale
        self.errorCode = errorCode
        self.loopbackPort = loopbackPort
        self.directHostPort = directHostPort
        self.directScheme = directScheme
        self.reference = reference
    }
}

public struct ProxyCatalogNode: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var name: String
    public var protocolType: String // ss, vmess, vless, trojan, hysteria2, http, socks5
    public var server: String
    public var port: Int
    public var rawConfigJSON: String
    public var latencyMs: Int?
    public var lastTestedAt: Int64?

    public init(
        id: String = UUID().uuidString.lowercased(),
        name: String,
        protocolType: String,
        server: String,
        port: Int,
        rawConfigJSON: String,
        latencyMs: Int? = nil,
        lastTestedAt: Int64? = nil
    ) {
        self.id = id
        self.name = name
        self.protocolType = protocolType
        self.server = server
        self.port = port
        self.rawConfigJSON = rawConfigJSON
        self.latencyMs = latencyMs
        self.lastTestedAt = lastTestedAt
    }
}

public struct ProxySubscriptionSource: Codable, Identifiable, Sendable, Equatable {
    public var id: String
    public var name: String
    public var url: String?
    public var nodes: [ProxyCatalogNode]
    public var updatedAt: Int64
    public var autoUpdateHours: Int

    public init(
        id: String = UUID().uuidString.lowercased(),
        name: String,
        url: String? = nil,
        nodes: [ProxyCatalogNode] = [],
        updatedAt: Int64 = Int64(Date().timeIntervalSince1970),
        autoUpdateHours: Int = 24
    ) {
        self.id = id
        self.name = name
        self.url = url
        self.nodes = nodes
        self.updatedAt = updatedAt
        self.autoUpdateHours = autoUpdateHours
    }
}

public struct ProxyCatalogDocument: Codable, Sendable, Equatable {
    public var version: Int
    public var sources: [ProxySubscriptionSource]
    public var directHostBypassRules: [String]

    public init(version: Int = 1, sources: [ProxySubscriptionSource] = [], directHostBypassRules: [String] = []) {
        self.version = version
        self.sources = sources
        self.directHostBypassRules = directHostBypassRules
    }
}

public struct UnifiedProxyDocument: Codable, Sendable, Equatable {
    public var mode: String // "off" | "all_accounts"
    public var route: AccountProxyRouteEntry?

    public init(mode: String = "off", route: AccountProxyRouteEntry? = nil) {
        self.mode = mode
        self.route = route
    }
}
