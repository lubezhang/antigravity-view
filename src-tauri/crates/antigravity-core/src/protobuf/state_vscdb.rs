//! Wire-compatible Protobuf encoder/decoder for Antigravity `state.vscdb` `ItemTable` keys.
//!
//! Matches `Sources/AntigravityCore/Protobuf/StateVscdbProto.swift` verbatim.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::protobuf::wire::{
    decode_fields, decode_timestamp_ms, encode_bytes_field, encode_string_field, encode_timestamp,
    encode_varint_field, WireType,
};

pub const OAUTH_TOKEN_KEY: &str = "antigravityUnifiedStateSync.oauthToken";
pub const USER_STATUS_KEY: &str = "antigravityUnifiedStateSync.userStatus";
pub const ENTERPRISE_PREFERENCES_KEY: &str = "antigravityUnifiedStateSync.enterprisePreferences";
pub const ONBOARDING_KEY: &str = "antigravityOnboarding";
pub const AUTH_SYNC_SECRET_KEY: &str =
    r#"secret://{"extensionId":"google.google-antigravity","key":"antigravity.authSync"}"#;

pub const OAUTH_SENTINEL_KEY: &str = "oauthTokenInfoSentinelKey";
pub const AUTH_STATE_SENTINEL_KEY: &str = "authStateWithContextSentinelKey";
pub const USER_STATUS_SENTINEL_KEY: &str = "userStatusSentinelKey";
pub const ENTERPRISE_PROJECT_SENTINEL_KEY: &str = "enterpriseGcpProjectId";

/// Inner row wrapper inside a [`TopicEntry`] (`f1 = inner_base64`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub value: String,
}

impl Row {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        encode_string_field(1, &self.value, &mut out);
        out
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        let mut value = None;
        for field in decode_fields(data) {
            if field.field_number == 1 && field.wire_type == WireType::LengthDelimited {
                value = Some(field.as_str().unwrap_or_default().to_string());
            }
        }
        value.map(|v| Self { value: v })
    }
}

/// Single `(sentinel_key, inner_base64)` entry inside an Antigravity unified state sync topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicEntry {
    pub sentinel_key: String,
    pub inner_base64: String,
}

impl TopicEntry {
    pub fn new(sentinel_key: impl Into<String>, inner_base64: impl Into<String>) -> Self {
        Self {
            sentinel_key: sentinel_key.into(),
            inner_base64: inner_base64.into(),
        }
    }

    pub fn row(&self) -> Row {
        Row::new(self.inner_base64.clone())
    }
}

/// Container representing an Antigravity unified state sync Protobuf topic (`repeated TopicEntry f1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Topic {
    pub entries: Vec<TopicEntry>,
}

impl Topic {
    pub fn new(entries: Vec<TopicEntry>) -> Self {
        Self { entries }
    }

    pub fn encode(&self) -> Vec<u8> {
        encode_topic(&self.entries)
    }

    pub fn to_base64(&self) -> String {
        BASE64.encode(self.encode())
    }

    pub fn decode(data: &[u8]) -> Self {
        Self {
            entries: decode_topic(data),
        }
    }

    pub fn decode_base64(base64_str: &str) -> Self {
        Self {
            entries: decode_topic_base64(base64_str),
        }
    }
}

/// Decoded OAuth token payload stored under `oauthTokenInfoSentinelKey` (fields `f1..f6`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokenInfo {
    pub access_token: String,
    pub token_type: String,
    pub refresh_token: String,
    pub expiry_seconds: i64,
    pub id_token: Option<String>,
    pub is_gcp_tos: bool,
}

impl OAuthTokenInfo {
    pub fn new(
        access_token: impl Into<String>,
        refresh_token: impl Into<String>,
        expiry_seconds: i64,
    ) -> Self {
        Self {
            access_token: access_token.into(),
            token_type: "Bearer".to_string(),
            refresh_token: refresh_token.into(),
            expiry_seconds,
            id_token: None,
            is_gcp_tos: false,
        }
    }
}

