use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::account::AntigravityLaunchClient;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InstanceRegistryKind {
    #[serde(rename = "antigravity_legacy_instances.json")]
    Desktop,
    #[serde(rename = "instances.json")]
    Ide,
}

impl InstanceRegistryKind {
    pub const ALL: &'static [Self] = &[Self::Desktop, Self::Ide];

    pub fn raw_value(&self) -> &'static str {
        match self {
            Self::Desktop => "antigravity_legacy_instances.json",
            Self::Ide => "instances.json",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Desktop => "Antigravity Desktop",
            Self::Ide => "Antigravity IDE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InstanceLaunchMode {
    #[default]
    App,
    Cli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InstanceInitMode {
    #[default]
    Copy,
    Empty,
    ExistingDir,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct DefaultInstanceConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bind_account_id: Option<String>,
    pub extra_args: String,
    pub launch_mode: InstanceLaunchMode,
    pub follow_local_account: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_pid: Option<i32>,
}

impl Default for DefaultInstanceConfig {
    fn default() -> Self {
        Self {
            bind_account_id: None,
            extra_args: String::new(),
            launch_mode: InstanceLaunchMode::App,
            follow_local_account: true,
            last_pid: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct InstanceProfile {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    pub name: String,
    pub user_data_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub extra_args: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_account_id: Option<String>,
    #[serde(default)]
    pub launch_mode: InstanceLaunchMode,
    #[serde(default = "default_true")]
    pub managed_directory: bool,
    #[serde(default = "now_unix_seconds")]
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_launched_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pid: Option<i32>,
}

impl InstanceProfile {
    pub fn new(name: impl Into<String>, user_data_dir: impl Into<String>) -> Self {
        Self {
            id: new_uuid_lowercase(),
            name: name.into(),
            user_data_dir: user_data_dir.into(),
            working_dir: None,
            extra_args: String::new(),
            bind_account_id: None,
            launch_mode: InstanceLaunchMode::App,
            managed_directory: true,
            created_at: now_unix_seconds(),
            last_launched_at: None,
            last_pid: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceViewItem {
    pub id: String,
    pub kind: InstanceRegistryKind,
    pub is_default: bool,
    pub name: String,
    pub user_data_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub extra_args: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_account_id: Option<String>,
    #[serde(default)]
    pub launch_mode: InstanceLaunchMode,
    #[serde(default)]
    pub managed_directory: bool,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub initialized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_pid: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchHistoryEntry {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    #[serde(default = "now_unix_seconds")]
    pub timestamp: i64,
    pub target_account_id: String,
    pub target_email: String,
    pub client: AntigravityLaunchClient,
    /// `"manual"` | `"auto"`
    pub trigger_type: String,
    /// `"ui"` | `"menu_bar"` | `"floating_card"` | `"auto_switch"` | `"ws"` | `"cli"` | `"mcp"`
    pub trigger_source: String,
    pub local_write_succeeded: bool,
    #[serde(default)]
    pub local_write_duration_ms: i64,
    #[serde(default)]
    pub seamless_switch_attempted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seamless_switch_succeeded: Option<bool>,
    #[serde(default)]
    pub total_duration_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_switch_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_switch_threshold: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_switch_hit_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_switch_credits: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_switch_candidate_count: Option<i32>,
}

impl SwitchHistoryEntry {
    pub fn new(
        target_account_id: impl Into<String>,
        target_email: impl Into<String>,
        client: AntigravityLaunchClient,
        trigger_type: impl Into<String>,
        trigger_source: impl Into<String>,
        local_write_succeeded: bool,
    ) -> Self {
        Self {
            id: new_uuid_lowercase(),
            timestamp: now_unix_seconds(),
            target_account_id: target_account_id.into(),
            target_email: target_email.into(),
            client,
            trigger_type: trigger_type.into(),
            trigger_source: trigger_source.into(),
            local_write_succeeded,
            local_write_duration_ms: 0,
            seamless_switch_attempted: false,
            seamless_switch_succeeded: None,
            total_duration_ms: 0,
            error_stage: None,
            error_code: None,
            error_message: None,
            auto_switch_reason: None,
            auto_switch_threshold: None,
            auto_switch_hit_group: None,
            auto_switch_credits: None,
            auto_switch_candidate_count: None,
        }
    }
}

fn default_true() -> bool {
    true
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
    fn instance_and_switch_history_json_casing() {
        let def = DefaultInstanceConfig::default();
        let def_json = serde_json::to_string(&def).expect("serialize default instance");
        assert!(def_json.contains("\"follow_local_account\":true"));
        assert!(def_json.contains("\"launch_mode\":\"app\""));

        let prof = InstanceProfile::new("Work", "/tmp/work");
        let prof_json = serde_json::to_string(&prof).expect("serialize profile");
        assert!(prof_json.contains("\"user_data_dir\":\"/tmp/work\""));
        assert!(prof_json.contains("\"managed_directory\":true"));

        let entry = SwitchHistoryEntry::new(
            "acc-1",
            "a@b.com",
            AntigravityLaunchClient::AntigravityIde,
            "manual",
            "ui",
            true,
        );
        let entry_json = serde_json::to_string(&entry).expect("serialize switch history");
        assert!(entry_json.contains("\"targetAccountId\":\"acc-1\""));
        assert!(entry_json.contains("\"localWriteSucceeded\":true"));
        assert!(entry_json.contains("\"client\":\"antigravity_ide\""));
    }
}
