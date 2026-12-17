//! Central Tauri host `AppState`: owns all Core stores, all Services, reactive runtime state,
//! background daemon lifecycle (`bootstrap`), and 9-step ordered `shutdown_gracefully`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use antigravity_core::domain::{
    PaidAccountRunwayEngine, PaidAccountRunwayEstimate, RunwayBurnRateWindow,
};
use antigravity_core::models::{
    Account, AntigravityLaunchClient, GeminiSpeedTestConfig, GeminiSpeedTestReport,
    IdleKeepAliveResult, ProQuotaForecastResult, QuotaCalibrationResult, SpeedTestProgressSnapshot,
    TokenUsageSnapshot,
};
use antigravity_core::paths::DataPaths;
use antigravity_core::storage::{
    AccountGroupStore, AccountStore, BatchDeleteJobRunner, ConfigStore, GroupSettingsStore,
    InstanceRegistryStore, MfaVaultStore, QuotaHistoryStore, RecycleBinStore,
    SpeedTestHistoryStore, WakeupAndHistoryStore,
};
use antigravity_services::auth::{
    AccountImportService, GoogleOAuthService, LocalAutoImportWatcher, MailPickupOtpService,
    OAuthCallbackServer,
};
use antigravity_services::backup::BackupAndWebDavService;
use antigravity_services::cdp::DesktopCdpManager;
use antigravity_services::client::{
    AccountSwitchCoordinator, AgyCliInstaller, AutoSwitchMeta, ClientDetector,
    InstalledClientInfo, InstanceManagerService, SwitchHooks, SwitchRequest,
};
use antigravity_services::integrations::{
    LocalWebSocketServer, OrcaIntegrator, T3CodeIntegrator, WebReportHttpServer,
};
use antigravity_services::network::GeminiSpeedTestService;
use antigravity_services::proxy::ProxyManagementService;
use antigravity_services::quota::{
    AgyCliQuotaFetcher, AutoSwitchExecutionResult, CloudCodeHttpClient, QuotaRefreshBatchResult,
    QuotaRefreshScheduler,
};
use antigravity_services::token_usage::{
    AccountAttributionSampler, PaginatedTokenUsageReport, RehydrateHookService,
    RehydrateHookStatus, TokenUsageAnalytics, TokenUsageQuery, TokenUsageScanner,
};
use antigravity_services::wakeup::{
    WakeupSchedulerAndVerificationService, WakeupTransportCoordinator,
};
use chrono::Utc;
use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;
use tokio_util::sync::CancellationToken;

use crate::events::{
    emit_event, emit_toast, AccountsChangedEvent, BootstrapPayload, DetectedClientsPayload,
    RefreshStatePayload, SpeedTestStatePayload, TokenSnapshotSummary, TokenUsageUpdatedEvent,
    EVENT_ACCOUNTS_CHANGED, EVENT_CLIENTS_DETECTED, EVENT_REFRESH_STATE_CHANGED,
    EVENT_TOKEN_USAGE_UPDATED,
};
use crate::tray;
use crate::updater::UpdaterManager;

/// Mutable reactive UI state mirrored to React via Tauri events & `bootstrap_state`.
pub struct RuntimeUiState {
    pub refreshing_account_ids: HashSet<String>,
    pub recently_refreshed_account_ids: HashSet<String>,
    pub is_refreshing_all: bool,
    pub switching_account_id: Option<String>,

    pub token_snapshot: TokenUsageSnapshot,
    pub default_token_report: PaginatedTokenUsageReport,
    pub calibration_result: Option<QuotaCalibrationResult>,
    pub forecast_result: Option<ProQuotaForecastResult>,
    pub runway_window: RunwayBurnRateWindow,
    pub paid_runway_estimate: PaidAccountRunwayEstimate,
    pub is_refreshing_token_usage: bool,

    pub speed_test_config: GeminiSpeedTestConfig,
    pub current_speed_test_report: Option<GeminiSpeedTestReport>,
    pub speed_test_progress: Option<SpeedTestProgressSnapshot>,
    pub is_running_speed_test: bool,
    pub speed_test_cancel: Option<CancellationToken>,

    pub idle_keep_alive_result: Option<IdleKeepAliveResult>,
    pub is_running_idle_keep_alive: bool,
    pub idle_keep_alive_elapsed: i32,
    pub idle_keep_alive_total: i32,
    pub idle_keep_alive_status_text: String,
    pub idle_keep_alive_cancel: Option<CancellationToken>,

    pub detected_system_proxy: Option<String>,
    pub desktop_client_info: Option<InstalledClientInfo>,
    pub ide_client_info: Option<InstalledClientInfo>,
    pub cli_client_info: Option<InstalledClientInfo>,

    pub active_ws_port: Option<u16>,
    pub active_report_port: Option<u16>,
    pub rehydrate_status: RehydrateHookStatus,
    pub live_token_cancel: Option<CancellationToken>,
}

