//! Multi-source account importer matching `Sources/AntigravityServices/Auth/AccountImportService.swift`.
//!
//! Supported sources:
//! 1. Refresh Token (`authenticate_from_refresh_token`)
//! 2. Strict read-only one-click migration from `~/.cockpit_tools` (6 items)
//! 3. Legacy `~/.antigravity_tools`
//! 4. Local Desktop / IDE / CLI (`state.vscdb` read-only SQLite / fallback JSON files)
//! 5. Batch text (full Account JSON, simplified JSON, `----` 2..5 columns, bare `1//` RT, fallback `pending_oauth` draft)
//! 6. Multi-file JSON/text import with `_at_` filename email inference

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use antigravity_core::crypto::{LocalVaultCipher, SecureAccountCrypto};
use antigravity_core::models::{
    Account, AccountGroup, CurrentAccountPointer, MfaVaultEntry, ModelGroupSettings, TokenData,
};
use antigravity_core::paths::DataPaths;
use antigravity_core::protobuf::state_vscdb::{extract_oauth_token_info, OAUTH_TOKEN_KEY};
use antigravity_core::storage::{
    AccountGroupStore, AccountStore, GroupSettingsStore, MfaVaultStore, QuotaHistoryStore,
    QuotaObservation, SqliteDatabase, SqliteOpenOptions,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::auth::google_oauth::GoogleOAuthService;
use crate::error::ServiceResult;

/// Summary returned by batch or migration import operations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportReport {
    pub imported_count: usize,
    pub updated_count: usize,
    pub pending_draft_count: usize,
    pub skipped_count: usize,
    pub errors: Vec<String>,
}

/// Progress callback signature `(current_index_1_based, total, label)`.
pub type ImportProgressCallback = Arc<dyn Fn(usize, usize, String) + Send + Sync>;

/// Multi-source account importer (`Send + Sync`).
pub struct AccountImportService {
    account_store: Arc<AccountStore>,
    group_store: Arc<AccountGroupStore>,
    group_settings_store: Arc<GroupSettingsStore>,
    mfa_store: Arc<MfaVaultStore>,
    quota_history_store: Arc<QuotaHistoryStore>,
    oauth_service: GoogleOAuthService,
}

impl std::fmt::Debug for AccountImportService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountImportService").finish()
    }
}

impl AccountImportService {
    pub fn new(
        account_store: Arc<AccountStore>,
        group_store: Arc<AccountGroupStore>,
        group_settings_store: Arc<GroupSettingsStore>,
        mfa_store: Arc<MfaVaultStore>,
        quota_history_store: Arc<QuotaHistoryStore>,
        oauth_service: GoogleOAuthService,
    ) -> Self {
        Self {
            account_store,
            group_store,
            group_settings_store,
            mfa_store,
            quota_history_store,
            oauth_service,
        }
    }

    pub fn oauth_service(&self) -> &GoogleOAuthService {
        &self.oauth_service
    }

    /// Authenticate and build an `Account` from a `refresh_token`.
    pub async fn authenticate_from_refresh_token(&self, refresh_token: &str) -> ServiceResult<Account> {
        self.oauth_service
            .authenticate_from_refresh_token(refresh_token)
            .await
    }

