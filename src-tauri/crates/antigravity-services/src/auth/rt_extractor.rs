//! Refresh Token extractor, masker, optional 4-level local fallback recovery (including
//! opt-in macOS Keychain lookup), JWT `id_token` email decoder, and export formatter.
//!
//! Matches `Sources/AntigravityServices/Auth/RefreshTokenExtractor.swift`.

use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

use antigravity_core::crypto::to_pretty_sorted_json;
use antigravity_core::domain::{NormalizedTier, QuotaProjection, TierNormalizer};
use antigravity_core::models::Account;
use antigravity_core::protobuf::state_vscdb::{extract_oauth_token_info, OAUTH_TOKEN_KEY};
use antigravity_core::storage::{SqliteDatabase, SqliteOpenOptions};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefreshTokenSource {
    AccountStore,
    LocalStandaloneFallback,
    LocalCliFallback,
    LocalIdeStateDb,
    LocalKeychain,
    Missing,
}

impl RefreshTokenSource {
    pub fn raw_value(&self) -> &'static str {
        match self {
            Self::AccountStore => "account_store",
            Self::LocalStandaloneFallback => "local_standalone_fallback",
            Self::LocalCliFallback => "local_cli_fallback",
            Self::LocalIdeStateDb => "local_ide_state_db",
            Self::LocalKeychain => "local_keychain",
            Self::Missing => "missing",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::AccountStore => "账号库",
            Self::LocalStandaloneFallback => "本机回退文件",
            Self::LocalCliFallback => "agy CLI 凭据",
            Self::LocalIdeStateDb => "IDE state.vscdb",
            Self::LocalKeychain => "macOS Keychain",
            Self::Missing => "未获取",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefreshTokenExportFormat {
    EmailAndToken,
    TokenOnly,
    Json,
}

impl RefreshTokenExportFormat {
    pub const ALL: &'static [Self] = &[Self::EmailAndToken, Self::TokenOnly, Self::Json];

    pub fn raw_value(&self) -> &'static str {
        match self {
            Self::EmailAndToken => "email_and_token",
            Self::TokenOnly => "token_only",
            Self::Json => "json",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::EmailAndToken => "邮箱----RT",
            Self::TokenOnly => "仅 RT（每行一条）",
            Self::Json => "JSON",
        }
    }

    pub fn file_extension(&self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::EmailAndToken | Self::TokenOnly => "txt",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedRefreshToken {
    pub account_id: String,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub tier: NormalizedTier,
    pub is_current: bool,
    pub is_disabled: bool,
    pub pending_oauth: bool,
    pub refresh_token: String,
    pub source: RefreshTokenSource,
    pub tags: Vec<String>,
}

impl ExtractedRefreshToken {
    pub fn has_token(&self) -> bool {
        !self.refresh_token.is_empty()
    }

    pub fn masked_token(&self) -> String {
        RefreshTokenExtractor::mask(&self.refresh_token)
    }

    pub fn is_recovered_from_local_fallback(&self) -> bool {
        self.has_token() && self.source != RefreshTokenSource::AccountStore
    }
}

#[derive(Debug, Clone)]
struct LocalCandidate {
    refresh_token: String,
    email: Option<String>,
    source: RefreshTokenSource,
}

#[derive(Debug, Serialize)]
struct ExportJsonRow<'a> {
    email: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    tier: &'a str,
    refresh_token: &'a str,
    source: &'a str,
}

/// Extracts, masks, optionally recovers (from local client files / Keychain),
/// and formats Refresh Tokens (RT) for managed accounts.
pub struct RefreshTokenExtractor;

impl RefreshTokenExtractor {
    pub const KEYCHAIN_SERVICE: &'static str = "gemini";
    pub const KEYCHAIN_ACCOUNT: &'static str = "antigravity";
    pub const GO_KEYRING_PREFIX: &'static str = "go-keyring-base64:";

    pub fn default_standalone_fallback_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".gemini/jetski-standalone-oauth-token")
    }

