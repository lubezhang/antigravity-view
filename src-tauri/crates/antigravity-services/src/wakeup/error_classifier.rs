//! Structured & heuristic wakeup/verification error classifier.
//!
//! Matches `Sources/AntigravityServices/Wakeup/WakeupErrorClassifier.swift`:
//! - `AG_WAKEUP_ERROR_JSON:` structured prefix encoding/decoding
//! - Exact classification priority:
//!   `tos_violation` -> `verification_required` (with `format_google_validation_url`)
//!   -> `subscription_required` -> `auth_expired` -> `quota` -> `temporary` -> `failed`

use antigravity_core::models::VerificationStatus;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::quota::CloudCodeHttpClient;

static URL_EXTRACT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"https?://[^\s"'<>]+"#).expect("valid url extract regex"));

/// Result of classifying a wakeup or account-verification error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifiedWakeupError {
    pub status: VerificationStatus,
    /// `"tos_violation"` | `"verification_required"` | `"subscription_required"` | `"auth_expired"` | `"quota"` | `"temporary"` | `"failed"`
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trajectory_id: Option<String>,
}

/// Classifies raw error messages and encodes/decodes `AG_WAKEUP_ERROR_JSON:` payloads.
pub struct WakeupErrorClassifier;

impl WakeupErrorClassifier {
    pub const STRUCTURED_PREFIX: &'static str = "AG_WAKEUP_ERROR_JSON:";

    pub fn encode_structured(
        kind: &str,
        message: &str,
        error_code: Option<i32>,
        validation_url: Option<&str>,
        appeal_url: Option<&str>,
        trajectory_id: Option<&str>,
    ) -> String {
        let mut obj = Map::new();
        obj.insert("version".to_string(), Value::from(1));
        obj.insert("kind".to_string(), Value::from(kind));
        obj.insert("message".to_string(), Value::from(message));
        if let Some(code) = error_code {
            obj.insert("errorCode".to_string(), Value::from(code));
        }
        if let Some(v) = validation_url {
            obj.insert("validationUrl".to_string(), Value::from(v));
        }
        if let Some(a) = appeal_url {
            obj.insert("appealUrl".to_string(), Value::from(a));
        }
        if let Some(t) = trajectory_id {
            obj.insert("trajectoryId".to_string(), Value::from(t));
        }
        // `serde_json::Map` defaults to BTreeMap (sorted keys) unless `preserve_order` is enabled.
        match serde_json::to_string(&Value::Object(obj)) {
            Ok(json) => format!("{}{}", Self::STRUCTURED_PREFIX, json),
            Err(_) => message.to_string(),
        }
    }