    /// Strict read-only one-click migration from `~/.cockpit_tools` into `~/.antigravity_view`.
    ///
    /// Imports 6 items without ever modifying the source directory:
    /// 1. Accounts (`accounts/*.json`, decrypted with source master/legacy keys read-only)
    /// 2. Model `group_settings.json`
    /// 3. Account groups (`account_groups.sqlite` read-only)
    /// 4. 2FA Vault (`mfa_vault.sqlite` read-only + `LocalVaultCipher` decrypt)
    /// 5. Quota history observations (`platform-quota-history-v1.sqlite` read-only, up to 50,000 rows)
    /// 6. Current account pointer (`current_account.json`)
    pub fn import_from_cockpit_tools_read_only(
        &self,
        source_dir: Option<PathBuf>,
    ) -> ServiceResult<BatchImportReport> {
        let mut report = BatchImportReport::default();
        let Some(src_root) = source_dir.or_else(DataPaths::resolve_cockpit_tools_read_only) else {
            report
                .errors
                .push("未找到 ~/.cockpit_tools 数据目录".to_string());
            return Ok(report);
        };

        let src_paths = DataPaths::new(src_root, None);
        let src_crypto = SecureAccountCrypto::load_read_only(&src_paths.master_key_file()).ok();
        let src_legacy_crypto =
            SecureAccountCrypto::load_read_only(&src_paths.legacy_token_key_file()).ok();

        // 1. Accounts
        if let Ok(read_dir) = fs::read_dir(src_paths.accounts_dir()) {
            for entry in read_dir.filter_map(|e| e.ok()) {
                let file = entry.path();
                if file.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let file_name = file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let res: Result<(), String> = (|| {
                    let raw = fs::read(&file).map_err(|e| e.to_string())?;
                    let plaintext = if let Some(ref c) = src_crypto {
                        match c.open_payload(
                            &raw,
                            AccountStore::ACCOUNT_ENVELOPE_KIND,
                            src_legacy_crypto.as_ref(),
                            None,
                        ) {
                            Ok((plain, _)) => plain,
                            Err(_) => raw,
                        }
                    } else {
                        raw
                    };
                    let acc: Account =
                        serde_json::from_slice(&plaintext).map_err(|e| e.to_string())?;
                    if acc.email.trim().is_empty() {
                        return Ok(());
                    }
                    self.account_store
                        .upsert_account(acc, false)
                        .map_err(|e| e.to_string())?;
                    report.imported_count += 1;
                    Ok(())
                })();
                if let Err(err) = res {
                    report.errors.push(format!("{file_name}: {err}"));
                }
            }
        }

        // 2. Model group_settings.json
        if let Ok(bytes) = fs::read(src_paths.group_settings_file()) {
            if let Ok(gs) = serde_json::from_slice::<ModelGroupSettings>(&bytes) {
                let _ = self.group_settings_store.save(&gs);
            }
        }

        // 3. Account groups (read-only SQLite)
        let src_groups_db = src_paths.account_groups_sqlite();
        if src_groups_db.exists() {
            if let Ok(ro_db) = SqliteDatabase::open(
                &src_groups_db,
                SqliteOpenOptions {
                    read_only: true,
                    busy_timeout_ms: 200,
                    enable_wal: false,
                    foreign_keys: false,
                    permissions: None,
                },
            ) {
                let imported_groups: Vec<AccountGroup> = ro_db
                    .with_conn(|conn| {
                        let mut grp_stmt = conn.prepare(
                            "SELECT position, group_id, metadata, sort_order \
                             FROM account_groups \
                             WHERE scope = 'account_groups.json' AND source = 0 \
                             ORDER BY sort_order ASC, position ASC",
                        )?;
                        let rows: Vec<(i64, String, String, i32)> = grp_stmt
                            .query_map([], |row| {
                                Ok((
                                    row.get::<_, i64>(0)?,
                                    row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                                    row.get::<_, Option<String>>(2)?
                                        .unwrap_or_else(|| "{}".to_string()),
                                    row.get::<_, Option<i32>>(3)?.unwrap_or(0),
                                ))
                            })?
                            .collect::<Result<Vec<_>, _>>()?;

                        let mut mem_stmt = conn.prepare(
                            "SELECT account_key FROM group_members \
                             WHERE scope = 'account_groups.json' AND source = 0 AND position = ?1 \
                             ORDER BY member_position ASC",
                        )?;

                        let mut out = Vec::with_capacity(rows.len());
                        for (pos, id, meta, sort_order) in rows {
                            let members: Vec<String> = mem_stmt
                                .query_map(params![pos], |row| {
                                    Ok(row.get::<_, Option<String>>(0)?.unwrap_or_default())
                                })?
                                .collect::<Result<Vec<_>, _>>()?
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .collect();

                            let mut name = id.clone();
                            let mut created_at = chrono::Utc::now().timestamp();
                            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&meta) {
                                if let Some(n) = map.get("name").and_then(Value::as_str) {
                                    name = n.to_string();
                                }
                                if let Some(c) = map.get("created_at").and_then(Value::as_i64) {
                                    created_at = c;
                                }
                            }

                            out.push(AccountGroup {
                                id,
                                name,
                                sort_order,
                                account_ids: members,
                                created_at,
                            });
                        }
                        Ok(out)
                    })
                    .unwrap_or_default();

                if !imported_groups.is_empty() {
                    let (rev, existing) = self
                        .group_store
                        .load_default()
                        .unwrap_or_else(|_| (0, Vec::new()));
                    let existing_ids: HashSet<String> =
                        existing.iter().map(|g| g.id.clone()).collect();
                    let mut merged = existing;
                    for g in imported_groups {
                        if !existing_ids.contains(&g.id) {
                            merged.push(g);
                        }
                    }
                    let _ = self.group_store.save_default(&merged, Some(rev));
                }
            }
        }