impl RuntimeUiState {
    fn new(
        initial_speed_test_report: Option<GeminiSpeedTestReport>,
        detected_system_proxy: Option<String>,
        rehydrate_status: RehydrateHookStatus,
    ) -> Self {
        let now_ms = Utc::now().timestamp_millis();
        let empty_snap = TokenUsageSnapshot::default();
        let empty_report =
            TokenUsageAnalytics::query_report(&empty_snap, &TokenUsageQuery::default(), now_ms);
        Self {
            refreshing_account_ids: HashSet::new(),
            recently_refreshed_account_ids: HashSet::new(),
            is_refreshing_all: false,
            switching_account_id: None,

            token_snapshot: empty_snap,
            default_token_report: empty_report,
            calibration_result: None,
            forecast_result: None,
            runway_window: RunwayBurnRateWindow::Auto,
            paid_runway_estimate: PaidAccountRunwayEstimate::empty(now_ms),
            is_refreshing_token_usage: false,

            speed_test_config: GeminiSpeedTestConfig::default(),
            current_speed_test_report: initial_speed_test_report,
            speed_test_progress: None,
            is_running_speed_test: false,
            speed_test_cancel: None,

            idle_keep_alive_result: None,
            is_running_idle_keep_alive: false,
            idle_keep_alive_elapsed: 0,
            idle_keep_alive_total: 65,
            idle_keep_alive_status_text: String::new(),
            idle_keep_alive_cancel: None,

            detected_system_proxy,
            desktop_client_info: None,
            ide_client_info: None,
            cli_client_info: None,

            active_ws_port: None,
            active_report_port: None,
            rehydrate_status,
            live_token_cancel: None,
        }
    }
}

pub struct AppState {
    // Core stores
    pub paths: DataPaths,
    pub resources_dir: Option<PathBuf>,
    pub config_store: Arc<ConfigStore>,
    pub account_store: Arc<AccountStore>,
    pub recycle_bin_store: Arc<RecycleBinStore>,
    pub batch_delete_runner: Arc<BatchDeleteJobRunner>,
    pub account_group_store: Arc<AccountGroupStore>,
    pub group_settings_store: Arc<GroupSettingsStore>,
    pub instance_store: Arc<InstanceRegistryStore>,
    pub mfa_store: Arc<MfaVaultStore>,
    pub quota_history_store: Arc<QuotaHistoryStore>,
    pub wakeup_store: Arc<WakeupAndHistoryStore>,
    pub speed_test_history_store: Arc<SpeedTestHistoryStore>,

    // Services
    pub oauth_service: GoogleOAuthService,
    pub oauth_server: Arc<OAuthCallbackServer>,
    pub import_service: Arc<AccountImportService>,
    pub mail_otp_service: Arc<MailPickupOtpService>,
    pub local_auto_import_watcher: Arc<LocalAutoImportWatcher>,
    pub backup_service: Arc<BackupAndWebDavService>,
    pub switch_coordinator: Arc<AccountSwitchCoordinator>,
    pub agy_installer: Arc<AgyCliInstaller>,
    pub instance_manager: Arc<InstanceManagerService>,
    pub cloud_code_client: CloudCodeHttpClient,
    pub agy_quota_fetcher: Arc<AgyCliQuotaFetcher>,
    pub quota_scheduler: QuotaRefreshScheduler,
    pub token_scanner: Arc<TokenUsageScanner>,
    pub attribution_sampler: Arc<AccountAttributionSampler>,
    pub proxy_service: Arc<ProxyManagementService>,
    pub cdp_manager: DesktopCdpManager,
    pub t3_code_integrator: Arc<T3CodeIntegrator>,
    pub orca_integrator: Arc<OrcaIntegrator>,
    pub ws_server: LocalWebSocketServer,
    pub web_report_server: WebReportHttpServer,
    pub speed_test_service: Arc<GeminiSpeedTestService>,
    pub wakeup_service: WakeupSchedulerAndVerificationService,
    pub updater: Arc<UpdaterManager>,

    // Reactive UI state & host lifecycle
    pub ui: RwLock<RuntimeUiState>,
    app_handle_slot: Arc<OnceLock<AppHandle>>,
    is_quitting: AtomicBool,
    shutdown_started: AtomicBool,
}