    pub fn default_cli_token_file_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".gemini/antigravity-cli/antigravity-oauth-token")
    }

    pub fn default_ide_state_db_path() -> PathBuf {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        #[cfg(target_os = "macos")]
        {
            home.join("Library/Application Support/Antigravity IDE/User/globalStorage/state.vscdb")
        }
        #[cfg(target_os = "windows")]
        {
            dirs::config_dir()
                .unwrap_or_else(|| home.join("AppData/Roaming"))
                .join("Antigravity IDE/User/globalStorage/state.vscdb")
        }
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            dirs::config_dir()
                .unwrap_or_else(|| home.join(".config"))
                .join("Antigravity IDE/User/globalStorage/state.vscdb")
        }
    }

    /// Mask a refresh token for safe on-screen display while keeping recognizable prefix/suffix characters.
    pub fn mask(raw_token: &str) -> String {
        let token = raw_token.trim();
        if token.is_empty() {
            return String::new();
        }
        let chars: Vec<char> = token.chars().collect();
        let count = chars.len();
        if count <= 4 {
            return "••••".to_string();
        }
        if count <= 8 {
            let prefix: String = chars[..2].iter().collect();
            return format!("{prefix}••••");
        }
        if count <= 18 {
            let prefix: String = chars[..4].iter().collect();
            let suffix: String = chars[count - 4..].iter().collect();
            return format!("{prefix}••••{suffix}");
        }
        let prefix: String = chars[..10].iter().collect();
        let suffix: String = chars[count - 6..].iter().collect();
        format!("{prefix}••••••{suffix}")
    }

    /// Best-effort decode of the `email` claim from an OIDC JWT `id_token` without verifying signatures.
    pub fn extract_email_from_id_token(id_token: Option<&str>) -> Option<String> {
        let token = id_token?;
        let payload_b64 = token.split('.').nth(1)?;
        let mut standard = payload_b64.replace('-', "+").replace('_', "/");
        let rem = standard.len() % 4;
        if rem != 0 {
            standard.push_str(&"=".repeat(4 - rem));
        }
        let bytes = BASE64.decode(standard.as_bytes()).ok()?;
        let Value::Object(map) = serde_json::from_slice::<Value>(&bytes).ok()? else {
            return None;
        };
        normalized_email(map.get("email").and_then(Value::as_str))
    }

    /// Extract Refresh Tokens for every provided account using default local credential paths.
    pub fn extract_all(
        accounts: &[Account],
        current_account_id: Option<&str>,
        include_local_fallback: bool,
        include_keychain: bool,
    ) -> Vec<ExtractedRefreshToken> {
        Self::extract_all_with_paths(
            accounts,
            current_account_id,
            include_local_fallback,
            include_keychain,
            &Self::default_standalone_fallback_path(),
            &Self::default_cli_token_file_path(),
            &Self::default_ide_state_db_path(),
        )
    }

    /// Extract Refresh Tokens with explicit local fallback paths (for testing or custom dirs).
    ///
    /// Never touches macOS Keychain unless `include_local_fallback && include_keychain`.
    pub fn extract_all_with_paths(
        accounts: &[Account],
        current_account_id: Option<&str>,
        include_local_fallback: bool,
        include_keychain: bool,
        standalone_fallback_path: &Path,
        cli_token_file_path: &Path,
        ide_state_db_path: &Path,
    ) -> Vec<ExtractedRefreshToken> {
        let needs_local_fallback = include_local_fallback
            && accounts
                .iter()
                .any(|a| a.token.refresh_token.trim().is_empty());

        let candidates = if needs_local_fallback {
            load_local_candidates(
                include_keychain,
                standalone_fallback_path,
                cli_token_file_path,
                ide_state_db_path,
            )
        } else {
            Vec::new()
        };

        accounts
            .iter()
            .map(|acc| {
                let is_current = current_account_id == Some(acc.id.as_str());
                let effective_tier = acc
                    .quota
                    .as_ref()
                    .and_then(|q| {
                        QuotaProjection::effective_now(q)
                            .subscription_tier
                            .or_else(|| q.subscription_tier.clone())
                    });
                let tier = TierNormalizer::normalize(effective_tier.as_deref());

                let stored = acc.token.refresh_token.trim();
                if !stored.is_empty() {
                    return ExtractedRefreshToken {
                        account_id: acc.id.clone(),
                        email: acc.email.clone(),
                        name: acc.name.clone(),
                        tier,
                        is_current,
                        is_disabled: acc.disabled,
                        pending_oauth: acc.pending_oauth,
                        refresh_token: stored.to_string(),
                        source: RefreshTokenSource::AccountStore,
                        tags: acc.tags.clone(),
                    };
                }

                if let Some(matched) = match_local_candidate(acc, is_current, &candidates) {
                    return ExtractedRefreshToken {
                        account_id: acc.id.clone(),
                        email: acc.email.clone(),
                        name: acc.name.clone(),
                        tier,
                        is_current,
                        is_disabled: acc.disabled,
                        pending_oauth: acc.pending_oauth,
                        refresh_token: matched.refresh_token.clone(),
                        source: matched.source,
                        tags: acc.tags.clone(),
                    };
                }

                ExtractedRefreshToken {
                    account_id: acc.id.clone(),
                    email: acc.email.clone(),
                    name: acc.name.clone(),
                    tier,
                    is_current,
                    is_disabled: acc.disabled,
                    pending_oauth: acc.pending_oauth,
                    refresh_token: String::new(),
                    source: RefreshTokenSource::Missing,
                    tags: acc.tags.clone(),
                }
            })
            .collect()
    }

    /// Format extracted Refresh Tokens for clipboard copy or file export
    /// (only includes items with a non-empty refresh token).
    pub fn format_export(
        items: &[ExtractedRefreshToken],
        format: RefreshTokenExportFormat,
    ) -> String {
        let valid: Vec<&ExtractedRefreshToken> = items.iter().filter(|i| i.has_token()).collect();
        match format {
            RefreshTokenExportFormat::EmailAndToken => valid
                .iter()
                .map(|i| format!("{}----{}", i.email, i.refresh_token))
                .collect::<Vec<_>>()
                .join("\n"),
            RefreshTokenExportFormat::TokenOnly => valid
                .iter()
                .map(|i| i.refresh_token.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            RefreshTokenExportFormat::Json => {
                let rows: Vec<ExportJsonRow<'_>> = valid
                    .iter()
                    .map(|i| ExportJsonRow {
                        email: &i.email,
                        name: i.name.as_deref(),
                        tier: &i.tier.label,
                        refresh_token: &i.refresh_token,
                        source: i.source.raw_value(),
                    })
                    .collect();
                to_pretty_sorted_json(&rows)
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .unwrap_or_else(|| "[]".to_string())
            }
        }
    }
}