/// Minimal user status Protobuf message storing email in `f3` and `f7`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinimalUserStatus {
    pub email: String,
}

impl MinimalUserStatus {
    pub fn new(email: impl Into<String>) -> Self {
        Self {
            email: email.into(),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        encode_minimal_user_status(&self.email)
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        for field in decode_fields(data) {
            if (field.field_number == 3 || field.field_number == 7)
                && field.wire_type == WireType::LengthDelimited
            {
                if let Some(email) = field.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(Self {
                        email: email.to_string(),
                    });
                }
            }
        }
        None
    }
}

/// Enterprise preferences Protobuf message storing `enterpriseGcpProjectId` in `f3`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnterprisePreferences {
    pub project_id: String,
}

impl EnterprisePreferences {
    pub fn new(project_id: impl Into<String>) -> Self {
        Self {
            project_id: project_id.into(),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        encode_enterprise_preferences(&self.project_id)
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        for field in decode_fields(data) {
            if field.field_number == 3 && field.wire_type == WireType::LengthDelimited {
                if let Some(pid) = field.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(Self {
                        project_id: pid.to_string(),
                    });
                }
            }
        }
        None
    }
}

/// Namespace struct mirroring Swift `StateVscdbProto`.
pub struct StateVscdbProto;

impl StateVscdbProto {
    pub const OAUTH_TOKEN_KEY: &'static str = OAUTH_TOKEN_KEY;
    pub const USER_STATUS_KEY: &'static str = USER_STATUS_KEY;
    pub const ENTERPRISE_PREFERENCES_KEY: &'static str = ENTERPRISE_PREFERENCES_KEY;
    pub const ONBOARDING_KEY: &'static str = ONBOARDING_KEY;
    pub const AUTH_SYNC_SECRET_KEY: &'static str = AUTH_SYNC_SECRET_KEY;

    pub const OAUTH_SENTINEL_KEY: &'static str = OAUTH_SENTINEL_KEY;
    pub const AUTH_STATE_SENTINEL_KEY: &'static str = AUTH_STATE_SENTINEL_KEY;
    pub const USER_STATUS_SENTINEL_KEY: &'static str = USER_STATUS_SENTINEL_KEY;
    pub const ENTERPRISE_PROJECT_SENTINEL_KEY: &'static str = ENTERPRISE_PROJECT_SENTINEL_KEY;
}

/// Encode a list of [`TopicEntry`] items into wire Protobuf bytes.
pub fn encode_topic(entries: &[TopicEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        let row = Row::new(entry.inner_base64.clone()).encode();

        let mut entry_bytes = Vec::new();
        encode_string_field(1, &entry.sentinel_key, &mut entry_bytes);
        encode_bytes_field(2, &row, &mut entry_bytes);

        encode_bytes_field(1, &entry_bytes, &mut out);
    }
    out
}

/// Decode a Base64-encoded Protobuf topic into [`TopicEntry`] items.
pub fn decode_topic_base64(base64_str: &str) -> Vec<TopicEntry> {
    let Ok(data) = BASE64.decode(base64_str.trim()) else {
        return Vec::new();
    };
    decode_topic(&data)
}

/// Decode raw Protobuf topic bytes into [`TopicEntry`] items.
pub fn decode_topic(data: &[u8]) -> Vec<TopicEntry> {
    let mut entries = Vec::new();
    for field in decode_fields(data) {
        if field.field_number != 1 || field.wire_type != WireType::LengthDelimited {
            continue;
        }
        let mut key = String::new();
        let mut inner = String::new();
        for sub in decode_fields(&field.bytes_value) {
            if sub.wire_type != WireType::LengthDelimited {
                continue;
            }
            if sub.field_number == 1 {
                key = sub.as_str().unwrap_or_default().to_string();
            } else if sub.field_number == 2 {
                for row_field in decode_fields(&sub.bytes_value) {
                    if row_field.field_number == 1 {
                        inner = row_field.as_str().unwrap_or_default().to_string();
                    }
                }
            }
        }
        if !key.is_empty() {
            entries.push(TopicEntry {
                sentinel_key: key,
                inner_base64: inner,
            });
        }
    }
    entries
}

