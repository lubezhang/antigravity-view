//! Active account storage (`antigravity_accounts.sqlite` schema v4 + encrypted `accounts/<id>.json`),
//! soft-delete recycle bin (`RecycleBinStore`), and crash-recoverable batch delete job runner (`BatchDeleteJobRunner`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use uuid::Uuid;

use crate::crypto::{
    sha256_hex, to_compact_sorted_json, to_pretty_sorted_json, with_file_lock, write_atomic,
    write_cas, SecureAccountCrypto,
};
use crate::error::{CoreError, CoreResult};
use crate::models::{
    Account, AccountIndex, AccountSummary, BatchDeleteJob, BatchDeleteJobStatus,
    CurrentAccountPointer, RecycleBinItemMeta, RecycleBinSnapshot,
};
use crate::paths::DataPaths;
use crate::storage::normalize_lexical_path;
use crate::storage::sqlite::{SqliteDatabase, SqliteOpenOptions};

#[derive(Debug, Default)]
struct AccountListCache {
    accounts: Option<Vec<Account>>,
    timestamp: Option<Instant>,
    version: u64,
}

/// Manages `antigravity_accounts.sqlite` (schema v4, `0o600`), encrypted per-account JSON files
/// (`accounts/<id>.json`), 800ms versioned list cache, 30-day AES-256-GCM rotation, self-healing
/// `.bak` recovery, and 6-tier `upsert_account` deduplication.
pub struct AccountStore {
    paths: DataPaths,
    crypto: SecureAccountCrypto,
    legacy_token_crypto: Option<SecureAccountCrypto>,
    db: SqliteDatabase,
    cache: Mutex<AccountListCache>,
    cache_ttl: Duration,
}