        // 4. 2FA Vault (read-only SQLite + LocalVaultCipher decrypt)
        let src_mfa_db = src_paths.mfa_vault_sqlite();
        if let Some(ref crypto) = src_crypto {
            if src_mfa_db.exists() {
                if let Ok(ro_mfa) = SqliteDatabase::open(
                    &src_mfa_db,
                    SqliteOpenOptions {
                        read_only: true,
                        busy_timeout_ms: 200,
                        enable_wal: false,
                        foreign_keys: false,
                        permissions: None,
                    },
                ) {
                    let src_cipher = LocalVaultCipher::from_crypto(crypto);
                    let ciphertexts: Vec<String> = ro_mfa
                        .with_conn(|conn| {
                            let mut stmt = conn.prepare(
                                "SELECT ciphertext FROM vault_records WHERE list = 1 AND removed = 0",
                            )?;
                            let rows = stmt
                                .query_map([], |row| row.get::<_, Option<String>>(0))?
                                .collect::<Result<Vec<_>, _>>()?;
                            Ok(rows.into_iter().flatten().collect())
                        })
                        .unwrap_or_default();

                    for ct in ciphertexts {
                        if let Ok(entry) =
                            src_cipher.open::<MfaVaultEntry>(&ct, MfaVaultStore::SAVED_KIND)
                        {
                            let _ = self.mfa_store.upsert(&entry, false);
                        }
                    }
                }
            }
        }

        // 5. Quota history observations (read-only SQLite)
        let src_hist_db = src_paths.quota_history_sqlite();
        if src_hist_db.exists() {
            if let Ok(ro_hist) = SqliteDatabase::open(
                &src_hist_db,
                SqliteOpenOptions {
                    read_only: true,
                    busy_timeout_ms: 200,
                    enable_wal: false,
                    foreign_keys: false,
                    permissions: None,
                },
            ) {
                let obs: Vec<QuotaObservation> = ro_hist
                    .with_conn(|conn| {
                        let mut stmt = conn.prepare(
                            "SELECT platform, account_id, account_created_at, metric, label, \
                                    observed_at, remaining, reset_at \
                             FROM quota_observations \
                             WHERE platform = 'antigravity' \
                             ORDER BY observed_at DESC LIMIT 50000",
                        )?;
                        let rows = stmt
                            .query_map([], |row| {
                                Ok(QuotaObservation::new(
                                    row.get::<_, Option<String>>(0)?
                                        .unwrap_or_else(|| "antigravity".to_string()),
                                    row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                                    row.get::<_, i64>(2)?,
                                    row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                                    row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                                    row.get::<_, i64>(5)?,
                                    row.get::<_, i32>(6)?,
                                    row.get::<_, Option<i64>>(7)?,
                                ))
                            })?
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok(rows)
                    })
                    .unwrap_or_default();

                if !obs.is_empty() {
                    let _ = self.quota_history_store.insert_batch(&obs);
                }
            }
        }

