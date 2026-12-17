import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

import type {
  Account,
  AccountProxyRouteView,
  AccountsChangedEvent,
  AntigravityLaunchClient,
  AppConfig,
  BackupMigrationProgress,
  BatchDeleteJob,
  BatchImportReport,
  BootstrapPayload,
  ConversationAuditDetail,
  DetectedClientsPayload,
  ExternalImportDeepLink,
  ExtractedRefreshToken,
  GeminiSpeedTestConfig,
  GeminiSpeedTestReport,
  IdleKeepAliveFinishedEvent,
  IdleKeepAliveTickEvent,
  InstanceRegistryKind,
  InstanceViewItem,
  MfaChangedEvent,
  MfaVaultEntry,
  OAuthStartResult,
  OAuthStatusEvent,
  PaidAccountRunwayEstimate,
  PaginatedTokenUsageReport,
  QuotaRefreshBatchResult,
  RecycleBinChangedEvent,
  RecycleBinItemMeta,
  RecycleBinSnapshot,
  RefreshStatePayload,
  RefreshTokenExportFormat,
  RehydrateHookStatus,
  RunwayBurnRateWindow,
  SpeedTestFinishedEvent,
  SpeedTestProgressSnapshot,
  SpeedTestStatePayload,
  SwitchExecutionResult,
  SwitchHistoryEntry,
  ToastEvent,
  TokenUsageFilterState,
  TokenUsageQuery,
  TokenUsageUpdatedEvent,
  DownloadProgress,
  UpdateState,
  UpdaterConfig,
  UpdaterOpenDialogEvent,
  UpdaterSnapshotPayload,
  VerificationBatchRecord,
  VerificationProgressEvent,
  WakeupTaskRule,
  WebDavRemoteBackupItem,
} from '@/types/ipc';

// ============================================================================
// Event Name Constants (1:1 with `src-tauri/src/events.rs`)
// ============================================================================

export const IPC_EVENTS = {
  ACCOUNTS_CHANGED: 'accounts:changed',
  CONFIG_CHANGED: 'config:changed',
  CLIENTS_DETECTED: 'clients:detected',
  REFRESH_STATE_CHANGED: 'refresh:state_changed',
  TOKEN_USAGE_UPDATED: 'token_usage:updated',
  SPEED_TEST_PROGRESS: 'speed_test:progress',
  SPEED_TEST_FINISHED: 'speed_test:finished',
  IDLE_KEEP_ALIVE_TICK: 'speed_test:idle_keep_alive_tick',
  IDLE_KEEP_ALIVE_FINISHED: 'speed_test:idle_keep_alive_finished',
  OAUTH_STATUS: 'oauth:status',
  MFA_CHANGED: 'mfa:changed',
  RECYCLE_BIN_CHANGED: 'recycle_bin:changed',
  BACKUP_MIGRATION_PROGRESS: 'backup:migration_progress',
  DEEP_LINK_RECEIVED: 'deep_link:received',
  TOAST: 'app:toast',
  VERIFICATION_PROGRESS: 'wakeup:verification_progress',
  UPDATER_STATE_CHANGED: 'updater:state_changed',
  UPDATER_DOWNLOAD_PROGRESS: 'updater:download_progress',
  UPDATER_OPEN_DIALOG: 'updater:open_dialog',
} as const;

// ============================================================================
// Typed IPC Command Wrappers
// ============================================================================

