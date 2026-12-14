import Foundation

/// Hand-written Protobuf wire decoder for Antigravity local conversation databases (`steps.metadata` & `gen_metadata.data`).
public enum TokenUsageProto {
    public struct UsageRecord: Sendable, Equatable {
        public var modelEnum: UInt64?
        public var inputTokens: UInt64
        public var outputTokens: UInt64
        public var thinkingTokens: UInt64
        public var cacheReadTokens: UInt64
        public var cacheWriteTokens: UInt64
        public var apiProvider: UInt64?
        public var messageId: String?

        public var totalTokens: UInt64 {
            inputTokens &+ outputTokens &+ thinkingTokens &+ cacheReadTokens &+ cacheWriteTokens
        }

        public init(
            modelEnum: UInt64? = nil,
            inputTokens: UInt64 = 0,
            outputTokens: UInt64 = 0,
            thinkingTokens: UInt64 = 0,
            cacheReadTokens: UInt64 = 0,
            cacheWriteTokens: UInt64 = 0,
            apiProvider: UInt64? = nil,
            messageId: String? = nil
        ) {
            self.modelEnum = modelEnum
            self.inputTokens = inputTokens
            self.outputTokens = outputTokens
            self.thinkingTokens = thinkingTokens
            self.cacheReadTokens = cacheReadTokens
            self.cacheWriteTokens = cacheWriteTokens
            self.apiProvider = apiProvider
            self.messageId = messageId
        }
    }

    public struct StepMetadataRecord: Sendable, Equatable {
        public var timestampMs: Int64?
        public var usage: UsageRecord?
        public var fallbackModelEnum: UInt64?

        public init(timestampMs: Int64? = nil, usage: UsageRecord? = nil, fallbackModelEnum: UInt64? = nil) {
            self.timestampMs = timestampMs
            self.usage = usage
            self.fallbackModelEnum = fallbackModelEnum
        }
    }

    public struct GenMetadataRecord: Sendable, Equatable {
        public var stepIndices: [Int]
        public var modelEnumNumeric: UInt64?
        public var usage: UsageRecord?
        public var ttftSeconds: Double?
        public var streamingDurationSeconds: Double?
        public var responseModel: String?
        public var modelEnumPlaceholder: String?
    }

    public static func sanitizeVarint(_ v: UInt64) -> UInt64 {
        v <= ProtobufWire.maxPositiveInt64 ? v : 0
    }

    public static func decodeUsage(_ data: Data) -> UsageRecord {
        var modelEnum: UInt64?
        var inputTokens: UInt64 = 0
        var rawCombinedOutput: UInt64?
        var cacheWrite: UInt64 = 0
        var cacheRead: UInt64 = 0
        var apiProvider: UInt64?
        var messageId: String?
        var thinking: UInt64 = 0
        var responseOutput: UInt64?

        for f in ProtobufWire.decodeFields(data) {
            switch (f.fieldNumber, f.wireType) {
            case (1, .varint):
                let v = sanitizeVarint(f.varintValue)
                if v > 0 { modelEnum = v }
            case (2, .varint): inputTokens = sanitizeVarint(f.varintValue)
            case (3, .varint): rawCombinedOutput = sanitizeVarint(f.varintValue)
            case (4, .varint): cacheWrite = sanitizeVarint(f.varintValue)
            case (5, .varint): cacheRead = sanitizeVarint(f.varintValue)
            case (6, .varint): apiProvider = sanitizeVarint(f.varintValue)
            case (7, .lengthDelimited):
                if let s = f.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty {
                    messageId = s
                }
            case (9, .varint): thinking = sanitizeVarint(f.varintValue)
            case (10, .varint): responseOutput = sanitizeVarint(f.varintValue)
            default: break
            }
        }

        // Zero double-counting invariant: output = f10 ?? saturating_sub(f3 ?? 0, f9)
        let outputTokens: UInt64
        if let explicitResp = responseOutput {
            outputTokens = explicitResp
        } else if let combined = rawCombinedOutput {
            outputTokens = combined >= thinking ? (combined - thinking) : 0
        } else {
            outputTokens = 0
        }

        return UsageRecord(
            modelEnum: modelEnum,
            inputTokens: inputTokens,
            outputTokens: outputTokens,
            thinkingTokens: thinking,
            cacheReadTokens: cacheRead,
            cacheWriteTokens: cacheWrite,
            apiProvider: apiProvider,
            messageId: messageId
        )
    }

