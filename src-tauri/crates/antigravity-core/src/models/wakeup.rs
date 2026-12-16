use std::collections::BTreeMap;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WakeupTriggerKind {
    /// Daily or weekly days.
    #[default]
    FixedTime,
    /// Every N hours with optional window.
    Interval,
    /// Standard 5-field cron.
    Crontab,
    /// Normal or `weekly_reset_only`.
    WakeOnReset,
    /// Delay 0..1440 min once per launch.
    Startup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WakeupTransportMode {
    #[default]
    Acp,
    ClientGateway,
    Clientless,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WakeupTaskRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger_kind: WakeupTriggerKind,
    pub account_ids: Vec<String>,
    pub models: Vec<String>,
    pub prompt: String,
    pub max_output_tokens: i32,

    // Fixed time (HH:mm + weekdays 1..7 where 1=Mon..7=Sun; empty = daily)
    pub fixed_hour: i32,
    pub fixed_minute: i32,
    pub weekdays: Vec<i32>,

    // Interval
    pub interval_hours: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_start_hour: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_end_hour: Option<i32>,

    // Crontab
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron_expression: Option<String>,

    // Reset trigger
    pub weekly_reset_only: bool,
    /// >= 10
    pub reset_cooldown_minutes: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_hour: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_minute: Option<i32>,

    // Startup trigger
    /// 0..=1440
    pub startup_delay_minutes: i32,

    // Confirmation mode
    pub require_confirmation: bool,
    /// 1..=60, default 5
    pub confirmation_timeout_minutes: i32,

    pub created_at: i64,
    pub updated_at: i64,
}

impl Default for WakeupTaskRule {
    fn default() -> Self {
        let now = now_unix_seconds();
        Self {
            id: new_uuid_lowercase(),
            name: String::new(),
            enabled: true,
            trigger_kind: WakeupTriggerKind::FixedTime,
            account_ids: Vec::new(),
            models: vec!["gemini-3.8-flash".to_string()],
            prompt: "hi".to_string(),
            max_output_tokens: 128,
            fixed_hour: 8,
            fixed_minute: 0,
            weekdays: Vec::new(),
            interval_hours: 4,
            window_start_hour: None,
            window_end_hour: None,
            cron_expression: None,
            weekly_reset_only: false,
            reset_cooldown_minutes: 15,
            fallback_hour: None,
            fallback_minute: None,
            startup_delay_minutes: 1,
            require_confirmation: false,
            confirmation_timeout_minutes: 5,
            created_at: now,
            updated_at: now,
        }
    }
}

impl WakeupTaskRule {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Enforce numeric bounds matching Swift `WakeupTaskRule.init`.
    pub fn clamp_bounds(&mut self) {
        self.interval_hours = self.interval_hours.max(1);
        self.reset_cooldown_minutes = self.reset_cooldown_minutes.max(10);
        self.startup_delay_minutes = self.startup_delay_minutes.clamp(0, 1440);
        self.confirmation_timeout_minutes = self.confirmation_timeout_minutes.clamp(1, 60);
    }
}

/// Top-level `wakeup_tasks.rules.json` document (uses `snake_case` `rules_revision`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct WakeupRulesDocument {
    pub rules_revision: i64,
    pub tasks: Vec<WakeupTaskRule>,
}

impl Default for WakeupRulesDocument {
    fn default() -> Self {
        Self {
            rules_revision: 1,
            tasks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeupHistoryRecord {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub task_name: String,
    pub account_id: String,
    pub email: String,
    pub model: String,
    pub transport: WakeupTransportMode,
    /// `"success"` | `"failed"` | `"skipped_timeout"`
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default = "now_unix_seconds")]
    pub timestamp: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    #[default]
    Idle,
    Success,
    VerificationRequired,
    TosViolation,
    AuthExpired,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountVerificationResult {
    pub account_id: String,
    pub email: String,
    pub status: VerificationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trajectory_id: Option<String>,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default = "now_unix_seconds")]
    pub checked_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationBatchRecord {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    pub started_at: i64,
    #[serde(default = "now_unix_seconds")]
    pub finished_at: i64,
    pub model: String,
    #[serde(default)]
    pub results: Vec<AccountVerificationResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WakeupVerificationState {
    pub latest_by_account: BTreeMap<String, AccountVerificationResult>,
    /// Max 100 entries.
    pub batches: Vec<VerificationBatchRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeupTaskRuntimeState {
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_claim_at: Option<i64>,
    #[serde(
        rename = "resetBoundaryJSON",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub reset_boundary_json: Option<String>,
}

fn now_unix_seconds() -> i64 {
    Utc::now().timestamp()
}

fn new_uuid_lowercase() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wakeup_rules_doc_is_snake_case_while_tasks_are_camel_case() {
        let doc = WakeupRulesDocument {
            rules_revision: 3,
            tasks: vec![WakeupTaskRule::new("Morning")],
        };
        let json = serde_json::to_string(&doc).expect("serialize wakeup doc");
        assert!(json.contains("\"rules_revision\":3"));
        assert!(json.contains("\"triggerKind\":\"fixed_time\""));
        assert!(json.contains("\"maxOutputTokens\":128"));

        let rt = WakeupTaskRuntimeState {
            task_id: "t1".into(),
            last_run_at: Some(100),
            last_claim_at: None,
            reset_boundary_json: Some("{\"k\":1}".into()),
        };
        let rt_json = serde_json::to_string(&rt).expect("serialize runtime state");
        assert!(rt_json.contains("\"resetBoundaryJSON\""));
    }
}
