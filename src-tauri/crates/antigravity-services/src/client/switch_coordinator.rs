//! Global single-flight Antigravity account switch coordinator supporting Desktop (<2.0 & >=2.0),
//! IDE (<2.6 & >=2.6), `agy` CLI, IDE `<2.6` DualNoRestart via WebSocket hook, proxy-restart guard,
//! companion shared-credential client coordination, failure rollback, `agy-powertools` sync,
//! `launch_only` retry mode, and 200-entry audit history.
//!
//! Matches `Sources/AntigravityServices/Client/AccountSwitchCoordinator.swift`.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use antigravity_core::models::{
    Account, AntigravityLaunchClient, InstanceRegistryKind, SwitchHistoryEntry,
};
use antigravity_core::storage::{
    AccountStore, ConfigStore, InstanceRegistryStore, WakeupAndHistoryStore,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::auth::google_oauth::GoogleOAuthService;
use crate::client::agy_installer_and_instances::AgyCliLauncher;
use crate::client::detector::{ClientAuthMode, ClientDetector, InstalledClientInfo};
use crate::client::keychain_and_hub::{
    AgyCliTokenSyncPolicy, AgyHubController, AgyHubProcessSnapshot, MacOSCredentialService,
};
use crate::client::process_controller::{MacOSProcessController, RunningClientProcess};
use crate::client::vscdb_injector::StateVscdbInjector;
use crate::error::{ServiceError, ServiceResult};
use crate::integrations::powertools_sync::AgyPowertoolsSyncService;
use crate::proxy::proxy_manager::{LaunchProxyInjection, ProxyManagementService};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SwitchErrorCode {
    #[serde(rename = "ANTIGRAVITY_SWITCH_BUSY")]
    Busy,
    #[serde(rename = "ANTIGRAVITY_PROXY_RESTART_REQUIRED")]
    ProxyRestartRequired,
    #[serde(rename = "WS_SWITCH_TARGET_INVALID")]
    TargetInvalid,
    #[serde(rename = "ANTIGRAVITY_ACCOUNT_PENDING_OAUTH")]
    PendingOAuth,
    #[serde(rename = "ANTIGRAVITY_SWITCH_STATE_SAVE_FAILED")]
    StateSaveFailed,
    #[serde(rename = "ANTIGRAVITY_LAUNCH_FAILED")]
    LaunchFailed,
    #[serde(rename = "ANTIGRAVITY_CREDENTIAL_WRITE_FAILED")]
    CredentialWriteFailed,
    #[serde(rename = "ANTIGRAVITY_CLIENT_NOT_INSTALLED")]
    ClientNotInstalled,
}

impl SwitchErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Busy => "ANTIGRAVITY_SWITCH_BUSY",
            Self::ProxyRestartRequired => "ANTIGRAVITY_PROXY_RESTART_REQUIRED",
            Self::TargetInvalid => "WS_SWITCH_TARGET_INVALID",
            Self::PendingOAuth => "ANTIGRAVITY_ACCOUNT_PENDING_OAUTH",
            Self::StateSaveFailed => "ANTIGRAVITY_SWITCH_STATE_SAVE_FAILED",
            Self::LaunchFailed => "ANTIGRAVITY_LAUNCH_FAILED",
            Self::CredentialWriteFailed => "ANTIGRAVITY_CREDENTIAL_WRITE_FAILED",
            Self::ClientNotInstalled => "ANTIGRAVITY_CLIENT_NOT_INSTALLED",
        }
    }

    pub fn to_service_error(&self, message: impl Into<String>) -> ServiceError {
        ServiceError::coded(self.as_str(), message)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchMeta {
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_count: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchRequest {
    pub account_id: String,
    pub client: AntigravityLaunchClient,
    #[serde(default = "default_true")]
    pub launch_after_switch: bool,
    #[serde(default = "default_trigger_type")]
    pub trigger_type: String,
    #[serde(default = "default_trigger_source")]
    pub trigger_source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_data_dir_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_working_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_switch_meta: Option<AutoSwitchMeta>,
}

fn default_true() -> bool {
    true
}

fn default_trigger_type() -> String {
    "manual".to_string()
}

fn default_trigger_source() -> String {
    "ui".to_string()
}

impl SwitchRequest {
    pub fn new(account_id: impl Into<String>, client: AntigravityLaunchClient) -> Self {
        Self {
            account_id: account_id.into(),
            client,
            launch_after_switch: true,
            trigger_type: "manual".to_string(),
            trigger_source: "ui".to_string(),
            user_data_dir_override: None,
            cli_working_dir: None,
            auto_switch_meta: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchExecutionResult {
    pub account: Account,
    pub client: AntigravityLaunchClient,
    pub local_write_succeeded: bool,
    pub seamless_switch_used: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_pid: Option<i32>,
    pub launch_only_retry_available: bool,
    pub warnings: Vec<String>,
}

pub type ProxyResolverHook = Arc<
    dyn Fn(String, AntigravityLaunchClient) -> Pin<Box<dyn Future<Output = LaunchProxyInjection> + Send>>
        + Send
        + Sync,
>;

pub type CdpAllocatorHook = Arc<
    dyn Fn(String, Option<String>) -> Pin<Box<dyn Future<Output = Vec<String>> + Send>>
        + Send
        + Sync,
>;

pub type SeamlessDispatcherHook = Arc<
    dyn Fn(Account, String, String) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync,
>;

pub type OnAccountSwitchedHook = Arc<dyn Fn(Account, AntigravityLaunchClient) + Send + Sync>;

/// Injectable hooks for Proxy resolution, Desktop CDP allocation, IDE `<2.6` DualNoRestart WebSocket
/// dispatch, and post-switch event broadcasting.
#[derive(Default, Clone)]
pub struct SwitchHooks {
    pub proxy_resolver: Option<ProxyResolverHook>,
    pub cdp_allocator: Option<CdpAllocatorHook>,
    pub seamless_dispatcher: Option<SeamlessDispatcherHook>,
    pub on_switched: Option<OnAccountSwitchedHook>,
}

impl SwitchHooks {
    pub fn with_proxy_manager(mut self, proxy_manager: Arc<ProxyManagementService>) -> Self {
        self.proxy_resolver = Some(Arc::new(move |account_id, client| {
            let pm = Arc::clone(&proxy_manager);
            Box::pin(async move { pm.build_launch_injection(&account_id, client).await })
        }));
        self
    }
}

impl std::fmt::Debug for SwitchHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SwitchHooks")
            .field("proxy_resolver", &self.proxy_resolver.is_some())
            .field("cdp_allocator", &self.cdp_allocator.is_some())
            .field("seamless_dispatcher", &self.seamless_dispatcher.is_some())
            .field("on_switched", &self.on_switched.is_some())
            .finish()
    }
}

struct SwitchBusyGuard(Arc<AtomicBool>);

impl Drop for SwitchBusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Global single-flight Antigravity switch coordinator.
pub struct AccountSwitchCoordinator {
    account_store: Arc<AccountStore>,
    config_store: Arc<ConfigStore>,
    instance_store: Arc<InstanceRegistryStore>,
    history_store: Arc<WakeupAndHistoryStore>,
    oauth_service: GoogleOAuthService,
    switch_in_progress: Arc<AtomicBool>,
    hooks: RwLock<SwitchHooks>,
}

impl std::fmt::Debug for AccountSwitchCoordinator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountSwitchCoordinator")
            .field(
                "switch_in_progress",
                &self.switch_in_progress.load(Ordering::SeqCst),
            )
            .finish()
    }
}

impl AccountSwitchCoordinator {
    pub fn new(
        account_store: Arc<AccountStore>,
        config_store: Arc<ConfigStore>,
        instance_store: Arc<InstanceRegistryStore>,
        history_store: Arc<WakeupAndHistoryStore>,
        oauth_service: Option<GoogleOAuthService>,
    ) -> Self {
        Self {
            account_store,
            config_store,
            instance_store,
            history_store,
            oauth_service: oauth_service.unwrap_or_default(),
            switch_in_progress: Arc::new(AtomicBool::new(false)),
            hooks: RwLock::new(SwitchHooks::default()),
        }
    }

    /// Merge non-None hooks into the coordinator's active hook table.
    pub async fn set_hooks(&self, incoming: SwitchHooks) {
        let mut guard = self.hooks.write().await;
        if let Some(h) = incoming.proxy_resolver {
            guard.proxy_resolver = Some(h);
        }
        if let Some(h) = incoming.cdp_allocator {
            guard.cdp_allocator = Some(h);
        }
        if let Some(h) = incoming.seamless_dispatcher {
            guard.seamless_dispatcher = Some(h);
        }
        if let Some(h) = incoming.on_switched {
            guard.on_switched = Some(h);
        }
    }

    pub fn is_switch_in_progress(&self) -> bool {
        self.switch_in_progress.load(Ordering::SeqCst)
    }

    pub async fn switch_account(
        &self,
        request: SwitchRequest,
    ) -> ServiceResult<SwitchExecutionResult> {
        if self
            .switch_in_progress
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(SwitchErrorCode::Busy.to_service_error("已有切号任务正在进行中"));
        }
        let _busy_guard = SwitchBusyGuard(Arc::clone(&self.switch_in_progress));

        let total_start = Instant::now();
        let config = self.config_store.load();
        let mut target_account = self.account_store.load_account(&request.account_id)?;
        if target_account.pending_oauth {
            return Err(
                SwitchErrorCode::PendingOAuth.to_service_error("目标账号尚未完成 OAuth 授权")
            );
        }

        let source_account_id = self.account_store.current_account_id();
        let mut warnings: Vec<String> = Vec::new();
        if target_account.token.lacks_aicode_scope() {
            warnings.push(
                "该账号缺少 aicode 授权范围，新版 Antigravity 客户端可能会自动登出，建议重新 OAuth 授权。"
                    .to_string(),
            );
        }

        // Step 1: Prepare fresh token (60s timeout guard)
        let token_to_refresh = target_account.token.clone();
        let fresh_token = tokio::time::timeout(
            Duration::from_secs(60),
            self.oauth_service.ensure_fresh_token(&token_to_refresh),
        )
        .await
        .map_err(|_| ServiceError::Timeout("账号准备超时 (60s)".to_string()))??;
        target_account.token = fresh_token;
        let now_sec = Utc::now().timestamp();
        target_account.last_used = now_sec;

        // Step 2: Detect target & companion clients + resolve proxy settings
        let desktop_cfg_path = config.antigravity_legacy_app_path.clone();
        let ide_cfg_path = config.antigravity_app_path.clone();
        let cli_cfg_path = config.antigravity_cli_path.clone();
        let target_client = request.client;

        let (client_info, ide_info, desktop_info) = tokio::task::spawn_blocking(move || {
            let desktop = ClientDetector::detect_desktop(Some(&desktop_cfg_path));
            let ide = ClientDetector::detect_ide(Some(&ide_cfg_path));
            let target = match target_client {
                AntigravityLaunchClient::Antigravity => desktop.clone(),
                AntigravityLaunchClient::AntigravityIde => ide.clone(),
                AntigravityLaunchClient::Cli => ClientDetector::detect_agy_cli(Some(&cli_cfg_path)),
            };
            (target, ide, desktop)
        })
        .await
        .map_err(|e| ServiceError::Message(format!("客户端探测任务失败: {e}")))?;

        let hooks = self.hooks.read().await.clone();

        let target_proxy = match hooks.proxy_resolver.as_ref() {
            Some(resolver) => resolver(target_account.id.clone(), request.client).await,
            None => LaunchProxyInjection::default(),
        };
        let source_proxy = match (source_account_id.as_ref(), hooks.proxy_resolver.as_ref()) {
            (Some(src_id), Some(resolver)) => resolver(src_id.clone(), request.client).await,
            _ => LaunchProxyInjection::default(),
        };

        // Step 3: Check IDE < 2.6 DualNoRestart eligibility + proxy-restart guard
        let is_ide_legacy = request.client == AntigravityLaunchClient::AntigravityIde
            && client_info.auth_mode == ClientAuthMode::LegacyStateDb;
        let wants_dual_no_restart = is_ide_legacy
            && request.launch_after_switch
            && config.launch_on_switch
            && config.dual_switch_no_restart_enabled;
        if wants_dual_no_restart
            && (target_proxy.has_managed_proxy || source_proxy.has_managed_proxy)
        {
            self.record_history(
                &request,
                &target_account,
                false,
                0,
                true,
                Some(false),
                total_start,
                Some("proxy_guard"),
                Some(SwitchErrorCode::ProxyRestartRequired.as_str()),
                Some("存在托管代理绑定，严禁无感热切，请关闭无感切号或重启客户端生效。"),
            );
            return Err(SwitchErrorCode::ProxyRestartRequired.to_service_error(
                "存在托管代理绑定，严禁无感热切，请关闭无感切号或重启客户端生效。",
            ));
        }

        // Step 4: Snapshot running processes, companion shared-credential clients & agy hubs, then stop them
        let registry_kind = if request.client == AntigravityLaunchClient::AntigravityIde {
            InstanceRegistryKind::Ide
        } else {
            InstanceRegistryKind::Desktop
        };
        let is_default = request.user_data_dir_override.is_none();
        let user_data_dir = request
            .user_data_dir_override
            .clone()
            .unwrap_or_else(|| MacOSProcessController::default_user_data_dir(registry_kind));
        let ide_default_dir = MacOSProcessController::default_user_data_dir(InstanceRegistryKind::Ide);
        let desktop_default_dir =
            MacOSProcessController::default_user_data_dir(InstanceRegistryKind::Desktop);

        let ide_is_shared = is_default
            && client_info.auth_mode == ClientAuthMode::SystemCredential
            && ide_info.installed
            && ide_info.auth_mode == ClientAuthMode::SystemCredential;
        let desktop_is_shared = is_default
            && client_info.auth_mode == ClientAuthMode::SystemCredential
            && desktop_info.installed
            && desktop_info.auth_mode == ClientAuthMode::SystemCredential;

        let stop_ctx_client = request.client;
        let stop_ctx_client_info = client_info.clone();
        let stop_ctx_ide_info = ide_info.clone();
        let stop_ctx_desktop_info = desktop_info.clone();
        let stop_ctx_user_data_dir = user_data_dir.clone();
        let stop_ctx_ide_dir = ide_default_dir.clone();
        let stop_ctx_desk_dir = desktop_default_dir.clone();

        let stop_outcome = tokio::task::spawn_blocking(move || {
            let mut local_warnings: Vec<String> = Vec::new();
            let running_before: Vec<RunningClientProcess> =
                if stop_ctx_client == AntigravityLaunchClient::Cli {
                    Vec::new()
                } else {
                    MacOSProcessController::matching_processes(
                        registry_kind,
                        Some(&stop_ctx_user_data_dir),
                        is_default,
                    )
                };
            let preserved_debug_args = running_before
                .first()
                .map(|p| p.preserved_debug_args.clone())
                .unwrap_or_default();

            let companion_ide_before =
                if stop_ctx_client == AntigravityLaunchClient::Antigravity && ide_is_shared {
                    MacOSProcessController::matching_processes(
                        InstanceRegistryKind::Ide,
                        Some(&stop_ctx_ide_dir),
                        true,
                    )
                } else {
                    Vec::new()
                };
            let companion_desktop_before =
                if stop_ctx_client == AntigravityLaunchClient::AntigravityIde && desktop_is_shared {
                    MacOSProcessController::matching_processes(
                        InstanceRegistryKind::Desktop,
                        Some(&stop_ctx_desk_dir),
                        true,
                    )
                } else {
                    Vec::new()
                };
            let companion_ide_debug_args = companion_ide_before
                .first()
                .map(|p| p.preserved_debug_args.clone())
                .unwrap_or_default();
            let companion_desktop_debug_args = companion_desktop_before
                .first()
                .map(|p| p.preserved_debug_args.clone())
                .unwrap_or_default();

            let hubs_to_stop =
                if stop_ctx_client_info.auth_mode == ClientAuthMode::SystemCredential {
                    AgyHubController::snapshot_hubs(
                        stop_ctx_client,
                        stop_ctx_client == AntigravityLaunchClient::AntigravityIde
                            || !companion_ide_before.is_empty(),
                    )
                } else {
                    Vec::new()
                };

            let mut stopped_for_restart = false;
            let mut companion_ide_stopped = false;
            let mut companion_desktop_stopped = false;

            if stop_ctx_client != AntigravityLaunchClient::Cli && !wants_dual_no_restart {
                if is_default {
                    if let Some(ref app_path) = stop_ctx_client_info.path {
                        let running_bundle_pids =
                            MacOSProcessController::list_all_bundle_processes(app_path);
                        if !running_before.is_empty() || !running_bundle_pids.is_empty() {
                            let main_pids: Vec<i32> =
                                running_before.iter().map(|p| p.pid).collect();
                            let clean_stopped = MacOSProcessController::stop_app_bundle_completely(
                                app_path, &main_pids,
                            );
                            stopped_for_restart = true;
                            if !clean_stopped {
                                local_warnings.push(
                                    "部分 Antigravity 后台进程未能及时退出，若新账号未生效请手动重启客户端。"
                                        .to_string(),
                                );
                            }
                        }
                    }
                } else if !running_before.is_empty() {
                    let pids: Vec<i32> = running_before.iter().map(|p| p.pid).collect();
                    let _ = MacOSProcessController::stop_processes(&pids, false);
                    stopped_for_restart = true;
                }

                // Close running shared-credential companion IDE before writing shared Keychain + IDE state.vscdb
                if stop_ctx_client == AntigravityLaunchClient::Antigravity && ide_is_shared {
                    if let Some(ref ide_path) = stop_ctx_ide_info.path {
                        let ide_pids = MacOSProcessController::list_all_bundle_processes(ide_path);
                        if !companion_ide_before.is_empty() || !ide_pids.is_empty() {
                            let main_pids: Vec<i32> =
                                companion_ide_before.iter().map(|p| p.pid).collect();
                            let _ = MacOSProcessController::stop_app_bundle_completely(
                                ide_path, &main_pids,
                            );
                            companion_ide_stopped = true;
                        }
                    }
                }

                // Close running shared-credential companion Desktop before writing shared Keychain
                if stop_ctx_client == AntigravityLaunchClient::AntigravityIde && desktop_is_shared {
                    if let Some(ref desk_path) = stop_ctx_desktop_info.path {
                        let desk_pids =
                            MacOSProcessController::list_all_bundle_processes(desk_path);
                        if !companion_desktop_before.is_empty() || !desk_pids.is_empty() {
                            let main_pids: Vec<i32> =
                                companion_desktop_before.iter().map(|p| p.pid).collect();
                            let _ = MacOSProcessController::stop_app_bundle_completely(
                                desk_path, &main_pids,
                            );
                            companion_desktop_stopped = true;
                        }
                    }
                }
            }

            let mut hubs_to_restart: Vec<AgyHubProcessSnapshot> = Vec::new();
            for hub in hubs_to_stop {
                if AgyHubController::stop(&hub) {
                    hubs_to_restart.push(hub);
                }
            }

            StopPhaseOutcome {
                preserved_debug_args,
                companion_ide_debug_args,
                companion_desktop_debug_args,
                stopped_for_restart,
                companion_ide_stopped,
                companion_desktop_stopped,
                hubs_to_restart,
                warnings: local_warnings,
            }
        })
        .await
        .map_err(|e| ServiceError::Message(format!("停止客户端进程任务失败: {e}")))?;

        warnings.extend(stop_outcome.warnings);

        // Step 5: Write credentials (aligned with cockpit-tools sync_ide_profile + shared Keychain)
        let write_start = Instant::now();
        let write_account = target_account.clone();
        let write_client = request.client;
        let write_auth_mode = client_info.auth_mode;
        let write_user_data_dir = user_data_dir.clone();
        let write_ide_dir = ide_default_dir.clone();

        let write_result: ServiceResult<Option<String>> = tokio::task::spawn_blocking(move || {
            let mut written_keychain_value: Option<String> = None;
            match write_client {
                AntigravityLaunchClient::Cli => {
                    let val = MacOSCredentialService::write_shared_credentials(
                        &write_account.token,
                        Some(&write_account.email),
                        AgyCliTokenSyncPolicy::Always,
                    )?;
                    written_keychain_value = Some(val);
                }
                AntigravityLaunchClient::Antigravity => {
                    if write_auth_mode == ClientAuthMode::SystemCredential {
                        let ide_state_db = PathBuf::from(&write_ide_dir)
                            .join("User/globalStorage/state.vscdb");
                        if ide_is_shared && ide_state_db.exists() {
                            let tok = write_account.token.clone();
                            let email = write_account.email.clone();
                            StateVscdbInjector::inject(
                                &write_account,
                                &write_ide_dir,
                                true,
                                Some(|| {
                                    let val = MacOSCredentialService::write_shared_credentials(
                                        &tok,
                                        Some(&email),
                                        AgyCliTokenSyncPolicy::IfInitialized,
                                    )?;
                                    written_keychain_value = Some(val);
                                    Ok(())
                                }),
                            )?;
                        } else {
                            let val = MacOSCredentialService::write_shared_credentials(
                                &write_account.token,
                                Some(&write_account.email),
                                AgyCliTokenSyncPolicy::IfInitialized,
                            )?;
                            written_keychain_value = Some(val);
                        }
                    } else {
                        StateVscdbInjector::inject_simple(
                            &write_account,
                            &write_user_data_dir,
                            false,
                        )?;
                    }
                }
                AntigravityLaunchClient::AntigravityIde => {
                    if write_auth_mode == ClientAuthMode::SystemCredential {
                        let tok = write_account.token.clone();
                        let email = write_account.email.clone();
                        StateVscdbInjector::inject(
                            &write_account,
                            &write_user_data_dir,
                            true,
                            Some(|| {
                                let val = MacOSCredentialService::write_shared_credentials(
                                    &tok,
                                    Some(&email),
                                    AgyCliTokenSyncPolicy::IfInitialized,
                                )?;
                                written_keychain_value = Some(val);
                                Ok(())
                            }),
                        )?;
                    } else {
                        StateVscdbInjector::inject_simple(
                            &write_account,
                            &write_user_data_dir,
                            false,
                        )?;
                    }
                }
            }
            Ok(written_keychain_value)
        })
        .await
        .map_err(|e| ServiceError::Message(format!("凭据写入任务失败: {e}")))?;

        let written_keychain_value = match write_result {
            Ok(v) => v,
            Err(err) => {
                // Best-effort rollback: restart hubs and previously running clients if credential write failed
                let rb_hubs = stop_outcome.hubs_to_restart.clone();
                let rb_stopped = stop_outcome.stopped_for_restart;
                let rb_client_path = client_info.path.clone();
                let rb_is_ide = request.client == AntigravityLaunchClient::AntigravityIde;
                let rb_user_data_dir = user_data_dir.clone();
                let rb_debug_args = stop_outcome.preserved_debug_args.clone();
                let rb_comp_ide_stopped = stop_outcome.companion_ide_stopped;
                let rb_ide_path = ide_info.path.clone();
                let rb_ide_dir = ide_default_dir.clone();
                let rb_comp_ide_debug = stop_outcome.companion_ide_debug_args.clone();
                let rb_comp_desk_stopped = stop_outcome.companion_desktop_stopped;
                let rb_desk_path = desktop_info.path.clone();
                let rb_desk_dir = desktop_default_dir.clone();
                let rb_comp_desk_debug = stop_outcome.companion_desktop_debug_args.clone();

                let _ = tokio::task::spawn_blocking(move || {
                    let empty_env = BTreeMap::new();
                    let _ = AgyHubController::restart(&rb_hubs);
                    if rb_stopped {
                        if let Some(ref app_path) = rb_client_path {
                            let _ = MacOSProcessController::launch_app(
                                app_path,
                                rb_is_ide,
                                Some(&rb_user_data_dir),
                                is_default,
                                &rb_debug_args,
                                &empty_env,
                                &[],
                                &[],
                            );
                        }
                    }
                    if rb_comp_ide_stopped {
                        if let Some(ref ide_path) = rb_ide_path {
                            let _ = MacOSProcessController::launch_app(
                                ide_path,
                                true,
                                Some(&rb_ide_dir),
                                true,
                                &rb_comp_ide_debug,
                                &empty_env,
                                &[],
                                &[],
                            );
                        }
                    }
                    if rb_comp_desk_stopped {
                        if let Some(ref desk_path) = rb_desk_path {
                            let _ = MacOSProcessController::launch_app(
                                desk_path,
                                false,
                                Some(&rb_desk_dir),
                                true,
                                &rb_comp_desk_debug,
                                &empty_env,
                                &[],
                                &[],
                            );
                        }
                    }
                })
                .await;

                let write_ms = write_start.elapsed().as_millis() as i64;
                let err_msg = err.to_string();
                self.record_history(
                    &request,
                    &target_account,
                    false,
                    write_ms,
                    false,
                    None,
                    total_start,
                    Some("credential_write"),
                    Some(SwitchErrorCode::CredentialWriteFailed.as_str()),
                    Some(&err_msg),
                );
                return Err(err);
            }
        };
        let local_write_ms = write_start.elapsed().as_millis() as i64;

        // Step 6: Commit local current account & default instance bindings + config
        target_account.last_switched_at = Some(now_sec);
        let saved_account = self
            .account_store
            .save_account(&target_account, None)
            .map_err(|e| {
                SwitchErrorCode::StateSaveFailed.to_service_error(format!("保存账号状态失败: {e}"))
            })?;
        self.account_store
            .set_current_account(Some(&saved_account.id))
            .map_err(|e| {
                SwitchErrorCode::StateSaveFailed
                    .to_service_error(format!("更新当前账号指针失败: {e}"))
            })?;

        if is_default && request.client != AntigravityLaunchClient::Cli {
            if let Ok(mut snap) = self.instance_store.load(registry_kind) {
                snap.default_instance.bind_account_id = Some(saved_account.id.clone());
                let _ = self.instance_store.save(&snap, registry_kind);
            }
            if desktop_is_shared && registry_kind != InstanceRegistryKind::Desktop {
                if let Ok(mut snap) = self.instance_store.load(InstanceRegistryKind::Desktop) {
                    snap.default_instance.bind_account_id = Some(saved_account.id.clone());
                    let _ = self
                        .instance_store
                        .save(&snap, InstanceRegistryKind::Desktop);
                }
            }
            if ide_is_shared && registry_kind != InstanceRegistryKind::Ide {
                if let Ok(mut snap) = self.instance_store.load(InstanceRegistryKind::Ide) {
                    snap.default_instance.bind_account_id = Some(saved_account.id.clone());
                    let _ = self.instance_store.save(&snap, InstanceRegistryKind::Ide);
                }
            }
        }
        let req_client = request.client;
        let req_cwd = request.cli_working_dir.clone();
        let _ = self.config_store.update(|cfg| {
            cfg.last_launch_client = req_client;
            if let Some(ref cwd) = req_cwd {
                if !cwd.is_empty() {
                    cfg.last_cli_working_dir = cwd.clone();
                }
            }
        });

        // Step 7: Sync agy-powertools active account config & Desktop onboarding state + restart non-IDE hubs
        if let Err(err) = AgyPowertoolsSyncService::sync_active_account(
            &saved_account,
            written_keychain_value.as_deref(),
            None,
            None,
            None,
        ) {
            warnings.push(format!("同步 agy-powertools 生效账号失败: {err}"));
        }

        if !stop_outcome.hubs_to_restart.is_empty() {
            let hubs = stop_outcome.hubs_to_restart;
            match tokio::task::spawn_blocking(move || AgyHubController::restart(&hubs)).await {
                Ok(Ok(())) => {}
                Ok(Err(err)) => warnings.push(format!("agy --hub 重启未就绪: {err}")),
                Err(err) => warnings.push(format!("agy --hub 重启任务异常: {err}")),
            }
        }

        // Step 8: Seamless hot switch OR launch/restart target & stopped companion clients
        let mut seamless_ok: Option<bool> = None;
        let mut launched_pid: Option<i32> = None;
        let launch_only_retry = false;

        if wants_dual_no_restart {
            if let Some(ref dispatcher) = hooks.seamless_dispatcher {
                let ok = dispatcher(
                    saved_account.clone(),
                    request.trigger_type.clone(),
                    request.trigger_source.clone(),
                )
                .await;
                seamless_ok = Some(ok);
                if !ok {
                    warnings.push(
                        "扩展无感切号超时或未连接，本地凭据已写入，可重启 IDE 生效。".to_string(),
                    );
                }
            }
        } else if request.launch_after_switch || stop_outcome.stopped_for_restart {
            match self
                .launch_client_internal(
                    Some(&saved_account),
                    request.client,
                    &client_info,
                    &user_data_dir,
                    is_default,
                    &stop_outcome.preserved_debug_args,
                    &target_proxy.env,
                    &target_proxy.electron_args,
                    request.cli_working_dir.as_deref(),
                    &hooks,
                )
                .await
            {
                Ok(pid) => {
                    launched_pid = pid;
                }
                Err(err) => {
                    let err_msg = err.to_string();
                    self.record_history(
                        &request,
                        &saved_account,
                        true,
                        local_write_ms,
                        wants_dual_no_restart,
                        seamless_ok,
                        total_start,
                        Some("launch"),
                        Some(SwitchErrorCode::LaunchFailed.as_str()),
                        Some(&err_msg),
                    );
                    if let Some(ref cb) = hooks.on_switched {
                        cb(saved_account.clone(), request.client);
                    }
                    warnings.push(format!("凭据切换成功但启动客户端失败：{err_msg}"));
                    return Ok(SwitchExecutionResult {
                        account: saved_account,
                        client: request.client,
                        local_write_succeeded: true,
                        seamless_switch_used: false,
                        launched_pid: None,
                        launch_only_retry_available: true,
                        warnings,
                    });
                }
            }
        }

        // Restore any shared-credential companion client that was stopped before switching
        if stop_outcome.companion_ide_stopped {
            let _ = self
                .launch_client_internal(
                    Some(&saved_account),
                    AntigravityLaunchClient::AntigravityIde,
                    &ide_info,
                    &ide_default_dir,
                    true,
                    &stop_outcome.companion_ide_debug_args,
                    &target_proxy.env,
                    &target_proxy.electron_args,
                    None,
                    &hooks,
                )
                .await;
        }
        if stop_outcome.companion_desktop_stopped {
            let _ = self
                .launch_client_internal(
                    Some(&saved_account),
                    AntigravityLaunchClient::Antigravity,
                    &desktop_info,
                    &desktop_default_dir,
                    true,
                    &stop_outcome.companion_desktop_debug_args,
                    &target_proxy.env,
                    &target_proxy.electron_args,
                    None,
                    &hooks,
                )
                .await;
        }

        self.record_history(
            &request,
            &saved_account,
            true,
            local_write_ms,
            wants_dual_no_restart,
            seamless_ok,
            total_start,
            None,
            None,
            None,
        );
        if let Some(ref cb) = hooks.on_switched {
            cb(saved_account.clone(), request.client);
        }

        Ok(SwitchExecutionResult {
            account: saved_account,
            client: request.client,
            local_write_succeeded: true,
            seamless_switch_used: seamless_ok == Some(true),
            launched_pid,
            launch_only_retry_available: launch_only_retry,
            warnings,
        })
    }

    /// `launchOnly` retry mode: launches the current client without re-running credential switch.
    pub async fn launch_current_client(
        &self,
        client: AntigravityLaunchClient,
        user_data_dir_override: Option<String>,
        cli_working_dir: Option<String>,
    ) -> ServiceResult<Option<i32>> {
        let config = self.config_store.load();
        let cur_id = self.account_store.current_account_id();
        let account = cur_id
            .as_deref()
            .and_then(|id| self.account_store.load_account(id).ok());

        let desktop_path = config.antigravity_legacy_app_path.clone();
        let ide_path = config.antigravity_app_path.clone();
        let cli_path = config.antigravity_cli_path.clone();
        let client_info = tokio::task::spawn_blocking(move || match client {
            AntigravityLaunchClient::Antigravity => {
                ClientDetector::detect_desktop(Some(&desktop_path))
            }
            AntigravityLaunchClient::AntigravityIde => ClientDetector::detect_ide(Some(&ide_path)),
            AntigravityLaunchClient::Cli => ClientDetector::detect_agy_cli(Some(&cli_path)),
        })
        .await
        .map_err(|e| ServiceError::Message(format!("客户端探测失败: {e}")))?;

        let kind = if client == AntigravityLaunchClient::AntigravityIde {
            InstanceRegistryKind::Ide
        } else {
            InstanceRegistryKind::Desktop
        };
        let is_default = user_data_dir_override.is_none();
        let user_data_dir = user_data_dir_override
            .unwrap_or_else(|| MacOSProcessController::default_user_data_dir(kind));

        let hooks = self.hooks.read().await.clone();
        let proxy = match (account.as_ref(), hooks.proxy_resolver.as_ref()) {
            (Some(acc), Some(resolver)) => resolver(acc.id.clone(), client).await,
            _ => LaunchProxyInjection::default(),
        };

        self.launch_client_internal(
            account.as_ref(),
            client,
            &client_info,
            &user_data_dir,
            is_default,
            &[],
            &proxy.env,
            &proxy.electron_args,
            cli_working_dir.as_deref(),
            &hooks,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn launch_client_internal(
        &self,
        account: Option<&Account>,
        client: AntigravityLaunchClient,
        client_info: &InstalledClientInfo,
        user_data_dir: &str,
        is_default: bool,
        extra_args: &[String],
        proxy_env: &BTreeMap<String, String>,
        proxy_electron_args: &[String],
        cli_working_dir: Option<&str>,
        hooks: &SwitchHooks,
    ) -> ServiceResult<Option<i32>> {
        let Some(ref path) = client_info.path else {
            return Err(SwitchErrorCode::ClientNotInstalled.to_service_error("未检测到已安装的客户端"));
        };
        if !client_info.installed {
            return Err(SwitchErrorCode::ClientNotInstalled.to_service_error("未检测到已安装的客户端"));
        }

        if client == AntigravityLaunchClient::Cli {
            let cfg = self.config_store.load();
            let cwd = cli_working_dir
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if cfg.last_cli_working_dir.is_empty() {
                        dirs::home_dir()
                            .unwrap_or_else(|| PathBuf::from("."))
                            .to_string_lossy()
                            .into_owned()
                    } else {
                        cfg.last_cli_working_dir
                    }
                });
            let agy_path = path.clone();
            let env_copy = proxy_env.clone();
            let term_app = cfg.default_terminal_app;
            tokio::task::spawn_blocking(move || {
                AgyCliLauncher::open_in_terminal(&agy_path, &cwd, &env_copy, &term_app)
            })
            .await
            .map_err(|e| ServiceError::Message(format!("启动终端任务失败: {e}")))??;
            return Ok(None);
        }

        let cdp_args = if client == AntigravityLaunchClient::Antigravity {
            if let Some(ref allocator) = hooks.cdp_allocator {
                allocator(
                    user_data_dir.to_string(),
                    account.map(|a| a.email.clone()),
                )
                .await
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        let bundle_path = path.clone();
        let is_ide = client == AntigravityLaunchClient::AntigravityIde;
        let ud = user_data_dir.to_string();
        let extra = extra_args.to_vec();
        let p_env = proxy_env.clone();
        let p_args = proxy_electron_args.to_vec();

        tokio::task::spawn_blocking(move || {
            MacOSProcessController::launch_app(
                &bundle_path,
                is_ide,
                Some(&ud),
                is_default,
                &extra,
                &p_env,
                &p_args,
                &cdp_args,
            )
        })
        .await
        .map_err(|e| ServiceError::Message(format!("启动应用任务失败: {e}")))?
    }

    #[allow(clippy::too_many_arguments)]
    fn record_history(
        &self,
        request: &SwitchRequest,
        account: &Account,
        local_write_ok: bool,
        local_write_ms: i64,
        seamless_attempted: bool,
        seamless_ok: Option<bool>,
        total_start: Instant,
        error_stage: Option<&str>,
        error_code: Option<&str>,
        error_msg: Option<&str>,
    ) {
        let mut entry = SwitchHistoryEntry::new(
            account.id.clone(),
            account.email.clone(),
            request.client,
            request.trigger_type.clone(),
            request.trigger_source.clone(),
            local_write_ok,
        );
        entry.local_write_duration_ms = local_write_ms;
        entry.seamless_switch_attempted = seamless_attempted;
        entry.seamless_switch_succeeded = seamless_ok;
        entry.total_duration_ms = total_start.elapsed().as_millis() as i64;
        entry.error_stage = error_stage.map(str::to_string);
        entry.error_code = error_code.map(str::to_string);
        entry.error_message = error_msg.map(str::to_string);
        if let Some(ref meta) = request.auto_switch_meta {
            entry.auto_switch_reason = Some(meta.reason.clone());
            entry.auto_switch_threshold = meta.threshold;
            entry.auto_switch_hit_group = meta.hit_group.clone();
            entry.auto_switch_credits = meta.credits;
            entry.auto_switch_candidate_count = meta.candidate_count;
        }
        let _ = self.history_store.append_switch_history(entry);
    }
}

struct StopPhaseOutcome {
    preserved_debug_args: Vec<String>,
    companion_ide_debug_args: Vec<String>,
    companion_desktop_debug_args: Vec<String>,
    stopped_for_restart: bool,
    companion_ide_stopped: bool,
    companion_desktop_stopped: bool,
    hubs_to_restart: Vec<AgyHubProcessSnapshot>,
    warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::TokenData;
    use antigravity_core::paths::DataPaths;
    use std::fs;
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn coordinator_types_are_send_sync_and_dto_camel_case() {
        assert_send_sync::<SwitchErrorCode>();
        assert_send_sync::<AutoSwitchMeta>();
        assert_send_sync::<SwitchRequest>();
        assert_send_sync::<SwitchExecutionResult>();
        assert_send_sync::<SwitchHooks>();
        assert_send_sync::<AccountSwitchCoordinator>();

        let res = SwitchExecutionResult {
            account: Account::new("a@b.com"),
            client: AntigravityLaunchClient::Antigravity,
            local_write_succeeded: true,
            seamless_switch_used: false,
            launched_pid: Some(1234),
            launch_only_retry_available: true,
            warnings: vec![],
        };
        let json = serde_json::to_string(&res).unwrap();
        assert!(json.contains("\"localWriteSucceeded\":true"));
        assert!(json.contains("\"launchOnlyRetryAvailable\":true"));
        assert!(json.contains("\"launchedPid\":1234"));
    }

    #[tokio::test]
    async fn singleflight_busy_pending_oauth_and_proxy_restart_guard() {
        let root = std::env::temp_dir().join(format!("agv-switch-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let instance_store = Arc::new(InstanceRegistryStore::new(paths.clone()).unwrap());
        let history_store = Arc::new(WakeupAndHistoryStore::new(paths.clone()).unwrap());

        // Create a mock legacy IDE (< 2.6) bundle so DualNoRestart proxy guard triggers deterministically
        let mock_ide = root.join("Antigravity IDE.app");
        fs::create_dir_all(mock_ide.join("Contents/Resources/app")).unwrap();
        fs::write(
            mock_ide.join("Contents/Resources/app/product.json"),
            r#"{"ideVersion":"2.5.0"}"#,
        )
        .unwrap();
        config_store
            .update(|c| {
                c.antigravity_app_path = mock_ide.to_string_lossy().into_owned();
                c.launch_on_switch = true;
                c.dual_switch_no_restart_enabled = true;
            })
            .unwrap();

        let coord = AccountSwitchCoordinator::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            instance_store,
            Arc::clone(&history_store),
            None,
        );

        // 1. pending_oauth rejected with ANTIGRAVITY_ACCOUNT_PENDING_OAUTH
        let mut pending = Account::new("pending@example.com");
        pending.pending_oauth = true;
        let pending = account_store.upsert_account(pending, false).unwrap();
        let err = coord
            .switch_account(SwitchRequest::new(
                pending.id,
                AntigravityLaunchClient::AntigravityIde,
            ))
            .await
            .unwrap_err();
        assert_eq!(err.code(), Some("ANTIGRAVITY_ACCOUNT_PENDING_OAUTH"));

        // 2. Proxy restart guard rejected with ANTIGRAVITY_PROXY_RESTART_REQUIRED & recorded to history
        let mut ready = Account::new("ready@example.com");
        ready.token = TokenData::new(
            "ya29.fresh",
            "1//rt",
            3600,
            Utc::now().timestamp() + 7200, // well beyond 900s skew so no network call needed
            "Bearer",
            None,
            Some("ready@example.com".into()),
            None,
            None,
            false,
            None,
            None,
        );
        let ready = account_store.upsert_account(ready, false).unwrap();

        coord
            .set_hooks(SwitchHooks {
                proxy_resolver: Some(Arc::new(|_, _| {
                    Box::pin(async {
                        LaunchProxyInjection {
                            env: BTreeMap::new(),
                            electron_args: vec![],
                            has_managed_proxy: true,
                        }
                    })
                })),
                ..SwitchHooks::default()
            })
            .await;

        let err2 = coord
            .switch_account(SwitchRequest::new(
                ready.id.clone(),
                AntigravityLaunchClient::AntigravityIde,
            ))
            .await
            .unwrap_err();
        assert_eq!(err2.code(), Some("ANTIGRAVITY_PROXY_RESTART_REQUIRED"));

        let hist = history_store.load_switch_history();
        assert_eq!(hist.len(), 1);
        assert_eq!(
            hist[0].error_code.as_deref(),
            Some("ANTIGRAVITY_PROXY_RESTART_REQUIRED")
        );
        assert_eq!(hist[0].error_stage.as_deref(), Some("proxy_guard"));

        // 3. Singleflight busy guard
        coord.switch_in_progress.store(true, Ordering::SeqCst);
        let err3 = coord
            .switch_account(SwitchRequest::new(
                ready.id,
                AntigravityLaunchClient::AntigravityIde,
            ))
            .await
            .unwrap_err();
        assert_eq!(err3.code(), Some("ANTIGRAVITY_SWITCH_BUSY"));
        coord.switch_in_progress.store(false, Ordering::SeqCst);

        let _ = fs::remove_dir_all(&root);
    }
}