impl std::fmt::Debug for AccountStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountStore")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl AccountStore {
    pub const ACCOUNT_ENVELOPE_KIND: &'static str = "antigravity";
    pub const CACHE_TTL_MS: u64 = 800;

    pub fn new(paths: DataPaths, crypto: Option<SecureAccountCrypto>) -> CoreResult<Self> {
        paths.ensure_directories_exist()?;
        let crypto = match crypto {
            Some(c) => c,
            None => SecureAccountCrypto::load_or_create(
                &paths.master_key_file(),
                &paths.master_key_lock_file(),
            )?,
        };
        let legacy_token_crypto =
            SecureAccountCrypto::load_read_only(&paths.legacy_token_key_file()).ok();

        let db = SqliteDatabase::open(
            paths.accounts_sqlite(),
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 100,
                enable_wal: false,
                foreign_keys: false,
                permissions: Some(0o600),
            },
        )?;

        let store = Self {
            paths,
            crypto,
            legacy_token_crypto,
            db,
            cache: Mutex::new(AccountListCache::default()),
            cache_ttl: Duration::from_millis(Self::CACHE_TTL_MS),
        };
        store.initialize_schema()?;
        Ok(store)
    }

    pub fn paths(&self) -> &DataPaths {
        &self.paths
    }

    pub fn crypto(&self) -> &SecureAccountCrypto {
        &self.crypto
    }

    fn initialize_schema(&self) -> CoreResult<()> {
        with_file_lock::<_, CoreError, _>(&self.paths.account_index_lock(), || {
            self.db.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS summaries (
                    source INTEGER NOT NULL,
                    position INTEGER NOT NULL,
                    account_id TEXT NOT NULL,
                    email TEXT NOT NULL,
                    name TEXT,
                    created_at INTEGER NOT NULL,
                    last_used INTEGER NOT NULL,
                    plan_type TEXT,
                    subscription_active_until TEXT,
                    provider_login TEXT,
                    provider_user_id TEXT,
                    payload TEXT,
                    PRIMARY KEY(source, position)
                );
                CREATE TABLE IF NOT EXISTS account_index_state (
                    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                    state TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS summary_by_id ON summaries(source, account_id);
                CREATE INDEX IF NOT EXISTS summary_by_email ON summaries(source, email);
                CREATE INDEX IF NOT EXISTS summary_by_provider_login ON summaries(source, provider_login);
                CREATE INDEX IF NOT EXISTS summary_by_provider_user ON summaries(source, provider_user_id);
                CREATE INDEX IF NOT EXISTS summary_missing_identity ON summaries(source, position)
                    WHERE payload IS NOT NULL
                      AND json_extract(payload, '$.query_identity.version') IS NOT 1;
                PRAGMA user_version = 4;
                "#,
            )
        })
    }

    pub fn invalidate_cache(&self) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.accounts = None;
        cache.timestamp = None;
        cache.version = cache.version.wrapping_add(1);
    }

    pub fn cache_version(&self) -> u64 {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.version
    }

    pub fn load_index(&self) -> CoreResult<AccountIndex> {
        with_file_lock(&self.paths.account_index_lock(), || {
            self.load_index_unlocked()
        })
    }

    fn load_index_unlocked(&self) -> CoreResult<AccountIndex> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT account_id, email, name, created_at, last_used \
                 FROM summaries \
                 WHERE source = 0 \
                 ORDER BY position ASC",
            )?;
            let accounts = stmt
                .query_map([], |row| {
                    Ok(AccountSummary {
                        id: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        email: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        name: row.get(2)?,
                        created_at: row.get(3)?,
                        last_used: row.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let state_json: Option<String> = conn
                .query_row(
                    "SELECT state FROM account_index_state WHERE singleton = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;

            let current_account_id = state_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| {
                    v.get("current_account_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });

            Ok(AccountIndex {
                version: "2.0".to_string(),
                accounts,
                current_account_id,
            })
        })
    }

    fn save_index_unlocked(&self, index: &AccountIndex) -> CoreResult<()> {
        let mut state_map: BTreeMap<&str, Value> = BTreeMap::new();
        state_map.insert("version", Value::String(index.version.clone()));
        if let Some(cur) = index.current_account_id.as_ref() {
            state_map.insert("current_account_id", Value::String(cur.clone()));
        }
        let state_bytes = to_compact_sorted_json(&state_map)?;
        let state_json =
            String::from_utf8(state_bytes).map_err(|e| CoreError::Other(e.to_string()))?;

        self.db.transaction_immediate(|tx| {
            tx.execute("DELETE FROM summaries WHERE source = 0", [])?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO summaries \
                     (source, position, account_id, email, name, created_at, last_used, \
                      plan_type, subscription_active_until, provider_login, provider_user_id, payload) \
                     VALUES (0, ?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL, NULL, NULL)",
                )?;
                for (pos, summary) in index.accounts.iter().enumerate() {
                    stmt.execute(params![
                        pos as i64,
                        summary.id,
                        summary.email,
                        summary.name,
                        summary.created_at,
                        summary.last_used,
                    ])?;
                }
            }
            tx.execute(
                "INSERT OR REPLACE INTO account_index_state (singleton, state) VALUES (1, ?1)",
                params![state_json],
            )?;
            Ok(())
        })?;

        self.invalidate_cache();
        Ok(())
    }

    /// List all active accounts using the 800ms versioned cache.
    /// Rebuilds the SQLite index from disk if empty while `.json` files exist,
    /// triggers background CAS re-encryption for envelopes due for 30-day rotation,
    /// and throws [`CoreError::AllAccountFilesUnreadable`] if the index is non-empty
    /// yet zero files can be loaded.
    pub fn list_accounts(&self, bypass_cache: bool) -> CoreResult<Vec<Account>> {
        let start_version = {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if !bypass_cache {
                if let (Some(cached), Some(ts)) = (cache.accounts.as_ref(), cache.timestamp) {
                    if ts.elapsed() < self.cache_ttl {
                        return Ok(cached.clone());
                    }
                }
            }
            cache.version
        };

        let index = self.load_index()?;
        let summaries = if index.accounts.is_empty() {
            self.rebuild_index_from_files_if_needed()?.accounts
        } else {
            index.accounts
        };

        let mut loaded: Vec<Account> = Vec::with_capacity(summaries.len());
        let mut rotation_queue: Vec<(Account, String)> = Vec::new();

        for summary in &summaries {
            if let Ok((account, raw_sha, needs_rotate)) = self.load_account_with_meta(&summary.id, true) {
                if needs_rotate {
                    rotation_queue.push((account.clone(), raw_sha));
                }
                loaded.push(account);
            }
        }

        if !summaries.is_empty() && loaded.is_empty() {
            return Err(CoreError::AllAccountFilesUnreadable(summaries.len()));
        }

        if !rotation_queue.is_empty() {
            let crypto_copy = self.crypto.clone();
            let paths_copy = self.paths.clone();
            let _ = std::thread::Builder::new()
                .name("account-envelope-rotation".to_string())
                .spawn(move || {
                    for (acc, expected_sha) in rotation_queue {
                        let _ = with_file_lock::<_, CoreError, _>(
                            &paths_copy.account_lock_file(&acc.id),
                            || {
                                let sealed =
                                    crypto_copy.seal_json(&acc, Self::ACCOUNT_ENVELOPE_KIND, None)?;
                                write_cas(
                                    &sealed,
                                    &paths_copy.account_file(&acc.id),
                                    &expected_sha,
                                    0o600,
                                    true,
                                )?;
                                Ok(())
                            },
                        );
                    }
                });
        }

        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.version == start_version {
                cache.accounts = Some(loaded.clone());
                cache.timestamp = Some(Instant::now());
            }
        }

        Ok(loaded)
    }

    pub fn load_account(&self, id: &str) -> CoreResult<Account> {
        let (acc, _, _) = self.load_account_with_meta(id, true)?;
        Ok(acc)
    }

    fn load_account_with_meta(
        &self,
        id: &str,
        allow_bak_cas_heal: bool,
    ) -> CoreResult<(Account, String, bool)> {
        let file_path = self.paths.account_file(id);
        if !file_path.exists() {
            return Err(CoreError::AccountNotFound(id.to_string()));
        }

        let raw_data = fs::read(&file_path)?;
        let raw_sha = sha256_hex(&raw_data);

        let primary_result: CoreResult<(Account, bool)> = (|| {
            let (plain, needs_rotate) = self.crypto.open_payload(
                &raw_data,
                Self::ACCOUNT_ENVELOPE_KIND,
                self.legacy_token_crypto.as_ref(),
                None,
            )?;
            let acc: Account = serde_json::from_slice(&plain)?;
            Ok((acc, needs_rotate))
        })();

        match primary_result {
            Ok((acc, needs_rotate)) => Ok((acc, raw_sha, needs_rotate)),
            Err(orig_err) => {
                // Self-heal from .bak with ID verification + CAS replacement
                let bak_path = self.paths.account_backup_file(id);
                if let Ok(bak_data) = fs::read(&bak_path) {
                    if let Ok((bak_plain, _)) = self.crypto.open_payload(
                        &bak_data,
                        Self::ACCOUNT_ENVELOPE_KIND,
                        self.legacy_token_crypto.as_ref(),
                        None,
                    ) {
                        if let Ok(recovered) = serde_json::from_slice::<Account>(&bak_plain) {
                            if recovered.id == id {
                                if allow_bak_cas_heal {
                                    let _ = with_file_lock::<_, CoreError, _>(
                                        &self.paths.account_lock_file(id),
                                        || {
                                            let re_encrypted = self.crypto.seal_json(
                                                &recovered,
                                                Self::ACCOUNT_ENVELOPE_KIND,
                                                None,
                                            )?;
                                            write_cas(
                                                &re_encrypted,
                                                &file_path,
                                                &raw_sha,
                                                0o600,
                                                false,
                                            )?;
                                            Ok(())
                                        },
                                    );
                                }
                                return Ok((recovered, raw_sha, false));
                            }
                        }
                    }
                }
                Err(orig_err)
            }
        }
    }

    /// Persist a single account while enforcing optional `storage_generation` optimistic guard
    /// and monotonic `last_switched_at`.
    pub fn save_account(
        &self,
        account: &Account,
        expected_generation: Option<&str>,
    ) -> CoreResult<Account> {
        let mut to_write = account.clone();
        let file_path = self.paths.account_file(&account.id);

        with_file_lock::<_, CoreError, _>(&self.paths.account_lock_file(&account.id), || {
            if file_path.exists() {
                // Avoid nested flock on the same account lock file during self-heal
                if let Ok((existing, _, _)) = self.load_account_with_meta(&account.id, false) {
                    if let (Some(expected), Some(current_gen)) = (
                        expected_generation,
                        existing.storage_generation.as_deref(),
                    ) {
                        if current_gen != expected {
                            return Err(CoreError::StorageGenerationMismatch(account.id.clone()));
                        }
                    }
                    // Monotonic last_switched_at
                    if let Some(old_switched) = existing.last_switched_at {
                        let candidate = to_write.last_switched_at.unwrap_or(old_switched);
                        to_write.last_switched_at = Some(old_switched.max(candidate));
                    }
                }
            }
            let sealed = self
                .crypto
                .seal_json(&to_write, Self::ACCOUNT_ENVELOPE_KIND, None)?;
            write_atomic(&sealed, &file_path, 0o600, true)?;
            Ok(())
        })?;

        with_file_lock::<_, CoreError, _>(&self.paths.account_index_lock(), || {
            let mut idx = self.load_index_unlocked()?;
            let summary = AccountSummary::from(&to_write);
            if let Some(existing_pos) = idx.accounts.iter().position(|s| s.id == to_write.id) {
                idx.accounts[existing_pos] = summary;
            } else {
                idx.accounts.push(summary);
            }
            self.save_index_unlocked(&idx)?;
            Ok(())
        })?;

        Ok(to_write)
    }

    /// Unified 6-tier deduplication and merge upsert matching PRD §3.2.
    pub fn upsert_account(
        &self,
        incoming: Account,
        clear_errors_on_auth_update: bool,
    ) -> CoreResult<Account> {
        let existing_list = self.list_accounts(true).unwrap_or_default();
        let norm_email = incoming.email.trim().to_lowercase();
        let deterministic = Account::deterministic_id(&norm_email);

        let matched = find_upsert_target(&existing_list, &incoming, &norm_email, &deterministic);

        let mut merged = incoming;
        if let Some(existing) = matched {
            merged.id = existing.id.clone();
            merged.created_at = existing.created_at;
            merged.storage_generation = existing
                .storage_generation
                .clone()
                .or_else(|| Some(Uuid::new_v4().to_string()));

            let max_switched = existing
                .last_switched_at
                .unwrap_or(0)
                .max(merged.last_switched_at.unwrap_or(0));
            merged.last_switched_at = (max_switched != 0).then_some(max_switched);

            // Inherit missing metadata & token attributes
            if merged.name.as_deref().map(str::is_empty).unwrap_or(true) {
                merged.name = existing.name.clone();
            }
            if merged.tags.is_empty() {
                merged.tags = existing.tags.clone();
            }
            if merged.notes.is_none() {
                merged.notes = existing.notes.clone();
            }
            if merged.two_factor_secret.is_none() {
                merged.two_factor_secret = existing.two_factor_secret.clone();
            }
            if merged.account_password.is_none() {
                merged.account_password = existing.account_password.clone();
            }
            if merged.phone_number.is_none() {
                merged.phone_number = existing.phone_number.clone();
            }
            if merged.mail_url.is_none() {
                merged.mail_url = existing.mail_url.clone();
            }
            if merged.aux_email.is_none() {
                merged.aux_email = existing.aux_email.clone();
            }
            if merged.egress_proxy_url.is_none() {
                merged.egress_proxy_url = existing.egress_proxy_url.clone();
            }
            if merged.quota.is_none() {
                merged.quota = existing.quota.clone();
            }

            if merged.token.project_id.is_none() {
                merged.token.project_id = existing.token.project_id.clone();
            }
            if !merged.token.is_gcp_tos && merged.token.project_id.is_some() {
                merged.token.is_gcp_tos = existing.token.is_gcp_tos;
            }
            if merged.token.id_token.is_none() {
                merged.token.id_token = existing.token.id_token.clone();
            }
            if merged.token.session_id.is_none() {
                merged.token.session_id = existing.token.session_id.clone();
            }
            if merged.token.refresh_token.is_empty() {
                merged.token.refresh_token = existing.token.refresh_token.clone();
            }

            // Promote pending_oauth when a real refresh_token arrives
            if !merged.token.refresh_token.is_empty() {
                merged.pending_oauth = false;
            }
            if clear_errors_on_auth_update && !merged.pending_oauth {
                merged.disabled = false;
                merged.disabled_reason = None;
                merged.disabled_at = None;
                merged.quota_error = None;
            }
        } else {
            if merged.id.is_empty() {
                merged.id = deterministic;
            }
            merged.storage_generation = Some(Uuid::new_v4().to_string());
        }

        self.save_account(&merged, None)
    }

    /// Sync the active current account pointer into both `antigravity_accounts.sqlite`
    /// and `current_account.json`.
    pub fn set_current_account(&self, id: Option<&str>) -> CoreResult<()> {
        let resolved_email = id.and_then(|acc_id| self.load_account(acc_id).ok().map(|a| a.email));

        with_file_lock::<_, CoreError, _>(&self.paths.account_index_lock(), || {
            let mut idx = self.load_index_unlocked()?;
            idx.current_account_id = id.map(str::to_string);
            self.save_index_unlocked(&idx)?;
            Ok(())
        })?;

        let ptr = CurrentAccountPointer::new(id.map(str::to_string), resolved_email);
        let data = to_pretty_sorted_json(&ptr)?;
        write_atomic(&data, &self.paths.current_account_file(), 0o600, false)?;
        Ok(())
    }

    pub fn current_account_id(&self) -> Option<String> {
        self.load_index().ok().and_then(|i| i.current_account_id)
    }

    pub fn reorder_accounts(&self, ordered_ids: &[String]) -> CoreResult<()> {
        with_file_lock(&self.paths.account_index_lock(), || {
            let mut idx = self.load_index_unlocked()?;
            let by_id: HashMap<String, AccountSummary> = idx
                .accounts
                .iter()
                .map(|s| (s.id.clone(), s.clone()))
                .collect();

            let mut new_order: Vec<AccountSummary> = Vec::with_capacity(idx.accounts.len());
            let mut seen: HashSet<String> = HashSet::new();

            for id in ordered_ids {
                if seen.insert(id.clone()) {
                    if let Some(summary) = by_id.get(id) {
                        new_order.push(summary.clone());
                    }
                }
            }
            for summary in &idx.accounts {
                if !seen.contains(&summary.id) {
                    new_order.push(summary.clone());
                }
            }

            idx.accounts = new_order;
            self.save_index_unlocked(&idx)
        })
    }

    /// Removes active account files & SQLite index entry with automatic file rollback
    /// if the SQLite index commit fails.
    pub fn remove_active_account_files_and_index(&self, id: &str) -> CoreResult<()> {
        let file_path = self.paths.account_file(id);
        let bak_path = self.paths.account_backup_file(id);
        let original_file_data = fs::read(&file_path).ok();
        let original_bak_data = fs::read(&bak_path).ok();

        if file_path.exists() {
            fs::remove_file(&file_path)?;
        }
        if bak_path.exists() {
            let _ = fs::remove_file(&bak_path);
        }

        let commit_res: CoreResult<()> =
            with_file_lock(&self.paths.account_index_lock(), || {
                let mut idx = self.load_index_unlocked()?;
                idx.accounts.retain(|s| s.id != id);
                if idx.current_account_id.as_deref() == Some(id) {
                    idx.current_account_id = None;
                }
                self.save_index_unlocked(&idx)
            });

        if let Err(err) = commit_res {
            // Rollback active files if index commit fails
            if let Some(ref orig) = original_file_data {
                let _ = write_atomic(orig, &file_path, 0o600, false);
            }
            if let Some(ref bak) = original_bak_data {
                let _ = write_atomic(bak, &bak_path, 0o600, false);
            }
            return Err(err);
        }

        Ok(())
    }

    /// Scan `accounts/*.json` and rebuild the SQLite index if valid account files exist on disk.
    pub fn rebuild_index_from_files_if_needed(&self) -> CoreResult<AccountIndex> {
        let Ok(read_dir) = fs::read_dir(self.paths.accounts_dir()) else {
            return Ok(AccountIndex::default());
        };

        let mut json_files: Vec<PathBuf> = read_dir
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .collect();

        if json_files.is_empty() {
            return Ok(AccountIndex::default());
        }

        json_files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

        let mut summaries = Vec::new();
        for file in json_files {
            if let Some(id) = file.file_stem().and_then(|s| s.to_str()) {
                if let Ok(acc) = self.load_account(id) {
                    summaries.push(AccountSummary::from(&acc));
                }
            }
        }

        let rebuilt = AccountIndex {
            version: "2.0".to_string(),
            accounts: summaries,
            current_account_id: None,
        };
        with_file_lock(&self.paths.account_index_lock(), || {
            self.save_index_unlocked(&rebuilt)
        })?;
        Ok(rebuilt)
    }
}

