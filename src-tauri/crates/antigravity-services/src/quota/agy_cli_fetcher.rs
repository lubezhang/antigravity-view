//! Primary quota channel: isolated `agy usage --json` + `agy -p /credits` with concurrency cap 3,
//! per-account stable `installation_id`, `confstr` temp HOME (`0o700`), `cli.log` email & file-storage
//! verification, renewed token writeback, error classification, and secret redaction.
//!
//! Matches `Sources/AntigravityServices/Quota/AgyCliQuotaFetcher.swift` without depending on `crate::client`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use antigravity_core::crypto::{sha256_hex, to_compact_sorted_json, write_atomic};
use antigravity_core::domain::{QuotaProjection, TierNormalizer};
use antigravity_core::models::{
    Account, CreditInfo, ModelQuota, QuotaData, QuotaSummaryGroup, TokenData,
};
use antigravity_core::paths::{expand_tilde, DataPaths};
use antigravity_core::storage::ConfigStore;
use chrono::{DateTime, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::quota::cloud_code_client::{CloudCodeHttpClient, LoadCodeAssistResult};

static SECRET_PATTERN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"ya29\.[A-Za-z0-9._-]+|1//[A-Za-z0-9._/-]+|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+",
    )
    .expect("valid secret redaction regex")
});

const STRIPPED_ENV_KEYS: &[&str] = &[
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "AGY_ADC_AUTH",
    "GOOGLE_GEMINI_BASE_URL",
    "CLOUD_CODE_URL",
];

/// Inner token object inside `antigravity-oauth-token` / Keychain shared credential JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedCredentialInnerToken {
    pub access_token: String,
    pub token_type: String,
    pub refresh_token: String,
    pub expiry: String,
}

/// Shared OAuth credential JSON schema consumed by `agy` CLI (`antigravity-oauth-token`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedCredentialPayload {
    pub token: SharedCredentialInnerToken,
    pub auth_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token_email: Option<String>,
}

impl SharedCredentialPayload {
    pub fn from_token(token_data: &TokenData, email: Option<&str>) -> Self {
        let dt = DateTime::<Utc>::from_timestamp(token_data.expiry_timestamp, 0)
            .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).expect("unix epoch"));
        let expiry = dt.format("%Y-%m-%dT%H:%M:%S.000000Z").to_string();
        let token_type = if token_data.token_type.is_empty() {
            "Bearer".to_string()
        } else {
            token_data.token_type.clone()
        };
        let id_token = token_data
            .id_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let id_token_email = email
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Self {
            token: SharedCredentialInnerToken {
                access_token: token_data.access_token.clone(),
                token_type,
                refresh_token: token_data.refresh_token.clone(),
                expiry,
            },
            auth_method: "consumer".to_string(),
            id_token,
            id_token_email,
        }
    }
}

/// Result returned by `AgyCliQuotaFetcher::fetch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyCliQuotaResult {
    pub quota: QuotaData,
    pub renewed_token: Option<TokenData>,
    pub updated_project_id: Option<String>,
    pub updated_is_gcp_tos: Option<bool>,
}

/// Merged subscription tier, project ID, GCP ToS flag, and credits from `agy` + `loadCodeAssist`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedSubscriptionMetadata {
    pub subscription_tier: Option<String>,
    pub tier_id: Option<String>,
    pub project_id: Option<String>,
    pub is_gcp_tos: bool,
    pub credits: Vec<CreditInfo>,
    pub updated_project_id: Option<String>,
    pub updated_is_gcp_tos: Option<bool>,
}

/// Errors produced by isolated `agy` CLI quota fetching.
#[derive(Debug, Error)]
pub enum AgyCliQuotaError {
    #[error("未安装 agy CLI")]
    CliNotInstalled,

    #[error("agy CLI 版本过低 ({0}，需 >= 1.5.22)")]
    CliVersionTooOld(String),

    #[error("ANTIGRAVITY_QUOTA_CLI_IDENTITY_MISMATCH (expected {expected}, actual {})", actual.as_deref().unwrap_or("none"))]
    IdentityMismatch {
        expected: String,
        actual: Option<String>,
    },

