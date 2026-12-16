//! Hand-written Protobuf wire-format encoder/decoder.
//!
//! Matches `Sources/AntigravityCore/Protobuf/ProtobufWire.swift` verbatim.

/// Maximum positive signed 64-bit integer (`i64::MAX as u64`, `0x7FFF_FFFF_FFFF_FFFF`).
pub const MAX_POSITIVE_INT64: u64 = i64::MAX as u64;

/// Protobuf wire types supported by the decoder/encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum WireType {
    Varint = 0,
    Fixed64 = 1,
    LengthDelimited = 2,
    Fixed32 = 5,
}

/// A decoded wire-level Protobuf field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtobufField {
    pub field_number: u64,
    pub wire_type: WireType,
    pub varint_value: u64,
    pub bytes_value: Vec<u8>,
}

impl ProtobufField {
    pub fn new_varint(field_number: u64, value: u64) -> Self {
        Self {
            field_number,
            wire_type: WireType::Varint,
            varint_value: value,
            bytes_value: Vec::new(),
        }
    }

    pub fn new_bytes(field_number: u64, bytes: Vec<u8>) -> Self {
        Self {
            field_number,
            wire_type: WireType::LengthDelimited,
            varint_value: 0,
            bytes_value: bytes,
        }
    }

    pub fn new_string(field_number: u64, value: impl Into<String>) -> Self {
        Self::new_bytes(field_number, value.into().into_bytes())
    }

    pub fn new_fixed64(field_number: u64, bytes: [u8; 8]) -> Self {
        Self {
            field_number,
            wire_type: WireType::Fixed64,
            varint_value: u64::from_le_bytes(bytes),
            bytes_value: bytes.to_vec(),
        }
    }

    pub fn new_fixed32(field_number: u64, bytes: [u8; 4]) -> Self {
        Self {
            field_number,
            wire_type: WireType::Fixed32,
            varint_value: u32::from_le_bytes(bytes) as u64,
            bytes_value: bytes.to_vec(),
        }
    }

    /// Interpret `bytes_value` as UTF-8 string slice.
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.bytes_value).ok()
    }

    /// Interpret a 4-byte fixed32 payload as little-endian `u32`.
    pub fn as_fixed32_u32(&self) -> Option<u32> {
        let arr: [u8; 4] = self.bytes_value.as_slice().try_into().ok()?;
        Some(u32::from_le_bytes(arr))
    }

    /// Interpret an 8-byte fixed64 payload as little-endian `u64`.
    pub fn as_fixed64_u64(&self) -> Option<u64> {
        let arr: [u8; 8] = self.bytes_value.as_slice().try_into().ok()?;
        Some(u64::from_le_bytes(arr))
    }

    /// Interpret a 4-byte fixed32 payload as little-endian IEEE 754 `f32`.
    pub fn as_f32(&self) -> Option<f32> {
        self.as_fixed32_u32().map(f32::from_bits)
    }

    /// Interpret an 8-byte fixed64 payload as little-endian IEEE 754 `f64`.
    pub fn as_f64(&self) -> Option<f64> {
        self.as_fixed64_u64().map(f64::from_bits)
    }
}

/// Sanitize a varint token/enum count, clamping values `> i64::MAX` (negative two's-complement sentinels) to `0`.
#[inline]
pub fn sanitize_varint(v: u64) -> u64 {
    if v <= MAX_POSITIVE_INT64 {
        v
    } else {
        0
    }
}