fn load_local_candidates(
    include_keychain: bool,
    standalone_fallback_path: &Path,
    cli_token_file_path: &Path,
    ide_state_db_path: &Path,
) -> Vec<LocalCandidate> {
    let mut result = Vec::new();

    if include_keychain {
        if let Some(candidate) = read_keychain_candidate() {
            result.push(candidate);
        }
    }

    if let Some(candidate) = read_fallback_file_candidate(
        standalone_fallback_path,
        RefreshTokenSource::LocalStandaloneFallback,
    ) {
        result.push(candidate);
    }

    if let Some(candidate) =
        read_fallback_file_candidate(cli_token_file_path, RefreshTokenSource::LocalCliFallback)
    {
        result.push(candidate);
    }

    if let Some(candidate) = read_state_vscdb_candidate(ide_state_db_path) {
        result.push(candidate);
    }

    result
}

fn match_local_candidate<'a>(
    account: &Account,
    is_current: bool,
    candidates: &'a [LocalCandidate],
) -> Option<&'a LocalCandidate> {
    let target_email = account.email.trim().to_lowercase();
    // 1. Prefer strict email match so we never associate another account's RT.
    if !target_email.is_empty() {
        if let Some(exact) = candidates
            .iter()
            .find(|c| c.email.as_deref() == Some(target_email.as_str()))
        {
            return Some(exact);
        }
    }
    // 2. If a local credential carries no email metadata, only associate it with the active current account.
    if is_current {
        if let Some(current_fallback) = candidates.iter().find(|c| c.email.is_none()) {
            return Some(current_fallback);
        }
    }
    None
}

