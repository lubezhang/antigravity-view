use std::collections::BTreeMap;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::models::account::AntigravityLaunchClient;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AppThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WindowCloseBehavior {
    Ask,
    #[default]
    MinimizeToTray,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MenuBarQuotaLayout {
    #[default]
    Horizontal,
    Stacked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DesktopLayoutPreset {
    #[default]
    SoftwareEngineering,
    KnowledgeWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DesktopPermissionPreset {
    #[default]
    RequestReview,
    Default,
    Auto,
    Turbo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutoSwitchScopeMode {
    #[default]
    AnyGroup,
    SelectedGroups,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutoSwitchAccountScopeMode {
    #[default]
    AllAccounts,
    SelectedAccounts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AccountViewMode {
    #[default]
    Grid,
    List,
    Compact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WebDavConfig {
    pub enabled: bool,
    pub server_url: String,
    pub remote_dir: String,
    pub username: String,
    pub password: String,
    pub retention_days: i32,
    pub allowed_domains: Vec<String>,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: String::new(),
            remote_dir: "/antigravity-view-backups".to_string(),
            username: String::new(),
            password: String::new(),
            retention_days: 15,
            allowed_domains: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScheduledBackupConfig {
    pub enabled: bool,
    pub include_accounts: bool,
    pub include_config: bool,
    pub interval_hours: i32,
    pub retention_days: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_backup_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_backup_at: Option<i64>,
}

impl Default for ScheduledBackupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            include_accounts: true,
            include_config: true,
            interval_hours: 24,
            retention_days: 15,
            custom_backup_dir: None,
            last_backup_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoSwitchConfig {
    pub enabled: bool,
    pub threshold: i32,
    pub claude_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_threshold: Option<i32>,
    pub antigravity_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub antigravity_threshold: Option<i32>,
    pub window_thresholds_enabled: bool,
    pub five_hour_threshold: i32,
    pub weekly_threshold: i32,
    pub credits_enabled: bool,
    pub credits_threshold: i32,
    pub scope_mode: AutoSwitchScopeMode,
    pub selected_group_ids: Vec<String>,
    pub account_scope_mode: AutoSwitchAccountScopeMode,
    pub selected_account_ids: Vec<String>,
    pub selected_tags: Vec<String>,
    pub selected_account_group_ids: Vec<String>,
}

impl Default for AutoSwitchConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold: 5,
            claude_enabled: true,
            claude_threshold: None,
            antigravity_enabled: true,
            antigravity_threshold: None,
            window_thresholds_enabled: false,
            five_hour_threshold: 5,
            weekly_threshold: 5,
            credits_enabled: false,
            credits_threshold: 5,
            scope_mode: AutoSwitchScopeMode::AnyGroup,
            selected_group_ids: Vec::new(),
            account_scope_mode: AutoSwitchAccountScopeMode::AllAccounts,
            selected_account_ids: Vec::new(),
            selected_tags: Vec::new(),
            selected_account_group_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Beta,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdaterConfig {
    pub auto_check_enabled: bool,
    pub auto_download_enabled: bool,
    /// `0` = startup only, otherwise periodic interval in hours (e.g. 6 / 12 / 24).
    pub check_interval_hours: u32,
    pub channel: UpdateChannel,
    pub custom_mirror_prefix: String,
    pub custom_proxy_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remind_later_until_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_checked_at_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_notified_version: Option<String>,
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            auto_check_enabled: true,
            auto_download_enabled: false,
            check_interval_hours: 6,
            channel: UpdateChannel::Stable,
            custom_mirror_prefix: String::new(),
            custom_proxy_url: String::new(),
            skipped_version: None,
            remind_later_until_ms: None,
            last_checked_at_ms: None,
            last_notified_version: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    // Paths & clients
    pub antigravity_legacy_app_path: String,
    pub antigravity_app_path: String,
    pub antigravity_cli_path: String,
    pub last_launch_client: AntigravityLaunchClient,
    pub last_cli_working_dir: String,
    pub default_terminal_app: String,
    pub custom_browser_path: String,
    pub preferred_browser: String,

    // Network & Integrations
    pub global_outbound_enabled: bool,
    pub global_proxy_enabled: bool,
    pub global_proxy_url: String,
    pub platform_proxy_url: String,
    pub ws_enabled: bool,
    pub ws_port: i32,
    pub report_enabled: bool,
    pub report_port: i32,
    pub report_token: String,

    // Quota & Switch
    pub auto_refresh_minutes: i32,
    pub current_account_refresh_minutes: i32,
    /// `email -> minutes (-1 disables)`
    pub current_account_refresh_overrides: BTreeMap<String, i32>,
    pub launch_on_switch: bool,
    pub dual_switch_no_restart_enabled: bool,
    pub quota_alert_enabled: bool,
    pub quota_alert_threshold: i32,
    pub auto_switch: AutoSwitchConfig,

    // Desktop Enhancements (CDP)
    pub desktop_chinese_enabled: bool,
    pub desktop_quota_capsule_enabled: bool,
    pub desktop_layout: DesktopLayoutPreset,
    pub desktop_permission: DesktopPermissionPreset,
    pub show_desktop_quick_bar: bool,

    // Wakeup
    pub wakeup_on_startup_enabled: bool,
    pub wakeup_on_startup_delay_seconds: i32,
    pub wakeup_override_plugin: bool,
    /// `"acp"` | `"client_gateway"` | `"clientless"`
    pub wakeup_transport_mode: String,

    // Menu Bar & Floating Card
    pub menu_bar_quota_enabled: bool,
    pub menu_bar_quota_layout: MenuBarQuotaLayout,
    pub menu_bar_show_account_prefix: bool,
    /// `""` = lowest
    pub menu_bar_antigravity_metric: String,
    pub floating_card_show_on_startup: bool,
    pub floating_card_always_on_top: bool,
    pub floating_card_minimal: bool,
    pub floating_card_background_opacity: f64,
    pub floating_card_confirm_on_close: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floating_card_position_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floating_card_position_y: Option<f64>,

    // Data & Backup
    pub auto_import_from_local_enabled: bool,
    pub scheduled_backup: ScheduledBackupConfig,
    pub webdav: WebDavConfig,
    pub custom_antigravity_data_dir: String,

    // Auto Updater
    pub updater: UpdaterConfig,

    // General & Appearance
    pub language: String,
    pub theme_mode: AppThemeMode,
    pub accent_color_hex: String,
    pub ui_scale: f64,
    pub reduce_motion: bool,
    pub privacy_mode: bool,
    pub launch_at_login: bool,
    pub start_minimized: bool,
    pub default_page: String,
    pub close_behavior: WindowCloseBehavior,
    pub accounts_view_mode: AccountViewMode,
    /// `[x, y, w, h]`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_window_frame: Option<Vec<f64>>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            antigravity_legacy_app_path: "/Applications/Antigravity.app".to_string(),
            antigravity_app_path: "/Applications/Antigravity IDE.app".to_string(),
            antigravity_cli_path: String::new(),
            last_launch_client: AntigravityLaunchClient::Antigravity,
            last_cli_working_dir: String::new(),
            default_terminal_app: "Terminal".to_string(),
            custom_browser_path: String::new(),
            preferred_browser: "system".to_string(),

            global_outbound_enabled: true,
            global_proxy_enabled: false,
            global_proxy_url: String::new(),
            platform_proxy_url: String::new(),
            ws_enabled: true,
            ws_port: 19528,
            report_enabled: false,
            report_port: 18081,
            report_token: String::new(),

            auto_refresh_minutes: 15,
            current_account_refresh_minutes: 1,
            current_account_refresh_overrides: BTreeMap::new(),
            launch_on_switch: true,
            dual_switch_no_restart_enabled: false,
            quota_alert_enabled: false,
            quota_alert_threshold: 20,
            auto_switch: AutoSwitchConfig::default(),

            desktop_chinese_enabled: false,
            desktop_quota_capsule_enabled: false,
            desktop_layout: DesktopLayoutPreset::SoftwareEngineering,
            desktop_permission: DesktopPermissionPreset::RequestReview,
            show_desktop_quick_bar: true,

            wakeup_on_startup_enabled: false,
            wakeup_on_startup_delay_seconds: 30,
            wakeup_override_plugin: true,
            wakeup_transport_mode: "acp".to_string(),

            menu_bar_quota_enabled: true,
            menu_bar_quota_layout: MenuBarQuotaLayout::Horizontal,
            menu_bar_show_account_prefix: false,
            menu_bar_antigravity_metric: String::new(),
            floating_card_show_on_startup: false,
            floating_card_always_on_top: true,
            floating_card_minimal: false,
            floating_card_background_opacity: 0.96,
            floating_card_confirm_on_close: false,
            floating_card_position_x: None,
            floating_card_position_y: None,

            auto_import_from_local_enabled: false,
            scheduled_backup: ScheduledBackupConfig::default(),
            webdav: WebDavConfig::default(),
            custom_antigravity_data_dir: String::new(),

            updater: UpdaterConfig::default(),

            language: "zh-Hans".to_string(),
            theme_mode: AppThemeMode::System,
            accent_color_hex: "#0A84FF".to_string(),
            ui_scale: 1.0,
            reduce_motion: false,
            privacy_mode: false,
            launch_at_login: false,
            start_minimized: false,
            default_page: "dashboard".to_string(),
            close_behavior: WindowCloseBehavior::MinimizeToTray,
            accounts_view_mode: AccountViewMode::Grid,
            main_window_frame: None,
        }
    }
}

impl AppConfig {
    /// Copy safe for Data Transfer export (strips WebDAV password & local machine paths).
    pub fn sanitized_for_transfer(&self) -> Self {
        let mut copy = self.clone();
        copy.webdav.password.clear();
        copy.scheduled_backup.custom_backup_dir = None;
        copy.main_window_frame = None;
        copy.updater.custom_proxy_url.clear();
        copy.updater.last_checked_at_ms = None;
        copy.updater.last_notified_version = None;
        copy.updater.remind_later_until_ms = None;
        copy
    }
}

/// Shared model group settings (`group_settings.json`), compatible with `cockpit-tools` and IDE extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelGroupSettings {
    #[serde(default)]
    pub group_mappings: BTreeMap<String, String>,
    #[serde(default)]
    pub group_names: BTreeMap<String, String>,
    #[serde(default)]
    pub group_order: Vec<String>,
    #[serde(default = "now_unix_millis")]
    pub updated_at: i64,
    #[serde(default = "default_updated_by")]
    pub updated_by: String,
}

fn now_unix_millis() -> i64 {
    Utc::now().timestamp_millis()
}

fn default_updated_by() -> String {
    "desktop".to_string()
}

impl Default for ModelGroupSettings {
    fn default() -> Self {
        Self::default_settings()
    }
}

impl ModelGroupSettings {
    pub const RETIRED_GROUP_IDS: &'static [&'static str] = &["g3_image", "g4_argon"];

    pub const RETIRED_MODEL_IDS: &'static [&'static str] = &[
        "gemini-3-pro-image",
        "argon:weekly",
        "argon:5h",
        "gemini-argon-wtu-weekly",
        "gemini-argon-5h",
        "gemini-2.5-pro",
        "gemini-2.5-flash",
        "gemini-2.5-flash-lite",
    ];

    pub fn default_settings() -> Self {
        let pairs: &[(&str, &str)] = &[
            // g4_carbon
            ("gemini-4-carbon", "g4_carbon"),
            ("gemini-4-carbon-low", "g4_carbon"),
            ("gemini-4-carbon-medium", "g4_carbon"),
            ("gemini-4-carbon-high", "g4_carbon"),
            ("carbon:weekly", "g4_carbon"),
            ("gemini-carbon-wtu-weekly", "g4_carbon"),
            // claude_45
            ("claude-opus-5-5", "claude_45"),
            ("claude-opus-5-5-medium", "claude_45"),
            ("claude-opus-5-5-high", "claude_45"),
            ("claude-sonnet-5-5", "claude_45"),
            ("claude-sonnet-5-5-medium", "claude_45"),
            ("claude-sonnet-5-5-high", "claude_45"),
            ("claude-opus-4-6-thinking", "claude_45"),
            ("claude-opus-4-6", "claude_45"),
            ("claude-opus-4-5-thinking", "claude_45"),
            ("claude-sonnet-4-6", "claude_45"),
            ("claude-sonnet-4-6-thinking", "claude_45"),
            ("claude-sonnet-4-5", "claude_45"),
            ("claude-sonnet-4-5-thinking", "claude_45"),
            ("gpt-oss-120b-medium", "claude_45"),
            ("claude:5h", "claude_45"),
            ("claude:weekly", "claude_45"),
            ("3p-5h", "claude_45"),
            ("3p-weekly", "claude_45"),
            ("MODEL_PLACEHOLDER_M12", "claude_45"),
            ("MODEL_PLACEHOLDER_M26", "claude_45"),
            ("MODEL_PLACEHOLDER_M35", "claude_45"),
            ("MODEL_CLAUDE_4_5_SONNET", "claude_45"),
            ("MODEL_CLAUDE_4_5_SONNET_THINKING", "claude_45"),
            ("MODEL_OPENAI_GPT_OSS_120B_MEDIUM", "claude_45"),
            // g3_pro
            ("gemini-3.1-pro-high", "g3_pro"),
            ("gemini-3.1-pro-low", "g3_pro"),
            ("gemini-3-pro-high", "g3_pro"),
            ("gemini-3-pro-low", "g3_pro"),
            ("gemini:5h", "g3_pro"),
            ("gemini:weekly", "g3_pro"),
            ("gemini-5h", "g3_pro"),
            ("gemini-weekly", "g3_pro"),
            ("MODEL_PLACEHOLDER_M7", "g3_pro"),
            ("MODEL_PLACEHOLDER_M8", "g3_pro"),
            ("MODEL_PLACEHOLDER_M9", "g3_pro"),
            ("MODEL_PLACEHOLDER_M36", "g3_pro"),
            ("MODEL_PLACEHOLDER_M37", "g3_pro"),
            // g3_flash
            ("gemini-3.8-flash", "g3_flash"),
            ("gemini-3.8-flash-low", "g3_flash"),
            ("gemini-3.8-flash-medium", "g3_flash"),
            ("gemini-3.8-flash-high", "g3_flash"),
            ("MODEL_PLACEHOLDER_M318", "g3_flash"),
            ("gemini-4-hydrogen", "g3_flash"),
            ("gemini-4-hydrogen-low", "g3_flash"),
            ("gemini-4-hydrogen-medium", "g3_flash"),
            ("gemini-4-hydrogen-high", "g3_flash"),
            ("gemini-4-hydrogen-xhigh", "g3_flash"),
            ("MODEL_PLACEHOLDER_M525", "g3_flash"),
            ("MODEL_PLACEHOLDER_M526", "g3_flash"),
            ("MODEL_PLACEHOLDER_M527", "g3_flash"),
            ("MODEL_PLACEHOLDER_M528", "g3_flash"),
            ("gemini-3-flash", "g3_flash"),
            ("gemini-3.1-flash", "g3_flash"),
            ("gemini-3-flash-image", "g3_flash"),
            ("gemini-3.1-flash-image", "g3_flash"),
            ("gemini-3-flash-lite", "g3_flash"),
            ("gemini-3.1-flash-lite", "g3_flash"),
            ("MODEL_PLACEHOLDER_M18", "g3_flash"),
        ];

        let group_mappings = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();

        let group_names = [
            ("g4_carbon", "Gemini 4 Carbon"),
            ("claude_45", "Claude 4.5"),
            ("g3_pro", "Gemini Pro"),
            ("g3_flash", "Gemini Flash"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        let group_order = vec![
            "g4_carbon".to_string(),
            "claude_45".to_string(),
            "g3_pro".to_string(),
            "g3_flash".to_string(),
        ];

        Self {
            group_mappings,
            group_names,
            group_order,
            updated_at: now_unix_millis(),
            updated_by: default_updated_by(),
        }
    }

    pub fn is_retired_group(group_id: &str) -> bool {
        Self::RETIRED_GROUP_IDS.contains(&group_id)
    }

    pub fn is_retired_model(model_id: &str) -> bool {
        let lower = model_id.trim().to_lowercase();
        if Self::RETIRED_MODEL_IDS.contains(&lower.as_str()) {
            return true;
        }
        if lower == "argon" || lower.starts_with("argon:") || lower.contains("gemini-argon") {
            return true;
        }
        if lower.starts_with("gemini-2.5") || lower.starts_with("gemini-2.0") {
            return true;
        }
        false
    }

    pub fn normalize_model_for_group_match(raw: &str) -> String {
        let lower = raw.trim().to_lowercase();
        if lower.starts_with("gemini-4-carbon")
            || lower == "carbon:weekly"
            || lower == "gemini-carbon-wtu-weekly"
        {
            return "gemini-4-carbon".to_string();
        }
        if lower.starts_with("gemini-4-argon") {
            return "gemini-4-argon".to_string();
        }
        if lower.starts_with("gemini-3.8-flash") {
            return "gemini-3.8-flash".to_string();
        }
        if lower.starts_with("gemini-4-hydrogen") {
            return "gemini-4-hydrogen".to_string();
        }
        if lower.starts_with("claude-sonnet-5-5") {
            return "claude-sonnet-5-5".to_string();
        }
        if lower.starts_with("claude-opus-5-5") {
            return "claude-opus-5-5".to_string();
        }
        match lower.as_str() {
            "gemini-3-pro-high" => "gemini-3.1-pro-high".to_string(),
            "gemini-3-pro-low" => "gemini-3.1-pro-low".to_string(),
            "claude-sonnet-4-5" | "claude-sonnet-4-5-thinking" => "claude-sonnet-4-6".to_string(),
            "claude-opus-4-5-thinking" => "claude-opus-4-6-thinking".to_string(),
            _ => lower,
        }
    }

    pub fn model_matches(lhs: &str, rhs: &str) -> bool {
        let a = Self::normalize_model_for_group_match(lhs);
        let b = Self::normalize_model_for_group_match(rhs);
        a == b
            || a.strip_prefix(b.as_str())
                .is_some_and(|rest| rest.starts_with('-'))
            || b.strip_prefix(a.as_str())
                .is_some_and(|rest| rest.starts_with('-'))
    }

    pub fn migrated(&self) -> Self {
        let mut copy = self.clone();
        let defaults = Self::default_settings();

        if copy.group_names.get("g3_pro").map(String::as_str) == Some("G3-Pro") {
            copy.group_names
                .insert("g3_pro".to_string(), "Gemini Pro".to_string());
        }
        if copy.group_names.get("g3_flash").map(String::as_str) == Some("G3-Flash") {
            copy.group_names
                .insert("g3_flash".to_string(), "Gemini Flash".to_string());
        }

        for gid in Self::RETIRED_GROUP_IDS {
            copy.group_names.remove(*gid);
            copy.group_order.retain(|id| id != gid);
        }
        copy.group_mappings.retain(|key, val| {
            !Self::is_retired_group(val) && !Self::is_retired_model(key)
        });

        for (k, v) in defaults.group_mappings {
            copy.group_mappings.entry(k).or_insert(v);
        }
        for (k, v) in defaults.group_names {
            copy.group_names.entry(k).or_insert(v);
        }
        for gid in defaults.group_order {
            if !copy.group_order.contains(&gid) {
                copy.group_order.push(gid);
            }
        }
        copy
    }

    pub fn resolve_group_id(&self, model_id: &str) -> String {
        if let Some(direct) = self.group_mappings.get(model_id) {
            return direct.clone();
        }
        let norm = Self::normalize_model_for_group_match(model_id);
        if let Some(direct) = self.group_mappings.get(&norm) {
            return direct.clone();
        }
        for (mapped_model, gid) in &self.group_mappings {
            if Self::model_matches(&norm, mapped_model) {
                return gid.clone();
            }
        }
        "other".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_camel_case_and_defaults() {
        let cfg = AppConfig::default();
        let json = serde_json::to_string(&cfg).expect("serialize config");
        assert!(json.contains("\"closeBehavior\":\"minimizeToTray\""));
        assert!(json.contains("\"desktopLayout\":\"software_engineering\""));
        assert!(json.contains("\"desktopPermission\":\"request_review\""));
        assert!(json.contains("\"lastLaunchClient\":\"antigravity\""));
        assert!(json.contains("\"wsPort\":19528"));

        // Older partial JSON decodes cleanly with defaults
        let partial: AppConfig = serde_json::from_str(r#"{"wsPort":19999}"#).expect("decode partial");
        assert_eq!(partial.ws_port, 19999);
        assert_eq!(partial.language, "zh-Hans");
        assert_eq!(partial.close_behavior, WindowCloseBehavior::MinimizeToTray);
    }

    #[test]
    fn model_group_settings_migration_and_resolution() {
        let mut legacy = ModelGroupSettings::default_settings();
        legacy.group_names.insert("g3_pro".into(), "G3-Pro".into());
        legacy.group_names.insert("g4_argon".into(), "Argon".into());
        legacy.group_order.push("g4_argon".into());
        legacy
            .group_mappings
            .insert("gemini-2.5-pro".into(), "g3_pro".into());

        let migrated = legacy.migrated();
        assert_eq!(migrated.group_names.get("g3_pro").map(String::as_str), Some("Gemini Pro"));
        assert!(!migrated.group_names.contains_key("g4_argon"));
        assert!(!migrated.group_mappings.contains_key("gemini-2.5-pro"));
        assert_eq!(migrated.resolve_group_id("claude-opus-4-5-thinking"), "claude_45");
        assert_eq!(migrated.resolve_group_id("gemini-4-carbon-high"), "g4_carbon");
    }
}
