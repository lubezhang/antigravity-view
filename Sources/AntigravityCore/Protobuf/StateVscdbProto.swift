import Foundation

/// Wire-compatible Protobuf encoder/decoder for Antigravity `state.vscdb` `ItemTable` keys.
public enum StateVscdbProto {
    public static let oauthTokenKey = "antigravityUnifiedStateSync.oauthToken"
    public static let userStatusKey = "antigravityUnifiedStateSync.userStatus"
    public static let enterprisePreferencesKey = "antigravityUnifiedStateSync.enterprisePreferences"
    public static let onboardingKey = "antigravityOnboarding"
    public static let authSyncSecretKey = #"secret://{"extensionId":"google.google-antigravity","key":"antigravity.authSync"}"#

    public static let oauthSentinelKey = "oauthTokenInfoSentinelKey"
    public static let authStateSentinelKey = "authStateWithContextSentinelKey"
    public static let userStatusSentinelKey = "userStatusSentinelKey"
    public static let enterpriseProjectSentinelKey = "enterpriseGcpProjectId"

    public struct TopicEntry: Sendable, Equatable {
        public var sentinelKey: String
        public var innerBase64: String

        public init(sentinelKey: String, innerBase64: String) {
            self.sentinelKey = sentinelKey
            self.innerBase64 = innerBase64
        }
    }

    public struct OAuthTokenInfo: Sendable, Equatable {
        public var accessToken: String
        public var tokenType: String
        public var refreshToken: String
        public var expirySeconds: Int64
        public var idToken: String?
        public var isGcpTos: Bool

        public init(
            accessToken: String,
            tokenType: String = "Bearer",
            refreshToken: String,
            expirySeconds: Int64,
            idToken: String? = nil,
            isGcpTos: Bool = false
        ) {
            self.accessToken = accessToken
            self.tokenType = tokenType
            self.refreshToken = refreshToken
            self.expirySeconds = expirySeconds
            self.idToken = idToken
            self.isGcpTos = isGcpTos
        }
    }

    public static func encodeTopic(_ entries: [TopicEntry]) -> Data {
        var out = Data()
        for entry in entries {
            var row = Data()
            ProtobufWire.encodeStringField(1, value: entry.innerBase64, into: &row)

            var entryBytes = Data()
            ProtobufWire.encodeStringField(1, value: entry.sentinelKey, into: &entryBytes)
            ProtobufWire.encodeBytesField(2, bytes: row, into: &entryBytes)

            ProtobufWire.encodeBytesField(1, bytes: entryBytes, into: &out)
        }
        return out
    }

    public static func decodeTopic(base64String: String) -> [TopicEntry] {
        guard let data = Data(base64Encoded: base64String.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            return []
        }
        return decodeTopic(data)
    }

    public static func decodeTopic(_ data: Data) -> [TopicEntry] {
        var entries: [TopicEntry] = []
        for field in ProtobufWire.decodeFields(data) where field.fieldNumber == 1 && field.wireType == .lengthDelimited {
            var key = ""
            var inner = ""
            for sub in ProtobufWire.decodeFields(field.bytesValue) where sub.wireType == .lengthDelimited {
                if sub.fieldNumber == 1 {
                    key = sub.stringValue ?? ""
                } else if sub.fieldNumber == 2 {
                    for rowField in ProtobufWire.decodeFields(sub.bytesValue) where rowField.fieldNumber == 1 {
                        inner = rowField.stringValue ?? ""
                    }
                }
            }
            if !key.isEmpty {
                entries.append(TopicEntry(sentinelKey: key, innerBase64: inner))
            }
        }
        return entries
    }

    public static func encodeOAuthTokenInfo(_ info: OAuthTokenInfo) -> Data {
        var out = Data()
        ProtobufWire.encodeStringField(1, value: info.accessToken, into: &out)
        ProtobufWire.encodeStringField(2, value: info.tokenType, into: &out)
        ProtobufWire.encodeStringField(3, value: info.refreshToken, into: &out)
        let ts = ProtobufWire.encodeTimestamp(seconds: info.expirySeconds, nanos: 0)
        ProtobufWire.encodeBytesField(4, bytes: ts, into: &out)
        if let idToken = info.idToken?.trimmingCharacters(in: .whitespacesAndNewlines), !idToken.isEmpty {
            ProtobufWire.encodeStringField(5, value: idToken, into: &out)
        }
        if info.isGcpTos {
            ProtobufWire.encodeVarintField(6, value: 1, into: &out)
        }
        return out
    }

