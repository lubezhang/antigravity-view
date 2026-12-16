//! Full data transfer (with cross-device `{platform, email}` group member rebinding),
//! dual-format `.json` + `.zip` scheduled backups, 7-stage cancellable directory migration,
//! and allowlisted WebDAV cloud sync.
//!
//! Matches `Sources/AntigravityServices/Backup/DataTransferAndBackupService.swift`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use antigravity_core::crypto::{
    set_permissions_0700, sha256_hex, to_pretty_sorted_json, write_atomic,
};
use antigravity_core::models::{
    Account, AccountGroup, AppConfig, MfaVaultEntry, ModelGroupSettings, WakeupRulesDocument,
    WebDavConfig,
};
use antigravity_core::paths::{expand_tilde, DataPaths};
use antigravity_core::storage::{
    AccountGroupStore, AccountStore, ConfigStore, GroupSettingsStore, MfaVaultStore,
    WakeupAndHistoryStore,
};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::Utc;
use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::header::AUTHORIZATION;
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{ServiceError, ServiceResult};

static RE_BACKUP_FILENAME_EXACT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^antigravity-backup-[0-9]+\.zip$").unwrap());
static RE_BACKUP_FILENAME_FIND: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"antigravity-backup-[0-9]+\.zip").unwrap());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticAccountRef {
    #[serde(default = "default_platform")]
    pub platform: String,
    pub email: String,
}

fn default_platform() -> String {
    "antigravity".to_string()
}

impl SemanticAccountRef {
    pub fn new(email: impl Into<String>) -> Self {
        Self {
            platform: default_platform(),
            email: email.into(),
        }
    }
}

/// Cross-device full data transfer bundle (v1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullDataTransferBundle {
    #[serde(default = "default_bundle_version")]
    pub version: i32,
    #[serde(default = "now_unix_seconds")]
    pub exported_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<Account>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<AppConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_groups: Option<ModelGroupSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_groups: Option<Vec<AccountGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_member_emails: Option<BTreeMap<String, Vec<SemanticAccountRef>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wakeup_rules: Option<WakeupRulesDocument>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mfa_entries: Option<Vec<MfaVaultEntry>>,
}

fn default_bundle_version() -> i32 {
    1
}

fn now_unix_seconds() -> i64 {
    Utc::now().timestamp()
}