    public static func decodeStepMetadata(_ data: Data) -> StepMetadataRecord {
        var record = StepMetadataRecord()
        for f in ProtobufWire.decodeFields(data) {
            switch (f.fieldNumber, f.wireType) {
            case (1, .lengthDelimited):
                record.timestampMs = ProtobufWire.decodeTimestampMilliseconds(f.bytesValue)
            case (9, .lengthDelimited):
                record.usage = decodeUsage(f.bytesValue)
            case (11, .varint):
                let v = sanitizeVarint(f.varintValue)
                if v > 0 { record.fallbackModelEnum = v }
            default: break
            }
        }
        return record
    }

    public static func decodeGenMetadata(_ data: Data) -> GenMetadataRecord {
        var stepIndices: [Int] = []
        var modelEnumNumeric: UInt64?
        var usage: UsageRecord?
        var ttftSeconds: Double?
        var streamingDurationSeconds: Double?
        var responseModel: String?
        var modelEnumPlaceholder: String?

        for f in ProtobufWire.decodeFields(data) {
            switch (f.fieldNumber, f.wireType) {
            case (2, .varint):
                let v = sanitizeVarint(f.varintValue)
                stepIndices.append(Int(v))
            case (2, .lengthDelimited):
                for v in ProtobufWire.decodePackedVarints(f.bytesValue) {
                    stepIndices.append(Int(sanitizeVarint(v)))
                }
            case (1, .lengthDelimited):
                for sub in ProtobufWire.decodeFields(f.bytesValue) {
                    switch (sub.fieldNumber, sub.wireType) {
                    case (3, .varint):
                        let v = sanitizeVarint(sub.varintValue)
                        if v > 0 { modelEnumNumeric = v }
                    case (4, .lengthDelimited):
                        usage = decodeUsage(sub.bytesValue)
                    case (11, .lengthDelimited):
                        ttftSeconds = ProtobufWire.decodeDurationSeconds(sub.bytesValue)
                    case (12, .lengthDelimited):
                        streamingDurationSeconds = ProtobufWire.decodeDurationSeconds(sub.bytesValue)
                    case (19, .lengthDelimited):
                        if let s = sub.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty {
                            responseModel = s
                        }
                    case (20, .lengthDelimited):
                        var k = ""
                        var v = ""
                        for kv in ProtobufWire.decodeFields(sub.bytesValue) where kv.wireType == .lengthDelimited {
                            if kv.fieldNumber == 1 { k = kv.stringValue ?? "" }
                            else if kv.fieldNumber == 2 { v = kv.stringValue ?? "" }
                        }
                        if k == "model_enum", !v.isEmpty {
                            modelEnumPlaceholder = v
                        }
                    default: break
                    }
                }
            default: break
            }
        }

        return GenMetadataRecord(
            stepIndices: stepIndices,
            modelEnumNumeric: modelEnumNumeric,
            usage: usage,
            ttftSeconds: ttftSeconds,
            streamingDurationSeconds: streamingDurationSeconds,
            responseModel: responseModel,
            modelEnumPlaceholder: modelEnumPlaceholder
        )
    }

    /// Allocation-free 128-bit hash for cross-fork `message_id` deduplication (FNV-1a + rotated mix + SplitMix64).
    public struct Hash128: Hashable, Sendable {
        public let hi: UInt64
        public let lo: UInt64
    }

    public static func hashMessageId(_ messageId: String) -> Hash128 {
        var h1: UInt64 = 0xcbf29ce484222325
        var h2: UInt64 = 0x84222325cbf29ce4
        for byte in messageId.utf8 {
            h1 ^= UInt64(byte)
            h1 = h1 &* 0x100000001b3
            h2 = ((h2 << 7) | (h2 >> 57)) ^ UInt64(byte)
            h2 = h2 &* 0x9e3779b97f4a7c15
        }
        return Hash128(hi: splitMix64(h1), lo: splitMix64(h2 ^ h1))
    }

    private static func splitMix64(_ x: UInt64) -> UInt64 {
        var z = x &+ 0x9e3779b97f4a7c15
        z = (z ^ (z >> 30)) &* 0xbf58476d1ce4e5b9
        z = (z ^ (z >> 27)) &* 0x94d049bb133111eb
        return z ^ (z >> 31)
    }
}