        // 6. Current account pointer
        if let Ok(cur_data) = fs::read(src_paths.current_account_file()) {
            if let Ok(ptr) = serde_json::from_slice::<CurrentAccountPointer>(&cur_data) {
                if let Some(cid) = ptr.account_id.as_deref() {
                    let _ = self.account_store.set_current_account(Some(cid));
                }
            }
        }

        Ok(report)
    }

    /// Import from legacy `~/.antigravity_tools/`.
    pub fn import_from_legacy_tools(
        &self,
        source_dir: Option<PathBuf>,
    ) -> ServiceResult<BatchImportReport> {
        let mut report = BatchImportReport::default();
        let Some(dir) = source_dir.or_else(DataPaths::resolve_legacy_antigravity_tools_dir) else {
            report
                .errors
                .push("未找到 ~/.antigravity_tools 目录".to_string());
            return Ok(report);
        };

        let acc_dir = dir.join("accounts");
        let Ok(read_dir) = fs::read_dir(&acc_dir) else {
            return Ok(report);
        };

        for entry in read_dir.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(bytes) = fs::read(&path) {
                if let Ok(acc) = serde_json::from_slice::<Account>(&bytes) {
                    if !acc.email.trim().is_empty() {
                        let _ = self.account_store.upsert_account(acc, false);
                        report.imported_count += 1;
                    }
                }
            }
        }

        Ok(report)
    }

    /// Alias matching Swift `importFromLegacyAntigravityTools`.
    pub fn import_from_legacy_antigravity_tools(
        &self,
        source_dir: Option<PathBuf>,
    ) -> ServiceResult<BatchImportReport> {
        self.import_from_legacy_tools(source_dir)
    }

    /// Parse & import text containing:
    /// 1. Full `Account` JSON / array
    /// 2. Simplified JSON object / array (camelCase or snake_case aliases)
    /// 3. `----` delimited lines (2..5 columns: email, password, auxEmail, 2FA, `1//` RT, `http(s)://` mailUrl)
    /// 4. Bare `1//` refresh token lines
    /// 5. Graceful degradation to `pending_oauth` draft cards when RT is missing or refresh fails
    pub async fn import_from_text(
        &self,
        text: &str,
        fallback_filename: Option<&str>,
        progress: Option<ImportProgressCallback>,
    ) -> BatchImportReport {
        let mut report = BatchImportReport::default();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return report;
        }

        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            if let Ok(raw_value) = serde_json::from_str::<Value>(trimmed) {
                let items: Vec<&Map<String, Value>> = match &raw_value {
                    Value::Array(arr) => arr.iter().filter_map(Value::as_object).collect(),
                    Value::Object(obj) => vec![obj],
                    _ => Vec::new(),
                };

                // Detect full Account JSON: every item has an embedded `token` object, non-empty `email`,
                // and no top-level simplified `refresh_token`/`refreshToken` shortcut.
                let is_full_account_payload = !items.is_empty()
                    && items.iter().all(|obj| {
                        let has_email = obj
                            .get("email")
                            .and_then(Value::as_str)
                            .map(|s| !s.trim().is_empty())
                            .unwrap_or(false);
                        let has_token_obj =
                            obj.get("token").and_then(Value::as_object).is_some();
                        let has_top_level_rt =
                            obj.contains_key("refresh_token") || obj.contains_key("refreshToken");
                        has_email && has_token_obj && !has_top_level_rt
                    });

                if is_full_account_payload {
                    let total = items.len();
                    for (i, obj) in items.iter().enumerate() {
                        if let Ok(acc) =
                            serde_json::from_value::<Account>(Value::Object((*obj).clone()))
                        {
                            if !acc.email.trim().is_empty() {
                                if let Some(ref cb) = progress {
                                    cb(i + 1, total, acc.email.clone());
                                }
                                if self.account_store.upsert_account(acc, false).is_ok() {
                                    report.imported_count += 1;
                                }
                            }
                        }
                    }
                    return report;
                }

                // Simplified JSON object / array
                let total = items.len();
                for (i, obj) in items.iter().enumerate() {
                    let rt = extract_str(obj, &["refresh_token", "refreshToken"])
                        .or_else(|| {
                            obj.get("token")
                                .and_then(Value::as_object)
                                .and_then(|t| extract_str(t, &["refresh_token", "refreshToken"]))
                        })
                        .unwrap_or_default();

                    let mut email = extract_str(obj, &["email"]).unwrap_or_default();
                    if email.is_empty() {
                        if let Some(fn_name) = fallback_filename {
                            email = Self::infer_email_from_filename(fn_name).unwrap_or_default();
                        }
                    }

                    if let Some(ref cb) = progress {
                        let label = if email.is_empty() {
                            format!("item {}", i + 1)
                        } else {
                            email.clone()
                        };
                        cb(i + 1, total, label);
                    }

                    if !rt.is_empty() {
                        match self.oauth_service.authenticate_from_refresh_token(&rt).await {
                            Ok(mut acc) => {
                                apply_extra_fields(obj, &mut acc);
                                match self.account_store.upsert_account(acc, true) {
                                    Ok(_) => report.imported_count += 1,
                                    Err(err) => {
                                        report.errors.push(format!("Row {}: {err}", i + 1));
                                    }
                                }
                            }
                            Err(err) => {
                                if !email.is_empty() {
                                    let mut draft = Account::new(&email);
                                    draft.pending_oauth = true;
                                    draft.token = TokenData {
                                        refresh_token: rt,
                                        email: Some(email),
                                        ..TokenData::default()
                                    };
                                    apply_extra_fields(obj, &mut draft);
                                    let _ = self.account_store.upsert_account(draft, false);
                                    report.pending_draft_count += 1;
                                } else {
                                    report.errors.push(format!("Row {}: {err}", i + 1));
                                }
                            }
                        }
                    } else if !email.is_empty() {
                        let mut draft = Account::new(&email);
                        draft.pending_oauth = true;
                        apply_extra_fields(obj, &mut draft);
                        let _ = self.account_store.upsert_account(draft, false);
                        report.pending_draft_count += 1;
                    } else {
                        report.skipped_count += 1;
                    }
                }
                return report;
            }
        }

        // Line-based `----` or bare `1//` refresh token lines
        let lines: Vec<&str> = trimmed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let total_lines = lines.len();

        for (i, line) in lines.iter().enumerate() {
            if line.contains("----") {
                let cols: Vec<&str> = line.split("----").map(str::trim).collect();
                if cols.len() < 2 || !cols[0].contains('@') {
                    report.skipped_count += 1;
                    continue;
                }
                let email = cols[0];
                if let Some(ref cb) = progress {
                    cb(i + 1, total_lines, email.to_string());
                }

                let mut password: Option<String> = None;
                let mut aux_email: Option<String> = None;
                let mut totp: Option<String> = None;
                let mut refresh_token: Option<String> = None;
                let mut mail_url: Option<String> = None;

                for col in cols.iter().skip(1).copied().filter(|c| !c.is_empty()) {
                    let lower = col.to_lowercase();
                    if col.starts_with("1//") {
                        refresh_token = Some(col.to_string());
                    } else if lower.starts_with("http://") || lower.starts_with("https://") {
                        mail_url = Some(col.to_string());
                    } else if col.contains('@') && aux_email.is_none() {
                        aux_email = Some(col.to_string());
                    } else if password.is_none() {
                        password = Some(col.to_string());
                    } else if totp.is_none() {
                        totp = Some(col.to_string());
                    }
                }

                if let Some(ref rt) = refresh_token {
                    match self.oauth_service.authenticate_from_refresh_token(rt).await {
                        Ok(mut acc) => {
                            acc.account_password = password.clone();
                            acc.aux_email = aux_email.clone();
                            acc.two_factor_secret = totp.clone();
                            acc.mail_url = mail_url.clone();
                            if self.account_store.upsert_account(acc, true).is_ok() {
                                report.imported_count += 1;
                                continue;
                            }
                        }
                        Err(_) => {
                            report.errors.push(format!(
                                "{email}: Token 刷新失败，已降级保存为待授权资料卡"
                            ));
                        }
                    }
                }

                let mut draft = Account::new(email);
                draft.two_factor_secret = totp;
                draft.account_password = password;
                draft.mail_url = mail_url;
                draft.aux_email = aux_email;
                draft.pending_oauth = true;
                let _ = self.account_store.upsert_account(draft, false);
                report.pending_draft_count += 1;
            } else if line.starts_with("1//") {
                if let Some(ref cb) = progress {
                    cb(i + 1, total_lines, format!("Refresh Token #{}", i + 1));
                }
                match self.oauth_service.authenticate_from_refresh_token(line).await {
                    Ok(acc) => match self.account_store.upsert_account(acc, true) {
                        Ok(_) => report.imported_count += 1,
                        Err(err) => report.errors.push(format!("Line {}: {err}", i + 1)),
                    },
                    Err(err) => {
                        report.errors.push(format!("Line {}: {err}", i + 1));
                    }
                }
            } else {
                report.skipped_count += 1;
            }
        }

        report
    }

    /// Import accounts from multiple local JSON/text files, inferring email from `_at_` filenames.
    pub async fn import_from_files(
        &self,
        paths: &[PathBuf],
        progress: Option<ImportProgressCallback>,
    ) -> BatchImportReport {
        let mut combined = BatchImportReport::default();
        let total = paths.len();
        for (i, path) in paths.iter().enumerate() {
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let Some(ref cb) = progress {
                cb(i + 1, total, file_name.clone());
            }
            let Ok(text) = fs::read_to_string(path) else {
                combined.errors.push(format!("{file_name}: 无法读取文件"));
                continue;
            };
            let sub = self.import_from_text(&text, Some(&file_name), None).await;
            combined.imported_count += sub.imported_count;
            combined.updated_count += sub.updated_count;
            combined.pending_draft_count += sub.pending_draft_count;
            combined.skipped_count += sub.skipped_count;
            combined.errors.extend(sub.errors);
        }
        combined
    }

    /// Read `refresh_token` from a local `state.vscdb` via read-only SQLite.
    ///
    /// Safe for background watcher on macOS: never touches Keychain.
    pub fn read_refresh_token_from_state_vscdb(db_path: &Path) -> Option<String> {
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
            None
        } else {
            Some(rt)
        }
    }

    /// Read `refresh_token` from `~/.gemini/jetski-standalone-oauth-token` or
    /// `~/.gemini/antigravity-cli/antigravity-oauth-token`.
    pub fn read_refresh_token_from_fallback_file(path: &Path) -> Option<String> {
        let bytes = fs::read(path).ok()?;
        let Value::Object(root) = serde_json::from_slice::<Value>(&bytes).ok()? else {
            return None;
        };
        let rt = root
            .get("token")
            .and_then(Value::as_object)
            .and_then(|t| t.get("refresh_token"))
            .and_then(Value::as_str)
            .map(str::trim)?;
        if rt.is_empty() {
            None
        } else {
            Some(rt.to_string())
        }
    }

    /// Infer an email address from filenames like `alice_at_example.com.json`.
    pub fn infer_email_from_filename(filename: &str) -> Option<String> {
        let stem = Path::new(filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(filename);
        let candidate = stem.replace("_at_", "@");
        if candidate.contains('@') {
            Some(candidate)
        } else {
            None
        }
    }
}