impl Default for FullDataTransferBundle {
    fn default() -> Self {
        Self {
            version: default_bundle_version(),
            exported_at: now_unix_seconds(),
            accounts: None,
            config: None,
            model_groups: None,
            account_groups: None,
            group_member_emails: None,
            wakeup_rules: None,
            mfa_entries: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupMigrationStage {
    Scanning,
    Copying,
    Verifying,
    Switching,
    Cleaning,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupMigrationProgress {
    pub stage: BackupMigrationStage,
    pub processed_files: usize,
    pub total_files: usize,
    pub total_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavRemoteBackupItem {
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
}

impl WebDavRemoteBackupItem {
    pub fn id(&self) -> &str {
        &self.filename
    }
}

struct SchedulerState {
    cancel_token: CancellationToken,
    handle: JoinHandle<()>,
}

/// Full data transfer, scheduled dual-format (`.json` + `.zip`) backup,
/// 7-stage cancellable backup directory migration, and allowlisted WebDAV sync.
pub struct BackupAndWebDavService {
    paths: DataPaths,
    config_store: Arc<ConfigStore>,
    account_store: Arc<AccountStore>,
    account_group_store: Arc<AccountGroupStore>,
    group_settings_store: Arc<GroupSettingsStore>,
    mfa_store: Arc<MfaVaultStore>,
    wakeup_store: Arc<WakeupAndHistoryStore>,
    http_client: Client,
    scheduler: Mutex<Option<SchedulerState>>,
    migration_cancelled: Arc<AtomicBool>,
}

impl std::fmt::Debug for BackupAndWebDavService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupAndWebDavService")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl BackupAndWebDavService {
    pub const INITIAL_SCHEDULER_DELAY_SECS: u64 = 300; // 5 minutes
    pub const SCHEDULER_POLL_INTERVAL_SECS: u64 = 3600; // 1 hour
    pub const MIN_RETENTION_DAYS: i32 = 1;
    pub const MAX_RETENTION_DAYS: i32 = 365;

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        paths: DataPaths,
        config_store: Arc<ConfigStore>,
        account_store: Arc<AccountStore>,
        account_group_store: Arc<AccountGroupStore>,
        group_settings_store: Arc<GroupSettingsStore>,
        mfa_store: Arc<MfaVaultStore>,
        wakeup_store: Arc<WakeupAndHistoryStore>,
    ) -> Self {
        let http_client = Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            paths,
            config_store,
            account_store,
            account_group_store,
            group_settings_store,
            mfa_store,
            wakeup_store,
            http_client,
            scheduler: Mutex::new(None),
            migration_cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn with_http_client(mut self, client: Client) -> Self {
        self.http_client = client;
        self
    }

    // MARK: - Full Data Transfer Bundle

    pub fn build_transfer_bundle(
        &self,
        include_accounts: bool,
        include_config: bool,
        include_sensitive_notes: bool,
    ) -> ServiceResult<FullDataTransferBundle> {
        let all_accounts = self.account_store.list_accounts(true).unwrap_or_default();
        let email_by_id: HashMap<String, String> = all_accounts
            .iter()
            .map(|a| (a.id.clone(), a.email.clone()))
            .collect();

        let mut bundle = FullDataTransferBundle::default();

        if include_accounts {
            bundle.accounts = Some(
                all_accounts
                    .iter()
                    .map(|a| a.sanitized_for_export(include_sensitive_notes))
                    .collect(),
            );
        }

        if include_config {
            bundle.config = Some(self.config_store.load().sanitized_for_transfer());
            bundle.model_groups = Some(self.group_settings_store.load());

            let (_, groups) = self
                .account_group_store
                .load_default()
                .unwrap_or_else(|_| (0, Vec::new()));
            let mut refs: BTreeMap<String, Vec<SemanticAccountRef>> = BTreeMap::new();
            for g in &groups {
                let members: Vec<SemanticAccountRef> = g
                    .account_ids
                    .iter()
                    .filter_map(|id| email_by_id.get(id))
                    .map(|email| SemanticAccountRef::new(email.clone()))
                    .collect();
                refs.insert(g.id.clone(), members);
            }
            bundle.account_groups = Some(groups);
            bundle.group_member_emails = Some(refs);
            bundle.wakeup_rules = Some(self.wakeup_store.load_rules());
            if include_sensitive_notes {
                bundle.mfa_entries = self.mfa_store.list_entries(false).ok();
            }
        }

        Ok(bundle)
    }

    pub fn restore_transfer_bundle(&self, bundle: &FullDataTransferBundle) -> ServiceResult<usize> {
        let mut restored_accounts = 0usize;
        if let Some(ref accounts) = bundle.accounts {
            for acc in accounts {
                self.account_store.upsert_account(acc.clone(), false)?;
                restored_accounts += 1;
            }
        }

        let current_accounts = self.account_store.list_accounts(true).unwrap_or_default();
        let id_by_email: HashMap<String, String> = current_accounts
            .into_iter()
            .map(|a| (a.email.to_lowercase(), a.id))
            .collect();

        if let Some(ref cfg) = bundle.config {
            let existing = self.config_store.load();
            let mut merged = cfg.clone();
            // Preserve local WebDAV password & local customBackupDir across devices
            merged.webdav.password = existing.webdav.password;
            merged.scheduled_backup.custom_backup_dir = existing.scheduled_backup.custom_backup_dir;
            self.config_store.save(&merged)?;
        }

        if let Some(ref mg) = bundle.model_groups {
            self.group_settings_store.save(mg)?;
        }

        if let Some(ref groups) = bundle.account_groups {
            let rebound: Vec<AccountGroup> = groups
                .iter()
                .map(|grp| {
                    let mut copy = grp.clone();
                    if let Some(refs) = bundle
                        .group_member_emails
                        .as_ref()
                        .and_then(|map| map.get(&grp.id))
                    {
                        if !refs.is_empty() {
                            copy.account_ids = refs
                                .iter()
                                .filter_map(|r| id_by_email.get(&r.email.to_lowercase()).cloned())
                                .collect();
                        }
                    }
                    copy
                })
                .collect();

            let (rev, _) = self
                .account_group_store
                .load_default()
                .unwrap_or_else(|_| (0, Vec::new()));
            self.account_group_store
                .save_default(&rebound, Some(rev))?;
        }

        if let Some(ref rules) = bundle.wakeup_rules {
            self.wakeup_store.save_rules(rules)?;
        }

        if let Some(ref mfa) = bundle.mfa_entries {
            for entry in mfa {
                let _ = self.mfa_store.upsert(entry, false);
            }
        }

        Ok(restored_accounts)
    }

    // MARK: - Scheduled Dual-Format (.json + .zip) Local Backup

    pub fn active_backup_directory(&self) -> PathBuf {
        if let Some(custom) = self
            .config_store
            .load()
            .scheduled_backup
            .custom_backup_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return expand_tilde(custom);
        }
        self.paths.backup_dir.clone()
    }

    /// Start the scheduled backup background patrol (5-minute initial delay, then hourly poll).
    pub async fn start_scheduler(self: &Arc<Self>) {
        self.stop_scheduler().await;

        let cancel_token = CancellationToken::new();
        let token_bg = cancel_token.clone();
        let svc = Arc::clone(self);

        let handle = tokio::spawn(async move {
            tokio::select! {
                _ = token_bg.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_secs(Self::INITIAL_SCHEDULER_DELAY_SECS)) => {}
            }
            loop {
                if token_bg.is_cancelled() {
                    break;
                }
                svc.run_scheduled_backup_if_due().await;
                tokio::select! {
                    _ = token_bg.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(Self::SCHEDULER_POLL_INTERVAL_SECS)) => {}
                }
            }
        });

        let mut guard = self.scheduler.lock().await;
        *guard = Some(SchedulerState {
            cancel_token,
            handle,
        });
    }

    /// Stop the scheduled backup background patrol.
    pub async fn stop_scheduler(&self) {
        let old = self.scheduler.lock().await.take();
        if let Some(state) = old {
            state.cancel_token.cancel();
            state.handle.abort();
        }
    }

    pub async fn run_scheduled_backup_if_due(&self) {
        let cfg = self.config_store.load();
        if !cfg.scheduled_backup.enabled {
            return;
        }
        let now = Utc::now().timestamp();
        let interval_sec = i64::from(cfg.scheduled_backup.interval_hours.max(1)) * 3600;
        if let Some(last) = cfg.scheduled_backup.last_backup_at {
            if now - last < interval_sec {
                return;
            }
        }

        if let Ok(zip_path) = self.create_dual_format_backup(
            cfg.scheduled_backup.include_accounts,
            cfg.scheduled_backup.include_config,
        ) {
            let _ = self
                .config_store
                .update(|c| c.scheduled_backup.last_backup_at = Some(now));
            self.prune_expired_local_backups(cfg.scheduled_backup.retention_days);
            if cfg.global_outbound_enabled && cfg.webdav.enabled {
                let _ = self.upload_webdav_backup(&zip_path).await;
            }
        }
    }

    /// Create both `<dir>/antigravity-backup-<ts>.json` (`0o600`) and companion
    /// `<dir>/antigravity-backup-<ts>.zip` (`0o600`, containing `backup.json`, `manifest.json`,
    /// and `accounts/antigravity.json`).
    pub fn create_dual_format_backup(
        &self,
        include_accounts: bool,
        include_config: bool,
    ) -> ServiceResult<PathBuf> {
        let dir = self.active_backup_directory();
        fs::create_dir_all(&dir)?;
        let _ = set_permissions_0700(&dir);

        let ts = Utc::now().timestamp();
        let stem = format!("antigravity-backup-{ts}");

        let bundle = self.build_transfer_bundle(include_accounts, include_config, true)?;
        let bundle_data = to_pretty_sorted_json(&bundle)
            .map_err(|e| ServiceError::Message(format!("Failed to encode backup bundle: {e}")))?;

        let json_path = dir.join(format!("{stem}.json"));
        write_atomic(&bundle_data, &json_path, 0o600, false)
            .map_err(|e| ServiceError::Message(format!("Failed to write JSON backup: {e}")))?;

        let manifest = json!({
            "version": 1,
            "created_at": ts,
            "account_count": bundle.accounts.as_ref().map_or(0, Vec::len),
            "sha256": sha256_hex(&bundle_data),
        });
        let manifest_data = to_pretty_sorted_json(&manifest)
            .map_err(|e| ServiceError::Message(format!("Failed to encode manifest: {e}")))?;

        let mut zip_buf = Cursor::new(Vec::<u8>::new());
        {
            let mut writer = ZipWriter::new(&mut zip_buf);
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(0o600);

            writer
                .start_file("backup.json", options)
                .map_err(|e| ServiceError::coded("ZIP_ARCHIVE_FAILED", format!("ZIP 归档失败: {e}")))?;
            writer.write_all(&bundle_data)?;

            writer
                .start_file("manifest.json", options)
                .map_err(|e| ServiceError::coded("ZIP_ARCHIVE_FAILED", format!("ZIP 归档失败: {e}")))?;
            writer.write_all(&manifest_data)?;

            if let Some(ref accs) = bundle.accounts {
                let accs_data = to_pretty_sorted_json(accs).map_err(|e| {
                    ServiceError::Message(format!("Failed to encode accounts JSON: {e}"))
                })?;
                writer
                    .start_file("accounts/antigravity.json", options)
                    .map_err(|e| {
                        ServiceError::coded("ZIP_ARCHIVE_FAILED", format!("ZIP 归档失败: {e}"))
                    })?;
                writer.write_all(&accs_data)?;
            }

            writer
                .finish()
                .map_err(|e| ServiceError::coded("ZIP_ARCHIVE_FAILED", format!("ZIP 归档失败: {e}")))?;
        }

        let zip_path = dir.join(format!("{stem}.zip"));
        write_atomic(&zip_buf.into_inner(), &zip_path, 0o600, false)
            .map_err(|e| ServiceError::Message(format!("Failed to write ZIP backup: {e}")))?;

        Ok(zip_path)
    }

    /// Restore from either a `.json` backup (falling back to companion `.zip` if corrupted)
    /// or directly from a `.zip` archive containing `backup.json`.
    pub fn restore_from_backup(&self, file_path: &Path) -> ServiceResult<usize> {
        let ext = file_path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase());

        if ext.as_deref() == Some("json") {
            if let Ok(bytes) = fs::read(file_path) {
                if let Ok(bundle) = serde_json::from_slice::<FullDataTransferBundle>(&bytes) {
                    return self.restore_transfer_bundle(&bundle);
                }
            }
        }

        let zip_path = if ext.as_deref() == Some("zip") {
            file_path.to_path_buf()
        } else {
            file_path.with_extension("zip")
        };

        let zip_file = fs::File::open(&zip_path).map_err(|e| {
            ServiceError::coded("ZIP_EXTRACT_FAILED", format!("解压备份 ZIP 失败: {e}"))
        })?;
        let mut archive = ZipArchive::new(zip_file).map_err(|e| {
            ServiceError::coded("ZIP_EXTRACT_FAILED", format!("解压备份 ZIP 失败: {e}"))
        })?;

        let mut backup_json_bytes = Vec::new();
        let mut found = false;
        for i in 0..archive.len() {
            if let Ok(mut entry) = archive.by_index(i) {
                let name = entry.name().trim_start_matches("./");
                if name == "backup.json" {
                    entry.read_to_end(&mut backup_json_bytes)?;
                    found = true;
                    break;
                }
            }
        }

        if !found {
            return Err(ServiceError::coded(
                "ZIP_EXTRACT_FAILED",
                "解压备份 ZIP 失败: 归档中缺少 backup.json",
            ));
        }

        let bundle: FullDataTransferBundle = serde_json::from_slice(&backup_json_bytes)?;
        self.restore_transfer_bundle(&bundle)
    }

