use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::Utc;
use md5::{Digest, Md5};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AntigravityLaunchClient {
    #[default]
    #[serde(rename = "antigravity")]
    Antigravity,
    #[serde(rename = "antigravity_ide")]
    AntigravityIde,
    #[serde(rename = "cli")]
    Cli,
}

impl AntigravityLaunchClient {
    pub const ALL: &'static [Self] = &[Self::Antigravity, Self::AntigravityIde, Self::Cli];

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity Desktop",
            Self::AntigravityIde => "Antigravity IDE",
            Self::Cli => "agy CLI",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct TokenData {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    pub expiry_timestamp: i64,
    pub token_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub is_gcp_tos: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_client_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub granted_scopes: Option<String>,
}

impl Default for TokenData {
    fn default() -> Self {
        Self {
            access_token: String::new(),
            refresh_token: String::new(),
            expires_in: 3600,
            expiry_timestamp: 0,
            token_type: "Bearer".to_string(),
            id_token: None,
            email: None,
            session_id: None,
            project_id: None,
            is_gcp_tos: false,
            oauth_client_key: Some("antigravity_enterprise".to_string()),
            granted_scopes: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
struct RawTokenData {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    expiry_timestamp: Option<i64>,
    token_type: Option<String>,
    id_token: Option<String>,
    email: Option<String>,
    session_id: Option<String>,
    project_id: Option<String>,
    is_gcp_tos: Option<bool>,
    oauth_client_key: Option<String>,
    granted_scopes: Option<String>,
}

impl<'de> Deserialize<'de> for TokenData {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawTokenData::deserialize(deserializer)?;
        let token_type = match raw.token_type {
            Some(tt) if !tt.is_empty() => tt,
            _ => "Bearer".to_string(),
        };
        let project_id = Self::sanitize_project_id(raw.project_id.as_deref());
        let is_gcp_tos = if project_id.is_none() {
            false
        } else {
            raw.is_gcp_tos.unwrap_or(false)
        };
        Ok(Self {
            access_token: raw.access_token.unwrap_or_default(),
            refresh_token: raw.refresh_token.unwrap_or_default(),
            expires_in: raw.expires_in.unwrap_or(3600),
            expiry_timestamp: raw.expiry_timestamp.unwrap_or(0),
            token_type,
            id_token: raw.id_token,
            email: raw.email,
            session_id: raw.session_id,
            project_id,
            is_gcp_tos,
            oauth_client_key: raw.oauth_client_key,
            granted_scopes: raw.granted_scopes,
        })
    }
}

impl TokenData {
    pub const AICODE_SCOPE: &'static str = "https://www.googleapis.com/auth/aicode";
    pub const PLACEHOLDER_PROJECT_ID: &'static str = "aicode-consumers";

    /// Construct a sanitized `TokenData`, enforcing placeholder `project_id`, `is_gcp_tos`, and `token_type` invariants.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        access_token: impl Into<String>,
        refresh_token: impl Into<String>,
        expires_in: i64,
        expiry_timestamp: i64,
        token_type: impl Into<String>,
        id_token: Option<String>,
        email: Option<String>,
        session_id: Option<String>,
        project_id: Option<String>,
        is_gcp_tos: bool,
        oauth_client_key: Option<String>,
        granted_scopes: Option<String>,
    ) -> Self {
        let tt = token_type.into();
        let sanitized_project = Self::sanitize_project_id(project_id.as_deref());
        let effective_tos = if sanitized_project.is_none() {
            false
        } else {
            is_gcp_tos
        };
        Self {
            access_token: access_token.into(),
            refresh_token: refresh_token.into(),
            expires_in,
            expiry_timestamp,
            token_type: if tt.is_empty() {
                "Bearer".to_string()
            } else {
                tt
            },
            id_token,
            email,
            session_id,
            project_id: sanitized_project,
            is_gcp_tos: effective_tos,
            oauth_client_key,
            granted_scopes,
        }
    }

    pub fn sanitize_project_id(value: Option<&str>) -> Option<String> {
        let trimmed = value?.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(Self::PLACEHOLDER_PROJECT_ID) {
            return None;
        }
        Some(trimmed.to_string())
    }

    pub fn lacks_aicode_scope(&self) -> bool {
        let Some(scopes) = self.granted_scopes.as_deref() else {
            return false;
        };
        let trimmed = scopes.trim();
        if trimmed.is_empty() {
            return false;
        }
        !trimmed
            .split_whitespace()
            .any(|part| part == Self::AICODE_SCOPE)
    }
}

fn deserialize_clamped_percentage<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = i32::deserialize(deserializer)?;
    Ok(raw.clamp(0, 100))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct ModelQuota {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_clamped_percentage")]
    pub percentage: i32,
    #[serde(default)]
    pub reset_time: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_exhausted: Option<bool>,
}

impl ModelQuota {
    pub fn new(
        name: impl Into<String>,
        display_name: Option<String>,
        percentage: i32,
        reset_time: impl Into<String>,
        summary_exhausted: Option<bool>,
    ) -> Self {
        Self {
            name: name.into(),
            display_name,
            percentage: percentage.clamp(0, 100),
            reset_time: reset_time.into(),
            summary_exhausted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct QuotaSummaryWindow {
    pub id: String,
    /// `"5h"` | `"weekly"` | other
    pub period: String,
    #[serde(default, deserialize_with = "deserialize_clamped_percentage")]
    pub percentage: i32,
    #[serde(default)]
    pub reset_time: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_exhausted: Option<bool>,
}

impl QuotaSummaryWindow {
    pub fn new(
        id: impl Into<String>,
        period: impl Into<String>,
        percentage: i32,
        reset_time: impl Into<String>,
        summary_exhausted: Option<bool>,
    ) -> Self {
        Self {
            id: id.into(),
            period: period.into(),
            percentage: percentage.clamp(0, 100),
            reset_time: reset_time.into(),
            summary_exhausted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct QuotaSummaryGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub windows: Vec<QuotaSummaryWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct CreditInfo {
    pub credit_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_credit_amount_for_usage: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct QuotaData {
    pub models: Vec<ModelQuota>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_summary_groups: Option<Vec<QuotaSummaryGroup>>,
    pub credits: Vec<CreditInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier_id: Option<String>,
    pub is_gcp_tos: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub is_forbidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queried_with_agy: Option<bool>,
    pub quota_data_stale: bool,
    pub quota_summary_stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_summary_updated_at: Option<i64>,
    pub last_updated: i64,
}

impl Default for QuotaData {
    fn default() -> Self {
        Self {
            models: Vec::new(),
            quota_summary_groups: None,
            credits: Vec::new(),
            subscription_tier: None,
            tier_id: None,
            is_gcp_tos: false,
            project_id: None,
            is_forbidden: false,
            queried_with_agy: None,
            quota_data_stale: false,
            quota_summary_stale: false,
            quota_summary_updated_at: None,
            last_updated: Utc::now().timestamp(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
struct RawQuotaData {
    models: Option<Vec<ModelQuota>>,
    quota_summary_groups: Option<Vec<QuotaSummaryGroup>>,
    credits: Option<Vec<CreditInfo>>,
    subscription_tier: Option<String>,
    tier_id: Option<String>,
    is_gcp_tos: Option<bool>,
    project_id: Option<String>,
    is_forbidden: Option<bool>,
    queried_with_agy: Option<bool>,
    quota_data_stale: Option<bool>,
    quota_summary_stale: Option<bool>,
    quota_summary_updated_at: Option<i64>,
    last_updated: Option<i64>,
}

impl<'de> Deserialize<'de> for QuotaData {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawQuotaData::deserialize(deserializer)?;
        Ok(Self {
            models: raw.models.unwrap_or_default(),
            quota_summary_groups: raw.quota_summary_groups,
            credits: raw.credits.unwrap_or_default(),
            subscription_tier: raw.subscription_tier,
            tier_id: raw.tier_id,
            is_gcp_tos: raw.is_gcp_tos.unwrap_or(false),
            project_id: TokenData::sanitize_project_id(raw.project_id.as_deref()),
            is_forbidden: raw.is_forbidden.unwrap_or(false),
            queried_with_agy: raw.queried_with_agy,
            quota_data_stale: raw.quota_data_stale.unwrap_or(false),
            quota_summary_stale: raw.quota_summary_stale.unwrap_or(false),
            quota_summary_updated_at: raw.quota_summary_updated_at,
            last_updated: raw.last_updated.unwrap_or(0),
        })
    }
}

impl QuotaData {
    pub fn total_available_credits(&self) -> Option<f64> {
        let mut total = 0.0;
        let mut has_valid = false;
        for credit in &self.credits {
            let Some(raw) = credit.credit_amount.as_deref() else {
                continue;
            };
            let cleaned = raw.replace(',', "");
            let trimmed = cleaned.trim();
            if let Ok(val) = trimmed.parse::<f64>() {
                if val.is_finite() && val >= 0.0 {
                    total += val;
                    has_valid = true;
                }
            }
        }
        has_valid.then_some(total)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct QuotaErrorInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trajectory_id: Option<String>,
    #[serde(default = "now_unix_seconds")]
    pub timestamp: i64,
}

impl QuotaErrorInfo {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
            reason: None,
            validation_url: None,
            appeal_url: None,
            trajectory_id: None,
            timestamp: now_unix_seconds(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct AgyQuotaCheckError {
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct AgyQuotaCheck {
    /// Microseconds since Unix epoch.
    #[serde(default = "now_unix_micros")]
    pub started_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<AgyQuotaCheckError>,
    #[serde(default)]
    pub fallback_succeeded: bool,
}

impl Default for AgyQuotaCheck {
    fn default() -> Self {
        Self {
            started_at: now_unix_micros(),
            error: None,
            fallback_succeeded: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Account {
    pub id: String,
    pub email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub created_at: i64,
    pub last_used: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_switched_at: Option<i64>,

    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,

    // Local encrypted sensitive credentials
    #[serde(skip_serializing_if = "Option::is_none")]
    pub two_factor_secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mail_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aux_email: Option<String>,

    // Status & risk control
    pub pending_oauth: bool,
    pub disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_at: Option<i64>,
    pub protected_models: BTreeSet<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_error: Option<QuotaErrorInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agy_quota_check: Option<AgyQuotaCheck>,

    // Core payload
    pub token: TokenData,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota: Option<QuotaData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_updated_at: Option<i64>,

    // Internal guard fields
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_generation: Option<String>,
    /// Legacy egress proxy URL: persisted ONLY in local encrypted file, NEVER serialized to IPC/WS/export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub egress_proxy_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
struct RawAccount {
    id: Option<String>,
    email: Option<String>,
    name: Option<String>,
    created_at: Option<i64>,
    last_used: Option<i64>,
    last_switched_at: Option<i64>,
    tags: Option<Vec<String>>,
    notes: Option<String>,
    two_factor_secret: Option<String>,
    account_password: Option<String>,
    phone_number: Option<String>,
    mail_url: Option<String>,
    aux_email: Option<String>,
    pending_oauth: Option<bool>,
    disabled: Option<bool>,
    disabled_reason: Option<String>,
    disabled_at: Option<i64>,
    protected_models: Option<BTreeSet<String>>,
    quota_error: Option<QuotaErrorInfo>,
    agy_quota_check: Option<AgyQuotaCheck>,
    token: Option<TokenData>,
    quota: Option<QuotaData>,
    usage_updated_at: Option<i64>,
    storage_generation: Option<String>,
    egress_proxy_url: Option<String>,
}

impl<'de> Deserialize<'de> for Account {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawAccount::deserialize(deserializer)?;
        let email = raw.email.unwrap_or_default().trim().to_string();
        let id = raw
            .id
            .unwrap_or_else(|| Self::deterministic_id(&email));
        let now = now_unix_seconds();
        let created_at = raw.created_at.unwrap_or(now);
        let last_used = raw.last_used.unwrap_or(created_at);
        let tags = Self::normalize_tags(&raw.tags.unwrap_or_default());

        Ok(Self {
            id,
            email,
            name: raw.name,
            created_at,
            last_used,
            last_switched_at: raw.last_switched_at,
            tags,
            notes: raw.notes,
            two_factor_secret: raw.two_factor_secret,
            account_password: raw.account_password,
            phone_number: raw.phone_number,
            mail_url: raw.mail_url,
            aux_email: raw.aux_email,
            pending_oauth: raw.pending_oauth.unwrap_or(false),
            disabled: raw.disabled.unwrap_or(false),
            disabled_reason: raw.disabled_reason,
            disabled_at: raw.disabled_at,
            protected_models: raw.protected_models.unwrap_or_default(),
            quota_error: raw.quota_error,
            agy_quota_check: raw.agy_quota_check,
            token: raw.token.unwrap_or_default(),
            quota: raw.quota,
            usage_updated_at: raw.usage_updated_at,
            storage_generation: raw.storage_generation,
            egress_proxy_url: raw.egress_proxy_url,
        })
    }
}

impl Account {
    pub fn new(email: impl Into<String>) -> Self {
        let normalized_email = email.into().trim().to_string();
        let now = now_unix_seconds();
        Self {
            id: Self::deterministic_id(&normalized_email),
            email: normalized_email,
            name: None,
            created_at: now,
            last_used: now,
            last_switched_at: None,
            tags: Vec::new(),
            notes: None,
            two_factor_secret: None,
            account_password: None,
            phone_number: None,
            mail_url: None,
            aux_email: None,
            pending_oauth: false,
            disabled: false,
            disabled_reason: None,
            disabled_at: None,
            protected_models: BTreeSet::new(),
            quota_error: None,
            agy_quota_check: None,
            token: TokenData::default(),
            quota: None,
            usage_updated_at: None,
            storage_generation: Some(Uuid::new_v4().to_string()),
            egress_proxy_url: None,
        }
    }

    pub fn deterministic_id(email: &str) -> String {
        let normalized = email.trim().to_lowercase();
        let digest = Md5::digest(normalized.as_bytes());
        format!("antigravity_{}", hex::encode(digest))
    }

    pub fn normalize_tags(raw: &[String]) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for tag in raw {
            let clean: String = tag.trim().to_lowercase().chars().take(20).collect();
            if clean.is_empty() || !seen.insert(clean.clone()) {
                continue;
            }
            result.push(clean);
            if result.len() >= 10 {
                break;
            }
        }
        result
    }

    /// Return a redacted copy suitable for external export (never contains `egress_proxy_url`;
    /// strips sensitive notes unless opted in).
    pub fn sanitized_for_export(&self, include_sensitive_notes: bool) -> Self {
        let mut copy = self.clone();
        copy.egress_proxy_url = None;
        if !include_sensitive_notes {
            copy.two_factor_secret = None;
            copy.account_password = None;
            copy.phone_number = None;
            copy.mail_url = None;
            copy.aux_email = None;
        }
        copy
    }

    pub fn masked_email(&self) -> String {
        let Some((local, domain)) = self.email.split_once('@') else {
            return "***".to_string();
        };
        let chars: Vec<char> = local.chars().collect();
        if chars.len() <= 2 {
            let prefix: String = chars.iter().take(1).collect();
            return format!("{prefix}***@{domain}");
        }
        let prefix: String = chars.iter().take(2).collect();
        let suffix: char = chars[chars.len() - 1];
        format!("{prefix}***{suffix}@{domain}")
    }

    pub fn is_tos_violation(&self) -> bool {
        self.disabled_reason
            .as_deref()
            .map(|r| r.to_lowercase().contains("tos_violation"))
            .unwrap_or(false)
    }

    pub fn is_verification_required(&self) -> bool {
        self.disabled_reason
            .as_deref()
            .map(|r| r.to_lowercase().contains("verification_required"))
            .unwrap_or(false)
    }

    pub fn is_subscription_required(&self) -> bool {
        self.disabled_reason
            .as_deref()
            .map(|r| r.to_lowercase().contains("subscription_required"))
            .unwrap_or(false)
    }

    pub fn is_invalid_grant(&self) -> bool {
        self.disabled_reason
            .as_deref()
            .map(|r| r.to_lowercase().contains("invalid_grant"))
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct AccountSummary {
    pub id: String,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub last_used: i64,
}

impl From<&Account> for AccountSummary {
    fn from(account: &Account) -> Self {
        Self {
            id: account.id.clone(),
            email: account.email.clone(),
            name: account.name.clone(),
            created_at: account.created_at,
            last_used: account.last_used,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct AccountIndex {
    #[serde(default = "default_account_index_version")]
    pub version: String,
    #[serde(default)]
    pub accounts: Vec<AccountSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_account_id: Option<String>,
}

fn default_account_index_version() -> String {
    "2.0".to_string()
}

impl Default for AccountIndex {
    fn default() -> Self {
        Self {
            version: default_account_index_version(),
            accounts: Vec::new(),
            current_account_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CurrentAccountPointer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default = "now_unix_seconds")]
    pub updated_at: i64,
}

impl CurrentAccountPointer {
    pub fn new(account_id: Option<String>, email: Option<String>) -> Self {
        Self {
            account_id,
            email,
            updated_at: now_unix_seconds(),
        }
    }
}

/// Account group stored in `account_groups.sqlite` (`camelCase` in JSON IPC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountGroup {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub account_ids: Vec<String>,
    #[serde(default = "now_unix_seconds")]
    pub created_at: i64,
}

impl AccountGroup {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: new_uuid_lowercase(),
            name: name.into(),
            sort_order: 0,
            account_ids: Vec::new(),
            created_at: now_unix_seconds(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleBinItemMeta {
    pub recycle_id: String,
    pub account_id: String,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_tier: Option<String>,
    #[serde(default)]
    pub deleted_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_storage_generation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleBinSnapshot {
    pub meta: RecycleBinItemMeta,
    pub account: Account,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BatchDeleteJobStatus {
    #[default]
    Running,
    Paused,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDeleteJob {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    #[serde(default)]
    pub status: BatchDeleteJobStatus,
    #[serde(default)]
    pub account_ids: Vec<String>,
    #[serde(default)]
    pub completed_ids: Vec<String>,
    #[serde(default)]
    pub failed: BTreeMap<String, String>,
    #[serde(default = "now_unix_seconds")]
    pub created_at: i64,
    #[serde(default = "now_unix_seconds")]
    pub updated_at: i64,
}

impl BatchDeleteJob {
    pub fn new(account_ids: Vec<String>) -> Self {
        let now = now_unix_seconds();
        Self {
            id: new_uuid_lowercase(),
            status: BatchDeleteJobStatus::Running,
            account_ids,
            completed_ids: Vec::new(),
            failed: BTreeMap::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn pending_ids(&self) -> Vec<String> {
        let mut done: HashSet<&str> = self.completed_ids.iter().map(String::as_str).collect();
        done.extend(self.failed.keys().map(String::as_str));
        self.account_ids
            .iter()
            .filter(|id| !done.contains(id.as_str()))
            .cloned()
            .collect()
    }
}

fn now_unix_seconds() -> i64 {
    Utc::now().timestamp()
}

fn now_unix_micros() -> i64 {
    Utc::now().timestamp_micros()
}

fn new_uuid_lowercase() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_data_custom_decode_enforces_invariants() {
        let raw = r#"{
            "access_token": "at",
            "refresh_token": "rt",
            "token_type": "",
            "project_id": "aicode-consumers",
            "is_gcp_tos": true
        }"#;
        let tok: TokenData = serde_json::from_str(raw).expect("decode token");
        assert_eq!(tok.token_type, "Bearer");
        assert_eq!(tok.project_id, None);
        assert!(!tok.is_gcp_tos);
        assert_eq!(tok.expires_in, 3600);

        let raw_valid_proj = r#"{
            "project_id": "  my-gcp-project  ",
            "is_gcp_tos": true,
            "granted_scopes": "openid email"
        }"#;
        let tok2: TokenData = serde_json::from_str(raw_valid_proj).expect("decode token 2");
        assert_eq!(tok2.project_id.as_deref(), Some("my-gcp-project"));
        assert!(tok2.is_gcp_tos);
        assert!(tok2.lacks_aicode_scope());
    }

    #[test]
    fn model_quota_clamps_percentage() {
        let q: ModelQuota =
            serde_json::from_str(r#"{"name":"gemini","percentage":142}"#).expect("decode quota");
        assert_eq!(q.percentage, 100);
        let q2: ModelQuota =
            serde_json::from_str(r#"{"name":"gemini","percentage":-5}"#).expect("decode quota2");
        assert_eq!(q2.percentage, 0);
    }

    #[test]
    fn account_helpers_and_snake_case_roundtrip() {
        assert_eq!(
            Account::deterministic_id("  Alice@Example.COM "),
            Account::deterministic_id("alice@example.com")
        );
        assert!(Account::deterministic_id("alice@example.com").starts_with("antigravity_"));

        let tags = Account::normalize_tags(&[
            "  Work ".into(),
            "work".into(),
            "".into(),
            "a".repeat(25),
        ]);
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0], "work");
        assert_eq!(tags[1].len(), 20);

        let mut acc = Account::new("alice@example.com");
        acc.egress_proxy_url = Some("http://secret:pass@127.0.0.1:7890".into());
        acc.account_password = Some("hunter2".into());
        assert_eq!(acc.masked_email(), "al***e@example.com");

        let exported = acc.sanitized_for_export(false);
        assert!(exported.egress_proxy_url.is_none());
        assert!(exported.account_password.is_none());

        let exported_notes = acc.sanitized_for_export(true);
        assert!(exported_notes.egress_proxy_url.is_none());
        assert_eq!(exported_notes.account_password.as_deref(), Some("hunter2"));

        let json = serde_json::to_string(&acc).expect("serialize account");
        assert!(json.contains("\"created_at\""));
        assert!(json.contains("\"last_used\""));
        assert!(json.contains("\"pending_oauth\""));
        assert!(json.contains("\"protected_models\""));
    }
}