fn parse_shared_payload_bytes(bytes: &[u8], source: RefreshTokenSource) -> Option<LocalCandidate> {
    let Value::Object(dict) = serde_json::from_slice::<Value>(bytes).ok()? else {
        return None;
    };
    let rt = dict
        .get("token")
        .and_then(Value::as_object)
        .and_then(|t| t.get("refresh_token"))
        .and_then(Value::as_str)
        .map(str::trim)?;
    if rt.is_empty() {
        return None;
    }
    let email = normalized_email(dict.get("id_token_email").and_then(Value::as_str)).or_else(
        || RefreshTokenExtractor::extract_email_from_id_token(dict.get("id_token").and_then(Value::as_str)),
    );
    Some(LocalCandidate {
        refresh_token: rt.to_string(),
        email,
        source,
    })
}

fn read_fallback_file_candidate(path: &Path, source: RefreshTokenSource) -> Option<LocalCandidate> {
    let bytes = fs::read(path).ok()?;
    parse_shared_payload_bytes(&bytes, source)
}

fn read_state_vscdb_candidate(db_path: &Path) -> Option<LocalCandidate> {
    if !db_path.exists() {
        return None;
    }
    let ro_db = SqliteDatabase::open(
        db_path,
        SqliteOpenOptions {
            read_only: true,
            busy_timeout_ms: 200,
            enable_wal: false,
            foreign_keys: false,
            permissions: None,
        },
    )
    .ok()?;

    let base64_opt: Option<String> = ro_db
        .with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT value FROM ItemTable WHERE key = ?1")?;
            let mut rows = stmt.query_map(params![OAUTH_TOKEN_KEY], |row| {
                row.get::<_, Option<String>>(0)
            })?;
            match rows.next() {
                Some(Ok(val)) => Ok(val),
                _ => Ok(None),
            }
        })
        .ok()
        .flatten();

    let base64_str = base64_opt?;
    let info = extract_oauth_token_info(&base64_str)?;
    let rt = info.refresh_token.trim().to_string();
    if rt.is_empty() {
        return None;
    }
    let email = RefreshTokenExtractor::extract_email_from_id_token(info.id_token.as_deref());
    Some(LocalCandidate {
        refresh_token: rt,
        email,
        source: RefreshTokenSource::LocalIdeStateDb,
    })
}

#[cfg(target_os = "macos")]
fn read_keychain_candidate() -> Option<LocalCandidate> {
    let mut child = Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            RefreshTokenExtractor::KEYCHAIN_SERVICE,
            "-a",
            RefreshTokenExtractor::KEYCHAIN_ACCOUNT,
            "-w",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }

    let output = child.wait_with_output().ok()?;
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    let json_bytes = if let Some(b64) = raw.strip_prefix(RefreshTokenExtractor::GO_KEYRING_PREFIX) {
        BASE64.decode(b64.trim()).ok()?
    } else {
        raw.into_bytes()
    };
    parse_shared_payload_bytes(&json_bytes, RefreshTokenSource::LocalKeychain)
}

#[cfg(not(target_os = "macos"))]
fn read_keychain_candidate() -> Option<LocalCandidate> {
    None
}