    /// Prune local `antigravity-backup-*` files older than `retention_days` (clamped to `1..=365`).
    pub fn prune_expired_local_backups(&self, retention_days: i32) {
        let clamped = retention_days.clamp(Self::MIN_RETENTION_DAYS, Self::MAX_RETENTION_DAYS);
        let max_age = Duration::from_secs((clamped as u64) * 86_400);
        let cutoff = SystemTime::now()
            .checked_sub(max_age)
            .unwrap_or(SystemTime::UNIX_EPOCH);

        let dir = self.active_backup_directory();
        let Ok(read_dir) = fs::read_dir(&dir) else {
            return;
        };

        for entry in read_dir.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("antigravity-backup-") {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    if mtime < cutoff {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }

    // MARK: - 7-Stage Cancellable Backup Directory Migration

    pub fn cancel_migration(&self) {
        self.migration_cancelled.store(true, Ordering::SeqCst);
    }

    /// Migrate regular backup files to `target_dir` through 7 stages:
    /// `scanning` -> `copying` -> `verifying` -> `switching` -> `cleaning` -> `completed` (or `cancelled`).
    ///
    /// Rejects identical or nested source/destination directories and ignores symlinks.
    pub fn migrate_backup_directory<F>(
        &self,
        target_dir: &Path,
        on_progress: F,
    ) -> ServiceResult<()>
    where
        F: Fn(BackupMigrationProgress),
    {
        self.migration_cancelled.store(false, Ordering::SeqCst);

        let src = normalize_path(&self.active_backup_directory());
        let dst = normalize_path(target_dir);

        if src == dst || dst.starts_with(&src) || src.starts_with(&dst) {
            return Err(ServiceError::coded(
                "BACKUP_MIGRATION_INVALID_TARGET",
                "目标备份目录不可与原目录相同或互相嵌套",
            ));
        }

        on_progress(BackupMigrationProgress {
            stage: BackupMigrationStage::Scanning,
            processed_files: 0,
            total_files: 0,
            total_bytes: 0,
        });

        let mut regular_files: Vec<(PathBuf, i64)> = Vec::new();
        if let Ok(entries) = fs::read_dir(&src) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if let Ok(meta) = fs::symlink_metadata(&path) {
                    if !meta.file_type().is_symlink() && meta.file_type().is_file() {
                        regular_files.push((path, meta.len() as i64));
                    }
                }
            }
        }

        let total_files = regular_files.len();
        let total_bytes: i64 = regular_files.iter().map(|(_, sz)| *sz).sum();

        fs::create_dir_all(&dst)?;
        let _ = set_permissions_0700(&dst);

        let mut copied_pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(total_files);

        for (i, (src_file, _)) in regular_files.iter().enumerate() {
            if self.migration_cancelled.load(Ordering::SeqCst) {
                on_progress(BackupMigrationProgress {
                    stage: BackupMigrationStage::Cancelled,
                    processed_files: i,
                    total_files,
                    total_bytes,
                });
                return Ok(());
            }

            let file_name = src_file
                .file_name()
                .ok_or_else(|| ServiceError::Message("Invalid backup filename".to_string()))?;
            let dst_file = dst.join(file_name);
            let data = fs::read(src_file)?;
            write_atomic(&data, &dst_file, 0o600, false)
                .map_err(|e| ServiceError::Message(format!("Migration copy failed: {e}")))?;

            copied_pairs.push((src_file.clone(), dst_file));
            on_progress(BackupMigrationProgress {
                stage: BackupMigrationStage::Copying,
                processed_files: i + 1,
                total_files,
                total_bytes,
            });
        }

        on_progress(BackupMigrationProgress {
            stage: BackupMigrationStage::Verifying,
            processed_files: copied_pairs.len(),
            total_files,
            total_bytes,
        });

        for (src_file, dst_file) in &copied_pairs {
            let s_hash = sha256_hex(&fs::read(src_file)?);
            let d_hash = sha256_hex(&fs::read(dst_file)?);
            if s_hash != d_hash {
                let name = src_file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return Err(ServiceError::coded(
                    "BACKUP_MIGRATION_VERIFY_FAILED",
                    format!("校验失败: {name}"),
                ));
            }
        }

        on_progress(BackupMigrationProgress {
            stage: BackupMigrationStage::Switching,
            processed_files: copied_pairs.len(),
            total_files,
            total_bytes,
        });

        let dst_str = dst.to_string_lossy().into_owned();
        self.config_store
            .update(|c| c.scheduled_backup.custom_backup_dir = Some(dst_str))?;

        on_progress(BackupMigrationProgress {
            stage: BackupMigrationStage::Cleaning,
            processed_files: copied_pairs.len(),
            total_files,
            total_bytes,
        });

        for (src_file, _) in &copied_pairs {
            let _ = fs::remove_file(src_file);
        }

        on_progress(BackupMigrationProgress {
            stage: BackupMigrationStage::Completed,
            processed_files: copied_pairs.len(),
            total_files,
            total_bytes,
        });

        Ok(())
    }

