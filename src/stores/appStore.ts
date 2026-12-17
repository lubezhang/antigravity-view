import { create } from 'zustand';
import type { UnlistenFn } from '@tauri-apps/api/event';
import { ipc, onEvent } from '@/lib/ipc';
import type {
  Account,
  AccountGroup,
  AntigravityLaunchClient,
  AppConfig,
  AppThemeMode,
  BatchDeleteJob,
  BootstrapPayload,
  DetectedClientsPayload,
  ExternalImportDeepLink,
  GeminiSpeedTestConfig,
  GeminiSpeedTestReport,
  IdleKeepAliveResult,
  InstalledBrowser,
  MfaVaultEntry,
  ModelGroupSettings,
  OAuthStatusEvent,
  PaidAccountRunwayEstimate,
  PaginatedTokenUsageReport,
  ProQuotaForecastResult,
  QuotaCalibrationResult,
  RecycleBinSnapshot,
  RefreshStatePayload,
  RehydrateHookStatus,
  RunwayBurnRateWindow,
  SpeedTestProgressSnapshot,
  SwitchHistoryEntry,
  ToastEvent,
  TokenSnapshotSummary,
} from '@/types/ipc';

export type NavSection = 'dashboard' | 'accounts' | 'tokenUsage' | 'speedTest' | 'mfaVault';
export type SettingsTabId = 'general' | 'quota' | 'backup' | 'about';

const SIDEBAR_STORAGE_KEY = 'agv.sidebarCollapsed';

function readSidebarCollapsed(): boolean {
  try {
    return typeof localStorage !== 'undefined' && localStorage.getItem(SIDEBAR_STORAGE_KEY) === '1';
  } catch {
    return false;
  }
}

export interface ActiveToast {
  id: number;
  message: string;
  kind: ToastEvent['kind'];
}

export interface AppStoreState {
  // Lifecycle
  bootstrapped: boolean;
  bootstrapError: string | null;

  // Navigation & Global UI
  selectedSection: NavSection;
  sidebarCollapsed: boolean;
  showCommandPalette: boolean;
  showSettings: boolean;
  settingsTab: SettingsTabId;
  addAccountModalOpen: boolean;
  rtExtractorModalOpen: boolean;
  rtExtractorAccountIds: string[] | null;
  pendingDeepLink: ExternalImportDeepLink | null;
  pendingSwitchConfirmAccount: Account | null;
  toast: ActiveToast | null;

  // Core Data
  dataDir: string;
  config: AppConfig | null;
  accounts: Account[];
  currentAccountId: string | null;
  accountGroups: AccountGroup[];
  modelGroupSettings: ModelGroupSettings | null;
  clients: DetectedClientsPayload;
  mfaEntries: MfaVaultEntry[];
  switchHistory: SwitchHistoryEntry[];
  rehydrateStatus: RehydrateHookStatus | null;
  activeWsPort: number | null;
  activeReportPort: number | null;
  cockpitToolsDetected: boolean;
  installedBrowsers: InstalledBrowser[];

  // Refresh & Switch Live State
  refreshState: RefreshStatePayload;
  recycleBinItems: RecycleBinSnapshot[];
  activeBatchDeleteJob: BatchDeleteJob | null;
  oauthStatus: OAuthStatusEvent | null;

  // Token Usage & Forecast
  tokenSnapshotSummary: TokenSnapshotSummary | null;
  defaultTokenReport: PaginatedTokenUsageReport | null;
  calibrationResult: QuotaCalibrationResult | null;
  forecastResult: ProQuotaForecastResult | null;
  runwayWindow: RunwayBurnRateWindow;
  paidRunwayEstimate: PaidAccountRunwayEstimate | null;
  isRefreshingTokenUsage: boolean;

  // Speed Test
  speedTestConfig: GeminiSpeedTestConfig;
  speedTestHistory: GeminiSpeedTestReport[];
  currentSpeedTestReport: GeminiSpeedTestReport | null;
  speedTestProgress: SpeedTestProgressSnapshot | null;
  isRunningSpeedTest: boolean;
  detectedSystemProxy: string | null;
  idleKeepAliveResult: IdleKeepAliveResult | null;
  isRunningIdleKeepAlive: boolean;
  idleKeepAliveElapsed: number;
  idleKeepAliveTotal: number;
  idleKeepAliveStatusText: string;

