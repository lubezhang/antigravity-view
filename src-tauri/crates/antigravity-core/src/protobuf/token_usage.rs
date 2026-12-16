//! Hand-written Protobuf wire decoder for Antigravity local conversation databases
//! (`steps.metadata` & `gen_metadata.data`).
//!
//! Matches `Sources/AntigravityCore/Protobuf/TokenUsageProto.swift` verbatim.

use serde::{Deserialize, Serialize};

use crate::protobuf::wire::{
    decode_duration_seconds, decode_fields, decode_packed_varints, decode_timestamp_ms,
    sanitize_varint, WireType,
};

/// Decoded token usage counters for a single LLM invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub model_enum: Option<u64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub thinking_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub api_provider: Option<u64>,
    pub message_id: Option<String>,
}

impl UsageRecord {
    /// Total tokens across input, output, thinking, cache read, and cache write.
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            .wrapping_add(self.output_tokens)
            .wrapping_add(self.thinking_tokens)
            .wrapping_add(self.cache_read_tokens)
            .wrapping_add(self.cache_write_tokens)
    }
}

/// Decoded `steps.metadata` Protobuf payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepMetadataRecord {
    pub timestamp_ms: Option<i64>,
    pub usage: Option<UsageRecord>,
    pub fallback_model_enum: Option<u64>,
}

/// Decoded `gen_metadata.data` Protobuf payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GenMetadataRecord {
    pub step_indices: Vec<usize>,
    pub model_enum_numeric: Option<u64>,
    pub usage: Option<UsageRecord>,
    pub ttft_seconds: Option<f64>,
    pub streaming_duration_seconds: Option<f64>,
    pub response_model: Option<String>,
    pub model_enum_placeholder: Option<String>,
}

/// Allocation-free 128-bit hash for cross-fork `message_id` deduplication
/// (FNV-1a + rotated mix + SplitMix64).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hash128 {
    pub hi: u64,
    pub lo: u64,
}

/// Namespace struct mirroring Swift `TokenUsageProto`.
pub struct TokenUsageProto;

impl TokenUsageProto {
    pub fn sanitize_varint(v: u64) -> u64 {
        sanitize_varint(v)
    }

    pub fn decode_usage(data: &[u8]) -> UsageRecord {
        decode_usage(data)
    }

    pub fn decode_step_metadata(data: &[u8]) -> StepMetadataRecord {
        decode_step_metadata(data)
    }

    pub fn decode_gen_metadata(data: &[u8]) -> GenMetadataRecord {
        decode_gen_metadata(data)
    }

    pub fn hash_message_id(message_id: &str) -> Hash128 {
        hash_message_id(message_id)
    }
}

/// Decode a `UsageRecord` enforcing the zero double-counting invariant:
/// `output_tokens = f10.unwrap_or_else(|| f3.unwrap_or(0).saturating_sub(f9))`.
pub fn decode_usage(data: &[u8]) -> UsageRecord {
    let mut model_enum: Option<u64> = None;
    let mut input_tokens: u64 = 0;
    let mut raw_combined_output: Option<u64> = None;
    let mut cache_write: u64 = 0;
    let mut cache_read: u64 = 0;
    let mut api_provider: Option<u64> = None;
    let mut message_id: Option<String> = None;
    let mut thinking: u64 = 0;
    let mut response_output: Option<u64> = None;

    for f in decode_fields(data) {
        match (f.field_number, f.wire_type) {
            (1, WireType::Varint) => {
                let v = sanitize_varint(f.varint_value);
                if v > 0 {
                    model_enum = Some(v);
                }
            }
            (2, WireType::Varint) => input_tokens = sanitize_varint(f.varint_value),
            (3, WireType::Varint) => raw_combined_output = Some(sanitize_varint(f.varint_value)),
            (4, WireType::Varint) => cache_write = sanitize_varint(f.varint_value),
            (5, WireType::Varint) => cache_read = sanitize_varint(f.varint_value),
            (6, WireType::Varint) => api_provider = Some(sanitize_varint(f.varint_value)),
            (7, WireType::LengthDelimited) => {
                if let Some(s) = f.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    message_id = Some(s.to_string());
                }
            }
            (9, WireType::Varint) => thinking = sanitize_varint(f.varint_value),
            (10, WireType::Varint) => response_output = Some(sanitize_varint(f.varint_value)),
            _ => {}
        }
    }

    // Zero double-counting invariant: output = f10 ?? saturating_sub(f3 ?? 0, f9)
    let output_tokens = match response_output {
        Some(explicit_resp) => explicit_resp,
        None => raw_combined_output.unwrap_or(0).saturating_sub(thinking),
    };

    UsageRecord {
        model_enum,
        input_tokens,
        output_tokens,
        thinking_tokens: thinking,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        api_provider,
        message_id,
    }
}