fn find_upsert_target<'a>(
    existing_list: &'a [Account],
    incoming: &Account,
    norm_email: &str,
    deterministic: &str,
) -> Option<&'a Account> {
    // 1. pending_oauth == true && same email
    if let Some(hit) = existing_list
        .iter()
        .find(|a| a.pending_oauth && a.email.to_lowercase() == norm_email)
    {
        return Some(hit);
    }

    // 2. deterministic id or explicit incoming id
    if let Some(hit) = existing_list
        .iter()
        .find(|a| a.id == deterministic || a.id == incoming.id)
    {
        return Some(hit);
    }

    // 3. strict identity (session_id / refresh_token / email + project_id)
    if let Some(sid) = incoming.token.session_id.as_deref() {
        if !sid.is_empty() {
            if let Some(hit) = existing_list
                .iter()
                .find(|a| a.token.session_id.as_deref() == Some(sid))
            {
                return Some(hit);
            }
        }
    }
    if !incoming.token.refresh_token.is_empty() {
        if let Some(hit) = existing_list
            .iter()
            .find(|a| a.token.refresh_token == incoming.token.refresh_token)
        {
            return Some(hit);
        }
    }
    if let Some(pid) = incoming.token.project_id.as_deref() {
        if let Some(hit) = existing_list.iter().find(|a| {
            a.email.to_lowercase() == norm_email && a.token.project_id.as_deref() == Some(pid)
        }) {
            return Some(hit);
        }
    }

    // 4 & 5. same email (unique or conflict resolution:
    //        pending_oauth DESC -> same project_id DESC -> disabled ASC -> last_used DESC)
    let mut same_email: Vec<&Account> = existing_list
        .iter()
        .filter(|a| a.email.to_lowercase() == norm_email)
        .collect();

    if same_email.len() == 1 {
        return Some(same_email[0]);
    }
    if same_email.len() > 1 {
        same_email.sort_by(|lhs, rhs| {
            if lhs.pending_oauth != rhs.pending_oauth {
                return if lhs.pending_oauth {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            let l_proj = lhs.token.project_id == incoming.token.project_id;
            let r_proj = rhs.token.project_id == incoming.token.project_id;
            if l_proj != r_proj {
                return if l_proj {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            if lhs.disabled != rhs.disabled {
                return if !lhs.disabled {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            rhs.last_used.cmp(&lhs.last_used)
        });
        return same_email.first().copied();
    }

    None
}

/// Encrypted soft-delete recycle bin (`antigravity_account_recycle_bin/*.json`).
#[derive(Debug)]
pub struct RecycleBinStore {
    paths: DataPaths,
    crypto: SecureAccountCrypto,
    account_store: Arc<AccountStore>,
}

impl RecycleBinStore {
    pub const RECYCLE_BIN_ENVELOPE_KIND: &'static str = "antigravity-recycle-bin";

    pub fn new(
        paths: DataPaths,
        crypto: SecureAccountCrypto,
        account_store: Arc<AccountStore>,
    ) -> Self {
        Self {
            paths,
            crypto,
            account_store,
        }
    }

    pub fn from_account_store(account_store: Arc<AccountStore>) -> Self {
        let paths = account_store.paths().clone();
        let crypto = account_store.crypto().clone();
        Self {
            paths,
            crypto,
            account_store,
        }
    }

    /// Safe soft delete: encrypt snapshot -> remove active files & index (rolling back snapshot
    /// if index removal fails) -> invoke optional bindings cleanup callback.
    pub fn move_to_recycle_bin(
        &self,
        account_id: &str,
        on_cleanup_bindings: Option<&dyn Fn(&str)>,
    ) -> CoreResult<RecycleBinItemMeta> {
        let account = self.account_store.load_account(account_id)?;
        let recycle_id = Uuid::new_v4().to_string();
        let meta = RecycleBinItemMeta {
            recycle_id: recycle_id.clone(),
            account_id: account.id.clone(),
            email: account.email.clone(),
            name: account.name.clone(),
            subscription_tier: account
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier.clone()),
            deleted_at: Utc::now().timestamp(),
            original_storage_generation: account.storage_generation.clone(),
        };
        let snapshot = RecycleBinSnapshot {
            meta: meta.clone(),
            account,
        };
        let snap_path = self.paths.recycle_bin_dir().join(format!("{recycle_id}.json"));
        let sealed = self
            .crypto
            .seal_json(&snapshot, Self::RECYCLE_BIN_ENVELOPE_KIND, None)?;
        write_atomic(&sealed, &snap_path, 0o600, false)?;

        match self.account_store.remove_active_account_files_and_index(account_id) {
            Ok(()) => {
                if let Some(cb) = on_cleanup_bindings {
                    cb(account_id);
                }
                Ok(meta)
            }
            Err(err) => {
                let _ = fs::remove_file(&snap_path);
                Err(err)
            }
        }
    }

    pub fn list_items(&self) -> Vec<RecycleBinSnapshot> {
        let Ok(entries) = fs::read_dir(self.paths.recycle_bin_dir()) else {
            return Vec::new();
        };
        let mut items: Vec<RecycleBinSnapshot> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .filter_map(|p| {
                let raw = fs::read(&p).ok()?;
                let (plain, _) = self
                    .crypto
                    .open_payload(&raw, Self::RECYCLE_BIN_ENVELOPE_KIND, None, None)
                    .ok()?;
                serde_json::from_slice::<RecycleBinSnapshot>(&plain).ok()
            })
            .collect();

        items.sort_by(|a, b| b.meta.deleted_at.cmp(&a.meta.deleted_at));
        items
    }

    /// Restore an account from recycle bin, rejecting duplicate active emails and refreshing `storage_generation`.
    pub fn restore(&self, recycle_id: &str) -> CoreResult<Account> {
        let snap_path = self.paths.recycle_bin_dir().join(format!("{recycle_id}.json"));
        let raw = fs::read(&snap_path)?;
        let (plain, _) = self
            .crypto
            .open_payload(&raw, Self::RECYCLE_BIN_ENVELOPE_KIND, None, None)?;
        let snap: RecycleBinSnapshot = serde_json::from_slice(&plain)?;

        let active = self.account_store.list_accounts(true).unwrap_or_default();
        let target_email = snap.account.email.to_lowercase();
        if active.iter().any(|a| a.email.to_lowercase() == target_email) {
            return Err(CoreError::DuplicateEmailConflict(snap.account.email));
        }

        let mut restored = snap.account;
        restored.storage_generation = Some(Uuid::new_v4().to_string());
        let saved = self.account_store.save_account(&restored, None)?;
        let _ = fs::remove_file(&snap_path);
        Ok(saved)
    }

    pub fn permanently_delete(&self, recycle_ids: &[String]) {
        for id in recycle_ids {
            let path = self.paths.recycle_bin_dir().join(format!("{id}.json"));
            let _ = fs::remove_file(path);
        }
    }

    /// Export recycle bin accounts to JSON, refusing to write inside `paths.root_dir`.
    pub fn export_to_file(
        &self,
        destination: &Path,
        include_sensitive_notes: bool,
        empty_after_export: bool,
    ) -> CoreResult<usize> {
        if is_inside_root(destination, &self.paths.root_dir) {
            return Err(CoreError::InvalidPath(
                "Export destination cannot be inside data directory".to_string(),
            ));
        }

        let items = self.list_items();
        let exported: Vec<Account> = items
            .iter()
            .map(|item| item.account.sanitized_for_export(include_sensitive_notes))
            .collect();
        let data = to_pretty_sorted_json(&exported)?;
        write_atomic(&data, destination, 0o600, false)?;

        if empty_after_export {
            let ids: Vec<String> = items.into_iter().map(|i| i.meta.recycle_id).collect();
            self.permanently_delete(&ids);
        }

        Ok(exported.len())
    }
}

fn is_inside_root(destination: &Path, root_dir: &Path) -> bool {
    let std_root = normalize_lexical_path(root_dir);
    let std_dest = normalize_lexical_path(destination);
    if std_dest == std_root || std_dest.starts_with(&std_root) {
        return true;
    }
    if let Ok(canon_root) = fs::canonicalize(root_dir) {
        if let Ok(canon_dest) = fs::canonicalize(destination) {
            if canon_dest == canon_root || canon_dest.starts_with(&canon_root) {
                return true;
            }
        } else if let Some(parent) = destination.parent() {
            if let Ok(canon_parent) = fs::canonicalize(parent) {
                if canon_parent == canon_root || canon_parent.starts_with(&canon_root) {
                    return true;
                }
            }
        }
    }
    false
}

type CleanupCallback = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct RunnerState {
    paused_job_ids: HashSet<String>,
    active_tokens: HashMap<String, Arc<AtomicBool>>,
}

struct BatchDeleteInner {
    paths: DataPaths,
    recycle_bin: Arc<RecycleBinStore>,
    on_cleanup_bindings: Option<CleanupCallback>,
    state: Mutex<RunnerState>,
}

impl BatchDeleteInner {
    fn job_file(&self, job_id: &str) -> PathBuf {
        self.paths
            .batch_delete_jobs_dir()
            .join(format!("{job_id}.json"))
    }

    fn load_job(&self, job_id: &str) -> Option<BatchDeleteJob> {
        let data = fs::read(self.job_file(job_id)).ok()?;
        serde_json::from_slice(&data).ok()
    }

    fn persist_job(&self, job: &BatchDeleteJob) -> CoreResult<()> {
        let data = to_pretty_sorted_json(job)?;
        write_atomic(&data, &self.job_file(&job.id), 0o600, false)?;
        Ok(())
    }

    fn is_paused(&self, job_id: &str) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.paused_job_ids.contains(job_id)
    }
}

/// Crash-recoverable background batch soft-delete job runner (`antigravity_batch_delete_jobs/*.json`).
///
/// Any persisted job still marked `running` on startup is automatically transitioned to `paused`.
#[derive(Clone)]
pub struct BatchDeleteJobRunner {
    inner: Arc<BatchDeleteInner>,
}

impl std::fmt::Debug for BatchDeleteJobRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BatchDeleteJobRunner")
            .field("root_dir", &self.inner.paths.root_dir)
            .finish()
    }
}

impl BatchDeleteJobRunner {
    pub fn new(
        paths: DataPaths,
        recycle_bin: Arc<RecycleBinStore>,
        on_cleanup_bindings: Option<CleanupCallback>,
    ) -> Self {
        let _ = paths.ensure_directories_exist();

        // Recover any previously running jobs as paused after crash/restart
        if let Ok(entries) = fs::read_dir(paths.batch_delete_jobs_dir()) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if let Ok(data) = fs::read(&path) {
                    if let Ok(mut job) = serde_json::from_slice::<BatchDeleteJob>(&data) {
                        if job.status == BatchDeleteJobStatus::Running {
                            job.status = BatchDeleteJobStatus::Paused;
                            job.updated_at = Utc::now().timestamp();
                            if let Ok(updated) = to_pretty_sorted_json(&job) {
                                let _ = write_atomic(&updated, &path, 0o600, false);
                            }
                        }
                    }
                }
            }
        }

        Self {
            inner: Arc::new(BatchDeleteInner {
                paths,
                recycle_bin,
                on_cleanup_bindings,
                state: Mutex::new(RunnerState::default()),
            }),
        }
    }

    pub fn list_jobs(&self) -> Vec<BatchDeleteJob> {
        let Ok(entries) = fs::read_dir(self.inner.paths.batch_delete_jobs_dir()) else {
            return Vec::new();
        };
        let mut jobs: Vec<BatchDeleteJob> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .filter_map(|p| fs::read(p).ok())
            .filter_map(|bytes| serde_json::from_slice::<BatchDeleteJob>(&bytes).ok())
            .collect();

        jobs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        jobs
    }

    pub fn get_job(&self, job_id: &str) -> Option<BatchDeleteJob> {
        self.inner.load_job(job_id)
    }

    pub fn start_job(&self, account_ids: Vec<String>) -> CoreResult<BatchDeleteJob> {
        let job = BatchDeleteJob::new(account_ids);
        self.inner.persist_job(&job)?;
        self.launch_execution(job.id.clone());
        Ok(job)
    }

    pub fn pause(&self, job_id: &str) -> CoreResult<()> {
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.paused_job_ids.insert(job_id.to_string());
            if let Some(tok) = state.active_tokens.get(job_id) {
                tok.store(true, AtomicOrdering::Release);
            }
        }
        if let Some(mut job) = self.inner.load_job(job_id) {
            if job.status == BatchDeleteJobStatus::Running {
                job.status = BatchDeleteJobStatus::Paused;
                job.updated_at = Utc::now().timestamp();
                self.inner.persist_job(&job)?;
            }
        }
        Ok(())
    }

    pub fn resume(&self, job_id: &str) -> CoreResult<()> {
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.paused_job_ids.remove(job_id);
        }
        if let Some(mut job) = self.inner.load_job(job_id) {
            if job.status == BatchDeleteJobStatus::Paused {
                job.status = BatchDeleteJobStatus::Running;
                job.updated_at = Utc::now().timestamp();
                self.inner.persist_job(&job)?;
                self.launch_execution(job_id.to_string());
            }
        }
        Ok(())
    }

    pub fn retry_failed(&self, job_id: &str) -> CoreResult<()> {
        let Some(mut job) = self.inner.load_job(job_id) else {
            return Ok(());
        };
        job.failed.clear();
        job.status = BatchDeleteJobStatus::Running;
        job.updated_at = Utc::now().timestamp();
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.paused_job_ids.remove(job_id);
        }
        self.inner.persist_job(&job)?;
        self.launch_execution(job_id.to_string());
        Ok(())
    }

    pub fn clear_job(&self, job_id: &str) {
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.paused_job_ids.insert(job_id.to_string());
            if let Some(tok) = state.active_tokens.remove(job_id) {
                tok.store(true, AtomicOrdering::Release);
            }
        }
        let _ = fs::remove_file(self.inner.job_file(job_id));
    }

    fn launch_execution(&self, job_id: String) {
        let cancel_token = Arc::new(AtomicBool::new(false));
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = state.active_tokens.insert(job_id.clone(), cancel_token.clone()) {
                prev.store(true, AtomicOrdering::Release);
            }
        }

        let inner = self.inner.clone();
        let short_id: String = job_id.chars().take(8).collect();
        let _ = std::thread::Builder::new()
            .name(format!("batch-delete-{short_id}"))
            .spawn(move || {
                run_batch_delete_loop(inner, job_id, cancel_token);
            });
    }
}