  // Actions
  init: () => Promise<() => void>;
  applyBootstrap: (payload: BootstrapPayload) => void;
  reloadAllData: () => Promise<void>;
  setSelectedSection: (section: NavSection) => void;
  toggleSidebar: () => void;
  setShowCommandPalette: (open: boolean) => void;
  setShowSettings: (open: boolean, tab?: SettingsTabId) => void;
  setSettingsTab: (tab: SettingsTabId) => void;
  openAddAccountModal: () => void;
  closeAddAccountModal: () => void;
  openRtExtractorModal: (accountIds?: string[] | null) => void;
  closeRtExtractorModal: () => void;
  setPendingSwitchConfirmAccount: (account: Account | null) => void;
  clearPendingDeepLink: () => void;
  showToast: (message: string, kind?: ToastEvent['kind']) => void;
  dismissToast: () => void;

  // Domain Actions
  updateConfig: (patch: Partial<AppConfig>) => Promise<AppConfig | null>;
  refreshAllQuotas: () => Promise<void>;
  refreshAccountQuota: (accountId: string) => Promise<void>;
  requestQuickSwitch: (account: Account) => void;
  performQuickSwitch: (
    account: Account,
    opts?: {
      client?: AntigravityLaunchClient;
      launchAfterSwitch?: boolean;
      cliWorkingDir?: string;
    },
  ) => Promise<boolean>;
  switchToRecommended: () => Promise<void>;
  refreshTokenUsage: (force?: boolean) => Promise<void>;
  setRunwayWindow: (window: RunwayBurnRateWindow) => Promise<void>;
  setRehydrateHookEnabled: (enabled: boolean) => Promise<void>;
  setSpeedTestConfig: (patch: Partial<GeminiSpeedTestConfig>) => void;
  setCurrentSpeedTestReport: (report: GeminiSpeedTestReport | null) => void;
  startSpeedTest: () => Promise<void>;
  cancelSpeedTest: () => Promise<void>;
  startIdleKeepAlive: (idleSeconds: number, customUrl?: string | null) => Promise<void>;
  cancelIdleKeepAlive: () => Promise<void>;
  refreshSystemProxy: () => Promise<void>;
  deleteSpeedTestReport: (reportId: string) => Promise<void>;
  clearSpeedTestHistory: () => Promise<void>;
  reloadMfaEntries: () => Promise<void>;
  reloadRecycleBin: () => Promise<void>;
  setActiveBatchDeleteJob: (job: BatchDeleteJob | null) => void;
}

const DEFAULT_SPEED_TEST_CONFIG: GeminiSpeedTestConfig = {
  endpoint: 'daily_cloudcode',
  networkMode: 'system_proxy',
  customProxyURL: '',
  routeLabel: '',
  expectedExitIP: '',
  stabilityDoubleRound: false,
  includeDownlinkCheck: true,
  requestTimeoutSeconds: 18,
};

let toastTimer: ReturnType<typeof setTimeout> | null = null;
let toastSeq = 0;

export function applyThemeMode(mode: AppThemeMode | undefined) {
  const root = document.documentElement;
  if (mode === 'dark') {
    root.setAttribute('data-theme', 'dark');
  } else if (mode === 'light') {
    root.setAttribute('data-theme', 'light');
  } else {
    const prefersDark =
      typeof window !== 'undefined' &&
      window.matchMedia('(prefers-color-scheme: dark)').matches;
    root.setAttribute('data-theme', prefersDark ? 'dark' : 'light');
  }
}