/// Decode `steps.metadata` Protobuf bytes.
pub fn decode_step_metadata(data: &[u8]) -> StepMetadataRecord {
    let mut record = StepMetadataRecord::default();
    for f in decode_fields(data) {
        match (f.field_number, f.wire_type) {
            (1, WireType::LengthDelimited) => {
                record.timestamp_ms = decode_timestamp_ms(&f.bytes_value);
            }
            (9, WireType::LengthDelimited) => {
                record.usage = Some(decode_usage(&f.bytes_value));
            }
            (11, WireType::Varint) => {
                let v = sanitize_varint(f.varint_value);
                if v > 0 {
                    record.fallback_model_enum = Some(v);
                }
            }
            _ => {}
        }
    }
    record
}

/// Decode `gen_metadata.data` Protobuf bytes.
pub fn decode_gen_metadata(data: &[u8]) -> GenMetadataRecord {
    let mut step_indices: Vec<usize> = Vec::new();
    let mut model_enum_numeric: Option<u64> = None;
    let mut usage: Option<UsageRecord> = None;
    let mut ttft_seconds: Option<f64> = None;
    let mut streaming_duration_seconds: Option<f64> = None;
    let mut response_model: Option<String> = None;
    let mut model_enum_placeholder: Option<String> = None;

    for f in decode_fields(data) {
        match (f.field_number, f.wire_type) {
            (2, WireType::Varint) => {
                let v = sanitize_varint(f.varint_value);
                if let Ok(idx) = usize::try_from(v) {
                    step_indices.push(idx);
                }
            }
            (2, WireType::LengthDelimited) => {
                for v in decode_packed_varints(&f.bytes_value) {
                    if let Ok(idx) = usize::try_from(sanitize_varint(v)) {
                        step_indices.push(idx);
                    }
                }
            }
            (1, WireType::LengthDelimited) => {
                for sub in decode_fields(&f.bytes_value) {
                    match (sub.field_number, sub.wire_type) {
                        (3, WireType::Varint) => {
                            let v = sanitize_varint(sub.varint_value);
                            if v > 0 {
                                model_enum_numeric = Some(v);
                            }
                        }
                        (4, WireType::LengthDelimited) => {
                            usage = Some(decode_usage(&sub.bytes_value));
                        }
                        (11, WireType::LengthDelimited) => {
                            ttft_seconds = decode_duration_seconds(&sub.bytes_value);
                        }
                        (12, WireType::LengthDelimited) => {
                            streaming_duration_seconds = decode_duration_seconds(&sub.bytes_value);
                        }
                        (19, WireType::LengthDelimited) => {
                            if let Some(s) = sub.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                response_model = Some(s.to_string());
                            }
                        }
                        (20, WireType::LengthDelimited) => {
                            let mut k = String::new();
                            let mut v = String::new();
                            for kv in decode_fields(&sub.bytes_value) {
                                if kv.wire_type != WireType::LengthDelimited {
                                    continue;
                                }
                                if kv.field_number == 1 {
                                    k = kv.as_str().unwrap_or_default().to_string();
                                } else if kv.field_number == 2 {
                                    v = kv.as_str().unwrap_or_default().to_string();
                                }
                            }
                            if k == "model_enum" && !v.is_empty() {
                                model_enum_placeholder = Some(v);
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    GenMetadataRecord {
        step_indices,
        model_enum_numeric,
        usage,
        ttft_seconds,
        streaming_duration_seconds,
        response_model,
        model_enum_placeholder,
    }
}

/// Compute exact 128-bit hash of `message_id` using FNV-1a + rotl7 + SplitMix64
/// (matches Swift `TokenUsageProto.hashMessageId` bit-for-bit).
pub fn hash_message_id(message_id: &str) -> Hash128 {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for &byte in message_id.as_bytes() {
        h1 ^= byte as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 = h2.rotate_left(7) ^ (byte as u64);
        h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    Hash128 {
        hi: split_mix64(h1),
        lo: split_mix64(h2 ^ h1),
    }
}

#[inline]
fn split_mix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protobuf::wire::{
        encode_bytes_field, encode_duration, encode_string_field, encode_timestamp, encode_varint,
        encode_varint_field,
    };

    #[test]
    fn zero_double_counting_invariant() {
        let mut usage_bytes = Vec::new();
        encode_varint_field(1, 1427, &mut usage_bytes); // model_enum
        encode_varint_field(2, 1000, &mut usage_bytes); // input
        encode_varint_field(3, 500, &mut usage_bytes); // raw_combined_output
        encode_varint_field(4, 100, &mut usage_bytes); // cache_write
        encode_varint_field(5, 2000, &mut usage_bytes); // cache_read
        encode_varint_field(9, 300, &mut usage_bytes); // thinking

        // Without f10 -> output = saturating_sub(500, 300) = 200
        let decoded = decode_usage(&usage_bytes);
        assert_eq!(decoded.model_enum, Some(1427));
        assert_eq!(decoded.output_tokens, 200);
        assert_eq!(decoded.thinking_tokens, 300);
        assert_eq!(decoded.total_tokens(), 1000 + 200 + 300 + 2000 + 100);

        // With explicit f10 -> f10 wins over f3 - f9
        encode_varint_field(10, 450, &mut usage_bytes);
        let decoded_explicit = decode_usage(&usage_bytes);
        assert_eq!(decoded_explicit.output_tokens, 450);

        // Saturating sub when thinking > combined
        let mut sat_bytes = Vec::new();
        encode_varint_field(3, 100, &mut sat_bytes);
        encode_varint_field(9, 250, &mut sat_bytes);
        let sat = decode_usage(&sat_bytes);
        assert_eq!(sat.output_tokens, 0);
        assert_eq!(sat.thinking_tokens, 250);
    }

    #[test]
    fn step_and_gen_metadata_decoding() {
        let mut usage = Vec::new();
        encode_varint_field(2, 120, &mut usage);
        encode_varint_field(10, 30, &mut usage);
        encode_string_field(7, "msg-123", &mut usage);

        let mut step = Vec::new();
        encode_bytes_field(1, &encode_timestamp(1_700_000_000, 500_000_000), &mut step);
        encode_bytes_field(9, &usage, &mut step);
        encode_varint_field(11, 1427, &mut step);

        let step_rec = decode_step_metadata(&step);
        assert_eq!(step_rec.timestamp_ms, Some(1_700_000_000_500));
        assert_eq!(step_rec.fallback_model_enum, Some(1427));
        assert_eq!(step_rec.usage.as_ref().and_then(|u| u.message_id.as_deref()), Some("msg-123"));

        // GenMetadata with packed step indices, durations, response_model, and model_enum map entry
        let mut kv = Vec::new();
        encode_string_field(1, "model_enum", &mut kv);
        encode_string_field(2, "MODEL_PLACEHOLDER_M47", &mut kv);

        let mut inner = Vec::new();
        encode_varint_field(3, 1047, &mut inner);
        encode_bytes_field(4, &usage, &mut inner);
        encode_bytes_field(11, &encode_duration(1, 250_000_000), &mut inner);
        encode_bytes_field(12, &encode_duration(4, 500_000_000), &mut inner);
        encode_string_field(19, "gemini-3.1-pro", &mut inner);
        encode_bytes_field(20, &kv, &mut inner);

        let mut packed_steps = Vec::new();
        encode_varint(3, &mut packed_steps);
        encode_varint(4, &mut packed_steps);

        let mut gen = Vec::new();
        encode_bytes_field(1, &inner, &mut gen);
        encode_bytes_field(2, &packed_steps, &mut gen);

        let gen_rec = decode_gen_metadata(&gen);
        assert_eq!(gen_rec.step_indices, vec![3, 4]);
        assert_eq!(gen_rec.model_enum_numeric, Some(1047));
        assert_eq!(gen_rec.response_model.as_deref(), Some("gemini-3.1-pro"));
        assert_eq!(
            gen_rec.model_enum_placeholder.as_deref(),
            Some("MODEL_PLACEHOLDER_M47")
        );
        assert!((gen_rec.ttft_seconds.unwrap() - 1.25).abs() < 1e-9);
        assert!((gen_rec.streaming_duration_seconds.unwrap() - 4.5).abs() < 1e-9);
    }

    #[test]
    fn hash_message_id_is_deterministic_and_distinct() {
        let a1 = hash_message_id("msg_abc_123");
        let a2 = hash_message_id("msg_abc_123");
        let b = hash_message_id("msg_abc_124");
        assert_eq!(a1, a2);
        assert_ne!(a1, b);
        assert_ne!(a1.hi, 0);
        assert_ne!(a1.lo, 0);
    }
}