fn run_batch_delete_loop(
    inner: Arc<BatchDeleteInner>,
    job_id: String,
    cancel_token: Arc<AtomicBool>,
) {
    while let Some(current) = inner.load_job(&job_id) {
        if cancel_token.load(AtomicOrdering::Acquire) || inner.is_paused(&job_id) {
            break;
        }
        let pending = current.pending_ids();
        let Some(next_id) = pending.first().cloned() else {
            let mut done = current;
            done.status = BatchDeleteJobStatus::Completed;
            done.updated_at = Utc::now().timestamp();
            let _ = inner.persist_job(&done);
            break;
        };

        let mut updated = current;
        let cb_ref: Option<&dyn Fn(&str)> = inner
            .on_cleanup_bindings
            .as_ref()
            .map(|cb| cb.as_ref() as &dyn Fn(&str));

        match inner.recycle_bin.move_to_recycle_bin(&next_id, cb_ref) {
            Ok(_) => {
                updated.completed_ids.push(next_id);
            }
            Err(err) => {
                updated.failed.insert(next_id, err.to_string());
            }
        }
        updated.updated_at = Utc::now().timestamp();

        // Respect concurrent pause/clear before overwriting status
        if cancel_token.load(AtomicOrdering::Acquire) || inner.is_paused(&job_id) {
            if inner.job_file(&job_id).exists() {
                updated.status = BatchDeleteJobStatus::Paused;
                let _ = inner.persist_job(&updated);
            }
            break;
        }
        let _ = inner.persist_job(&updated);
        std::thread::yield_now();
    }

    let mut state = inner.state.lock().unwrap_or_else(|e| e.into_inner());
    let remove_entry = state
        .active_tokens
        .get(&job_id)
        .is_some_and(|tok| Arc::ptr_eq(tok, &cancel_token));
    if remove_entry {
        state.active_tokens.remove(&job_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TokenData;

    fn make_temp_paths(label: &str) -> DataPaths {
        let dir = std::env::temp_dir().join(format!("agv-accstore-{label}-{}", Uuid::new_v4()));
        DataPaths::new(dir, None)
    }

    #[test]
    fn upsert_dedup_pending_promotion_and_recycle_bin_restore() {
        let paths = make_temp_paths("upsert");
        let store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let recycle = RecycleBinStore::from_account_store(store.clone());

        let mut draft = Account::new("User@Example.com");
        draft.two_factor_secret = Some("JBSWY3DPEHPK3PXP".into());
        draft.pending_oauth = true;
        let saved_draft = store.upsert_account(draft, true).unwrap();
        assert!(saved_draft.pending_oauth);

        let mut authed = Account::new("user@example.com");
        authed.name = Some("Alice".into());
        authed.pending_oauth = false;
        authed.token = TokenData {
            access_token: "ya29.abc".into(),
            refresh_token: "1//real".into(),
            expiry_timestamp: 1_900_000_000,
            email: Some("user@example.com".into()),
            ..TokenData::default()
        };
        let promoted = store.upsert_account(authed, true).unwrap();
        assert_eq!(promoted.id, saved_draft.id);
        assert!(!promoted.pending_oauth);
        assert_eq!(
            promoted.two_factor_secret.as_deref(),
            Some("JBSWY3DPEHPK3PXP")
        );

        // Set current account syncs both SQLite and current_account.json
        store.set_current_account(Some(&promoted.id)).unwrap();
        assert_eq!(
            store.current_account_id().as_deref(),
            Some(promoted.id.as_str())
        );
        let ptr_raw = fs::read(paths.current_account_file()).unwrap();
        let ptr: CurrentAccountPointer = serde_json::from_slice(&ptr_raw).unwrap();
        assert_eq!(ptr.account_id.as_deref(), Some(promoted.id.as_str()));
        assert_eq!(ptr.email.as_deref(), Some("user@example.com"));

        // Soft delete -> recycle bin -> restore
        let meta = recycle.move_to_recycle_bin(&promoted.id, None).unwrap();
        assert!(store.list_accounts(true).unwrap().is_empty());

        // Export inside root_dir must be rejected
        let bad_export = paths.root_dir.join("export.json");
        assert!(matches!(
            recycle.export_to_file(&bad_export, false, false),
            Err(CoreError::InvalidPath(_))
        ));

        let restored = recycle.restore(&meta.recycle_id).unwrap();
        assert_eq!(restored.email, "user@example.com");
        assert_ne!(restored.storage_generation, promoted.storage_generation);

        let _ = fs::remove_dir_all(&paths.root_dir);
    }

    #[test]
    fn bak_self_heal_storage_generation_monotonic_switch_and_unreadable_guard() {
        let paths = make_temp_paths("guards");
        let store = AccountStore::new(paths.clone(), None).unwrap();

        let mut acc = Account::new("guard@example.com");
        acc.last_switched_at = Some(500);
        let saved1 = store.save_account(&acc, None).unwrap();
        let gen1 = saved1.storage_generation.clone().unwrap();

        // Save second time so .bak exists and verify monotonic last_switched_at
        let mut acc2 = saved1.clone();
        acc2.last_switched_at = Some(300); // older than 500
        let saved2 = store.save_account(&acc2, Some(&gen1)).unwrap();
        assert_eq!(saved2.last_switched_at, Some(500));

        // Wrong expected_generation fails
        let err = store.save_account(&saved2, Some("wrong-gen")).unwrap_err();
        assert!(matches!(err, CoreError::StorageGenerationMismatch(_)));

        // Corrupt primary file -> self-heal from .bak
        fs::write(paths.account_file(&saved2.id), b"corrupted").unwrap();
        let healed = store.load_account(&saved2.id).unwrap();
        assert_eq!(healed.id, saved2.id);
        assert_eq!(healed.email, "guard@example.com");

        // Corrupt BOTH primary and .bak -> AllAccountFilesUnreadable safeguard
        fs::write(paths.account_file(&saved2.id), b"corrupted").unwrap();
        fs::write(paths.account_backup_file(&saved2.id), b"also-corrupted").unwrap();
        let err_all = store.list_accounts(true).unwrap_err();
        assert!(matches!(err_all, CoreError::AllAccountFilesUnreadable(1)));

        let _ = fs::remove_dir_all(&paths.root_dir);
    }

    #[test]
    fn batch_delete_runner_crash_recovery_and_completion() {
        let paths = make_temp_paths("batch");
        let store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let recycle = Arc::new(RecycleBinStore::from_account_store(store.clone()));

        let a1 = store.upsert_account(Account::new("b1@example.com"), true).unwrap();
        let a2 = store.upsert_account(Account::new("b2@example.com"), true).unwrap();

        // Simulate a crash-leftover running job on disk
        let crash_job = BatchDeleteJob::new(vec![a1.id.clone()]);
        let crash_path = paths
            .batch_delete_jobs_dir()
            .join(format!("{}.json", crash_job.id));
        write_atomic(
            &to_pretty_sorted_json(&crash_job).unwrap(),
            &crash_path,
            0o600,
            false,
        )
        .unwrap();

        let runner = BatchDeleteJobRunner::new(paths.clone(), recycle.clone(), None);
        let recovered = runner.get_job(&crash_job.id).unwrap();
        assert_eq!(recovered.status, BatchDeleteJobStatus::Paused);

        // Resume and wait for completion
        runner.resume(&crash_job.id).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if runner
                .get_job(&crash_job.id)
                .is_some_and(|j| j.status == BatchDeleteJobStatus::Completed)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let finished = runner.get_job(&crash_job.id).unwrap();
        assert_eq!(finished.status, BatchDeleteJobStatus::Completed);
        assert_eq!(finished.completed_ids, vec![a1.id.clone()]);

        // Start a fresh job for a2
        let job2 = runner.start_job(vec![a2.id.clone()]).unwrap();
        let deadline2 = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline2 {
            if runner
                .get_job(&job2.id)
                .is_some_and(|j| j.status == BatchDeleteJobStatus::Completed)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            runner.get_job(&job2.id).unwrap().status,
            BatchDeleteJobStatus::Completed
        );
        assert!(store.list_accounts(true).unwrap().is_empty());
        assert_eq!(recycle.list_items().len(), 2);

        let _ = fs::remove_dir_all(&paths.root_dir);
    }
}