    #[error("[{reason}] {detail}")]
    Classified {
        reason: String,
        detail: String,
        exit_code: Option<i32>,
        cli_path: String,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Other(String),
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct AgyCommandOutput {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

/// Primary quota fetcher executing `agy usage --json` and `agy -p /credits` in an isolated `0o700` temp HOME.
pub struct AgyCliQuotaFetcher {
    paths: DataPaths,
    config_store: Arc<ConfigStore>,
    cloud_code_client: CloudCodeHttpClient,
    semaphore: Arc<Semaphore>,
    agy_path_override: Option<Option<PathBuf>>,
}

impl std::fmt::Debug for AgyCliQuotaFetcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgyCliQuotaFetcher")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl AgyCliQuotaFetcher {
    pub const MAX_CONCURRENCY: usize = 3;
    pub const OUTPUT_LIMIT_BYTES: usize = 256 * 1024;
    pub const MIN_AGY_CLI_VERSION: (u32, u32, u32) = (1, 5, 22);

    pub fn new(
        paths: DataPaths,
        config_store: Arc<ConfigStore>,
        cloud_code_client: CloudCodeHttpClient,
    ) -> Self {
        Self {
            paths,
            config_store,
            cloud_code_client,
            semaphore: Arc::new(Semaphore::new(Self::MAX_CONCURRENCY)),
            agy_path_override: None,
        }
    }

    /// Override `agy` binary discovery (`Some(None)` forces `CliNotInstalled`; `Some(Some(p))` pins binary).
    pub fn with_agy_path_override(mut self, path: Option<PathBuf>) -> Self {
        self.agy_path_override = Some(path);
        self
    }

    /// Locate `agy` executable without depending on `crate::client`.
    pub fn resolve_agy_executable_path(configured_path: Option<&str>) -> Option<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(c) = configured_path.map(str::trim).filter(|s| !s.is_empty()) {
            candidates.push(expand_tilde(c));
        }
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".local/bin/agy"));
            candidates.push(home.join(".gemini/bin/agy"));
        }
        candidates.push(PathBuf::from("/usr/local/bin/agy"));
        candidates.push(PathBuf::from("/opt/homebrew/bin/agy"));

        for path in candidates {
            if is_executable_file(&path) {
                return Some(path);
            }
        }
        if let Ok(path_env) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_env) {
                let candidate = dir.join("agy");
                if is_executable_file(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// Probe `agy --version` in an isolated temp directory with a 4s timeout.
    pub async fn probe_agy_version(agy_path: &Path) -> Option<(u32, u32, u32)> {
        let tmp = DataPaths::darwin_user_temp_directory()
            .join(format!("agv-ver-{}", Uuid::new_v4().simple()));
        create_dir_0700(&tmp).ok()?;
        let _guard = TempDirGuard::new(tmp.clone());

        let mut env: HashMap<String, String> = std::env::vars().collect();
        env.insert("HOME".to_string(), tmp.to_string_lossy().into_owned());
        env.insert(
            "GEMINI_HOME".to_string(),
            tmp.join(".gemini").to_string_lossy().into_owned(),
        );
        env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), "true".to_string());
        env.insert("AGY_CLI_NONINTERACTIVE_HEADLESS".to_string(), "1".to_string());

        let out = run_agy_command(
            agy_path,
            &["--version"],
            &tmp,
            &env,
            Duration::from_secs(4),
        )
        .await
        .ok()?;
        if out.exit_code != 0 {
            return None;
        }
        let first_line = out
            .stdout
            .lines()
            .chain(out.stderr.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())?;
        parse_agy_semver(first_line)
    }

    /// Fetch quota, credits, and subscription metadata for `account` via isolated `agy` CLI.
    pub async fn fetch(
        &self,
        account: &Account,
        proxy_env: &HashMap<String, String>,
    ) -> Result<AgyCliQuotaResult, AgyCliQuotaError> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|e| AgyCliQuotaError::Other(format!("Semaphore closed: {e}")))?;

        let cfg = self.config_store.load();
        let agy_path = match &self.agy_path_override {
            Some(ov) => ov.clone(),
            None => Self::resolve_agy_executable_path(Some(&cfg.antigravity_cli_path)),
        }
        .ok_or(AgyCliQuotaError::CliNotInstalled)?;
        let agy_path_str = agy_path.to_string_lossy().into_owned();

        if let Some(sv) = Self::probe_agy_version(&agy_path).await {
            if sv < Self::MIN_AGY_CLI_VERSION {
                return Err(AgyCliQuotaError::CliVersionTooOld(format!(
                    "{}.{}.{}",
                    sv.0, sv.1, sv.2
                )));
            }
        }

        // Create isolated macOS user temp HOME (`0o700`) via confstr(_CS_DARWIN_USER_TEMP_DIR)
        let temp_home = DataPaths::darwin_user_temp_directory()
            .join(format!("cockpit-agy-{}", Uuid::new_v4().to_string().to_lowercase()));
        let profile_dir = temp_home.join(".gemini").join("antigravity-cli");
        create_dir_0700(&temp_home)?;
        create_dir_0700(&temp_home.join(".gemini"))?;
        create_dir_0700(&profile_dir)?;
        let _temp_guard = TempDirGuard::new(temp_home.clone());

        // Stable per-account installation_id
        let install_id = self.load_or_create_installation_id(&account.id);
        write_atomic(
            install_id.as_bytes(),
            &profile_dir.join("installation_id"),
            0o600,
            false,
        )
        .map_err(|e| AgyCliQuotaError::Other(e.to_string()))?;

        // Write isolated oauth token payload (including id_token_email)
        let payload =
            SharedCredentialPayload::from_token(&account.token, Some(account.email.as_str()));
        let token_bytes = to_compact_sorted_json(&payload)
            .map_err(|e| AgyCliQuotaError::Other(e.to_string()))?;
        let token_file = profile_dir.join("antigravity-oauth-token");
        write_atomic(&token_bytes, &token_file, 0o600, false)
            .map_err(|e| AgyCliQuotaError::Other(e.to_string()))?;

        // Prepare sanitized isolated environment
        let mut env: HashMap<String, String> = std::env::vars().collect();
        for bad in STRIPPED_ENV_KEYS {
            env.remove(*bad);
        }
        let temp_home_str = temp_home.to_string_lossy().into_owned();
        env.insert("HOME".to_string(), temp_home_str.clone());
        env.insert("USERPROFILE".to_string(), temp_home_str.clone());
        env.insert("TMPDIR".to_string(), temp_home_str.clone());
        env.insert("TMP".to_string(), temp_home_str.clone());
        env.insert("TEMP".to_string(), temp_home_str);
        env.insert(
            "GEMINI_HOME".to_string(),
            temp_home.join(".gemini").to_string_lossy().into_owned(),
        );
        env.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string());
        env.insert("AGY_CLI_NONINTERACTIVE_HEADLESS".to_string(), "1".to_string());
        env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), "true".to_string());
        for (k, v) in proxy_env {
            env.insert(k.clone(), v.clone());
        }

        // Command 1: `agy usage --json` (30s timeout)
        let usage_out = run_agy_command(
            &agy_path,
            &["usage", "--json"],
            &temp_home,
            &env,
            Duration::from_secs(30),
        )
        .await?;

        if usage_out.exit_code != 0 {
            let combined = format!("{}\n{}", usage_out.stdout, usage_out.stderr);
            let reason = Self::classify_cli_error(&combined).to_string();
            let detail = Self::redact_sensitive(&combined, account, proxy_env);
            return Err(AgyCliQuotaError::Classified {
                reason,
                detail,
                exit_code: Some(usage_out.exit_code),
                cli_path: agy_path_str,
            });
        }

        // Verify cli.log identity & file-based token storage
        Self::verify_cli_log_identity(&profile_dir, &account.email)?;

        let Some((groups, bucket_models)) = Self::parse_usage_command_json(&usage_out.stdout) else {
            let combined = format!("{}\n{}", usage_out.stdout, usage_out.stderr);
            let detail = Self::redact_sensitive(&combined, account, proxy_env);
            return Err(AgyCliQuotaError::Classified {
                reason: "invalid_usage_json".to_string(),
                detail,
                exit_code: Some(0),
                cli_path: agy_path_str,
            });
        };

        // Read back renewed token if `agy usage` refreshed it, so loadCodeAssist uses the latest access token.
        let renewed_after_usage = read_renewed_token(&token_file, &account.token);
        let token_for_assist = renewed_after_usage.as_ref().unwrap_or(&account.token);

        // Run Command 2 (`/credits`, 12s) and `loadCodeAssist` (8s) concurrently
        let credits_fut = run_agy_command(
            &agy_path,
            &["-p", "/credits", "--output-format", "json", "--print-timeout", "10s"],
            &temp_home,
            &env,
            Duration::from_secs(12),
        );
        let assist_fut = self.cloud_code_client.load_code_assist(
            &token_for_assist.access_token,
            token_for_assist.project_id.as_deref(),
            token_for_assist.is_gcp_tos,
            Duration::from_secs(8),
            proxy_env,
        );

        let (credits_res, assist_res) = tokio::join!(credits_fut, assist_fut);

        let mut cli_credits: Option<Vec<CreditInfo>> = None;
        if let Ok(cred_out) = credits_res {
            if cred_out.exit_code == 0
                && Self::verify_cli_log_identity(&profile_dir, &account.email).is_ok()
            {
                if let Some(remaining_credits) = Self::parse_credits_command_json(&cred_out.stdout) {
                    cli_credits = Some(vec![CreditInfo {
                        credit_type: "AI_CREDITS".to_string(),
                        credit_amount: Some(remaining_credits.to_string()),
                        minimum_credit_amount_for_usage: None,
                    }]);
                }
            }
        }

        let assist_opt = assist_res.ok();
        let renewed = read_renewed_token(&token_file, &account.token).or(renewed_after_usage);
        let effective_token = renewed.as_ref().unwrap_or(&account.token);

        let merged = Self::merge_subscription_metadata(
            account.quota.as_ref(),
            effective_token,
            cli_credits.as_deref(),
            assist_opt.as_ref(),
        );

        let now_sec = Utc::now().timestamp();
        let quota = QuotaData {
            models: bucket_models,
            quota_summary_groups: Some(groups),
            credits: merged.credits,
            subscription_tier: merged.subscription_tier,
            tier_id: merged.tier_id,
            is_gcp_tos: merged.is_gcp_tos,
            project_id: merged.project_id,
            is_forbidden: false,
            queried_with_agy: Some(true),
            quota_data_stale: false,
            quota_summary_stale: false,
            quota_summary_updated_at: Some(now_sec),
            last_updated: now_sec,
        };

        Ok(AgyCliQuotaResult {
            quota,
            renewed_token: renewed,
            updated_project_id: merged.updated_project_id,
            updated_is_gcp_tos: merged.updated_is_gcp_tos,
        })
    }

    /// Merge existing quota metadata, CLI `/credits` output, and `loadCodeAssist` response.
    pub fn merge_subscription_metadata(
        existing_quota: Option<&QuotaData>,
        effective_token: &TokenData,
        cli_credits: Option<&[CreditInfo]>,
        assist: Option<&LoadCodeAssistResult>,
    ) -> MergedSubscriptionMetadata {
        let mut sub_tier = existing_quota.and_then(|q| q.subscription_tier.clone());
        let mut tier_id = existing_quota.and_then(|q| q.tier_id.clone());
        let mut project_id = TokenData::sanitize_project_id(effective_token.project_id.as_deref());
        let mut is_gcp_tos = effective_token.is_gcp_tos;
        let mut credits = cli_credits
            .map(|c| c.to_vec())
            .unwrap_or_else(|| existing_quota.map(|q| q.credits.clone()).unwrap_or_default());
        let mut updated_project_id: Option<String> = None;
        let mut updated_is_gcp_tos: Option<bool> = None;

        if let Some(assist) = assist {
            if TierNormalizer::is_valid_tier_string(assist.subscription_tier.as_deref()) {
                sub_tier = assist.subscription_tier.clone();
                tier_id = assist.tier_id.clone();
            } else if let Some(tid) = assist
                .tier_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                tier_id = Some(tid.to_string());
            }
            if let Some(assist_project) = TokenData::sanitize_project_id(assist.project_id.as_deref())
            {
                project_id = Some(assist_project.clone());
                updated_project_id = Some(assist_project);
            }
            let resolved_gcp_tos = if project_id.is_none() {
                false
            } else {
                assist.is_gcp_tos
            };
            is_gcp_tos = resolved_gcp_tos;
            updated_is_gcp_tos = Some(resolved_gcp_tos);
            if cli_credits.is_none() && !assist.credits.is_empty() {
                credits = assist.credits.clone();
            }
        }

        MergedSubscriptionMetadata {
            subscription_tier: sub_tier,
            tier_id,
            project_id,
            is_gcp_tos,
            credits,
            updated_project_id,
            updated_is_gcp_tos,
        }
    }

    fn load_or_create_installation_id(&self, account_id: &str) -> String {
        let hex_name = sha256_hex(account_id.as_bytes());
        let file = self.paths.cli_quota_installations_dir().join(hex_name);
        if let Ok(existing) = fs::read_to_string(&file) {
            let trimmed = existing.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        let fresh = Uuid::new_v4().to_string().to_lowercase();
        let _ = write_atomic(fresh.as_bytes(), &file, 0o600, false);
        fresh
    }

    /// Verify `cli.log` confirms file-based token storage and authenticated email matches `expected_email`.
    pub fn verify_cli_log_identity(
        profile_dir: &Path,
        expected_email: &str,
    ) -> Result<(), AgyCliQuotaError> {
        let log_path = profile_dir.join("cli.log");
        let raw = fs::read(&log_path).map_err(|_| AgyCliQuotaError::IdentityMismatch {
            expected: expected_email.to_string(),
            actual: None,
        })?;
        let slice_len = raw.len().min(Self::OUTPUT_LIMIT_BYTES);
        let text = String::from_utf8_lossy(&raw[..slice_len]);
        let lines: Vec<&str> = text.lines().collect();

        let uses_file_storage = lines.iter().any(|l| {
            l.contains("composite_token_storage.go:") && l.contains("Using file-based token storage")
        });

        let mut observed_email: Option<String> = None;
        for line in lines.iter().rev() {
            if line.contains("server_oauth.go:") {
                if let Some(idx) = line.find("applyAuthResult: email=") {
                    let tail = &line[idx + "applyAuthResult: email=".len()..];
                    let tok = tail.split_whitespace().next().unwrap_or("");
                    let clean = tok.trim_matches(|c| c == '"' || c == ',' || c == ';');
                    if clean.contains('@') {
                        observed_email = Some(clean.to_string());
                        break;
                    }
                }
            }
        }

        let matches = uses_file_storage
            && observed_email
                .as_deref()
                .is_some_and(|actual| actual.eq_ignore_ascii_case(expected_email.trim()));

        if matches {
            Ok(())
        } else {
            Err(AgyCliQuotaError::IdentityMismatch {
                expected: expected_email.to_string(),
                actual: observed_email,
            })
        }
    }

    pub fn parse_usage_command_json(
        raw: &str,
    ) -> Option<(Vec<QuotaSummaryGroup>, Vec<ModelQuota>)> {
        let obj: Value = serde_json::from_str(raw).ok()?;
        if obj.get("status").and_then(Value::as_str) != Some("SUCCESS") {
            return None;
        }
        let cmd = obj.get("command")?.as_object()?;
        let name = cmd
            .get("name")
            .and_then(Value::as_str)?
            .trim_matches('/');
        if name != "usage" {
            return None;
        }
        let cmd_data = cmd.get("data")?;
        if !cmd_data.is_object() {
            return None;
        }
        let normalized_bytes = serde_json::to_vec(cmd_data).ok()?;
        CloudCodeHttpClient::parse_quota_summary_json(&normalized_bytes)
    }

    pub fn parse_credits_command_json(raw: &str) -> Option<u64> {
        let obj: Value = serde_json::from_str(raw).ok()?;
        if obj.get("status").and_then(Value::as_str) != Some("SUCCESS") {
            return None;
        }
        let cmd = obj.get("command")?.as_object()?;
        let name = cmd
            .get("name")
            .and_then(Value::as_str)?
            .trim_matches('/');
        if name != "credits" {
            return None;
        }
        let cmd_data = cmd.get("data")?.as_object()?;
        let rem = cmd_data.get("remaining_credits")?;
        rem.as_u64()
            .or_else(|| rem.as_i64().filter(|&v| v >= 0).map(|v| v as u64))
            .or_else(|| {
                rem.as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .map(|v| v as u64)
            })
    }

    pub fn classify_cli_error(text: &str) -> &'static str {
        let lower = text.to_ascii_lowercase();
        if lower.contains("invalid_grant") {
            return "invalid_grant";
        }
        if lower.contains("validation_required") || lower.contains("verify your account") {
            return "verification_required";
        }
        if lower.contains("subscription_required") || lower.contains("subscription required") {
            return "subscription_required";
        }
        if lower.contains("your current account is not eligible for antigravity") {
            return "region_ineligible";
        }
        if lower.contains("authentication required")
            || lower.contains("not authenticated")
            || lower.contains("you are not logged into antigravity")
        {
            return "auth_required";
        }
        if lower.contains("https://www.googleapis.com/oauth2/v2/userinfo") && lower.contains(": eof")
        {
            return "userinfo_connection_closed";
        }
        "cli_failed"
    }

    /// Redact OAuth tokens, JWTs, and authenticated proxy URLs, capping output to 1200 characters.
    pub fn redact_sensitive(
        raw: &str,
        account: &Account,
        proxy_env: &HashMap<String, String>,
    ) -> String {
        let mut text = raw.to_string();
        let secrets = [
            account.token.access_token.as_str(),
            account.token.refresh_token.as_str(),
            account.token.id_token.as_deref().unwrap_or(""),
        ];
        for secret in secrets {
            if !secret.is_empty() {
                text = text.replace(secret, "[REDACTED]");
            }
        }
        for val in proxy_env.values() {
            if val.contains('@') {
                text = text.replace(val, "[REDACTED_PROXY]");
            }
        }
        text = SECRET_PATTERN.replace_all(&text, "[REDACTED]").into_owned();
        if text.chars().count() > 1200 {
            let truncated: String = text.chars().take(1200).collect();
            return format!("{truncated}...");
        }
        text
    }
}