/// Encode [`OAuthTokenInfo`] into Protobuf wire bytes (`f1..f6`).
pub fn encode_oauth_token_info(info: &OAuthTokenInfo) -> Vec<u8> {
    let mut out = Vec::new();
    encode_string_field(1, &info.access_token, &mut out);
    encode_string_field(2, &info.token_type, &mut out);
    encode_string_field(3, &info.refresh_token, &mut out);
    let ts = encode_timestamp(info.expiry_seconds, 0);
    encode_bytes_field(4, &ts, &mut out);
    if let Some(id_token) = info.id_token.as_deref().map(str::trim) {
        if !id_token.is_empty() {
            encode_string_field(5, id_token, &mut out);
        }
    }
    if info.is_gcp_tos {
        encode_varint_field(6, 1, &mut out);
    }
    out
}

/// Decode [`OAuthTokenInfo`] from Protobuf wire bytes (`f1..f6`).
pub fn decode_oauth_token_info(data: &[u8]) -> Option<OAuthTokenInfo> {
    let mut access_token = String::new();
    let mut token_type = "Bearer".to_string();
    let mut refresh_token = String::new();
    let mut expiry_seconds: i64 = 0;
    let mut id_token: Option<String> = None;
    let mut is_gcp_tos = false;

    for field in decode_fields(data) {
        match (field.field_number, field.wire_type) {
            (1, WireType::LengthDelimited) => {
                access_token = field.as_str().unwrap_or_default().to_string();
            }
            (2, WireType::LengthDelimited) => {
                token_type = field.as_str().unwrap_or("Bearer").to_string();
            }
            (3, WireType::LengthDelimited) => {
                refresh_token = field.as_str().unwrap_or_default().to_string();
            }
            (4, WireType::LengthDelimited) => {
                if let Some(ms) = decode_timestamp_ms(&field.bytes_value) {
                    expiry_seconds = ms / 1000;
                }
            }
            (5, WireType::LengthDelimited) => {
                if let Some(s) = field.as_str() {
                    if !s.is_empty() {
                        id_token = Some(s.to_string());
                    }
                }
            }
            (6, WireType::Varint) => {
                is_gcp_tos = field.varint_value != 0;
            }
            _ => {}
        }
    }

    if refresh_token.is_empty() && access_token.is_empty() {
        return None;
    }

    Some(OAuthTokenInfo {
        access_token,
        token_type,
        refresh_token,
        expiry_seconds,
        id_token,
        is_gcp_tos,
    })
}

/// Update an existing OAuth topic Base64 string with new [`OAuthTokenInfo`].
///
/// Preserves all unknown sentinel keys while replacing `oauthTokenInfoSentinelKey`
/// and removing `authStateWithContextSentinelKey`.
pub fn build_updated_oauth_topic_base64(
    existing_base64: Option<&str>,
    info: &OAuthTokenInfo,
) -> String {
    let mut entries = existing_base64.map(decode_topic_base64).unwrap_or_default();
    entries.retain(|e| {
        e.sentinel_key != OAUTH_SENTINEL_KEY && e.sentinel_key != AUTH_STATE_SENTINEL_KEY
    });
    let inner = BASE64.encode(encode_oauth_token_info(info));
    entries.push(TopicEntry::new(OAUTH_SENTINEL_KEY, inner));
    BASE64.encode(encode_topic(&entries))
}

/// Extract [`OAuthTokenInfo`] from a Base64-encoded OAuth topic string.
pub fn extract_oauth_token_info(topic_base64: &str) -> Option<OAuthTokenInfo> {
    for entry in decode_topic_base64(topic_base64) {
        if entry.sentinel_key == OAUTH_SENTINEL_KEY {
            if let Ok(inner_data) = BASE64.decode(entry.inner_base64.trim()) {
                return decode_oauth_token_info(&inner_data);
            }
        }
    }
    None
}