    // MARK: - WebDAV Sync (globalOutboundEnabled + allowlisted domains + path traversal guard)

    pub fn validate_webdav_url(
        &self,
        cfg: &WebDavConfig,
        filename: Option<&str>,
    ) -> ServiceResult<Url> {
        if !self.config_store.load().global_outbound_enabled {
            return Err(ServiceError::coded(
                "WEBDAV_OUTBOUND_DISABLED",
                "全局外连总开关已关闭",
            ));
        }

        let base = Url::parse(cfg.server_url.trim()).map_err(|_| {
            ServiceError::coded("WEBDAV_INVALID_URL", "无效的 WebDAV 服务器地址")
        })?;
        let scheme = base.scheme().to_lowercase();
        if scheme != "https" && scheme != "http" {
            return Err(ServiceError::coded(
                "WEBDAV_INVALID_URL",
                "无效的 WebDAV 服务器地址",
            ));
        }
        let host = base
            .host_str()
            .map(|h| h.to_lowercase())
            .ok_or_else(|| ServiceError::coded("WEBDAV_INVALID_URL", "无效的 WebDAV 服务器地址"))?;

        if !cfg.allowed_domains.is_empty() {
            let allowed: Vec<String> = cfg
                .allowed_domains
                .iter()
                .map(|d| d.trim().to_lowercase())
                .filter(|d| !d.is_empty())
                .collect();
            if !allowed.is_empty() {
                let ok = allowed
                    .iter()
                    .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
                if !ok {
                    return Err(ServiceError::coded(
                        "WEBDAV_DOMAIN_NOT_ALLOWED",
                        format!("域名 {host} 不在 WebDAV 白名单中"),
                    ));
                }
            }
        }

        let clean_dir = cfg.remote_dir.trim();
        if clean_dir.contains("..") || clean_dir.contains('\\') {
            return Err(ServiceError::coded(
                "WEBDAV_PATH_TRAVERSAL",
                "远端目录存在非法路径穿越字符",
            ));
        }

        let mut target = base;
        {
            let mut segs = target.path_segments_mut().map_err(|_| {
                ServiceError::coded("WEBDAV_INVALID_URL", "无效的 WebDAV 服务器地址")
            })?;
            segs.pop_if_empty();
            for segment in clean_dir.trim_matches('/').split('/') {
                if !segment.is_empty() {
                    segs.push(segment);
                }
            }
            if let Some(fname) = filename {
                if !RE_BACKUP_FILENAME_EXACT.is_match(fname) {
                    return Err(ServiceError::coded(
                        "WEBDAV_INVALID_FILENAME",
                        format!("非法备份文件名: {fname}"),
                    ));
                }
                segs.push(fname);
            }
        }

        Ok(target)
    }

