//! Standard 5-field Crontab matcher (`SimpleCronMatcher`), 30s background wakeup scheduler,
//! confirmation timeout handling (`skipped_timeout`), SQLite transactional anti-reentry `claim`,
//! and concurrency-3 batch verification (`WakeupSchedulerAndVerificationService`).
//!
//! Matches `Sources/AntigravityServices/Wakeup/WakeupSchedulerAndVerification.swift`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use antigravity_core::domain::QuotaProjection;
use antigravity_core::models::{
    AccountVerificationResult, QuotaErrorInfo, VerificationBatchRecord, VerificationStatus,
    WakeupHistoryRecord, WakeupTaskRule, WakeupTransportMode, WakeupTriggerKind,
};
use antigravity_core::storage::{AccountStore, ConfigStore, WakeupAndHistoryStore};
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Utc};
use tokio::sync::{Mutex, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::auth::GoogleOAuthService;
use crate::error::ServiceResult;
use crate::quota::{OnChangedHandler, ProxyEnvResolver, QuotaRefreshScheduler};
use crate::wakeup::{WakeupErrorClassifier, WakeupTransportCoordinator};

/// Progress callback invoked as each account finishes verification: `(result, completed, total)`.
pub type VerificationProgressHandler =
    Arc<dyn Fn(AccountVerificationResult, usize, usize) + Send + Sync>;

/// Standard 5-field Crontab parser & matcher (`min hour dom month dow`, supporting `* , - /`, `0/7` Sunday).
pub struct SimpleCronMatcher;

impl SimpleCronMatcher {
    pub fn validate(expression: &str) -> bool {
        Self::parse(expression).is_some()
    }

    pub fn matches_now(expression: &str) -> bool {
        Self::matches_datetime(expression, Local::now())
    }

    pub fn matches_datetime<Tz: TimeZone>(expression: &str, dt: DateTime<Tz>) -> bool {
        let Some(fields) = Self::parse(expression) else {
            return false;
        };
        let min = dt.minute() as i32;
        let hour = dt.hour() as i32;
        let dom = dt.day() as i32;
        let month = dt.month() as i32;
        // 0 = Sun .. 6 = Sat (7 also Sun in cron)
        let cron_dow = dt.weekday().num_days_from_sunday() as i32;

        fields[0].contains(&min)
            && fields[1].contains(&hour)
            && fields[2].contains(&dom)
            && fields[3].contains(&month)
            && (fields[4].contains(&cron_dow) || (cron_dow == 0 && fields[4].contains(&7)))
    }

    fn parse(expr: &str) -> Option<[HashSet<i32>; 5]> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        if parts.len() != 5 {
            return None;
        }
        const RANGES: [(i32, i32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];
        let mut out: Vec<HashSet<i32>> = Vec::with_capacity(5);
        for (part, (min_val, max_val)) in parts.into_iter().zip(RANGES) {
            let set = Self::parse_field(part, min_val, max_val)?;
            if set.is_empty() {
                return None;
            }
            out.push(set);
        }
        out.try_into().ok()
    }

    fn parse_field(field: &str, min_val: i32, max_val: i32) -> Option<HashSet<i32>> {
        let mut result = HashSet::new();
        for token in field.split(',') {
            if token.is_empty() {
                return None;
            }
            let step_parts: Vec<&str> = token.split('/').collect();
            if step_parts.len() > 2 {
                return None;
            }
            let step: i32 = if step_parts.len() == 2 {
                step_parts[1].parse::<i32>().ok()?
            } else {
                1
            };
            if step <= 0 {
                return None;
            }
            let base = step_parts[0];

            if base == "*" {
                let mut v = min_val;
                while v <= max_val {
                    result.insert(v);
                    v += step;
                }
            } else if base.contains('-') {
                let bounds: Vec<&str> = base.split('-').collect();
                if bounds.len() != 2 {
                    return None;
                }
                let a = bounds[0].parse::<i32>().ok()?;
                let b = bounds[1].parse::<i32>().ok()?;
                if a < min_val || b > max_val || a > b {
                    return None;
                }
                let mut v = a;
                while v <= b {
                    result.insert(v);
                    v += step;
                }
            } else if let Ok(single) = base.parse::<i32>() {
                if single < min_val || single > max_val {
                    return None;
                }
                result.insert(single);
            } else {
                return None;
            }
        }
        Some(result)
    }
}

struct PendingConfirmation {
    rule: WakeupTaskRule,
    expires_at: DateTime<Utc>,
}

struct WakeupSchedulerState {
    cancel: Option<CancellationToken>,
    patrol_task: Option<JoinHandle<()>>,
    startup_at: DateTime<Utc>,
    executed_startup_tasks: HashSet<String>,
    pending_confirmations: HashMap<String, PendingConfirmation>,
    startup_alerts: Vec<String>,
    proxy_env_resolver: Option<ProxyEnvResolver>,
    on_accounts_changed: Option<OnChangedHandler>,
}

impl Default for WakeupSchedulerState {
    fn default() -> Self {
        Self {
            cancel: None,
            patrol_task: None,
            startup_at: Utc::now(),
            executed_startup_tasks: HashSet::new(),
            pending_confirmations: HashMap::new(),
            startup_alerts: Vec::new(),
            proxy_env_resolver: None,
            on_accounts_changed: None,
        }
    }
}

struct WakeupSchedulerInner {
    account_store: Arc<AccountStore>,
    config_store: Arc<ConfigStore>,
    wakeup_store: Arc<WakeupAndHistoryStore>,
    oauth_service: GoogleOAuthService,
    transport: WakeupTransportCoordinator,
    quota_scheduler: QuotaRefreshScheduler,
    state: Mutex<WakeupSchedulerState>,
}

/// 30s background wakeup scheduler + concurrency-3 batch verification engine (`Send + Sync`, cloneable).
#[derive(Clone)]
pub struct WakeupSchedulerAndVerificationService {
    inner: Arc<WakeupSchedulerInner>,
}

impl std::fmt::Debug for WakeupSchedulerAndVerificationService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WakeupSchedulerAndVerificationService")
            .field("root_dir", &self.inner.account_store.paths().root_dir)
            .finish()
    }
}

