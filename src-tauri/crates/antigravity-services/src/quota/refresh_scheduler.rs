//! Orchestrates 3-channel quota refresh (`AgyCliQuotaFetcher` -> `CloudCodeHttpClient` fallback
//! -> Desktop CDP 90s live sync exemption), dual background timers (global serial + high-freq
//! current account + per-email overrides), singleflight post-OAuth/post-wakeup follow-up queue,
//! Quota History recording, and decoupled Auto-Switch + Quota Alert callbacks.
//!
//! Matches `Sources/AntigravityServices/Quota/QuotaRefreshScheduler.swift`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use antigravity_core::domain::{AutoSwitchEngine, TierNormalizer};
use antigravity_core::models::{
    Account, AgyQuotaCheck, AgyQuotaCheckError, AntigravityLaunchClient, QuotaData, QuotaErrorInfo,
};
use antigravity_core::storage::{
    AccountGroupStore, AccountStore, ConfigStore, GroupSettingsStore, QuotaHistoryStore,
};
use chrono::Utc;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Semaphore};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::auth::GoogleOAuthService;
use crate::error::{ServiceError, ServiceResult};
use crate::quota::agy_cli_fetcher::{AgyCliQuotaError, AgyCliQuotaFetcher};
use crate::quota::cloud_code_client::CloudCodeHttpClient;

/// Batch refresh counters returned by `QuotaRefreshScheduler::refresh_all_accounts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaRefreshBatchResult {
    pub refreshed_count: usize,
    pub failed_count: usize,
    pub skipped_count: usize,
}

/// Metadata accompanying an automatic switch trigger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchTriggerMetadata {
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<f64>,
    pub candidate_count: usize,
}

/// Decoupled auto-switch request dispatched to `AutoSwitchHandler`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchRequest {
    pub from_account_id: String,
    pub from_email: String,
    pub to_account_id: String,
    pub to_email: String,
    pub client: AntigravityLaunchClient,
    pub launch_after_switch: bool,
    pub trigger_type: String,
    pub trigger_source: String,
    pub meta: AutoSwitchTriggerMetadata,
}

/// Outcome returned by `AutoSwitchHandler`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchExecutionResult {
    pub succeeded: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Async resolver returning per-account proxy environment variables for quota calls.
pub type ProxyEnvResolver =
    Arc<dyn Fn(String) -> BoxFuture<'static, HashMap<String, String>> + Send + Sync>;

/// Decoupled async handler executing an automatic account switch.
pub type AutoSwitchHandler =
    Arc<dyn Fn(AutoSwitchRequest) -> BoxFuture<'static, ServiceResult<AutoSwitchExecutionResult>> + Send + Sync>;

/// Notification delivery callback `(title, body)`.
pub type NotificationHandler = Arc<dyn Fn(String, String) + Send + Sync>;

/// Account-list change notification callback.
pub type OnChangedHandler = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct SchedulerState {
    timer_cancel: Option<CancellationToken>,
    timer_task: Option<JoinHandle<()>>,
    last_global_refresh_at: Option<Instant>,
    last_current_refresh_at: Option<Instant>,
    cdp_live_sync_by_account: HashMap<String, Instant>,
    auto_switch_in_progress: bool,
    auto_switch_cooldowns: HashMap<String, Instant>, // "from->to"
    quota_alert_cooldowns: HashMap<String, Instant>, // "accountId:threshold"
    queued_follow_up_ids: HashSet<String>,
    proxy_env_resolver: Option<ProxyEnvResolver>,
    auto_switch_handler: Option<AutoSwitchHandler>,
    notification_handler: Option<NotificationHandler>,
    on_changed_handler: Option<OnChangedHandler>,
}

struct SchedulerInner {
    account_store: Arc<AccountStore>,
    config_store: Arc<ConfigStore>,
    group_settings_store: Arc<GroupSettingsStore>,
    account_group_store: Arc<AccountGroupStore>,
    quota_history_store: Arc<QuotaHistoryStore>,
    oauth_service: GoogleOAuthService,
    agy_fetcher: Arc<AgyCliQuotaFetcher>,
    cloud_code_client: CloudCodeHttpClient,
    state: Mutex<SchedulerState>,
}

/// 3-channel quota refresh scheduler (`Send + Sync`, cheaply cloneable via `Arc`).
#[derive(Clone)]
pub struct QuotaRefreshScheduler {
    inner: Arc<SchedulerInner>,
}

impl std::fmt::Debug for QuotaRefreshScheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuotaRefreshScheduler")
            .field("root_dir", &self.inner.account_store.paths().root_dir)
            .finish()
    }
}