    pub async fn upload_webdav_backup(&self, zip_path: &Path) -> ServiceResult<()> {
        let cfg = self.config_store.load().webdav;
        let filename = zip_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| ServiceError::coded("WEBDAV_INVALID_FILENAME", "无效的备份文件路径"))?;
        let target_url = self.validate_webdav_url(&cfg, Some(filename))?;
        let data = fs::read(zip_path)?;

        let mut req = self
            .http_client
            .put(target_url)
            .timeout(Duration::from_secs(60))
            .body(data);
        req = apply_basic_auth(req, &cfg.username, &cfg.password);

        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(ServiceError::coded(
                "WEBDAV_UPLOAD_FAILED",
                format!("WebDAV 上传失败 (HTTP {})", status.as_u16()),
            ));
        }
        Ok(())
    }

    pub async fn list_webdav_backups(&self) -> ServiceResult<Vec<WebDavRemoteBackupItem>> {
        let cfg = self.config_store.load().webdav;
        let dir_url = self.validate_webdav_url(&cfg, None)?;

        let propfind = Method::from_bytes(b"PROPFIND")
            .map_err(|e| ServiceError::Message(format!("Invalid HTTP method: {e}")))?;
        let mut req = self
            .http_client
            .request(propfind, dir_url)
            .header("Depth", "1")
            .timeout(Duration::from_secs(30));
        req = apply_basic_auth(req, &cfg.username, &cfg.password);

        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(ServiceError::coded(
                "WEBDAV_LIST_FAILED",
                format!("WebDAV 列表请求失败 (HTTP {})", status.as_u16()),
            ));
        }

        let body = resp.bytes().await?;
        let xml = String::from_utf8_lossy(&body);
        let unique: BTreeSet<String> = RE_BACKUP_FILENAME_FIND
            .find_iter(&xml)
            .map(|m| m.as_str().to_string())
            .collect();

        let items = unique
            .into_iter()
            .rev()
            .map(|filename| WebDavRemoteBackupItem {
                filename,
                size_bytes: None,
                modified_at: None,
            })
            .collect();
        Ok(items)
    }

    pub async fn download_and_restore_webdav(&self, filename: &str) -> ServiceResult<usize> {
        let cfg = self.config_store.load().webdav;
        let file_url = self.validate_webdav_url(&cfg, Some(filename))?;

        let mut req = self
            .http_client
            .get(file_url)
            .timeout(Duration::from_secs(60));
        req = apply_basic_auth(req, &cfg.username, &cfg.password);

        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(ServiceError::coded(
                "WEBDAV_DOWNLOAD_FAILED",
                format!("WebDAV 下载失败 (HTTP {})", status.as_u16()),
            ));
        }

        let data = resp.bytes().await?;
        let tmp_zip = DataPaths::darwin_user_temp_directory().join(filename);
        write_atomic(&data, &tmp_zip, 0o600, false)
            .map_err(|e| ServiceError::Message(format!("Failed to stage WebDAV ZIP: {e}")))?;

        let res = self.restore_from_backup(&tmp_zip);
        let _ = fs::remove_file(&tmp_zip);
        res
    }

    pub async fn delete_webdav_backup(&self, filename: &str) -> ServiceResult<()> {
        let cfg = self.config_store.load().webdav;
        let file_url = self.validate_webdav_url(&cfg, Some(filename))?;

        let mut req = self
            .http_client
            .delete(file_url)
            .timeout(Duration::from_secs(30));
        req = apply_basic_auth(req, &cfg.username, &cfg.password);

        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() && status.as_u16() != 404 {
            return Err(ServiceError::coded(
                "WEBDAV_DELETE_FAILED",
                format!("WebDAV 删除失败 (HTTP {})", status.as_u16()),
            ));
        }
        Ok(())
    }
}