export const ipc = {
  // App / Config / Window
  bootstrapState: (): Promise<BootstrapPayload> => invoke('bootstrap_state'),

  reloadAllData: (): Promise<BootstrapPayload> => invoke('reload_all_data'),

  getConfig: (): Promise<AppConfig> => invoke('get_config'),

  updateConfig: (config: AppConfig): Promise<AppConfig> =>
    invoke('update_config', { config }),

  detectClients: (): Promise<DetectedClientsPayload> => invoke('detect_clients'),

  handleDeepLink: (rawUrl: string): Promise<ExternalImportDeepLink | null> =>
    invoke('handle_deep_link', { rawUrl }),

  openDataDir: (): Promise<void> => invoke('open_data_dir'),

  showMainWindow: (): Promise<void> => invoke('show_main_window'),

  hideTrayPopover: (): Promise<void> => invoke('hide_tray_popover'),

  quitApp: (): Promise<void> => invoke('quit_app'),

  // Accounts & Switching
  listAccounts: (): Promise<Account[]> => invoke('list_accounts'),

  quickSwitch: (params: {
    accountId: string;
    client?: AntigravityLaunchClient;
    launchAfterSwitch?: boolean;
    cliWorkingDir?: string;
  }): Promise<SwitchExecutionResult> =>
    invoke('quick_switch', {
      accountId: params.accountId,
      client: params.client ?? null,
      launchAfterSwitch: params.launchAfterSwitch ?? null,
      cliWorkingDir: params.cliWorkingDir ?? null,
    }),

  launchCurrentClient: (
    client: AntigravityLaunchClient,
    cliWorkingDir?: string,
  ): Promise<number | null> =>
    invoke('launch_current_client', {
      client,
      cliWorkingDir: cliWorkingDir ?? null,
    }),

  switchToRecommended: (): Promise<SwitchExecutionResult> =>
    invoke('switch_to_recommended'),

  refreshAllQuotas: (): Promise<QuotaRefreshBatchResult> =>
    invoke('refresh_all_quotas'),

  refreshAccountQuota: (accountId: string): Promise<Account> =>
    invoke('refresh_account_quota', { accountId }),

  updateAccountNotesAnd2fa: (params: {
    accountId: string;
    tags: string[];
    notes?: string | null;
    twoFactorSecret?: string | null;
    phoneNumber?: string | null;
  }): Promise<Account> =>
    invoke('update_account_notes_and_2fa', {
      accountId: params.accountId,
      tags: params.tags,
      notes: params.notes ?? null,
      twoFactorSecret: params.twoFactorSecret ?? null,
      phoneNumber: params.phoneNumber ?? null,
    }),

  exportAccountsJson: (params: {
    accountIds: string[];
    includeSensitiveNotes: boolean;
    targetPath: string;
  }): Promise<number> => invoke('export_accounts_json', params),

  getSwitchHistory: (): Promise<SwitchHistoryEntry[]> =>
    invoke('get_switch_history'),

  clearSwitchHistory: (): Promise<void> => invoke('clear_switch_history'),

  buildCliLaunchCommand: (accountId: string, workingDir: string): Promise<string> =>
    invoke('build_cli_launch_command', { accountId, workingDir }),

  // Recycle Bin & Batch Delete
  listRecycleBin: (): Promise<RecycleBinSnapshot[]> => invoke('list_recycle_bin'),

  moveToRecycleBin: (accountId: string): Promise<RecycleBinItemMeta> =>
    invoke('move_to_recycle_bin', { accountId }),

  restoreFromRecycleBin: (recycleId: string): Promise<Account> =>
    invoke('restore_from_recycle_bin', { recycleId }),

  deleteRecycleBinItem: (recycleId: string): Promise<void> =>
    invoke('delete_recycle_bin_item', { recycleId }),

  exportAndClearRecycleBin: (targetPath: string): Promise<number> =>
    invoke('export_and_clear_recycle_bin', { targetPath }),

  startBatchDelete: (accountIds: string[]): Promise<BatchDeleteJob> =>
    invoke('start_batch_delete', { accountIds }),

  getBatchDeleteJob: (jobId?: string): Promise<BatchDeleteJob | null> =>
    invoke('get_batch_delete_job', { jobId: jobId ?? null }),

  pauseBatchDelete: (jobId: string): Promise<void> =>
    invoke('pause_batch_delete', { jobId }),

  resumeBatchDelete: (jobId: string): Promise<void> =>
    invoke('resume_batch_delete', { jobId }),

  retryFailedBatchDelete: (jobId: string): Promise<void> =>
    invoke('retry_failed_batch_delete', { jobId }),

  clearBatchDeleteJob: (jobId: string): Promise<void> =>
    invoke('clear_batch_delete_job', { jobId }),

  // Auth, OAuth, Import & Refresh Tokens
  oauthStartLogin: (browserPath?: string): Promise<OAuthStartResult> =>
    invoke('oauth_start_login', { browserPath: browserPath ?? null }),

  oauthCancelLogin: (): Promise<void> => invoke('oauth_cancel_login'),

  oauthSubmitManualCallback: (rawUrl: string): Promise<Account | null> =>
    invoke('oauth_submit_manual_callback', { rawUrl }),

  importFromText: (text: string): Promise<BatchImportReport> =>
    invoke('import_from_text', { text }),

  importFromFiles: (paths: string[]): Promise<BatchImportReport> =>
    invoke('import_from_files', { paths }),

  importFromCockpitTools: (): Promise<BatchImportReport> =>
    invoke('import_from_cockpit_tools'),

  importFromLocalClient: (): Promise<BatchImportReport> =>
    invoke('import_from_local_client'),

  importFromLegacyTools: (): Promise<BatchImportReport> =>
    invoke('import_from_legacy_tools'),

  extractRefreshTokens: (params: {
    accountIds?: string[] | null;
    includeLocalFallback: boolean;
    includeKeychain: boolean;
  }): Promise<ExtractedRefreshToken[]> =>
    invoke('extract_refresh_tokens', {
      accountIds: params.accountIds ?? null,
      includeLocalFallback: params.includeLocalFallback,
      includeKeychain: params.includeKeychain,
    }),

  persistRecoveredRt: (accountId: string, refreshToken: string): Promise<Account> =>
    invoke('persist_recovered_rt', { accountId, refreshToken }),

  exportRefreshTokens: (params: {
    itemsOrIds: ExtractedRefreshToken[] | string[];
    format: RefreshTokenExportFormat;
    targetPath: string;
  }): Promise<number> => invoke('export_refresh_tokens', params),

  // Token Usage & Forecast
  refreshTokenUsage: (force = false): Promise<TokenUsageUpdatedEvent> =>
    invoke('refresh_token_usage', { force }),

  queryTokenUsageReport: (
    filter: TokenUsageQuery | TokenUsageFilterState,
  ): Promise<PaginatedTokenUsageReport> =>
    invoke('query_token_usage_report', { filter }),

  loadConversationAudit: (conversationId: string): Promise<ConversationAuditDetail> =>
    invoke('load_conversation_audit', { conversationId }),

  setRunwayWindow: (window: RunwayBurnRateWindow): Promise<PaidAccountRunwayEstimate> =>
    invoke('set_runway_window', { window }),

  getRehydrateHookStatus: (): Promise<RehydrateHookStatus> =>
    invoke('get_rehydrate_hook_status'),

  setRehydrateHookEnabled: (enabled: boolean): Promise<RehydrateHookStatus> =>
    invoke('set_rehydrate_hook_enabled', { enabled }),

  // Speed Test
  getSpeedTestState: (): Promise<SpeedTestStatePayload> =>
    invoke('get_speed_test_state'),

  startSpeedTest: (config: GeminiSpeedTestConfig): Promise<void> =>
    invoke('start_speed_test', { config }),

  cancelSpeedTest: (): Promise<void> => invoke('cancel_speed_test'),

  startIdleKeepAlive: (params: {
    config: GeminiSpeedTestConfig;
    idleSeconds: number;
    customUrl?: string | null;
  }): Promise<void> =>
    invoke('start_idle_keep_alive', {
      config: params.config,
      idleSeconds: params.idleSeconds,
      customUrl: params.customUrl ?? null,
    }),

  cancelIdleKeepAlive: (): Promise<void> => invoke('cancel_idle_keep_alive'),

  refreshSystemProxy: (): Promise<string | null> => invoke('refresh_system_proxy'),

  deleteSpeedTestReport: (reportId: string): Promise<GeminiSpeedTestReport[]> =>
    invoke('delete_speed_test_report', { reportId }),

  clearSpeedTestHistory: (): Promise<void> => invoke('clear_speed_test_history'),

  formatSpeedTestMarkdown: (reportId: string): Promise<string> =>
    invoke('format_speed_test_markdown', { reportId }),

  // 2FA Vault
  listMfaEntries: (): Promise<MfaVaultEntry[]> => invoke('list_mfa_entries'),

  saveMfaEntry: (params: {
    label: string;
    issuer?: string | null;
    accountEmail?: string | null;
    secretOrUri: string;
    digits?: number | null;
    period?: number | null;
    notes?: string | null;
  }): Promise<MfaVaultEntry> =>
    invoke('save_mfa_entry', {
      label: params.label,
      issuer: params.issuer ?? null,
      accountEmail: params.accountEmail ?? null,
      secretOrUri: params.secretOrUri,
      digits: params.digits ?? null,
      period: params.period ?? null,
      notes: params.notes ?? null,
    }),

  deleteMfaEntry: (id: string): Promise<void> => invoke('delete_mfa_entry', { id }),

  parseOtpauthUri: (uri: string): Promise<MfaVaultEntry> =>
    invoke('parse_otpauth_uri', { uri }),

  // Backup & WebDAV
  createLocalBackup: (includeAccounts: boolean, includeConfig: boolean): Promise<string> =>
    invoke('create_local_backup', { includeAccounts, includeConfig }),

  restoreLocalBackup: (path: string): Promise<number> =>
    invoke('restore_local_backup', { path }),

  listWebdavBackups: (): Promise<WebDavRemoteBackupItem[]> =>
    invoke('list_webdav_backups'),

  restoreWebdavBackup: (filename: string): Promise<number> =>
    invoke('restore_webdav_backup', { filename }),

  migrateBackupDir: (targetDir: string): Promise<void> =>
    invoke('migrate_backup_dir', { targetDir }),

  cancelBackupMigration: (): Promise<void> => invoke('cancel_backup_migration'),

  // Integrations / Proxy / Instances / Wakeup
  listProxyRoutes: (): Promise<AccountProxyRouteView[]> =>
    invoke('list_proxy_routes'),

  listInstances: (kind?: InstanceRegistryKind | null): Promise<InstanceViewItem[]> =>
    invoke('list_instances', { kind: kind ?? null }),

  listWakeupRules: (): Promise<WakeupTaskRule[]> => invoke('list_wakeup_rules'),

  runBatchVerification: (accountIds: string[]): Promise<VerificationBatchRecord> =>
    invoke('run_batch_verification', { accountIds }),

  // Auto Updater
  updaterGetState: (): Promise<UpdaterSnapshotPayload> =>
    invoke('updater_get_state'),

  updaterCheck: (manual = true): Promise<UpdateState> =>
    invoke('updater_check', { manual }),

  updaterDownload: (): Promise<void> => invoke('updater_download'),

  updaterCancelDownload: (): Promise<void> => invoke('updater_cancel_download'),

  updaterInstallAndRestart: (forceCloseSidecar = false): Promise<void> =>
    invoke('updater_install_and_restart', { forceCloseSidecar }),

  updaterSkipVersion: (version: string): Promise<UpdaterConfig> =>
    invoke('updater_skip_version', { version }),

  updaterClearSkippedVersion: (): Promise<UpdaterConfig> =>
    invoke('updater_clear_skipped_version'),

  updaterRemindLater: (hours = 24): Promise<UpdaterConfig> =>
    invoke('updater_remind_later', { hours }),

  updaterSaveConfig: (config: UpdaterConfig): Promise<UpdaterConfig> =>
    invoke('updater_save_config', { config }),

  updaterOpenDialogFromTray: (): Promise<void> =>
    invoke('updater_open_dialog_from_tray'),

  updaterOpenInstallerDir: (): Promise<void> =>
    invoke('updater_open_installer_dir'),

  updaterRestartApp: (): Promise<void> => invoke('updater_restart_app'),
} as const;