impl AppState {
    /// Construct all stores and services using `DataPaths::resolve()` and optional bundled `resources_dir`.
    pub fn new(resources_dir: Option<PathBuf>) -> Result<Self, String> {
        let paths = DataPaths::resolve();
        paths
            .ensure_directories_exist()
            .map_err(|e| format!("初始化数据目录失败: {e}"))?;

        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let account_store = Arc::new(
            AccountStore::new(paths.clone(), None)
                .map_err(|e| format!("初始化账号存储失败: {e}"))?,
        );
        let recycle_bin_store = Arc::new(RecycleBinStore::from_account_store(Arc::clone(
            &account_store,
        )));
        let account_group_store = Arc::new(
            AccountGroupStore::new(&paths)
                .map_err(|e| format!("初始化账号分组存储失败: {e}"))?,
        );
        let group_settings_store = Arc::new(GroupSettingsStore::new(paths.clone()));
        let instance_store = Arc::new(
            InstanceRegistryStore::new(paths.clone())
                .map_err(|e| format!("初始化实例注册表失败: {e}"))?,
        );
        let mfa_store = Arc::new(
            MfaVaultStore::new(paths.clone(), account_store.crypto())
                .map_err(|e| format!("初始化 2FA 保险库失败: {e}"))?,
        );
        let quota_history_store = Arc::new(
            QuotaHistoryStore::new(&paths)
                .map_err(|e| format!("初始化配额历史库失败: {e}"))?,
        );
        let wakeup_store = Arc::new(
            WakeupAndHistoryStore::new(paths.clone())
                .map_err(|e| format!("初始化唤醒与历史存储失败: {e}"))?,
        );
        let speed_test_history_store =
            Arc::new(SpeedTestHistoryStore::with_default_limit(paths.clone()));

        let grp_for_cleanup = Arc::clone(&account_group_store);
        let batch_delete_runner = Arc::new(BatchDeleteJobRunner::new(
            paths.clone(),
            Arc::clone(&recycle_bin_store),
            Some(Arc::new(move |acc_id: &str| {
                grp_for_cleanup.remove_account_from_default_groups(acc_id);
            })),
        ));

        let oauth_service = GoogleOAuthService::new();
        let oauth_server = Arc::new(OAuthCallbackServer::new());
        let import_service = Arc::new(AccountImportService::new(
            Arc::clone(&account_store),
            Arc::clone(&account_group_store),
            Arc::clone(&group_settings_store),
            Arc::clone(&mfa_store),
            Arc::clone(&quota_history_store),
            oauth_service.clone(),
        ));
        let mail_otp_service = Arc::new(MailPickupOtpService::new());

        let app_handle_slot: Arc<OnceLock<AppHandle>> = Arc::new(OnceLock::new());
        let handle_for_watcher = Arc::clone(&app_handle_slot);
        let acc_store_for_watcher = Arc::clone(&account_store);
        let grp_store_for_watcher = Arc::clone(&account_group_store);
        let gset_for_watcher = Arc::clone(&group_settings_store);
        let wake_for_watcher = Arc::clone(&wakeup_store);
        let cfg_for_watcher = Arc::clone(&config_store);
        let local_auto_import_watcher = Arc::new(LocalAutoImportWatcher::new(
            Arc::clone(&config_store),
            oauth_service.clone(),
            Arc::clone(&account_store),
            Some(Arc::new(move |imported: Account| {
                if let Some(app) = handle_for_watcher.get() {
                    let accounts = acc_store_for_watcher
                        .list_accounts(true)
                        .unwrap_or_default();
                    let cur_id = acc_store_for_watcher.current_account_id();
                    let groups = grp_store_for_watcher
                        .load_default()
                        .map(|(_, g)| g)
                        .unwrap_or_default();
                    let gsettings = gset_for_watcher.load();
                    let switch_history = wake_for_watcher.load_switch_history();
                    let cfg = cfg_for_watcher.load();
                    let current_acc = cur_id
                        .as_deref()
                        .and_then(|id| accounts.iter().find(|a| a.id == id))
                        .or_else(|| accounts.first());
                    tray::refresh_tray_icon(app, &cfg, current_acc);
                    emit_event(
                        app,
                        EVENT_ACCOUNTS_CHANGED,
                        &AccountsChangedEvent {
                            accounts,
                            current_account_id: cur_id,
                            account_groups: groups,
                            model_group_settings: gsettings,
                            switch_history,
                        },
                    );
                    emit_toast(app, format!("已自动导入本机账号 {}", imported.email), "success");
                }
            })),
        ));

        let backup_service = Arc::new(BackupAndWebDavService::new(
            paths.clone(),
            Arc::clone(&config_store),
            Arc::clone(&account_store),
            Arc::clone(&account_group_store),
            Arc::clone(&group_settings_store),
            Arc::clone(&mfa_store),
            Arc::clone(&wakeup_store),
        ));

        let switch_coordinator = Arc::new(AccountSwitchCoordinator::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            Arc::clone(&instance_store),
            Arc::clone(&wakeup_store),
            Some(oauth_service.clone()),
        ));
        let agy_installer = Arc::new(AgyCliInstaller::new(
            paths.clone(),
            Arc::clone(&config_store),
        ));
        let instance_manager = Arc::new(InstanceManagerService::new(
            paths.clone(),
            Arc::clone(&instance_store),
            Arc::clone(&config_store),
        ));