    pub fn classify(raw_message: &str, email: Option<&str>) -> ClassifiedWakeupError {
        if let Some(json_part) = raw_message.strip_prefix(Self::STRUCTURED_PREFIX) {
            if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(json_part) {
                let kind = obj
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("failed")
                    .to_ascii_lowercase();
                let msg = obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or(raw_message)
                    .to_string();
                let code = obj
                    .get("errorCode")
                    .and_then(Value::as_i64)
                    .map(|c| c as i32);
                let val_url = obj
                    .get("validationUrl")
                    .and_then(Value::as_str)
                    .map(|u| CloudCodeHttpClient::format_google_validation_url(u, email));
                let appeal = obj
                    .get("appealUrl")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let traj = obj
                    .get("trajectoryId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                return Self::finalize(kind, msg, code, val_url, appeal, traj);
            }
        }

        let lower = raw_message.to_ascii_lowercase();

        // 1. tos_violation (highest priority)
        if lower.contains("tos_violation")
            || lower.contains("terms_of_service")
            || lower.contains("violation of terms")
            || lower.contains("appeal_url")
        {
            let appeal = Self::extract_url(raw_message, "appeal");
            return Self::finalize(
                "tos_violation".to_string(),
                raw_message.to_string(),
                Some(403),
                None,
                appeal,
                None,
            );
        }

        // 2. VALIDATION_REQUIRED / verification_required
        if lower.contains("validation_required")
            || lower.contains("account_disabled")
            || lower.contains("verify your account")
            || lower.contains("validation_url")
        {
            let val_url = Self::extract_url(raw_message, "google.com")
                .map(|u| CloudCodeHttpClient::format_google_validation_url(&u, email));
            return Self::finalize(
                "verification_required".to_string(),
                raw_message.to_string(),
                Some(403),
                val_url,
                None,
                None,
            );
        }

        // 3. SUBSCRIPTION_REQUIRED
        if lower.contains("subscription_required") || lower.contains("subscription required") {
            return Self::finalize(
                "subscription_required".to_string(),
                raw_message.to_string(),
                Some(403),
                None,
                None,
                None,
            );
        }

        // 4. auth_expired
        if lower.contains("authorization expired")
            || lower.contains("unauthorized")
            || lower.contains("unauthenticated")
            || lower.contains("invalid_grant")
            || lower.contains("wakeup_acp_auth_required")
        {
            return Self::finalize(
                "auth_expired".to_string(),
                raw_message.to_string(),
                Some(401),
                None,
                None,
                None,
            );
        }

        // 5. quota
        if lower.contains("429") || lower.contains("resource_exhausted") {
            return Self::finalize(
                "quota".to_string(),
                raw_message.to_string(),
                Some(429),
                None,
                None,
                None,
            );
        }

        // 6. temporary
        if lower.contains("timeout")
            || lower.contains("503")
            || lower.contains("502")
            || lower.contains("504")
        {
            return Self::finalize(
                "temporary".to_string(),
                raw_message.to_string(),
                Some(503),
                None,
                None,
                None,
            );
        }

        // 7. failed
        Self::finalize(
            "failed".to_string(),
            raw_message.to_string(),
            None,
            None,
            None,
            None,
        )
    }

    fn finalize(
        kind: String,
        message: String,
        error_code: Option<i32>,
        validation_url: Option<String>,
        appeal_url: Option<String>,
        trajectory_id: Option<String>,
    ) -> ClassifiedWakeupError {
        let status = match kind.as_str() {
            "tos_violation" => VerificationStatus::TosViolation,
            "verification_required" => VerificationStatus::VerificationRequired,
            "auth_expired" => VerificationStatus::AuthExpired,
            _ => VerificationStatus::Failed,
        };
        ClassifiedWakeupError {
            status,
            kind,
            message,
            error_code,
            validation_url,
            appeal_url,
            trajectory_id,
        }
    }

    fn extract_url(text: &str, hint: &str) -> Option<String> {
        let hint_lower = hint.to_ascii_lowercase();
        let mut first: Option<String> = None;
        for m in URL_EXTRACT_RE.find_iter(text) {
            let u = m.as_str();
            if first.is_none() {
                first = Some(u.to_string());
            }
            if u.to_ascii_lowercase().contains(&hint_lower) {
                return Some(u.to_string());
            }
        }
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn classifies_tos_validation_subscription_auth_quota_temporary_and_structured() {
        assert_send_sync::<ClassifiedWakeupError>();

        // Ported from testWakeupAndCron: TOS_VIOLATION + appeal_url
        let tos = WakeupErrorClassifier::classify(
            "Error: TOS_VIOLATION appeal_url=https://support.google.com/appeal/123",
            Some("a@b.com"),
        );
        assert_eq!(tos.status, VerificationStatus::TosViolation);
        assert_eq!(tos.kind, "tos_violation");
        assert_eq!(tos.error_code, Some(403));
        assert_eq!(
            tos.appeal_url.as_deref(),
            Some("https://support.google.com/appeal/123")
        );

        // Priority: tos_violation beats validation_required when both present
        let priority = WakeupErrorClassifier::classify(
            "TOS_VIOLATION and VALIDATION_REQUIRED https://accounts.google.com/verify",
            Some("a@b.com"),
        );
        assert_eq!(priority.kind, "tos_violation");

        // verification_required enriches google validation url
        let ver = WakeupErrorClassifier::classify(
            "VALIDATION_REQUIRED please visit https://accounts.google.com/verify?authuser=0",
            Some("user@gmail.com"),
        );
        assert_eq!(ver.status, VerificationStatus::VerificationRequired);
        assert_eq!(ver.kind, "verification_required");
        let vurl = ver.validation_url.as_deref().unwrap();
        assert!(vurl.contains("authuser=user@gmail.com"));
        assert!(vurl.contains("login_hint=user@gmail.com"));
        assert!(vurl.contains("Email=user@gmail.com"));

        // subscription_required
        let sub = WakeupErrorClassifier::classify("SUBSCRIPTION_REQUIRED", None);
        assert_eq!(sub.kind, "subscription_required");
        assert_eq!(sub.status, VerificationStatus::Failed);
        assert_eq!(sub.error_code, Some(403));

        // auth_expired
        let auth = WakeupErrorClassifier::classify("WAKEUP_ACP_AUTH_REQUIRED: token bad", None);
        assert_eq!(auth.kind, "auth_expired");
        assert_eq!(auth.status, VerificationStatus::AuthExpired);
        assert_eq!(auth.error_code, Some(401));

        // quota
        let quota = WakeupErrorClassifier::classify("HTTP 429 RESOURCE_EXHAUSTED", None);
        assert_eq!(quota.kind, "quota");
        assert_eq!(quota.error_code, Some(429));

        // temporary
        let tmp = WakeupErrorClassifier::classify("upstream 503 timeout", None);
        assert_eq!(tmp.kind, "temporary");
        assert_eq!(tmp.error_code, Some(503));

        // structured round-trip
        let encoded = WakeupErrorClassifier::encode_structured(
            "verification_required",
            "Verify now",
            Some(403),
            Some("https://accounts.google.com/verify?authuser=0"),
            None,
            Some("traj-99"),
        );
        assert!(encoded.starts_with(WakeupErrorClassifier::STRUCTURED_PREFIX));
        let decoded = WakeupErrorClassifier::classify(&encoded, Some("bob@gmail.com"));
        assert_eq!(decoded.status, VerificationStatus::VerificationRequired);
        assert_eq!(decoded.message, "Verify now");
        assert_eq!(decoded.trajectory_id.as_deref(), Some("traj-99"));
        assert!(decoded
            .validation_url
            .as_deref()
            .unwrap()
            .contains("authuser=bob@gmail.com"));
    }
}