impl QuotaRefreshScheduler {
    pub const CDP_LIVE_SYNC_TTL_SECS: u64 = 90;
    pub const LEGACY_API_CACHE_TTL_SECS: i64 = 60;
    pub const AUTO_SWITCH_NOTIFY_COOLDOWN_SECS: u64 = 600;
    pub const QUOTA_ALERT_COOLDOWN_SECS: u64 = 300;
    pub const PATROL_INTERVAL_SECS: u64 = 10;
    pub const MANUAL_BATCH_CONCURRENCY: usize = 5;

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        account_store: Arc<AccountStore>,
        config_store: Arc<ConfigStore>,
        group_settings_store: Arc<GroupSettingsStore>,
        account_group_store: Arc<AccountGroupStore>,
        quota_history_store: Arc<QuotaHistoryStore>,
        oauth_service: GoogleOAuthService,
        agy_fetcher: Arc<AgyCliQuotaFetcher>,
        cloud_code_client: CloudCodeHttpClient,
    ) -> Self {
        Self {
            inner: Arc::new(SchedulerInner {
                account_store,
                config_store,
                group_settings_store,
                account_group_store,
                quota_history_store,
                oauth_service,
                agy_fetcher,
                cloud_code_client,
                state: Mutex::new(SchedulerState::default()),
            }),
        }
    }

    /// Configure decoupled runtime callbacks (`proxy_env_resolver`, `auto_switch_handler`, `notification_handler`, `on_changed_handler`).
    pub async fn set_callbacks(
        &self,
        proxy_env_resolver: Option<ProxyEnvResolver>,
        auto_switch_handler: Option<AutoSwitchHandler>,
        notification_handler: Option<NotificationHandler>,
        on_changed_handler: Option<OnChangedHandler>,
    ) {
        let mut st = self.inner.state.lock().await;
        if let Some(cb) = proxy_env_resolver {
            st.proxy_env_resolver = Some(cb);
        }
        if let Some(cb) = auto_switch_handler {
            st.auto_switch_handler = Some(cb);
        }
        if let Some(cb) = notification_handler {
            st.notification_handler = Some(cb);
        }
        if let Some(cb) = on_changed_handler {
            st.on_changed_handler = Some(cb);
        }
    }

    /// Start the 10-second background patrol timer (replaces any existing running timer).
    pub async fn start_timers(&self) {
        self.stop_timers().await;
        let cancel = CancellationToken::new();
        let child_cancel = cancel.clone();
        let this = self.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = child_cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(Self::PATROL_INTERVAL_SECS)) => {
                        this.patrol_tick().await;
                    }
                }
            }
        });
        let mut st = self.inner.state.lock().await;
        st.timer_cancel = Some(cancel);
        st.timer_task = Some(task);
    }

    /// Stop the background patrol timer cleanly.
    pub async fn stop_timers(&self) {
        let (cancel, task) = {
            let mut st = self.inner.state.lock().await;
            (st.timer_cancel.take(), st.timer_task.take())
        };
        if let Some(c) = cancel {
            c.cancel();
        }
        if let Some(t) = task {
            t.abort();
        }
    }

    /// Channel 3: called by Desktop CDP Composer Capsule when a live snapshot arrives.
    pub async fn ingest_composer_live_snapshot(
        &self,
        email: &str,
        quota: QuotaData,
        quota_responses_fresh: bool,
    ) {
        let Ok(accounts) = self.inner.account_store.list_accounts(false) else {
            return;
        };
        let Some(mut target) = accounts
            .into_iter()
            .find(|a| a.email.eq_ignore_ascii_case(email))
        else {
            return;
        };

        let mut merged_quota = quota;
        if !TierNormalizer::is_valid_tier_string(merged_quota.subscription_tier.as_deref()) {
            merged_quota.subscription_tier = target
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier.clone());
            if merged_quota
                .tier_id
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                merged_quota.tier_id = target.quota.as_ref().and_then(|q| q.tier_id.clone());
            }
        }
        if merged_quota.credits.is_empty() {
            if let Some(old_credits) = target
                .quota
                .as_ref()
                .map(|q| &q.credits)
                .filter(|c| !c.is_empty())
            {
                merged_quota.credits = old_credits.clone();
            }
        }
        if merged_quota.project_id.is_none() {
            merged_quota.project_id = target
                .quota
                .as_ref()
                .and_then(|q| q.project_id.clone())
                .or_else(|| target.token.project_id.clone());
        }
        if !merged_quota.is_gcp_tos && target.token.is_gcp_tos {
            merged_quota.is_gcp_tos = true;
        }

        let expected_gen = target.storage_generation.clone();
        target.quota = Some(merged_quota);
        target.usage_updated_at = Some(Utc::now().timestamp());

        if let Ok(saved) = self
            .inner
            .account_store
            .save_account(&target, expected_gen.as_deref())
        {
            let _ = self.inner.quota_history_store.record(&saved, None);
            if quota_responses_fresh {
                let mut st = self.inner.state.lock().await;
                st.cdp_live_sync_by_account
                    .insert(saved.id.clone(), Instant::now());
            }
            self.emit_on_changed().await;
            self.evaluate_auto_switch_and_alert_if_current(&saved.id)
                .await;
        }
    }

    /// Returns `true` while `account_id` is within the 90-second CDP live sync exemption window.
    pub async fn is_in_cdp_live_sync_window(&self, account_id: &str) -> bool {
        self.is_in_cdp_live_sync_window_at(account_id, Instant::now())
            .await
    }

    pub async fn is_in_cdp_live_sync_window_at(&self, account_id: &str, now: Instant) -> bool {
        let st = self.inner.state.lock().await;
        let Some(&last) = st.cdp_live_sync_by_account.get(account_id) else {
            return false;
        };
        now.saturating_duration_since(last) < Duration::from_secs(Self::CDP_LIVE_SYNC_TTL_SECS)
    }

    /// Single-flight deduplicated follow-up refresh queue (used after OAuth or Wakeup).
    /// Returns `true` if newly enqueued, `false` if already in-flight.
    pub async fn enqueue_follow_up_refresh(&self, account_id: String) -> bool {
        {
            let mut st = self.inner.state.lock().await;
            if !st.queued_follow_up_ids.insert(account_id.clone()) {
                return false;
            }
        }
        let this = self.clone();
        tokio::spawn(async move {
            let _ = this.refresh_single_account(&account_id, true).await;
            let mut st = this.inner.state.lock().await;
            st.queued_follow_up_ids.remove(&account_id);
        });
        true
    }

    /// Single patrol tick executed every 10s by `start_timers()`.
    pub async fn patrol_tick(&self) {
        let cfg = self.inner.config_store.load();
        let now = Instant::now();

        // 1. Current account high-frequency timer (with per-email override & CDP 90s exemption)
        if let Some(cur_id) = self.inner.account_store.current_account_id() {
            if let Ok(cur_acc) = self.inner.account_store.load_account(&cur_id) {
                let override_min = cfg
                    .current_account_refresh_overrides
                    .get(&cur_acc.email.to_lowercase())
                    .copied();
                let effective_min = override_min.unwrap_or(cfg.current_account_refresh_minutes);
                if effective_min > 0 && !self.is_in_cdp_live_sync_window_at(&cur_id, now).await {
                    let should_run = {
                        let mut st = self.inner.state.lock().await;
                        let elapsed_ok = st
                            .last_current_refresh_at
                            .map(|last| {
                                now.saturating_duration_since(last)
                                    >= Duration::from_secs((effective_min as u64) * 60)
                            })
                            .unwrap_or(true);
                        if elapsed_ok {
                            st.last_current_refresh_at = Some(now);
                            true
                        } else {
                            false
                        }
                    };
                    if should_run {
                        let _ = self.refresh_single_account(&cur_id, false).await;
                    }
                }
            }
        }

        // 2. Global auto-refresh timer (serial concurrency = 1)
        if cfg.auto_refresh_minutes > 0 {
            let should_run_global = {
                let mut st = self.inner.state.lock().await;
                let elapsed_ok = st
                    .last_global_refresh_at
                    .map(|last| {
                        now.saturating_duration_since(last)
                            >= Duration::from_secs((cfg.auto_refresh_minutes as u64) * 60)
                    })
                    .unwrap_or(true);
                if elapsed_ok {
                    st.last_global_refresh_at = Some(now);
                    true
                } else {
                    false
                }
            };
            if should_run_global {
                let _ = self.refresh_all_accounts(false).await;
            }
        }
    }

    /// Refresh a single account across OAuth -> `AgyCliQuotaFetcher` -> `CloudCodeHttpClient` fallback.
    pub async fn refresh_single_account(
        &self,
        id: &str,
        skip_cache: bool,
    ) -> ServiceResult<Account> {
        let mut account = self.inner.account_store.load_account(id)?;
        if account.pending_oauth {
            return Ok(account);
        }
        let expected_gen = account.storage_generation.clone();
        let now_sec = Utc::now().timestamp();

        // Reuse 60s cache if not skipping
        if !skip_cache {
            if let Some(q) = account.quota.as_ref() {
                if !q.is_forbidden
                    && !q.quota_data_stale
                    && account.quota_error.is_none()
                    && now_sec - q.last_updated < Self::LEGACY_API_CACHE_TTL_SECS
                {
                    return Ok(account);
                }
            }
        }

        // Refresh OAuth token first
        match self
            .inner
            .oauth_service
            .ensure_fresh_token(&account.token)
            .await
        {
            Ok(fresh_token) => {
                account.token = fresh_token;
            }
            Err(ServiceError::InvalidGrant(msg)) => {
                account.disabled = true;
                account.disabled_reason = Some(format!("invalid_grant: {msg}"));
                account.disabled_at = Some(now_sec);
                let saved = self
                    .inner
                    .account_store
                    .save_account(&account, expected_gen.as_deref())?;
                self.emit_on_changed().await;
                self.evaluate_auto_switch_and_alert_if_current(&saved.id)
                    .await;
                return Ok(saved);
            }
            Err(err) => return Err(err),
        }

        let proxy_env = self.resolve_proxy_env(&account.id).await;
        let check_start_us = Utc::now().timestamp_micros();

        // Channel 1: agy CLI isolated
        match self.inner.agy_fetcher.fetch(&account, &proxy_env).await {
            Ok(cli_res) => {
                if let Some(renewed) = cli_res.renewed_token {
                    account.token = renewed;
                }
                if let Some(updated_project_id) = cli_res.updated_project_id {
                    account.token.project_id = Some(updated_project_id);
                }
                if let Some(updated_is_gcp_tos) = cli_res.updated_is_gcp_tos {
                    account.token.is_gcp_tos = if account.token.project_id.is_none() {
                        false
                    } else {
                        updated_is_gcp_tos
                    };
                }
                account.quota = Some(cli_res.quota);
                account.usage_updated_at = Some(now_sec);
                account.quota_error = None;
                account.agy_quota_check = Some(AgyQuotaCheck {
                    started_at: check_start_us,
                    error: None,
                    fallback_succeeded: false,
                });
                // Clear invalid_grant / subscription_required / verification_required on success (NEVER clear tos_violation!)
                if !account.is_tos_violation() {
                    account.disabled = false;
                    account.disabled_reason = None;
                    account.disabled_at = None;
                }
                let saved = self
                    .inner
                    .account_store
                    .save_account(&account, expected_gen.as_deref())?;
                let _ = self.inner.quota_history_store.record(&saved, None);
                self.emit_on_changed().await;
                self.evaluate_auto_switch_and_alert_if_current(&saved.id)
                    .await;
                Ok(saved)
            }
            Err(cli_err) => {
                let diag_err = match cli_err {
                    AgyCliQuotaError::Classified {
                        reason,
                        detail,
                        exit_code,
                        cli_path,
                    } => AgyQuotaCheckError {
                        reason,
                        detail,
                        exit_code,
                        cli: Some(cli_path),
                    },
                    other => AgyQuotaCheckError {
                        reason: "agy_unavailable".to_string(),
                        detail: other.to_string(),
                        exit_code: None,
                        cli: None,
                    },
                };

                // Channel 2: Cloud Code HTTP API fallback
                match self
                    .inner
                    .cloud_code_client
                    .fetch_quota(&account, &proxy_env)
                    .await
                {
                    Ok(http_res) => {
                        account.token.project_id = http_res.updated_project_id;
                        account.token.is_gcp_tos = http_res.updated_is_gcp_tos;
                        let is_forbidden = http_res.quota.is_forbidden;
                        account.quota = Some(http_res.quota);
                        account.usage_updated_at = Some(now_sec);
                        account.quota_error = http_res.quota_error.clone();
                        account.agy_quota_check = Some(AgyQuotaCheck {
                            started_at: check_start_us,
                            error: Some(diag_err),
                            fallback_succeeded: http_res.quota_error.is_none(),
                        });

                        if let Some(q_err) = http_res.quota_error.as_ref() {
                            let r = q_err.reason.as_deref().unwrap_or("").to_uppercase();
                            if r == "VALIDATION_REQUIRED" || q_err.validation_url.is_some() {
                                account.disabled = true;
                                account.disabled_reason =
                                    Some("verification_required".to_string());
                                account.disabled_at = Some(now_sec);
                            } else if r == "SUBSCRIPTION_REQUIRED" {
                                account.disabled = true;
                                account.disabled_reason =
                                    Some("subscription_required".to_string());
                                account.disabled_at = Some(now_sec);
                            }
                        } else if !account.is_tos_violation() {
                            account.disabled = false;
                            account.disabled_reason = None;
                            account.disabled_at = None;
                        }

                        let saved = self
                            .inner
                            .account_store
                            .save_account(&account, expected_gen.as_deref())?;
                        if !is_forbidden {
                            let _ = self.inner.quota_history_store.record(&saved, None);
                        }
                        self.emit_on_changed().await;
                        self.evaluate_auto_switch_and_alert_if_current(&saved.id)
                            .await;
                        Ok(saved)
                    }
                    Err(http_err) => {
                        account.agy_quota_check = Some(AgyQuotaCheck {
                            started_at: check_start_us,
                            error: Some(diag_err),
                            fallback_succeeded: false,
                        });
                        account.quota_error = Some(QuotaErrorInfo::new(http_err.to_string()));
                        if let Some(q) = account.quota.as_mut() {
                            q.quota_data_stale = true;
                        }
                        let saved = self
                            .inner
                            .account_store
                            .save_account(&account, expected_gen.as_deref())?;
                        self.emit_on_changed().await;
                        Ok(saved)
                    }
                }
            }
        }
    }

    /// Manual batch refresh uses bounded concurrency 5 (`skip_cache = true`);
    /// automatic refresh uses serial concurrency 1 and skips disabled / 403 / CDP-active accounts.
    pub async fn refresh_all_accounts(&self, manual: bool) -> QuotaRefreshBatchResult {
        let mut result = QuotaRefreshBatchResult::default();
        let accounts = self
            .inner
            .account_store
            .list_accounts(true)
            .unwrap_or_default();

        let mut targets: Vec<Account> = Vec::with_capacity(accounts.len());
        for acc in accounts {
            if acc.pending_oauth {
                result.skipped_count += 1;
                continue;
            }
            if !manual {
                if acc.disabled {
                    result.skipped_count += 1;
                    continue;
                }
                if acc
                    .quota
                    .as_ref()
                    .is_some_and(|q| q.is_forbidden && q.queried_with_agy != Some(true))
                {
                    result.skipped_count += 1;
                    continue;
                }
                if self.is_in_cdp_live_sync_window(&acc.id).await {
                    result.skipped_count += 1;
                    continue;
                }
            }
            targets.push(acc);
        }

        if !manual {
            // Serial concurrency = 1
            for acc in targets {
                match self.refresh_single_account(&acc.id, false).await {
                    Ok(_) => result.refreshed_count += 1,
                    Err(_) => result.failed_count += 1,
                }
            }
            return result;
        }

        // Manual batch: bounded concurrency = 5
        let sem = Arc::new(Semaphore::new(Self::MANUAL_BATCH_CONCURRENCY));
        let mut handles = Vec::with_capacity(targets.len());
        for acc in targets {
            let sem_clone = Arc::clone(&sem);
            let this = self.clone();
            let id = acc.id;
            handles.push(tokio::spawn(async move {
                let Ok(_permit) = sem_clone.acquire_owned().await else {
                    return false;
                };
                this.refresh_single_account(&id, true).await.is_ok()
            }));
        }

        for handle in handles {
            match handle.await {
                Ok(true) => result.refreshed_count += 1,
                _ => result.failed_count += 1,
            }
        }
        result
    }

    /// Evaluate Auto-Switch and Quota Alert rules if `account_id` is currently active.
    pub async fn evaluate_auto_switch_and_alert_if_current(&self, account_id: &str) {
        if self.inner.account_store.current_account_id().as_deref() != Some(account_id) {
            return;
        }
        {
            let st = self.inner.state.lock().await;
            if st.auto_switch_in_progress {
                return;
            }
        }

        let cfg = self.inner.config_store.load();
        let Ok(all_accounts) = self.inner.account_store.list_accounts(true) else {
            return;
        };
        let Some(current) = all_accounts.iter().find(|a| a.id == account_id) else {
            return;
        };

        let group_settings = self.inner.group_settings_store.load();
        let account_groups = self
            .inner
            .account_group_store
            .load_default()
            .map(|(_, g)| g)
            .unwrap_or_default();

        if cfg.auto_switch.enabled {
            let decision = AutoSwitchEngine::evaluate_now(
                current,
                &all_accounts,
                &cfg.auto_switch,
                &group_settings,
                &account_groups,
                &HashSet::new(),
            );
            if decision.should_switch {
                if let Some(candidate) = decision.candidate_account {
                    let handler = {
                        let mut st = self.inner.state.lock().await;
                        if st.auto_switch_in_progress {
                            return;
                        }
                        let h = st.auto_switch_handler.clone();
                        if h.is_some() {
                            st.auto_switch_in_progress = true;
                        }
                        h
                    };

                    if let Some(handler) = handler {
                        let req = AutoSwitchRequest {
                            from_account_id: current.id.clone(),
                            from_email: current.email.clone(),
                            to_account_id: candidate.id.clone(),
                            to_email: candidate.email.clone(),
                            client: cfg.last_launch_client,
                            launch_after_switch: cfg.launch_on_switch,
                            trigger_type: "auto".to_string(),
                            trigger_source: "auto_switch".to_string(),
                            meta: AutoSwitchTriggerMetadata {
                                reason: decision
                                    .trigger_reason
                                    .clone()
                                    .unwrap_or_else(|| "threshold".to_string()),
                                threshold: decision.effective_threshold,
                                hit_group: decision.hit_group_id.clone(),
                                credits: decision.current_credits,
                                candidate_count: decision.eligible_candidate_count,
                            },
                        };

                        let switch_res = handler(req).await;
                        {
                            let mut st = self.inner.state.lock().await;
                            st.auto_switch_in_progress = false;
                        }

                        if let Ok(exec_res) = switch_res {
                            if exec_res.succeeded {
                                let pair_key = format!("{}->{}", current.id, candidate.id);
                                let needs_restart_notice = !exec_res.warnings.is_empty();
                                let should_notify = {
                                    let mut st = self.inner.state.lock().await;
                                    let now = Instant::now();
                                    let cooldown_elapsed = st
                                        .auto_switch_cooldowns
                                        .get(&pair_key)
                                        .map(|&last| {
                                            now.saturating_duration_since(last)
                                                >= Duration::from_secs(
                                                    Self::AUTO_SWITCH_NOTIFY_COOLDOWN_SECS,
                                                )
                                        })
                                        .unwrap_or(true);
                                    if needs_restart_notice || cooldown_elapsed {
                                        st.auto_switch_cooldowns.insert(pair_key, now);
                                        true
                                    } else {
                                        false
                                    }
                                };
                                if should_notify {
                                    self.emit_notification(
                                        "已自动切换 Antigravity 账号".to_string(),
                                        format!(
                                            "从 {} 切换至 {}（原因：{}）",
                                            current.email,
                                            candidate.email,
                                            decision.trigger_reason.as_deref().unwrap_or("低配额")
                                        ),
                                    )
                                    .await;
                                }
                                return;
                            }
                        }
                    }
                }
            }
        }

        // Fallback: Quota Alert evaluation (300s cooldown per accountId:threshold)
        if cfg.quota_alert_enabled {
            let alert = AutoSwitchEngine::evaluate_quota_alert_now(
                current,
                &all_accounts,
                cfg.quota_alert_threshold,
            );
            let key = format!("{}:{}", current.id, cfg.quota_alert_threshold);
            if alert.should_alert {
                let should_notify = {
                    let mut st = self.inner.state.lock().await;
                    let now = Instant::now();
                    let cooldown_elapsed = st
                        .quota_alert_cooldowns
                        .get(&key)
                        .map(|&last| {
                            now.saturating_duration_since(last)
                                >= Duration::from_secs(Self::QUOTA_ALERT_COOLDOWN_SECS)
                        })
                        .unwrap_or(true);
                    if cooldown_elapsed {
                        st.quota_alert_cooldowns.insert(key, now);
                        true
                    } else {
                        false
                    }
                };
                if should_notify {
                    let low_text = alert
                        .low_models
                        .iter()
                        .take(3)
                        .map(|m| format!("{} {}%", m.name, m.percentage))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let rec_text = alert
                        .recommended_account
                        .as_ref()
                        .map(|a| format!("，建议切换至 {}", a.email))
                        .unwrap_or_default();
                    self.emit_notification(
                        "Antigravity 低配额预警".to_string(),
                        format!("{}: {low_text}{rec_text}", current.email),
                    )
                    .await;
                }
            } else {
                let mut st = self.inner.state.lock().await;
                st.quota_alert_cooldowns.remove(&key);
            }
        }
    }

    async fn resolve_proxy_env(&self, account_id: &str) -> HashMap<String, String> {
        let resolver = {
            let st = self.inner.state.lock().await;
            st.proxy_env_resolver.clone()
        };
        match resolver {
            Some(cb) => cb(account_id.to_string()).await,
            None => HashMap::new(),
        }
    }

    async fn emit_on_changed(&self) {
        let cb = {
            let st = self.inner.state.lock().await;
            st.on_changed_handler.clone()
        };
        if let Some(f) = cb {
            f();
        }
    }

    async fn emit_notification(&self, title: String, body: String) {
        let cb = {
            let st = self.inner.state.lock().await;
            st.notification_handler.clone()
        };
        if let Some(f) = cb {
            f(title, body);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::{CreditInfo, ModelQuota, QuotaSummaryGroup, QuotaSummaryWindow};
    use antigravity_core::paths::DataPaths;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    struct TestFixture {
        dir: std::path::PathBuf,
        account_store: Arc<AccountStore>,
        config_store: Arc<ConfigStore>,
        scheduler: QuotaRefreshScheduler,
    }

    impl Drop for TestFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn make_fixture(cloud_base_url: Option<String>) -> TestFixture {
        let dir = std::env::temp_dir().join(format!("agv-qsched-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        paths.ensure_directories_exist().unwrap();
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        // Point agy CLI path to nonexistent file so tests exercise Channel 2 cleanly without running host `agy`
        let _ = config_store.update(|c| {
            c.antigravity_cli_path = dir.join("missing-agy").to_string_lossy().into_owned();
        });
        let group_settings_store = Arc::new(GroupSettingsStore::new(paths.clone()));
        let account_group_store = Arc::new(AccountGroupStore::new(&paths).unwrap());
        let quota_history_store = Arc::new(QuotaHistoryStore::new(&paths).unwrap());
        let oauth_service = GoogleOAuthService::new();
        let mut cloud_client = CloudCodeHttpClient::new()
            .with_delays(Duration::from_millis(5), Duration::from_millis(5));
        if let Some(url) = cloud_base_url {
            cloud_client = cloud_client.with_base_url_override(url);
        }
        let agy_fetcher = Arc::new(
            AgyCliQuotaFetcher::new(paths, Arc::clone(&config_store), cloud_client.clone())
                .with_agy_path_override(None),
        );
        let scheduler = QuotaRefreshScheduler::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            group_settings_store,
            account_group_store,
            quota_history_store,
            oauth_service,
            agy_fetcher,
            cloud_client,
        );
        TestFixture {
            dir,
            account_store,
            config_store,
            scheduler,
        }
    }

    #[test]
    fn types_are_send_sync() {
        assert_send_sync::<QuotaRefreshScheduler>();
        assert_send_sync::<QuotaRefreshBatchResult>();
        assert_send_sync::<AutoSwitchRequest>();
        assert_send_sync::<AutoSwitchExecutionResult>();
    }

    #[tokio::test]
    async fn cdp_90s_live_sync_ttl_gating_and_metadata_preservation() {
        let fx = make_fixture(None);

        let mut acc = Account::new("cdp@example.com");
        acc.token.project_id = Some("proj-cdp".to_string());
        acc.token.is_gcp_tos = true;
        acc.quota = Some(QuotaData {
            subscription_tier: Some("g1-pro-tier".to_string()),
            tier_id: Some("g1-pro-tier".to_string()),
            credits: vec![CreditInfo {
                credit_type: "AI_CREDITS".to_string(),
                credit_amount: Some("300".to_string()),
                minimum_credit_amount_for_usage: None,
            }],
            ..Default::default()
        });
        let saved = fx.account_store.upsert_account(acc, false).unwrap();

        let changed_hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&changed_hits);
        fx.scheduler
            .set_callbacks(
                None,
                None,
                None,
                Some(Arc::new(move || {
                    hits_bg.fetch_add(1, Ordering::SeqCst);
                })),
            )
            .await;

        assert!(!fx.scheduler.is_in_cdp_live_sync_window(&saved.id).await);

        let live_quota = QuotaData {
            models: vec![ModelQuota::new(
                "gemini-3.1-pro-high",
                None,
                88,
                "2026-12-20T00:00:00Z",
                None,
            )],
            ..Default::default()
        };
        // Non-fresh snapshot updates quota & preserves tier/credits, but does NOT open 90s TTL
        fx.scheduler
            .ingest_composer_live_snapshot("CDP@example.com", live_quota.clone(), false)
            .await;
        assert!(!fx.scheduler.is_in_cdp_live_sync_window(&saved.id).await);

        let after = fx.account_store.load_account(&saved.id).unwrap();
        let q = after.quota.expect("quota saved");
        assert_eq!(q.subscription_tier.as_deref(), Some("g1-pro-tier"));
        assert_eq!(q.credits.len(), 1);
        assert_eq!(q.project_id.as_deref(), Some("proj-cdp"));
        assert!(q.is_gcp_tos);
        assert_eq!(changed_hits.load(Ordering::SeqCst), 1);

        // Fresh snapshot opens 90s CDP live sync window
        fx.scheduler
            .ingest_composer_live_snapshot("cdp@example.com", live_quota, true)
            .await;
        let now = Instant::now();
        assert!(fx.scheduler.is_in_cdp_live_sync_window_at(&saved.id, now).await);
        assert!(
            fx.scheduler
                .is_in_cdp_live_sync_window_at(&saved.id, now + Duration::from_secs(89))
                .await
        );
        assert!(
            !fx.scheduler
                .is_in_cdp_live_sync_window_at(&saved.id, now + Duration::from_secs(91))
                .await
        );

        // Automatic batch refresh must skip accounts inside the 90s CDP live window
        let batch = fx.scheduler.refresh_all_accounts(false).await;
        assert_eq!(batch.skipped_count, 1);
        assert_eq!(batch.refreshed_count, 0);
    }

    #[tokio::test]
    async fn refresh_preserves_tos_violation_and_triggers_auto_switch_with_cooldown() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.contains("loadCodeAssist") {
                    r#"{"cloudaicompanionProject":"proj-1","currentTier":{"id":"g1-pro-tier","usesGcpTos":false}}"#
                } else if req.contains("fetchAvailableModels") {
                    r#"{"models":{"gemini-3.1-pro-high":{"displayName":"Gemini Pro","quotaInfo":{"remainingFraction":0.02,"resetTime":"2030-01-01T00:00:00Z"}}}}"#
                } else {
                    r#"{"groups":[{"name":"Gemini","buckets":[{"id":"gemini-5h","window":"5h","remaining_fraction":0.02,"reset_time":"2030-01-01T00:00:00Z"}]}]}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let fx = make_fixture(Some(format!("http://{addr}")));
        let now_sec = Utc::now().timestamp();

        // 1. Account with tos_violation must NEVER have disabled cleared after successful refresh
        let mut tos_acc = Account::new("tos@example.com");
        tos_acc.disabled = true;
        tos_acc.disabled_reason = Some("tos_violation: banned".to_string());
        tos_acc.token.access_token = "ya29.valid".to_string();
        tos_acc.token.refresh_token = "1//rt".to_string();
        tos_acc.token.expiry_timestamp = now_sec + 3600;
        let tos_saved = fx.account_store.upsert_account(tos_acc, false).unwrap();

        let refreshed_tos = fx
            .scheduler
            .refresh_single_account(&tos_saved.id, true)
            .await
            .unwrap();
        assert!(refreshed_tos.disabled);
        assert!(refreshed_tos.is_tos_violation());

        // 2. Auto-switch callback & 600s notification cooldown
        let mut cur = Account::new("cur@example.com");
        cur.token.access_token = "ya29.cur".to_string();
        cur.token.refresh_token = "1//rt-cur".to_string();
        cur.token.expiry_timestamp = now_sec + 3600;
        let cur_saved = fx.account_store.upsert_account(cur, false).unwrap();

        let mut cand = Account::new("cand@example.com");
        cand.token.access_token = "ya29.cand".to_string();
        cand.token.refresh_token = "1//rt-cand".to_string();
        cand.token.expiry_timestamp = now_sec + 3600;
        cand.quota = Some(QuotaData {
            models: vec![ModelQuota::new(
                "gemini-3.1-pro-high",
                None,
                90,
                "2030-01-01T00:00:00Z",
                None,
            )],
            quota_summary_groups: Some(vec![QuotaSummaryGroup {
                id: "gemini".to_string(),
                name: "Gemini".to_string(),
                models: Vec::new(),
                windows: vec![QuotaSummaryWindow::new(
                    "gemini:5h",
                    "5h",
                    90,
                    "2030-01-01T00:00:00Z",
                    None,
                )],
            }]),
            ..Default::default()
        });
        let _cand_saved = fx.account_store.upsert_account(cand, false).unwrap();
        fx.account_store
            .set_current_account(Some(&cur_saved.id))
            .unwrap();
        fx.config_store
            .update(|c| {
                c.auto_switch.enabled = true;
                c.auto_switch.threshold = 5;
            })
            .unwrap();

        let switch_calls = Arc::new(AtomicUsize::new(0));
        let notify_calls = Arc::new(AtomicUsize::new(0));
        let sc = Arc::clone(&switch_calls);
        let nc = Arc::clone(&notify_calls);
        fx.scheduler
            .set_callbacks(
                None,
                Some(Arc::new(move |req: AutoSwitchRequest| {
                    let sc = Arc::clone(&sc);
                    Box::pin(async move {
                        assert_eq!(req.to_email, "cand@example.com");
                        sc.fetch_add(1, Ordering::SeqCst);
                        Ok(AutoSwitchExecutionResult {
                            succeeded: true,
                            warnings: Vec::new(),
                        })
                    })
                })),
                Some(Arc::new(move |_title, _body| {
                    nc.fetch_add(1, Ordering::SeqCst);
                })),
                None,
            )
            .await;

        let _ = fx
            .scheduler
            .refresh_single_account(&cur_saved.id, true)
            .await
            .unwrap();
        assert_eq!(switch_calls.load(Ordering::SeqCst), 1);
        assert_eq!(notify_calls.load(Ordering::SeqCst), 1);

        // Second evaluation within 600s cooldown still runs switch handler (since current wasn't mutated by mock),
        // but suppresses duplicate notification!
        fx.scheduler
            .evaluate_auto_switch_and_alert_if_current(&cur_saved.id)
            .await;
        assert_eq!(switch_calls.load(Ordering::SeqCst), 2);
        assert_eq!(notify_calls.load(Ordering::SeqCst), 1);

        // 3. Singleflight enqueue_follow_up_refresh deduplication
        let first_enq = fx
            .scheduler
            .enqueue_follow_up_refresh(cur_saved.id.clone())
            .await;
        let dup_enq = fx
            .scheduler
            .enqueue_follow_up_refresh(cur_saved.id.clone())
            .await;
        assert!(first_enq);
        assert!(!dup_enq);

        server.abort();
    }
}