fn apply_basic_auth(
    req: reqwest::RequestBuilder,
    username: &str,
    password: &str,
) -> reqwest::RequestBuilder {
    if !username.is_empty() || !password.is_empty() {
        let token = BASE64.encode(format!("{username}:{password}").as_bytes());
        req.header(AUTHORIZATION, format!("Basic {token}"))
    } else {
        req
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    // Resolve the deepest existing ancestor so macOS `/var` -> `/private/var` matches cleanly.
    let mut existing = path.to_path_buf();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            suffix.push(name.to_os_string());
        }
        if !existing.pop() {
            break;
        }
    }
    let mut out = if existing.exists() {
        fs::canonicalize(&existing).unwrap_or(existing)
    } else {
        PathBuf::new()
    };
    if out.as_os_str().is_empty() {
        for comp in path.components() {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !out.pop() {
                        out.push(comp);
                    }
                }
                _ => out.push(comp),
            }
        }
    } else {
        for part in suffix.into_iter().rev() {
            if part == "." {
                continue;
            }
            if part == ".." {
                out.pop();
            } else {
                out.push(part);
            }
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    fn make_service(
        root: &Path,
    ) -> (
        BackupAndWebDavService,
        Arc<ConfigStore>,
        Arc<AccountStore>,
        Arc<AccountGroupStore>,
        Arc<MfaVaultStore>,
    ) {
        let paths = DataPaths::new(root, None);
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let account_group_store = Arc::new(AccountGroupStore::new(&paths).unwrap());
        let group_settings_store = Arc::new(GroupSettingsStore::new(paths.clone()));
        let mfa_store = Arc::new(MfaVaultStore::new(paths.clone(), account_store.crypto()).unwrap());
        let wakeup_store = Arc::new(WakeupAndHistoryStore::new(paths.clone()).unwrap());
        let svc = BackupAndWebDavService::new(
            paths,
            Arc::clone(&config_store),
            Arc::clone(&account_store),
            Arc::clone(&account_group_store),
            group_settings_store,
            Arc::clone(&mfa_store),
            wakeup_store,
        );
        (svc, config_store, account_store, account_group_store, mfa_store)
    }

    #[test]
    fn backup_dual_format_roundtrip_rebinds_groups_and_preserves_local_secrets() {
        assert_send_sync::<BackupAndWebDavService>();
        assert_send_sync::<FullDataTransferBundle>();
        assert_send_sync::<BackupMigrationProgress>();
        assert_send_sync::<WebDavRemoteBackupItem>();

        let src_dir = std::env::temp_dir().join(format!("agv-bkp-src-{}", Uuid::new_v4()));
        let dst_dir = std::env::temp_dir().join(format!("agv-bkp-dst-{}", Uuid::new_v4()));

        let (src_svc, src_cfg, src_acc, src_grp, src_mfa) = make_service(&src_dir);
        let mut alice = Account::new("alice@example.com");
        alice.id = "device-a-alice-id".to_string();
        alice.token.refresh_token = "1//alice-rt".to_string();
        let saved_alice = src_acc.upsert_account(alice, true).unwrap();

        let mut grp = AccountGroup::new("Primary Pool");
        grp.account_ids = vec![saved_alice.id.clone()];
        src_grp.save_default(&[grp], Some(0)).unwrap();

        src_cfg
            .update(|c| {
                c.language = "en".to_string();
                c.webdav.password = "src-secret".to_string();
                c.scheduled_backup.custom_backup_dir = Some("/tmp/src-custom".to_string());
            })
            .unwrap();

        src_mfa
            .upsert(
                &MfaVaultEntry::new(
                    "alice@example.com",
                    Some("Antigravity".to_string()),
                    Some("alice@example.com".to_string()),
                    "JBSWY3DPEHPK3PXP",
                    6,
                    30,
                    None,
                ),
                false,
            )
            .unwrap();

        // Create dual format (.json + .zip) in default backup dir (reset custom dir first so it writes under src_dir)
        src_cfg
            .update(|c| c.scheduled_backup.custom_backup_dir = None)
            .unwrap();
        let zip_path = src_svc.create_dual_format_backup(true, true).unwrap();
        let json_path = zip_path.with_extension("json");
        assert!(zip_path.exists());
        assert!(json_path.exists());

        // Inspect ZIP contents: backup.json, manifest.json, accounts/antigravity.json
        {
            let file = fs::File::open(&zip_path).unwrap();
            let mut archive = ZipArchive::new(file).unwrap();
            let names: Vec<String> = (0..archive.len())
                .map(|i| archive.by_index(i).unwrap().name().to_string())
                .collect();
            assert!(names.contains(&"backup.json".to_string()));
            assert!(names.contains(&"manifest.json".to_string()));
            assert!(names.contains(&"accounts/antigravity.json".to_string()));
        }

        // Restore into a second device that already has its own webdav.password, customBackupDir, and account ID
        let (dst_svc, dst_cfg, dst_acc, dst_grp, dst_mfa) = make_service(&dst_dir);
        dst_cfg
            .update(|c| {
                c.webdav.password = "local-device-b-pw".to_string();
                c.scheduled_backup.custom_backup_dir = Some("/tmp/local-device-b-dir".to_string());
            })
            .unwrap();

        // Pre-create alice with a DIFFERENT account ID on device B to test cross-device email->accountId rebinding
        let mut device_b_alice = Account::new("alice@example.com");
        device_b_alice.id = "device-b-alice-id".to_string();
        dst_acc.upsert_account(device_b_alice, true).unwrap();

        // Restore directly from ZIP
        let restored = dst_svc.restore_from_backup(&zip_path).unwrap();
        assert_eq!(restored, 1);

        let loaded_cfg = dst_cfg.load();
        assert_eq!(loaded_cfg.language, "en");
        assert_eq!(loaded_cfg.webdav.password, "local-device-b-pw");
        assert_eq!(
            loaded_cfg.scheduled_backup.custom_backup_dir.as_deref(),
            Some("/tmp/local-device-b-dir")
        );

        let (_, loaded_groups) = dst_grp.load_default().unwrap();
        assert_eq!(loaded_groups.len(), 1);
        assert_eq!(
            loaded_groups[0].account_ids,
            vec!["device-b-alice-id".to_string()]
        );

        assert_eq!(dst_mfa.list_entries(false).unwrap().len(), 1);

        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn migrate_backup_directory_runs_all_stages_and_rejects_nesting() {
        let src_root = std::env::temp_dir().join(format!("agv-mig-src-{}", Uuid::new_v4()));
        let dst_dir = std::env::temp_dir().join(format!("agv-mig-dst-{}", Uuid::new_v4()));
        let (svc, cfg_store, _, _, _) = make_service(&src_root);

        let _ = svc.create_dual_format_backup(true, true).unwrap();

        // Nested directory rejected
        let nested = svc.active_backup_directory().join("sub");
        let nested_err = svc.migrate_backup_directory(&nested, |_| {}).unwrap_err();
        assert_eq!(nested_err.code(), Some("BACKUP_MIGRATION_INVALID_TARGET"));

        // Valid migration records stages
        let stages = StdMutex::new(Vec::<BackupMigrationStage>::new());
        svc.migrate_backup_directory(&dst_dir, |p| {
            stages.lock().unwrap().push(p.stage);
        })
        .unwrap();

        let recorded = stages.into_inner().unwrap();
        assert_eq!(recorded.first(), Some(&BackupMigrationStage::Scanning));
        assert!(recorded.contains(&BackupMigrationStage::Copying));
        assert!(recorded.contains(&BackupMigrationStage::Verifying));
        assert!(recorded.contains(&BackupMigrationStage::Switching));
        assert!(recorded.contains(&BackupMigrationStage::Cleaning));
        assert_eq!(recorded.last(), Some(&BackupMigrationStage::Completed));

        assert_eq!(
            cfg_store.load().scheduled_backup.custom_backup_dir.as_deref(),
            Some(normalize_path(&dst_dir).to_string_lossy().as_ref())
        );

        let _ = fs::remove_dir_all(&src_root);
        let _ = fs::remove_dir_all(&dst_dir);
    }

    #[tokio::test]
    async fn webdav_validation_gates_and_propfind_listing() {
        let root = std::env::temp_dir().join(format!("agv-webdav-{}", Uuid::new_v4()));
        let (svc, cfg_store, _, _, _) = make_service(&root);

        // 1. globalOutboundEnabled = false blocks WebDAV
        cfg_store
            .update(|c| c.global_outbound_enabled = false)
            .unwrap();
        let mut wd = WebDavConfig::default();
        wd.server_url = "https://dav.example.com".to_string();
        assert_eq!(
            svc.validate_webdav_url(&wd, None).unwrap_err().code(),
            Some("WEBDAV_OUTBOUND_DISABLED")
        );

        // 2. allowedDomains & path traversal & filename checks
        cfg_store
            .update(|c| c.global_outbound_enabled = true)
            .unwrap();
        wd.allowed_domains = vec!["allowed.org".to_string()];
        assert_eq!(
            svc.validate_webdav_url(&wd, None).unwrap_err().code(),
            Some("WEBDAV_DOMAIN_NOT_ALLOWED")
        );

        wd.allowed_domains = vec!["example.com".to_string()];
        wd.remote_dir = "/../escape".to_string();
        assert_eq!(
            svc.validate_webdav_url(&wd, None).unwrap_err().code(),
            Some("WEBDAV_PATH_TRAVERSAL")
        );

        wd.remote_dir = "/backups".to_string();
        assert_eq!(
            svc.validate_webdav_url(&wd, Some("evil.zip"))
                .unwrap_err()
                .code(),
            Some("WEBDAV_INVALID_FILENAME")
        );
        let ok_url = svc
            .validate_webdav_url(&wd, Some("antigravity-backup-1700000000.zip"))
            .unwrap();
        assert_eq!(
            ok_url.as_str(),
            "https://dav.example.com/backups/antigravity-backup-1700000000.zip"
        );

        // 3. Mock PROPFIND
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let xml = r#"<d:multistatus><d:href>/b/antigravity-backup-100.zip</d:href><d:href>/b/antigravity-backup-200.zip</d:href></d:multistatus>"#;
                let resp = format!(
                    "HTTP/1.1 207 Multi-Status\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}",
                    xml.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        cfg_store
            .update(|c| {
                c.webdav.enabled = true;
                c.webdav.server_url = format!("http://{addr}");
                c.webdav.remote_dir = "/b".to_string();
                c.webdav.allowed_domains = vec!["127.0.0.1".to_string()];
            })
            .unwrap();

        let items = svc.list_webdav_backups().await.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].filename, "antigravity-backup-200.zip");
        assert_eq!(items[1].filename, "antigravity-backup-100.zip");

        let _ = fs::remove_dir_all(&root);
    }
}