fn normalized_email(raw: Option<&str>) -> Option<String> {
    let clean = raw?.trim().to_lowercase();
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::TokenData;
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn test_refresh_token_extractor() {
        assert_send_sync::<ExtractedRefreshToken>();
        assert_send_sync::<RefreshTokenSource>();
        assert_send_sync::<RefreshTokenExportFormat>();

        // 1. Masking edge cases (1:1 with Swift testRefreshTokenExtractor)
        assert_eq!(RefreshTokenExtractor::mask(""), "");
        assert_eq!(RefreshTokenExtractor::mask("abc"), "••••");
        assert_eq!(RefreshTokenExtractor::mask("12345678"), "12••••");
        assert_eq!(RefreshTokenExtractor::mask("1//0g1234567890"), "1//0••••7890");
        assert_eq!(
            RefreshTokenExtractor::mask("1//0gABCDEFGHIJKLMNOPQRSTUV"),
            "1//0gABCDE••••••QRSTUV"
        );

        // 2. JWT id_token email decoding
        let jwt_payload = BASE64
            .encode(br#"{"sub":"123","email":"Recover@Example.com"}"#)
            .replace('+', "-")
            .replace('/', "_")
            .replace('=', "");
        let fake_jwt = format!("eyJhbGciOiJub25lIn0.{jwt_payload}.sig");
        assert_eq!(
            RefreshTokenExtractor::extract_email_from_id_token(Some(&fake_jwt)).as_deref(),
            Some("recover@example.com")
        );

        // 3. Extract from account store + local fallback file with strict email match
        let tmp_dir = std::env::temp_dir().join(format!("agv-rt-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp_dir).unwrap();

        let fallback_path = tmp_dir.join("jetski-standalone-oauth-token");
        let fallback_json = format!(
            r#"{{
              "token": {{
                "access_token": "ya29.test",
                "token_type": "Bearer",
                "refresh_token": "1//0gRECOVERED_TOKEN_XYZ999",
                "expiry": "2030-01-01T00:00:00.000000Z"
              }},
              "auth_method": "consumer",
              "id_token": "{fake_jwt}"
            }}"#
        );
        fs::write(&fallback_path, fallback_json).unwrap();

        let mut acc_with_rt = Account::new("alice@example.com");
        acc_with_rt.id = "acc-1".to_string();
        acc_with_rt.name = Some("Alice".to_string());
        acc_with_rt.token = TokenData {
            refresh_token: "1//0gALICE_STORED_TOKEN_111111".to_string(),
            ..TokenData::default()
        };

        let mut acc_recoverable = Account::new("recover@example.com");
        acc_recoverable.id = "acc-2".to_string();
        acc_recoverable.token = TokenData::default();

        let mut acc_unmatched_missing = Account::new("other@example.com");
        acc_unmatched_missing.id = "acc-3".to_string();
        acc_unmatched_missing.token = TokenData::default();

        let extracted = RefreshTokenExtractor::extract_all_with_paths(
            &[acc_with_rt, acc_recoverable, acc_unmatched_missing],
            Some("acc-3"),
            true,
            false,
            &fallback_path,
            &tmp_dir.join("missing-cli-token"),
            &tmp_dir.join("missing-state.vscdb"),
        );

        assert_eq!(extracted.len(), 3);
        assert_eq!(extracted[0].source, RefreshTokenSource::AccountStore);
        assert_eq!(extracted[0].refresh_token, "1//0gALICE_STORED_TOKEN_111111");
        assert_eq!(
            extracted[1].source,
            RefreshTokenSource::LocalStandaloneFallback
        );
        assert_eq!(extracted[1].refresh_token, "1//0gRECOVERED_TOKEN_XYZ999");
        assert!(extracted[1].is_recovered_from_local_fallback());
        // acc-3 is currentAccount, but fallback has email recover@example.com, so it MUST NOT bleed into acc-3!
        assert_eq!(extracted[2].source, RefreshTokenSource::Missing);
        assert!(!extracted[2].has_token());

        // 4. Export formats
        let email_and_token = RefreshTokenExtractor::format_export(
            &extracted,
            RefreshTokenExportFormat::EmailAndToken,
        );
        assert_eq!(
            email_and_token,
            "alice@example.com----1//0gALICE_STORED_TOKEN_111111\nrecover@example.com----1//0gRECOVERED_TOKEN_XYZ999"
        );

        let token_only =
            RefreshTokenExtractor::format_export(&extracted, RefreshTokenExportFormat::TokenOnly);
        assert_eq!(
            token_only,
            "1//0gALICE_STORED_TOKEN_111111\n1//0gRECOVERED_TOKEN_XYZ999"
        );

        let json_text =
            RefreshTokenExtractor::format_export(&extracted, RefreshTokenExportFormat::Json);
        let parsed: Vec<Value> = serde_json::from_str(&json_text).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed[0].get("email").and_then(Value::as_str),
            Some("alice@example.com")
        );
        assert_eq!(
            parsed[0].get("refresh_token").and_then(Value::as_str),
            Some("1//0gALICE_STORED_TOKEN_111111")
        );

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