impl WakeupSchedulerAndVerificationService {
    pub const MAX_VERIFICATION_CONCURRENCY: usize = 3;
    pub const PATROL_INTERVAL_SECS: u64 = 30;
    pub const DEFAULT_MODEL: &'static str = "gemini-3.8-flash";

    pub fn new(
        account_store: Arc<AccountStore>,
        config_store: Arc<ConfigStore>,
        wakeup_store: Arc<WakeupAndHistoryStore>,
        oauth_service: GoogleOAuthService,
        transport: WakeupTransportCoordinator,
        quota_scheduler: QuotaRefreshScheduler,
    ) -> Self {
        Self {
            inner: Arc::new(WakeupSchedulerInner {
                account_store,
                config_store,
                wakeup_store,
                oauth_service,
                transport,
                quota_scheduler,
                state: Mutex::new(WakeupSchedulerState::default()),
            }),
        }
    }

    pub async fn set_callbacks(
        &self,
        proxy_env_resolver: Option<ProxyEnvResolver>,
        on_changed: Option<OnChangedHandler>,
    ) {
        let mut st = self.inner.state.lock().await;
        if let Some(cb) = proxy_env_resolver {
            st.proxy_env_resolver = Some(cb);
        }
        if let Some(cb) = on_changed {
            st.on_accounts_changed = Some(cb);
        }
    }

