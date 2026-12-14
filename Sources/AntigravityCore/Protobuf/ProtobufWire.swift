import Foundation

public enum ProtobufWireType: UInt64, Sendable {
    case varint = 0
    case fixed64 = 1
    case lengthDelimited = 2
    case fixed32 = 5
}

public struct ProtobufField: Sendable, Equatable {
    public let fieldNumber: UInt64
    public let wireType: ProtobufWireType
    public let varintValue: UInt64
    public let bytesValue: Data

    public init(fieldNumber: UInt64, varint: UInt64) {
        self.fieldNumber = fieldNumber
        self.wireType = .varint
        self.varintValue = varint
        self.bytesValue = Data()
    }

    public init(fieldNumber: UInt64, bytes: Data) {
        self.fieldNumber = fieldNumber
        self.wireType = .lengthDelimited
        self.varintValue = 0
        self.bytesValue = bytes
    }

    public init(fieldNumber: UInt64, string: String) {
        self.init(fieldNumber: fieldNumber, bytes: Data(string.utf8))
    }

    public var stringValue: String? {
        String(data: bytesValue, encoding: .utf8)
    }
}

public enum ProtobufWire {
    public static let maxPositiveInt64: UInt64 = 0x7FFF_FFFF_FFFF_FFFF

    public static func encodeVarint(_ value: UInt64, into data: inout Data) {
        var v = value
        while v >= 0x80 {
            data.append(UInt8((v & 0x7F) | 0x80))
            v >>= 7
        }
        data.append(UInt8(v))
    }

    public static func encodeTag(fieldNumber: UInt64, wireType: ProtobufWireType, into data: inout Data) {
        encodeVarint((fieldNumber << 3) | wireType.rawValue, into: &data)
    }

    public static func encodeVarintField(_ fieldNumber: UInt64, value: UInt64, into data: inout Data) {
        encodeTag(fieldNumber: fieldNumber, wireType: .varint, into: &data)
        encodeVarint(value, into: &data)
    }

    public static func encodeBytesField(_ fieldNumber: UInt64, bytes: Data, into data: inout Data) {
        encodeTag(fieldNumber: fieldNumber, wireType: .lengthDelimited, into: &data)
        encodeVarint(UInt64(bytes.count), into: &data)
        data.append(bytes)
    }

    public static func encodeStringField(_ fieldNumber: UInt64, value: String, into data: inout Data) {
        encodeBytesField(fieldNumber, bytes: Data(value.utf8), into: &data)
    }

    public static func readVarint(_ data: Data, offset: inout Int) -> UInt64? {
        var result: UInt64 = 0
        var shift: UInt64 = 0
        while offset < data.count {
            let byte = data[data.startIndex + offset]
            offset += 1
            result |= UInt64(byte & 0x7F) << shift
            if (byte & 0x80) == 0 {
                return result
            }
            shift += 7
            if shift >= 64 { return nil }
        }
        return nil
    }

    public static func decodeFields(_ data: Data) -> [ProtobufField] {
        var fields: [ProtobufField] = []
        var offset = 0
        while offset < data.count {
            guard let tag = readVarint(data, offset: &offset) else { break }
            let fieldNumber = tag >> 3
            let wireRaw = tag & 0x07
            guard fieldNumber > 0 else { break }
            switch wireRaw {
            case 0:
                guard let val = readVarint(data, offset: &offset) else { return fields }
                fields.append(ProtobufField(fieldNumber: fieldNumber, varint: val))
            case 1:
                guard offset + 8 <= data.count else { return fields }
                let slice = data.subdata(in: (data.startIndex + offset)..<(data.startIndex + offset + 8))
                offset += 8
                fields.append(ProtobufField(fieldNumber: fieldNumber, bytes: slice))
            case 2:
                guard let len = readVarint(data, offset: &offset) else { return fields }
                let intLen = Int(min(len, UInt64(Int.max)))
                guard intLen >= 0, offset + intLen <= data.count else { return fields }
                let slice = data.subdata(in: (data.startIndex + offset)..<(data.startIndex + offset + intLen))
                offset += intLen
                fields.append(ProtobufField(fieldNumber: fieldNumber, bytes: slice))
            case 5:
                guard offset + 4 <= data.count else { return fields }
                let slice = data.subdata(in: (data.startIndex + offset)..<(data.startIndex + offset + 4))
                offset += 4
                fields.append(ProtobufField(fieldNumber: fieldNumber, bytes: slice))
            default:
                return fields
            }
        }
        return fields
    }

    public static func decodePackedVarints(_ data: Data) -> [UInt64] {
        var out: [UInt64] = []
        var offset = 0
        while offset < data.count {
            guard let val = readVarint(data, offset: &offset) else { break }
            out.append(val)
        }
        return out
    }

    public static func encodeTimestamp(seconds: Int64, nanos: Int32 = 0) -> Data {
        var out = Data()
        if seconds != 0 {
            encodeVarintField(1, value: UInt64(bitPattern: seconds), into: &out)
        }
        if nanos != 0 {
            encodeVarintField(2, value: UInt64(bitPattern: Int64(nanos)), into: &out)
        }
        return out
    }

    public static func decodeTimestampMilliseconds(_ data: Data) -> Int64? {
        var seconds: Int64 = 0
        var nanos: Int64 = 0
        var seen = false
        for f in decodeFields(data) where f.wireType == .varint {
            if f.fieldNumber == 1 {
                seconds = Int64(bitPattern: f.varintValue)
                seen = true
            } else if f.fieldNumber == 2 {
                nanos = Int64(bitPattern: f.varintValue)
                seen = true
            }
        }
        guard seen else { return nil }
        return seconds * 1000 + (nanos / 1_000_000)
    }

    public static func decodeDurationSeconds(_ data: Data) -> Double? {
        var seconds: Int64 = 0
        var nanos: Int64 = 0
        var seen = false
        for f in decodeFields(data) where f.wireType == .varint {
            if f.fieldNumber == 1 {
                seconds = Int64(bitPattern: f.varintValue)
                seen = true
            } else if f.fieldNumber == 2 {
                nanos = Int64(bitPattern: f.varintValue)
                seen = true
            }
        }
        guard seen else { return nil }
        return Double(seconds) + Double(nanos) / 1_000_000_000.0
    }
}