    public static func decodeOAuthTokenInfo(_ data: Data) -> OAuthTokenInfo? {
        var accessToken = ""
        var tokenType = "Bearer"
        var refreshToken = ""
        var expirySeconds: Int64 = 0
        var idToken: String?
        var isGcpTos = false

        for field in ProtobufWire.decodeFields(data) {
            switch (field.fieldNumber, field.wireType) {
            case (1, .lengthDelimited): accessToken = field.stringValue ?? ""
            case (2, .lengthDelimited): tokenType = field.stringValue ?? "Bearer"
            case (3, .lengthDelimited): refreshToken = field.stringValue ?? ""
            case (4, .lengthDelimited):
                if let ms = ProtobufWire.decodeTimestampMilliseconds(field.bytesValue) {
                    expirySeconds = ms / 1000
                }
            case (5, .lengthDelimited):
                if let s = field.stringValue, !s.isEmpty { idToken = s }
            case (6, .varint):
                isGcpTos = field.varintValue != 0
            default: break
            }
        }
        guard !refreshToken.isEmpty || !accessToken.isEmpty else { return nil }
        return OAuthTokenInfo(
            accessToken: accessToken,
            tokenType: tokenType,
            refreshToken: refreshToken,
            expirySeconds: expirySeconds,
            idToken: idToken,
            isGcpTos: isGcpTos
        )
    }

    public static func buildUpdatedOAuthTopicBase64(existingBase64: String?, info: OAuthTokenInfo) -> String {
        var entries = existingBase64.map { decodeTopic(base64String: $0) } ?? []
        entries.removeAll { $0.sentinelKey == oauthSentinelKey || $0.sentinelKey == authStateSentinelKey }
        let inner = encodeOAuthTokenInfo(info).base64EncodedString()
        entries.append(TopicEntry(sentinelKey: oauthSentinelKey, innerBase64: inner))
        return encodeTopic(entries).base64EncodedString()
    }

    public static func extractOAuthTokenInfo(fromTopicBase64 base64: String) -> OAuthTokenInfo? {
        for entry in decodeTopic(base64String: base64) where entry.sentinelKey == oauthSentinelKey {
            if let innerData = Data(base64Encoded: entry.innerBase64) {
                return decodeOAuthTokenInfo(innerData)
            }
        }
        return nil
    }

    public static func encodeMinimalUserStatus(email: String) -> Data {
        var out = Data()
        ProtobufWire.encodeStringField(3, value: email, into: &out)
        ProtobufWire.encodeStringField(7, value: email, into: &out)
        return out
    }

    public static func extractUserStatusEmail(fromTopicBase64 base64: String) -> String? {
        for entry in decodeTopic(base64String: base64) where entry.sentinelKey == userStatusSentinelKey {
            if let inner = Data(base64Encoded: entry.innerBase64) {
                for field in ProtobufWire.decodeFields(inner) where (field.fieldNumber == 3 || field.fieldNumber == 7) && field.wireType == .lengthDelimited {
                    if let email = field.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !email.isEmpty {
                        return email
                    }
                }
            }
        }
        return nil
    }

    public static func buildUserStatusTopicBase64(email: String) -> String {
        let inner = encodeMinimalUserStatus(email: email).base64EncodedString()
        return encodeTopic([TopicEntry(sentinelKey: userStatusSentinelKey, innerBase64: inner)]).base64EncodedString()
    }

    public static func buildEnterprisePreferencesTopicBase64(projectId: String) -> String {
        var inner = Data()
        ProtobufWire.encodeStringField(3, value: projectId, into: &inner)
        return encodeTopic([TopicEntry(sentinelKey: enterpriseProjectSentinelKey, innerBase64: inner.base64EncodedString())]).base64EncodedString()
    }
}
