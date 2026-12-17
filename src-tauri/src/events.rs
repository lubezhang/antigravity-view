//! Typed Tauri event constants, payloads, and emission helpers for Antigravity View.

use antigravity_core::domain::{PaidAccountRunwayEstimate, RunwayBurnRateWindow};
use antigravity_core::models::{
    Account, AccountGroup, AccountVerificationResult, AppConfig, BatchDeleteJob,
    GeminiSpeedTestConfig, GeminiSpeedTestReport, IdleKeepAliveResult, MfaVaultEntry,
    ModelGroupSettings, ProQuotaForecastResult, QuotaCalibrationResult, RecycleBinSnapshot,
    SpeedTestProgressSnapshot, SwitchHistoryEntry, TokenTotals,
};
use antigravity_services::auth::InstalledBrowser;
use antigravity_services::client::InstalledClientInfo;
use antigravity_services::token_usage::{PaginatedTokenUsageReport, RehydrateHookStatus};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::updater::UpdaterSnapshotPayload;

// MARK: - Event Name Constants

pub const EVENT_ACCOUNTS_CHANGED: &str = "accounts:changed";
pub const EVENT_CONFIG_CHANGED: &str = "config:changed";
pub const EVENT_CLIENTS_DETECTED: &str = "clients:detected";
pub const EVENT_REFRESH_STATE_CHANGED: &str = "refresh:state_changed";
pub const EVENT_TOKEN_USAGE_UPDATED: &str = "token_usage:updated";
pub const EVENT_SPEED_TEST_PROGRESS: &str = "speed_test:progress";
pub const EVENT_SPEED_TEST_FINISHED: &str = "speed_test:finished";
pub const EVENT_IDLE_KEEP_ALIVE_TICK: &str = "speed_test:idle_keep_alive_tick";
pub const EVENT_IDLE_KEEP_ALIVE_FINISHED: &str = "speed_test:idle_keep_alive_finished";
pub const EVENT_OAUTH_STATUS: &str = "oauth:status";
pub const EVENT_MFA_CHANGED: &str = "mfa:changed";
pub const EVENT_RECYCLE_BIN_CHANGED: &str = "recycle_bin:changed";
pub const EVENT_BACKUP_MIGRATION_PROGRESS: &str = "backup:migration_progress";
pub const EVENT_DEEP_LINK_RECEIVED: &str = "deep_link:received";
pub const EVENT_TOAST: &str = "app:toast";
pub const EVENT_VERIFICATION_PROGRESS: &str = "wakeup:verification_progress";
pub const EVENT_UPDATER_STATE_CHANGED: &str = "updater:state_changed";
pub const EVENT_UPDATER_DOWNLOAD_PROGRESS: &str = "updater:download_progress";
pub const EVENT_UPDATER_OPEN_DIALOG: &str = "updater:open_dialog";

// MARK: - Shared Composite Payloads (used by both Bootstrap and Events)

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedClientsPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop: Option<InstalledClientInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ide: Option<InstalledClientInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli: Option<InstalledClientInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshStatePayload {
    pub is_refreshing_all: bool,
    pub refreshing_account_ids: Vec<String>,
    pub recently_refreshed_account_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub switching_account_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenSnapshotSummary {
    pub scanned_at_ms: i64,
    pub scan_duration_ms: i64,
    pub scanned_roots: Vec<String>,
    pub conversation_count: usize,
    pub call_count: usize,
    pub exact_totals: TokenTotals,
    pub estimated_output_tokens: u64,
    pub total_cost_usd: f64,
    pub total_cache_savings_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestStatePayload {
    pub config: GeminiSpeedTestConfig,
    pub history: Vec<GeminiSpeedTestReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_report: Option<GeminiSpeedTestReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<SpeedTestProgressSnapshot>,
    pub is_running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_system_proxy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_keep_alive_result: Option<IdleKeepAliveResult>,
    pub is_running_idle_keep_alive: bool,
    pub idle_keep_alive_elapsed: i32,
    pub idle_keep_alive_total: i32,
    pub idle_keep_alive_status_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload {
    pub config: AppConfig,
    pub accounts: Vec<Account>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_account_id: Option<String>,
    pub account_groups: Vec<AccountGroup>,
    pub model_group_settings: ModelGroupSettings,
    pub clients: DetectedClientsPayload,
    pub mfa_entries: Vec<MfaVaultEntry>,
    pub switch_history: Vec<SwitchHistoryEntry>,
    pub rehydrate_status: RehydrateHookStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_ws_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_report_port: Option<u16>,
    pub token_snapshot_summary: TokenSnapshotSummary,
    pub default_token_report: PaginatedTokenUsageReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration_result: Option<QuotaCalibrationResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forecast_result: Option<ProQuotaForecastResult>,
    pub runway_window: RunwayBurnRateWindow,
    pub paid_runway_estimate: PaidAccountRunwayEstimate,
    pub speed_test_state: SpeedTestStatePayload,
    pub refresh_state: RefreshStatePayload,
    pub cockpit_tools_detected: bool,
    pub installed_browsers: Vec<InstalledBrowser>,
    pub data_dir: String,
    pub updater_snapshot: UpdaterSnapshotPayload,
}

// MARK: - Event Payloads

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountsChangedEvent {
    pub accounts: Vec<Account>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_account_id: Option<String>,
    pub account_groups: Vec<AccountGroup>,
    pub model_group_settings: ModelGroupSettings,
    pub switch_history: Vec<SwitchHistoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageUpdatedEvent {
    pub summary: TokenSnapshotSummary,
    pub default_report: PaginatedTokenUsageReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration_result: Option<QuotaCalibrationResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forecast_result: Option<ProQuotaForecastResult>,
    pub runway_window: RunwayBurnRateWindow,
    pub paid_runway_estimate: PaidAccountRunwayEstimate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestFinishedEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<GeminiSpeedTestReport>,
    pub history: Vec<GeminiSpeedTestReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleKeepAliveTickEvent {
    pub elapsed: i32,
    pub total: i32,
    pub status_text: String,
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleKeepAliveFinishedEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<IdleKeepAliveResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthStatusEvent {
    /// `"started"` | `"succeeded"` | `"cancelled"` | `"failed"`
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MfaChangedEvent {
    pub entries: Vec<MfaVaultEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleBinChangedEvent {
    pub items: Vec<RecycleBinSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_job: Option<BatchDeleteJob>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToastEvent {
    pub message: String,
    /// `"info"` | `"success"` | `"warning"` | `"error"`
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationProgressEvent {
    pub result: AccountVerificationResult,
    pub completed: usize,
    pub total: usize,
}

// MARK: - Emit Helpers

pub fn emit_event<T: Serialize + Clone>(app: &AppHandle, event_name: &str, payload: &T) {
    if let Err(err) = app.emit(event_name, payload) {
        tracing::debug!("emit {event_name} failed: {err}");
    }
}

pub fn emit_toast(app: &AppHandle, message: impl Into<String>, kind: &str) {
    let payload = ToastEvent {
        message: message.into(),
        kind: kind.to_string(),
    };
    emit_event(app, EVENT_TOAST, &payload);
}