export const useAppStore = create<AppStoreState>((set, get) => ({
  bootstrapped: false,
  bootstrapError: null,

  selectedSection: 'dashboard',
  sidebarCollapsed: readSidebarCollapsed(),
  showCommandPalette: false,
  showSettings: false,
  settingsTab: 'general',
  addAccountModalOpen: false,
  rtExtractorModalOpen: false,
  rtExtractorAccountIds: null,
  pendingDeepLink: null,
  pendingSwitchConfirmAccount: null,
  toast: null,

  dataDir: '',
  config: null,
  accounts: [],
  currentAccountId: null,
  accountGroups: [],
  modelGroupSettings: null,
  clients: {},
  mfaEntries: [],
  switchHistory: [],
  rehydrateStatus: null,
  activeWsPort: null,
  activeReportPort: null,
  cockpitToolsDetected: false,
  installedBrowsers: [],

  refreshState: {
    isRefreshingAll: false,
    refreshingAccountIds: [],
    recentlyRefreshedAccountIds: [],
  },
  recycleBinItems: [],
  activeBatchDeleteJob: null,
  oauthStatus: null,

  tokenSnapshotSummary: null,
  defaultTokenReport: null,
  calibrationResult: null,
  forecastResult: null,
  runwayWindow: 'auto',
  paidRunwayEstimate: null,
  isRefreshingTokenUsage: false,

  speedTestConfig: DEFAULT_SPEED_TEST_CONFIG,
  speedTestHistory: [],
  currentSpeedTestReport: null,
  speedTestProgress: null,
  isRunningSpeedTest: false,
  detectedSystemProxy: null,
  idleKeepAliveResult: null,
  isRunningIdleKeepAlive: false,
  idleKeepAliveElapsed: 0,
  idleKeepAliveTotal: 65,
  idleKeepAliveStatusText: '',

  applyBootstrap: (p) => {
    applyThemeMode(p.config.themeMode);
    if (p.updaterSnapshot) {
      const snap = p.updaterSnapshot;
      void import('@/stores/updaterStore').then(({ useUpdaterStore }) => {
        useUpdaterStore.getState().applySnapshot(snap);
      });
    }
    set({
      bootstrapped: true,
      bootstrapError: null,
      dataDir: p.dataDir,
      config: p.config,
      accounts: p.accounts,
      currentAccountId: p.currentAccountId ?? null,
      accountGroups: p.accountGroups,
      modelGroupSettings: p.modelGroupSettings,
      clients: p.clients,
      mfaEntries: p.mfaEntries,
      switchHistory: p.switchHistory,
      rehydrateStatus: p.rehydrateStatus,
      activeWsPort: p.activeWsPort ?? null,
      activeReportPort: p.activeReportPort ?? null,
      tokenSnapshotSummary: p.tokenSnapshotSummary,
      defaultTokenReport: p.defaultTokenReport,
      calibrationResult: p.calibrationResult ?? null,
      forecastResult: p.forecastResult ?? null,
      runwayWindow: p.runwayWindow,
      paidRunwayEstimate: p.paidRunwayEstimate,
      speedTestConfig: p.speedTestState.config,
      speedTestHistory: p.speedTestState.history,
      currentSpeedTestReport: p.speedTestState.currentReport ?? p.speedTestState.history[0] ?? null,
      speedTestProgress: p.speedTestState.progress ?? null,
      isRunningSpeedTest: p.speedTestState.isRunning,
      detectedSystemProxy: p.speedTestState.detectedSystemProxy ?? null,
      idleKeepAliveResult: p.speedTestState.idleKeepAliveResult ?? null,
      isRunningIdleKeepAlive: p.speedTestState.isRunningIdleKeepAlive,
      idleKeepAliveElapsed: p.speedTestState.idleKeepAliveElapsed,
      idleKeepAliveTotal: p.speedTestState.idleKeepAliveTotal,
      idleKeepAliveStatusText: p.speedTestState.idleKeepAliveStatusText,
      refreshState: p.refreshState,
      cockpitToolsDetected: p.cockpitToolsDetected,
      installedBrowsers: p.installedBrowsers,
    });
  },

  init: async () => {
    const unlisteners: UnlistenFn[] = [];
    const mediaQuery = window.matchMedia('(prefers-color-scheme: dark)');
    const onThemeChange = () => {
      const cfg = get().config;
      if (!cfg || cfg.themeMode === 'system') {
        applyThemeMode('system');
      }
    };
    mediaQuery.addEventListener('change', onThemeChange);

    try {
      const [
        uAccounts,
        uConfig,
        uClients,
        uRefresh,
        uToken,
        uStProg,
        uStFin,
        uKaTick,
        uKaFin,
        uOauth,
        uMfa,
        uBin,
        uDeep,
        uToast,
      ] = await Promise.all([
        onEvent.accountsChanged((ev) =>
          set({
            accounts: ev.accounts,
            currentAccountId: ev.currentAccountId ?? null,
            accountGroups: ev.accountGroups,
            modelGroupSettings: ev.modelGroupSettings,
            switchHistory: ev.switchHistory,
          }),
        ),
        onEvent.configChanged((cfg) => {
          applyThemeMode(cfg.themeMode);
          set({ config: cfg });
        }),
        onEvent.clientsDetected((clients) => set({ clients })),
        onEvent.refreshStateChanged((refreshState) => set({ refreshState })),
        onEvent.tokenUsageUpdated((ev) =>
          set({
            tokenSnapshotSummary: ev.summary,
            defaultTokenReport: ev.defaultReport,
            calibrationResult: ev.calibrationResult ?? null,
            forecastResult: ev.forecastResult ?? null,
            runwayWindow: ev.runwayWindow,
            paidRunwayEstimate: ev.paidRunwayEstimate,
            isRefreshingTokenUsage: false,
          }),
        ),
        onEvent.speedTestProgress((snap) =>
          set({ speedTestProgress: snap, isRunningSpeedTest: true }),
        ),
        onEvent.speedTestFinished((ev) => {
          set((s) => ({
            isRunningSpeedTest: false,
            speedTestProgress: null,
            speedTestHistory: ev.history,
            currentSpeedTestReport: ev.report ?? s.currentSpeedTestReport,
          }));
          if (ev.error) {
            get().showToast(`测速失败：${ev.error}`, 'error');
          } else if (ev.cancelled) {
            get().showToast('测速已取消', 'info');
          } else if (ev.report) {
            get().showToast(`测速完成：综合评级 ${ev.report.grade}`, 'success');
          }
        }),
        onEvent.idleKeepAliveTick((ev) =>
          set({
            isRunningIdleKeepAlive: ev.running,
            idleKeepAliveElapsed: ev.elapsed,
            idleKeepAliveTotal: ev.total,
            idleKeepAliveStatusText: ev.statusText,
          }),
        ),
        onEvent.idleKeepAliveFinished((ev) => {
          set({
            isRunningIdleKeepAlive: false,
            idleKeepAliveResult: ev.result ?? null,
            idleKeepAliveStatusText: '',
          });
          if (ev.error) {
            get().showToast(`保活探测失败：${ev.error}`, 'error');
          } else if (ev.cancelled) {
            get().showToast('静默保活探测已取消', 'info');
          }
        }),
        onEvent.oauthStatus((ev) => set({ oauthStatus: ev })),
        onEvent.mfaChanged((ev) => set({ mfaEntries: ev.entries })),
        onEvent.recycleBinChanged((ev) =>
          set({
            recycleBinItems: ev.items,
            activeBatchDeleteJob: ev.activeJob ?? null,
          }),
        ),
        onEvent.deepLinkReceived((dl) => {
          set({ pendingDeepLink: dl, selectedSection: 'accounts' });
          if (!dl.autoSubmit) {
            set({ addAccountModalOpen: true });
          }
        }),
        onEvent.toast((t) => get().showToast(t.message, t.kind)),
      ]);
      unlisteners.push(
        uAccounts,
        uConfig,
        uClients,
        uRefresh,
        uToken,
        uStProg,
        uStFin,
        uKaTick,
        uKaFin,
        uOauth,
        uMfa,
        uBin,
        uDeep,
        uToast,
      );
    } catch {
      // Running in non-Tauri browser preview
    }

    try {
      const payload = await ipc.bootstrapState();
      get().applyBootstrap(payload);
    } catch (err) {
      set({
        bootstrapped: true,
        bootstrapError: err instanceof Error ? err.message : String(err),
      });
    }

    return () => {
      mediaQuery.removeEventListener('change', onThemeChange);
      for (const u of unlisteners) {
        u();
      }
    };
  },

  reloadAllData: async () => {
    const payload = await ipc.reloadAllData();
    get().applyBootstrap(payload);
  },

  setSelectedSection: (selectedSection) => set({ selectedSection }),
  toggleSidebar: () => {
    const next = !get().sidebarCollapsed;
    try {
      localStorage.setItem(SIDEBAR_STORAGE_KEY, next ? '1' : '0');
    } catch {
      // ignore persistence failures
    }
    set({ sidebarCollapsed: next });
  },
  setShowCommandPalette: (showCommandPalette) => set({ showCommandPalette }),
  setShowSettings: (showSettings, tab) =>
    set((cur) => ({
      showSettings,
      settingsTab: tab ?? cur.settingsTab,
    })),
  setSettingsTab: (settingsTab) => set({ settingsTab }),
  openAddAccountModal: () => set({ addAccountModalOpen: true }),
  closeAddAccountModal: () => set({ addAccountModalOpen: false, oauthStatus: null }),
  openRtExtractorModal: (accountIds = null) =>
    set({ rtExtractorModalOpen: true, rtExtractorAccountIds: accountIds }),
  closeRtExtractorModal: () =>
    set({ rtExtractorModalOpen: false, rtExtractorAccountIds: null }),
  setPendingSwitchConfirmAccount: (pendingSwitchConfirmAccount) =>
    set({ pendingSwitchConfirmAccount }),
  clearPendingDeepLink: () => set({ pendingDeepLink: null }),

  showToast: (message, kind = 'success') => {
    if (toastTimer) clearTimeout(toastTimer);
    const id = ++toastSeq;
    set({ toast: { id, message, kind } });
    toastTimer = setTimeout(() => {
      if (get().toast?.id === id) {
        set({ toast: null });
      }
    }, 3500);
  },
  dismissToast: () => {
    if (toastTimer) clearTimeout(toastTimer);
    set({ toast: null });
  },

  updateConfig: async (patch) => {
    const cur = get().config;
    if (!cur) return null;
    const next: AppConfig = { ...cur, ...patch };
    applyThemeMode(next.themeMode);
    set({ config: next });
    try {
      const saved = await ipc.updateConfig(next);
      applyThemeMode(saved.themeMode);
      set({ config: saved });
      return saved;
    } catch (err) {
      set({ config: cur });
      applyThemeMode(cur.themeMode);
      get().showToast(`保存配置失败：${String(err)}`, 'error');
      return null;
    }
  },

  refreshAllQuotas: async () => {
    if (get().refreshState.isRefreshingAll) return;
    try {
      const res = await ipc.refreshAllQuotas();
      get().showToast(
        res.failedCount > 0
          ? `配额刷新完成：成功 ${res.refreshedCount}，失败 ${res.failedCount}`
          : `已刷新全部 ${res.refreshedCount} 个账号配额`,
        res.failedCount > 0 ? 'warning' : 'success',
      );
    } catch (err) {
      get().showToast(`刷新全部配额失败：${String(err)}`, 'error');
    }
  },

  refreshAccountQuota: async (accountId) => {
    try {
      await ipc.refreshAccountQuota(accountId);
    } catch (err) {
      get().showToast(`刷新配额失败：${String(err)}`, 'error');
    }
  },

  requestQuickSwitch: (account) => {
    set({ pendingSwitchConfirmAccount: account });
  },

  performQuickSwitch: async (account, opts) => {
    set({ pendingSwitchConfirmAccount: null });
    try {
      const res = await ipc.quickSwitch({
        accountId: account.id,
        client: opts?.client,
        launchAfterSwitch: opts?.launchAfterSwitch,
        cliWorkingDir: opts?.cliWorkingDir,
      });
      if (res.warnings && res.warnings.length > 0) {
        get().showToast(`已切换至 ${account.email}（${res.warnings[0]}）`, 'warning');
      } else {
        get().showToast(`已切换至 ${account.email}`, 'success');
      }
      return true;
    } catch (err) {
      get().showToast(`切换失败：${String(err)}`, 'error');
      return false;
    }
  },

  switchToRecommended: async () => {
    try {
      const res = await ipc.switchToRecommended();
      get().showToast(`已智能切换至推荐账号 ${res.account.email}`, 'success');
    } catch (err) {
      get().showToast(`智能切换失败：${String(err)}`, 'error');
    }
  },

  refreshTokenUsage: async (force = false) => {
    set({ isRefreshingTokenUsage: true });
    try {
      const ev = await ipc.refreshTokenUsage(force);
      set({
        tokenSnapshotSummary: ev.summary,
        defaultTokenReport: ev.defaultReport,
        calibrationResult: ev.calibrationResult ?? null,
        forecastResult: ev.forecastResult ?? null,
        runwayWindow: ev.runwayWindow,
        paidRunwayEstimate: ev.paidRunwayEstimate,
        isRefreshingTokenUsage: false,
      });
    } catch (err) {
      set({ isRefreshingTokenUsage: false });
      get().showToast(`扫描 Token 用量失败：${String(err)}`, 'error');
    }
  },

  setRunwayWindow: async (window) => {
    set({ runwayWindow: window });
    try {
      const est = await ipc.setRunwayWindow(window);
      set({ paidRunwayEstimate: est });
    } catch (err) {
      get().showToast(`切换续航窗口失败：${String(err)}`, 'error');
    }
  },

  setRehydrateHookEnabled: async (enabled) => {
    try {
      const status = await ipc.setRehydrateHookEnabled(enabled);
      set({ rehydrateStatus: status });
      get().showToast(
        enabled ? '已启用 Post-Compact Rehydrate Hook' : '已停用 Rehydrate Hook',
        'success',
      );
    } catch (err) {
      get().showToast(`更新 Hook 失败：${String(err)}`, 'error');
    }
  },

  setSpeedTestConfig: (patch) =>
    set((s) => ({ speedTestConfig: { ...s.speedTestConfig, ...patch } })),

  setCurrentSpeedTestReport: (currentSpeedTestReport) =>
    set({ currentSpeedTestReport }),

  startSpeedTest: async () => {
    const cfg = get().speedTestConfig;
    set({ isRunningSpeedTest: true, speedTestProgress: null });
    try {
      await ipc.startSpeedTest(cfg);
    } catch (err) {
      set({ isRunningSpeedTest: false });
      get().showToast(`启动测速失败：${String(err)}`, 'error');
    }
  },

  cancelSpeedTest: async () => {
    try {
      await ipc.cancelSpeedTest();
    } catch {
      // ignore
    }
  },

  startIdleKeepAlive: async (idleSeconds, customUrl) => {
    const cfg = get().speedTestConfig;
    set({
      isRunningIdleKeepAlive: true,
      idleKeepAliveElapsed: 0,
      idleKeepAliveTotal: idleSeconds,
      idleKeepAliveResult: null,
      idleKeepAliveStatusText: '正在建立连接…',
    });
    try {
      await ipc.startIdleKeepAlive({
        config: cfg,
        idleSeconds,
        customUrl: customUrl ?? null,
      });
    } catch (err) {
      set({ isRunningIdleKeepAlive: false, idleKeepAliveStatusText: '' });
      get().showToast(`启动静默保活探测失败：${String(err)}`, 'error');
    }
  },

  cancelIdleKeepAlive: async () => {
    try {
      await ipc.cancelIdleKeepAlive();
    } catch {
      // ignore
    }
  },

  refreshSystemProxy: async () => {
    try {
      const p = await ipc.refreshSystemProxy();
      set({ detectedSystemProxy: p });
    } catch {
      // ignore
    }
  },

  deleteSpeedTestReport: async (reportId) => {
    try {
      const history = await ipc.deleteSpeedTestReport(reportId);
      set((s) => ({
        speedTestHistory: history,
        currentSpeedTestReport:
          s.currentSpeedTestReport?.id === reportId
            ? (history[0] ?? null)
            : s.currentSpeedTestReport,
      }));
    } catch (err) {
      get().showToast(`删除报告失败：${String(err)}`, 'error');
    }
  },

  clearSpeedTestHistory: async () => {
    try {
      await ipc.clearSpeedTestHistory();
      set({ speedTestHistory: [], currentSpeedTestReport: null });
      get().showToast('已清空测速历史', 'success');
    } catch (err) {
      get().showToast(`清空测速历史失败：${String(err)}`, 'error');
    }
  },

  reloadMfaEntries: async () => {
    try {
      const entries = await ipc.listMfaEntries();
      set({ mfaEntries: entries });
    } catch {
      // ignore
    }
  },

  reloadRecycleBin: async () => {
    try {
      const items = await ipc.listRecycleBin();
      set({ recycleBinItems: items });
    } catch {
      // ignore
    }
  },

  setActiveBatchDeleteJob: (activeBatchDeleteJob) => set({ activeBatchDeleteJob }),
}));