fn read_renewed_token(file_path: &Path, original: &TokenData) -> Option<TokenData> {
    let bytes = fs::read(file_path).ok()?;
    let payload: SharedCredentialPayload = serde_json::from_slice(&bytes).ok()?;
    let exp_ms = QuotaProjection::parse_rfc3339_ms(&payload.token.expiry)?;
    let exp_sec = exp_ms / 1000;
    let now_sec = Utc::now().timestamp();
    if exp_sec <= now_sec {
        return None;
    }

    let changed = payload.token.access_token != original.access_token
        || payload.token.refresh_token != original.refresh_token
        || exp_sec != original.expiry_timestamp
        || (payload.id_token.is_some() && payload.id_token != original.id_token);
    if !changed {
        return None;
    }

    let mut copy = original.clone();
    copy.access_token = payload.token.access_token;
    if !payload.token.refresh_token.is_empty() {
        copy.refresh_token = payload.token.refresh_token;
    }
    copy.expiry_timestamp = exp_sec;
    if let Some(idt) = payload.id_token.filter(|s| !s.is_empty()) {
        copy.id_token = Some(idt);
    }
    Some(copy)
}

async fn run_agy_command(
    agy_path: &Path,
    args: &[&str],
    cwd: &Path,
    env: &HashMap<String, String>,
    timeout: Duration,
) -> Result<AgyCommandOutput, AgyCliQuotaError> {
    let mut cmd = Command::new(agy_path);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let out_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(reader) = stdout_pipe.take() {
            let mut limited = reader.take((AgyCliQuotaFetcher::OUTPUT_LIMIT_BYTES + 1) as u64);
            let _ = limited.read_to_end(&mut buf).await;
        }
        buf.truncate(AgyCliQuotaFetcher::OUTPUT_LIMIT_BYTES);
        buf
    });
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(reader) = stderr_pipe.take() {
            let mut limited = reader.take((AgyCliQuotaFetcher::OUTPUT_LIMIT_BYTES + 1) as u64);
            let _ = limited.read_to_end(&mut buf).await;
        }
        buf.truncate(AgyCliQuotaFetcher::OUTPUT_LIMIT_BYTES);
        buf
    });

    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            let out_bytes = tokio::time::timeout(Duration::from_secs(2), out_task)
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or_default();
            let err_bytes = tokio::time::timeout(Duration::from_secs(2), err_task)
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or_default();
            Ok(AgyCommandOutput {
                exit_code: status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&out_bytes).into_owned(),
                stderr: String::from_utf8_lossy(&err_bytes).into_owned(),
            })
        }
        Ok(Err(e)) => Err(AgyCliQuotaError::Io(e)),
        Err(_) => {
            let _ = child.kill().await;
            out_task.abort();
            err_task.abort();
            Ok(AgyCommandOutput {
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("Command timed out after {}s", timeout.as_secs()),
            })
        }
    }
}