// ============================================================================
// Typed Event Subscription Helpers
// ============================================================================

export const onEvent = {
  accountsChanged: (cb: (payload: AccountsChangedEvent) => void): Promise<UnlistenFn> =>
    listen<AccountsChangedEvent>(IPC_EVENTS.ACCOUNTS_CHANGED, (e) => cb(e.payload)),

  configChanged: (cb: (payload: AppConfig) => void): Promise<UnlistenFn> =>
    listen<AppConfig>(IPC_EVENTS.CONFIG_CHANGED, (e) => cb(e.payload)),

  clientsDetected: (cb: (payload: DetectedClientsPayload) => void): Promise<UnlistenFn> =>
    listen<DetectedClientsPayload>(IPC_EVENTS.CLIENTS_DETECTED, (e) => cb(e.payload)),

  refreshStateChanged: (cb: (payload: RefreshStatePayload) => void): Promise<UnlistenFn> =>
    listen<RefreshStatePayload>(IPC_EVENTS.REFRESH_STATE_CHANGED, (e) => cb(e.payload)),

  tokenUsageUpdated: (cb: (payload: TokenUsageUpdatedEvent) => void): Promise<UnlistenFn> =>
    listen<TokenUsageUpdatedEvent>(IPC_EVENTS.TOKEN_USAGE_UPDATED, (e) => cb(e.payload)),

  speedTestProgress: (cb: (payload: SpeedTestProgressSnapshot) => void): Promise<UnlistenFn> =>
    listen<SpeedTestProgressSnapshot>(IPC_EVENTS.SPEED_TEST_PROGRESS, (e) => cb(e.payload)),

  speedTestFinished: (cb: (payload: SpeedTestFinishedEvent) => void): Promise<UnlistenFn> =>
    listen<SpeedTestFinishedEvent>(IPC_EVENTS.SPEED_TEST_FINISHED, (e) => cb(e.payload)),

  idleKeepAliveTick: (cb: (payload: IdleKeepAliveTickEvent) => void): Promise<UnlistenFn> =>
    listen<IdleKeepAliveTickEvent>(IPC_EVENTS.IDLE_KEEP_ALIVE_TICK, (e) => cb(e.payload)),

  idleKeepAliveFinished: (
    cb: (payload: IdleKeepAliveFinishedEvent) => void,
  ): Promise<UnlistenFn> =>
    listen<IdleKeepAliveFinishedEvent>(IPC_EVENTS.IDLE_KEEP_ALIVE_FINISHED, (e) => cb(e.payload)),

  oauthStatus: (cb: (payload: OAuthStatusEvent) => void): Promise<UnlistenFn> =>
    listen<OAuthStatusEvent>(IPC_EVENTS.OAUTH_STATUS, (e) => cb(e.payload)),

  mfaChanged: (cb: (payload: MfaChangedEvent) => void): Promise<UnlistenFn> =>
    listen<MfaChangedEvent>(IPC_EVENTS.MFA_CHANGED, (e) => cb(e.payload)),

  recycleBinChanged: (cb: (payload: RecycleBinChangedEvent) => void): Promise<UnlistenFn> =>
    listen<RecycleBinChangedEvent>(IPC_EVENTS.RECYCLE_BIN_CHANGED, (e) => cb(e.payload)),

  backupMigrationProgress: (
    cb: (payload: BackupMigrationProgress) => void,
  ): Promise<UnlistenFn> =>
    listen<BackupMigrationProgress>(IPC_EVENTS.BACKUP_MIGRATION_PROGRESS, (e) => cb(e.payload)),

  deepLinkReceived: (cb: (payload: ExternalImportDeepLink) => void): Promise<UnlistenFn> =>
    listen<ExternalImportDeepLink>(IPC_EVENTS.DEEP_LINK_RECEIVED, (e) => cb(e.payload)),

  toast: (cb: (payload: ToastEvent) => void): Promise<UnlistenFn> =>
    listen<ToastEvent>(IPC_EVENTS.TOAST, (e) => cb(e.payload)),

  verificationProgress: (
    cb: (payload: VerificationProgressEvent) => void,
  ): Promise<UnlistenFn> =>
    listen<VerificationProgressEvent>(IPC_EVENTS.VERIFICATION_PROGRESS, (e) => cb(e.payload)),

  updaterStateChanged: (
    cb: (payload: UpdaterSnapshotPayload) => void,
  ): Promise<UnlistenFn> =>
    listen<UpdaterSnapshotPayload>(IPC_EVENTS.UPDATER_STATE_CHANGED, (e) => cb(e.payload)),

  updaterDownloadProgress: (
    cb: (payload: DownloadProgress) => void,
  ): Promise<UnlistenFn> =>
    listen<DownloadProgress>(IPC_EVENTS.UPDATER_DOWNLOAD_PROGRESS, (e) => cb(e.payload)),

  updaterOpenDialog: (
    cb: (payload: UpdaterOpenDialogEvent) => void,
  ): Promise<UnlistenFn> =>
    listen<UpdaterOpenDialogEvent>(IPC_EVENTS.UPDATER_OPEN_DIALOG, (e) => cb(e.payload)),
} as const;
