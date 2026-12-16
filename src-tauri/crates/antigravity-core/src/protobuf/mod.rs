//! Hand-written Protobuf wire primitives, `state.vscdb` topic codec, and token usage binary decoders.

pub mod state_vscdb;
pub mod token_usage;
pub mod wire;

pub use state_vscdb::{
    build_enterprise_preferences_topic_base64, build_updated_oauth_topic_base64,
    build_user_status_topic_base64, decode_oauth_token_info, decode_topic, decode_topic_base64,
    encode_enterprise_preferences, encode_minimal_user_status, encode_oauth_token_info,
    encode_topic, extract_enterprise_project_id, extract_oauth_token_info,
    extract_user_status_email, EnterprisePreferences, MinimalUserStatus, OAuthTokenInfo, Row,
    StateVscdbProto, Topic, TopicEntry, AUTH_STATE_SENTINEL_KEY, AUTH_SYNC_SECRET_KEY,
    ENTERPRISE_PREFERENCES_KEY, ENTERPRISE_PROJECT_SENTINEL_KEY, OAUTH_SENTINEL_KEY,
    OAUTH_TOKEN_KEY, ONBOARDING_KEY, USER_STATUS_KEY, USER_STATUS_SENTINEL_KEY,
};
pub use token_usage::{
    decode_gen_metadata, decode_step_metadata, decode_usage, hash_message_id, GenMetadataRecord,
    Hash128, StepMetadataRecord, TokenUsageProto, UsageRecord,
};
pub use wire::{
    decode_duration_seconds, decode_fields, decode_packed_varints, decode_timestamp_ms,
    encode_bytes_field, encode_duration, encode_fixed32_field, encode_fixed64_field,
    encode_string_field, encode_tag, encode_timestamp, encode_varint, encode_varint_field,
    read_varint, sanitize_varint, zigzag_decode, zigzag_encode, ProtobufField, WireType,
    MAX_POSITIVE_INT64,
};

/// Errors produced by Protobuf wire or schema decoding.
#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    #[error("Invalid base64 payload: {0}")]
    InvalidBase64(String),

    #[error("Truncated or malformed protobuf wire data: {0}")]
    MalformedWire(String),

    #[error("Invalid UTF-8 string in protobuf field {field_number}")]
    InvalidUtf8 { field_number: u64 },

    #[error("Missing required protobuf field: {0}")]
    MissingField(String),
}