fn parse_agy_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let mut s = raw.trim();
    if s.to_ascii_lowercase().starts_with("agy ") {
        s = s[4..].trim();
    }
    if let Some(rest) = s.strip_prefix('v').or_else(|| s.strip_prefix('V')) {
        s = rest;
    }
    if let Some(idx) = s.find(['-', '+', ' ', '\n']) {
        s = &s[..idx];
    }
    let parts: Vec<u32> = s.split('.').filter_map(|p| p.parse().ok()).collect();
    if parts.len() < 2 {
        return None;
    }
    Some((parts[0], parts[1], *parts.get(2).unwrap_or(&0)))
}

fn create_dir_0700(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir)?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::domain::{NormalizedTier, TierClass};

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn types_are_send_sync() {
        assert_send_sync::<AgyCliQuotaFetcher>();
        assert_send_sync::<AgyCliQuotaResult>();
        assert_send_sync::<AgyCliQuotaError>();
        assert_send_sync::<MergedSubscriptionMetadata>();
        assert_send_sync::<SharedCredentialPayload>();
    }

    /// Port of Swift `testQuotaParsingAndRedaction`.
    #[test]
    fn test_quota_parsing_and_redaction() {
        let usage_json = r#"{"status":"SUCCESS","command":{"name":"/usage","data":{"groups":[{"name":"Gemini","description":"Models within this group: gemini-3.1-pro-high, gemini-3.8-flash","buckets":[{"id":"gemini-5h","name":"Gemini 5h","window":"5h","remaining_fraction":0.72,"reset_time":"2026-12-20T00:00:00Z","disabled":false},{"id":"gemini-argon-wtu-weekly","name":"Argon","window":"weekly","remaining_fraction":0.5,"reset_time":"2026-12-25T00:00:00Z","disabled":false}]}]}},"error":null}"#;
        let (groups, _models) =
            AgyCliQuotaFetcher::parse_usage_command_json(usage_json).expect("usage parsed");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].windows.len(), 1); // retired argon filtered out
        assert_eq!(groups[0].windows[0].id, "gemini:5h");
        assert_eq!(groups[0].windows[0].percentage, 72);
        assert_eq!(
            groups[0].models,
            vec!["gemini-3.1-pro-high", "gemini-3.8-flash"]
        );

        let credits_json = r#"{"status":"SUCCESS","command":{"name":"credits","data":{"remaining_credits":250}},"error":null}"#;
        assert_eq!(
            AgyCliQuotaFetcher::parse_credits_command_json(credits_json),
            Some(250)
        );

        let mut acc = Account::new("a@b.com");
        acc.token.access_token = "ya29.secret_tok".to_string();
        acc.token.refresh_token = "1//super_secret".to_string();
        let mut proxy_env = HashMap::new();
        proxy_env.insert("HTTP_PROXY".to_string(), "http://u:p@1.2.3.4:8080".to_string());
        let redacted = AgyCliQuotaFetcher::redact_sensitive(
            "err ya29.secret_tok and 1//super_secret via http://u:p@1.2.3.4:8080 jwt eyJabc.def.ghi",
            &acc,
            &proxy_env,
        );
        assert!(!redacted.contains("ya29.secret_tok"));
        assert!(!redacted.contains("1//super_secret"));
        assert!(!redacted.contains("u:p@1.2.3.4"));
        assert!(!redacted.contains("eyJabc.def.ghi"));
        assert!(redacted.contains("[REDACTED_PROXY]"));

        // 1200-char cap
        let long_input = "x".repeat(1500);
        let capped = AgyCliQuotaFetcher::redact_sensitive(&long_input, &acc, &HashMap::new());
        assert_eq!(capped.chars().count(), 1203);
        assert!(capped.ends_with("..."));

        let enriched = CloudCodeHttpClient::format_google_validation_url(
            "https://accounts.google.com/verify?authuser=0",
            Some("user@gmail.com"),
        );
        assert!(enriched.contains("authuser=user@gmail.com"));
        assert!(enriched.contains("login_hint=user@gmail.com"));
        assert!(enriched.contains("Email=user@gmail.com"));
    }

    /// Port of Swift `testSubscriptionTierRefreshUpdates`.
    #[test]
    fn test_subscription_tier_refresh_updates() {
        // 1. Upgraded from FREE -> PRO via paidTier
        let pro_json = br#"{
          "cloudaicompanionProject": "proj-pro-123",
          "paidTier": {
            "id": "g1-pro-tier",
            "name": "Google AI Pro",
            "availableCredits": [{"creditType": "AI_CREDITS", "creditAmount": "120"}]
          },
          "currentTier": {
            "id": "free-tier",
            "name": "Free",
            "usesGcpTos": false
          }
        }"#;
        let pro_assist =
            CloudCodeHttpClient::parse_load_code_assist_response(pro_json, None, false);
        assert_eq!(pro_assist.subscription_tier.as_deref(), Some("g1-pro-tier"));
        assert_eq!(pro_assist.tier_id.as_deref(), Some("g1-pro-tier"));
        assert_eq!(pro_assist.project_id.as_deref(), Some("proj-pro-123"));
        assert_eq!(
            pro_assist
                .credits
                .first()
                .and_then(|c| c.credit_amount.as_deref()),
            Some("120")
        );

        let existing_free_quota = QuotaData {
            credits: vec![CreditInfo {
                credit_type: "AI_CREDITS".to_string(),
                credit_amount: Some("10".to_string()),
                minimum_credit_amount_for_usage: None,
            }],
            subscription_tier: Some("free-tier".to_string()),
            tier_id: Some("free-tier".to_string()),
            ..Default::default()
        };
        let mut token = TokenData::default();
        token.access_token = "ya29.test".to_string();
        token.refresh_token = "1//rt".to_string();

        let upgraded = AgyCliQuotaFetcher::merge_subscription_metadata(
            Some(&existing_free_quota),
            &token,
            None,
            Some(&pro_assist),
        );
        assert_eq!(upgraded.subscription_tier.as_deref(), Some("g1-pro-tier"));
        assert_eq!(
            TierNormalizer::normalize(upgraded.subscription_tier.as_deref()).tier_class,
            TierClass::Pro
        );
        assert_eq!(upgraded.tier_id.as_deref(), Some("g1-pro-tier"));
        assert_eq!(upgraded.updated_project_id.as_deref(), Some("proj-pro-123"));
        assert_eq!(
            upgraded
                .credits
                .first()
                .and_then(|c| c.credit_amount.as_deref()),
            Some("120")
        );

        // 2. Upgraded from PRO -> ULTRA when id is opaque but name carries known Ultra tier
        let ultra_json = br#"{
          "cloudaicompanionProject": {"id": "proj-ultra-456"},
          "paidTier": {
            "id": "opaque-internal-sku-99",
            "name": "Google AI Ultra 20x"
          },
          "currentTier": {
            "id": "standard-tier",
            "usesGcpTos": true
          }
        }"#;
        let ultra_assist =
            CloudCodeHttpClient::parse_load_code_assist_response(ultra_json, None, false);
        assert_eq!(
            ultra_assist.subscription_tier.as_deref(),
            Some("Google AI Ultra 20x")
        );
        assert_eq!(
            TierNormalizer::normalize(ultra_assist.subscription_tier.as_deref()),
            NormalizedTier::new(TierClass::Ultra, "ULTRA 20X")
        );
        assert!(ultra_assist.is_gcp_tos);

        let existing_pro_quota = QuotaData {
            subscription_tier: Some("g1-pro-tier".to_string()),
            tier_id: Some("g1-pro-tier".to_string()),
            ..Default::default()
        };
        let cli_credits = vec![CreditInfo {
            credit_type: "AI_CREDITS".to_string(),
            credit_amount: Some("500".to_string()),
            minimum_credit_amount_for_usage: None,
        }];
        let to_ultra = AgyCliQuotaFetcher::merge_subscription_metadata(
            Some(&existing_pro_quota),
            &token,
            Some(&cli_credits),
            Some(&ultra_assist),
        );
        assert_eq!(
            to_ultra.subscription_tier.as_deref(),
            Some("Google AI Ultra 20x")
        );
        assert_eq!(
            TierNormalizer::normalize(to_ultra.subscription_tier.as_deref()).tier_class,
            TierClass::Ultra
        );
        assert_eq!(
            to_ultra
                .credits
                .first()
                .and_then(|c| c.credit_amount.as_deref()),
            Some("500")
        );
        assert_eq!(to_ultra.updated_is_gcp_tos, Some(true));

        // 3. Downgraded from PRO -> FREE when paidTier is absent
        let free_json = br#"{
          "currentTier": {
            "id": "free-tier",
            "name": "Free"
          }
        }"#;
        let free_assist =
            CloudCodeHttpClient::parse_load_code_assist_response(free_json, None, false);
        let downgraded = AgyCliQuotaFetcher::merge_subscription_metadata(
            Some(&existing_pro_quota),
            &token,
            None,
            Some(&free_assist),
        );
        assert_eq!(downgraded.subscription_tier.as_deref(), Some("free-tier"));
        assert_eq!(
            TierNormalizer::normalize(downgraded.subscription_tier.as_deref()).tier_class,
            TierClass::Free
        );
        assert_eq!(downgraded.tier_id.as_deref(), Some("free-tier"));

        // 4. Preserves existing valid tier when loadCodeAssist fails or returns unknown
        let preserved_on_nil = AgyCliQuotaFetcher::merge_subscription_metadata(
            Some(&existing_pro_quota),
            &token,
            None,
            None,
        );
        assert_eq!(
            preserved_on_nil.subscription_tier.as_deref(),
            Some("g1-pro-tier")
        );
        assert_eq!(preserved_on_nil.tier_id.as_deref(), Some("g1-pro-tier"));

        let unknown_assist = LoadCodeAssistResult {
            subscription_tier: Some("unknown".to_string()),
            ..Default::default()
        };
        let preserved_on_unknown = AgyCliQuotaFetcher::merge_subscription_metadata(
            Some(&existing_pro_quota),
            &token,
            None,
            Some(&unknown_assist),
        );
        assert_eq!(
            preserved_on_unknown.subscription_tier.as_deref(),
            Some("g1-pro-tier")
        );
        assert_eq!(preserved_on_unknown.tier_id.as_deref(), Some("g1-pro-tier"));
    }

    #[test]
    fn cli_log_identity_verification_and_error_classification() {
        let dir = std::env::temp_dir().join(format!("agv-clilog-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let good_log = "\
2026-12-16T01:00:00Z INFO composite_token_storage.go:42 Using file-based token storage\n\
2026-12-16T01:00:01Z INFO server_oauth.go:118 applyAuthResult: email=Alice@Example.com, ok=true\n";
        fs::write(dir.join("cli.log"), good_log).unwrap();
        assert!(AgyCliQuotaFetcher::verify_cli_log_identity(&dir, "alice@example.com").is_ok());
        assert!(matches!(
            AgyCliQuotaFetcher::verify_cli_log_identity(&dir, "bob@example.com"),
            Err(AgyCliQuotaError::IdentityMismatch { .. })
        ));

        // Missing file storage marker must fail
        let no_file_storage =
            "2026-12-16T01:00:01Z INFO server_oauth.go:118 applyAuthResult: email=alice@example.com\n";
        fs::write(dir.join("cli.log"), no_file_storage).unwrap();
        assert!(AgyCliQuotaFetcher::verify_cli_log_identity(&dir, "alice@example.com").is_err());

        assert_eq!(
            AgyCliQuotaFetcher::classify_cli_error("OAuth error: invalid_grant"),
            "invalid_grant"
        );
        assert_eq!(
            AgyCliQuotaFetcher::classify_cli_error("Please verify your account"),
            "verification_required"
        );
        assert_eq!(
            AgyCliQuotaFetcher::classify_cli_error("Your current account is not eligible for Antigravity"),
            "region_ineligible"
        );
        assert_eq!(
            AgyCliQuotaFetcher::classify_cli_error(
                "Get https://www.googleapis.com/oauth2/v2/userinfo: EOF"
            ),
            "userinfo_connection_closed"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