/// ZigZag-encode a signed 64-bit integer (`sint64`).
#[inline]
pub fn zigzag_encode(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

/// ZigZag-decode an unsigned 64-bit integer back into `sint64`.
#[inline]
pub fn zigzag_decode(v: u64) -> i64 {
    ((v >> 1) as i64) ^ (-((v & 1) as i64))
}

/// Encode an unsigned base-128 varint into `out`.
pub fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(((value & 0x7F) as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Encode a Protobuf field tag `(field_number << 3) | wire_type`.
pub fn encode_tag(field_number: u64, wire_type: WireType, out: &mut Vec<u8>) {
    encode_varint((field_number << 3) | (wire_type as u64), out);
}

/// Encode a varint field (wire type 0).
pub fn encode_varint_field(field_number: u64, value: u64, out: &mut Vec<u8>) {
    encode_tag(field_number, WireType::Varint, out);
    encode_varint(value, out);
}

/// Encode a fixed64 field (wire type 1, little-endian 8 bytes).
pub fn encode_fixed64_field(field_number: u64, value: u64, out: &mut Vec<u8>) {
    encode_tag(field_number, WireType::Fixed64, out);
    out.extend_from_slice(&value.to_le_bytes());
}

/// Encode a fixed32 field (wire type 5, little-endian 4 bytes).
pub fn encode_fixed32_field(field_number: u64, value: u32, out: &mut Vec<u8>) {
    encode_tag(field_number, WireType::Fixed32, out);
    out.extend_from_slice(&value.to_le_bytes());
}

/// Encode a length-delimited byte field (wire type 2).
pub fn encode_bytes_field(field_number: u64, bytes: &[u8], out: &mut Vec<u8>) {
    encode_tag(field_number, WireType::LengthDelimited, out);
    encode_varint(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

/// Encode a UTF-8 string field (wire type 2).
pub fn encode_string_field(field_number: u64, value: &str, out: &mut Vec<u8>) {
    encode_bytes_field(field_number, value.as_bytes(), out);
}

/// Read an unsigned base-128 varint starting at `*offset`, advancing `*offset`.
pub fn read_varint(data: &[u8], offset: &mut usize) -> Option<u64> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;
    while *offset < data.len() {
        let byte = data[*offset];
        *offset += 1;
        result |= ((byte & 0x7F) as u64) << shift;
        if (byte & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

/// Decode all top-level wire fields from `data`. Stops cleanly on truncated or unknown wire types.
pub fn decode_fields(data: &[u8]) -> Vec<ProtobufField> {
    let mut fields = Vec::new();
    let mut offset = 0usize;

    while offset < data.len() {
        let Some(tag) = read_varint(data, &mut offset) else {
            break;
        };
        let field_number = tag >> 3;
        let wire_raw = tag & 0x07;
        if field_number == 0 {
            break;
        }

        match wire_raw {
            0 => {
                let Some(val) = read_varint(data, &mut offset) else {
                    return fields;
                };
                fields.push(ProtobufField::new_varint(field_number, val));
            }
            1 => {
                if offset + 8 > data.len() {
                    return fields;
                }
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&data[offset..offset + 8]);
                offset += 8;
                fields.push(ProtobufField::new_fixed64(field_number, arr));
            }
            2 => {
                let Some(len) = read_varint(data, &mut offset) else {
                    return fields;
                };
                let Ok(len_usize) = usize::try_from(len) else {
                    return fields;
                };
                if offset.checked_add(len_usize).is_none_or(|end| end > data.len()) {
                    return fields;
                }
                let slice = data[offset..offset + len_usize].to_vec();
                offset += len_usize;
                fields.push(ProtobufField::new_bytes(field_number, slice));
            }
            5 => {
                if offset + 4 > data.len() {
                    return fields;
                }
                let mut arr = [0u8; 4];
                arr.copy_from_slice(&data[offset..offset + 4]);
                offset += 4;
                fields.push(ProtobufField::new_fixed32(field_number, arr));
            }
            _ => return fields,
        }
    }

    fields
}

/// Decode a packed repeated varint byte slice into `Vec<u64>`.
pub fn decode_packed_varints(data: &[u8]) -> Vec<u64> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset < data.len() {
        let Some(val) = read_varint(data, &mut offset) else {
            break;
        };
        out.push(val);
    }
    out
}

/// Encode `google.protobuf.Timestamp` (`f1 = seconds`, `f2 = nanos`).
pub fn encode_timestamp(seconds: i64, nanos: i32) -> Vec<u8> {
    let mut out = Vec::new();
    if seconds != 0 {
        encode_varint_field(1, seconds as u64, &mut out);
    }
    if nanos != 0 {
        encode_varint_field(2, (nanos as i64) as u64, &mut out);
    }
    out
}

/// Decode `google.protobuf.Timestamp` into Unix epoch milliseconds.
pub fn decode_timestamp_ms(data: &[u8]) -> Option<i64> {
    let mut seconds: i64 = 0;
    let mut nanos: i64 = 0;
    let mut seen = false;

    for f in decode_fields(data) {
        if f.wire_type != WireType::Varint {
            continue;
        }
        if f.field_number == 1 {
            seconds = f.varint_value as i64;
            seen = true;
        } else if f.field_number == 2 {
            nanos = f.varint_value as i64;
            seen = true;
        }
    }

    if !seen {
        return None;
    }
    Some(seconds.saturating_mul(1000).saturating_add(nanos / 1_000_000))
}

/// Encode `google.protobuf.Duration` (`f1 = seconds`, `f2 = nanos`).
pub fn encode_duration(seconds: i64, nanos: i32) -> Vec<u8> {
    encode_timestamp(seconds, nanos)
}

/// Decode `google.protobuf.Duration` into floating-point seconds (`f64`).
pub fn decode_duration_seconds(data: &[u8]) -> Option<f64> {
    let mut seconds: i64 = 0;
    let mut nanos: i64 = 0;
    let mut seen = false;

    for f in decode_fields(data) {
        if f.wire_type != WireType::Varint {
            continue;
        }
        if f.field_number == 1 {
            seconds = f.varint_value as i64;
            seen = true;
        } else if f.field_number == 2 {
            nanos = f.varint_value as i64;
            seen = true;
        }
    }

    if !seen {
        return None;
    }
    Some((seconds as f64) + (nanos as f64) / 1_000_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_zigzag_and_sanitize() {
        for &n in &[0i64, 1, -1, 2, -2, 127, -128, 1_000_000, -1_000_000, i64::MAX, i64::MIN] {
            assert_eq!(zigzag_decode(zigzag_encode(n)), n);
        }

        assert_eq!(sanitize_varint(0), 0);
        assert_eq!(sanitize_varint(42), 42);
        assert_eq!(sanitize_varint(MAX_POSITIVE_INT64), MAX_POSITIVE_INT64);
        assert_eq!(sanitize_varint(MAX_POSITIVE_INT64 + 1), 0);
        assert_eq!(sanitize_varint(u64::MAX), 0);
    }

    #[test]
    fn encode_decode_all_wire_types() {
        let mut buf = Vec::new();
        encode_varint_field(1, 150, &mut buf);
        encode_fixed64_field(2, 0x0102_0304_0506_0708, &mut buf);
        encode_string_field(3, "antigravity", &mut buf);
        encode_fixed32_field(4, 0xAABB_CCDD, &mut buf);

        let fields = decode_fields(&buf);
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].field_number, 1);
        assert_eq!(fields[0].wire_type, WireType::Varint);
        assert_eq!(fields[0].varint_value, 150);

        assert_eq!(fields[1].field_number, 2);
        assert_eq!(fields[1].wire_type, WireType::Fixed64);
        assert_eq!(fields[1].as_fixed64_u64(), Some(0x0102_0304_0506_0708));

        assert_eq!(fields[2].field_number, 3);
        assert_eq!(fields[2].wire_type, WireType::LengthDelimited);
        assert_eq!(fields[2].as_str(), Some("antigravity"));

        assert_eq!(fields[3].field_number, 4);
        assert_eq!(fields[3].wire_type, WireType::Fixed32);
        assert_eq!(fields[3].as_fixed32_u32(), Some(0xAABB_CCDD));
    }

    #[test]
    fn packed_varints_timestamp_and_duration() {
        let mut packed = Vec::new();
        encode_varint(1, &mut packed);
        encode_varint(300, &mut packed);
        encode_varint(999_999, &mut packed);
        assert_eq!(decode_packed_varints(&packed), vec![1, 300, 999_999]);

        let ts = encode_timestamp(1_800_000_000, 250_000_000);
        assert_eq!(decode_timestamp_ms(&ts), Some(1_800_000_000_250));
        assert_eq!(decode_timestamp_ms(&[]), None);

        let dur = encode_duration(2, 500_000_000);
        let secs = decode_duration_seconds(&dur).unwrap();
        assert!((secs - 2.5).abs() < 1e-9);
    }
}