        let cloud_code_client = CloudCodeHttpClient::new();
        let agy_quota_fetcher = Arc::new(AgyCliQuotaFetcher::new(
            paths.clone(),
            Arc::clone(&config_store),
            cloud_code_client.clone(),
        ));
        let quota_scheduler = QuotaRefreshScheduler::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            Arc::clone(&group_settings_store),
            Arc::clone(&account_group_store),
            Arc::clone(&quota_history_store),
            oauth_service.clone(),
            Arc::clone(&agy_quota_fetcher),
            cloud_code_client.clone(),
        );

        let token_scanner = Arc::new(TokenUsageScanner::new(
            Arc::clone(&config_store),
            Arc::clone(&quota_history_store),
            Arc::clone(&account_store),
        ));
        let attribution_sampler = Arc::new(AccountAttributionSampler::new(
            paths.clone(),
            Arc::clone(&account_store),
        ));

        let proxy_service = Arc::new(ProxyManagementService::new(
            paths.clone(),
            account_store.crypto().clone(),
            Arc::clone(&config_store),
            Arc::clone(&account_store),
        ));
        let cdp_manager = DesktopCdpManager::new(
            Arc::clone(&config_store),
            quota_scheduler.clone(),
            resources_dir.clone(),
        );

        let t3_code_integrator = Arc::new(T3CodeIntegrator::new(
            paths.clone(),
            account_store.crypto().clone(),
            Arc::clone(&account_store),
            Arc::clone(&proxy_service),
        ));
        let orca_integrator = Arc::new(OrcaIntegrator::new(
            paths.clone(),
            Arc::clone(&account_store),
            Arc::clone(&proxy_service),
        ));
        let ws_server = LocalWebSocketServer::new(
            paths.clone(),
            Arc::clone(&config_store),
            Arc::clone(&account_store),
            Arc::clone(&switch_coordinator),
            Arc::new(quota_scheduler.clone()),
            Arc::clone(&t3_code_integrator),
        );
        let web_report_server = WebReportHttpServer::new(
            Arc::clone(&config_store),
            Arc::clone(&account_store),
            Arc::new(quota_scheduler.clone()),
        );

        let speed_test_service = Arc::new(GeminiSpeedTestService::new());
        let wakeup_transport = WakeupTransportCoordinator::new(Arc::clone(&config_store));
        let wakeup_service = WakeupSchedulerAndVerificationService::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            Arc::clone(&wakeup_store),
            oauth_service.clone(),
            wakeup_transport,
            quota_scheduler.clone(),
        );

        let initial_speed_history = speed_test_history_store.load_all();
        let initial_report = initial_speed_history.into_iter().next();
        let detected_proxy = GeminiSpeedTestService::detect_system_proxy_summary();
        let rehydrate_status = RehydrateHookService::status(None);

        let ui = RwLock::new(RuntimeUiState::new(
            initial_report,
            detected_proxy,
            rehydrate_status,
        ));

        let updater = Arc::new(UpdaterManager::new(
            paths.clone(),
            Arc::clone(&config_store),
        ));

        Ok(Self {
            paths,
            resources_dir,
            config_store,
            account_store,
            recycle_bin_store,
            batch_delete_runner,
            account_group_store,
            group_settings_store,
            instance_store,
            mfa_store,
            quota_history_store,
            wakeup_store,
            speed_test_history_store,
            oauth_service,
            oauth_server,
            import_service,
            mail_otp_service,
            local_auto_import_watcher,
            backup_service,
            switch_coordinator,
            agy_installer,
            instance_manager,
            cloud_code_client,
            agy_quota_fetcher,
            quota_scheduler,
            token_scanner,
            attribution_sampler,
            proxy_service,
            cdp_manager,
            t3_code_integrator,
            orca_integrator,
            ws_server,
            web_report_server,
            speed_test_service,
            wakeup_service,
            updater,
            ui,
            app_handle_slot,
            is_quitting: AtomicBool::new(false),
            shutdown_started: AtomicBool::new(false),
        })
    }

    pub fn app_handle(&self) -> Option<&AppHandle> {
        self.app_handle_slot.get()
    }

    pub fn mark_quitting(&self) {
        self.is_quitting.store(true, Ordering::SeqCst);
    }

    pub fn is_quitting(&self) -> bool {
        self.is_quitting.load(Ordering::SeqCst)
    }

    pub fn bundled_rehydrate_script_path(&self) -> Option<PathBuf> {
        let dir = self.resources_dir.as_ref()?;
        let direct = dir.join(RehydrateHookService::SCRIPT_FILENAME);
        if direct.exists() {
            return Some(direct);
        }
        let nested = dir
            .join("resources")
            .join(RehydrateHookService::SCRIPT_FILENAME);
        if nested.exists() {
            return Some(nested);
        }
        None
    }

    pub fn current_account(&self) -> Option<Account> {
        let cur_id = self.account_store.current_account_id();
        let accounts = self.account_store.list_accounts(false).unwrap_or_default();
        cur_id
            .as_deref()
            .and_then(|id| accounts.iter().find(|a| a.id == id).cloned())
            .or_else(|| accounts.into_iter().next())
    }

    // MARK: - Bootstrap & Daemon Wiring

    pub async fn bootstrap(self: &Arc<Self>, app_handle: AppHandle) {
        let _ = self.app_handle_slot.set(app_handle.clone());

        // 1. Wire AccountSwitchCoordinator hooks
        let cdp = self.cdp_manager.clone();
        let ws = self.ws_server.clone();
        let attr = Arc::clone(&self.attribution_sampler);
        let state_on_switch = Arc::clone(self);
        let handle_on_switch = app_handle.clone();

        let switch_hooks = SwitchHooks::default()
            .with_proxy_manager(Arc::clone(&self.proxy_service));
        let switch_hooks = SwitchHooks {
            proxy_resolver: switch_hooks.proxy_resolver,
            cdp_allocator: Some(Arc::new(move |user_data_dir, email| {
                let cdp_c = cdp.clone();
                Box::pin(async move {
                    cdp_c
                        .allocate_args_and_attach_if_needed(&user_data_dir, email)
                        .await
                })
            })),
            seamless_dispatcher: Some(Arc::new(move |acc, trig_type, trig_src| {
                let ws_c = ws.clone();
                Box::pin(async move {
                    ws_c.request_seamless_plugin_switch(&acc, &trig_type, &trig_src)
                        .await
                })
            })),
            on_switched: Some(Arc::new(move |acc, _client| {
                let attr_c = Arc::clone(&attr);
                let ws_c = state_on_switch.ws_server.clone();
                let st_c = Arc::clone(&state_on_switch);
                let h_c = handle_on_switch.clone();
                let acc_id = acc.id.clone();
                let acc_email = acc.email.clone();
                tokio::spawn(async move {
                    attr_c.notify_account_switched();
                    ws_c.broadcast(
                        "event.account_switched",
                        json!({ "account_id": acc_id, "email": acc_email }),
                    )
                    .await;
                    st_c.emit_accounts_and_refresh_tray(&h_c);
                });
            })),
        };
        self.switch_coordinator.set_hooks(switch_hooks).await;

        // 2. Wire QuotaRefreshScheduler callbacks
        let proxy_for_quota = Arc::clone(&self.proxy_service);
        let proxy_env_resolver: antigravity_services::quota::ProxyEnvResolver =
            Arc::new(move |account_id: String| {
                let pm = Arc::clone(&proxy_for_quota);
                Box::pin(async move {
                    let inj = pm
                        .build_launch_injection(&account_id, AntigravityLaunchClient::Cli)
                        .await;
                    inj.env.into_iter().collect::<HashMap<String, String>>()
                })
            });

        let switch_for_auto = Arc::clone(&self.switch_coordinator);
        let auto_switch_handler: antigravity_services::quota::AutoSwitchHandler =
            Arc::new(move |req| {
                let coord = Arc::clone(&switch_for_auto);
                Box::pin(async move {
                    let sw_req = SwitchRequest {
                        account_id: req.to_account_id,
                        client: req.client,
                        launch_after_switch: req.launch_after_switch,
                        trigger_type: req.trigger_type,
                        trigger_source: req.trigger_source,
                        user_data_dir_override: None,
                        cli_working_dir: None,
                        auto_switch_meta: Some(AutoSwitchMeta {
                            reason: req.meta.reason,
                            threshold: req.meta.threshold,
                            hit_group: req.meta.hit_group,
                            credits: req.meta.credits,
                            candidate_count: Some(req.meta.candidate_count as i32),
                        }),
                    };
                    let res = coord.switch_account(sw_req).await?;
                    Ok(AutoSwitchExecutionResult {
                        succeeded: res.local_write_succeeded,
                        warnings: res.warnings,
                    })
                })
            });

        let handle_for_notif = app_handle.clone();
        let notification_handler: antigravity_services::quota::NotificationHandler =
            Arc::new(move |title, body| {
                let _ = handle_for_notif
                    .notification()
                    .builder()
                    .title(&title)
                    .body(&body)
                    .show();
                emit_toast(&handle_for_notif, format!("{title}: {body}"), "warning");
            });

        let state_for_quota_changed = Arc::clone(self);
        let handle_for_quota_changed = app_handle.clone();
        let on_changed: antigravity_services::quota::OnChangedHandler = Arc::new(move || {
            state_for_quota_changed.emit_accounts_and_refresh_tray(&handle_for_quota_changed);
        });

        self.quota_scheduler
            .set_callbacks(
                Some(proxy_env_resolver.clone()),
                Some(auto_switch_handler),
                Some(notification_handler),
                Some(on_changed.clone()),
            )
            .await;

        self.wakeup_service
            .set_callbacks(Some(proxy_env_resolver), Some(on_changed))
            .await;

        // 3. Initial tray refresh
        self.refresh_tray(&app_handle);

        // 4. Spawn background client detection (Desktop, IDE, CLI)
        {
            let st = Arc::clone(self);
            let handle = app_handle.clone();
            tokio::spawn(async move {
                let clients = st.detect_clients_now().await;
                emit_event(&handle, EVENT_CLIENTS_DETECTED, &clients);
            });
        }

        // 5. Start all background daemons
        self.quota_scheduler.start_timers().await;
        self.local_auto_import_watcher.start().await;
        self.backup_service.start_scheduler().await;
        self.attribution_sampler.start();
        self.wakeup_service.start().await;

        if let Ok(port) = self.ws_server.start().await {
            if port > 0 {
                if let Ok(mut ui) = self.ui.write() {
                    ui.active_ws_port = Some(port);
                }
            }
        }
        if let Ok(rport) = self.web_report_server.start().await {
            if rport > 0 {
                if let Ok(mut ui) = self.ui.write() {
                    ui.active_report_port = Some(rport);
                }
            }
        }

        // 6. Initial token usage scan + 30s live refresh loop
        self.refresh_token_usage_and_forecast(&app_handle, false)
            .await;
        self.start_live_token_loop(&app_handle);

        // 7. Post-update boot verification hook & delayed/periodic auto-updater scheduler
        self.updater
            .start_background_scheduler(app_handle, self.bundled_rehydrate_script_path());
    }

    fn start_live_token_loop(self: &Arc<Self>, app_handle: &AppHandle) {
        let cancel = CancellationToken::new();
        let child = cancel.clone();
        if let Ok(mut ui) = self.ui.write() {
            if let Some(prev) = ui.live_token_cancel.replace(cancel) {
                prev.cancel();
            }
        }
        let st = Arc::clone(self);
        let handle = app_handle.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = child.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {
                        if child.is_cancelled() {
                            break;
                        }
                        st.refresh_token_usage_and_forecast(&handle, false).await;
                    }
                }
            }
        });
    }

    /// 9-step ordered shutdown within ~900ms budget (matching `AppState.swift`).
    pub async fn shutdown_gracefully(&self) {
        if self.shutdown_started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.mark_quitting();

        let _ = tokio::time::timeout(Duration::from_millis(900), async {
            // Step 1: cancel foreground loops & active probes
            self.updater.shutdown();
            if let Ok(mut ui) = self.ui.write() {
                if let Some(c) = ui.live_token_cancel.take() {
                    c.cancel();
                }
                if let Some(c) = ui.speed_test_cancel.take() {
                    c.cancel();
                }
                if let Some(c) = ui.idle_keep_alive_cancel.take() {
                    c.cancel();
                }
            }
            self.oauth_server.cancel().await;

            // Step 2: dispose Desktop CDP enhancements (550ms internal hard cap)
            self.cdp_manager.stop_all_and_dispose().await;

            // Step 3: stop quota scheduler timers
            self.quota_scheduler.stop_timers().await;

            // Step 4: stop wakeup scheduler
            self.wakeup_service.stop().await;

            // Step 5: stop local auto-import watcher
            self.local_auto_import_watcher.stop().await;

            // Step 6: stop scheduled backup daemon
            self.backup_service.stop_scheduler().await;

            // Step 7: stop account attribution sampler
            self.attribution_sampler.stop();

            // Step 8: stop local WebSocket & Web Report servers
            self.ws_server.stop().await;
            self.web_report_server.stop().await;

            // Step 9: stop loopback proxy listeners & Mihomo process
            self.proxy_service.router.stop_all().await;
            self.proxy_service.stop_mihomo();
        })
        .await;
    }

    // MARK: - Snapshot & Event Helpers

    pub async fn detect_clients_now(&self) -> DetectedClientsPayload {
        let cfg = self.config_store.load();
        let desk_path = cfg.antigravity_legacy_app_path.clone();
        let ide_path = cfg.antigravity_app_path.clone();
        let cli_path = cfg.antigravity_cli_path.clone();

        let (desk, ide, cli) = tokio::task::spawn_blocking(move || {
            let desk = ClientDetector::detect_desktop(Some(&desk_path));
            let ide = ClientDetector::detect_ide(Some(&ide_path));
            let cli = ClientDetector::detect_agy_cli(Some(&cli_path));
            (desk, ide, cli)
        })
        .await
        .unwrap_or_else(|_| {
            (
                ClientDetector::detect_desktop(None),
                ClientDetector::detect_ide(None),
                ClientDetector::detect_agy_cli(None),
            )
        });

        if let Ok(mut ui) = self.ui.write() {
            ui.desktop_client_info = Some(desk.clone());
            ui.ide_client_info = Some(ide.clone());
            ui.cli_client_info = Some(cli.clone());
        }

        DetectedClientsPayload {
            desktop: Some(desk),
            ide: Some(ide),
            cli: Some(cli),
        }
    }

    pub fn refresh_tray(&self, app: &AppHandle) {
        let cfg = self.config_store.load();
        let cur = self.current_account();
        tray::refresh_tray_icon(app, &cfg, cur.as_ref());
    }

    pub fn emit_accounts_and_refresh_tray(&self, app: &AppHandle) {
        let accounts = self.account_store.list_accounts(true).unwrap_or_default();
        let current_account_id = self.account_store.current_account_id();
        let account_groups = self
            .account_group_store
            .load_default()
            .map(|(_, g)| g)
            .unwrap_or_default();
        let model_group_settings = self.group_settings_store.load();
        let switch_history = self.wakeup_store.load_switch_history();
        let cfg = self.config_store.load();

        let cur_acc = current_account_id
            .as_deref()
            .and_then(|id| accounts.iter().find(|a| a.id == id))
            .or_else(|| accounts.first());
        tray::refresh_tray_icon(app, &cfg, cur_acc);

        // Keep Paid Runway estimate in sync when accounts change
        self.recompute_paid_runway_inner(&accounts, current_account_id.as_deref());

        emit_event(
            app,
            EVENT_ACCOUNTS_CHANGED,
            &AccountsChangedEvent {
                accounts,
                current_account_id,
                account_groups,
                model_group_settings,
                switch_history,
            },
        );
    }

    pub fn emit_refresh_state(&self, app: &AppHandle) {
        let payload = self.build_refresh_state_payload();
        emit_event(app, EVENT_REFRESH_STATE_CHANGED, &payload);
    }

    pub fn build_refresh_state_payload(&self) -> RefreshStatePayload {
        let ui = self.ui.read().unwrap_or_else(|e| e.into_inner());
        let mut refreshing: Vec<String> = ui.refreshing_account_ids.iter().cloned().collect();
        refreshing.sort();
        let mut recent: Vec<String> = ui.recently_refreshed_account_ids.iter().cloned().collect();
        recent.sort();
        RefreshStatePayload {
            is_refreshing_all: ui.is_refreshing_all,
            refreshing_account_ids: refreshing,
            recently_refreshed_account_ids: recent,
            switching_account_id: ui.switching_account_id.clone(),
        }
    }

    pub fn build_speed_test_state_payload(&self) -> SpeedTestStatePayload {
        let history = self.speed_test_history_store.load_all();
        let ui = self.ui.read().unwrap_or_else(|e| e.into_inner());
        let current_report = ui
            .current_speed_test_report
            .clone()
            .or_else(|| history.first().cloned());
        SpeedTestStatePayload {
            config: ui.speed_test_config.clone(),
            history,
            current_report,
            progress: ui.speed_test_progress.clone(),
            is_running: ui.is_running_speed_test,
            detected_system_proxy: ui.detected_system_proxy.clone(),
            idle_keep_alive_result: ui.idle_keep_alive_result.clone(),
            is_running_idle_keep_alive: ui.is_running_idle_keep_alive,
            idle_keep_alive_elapsed: ui.idle_keep_alive_elapsed,
            idle_keep_alive_total: ui.idle_keep_alive_total,
            idle_keep_alive_status_text: ui.idle_keep_alive_status_text.clone(),
        }
    }

    pub fn build_token_snapshot_summary(snap: &TokenUsageSnapshot) -> TokenSnapshotSummary {
        TokenSnapshotSummary {
            scanned_at_ms: snap.scanned_at_ms,
            scan_duration_ms: snap.scan_duration_ms,
            scanned_roots: snap.scanned_roots.clone(),
            conversation_count: snap.conversations.len(),
            call_count: snap.calls.len(),
            exact_totals: snap.exact_totals,
            estimated_output_tokens: snap.estimated_output_tokens,
            total_cost_usd: snap.total_cost_usd,
            total_cache_savings_usd: snap.total_cache_savings_usd,
        }
    }

    pub fn build_bootstrap_payload(&self) -> BootstrapPayload {
        let config = self.config_store.load();
        let accounts = self.account_store.list_accounts(true).unwrap_or_default();
        let current_account_id = self.account_store.current_account_id();
        let account_groups = self
            .account_group_store
            .load_default()
            .map(|(_, g)| g)
            .unwrap_or_default();
        let model_group_settings = self.group_settings_store.load();
        let mfa_entries = self.mfa_store.list_entries(false).unwrap_or_default();
        let switch_history = self.wakeup_store.load_switch_history();
        let rehydrate_status = RehydrateHookService::status(None);
        if let Ok(mut ui) = self.ui.write() {
            ui.rehydrate_status = rehydrate_status.clone();
        }
        let speed_test_state = self.build_speed_test_state_payload();
        let refresh_state = self.build_refresh_state_payload();
        let cockpit_tools_detected = DataPaths::resolve_cockpit_tools_read_only().is_some();
        let installed_browsers = OAuthCallbackServer::detect_installed_browsers();

        let ui = self.ui.read().unwrap_or_else(|e| e.into_inner());
        BootstrapPayload {
            config,
            accounts,
            current_account_id,
            account_groups,
            model_group_settings,
            clients: DetectedClientsPayload {
                desktop: ui.desktop_client_info.clone(),
                ide: ui.ide_client_info.clone(),
                cli: ui.cli_client_info.clone(),
            },
            mfa_entries,
            switch_history,
            rehydrate_status,
            active_ws_port: ui.active_ws_port,
            active_report_port: ui.active_report_port,
            token_snapshot_summary: Self::build_token_snapshot_summary(&ui.token_snapshot),
            default_token_report: ui.default_token_report.clone(),
            calibration_result: ui.calibration_result.clone(),
            forecast_result: ui.forecast_result.clone(),
            runway_window: ui.runway_window,
            paid_runway_estimate: ui.paid_runway_estimate.clone(),
            speed_test_state,
            refresh_state,
            cockpit_tools_detected,
            installed_browsers,
            data_dir: self.paths.root_dir.to_string_lossy().into_owned(),
            updater_snapshot: self.updater.snapshot(),
        }
    }

    // MARK: - Token Usage & Runway Flows

    pub fn recompute_paid_runway_inner(
        &self,
        accounts: &[Account],
        current_account_id: Option<&str>,
    ) -> PaidAccountRunwayEstimate {
        let now_ms = Utc::now().timestamp_millis();
        let (calls, cal, window) = {
            let ui = self.ui.read().unwrap_or_else(|e| e.into_inner());
            (
                ui.token_snapshot.calls.clone(),
                ui.calibration_result.clone(),
                ui.runway_window,
            )
        };
        let estimate = PaidAccountRunwayEngine::estimate(
            accounts,
            &calls,
            cal.as_ref(),
            window,
            current_account_id,
            now_ms,
        );
        if let Ok(mut ui) = self.ui.write() {
            ui.paid_runway_estimate = estimate.clone();
        }
        estimate
    }

    pub async fn refresh_token_usage_and_forecast(
        &self,
        app: &AppHandle,
        force: bool,
    ) -> TokenUsageUpdatedEvent {
        {
            let mut ui = self.ui.write().unwrap_or_else(|e| e.into_inner());
            if ui.is_refreshing_token_usage {
                return TokenUsageUpdatedEvent {
                    summary: Self::build_token_snapshot_summary(&ui.token_snapshot),
                    default_report: ui.default_token_report.clone(),
                    calibration_result: ui.calibration_result.clone(),
                    forecast_result: ui.forecast_result.clone(),
                    runway_window: ui.runway_window,
                    paid_runway_estimate: ui.paid_runway_estimate.clone(),
                };
            }
            ui.is_refreshing_token_usage = true;
        }

        let spans = self.attribution_sampler.current_spans();
        let snap = self.token_scanner.scan(force, spans.clone()).await;
        let accounts = self.account_store.list_accounts(false).unwrap_or_default();
        let cur_id = self.account_store.current_account_id();
        let runway_window = self
            .ui
            .read()
            .map(|u| u.runway_window)
            .unwrap_or(RunwayBurnRateWindow::Auto);

        let scanner = Arc::clone(&self.token_scanner);
        let snap_for_compute = snap.clone();
        let (cal, forecast, default_report, runway) = tokio::task::spawn_blocking(move || {
            let (cal, forecast) =
                scanner.compute_calibration_and_forecast(&accounts, &snap_for_compute, &spans, 14);
            let default_report = TokenUsageAnalytics::query_report(
                &snap_for_compute,
                &TokenUsageQuery::default(),
                snap_for_compute.scanned_at_ms,
            );
            let runway = PaidAccountRunwayEngine::estimate(
                &accounts,
                &snap_for_compute.calls,
                Some(&cal),
                runway_window,
                cur_id.as_deref(),
                snap_for_compute.scanned_at_ms,
            );
            (cal, forecast, default_report, runway)
        })
        .await
        .unwrap_or_else(|_| {
            let now_ms = Utc::now().timestamp_millis();
            (
                QuotaCalibrationResult {
                    attribution_mode: "local_pool".to_string(),
                    cross_account_contaminated: false,
                    confidence: "low".to_string(),
                    weekly_drop: 0.0,
                    five_hour_drop: 0.0,
                    gemini_cost_usd: 0.0,
                    third_party_cost_usd: 0.0,
                    best_weekly_usd: None,
                    best_five_hour_usd: None,
                    mix_is_observed: false,
                    token_mix: Default::default(),
                    benchmarks: Vec::new(),
                    calibration_span_hours: 0.0,
                    third_party_weekly_drop: 0.0,
                    third_party_five_hour_drop: 0.0,
                    best_third_party_weekly_usd: None,
                    best_third_party_five_hour_usd: None,
                },
                ProQuotaForecastResult {
                    generated_at_ms: now_ms,
                    next_refresh_at_ms: now_ms + 3_600_000,
                    daily_demand_tokens: 0.0,
                    estimated_weekly_pool_tokens: 0.0,
                    estimated_short_pool_tokens: 0.0,
                    eligible_account_count: 0,
                    days: Vec::new(),
                    unavailable_reason: Some("计算任务异常中止".to_string()),
                },
                TokenUsageAnalytics::query_report(&snap, &TokenUsageQuery::default(), now_ms),
                PaidAccountRunwayEstimate::empty(now_ms),
            )
        });

        let summary = Self::build_token_snapshot_summary(&snap);
        let event_payload = TokenUsageUpdatedEvent {
            summary,
            default_report: default_report.clone(),
            calibration_result: Some(cal.clone()),
            forecast_result: Some(forecast.clone()),
            runway_window,
            paid_runway_estimate: runway.clone(),
        };

        {
            let mut ui = self.ui.write().unwrap_or_else(|e| e.into_inner());
            ui.token_snapshot = snap;
            ui.default_token_report = default_report;
            ui.calibration_result = Some(cal);
            ui.forecast_result = Some(forecast);
            ui.paid_runway_estimate = runway;
            ui.is_refreshing_token_usage = false;
        }

        emit_event(app, EVENT_TOKEN_USAGE_UPDATED, &event_payload);
        event_payload
    }

    // MARK: - Quota Refresh Flows (shared by Commands & Tray Menu)

    pub async fn refresh_all_quotas_flow(
        self: &Arc<Self>,
        app: &AppHandle,
    ) -> Result<QuotaRefreshBatchResult, String> {
        {
            let mut ui = self.ui.write().unwrap_or_else(|e| e.into_inner());
            if ui.is_refreshing_all {
                return Err("配额刷新正在进行中".to_string());
            }
            ui.is_refreshing_all = true;
        }
        self.emit_refresh_state(app);

        let active_ids: Vec<String> = self
            .account_store
            .list_accounts(false)
            .unwrap_or_default()
            .into_iter()
            .filter(|a| !a.disabled)
            .map(|a| a.id)
            .collect();

        let started = Instant::now();
        let res = self.quota_scheduler.refresh_all_accounts(true).await;
        let elapsed = started.elapsed();
        if elapsed < Duration::from_millis(450) {
            tokio::time::sleep(Duration::from_millis(450) - elapsed).await;
        }

        {
            let mut ui = self.ui.write().unwrap_or_else(|e| e.into_inner());
            ui.is_refreshing_all = false;
            for id in &active_ids {
                ui.recently_refreshed_account_ids.insert(id.clone());
            }
        }
        self.emit_refresh_state(app);
        self.emit_accounts_and_refresh_tray(app);
        emit_toast(
            app,
            format!(
                "刷新完成：成功 {}，失败 {}",
                res.refreshed_count, res.failed_count
            ),
            if res.failed_count == 0 {
                "success"
            } else {
                "info"
            },
        );

        self.schedule_clear_recently_refreshed(app.clone(), active_ids);
        Ok(res)
    }

    pub async fn refresh_single_account_flow(
        self: &Arc<Self>,
        app: &AppHandle,
        account_id: String,
    ) -> Result<Account, String> {
        {
            let mut ui = self.ui.write().unwrap_or_else(|e| e.into_inner());
            if ui.is_refreshing_all || ui.refreshing_account_ids.contains(&account_id) {
                return Err("该账号正在刷新配额".to_string());
            }
            ui.refreshing_account_ids.insert(account_id.clone());
        }
        self.emit_refresh_state(app);

        let started = Instant::now();
        let res = self
            .quota_scheduler
            .refresh_single_account(&account_id, true)
            .await;
        let elapsed = started.elapsed();
        if elapsed < Duration::from_millis(450) {
            tokio::time::sleep(Duration::from_millis(450) - elapsed).await;
        }

        {
            let mut ui = self.ui.write().unwrap_or_else(|e| e.into_inner());
            ui.refreshing_account_ids.remove(&account_id);
            if res.is_ok() {
                ui.recently_refreshed_account_ids.insert(account_id.clone());
            }
        }
        self.emit_refresh_state(app);
        self.emit_accounts_and_refresh_tray(app);

        if res.is_ok() {
            self.schedule_clear_recently_refreshed(app.clone(), vec![account_id]);
        }

        res.map_err(|e| e.to_string())
    }

    fn schedule_clear_recently_refreshed(
        self: &Arc<Self>,
        app: AppHandle,
        ids: Vec<String>,
    ) {
        if ids.is_empty() {
            return;
        }
        let st = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1250)).await;
            {
                let mut ui = st.ui.write().unwrap_or_else(|e| e.into_inner());
                for id in &ids {
                    ui.recently_refreshed_account_ids.remove(id);
                }
            }
            st.emit_refresh_state(&app);
        });
    }
}