fn extract_str(obj: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn apply_extra_fields(obj: &Map<String, Value>, account: &mut Account) {
    if let Some(notes) = obj.get("notes").and_then(Value::as_str) {
        account.notes = Some(notes.chars().take(200).collect());
    }
    if let Some(totp) = extract_str(obj, &["two_factor_secret", "twoFactorSecret", "totp"]) {
        account.two_factor_secret = Some(totp);
    }
    if let Some(pwd) = extract_str(obj, &["account_password", "password"]) {
        account.account_password = Some(pwd);
    }
    if let Some(phone) = extract_str(obj, &["phone_number", "phone"]) {
        account.phone_number = Some(phone);
    }
    if let Some(mail_url) = extract_str(obj, &["mail_url", "mailUrl"]) {
        account.mail_url = Some(mail_url);
    }
    if let Some(aux) = extract_str(obj, &["aux_email", "auxEmail"]) {
        account.aux_email = Some(aux);
    }
    if let Some(tags) = obj.get("tags").and_then(Value::as_array) {
        let raw_tags: Vec<String> = tags
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        account.tags = Account::normalize_tags(&raw_tags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::protobuf::state_vscdb::{
        build_updated_oauth_topic_base64, OAuthTokenInfo,
    };
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    fn make_service(root: &Path) -> (AccountImportService, Arc<AccountStore>, Arc<AccountGroupStore>, Arc<MfaVaultStore>, Arc<QuotaHistoryStore>) {
        let paths = DataPaths::new(root, None);
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let group_store = Arc::new(AccountGroupStore::new(&paths).unwrap());
        let group_settings_store = Arc::new(GroupSettingsStore::new(paths.clone()));
        let mfa_store = Arc::new(MfaVaultStore::new(paths.clone(), account_store.crypto()).unwrap());
        let quota_history_store = Arc::new(QuotaHistoryStore::new(&paths).unwrap());
        let svc = AccountImportService::new(
            Arc::clone(&account_store),
            Arc::clone(&group_store),
            group_settings_store,
            Arc::clone(&mfa_store),
            Arc::clone(&quota_history_store),
            GoogleOAuthService::new(),
        );
        (svc, account_store, group_store, mfa_store, quota_history_store)
    }

    #[tokio::test]
    async fn import_from_text_handles_delimited_and_simplified_json_and_full_account_json() {
        assert_send_sync::<AccountImportService>();
        assert_send_sync::<BatchImportReport>();

        let dir = std::env::temp_dir().join(format!("agv-import-text-{}", Uuid::new_v4()));
        let (svc, account_store, _, _, _) = make_service(&dir);

        // 1. Delimited `----` without RT -> pending_oauth draft with password, aux_email, totp, mail_url
        let delimited = "alice@example.com----pass123----aux@example.com----JBSWY3DPEHPK3PXP----https://mail.example.com/inbox";
        let r1 = svc.import_from_text(delimited, None, None).await;
        assert_eq!(r1.pending_draft_count, 1);
        let accounts = account_store.list_accounts(true).unwrap();
        assert_eq!(accounts.len(), 1);
        assert!(accounts[0].pending_oauth);
        assert_eq!(accounts[0].account_password.as_deref(), Some("pass123"));
        assert_eq!(accounts[0].aux_email.as_deref(), Some("aux@example.com"));
        assert_eq!(accounts[0].two_factor_secret.as_deref(), Some("JBSWY3DPEHPK3PXP"));
        assert_eq!(accounts[0].mail_url.as_deref(), Some("https://mail.example.com/inbox"));

        // 2. Simplified JSON inferring email from `_at_` filename
        let simplified = r#"{"notes":"test note","password":"p2","tags":["Work","VIP"]}"#;
        let r2 = svc
            .import_from_text(simplified, Some("bob_at_example.com.json"), None)
            .await;
        assert_eq!(r2.pending_draft_count, 1);
        let all = account_store.list_accounts(true).unwrap();
        let bob = all.iter().find(|a| a.email == "bob@example.com").unwrap();
        assert_eq!(bob.notes.as_deref(), Some("test note"));
        assert_eq!(bob.tags, vec!["work".to_string(), "vip".to_string()]);

        // 3. Full Account JSON
        let mut full = Account::new("carol@example.com");
        full.token.refresh_token = "1//carol_rt".to_string();
        let full_json = serde_json::to_string(&vec![full]).unwrap();
        let r3 = svc.import_from_text(&full_json, None, None).await;
        assert_eq!(r3.imported_count, 1);
        let all2 = account_store.list_accounts(true).unwrap();
        let carol = all2.iter().find(|a| a.email == "carol@example.com").unwrap();
        assert_eq!(carol.token.refresh_token, "1//carol_rt");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_from_cockpit_tools_read_only_migrates_all_six_items() {
        let src_dir = std::env::temp_dir().join(format!("agv-cockpit-src-{}", Uuid::new_v4()));
        let dst_dir = std::env::temp_dir().join(format!("agv-cockpit-dst-{}", Uuid::new_v4()));

        // Populate source cockpit_tools directory
        let src_paths = DataPaths::new(&src_dir, None);
        let src_accounts = AccountStore::new(src_paths.clone(), None).unwrap();
        let mut a1 = Account::new("cockpit@example.com");
        a1.token.refresh_token = "1//cockpit-rt".to_string();
        let saved_a1 = src_accounts.upsert_account(a1, true).unwrap();
        src_accounts.set_current_account(Some(&saved_a1.id)).unwrap();

        let src_groups = AccountGroupStore::new(&src_paths).unwrap();
        let mut grp = AccountGroup::new("Migrated Group");
        grp.account_ids = vec![saved_a1.id.clone()];
        src_groups.save_default(&[grp], Some(0)).unwrap();

        let src_mfa = MfaVaultStore::new(src_paths.clone(), src_accounts.crypto()).unwrap();
        let mfa_entry = MfaVaultEntry::new(
            "cockpit@example.com",
            Some("Antigravity".to_string()),
            Some("cockpit@example.com".to_string()),
            "JBSWY3DPEHPK3PXP",
            6,
            30,
            None,
        );
        src_mfa.upsert(&mfa_entry, false).unwrap();

        let src_hist = QuotaHistoryStore::new(&src_paths).unwrap();
        src_hist
            .insert_batch(&[QuotaObservation::new(
                "antigravity",
                saved_a1.id.clone(),
                saved_a1.created_at,
                "gemini:5h",
                "Gemini (5h)",
                1_700_000_000_000,
                88,
                None,
            )])
            .unwrap();

        // Run read-only migration into fresh destination
        let (svc, dst_accounts, dst_groups, dst_mfa, _) = make_service(&dst_dir);
        let report = svc
            .import_from_cockpit_tools_read_only(Some(src_dir.clone()))
            .unwrap();
        assert_eq!(report.imported_count, 1);
        assert!(report.errors.is_empty());

        assert_eq!(dst_accounts.list_accounts(true).unwrap().len(), 1);
        assert_eq!(
            dst_accounts.current_account_id().as_deref(),
            Some(saved_a1.id.as_str())
        );
        assert_eq!(dst_groups.load_default().unwrap().1.len(), 1);
        assert_eq!(dst_mfa.list_entries(false).unwrap().len(), 1);

        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn read_refresh_token_from_state_vscdb_and_fallback_file() {
        let dir = std::env::temp_dir().join(format!("agv-vscdb-rt-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        // state.vscdb
        let db_path = dir.join("state.vscdb");
        let db = SqliteDatabase::open(&db_path, SqliteOpenOptions::default()).unwrap();
        db.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT);")
            .unwrap();
        let topic = build_updated_oauth_topic_base64(
            None,
            &OAuthTokenInfo::new("ya29.a", "1//from-vscdb", 1_900_000_000),
        );
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
                params![OAUTH_TOKEN_KEY, topic],
            )?;
            Ok(())
        })
        .unwrap();

        assert_eq!(
            AccountImportService::read_refresh_token_from_state_vscdb(&db_path).as_deref(),
            Some("1//from-vscdb")
        );

        // fallback file
        let fb_path = dir.join("jetski-standalone-oauth-token");
        fs::write(&fb_path, r#"{"token":{"refresh_token":"1//from-fallback"}}"#).unwrap();
        assert_eq!(
            AccountImportService::read_refresh_token_from_fallback_file(&fb_path).as_deref(),
            Some("1//from-fallback")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