    /// Start the 30-second background patrol loop (replaces any existing running loop).
    pub async fn start(&self) {
        self.stop().await;
        let cancel = CancellationToken::new();
        let child_cancel = cancel.clone();
        let this = self.clone();

        {
            let mut st = self.inner.state.lock().await;
            st.startup_at = Utc::now();
            st.cancel = Some(cancel);
            st.patrol_task = Some(tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = child_cancel.cancelled() => break,
                        _ = tokio::time::sleep(Duration::from_secs(Self::PATROL_INTERVAL_SECS)) => {
                            this.patrol_once().await;
                        }
                    }
                }
            }));
        }
    }

    /// Stop the 30-second background patrol loop cleanly.
    pub async fn stop(&self) {
        let (cancel, task) = {
            let mut st = self.inner.state.lock().await;
            (st.cancel.take(), st.patrol_task.take())
        };
        if let Some(c) = cancel {
            c.cancel();
        }
        if let Some(t) = task {
            t.abort();
        }
    }

    pub async fn consume_startup_alerts(&self) -> Vec<String> {
        let mut st = self.inner.state.lock().await;
        std::mem::take(&mut st.startup_alerts)
    }

    pub async fn list_pending_confirmations(&self) -> Vec<WakeupTaskRule> {
        let st = self.inner.state.lock().await;
        st.pending_confirmations
            .values()
            .map(|p| p.rule.clone())
            .collect()
    }

    pub async fn confirm_pending_task(&self, task_id: &str) {
        let item = {
            let mut st = self.inner.state.lock().await;
            st.pending_confirmations.remove(task_id)
        };
        if let Some(pending) = item {
            self.execute_rule(&pending.rule).await;
        }
    }

    pub async fn run_task_now(&self, rule: &WakeupTaskRule) {
        self.execute_rule(rule).await;
    }

    /// Execute one patrol cycle using the current local clock.
    pub async fn patrol_once(&self) {
        self.patrol_at(Local::now()).await;
    }

    /// Deterministic patrol cycle accepting an explicit local timestamp (also used by unit tests).
    pub async fn patrol_at(&self, now_local: DateTime<Local>) {
        let now_utc: DateTime<Utc> = now_local.with_timezone(&Utc);
        let now_sec = now_utc.timestamp();

        // 1. Expire unconfirmed pending tasks -> skipped_timeout
        let expired_rules: Vec<WakeupTaskRule> = {
            let mut st = self.inner.state.lock().await;
            let expired_ids: Vec<String> = st
                .pending_confirmations
                .iter()
                .filter(|(_, item)| now_utc >= item.expires_at)
                .map(|(id, _)| id.clone())
                .collect();
            let mut out = Vec::with_capacity(expired_ids.len());
            for id in expired_ids {
                if let Some(item) = st.pending_confirmations.remove(&id) {
                    out.push(item.rule);
                }
            }
            out
        };

        let mode = self.active_transport_mode();
        for rule in expired_rules {
            let default_model = rule
                .models
                .first()
                .cloned()
                .unwrap_or_else(|| Self::DEFAULT_MODEL.to_string());
            for acc_id in &rule.account_ids {
                let email = self
                    .inner
                    .account_store
                    .load_account(acc_id)
                    .map(|a| a.email)
                    .unwrap_or_else(|_| acc_id.clone());
                let _ = self
                    .inner
                    .wakeup_store
                    .append_wakeup_history(WakeupHistoryRecord {
                        id: Uuid::new_v4().to_string(),
                        task_id: Some(rule.id.clone()),
                        task_name: rule.name.clone(),
                        account_id: acc_id.clone(),
                        email,
                        model: default_model.clone(),
                        transport: mode,
                        status: "skipped_timeout".to_string(),
                        reply_preview: None,
                        error_message: Some("确认超时，已跳过执行".to_string()),
                        duration_ms: 0,
                        timestamp: now_sec,
                    });
            }
        }

        // 2. Evaluate enabled rules with SQLite transactional anti-reentry `claim`
        let doc = self.inner.wakeup_store.load_rules();
        for rule in doc.tasks.into_iter().filter(|r| r.enabled) {
            if !self.should_trigger(&rule, now_local).await {
                continue;
            }
            let claimed = self
                .inner
                .wakeup_store
                .claim(
                    &rule.id,
                    now_sec,
                    WakeupAndHistoryStore::DEFAULT_MIN_CLAIM_GAP_SECONDS,
                )
                .unwrap_or(false);
            if !claimed {
                continue;
            }

            if rule.require_confirmation {
                let timeout_secs = i64::from(rule.confirmation_timeout_minutes.clamp(1, 60)) * 60;
                let expires_at = now_utc + chrono::Duration::seconds(timeout_secs);
                let mut st = self.inner.state.lock().await;
                st.pending_confirmations.insert(
                    rule.id.clone(),
                    PendingConfirmation { rule, expires_at },
                );
                continue;
            }
            self.execute_rule(&rule).await;
        }
    }

    /// Evaluate whether `rule` should trigger at `now_local` across all 5 trigger kinds.
    pub async fn should_trigger(&self, rule: &WakeupTaskRule, now_local: DateTime<Local>) -> bool {
        let now_utc: DateTime<Utc> = now_local.with_timezone(&Utc);
        let now_sec = now_utc.timestamp();
        let hour = now_local.hour() as i32;
        let minute = now_local.minute() as i32;
        let runtime = self.inner.wakeup_store.load_runtime_state(&rule.id);

        match rule.trigger_kind {
            WakeupTriggerKind::FixedTime => {
                if hour != rule.fixed_hour || minute != rule.fixed_minute {
                    return false;
                }
                if !rule.weekdays.is_empty() {
                    // ISO 1=Mon..7=Sun
                    let iso_day = now_local.weekday().number_from_monday() as i32;
                    if !rule.weekdays.contains(&iso_day) {
                        return false;
                    }
                }
                if let Some(last) = runtime.and_then(|r| r.last_run_at) {
                    if now_sec - last < 90 {
                        return false;
                    }
                }
                true
            }

            WakeupTriggerKind::Interval => {
                if let (Some(s), Some(e)) = (rule.window_start_hour, rule.window_end_hour) {
                    let in_window = if s <= e {
                        hour >= s && hour <= e
                    } else {
                        hour >= s || hour <= e
                    };
                    if !in_window {
                        return false;
                    }
                }
                let gap = i64::from(rule.interval_hours.max(1)) * 3600;
                if let Some(last) = runtime.and_then(|r| r.last_run_at) {
                    if now_sec - last < gap {
                        return false;
                    }
                }
                true
            }

            WakeupTriggerKind::Crontab => {
                let Some(expr) = rule.cron_expression.as_deref() else {
                    return false;
                };
                if !SimpleCronMatcher::matches_datetime(expr, now_local) {
                    return false;
                }
                if let Some(last) = runtime.and_then(|r| r.last_run_at) {
                    if now_sec - last < 90 {
                        return false;
                    }
                }
                true
            }

            WakeupTriggerKind::WakeOnReset => {
                let cooldown = i64::from(rule.reset_cooldown_minutes.max(10)) * 60;
                if let Some(last) = runtime.and_then(|r| r.last_run_at) {
                    if now_sec - last < cooldown {
                        return false;
                    }
                }
                // Check if any target account has reset to 100% (with 2m safety margin)
                let now_ms = now_utc.timestamp_millis();
                for acc_id in &rule.account_ids {
                    let Ok(acc) = self.inner.account_store.load_account(acc_id) else {
                        continue;
                    };
                    let Some(raw_q) = acc.quota.as_ref() else {
                        continue;
                    };
                    let projected = QuotaProjection::effective_at(raw_q, now_ms - 120_000);
                    if rule.weekly_reset_only {
                        let hit = projected
                            .quota_summary_groups
                            .as_deref()
                            .unwrap_or(&[])
                            .iter()
                            .flat_map(|g| g.windows.iter())
                            .filter(|w| w.period.to_ascii_lowercase().contains("week"))
                            .any(|w| w.percentage >= 100);
                        if hit {
                            return true;
                        }
                    } else if projected.models.iter().any(|m| m.percentage >= 100) {
                        return true;
                    }
                }
                if let (Some(fh), Some(fm)) = (rule.fallback_hour, rule.fallback_minute) {
                    if hour == fh && minute == fm {
                        return true;
                    }
                }
                false
            }

            WakeupTriggerKind::Startup => {
                let mut st = self.inner.state.lock().await;
                if st.executed_startup_tasks.contains(&rule.id) {
                    return false;
                }
                let elapsed_min = (now_utc - st.startup_at).num_minutes();
                if elapsed_min < i64::from(rule.startup_delay_minutes) {
                    return false;
                }
                st.executed_startup_tasks.insert(rule.id.clone());
                true
            }
        }
    }

    async fn execute_rule(&self, rule: &WakeupTaskRule) {
        let mode = self.active_transport_mode();
        let models: Vec<String> = if rule.models.is_empty() {
            vec![Self::DEFAULT_MODEL.to_string()]
        } else {
            rule.models.clone()
        };
        let prompt = if rule.prompt.is_empty() {
            "hi"
        } else {
            rule.prompt.as_str()
        };

        for acc_id in &rule.account_ids {
            let Ok(mut acc) = self.inner.account_store.load_account(acc_id) else {
                continue;
            };
            if acc.pending_oauth {
                continue;
            }
            let proxy_env = self.resolve_proxy_env(&acc.id).await;
            if let Ok(fresh) = self.inner.oauth_service.ensure_fresh_token(&acc.token).await {
                acc.token = fresh;
            }

            for model in &models {
                let t0 = Instant::now();
                match self
                    .inner
                    .transport
                    .execute(
                        &acc,
                        model,
                        prompt,
                        rule.max_output_tokens,
                        mode,
                        &proxy_env,
                    )
                    .await
                {
                    Ok(res) => {
                        // Wakeup success clears ALL disabled states (including tos_violation) & quotaError
                        let expected_gen = acc.storage_generation.clone();
                        acc.disabled = false;
                        acc.disabled_reason = None;
                        acc.disabled_at = None;
                        acc.quota_error = None;
                        if let Ok(saved) = self
                            .inner
                            .account_store
                            .save_account(&acc, expected_gen.as_deref())
                        {
                            acc = saved;
                        }
                        let _ = self
                            .inner
                            .quota_scheduler
                            .enqueue_follow_up_refresh(acc.id.clone())
                            .await;
                        self.emit_on_changed().await;

                        let preview: String = res.reply_text.chars().take(200).collect();
                        let _ =
                            self.inner
                                .wakeup_store
                                .append_wakeup_history(WakeupHistoryRecord {
                                    id: Uuid::new_v4().to_string(),
                                    task_id: Some(rule.id.clone()),
                                    task_name: rule.name.clone(),
                                    account_id: acc.id.clone(),
                                    email: acc.email.clone(),
                                    model: model.clone(),
                                    transport: res.transport,
                                    status: "success".to_string(),
                                    reply_preview: Some(preview),
                                    error_message: None,
                                    duration_ms: res.duration_ms,
                                    timestamp: Utc::now().timestamp(),
                                });
                    }
                    Err(err) => {
                        let dur = t0.elapsed().as_millis() as i64;
                        let err_str = err.to_string();
                        {
                            let mut st = self.inner.state.lock().await;
                            st.startup_alerts.push(format!(
                                "唤醒任务「{}」({}) 失败: {err_str}",
                                rule.name, acc.email
                            ));
                        }
                        let _ =
                            self.inner
                                .wakeup_store
                                .append_wakeup_history(WakeupHistoryRecord {
                                    id: Uuid::new_v4().to_string(),
                                    task_id: Some(rule.id.clone()),
                                    task_name: rule.name.clone(),
                                    account_id: acc.id.clone(),
                                    email: acc.email.clone(),
                                    model: model.clone(),
                                    transport: mode,
                                    status: "failed".to_string(),
                                    reply_preview: None,
                                    error_message: Some(err_str),
                                    duration_ms: dur,
                                    timestamp: Utc::now().timestamp(),
                                });
                    }
                }
            }
        }

        let _ = self
            .inner
            .wakeup_store
            .finish(&rule.id, Utc::now().timestamp(), None);
    }

    // MARK: - Batch Wakeup Verification (concurrency 3, 6 states, 100-batch history in wakeup_verification_state.json)

    pub async fn run_batch_verification(
        &self,
        account_ids: Vec<String>,
        model: Option<String>,
        on_progress: Option<VerificationProgressHandler>,
    ) -> ServiceResult<VerificationBatchRecord> {
        let started_at = Utc::now().timestamp();
        let effective_model = model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| Self::DEFAULT_MODEL.to_string());
        let total = account_ids.len();

        let sem = Arc::new(Semaphore::new(Self::MAX_VERIFICATION_CONCURRENCY));
        let mut join_set = JoinSet::new();

        for id in account_ids {
            let sem_clone = Arc::clone(&sem);
            let this = self.clone();
            let model_clone = effective_model.clone();
            join_set.spawn(async move {
                let _permit = sem_clone.acquire_owned().await;
                this.verify_single_account(&id, &model_clone).await
            });
        }

        let mut results = Vec::with_capacity(total);
        while let Some(joined) = join_set.join_next().await {
            if let Ok(res) = joined {
                results.push(res.clone());
                if let Some(cb) = on_progress.as_ref() {
                    cb(res, results.len(), total);
                }
            }
        }

        let batch = VerificationBatchRecord {
            id: Uuid::new_v4().to_string(),
            started_at,
            finished_at: Utc::now().timestamp(),
            model: effective_model,
            results,
        };
        self.inner
            .wakeup_store
            .record_verification_batch(batch.clone())?;
        self.emit_on_changed().await;
        Ok(batch)
    }

    async fn verify_single_account(&self, id: &str, model: &str) -> AccountVerificationResult {
        let t0 = Instant::now();
        let Ok(mut acc) = self.inner.account_store.load_account(id) else {
            return AccountVerificationResult {
                account_id: id.to_string(),
                email: id.to_string(),
                status: VerificationStatus::Failed,
                message: Some("账号不存在".to_string()),
                validation_url: None,
                appeal_url: None,
                trajectory_id: None,
                duration_ms: t0.elapsed().as_millis() as i64,
                checked_at: Utc::now().timestamp(),
            };
        };

        let expected_gen = acc.storage_generation.clone();
        let now_sec = Utc::now().timestamp();
        let proxy_env = self.resolve_proxy_env(&acc.id).await;

        let verify_res: ServiceResult<()> = async {
            acc.token = self.inner.oauth_service.ensure_fresh_token(&acc.token).await?;
            let _ = self
                .inner
                .transport
                .execute(
                    &acc,
                    model,
                    "hi",
                    32,
                    WakeupTransportMode::ClientGateway,
                    &proxy_env,
                )
                .await?;
            Ok(())
        }
        .await;

        match verify_res {
            Ok(()) => {
                // Success clears disabled & quotaError
                acc.disabled = false;
                acc.disabled_reason = None;
                acc.disabled_at = None;
                acc.quota_error = None;
                let _ = self
                    .inner
                    .account_store
                    .save_account(&acc, expected_gen.as_deref());
                AccountVerificationResult {
                    account_id: acc.id,
                    email: acc.email,
                    status: VerificationStatus::Success,
                    message: Some("验证通过".to_string()),
                    validation_url: None,
                    appeal_url: None,
                    trajectory_id: None,
                    duration_ms: t0.elapsed().as_millis() as i64,
                    checked_at: Utc::now().timestamp(),
                }
            }
            Err(err) => {
                let classified =
                    WakeupErrorClassifier::classify(&err.to_string(), Some(&acc.email));
                if classified.status == VerificationStatus::TosViolation {
                    acc.disabled = true;
                    acc.disabled_reason = Some("tos_violation".to_string());
                    acc.disabled_at = Some(now_sec);
                    acc.quota_error = Some(QuotaErrorInfo {
                        code: classified.error_code,
                        message: classified.message.clone(),
                        reason: Some("TOS_VIOLATION".to_string()),
                        validation_url: None,
                        appeal_url: classified.appeal_url.clone(),
                        trajectory_id: classified.trajectory_id.clone(),
                        timestamp: now_sec,
                    });
                    let _ = self
                        .inner
                        .account_store
                        .save_account(&acc, expected_gen.as_deref());
                } else if classified.status == VerificationStatus::VerificationRequired {
                    acc.disabled = true;
                    acc.disabled_reason = Some("verification_required".to_string());
                    acc.disabled_at = Some(now_sec);
                    acc.quota_error = Some(QuotaErrorInfo {
                        code: classified.error_code,
                        message: classified.message.clone(),
                        reason: Some("VALIDATION_REQUIRED".to_string()),
                        validation_url: classified.validation_url.clone(),
                        appeal_url: None,
                        trajectory_id: None,
                        timestamp: now_sec,
                    });
                    let _ = self
                        .inner
                        .account_store
                        .save_account(&acc, expected_gen.as_deref());
                }

                AccountVerificationResult {
                    account_id: acc.id,
                    email: acc.email,
                    status: classified.status,
                    message: Some(classified.message),
                    validation_url: classified.validation_url,
                    appeal_url: classified.appeal_url,
                    trajectory_id: classified.trajectory_id,
                    duration_ms: t0.elapsed().as_millis() as i64,
                    checked_at: Utc::now().timestamp(),
                }
            }
        }
    }

    fn active_transport_mode(&self) -> WakeupTransportMode {
        let raw = self
            .inner
            .config_store
            .load()
            .wakeup_transport_mode
            .to_ascii_lowercase();
        if raw == "client_gateway" || raw == "gateway" {
            return WakeupTransportMode::ClientGateway;
        }
        if raw == "clientless" {
            return WakeupTransportMode::Clientless;
        }
        WakeupTransportMode::Acp
    }

    async fn resolve_proxy_env(&self, account_id: &str) -> HashMap<String, String> {
        let resolver = {
            let st = self.inner.state.lock().await;
            st.proxy_env_resolver.clone()
        };
        if let Some(r) = resolver {
            r(account_id.to_string()).await
        } else {
            HashMap::new()
        }
    }

    async fn emit_on_changed(&self) {
        let cb = {
            let st = self.inner.state.lock().await;
            st.on_accounts_changed.clone()
        };
        if let Some(f) = cb {
            f();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::{AgyCliQuotaFetcher, CloudCodeHttpClient};
    use antigravity_core::models::{Account, ModelQuota, QuotaData, WakeupRulesDocument};
    use antigravity_core::paths::DataPaths;
    use antigravity_core::storage::{AccountGroupStore, GroupSettingsStore, QuotaHistoryStore};
    use chrono::TimeZone;
    use std::fs;
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn test_wakeup_and_cron_matcher() {
        assert_send_sync::<WakeupSchedulerAndVerificationService>();

        // Ported from testWakeupAndCron
        assert!(SimpleCronMatcher::validate("*/15 8-22 * * 1-5"));
        assert!(!SimpleCronMatcher::validate("invalid cron"));
        assert!(!SimpleCronMatcher::validate("*/0 * * * *"));
        assert!(!SimpleCronMatcher::validate("60 * * * *"));
        assert!(!SimpleCronMatcher::validate("10-5 * * * *"));
        assert!(SimpleCronMatcher::validate("0 9 * * 0"));
        assert!(SimpleCronMatcher::validate("0 9 * * 7"));

        // 2026-12-20 is a Sunday: both dow=0 and dow=7 must match
        let sunday = Utc.with_ymd_and_hms(2026, 12, 20, 9, 0, 0).unwrap();
        assert!(SimpleCronMatcher::matches_datetime("0 9 * * 0", sunday));
        assert!(SimpleCronMatcher::matches_datetime("0 9 * * 7", sunday));
        assert!(!SimpleCronMatcher::matches_datetime("0 9 * * 1-5", sunday));

        // 2026-12-21 is a Monday 08:30
        let monday = Utc.with_ymd_and_hms(2026, 12, 21, 8, 30, 0).unwrap();
        assert!(SimpleCronMatcher::matches_datetime("*/15 8-22 * * 1-5", monday));
        assert!(!SimpleCronMatcher::matches_datetime("*/15 9-22 * * 1-5", monday));
    }

    fn build_test_service(
        mock_base_url: Option<String>,
    ) -> (
        PathBuf,
        Arc<AccountStore>,
        Arc<ConfigStore>,
        Arc<WakeupAndHistoryStore>,
        WakeupSchedulerAndVerificationService,
    ) {
        let root = std::env::temp_dir().join(format!("agv-wsched-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let wakeup_store = Arc::new(WakeupAndHistoryStore::new(paths.clone()).unwrap());
        let group_settings_store = Arc::new(GroupSettingsStore::new(paths.clone()));
        let account_group_store = Arc::new(AccountGroupStore::new(&paths).unwrap());
        let quota_history_store = Arc::new(QuotaHistoryStore::new(&paths).unwrap());
        let oauth = GoogleOAuthService::new();
        let cloud_code = CloudCodeHttpClient::new();
        let agy_fetcher = Arc::new(AgyCliQuotaFetcher::new(
            paths,
            Arc::clone(&config_store),
            cloud_code.clone(),
        ));
        let quota_scheduler = QuotaRefreshScheduler::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            group_settings_store,
            account_group_store,
            quota_history_store,
            oauth.clone(),
            agy_fetcher,
            cloud_code,
        );
        let mut transport = WakeupTransportCoordinator::new(Arc::clone(&config_store));
        if let Some(url) = mock_base_url {
            transport = transport.with_clientless_base_url_override(url);
        }
        let svc = WakeupSchedulerAndVerificationService::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            Arc::clone(&wakeup_store),
            oauth,
            transport,
            quota_scheduler,
        );
        (root, account_store, config_store, wakeup_store, svc)
    }

    #[tokio::test]
    async fn confirmation_timeout_records_skipped_timeout_and_batch_verification_persists() {
        // Mock Clientless SSE server responding with success on req 1 and TOS_VIOLATION on req 2
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for i in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let (status, body) = if i == 0 {
                    (
                        "200 OK",
                        "data: {\"response\":{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ok\"}]}}]}}\ndata: [DONE]\n",
                    )
                } else {
                    (
                        "403 Forbidden",
                        "TOS_VIOLATION appeal_url=https://support.google.com/appeal/999",
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let (root, account_store, config_store, wakeup_store, svc) =
            build_test_service(Some(format!("http://{addr}")));

        // Force non-existent app paths so ClientGateway cleanly falls back to our mock Clientless SSE
        config_store
            .update(|c| {
                c.wakeup_transport_mode = "clientless".to_string();
                c.antigravity_app_path = "/nonexistent/IDE.app".to_string();
                c.antigravity_legacy_app_path = "/nonexistent/Desktop.app".to_string();
            })
            .unwrap();

        let future_exp = Utc::now().timestamp() + 7200;
        let mut acc1 = Account::new("ok@example.com");
        acc1.token.access_token = "ya29.ok".to_string();
        acc1.token.expiry_timestamp = future_exp;
        acc1.disabled = true;
        acc1.disabled_reason = Some("tos_violation".to_string());
        acc1.quota = Some(QuotaData {
            models: vec![ModelQuota::new("gemini-3.8-flash", None, 100, "", Some(false))],
            ..QuotaData::default()
        });
        let acc1 = account_store.upsert_account(acc1, false).unwrap();

        let mut acc2 = Account::new("tos@example.com");
        acc2.token.access_token = "ya29.tos".to_string();
        acc2.token.expiry_timestamp = future_exp;
        let acc2 = account_store.upsert_account(acc2, false).unwrap();

        // 1. Test confirmation timeout -> skipped_timeout history
        let now_local = Local::now();
        let mut rule = WakeupTaskRule::new("ConfirmRule");
        rule.trigger_kind = WakeupTriggerKind::FixedTime;
        rule.fixed_hour = now_local.hour() as i32;
        rule.fixed_minute = now_local.minute() as i32;
        rule.account_ids = vec![acc1.id.clone()];
        rule.require_confirmation = true;
        rule.confirmation_timeout_minutes = 1;
        wakeup_store
            .save_rules(&WakeupRulesDocument {
                rules_revision: 1,
                tasks: vec![rule.clone()],
            })
            .unwrap();

        svc.patrol_at(now_local).await;
        assert_eq!(svc.list_pending_confirmations().await.len(), 1);

        // Advance clock by 2 minutes -> confirmation expires -> skipped_timeout
        svc.patrol_at(now_local + chrono::Duration::minutes(2)).await;
        assert!(svc.list_pending_confirmations().await.is_empty());
        let history = wakeup_store.load_wakeup_history();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].status, "skipped_timeout");

        // 2. Test batch verification (first clears disabled, second marks tos_violation)
        // Run sequentially in two batches or single batch of 2? With concurrency 3, arrival order
        // to the mock server is non-deterministic, so run two 1-account batches to assert exact outcomes.
        let b1 = svc
            .run_batch_verification(vec![acc1.id.clone()], None, None)
            .await
            .unwrap();
        assert_eq!(b1.results.len(), 1);
        assert_eq!(b1.results[0].status, VerificationStatus::Success);
        let reloaded1 = account_store.load_account(&acc1.id).unwrap();
        assert!(!reloaded1.disabled);
        assert!(reloaded1.quota_error.is_none());

        let b2 = svc
            .run_batch_verification(vec![acc2.id.clone()], None, None)
            .await
            .unwrap();
        assert_eq!(b2.results.len(), 1);
        assert_eq!(b2.results[0].status, VerificationStatus::TosViolation);
        assert_eq!(
            b2.results[0].appeal_url.as_deref(),
            Some("https://support.google.com/appeal/999")
        );
        let reloaded2 = account_store.load_account(&acc2.id).unwrap();
        assert!(reloaded2.disabled);
        assert_eq!(reloaded2.disabled_reason.as_deref(), Some("tos_violation"));

        let saved_state = wakeup_store.load_verification_state();
        assert_eq!(saved_state.batches.len(), 2);
        assert!(saved_state.latest_by_account.contains_key(&acc1.id));
        assert!(saved_state.latest_by_account.contains_key(&acc2.id));

        let _ = server.await;
        let _ = fs::remove_dir_all(&root);
    }
}