/// Encode minimal user status payload (`f3 = email`, `f7 = email`).
pub fn encode_minimal_user_status(email: &str) -> Vec<u8> {
    let mut out = Vec::new();
    encode_string_field(3, email, &mut out);
    encode_string_field(7, email, &mut out);
    out
}

/// Extract user email from a Base64-encoded user status topic string (`f3` or `f7`).
pub fn extract_user_status_email(topic_base64: &str) -> Option<String> {
    for entry in decode_topic_base64(topic_base64) {
        if entry.sentinel_key == USER_STATUS_SENTINEL_KEY {
            if let Ok(inner) = BASE64.decode(entry.inner_base64.trim()) {
                if let Some(status) = MinimalUserStatus::decode(&inner) {
                    return Some(status.email);
                }
            }
        }
    }
    None
}

/// Build a Base64-encoded user status topic containing `userStatusSentinelKey`.
pub fn build_user_status_topic_base64(email: &str) -> String {
    let inner = BASE64.encode(encode_minimal_user_status(email));
    BASE64.encode(encode_topic(&[TopicEntry::new(
        USER_STATUS_SENTINEL_KEY,
        inner,
    )]))
}

/// Encode enterprise preferences payload (`f3 = project_id`).
pub fn encode_enterprise_preferences(project_id: &str) -> Vec<u8> {
    let mut out = Vec::new();
    encode_string_field(3, project_id, &mut out);
    out
}

/// Extract GCP project ID from a Base64-encoded enterprise preferences topic string (`f3`).
pub fn extract_enterprise_project_id(topic_base64: &str) -> Option<String> {
    for entry in decode_topic_base64(topic_base64) {
        if entry.sentinel_key == ENTERPRISE_PROJECT_SENTINEL_KEY {
            if let Ok(inner) = BASE64.decode(entry.inner_base64.trim()) {
                if let Some(pref) = EnterprisePreferences::decode(&inner) {
                    return Some(pref.project_id);
                }
            }
        }
    }
    None
}

/// Build a Base64-encoded enterprise preferences topic containing `enterpriseGcpProjectId`.
pub fn build_enterprise_preferences_topic_base64(project_id: &str) -> String {
    let inner = BASE64.encode(encode_enterprise_preferences(project_id));
    BASE64.encode(encode_topic(&[TopicEntry::new(
        ENTERPRISE_PROJECT_SENTINEL_KEY,
        inner,
    )]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_topic_preserves_unknown_sentinels_and_drops_auth_state() {
        let existing = BASE64.encode(encode_topic(&[
            TopicEntry::new("customKeepKey", "a2VlcA=="),
            TopicEntry::new(AUTH_STATE_SENTINEL_KEY, "cmVtb3Zl"),
        ]));

        let info = OAuthTokenInfo {
            access_token: "ya29.test".to_string(),
            token_type: "Bearer".to_string(),
            refresh_token: "1//refresh-test".to_string(),
            expiry_seconds: 1_800_000_000,
            id_token: Some("eyJ.id.tok".to_string()),
            is_gcp_tos: true,
        };

        let updated = build_updated_oauth_topic_base64(Some(&existing), &info);
        let entries = decode_topic_base64(&updated);
        assert!(entries.iter().any(|e| e.sentinel_key == "customKeepKey" && e.inner_base64 == "a2VlcA=="));
        assert!(!entries.iter().any(|e| e.sentinel_key == AUTH_STATE_SENTINEL_KEY));
        assert!(entries.iter().any(|e| e.sentinel_key == OAUTH_SENTINEL_KEY));

        let extracted = extract_oauth_token_info(&updated).unwrap();
        assert_eq!(extracted, info);
    }

    #[test]
    fn user_status_and_enterprise_preferences_roundtrip() {
        let us = build_user_status_topic_base64("dev@example.com");
        assert_eq!(
            extract_user_status_email(&us).as_deref(),
            Some("dev@example.com")
        );

        let ep = build_enterprise_preferences_topic_base64("my-gcp-proj-123");
        assert_eq!(
            extract_enterprise_project_id(&ep).as_deref(),
            Some("my-gcp-proj-123")
        );
    }
}
