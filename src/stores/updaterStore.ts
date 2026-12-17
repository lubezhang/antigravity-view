import { create } from 'zustand';

import type {
  DownloadProgress,
  UpdateState,
  UpdaterConfig,
  UpdaterSnapshotPayload,
} from '@/types/ipc';
import { ipc, onEvent } from '@/lib/ipc';
import { useAppStore } from '@/stores/appStore';

export interface UpdaterStoreState {
  initialized: boolean;
  currentVersion: string;
  buildNumber: string;
  targetPlatform: string;
  effectiveProxySummary: string;
  releasePageUrl: string;
  state: UpdateState;
  config: UpdaterConfig | null;
  dialogOpen: boolean;
  upgradeToastShownVersion: string | null;

  applySnapshot: (snap: UpdaterSnapshotPayload) => void;
  init: () => Promise<() => void>;
  setDialogOpen: (open: boolean) => void;
  checkForUpdates: (manual?: boolean, openDialogOnResult?: boolean) => Promise<void>;
  startDownload: () => Promise<void>;
  cancelDownload: () => Promise<void>;
  installAndRestart: (forceCloseSidecar?: boolean) => Promise<void>;
  skipCurrentVersion: () => Promise<void>;
  clearSkippedVersion: () => Promise<void>;
  remindLater: (hours?: number) => Promise<void>;
  saveConfig: (patch: Partial<UpdaterConfig>) => Promise<boolean>;
  openInstallerDir: () => Promise<void>;
  restartApp: () => Promise<void>;
}

const DEFAULT_RELEASE_PAGE = 'https://github.com/lubezhang/antigravity-view/releases';

export const useUpdaterStore = create<UpdaterStoreState>((set, get) => ({
  initialized: false,
  currentVersion: '0.6.0',
  buildNumber: '1',
  targetPlatform: 'unknown',
  effectiveProxySummary: '直连',
  releasePageUrl: DEFAULT_RELEASE_PAGE,
  state: { status: 'idle' },
  config: null,
  dialogOpen: false,
  upgradeToastShownVersion: null,

  applySnapshot: (snap) => {
    const prevShown = get().upgradeToastShownVersion;
    const upgraded = snap.justUpgradedVersion;
    set({
      initialized: true,
      currentVersion: snap.currentVersion,
      buildNumber: snap.buildNumber,
      targetPlatform: snap.targetPlatform,
      effectiveProxySummary: snap.effectiveProxySummary,
      releasePageUrl: snap.releasePageUrl || DEFAULT_RELEASE_PAGE,
      state: snap.state,
      config: snap.config,
      ...(upgraded && prevShown !== upgraded
        ? { upgradeToastShownVersion: upgraded }
        : {}),
    });
    if (upgraded && prevShown !== upgraded) {
      useAppStore
        .getState()
        .showToast(`已成功更新至 Antigravity View v${upgraded}`, 'success');
    }
  },

  init: async () => {
    const unlisteners: (() => void)[] = [];
    try {
      const snap = await ipc.updaterGetState();
      get().applySnapshot(snap);
    } catch {
      // Ignore in non-Tauri browser preview
    }

    try {
      const [uState, uProgress, uOpen] = await Promise.all([
        onEvent.updaterStateChanged((snap) => {
          get().applySnapshot(snap);
        }),
        onEvent.updaterDownloadProgress((progress: DownloadProgress) => {
          set((cur) => {
            if (cur.state.status !== 'downloading') return cur;
            return {
              state: {
                ...cur.state,
                progress,
              },
            };
          });
        }),
        onEvent.updaterOpenDialog(() => {
          set({ dialogOpen: true });
        }),
      ]);
      unlisteners.push(uState, uProgress, uOpen);
    } catch {
      // Ignore outside Tauri runtime
    }

    return () => {
      unlisteners.forEach((u) => u());
    };
  },

  setDialogOpen: (open) => set({ dialogOpen: open }),

  checkForUpdates: async (manual = true, openDialogOnResult = false) => {
    const showToast = useAppStore.getState().showToast;
    try {
      const nextState = await ipc.updaterCheck(manual);
      set({ state: nextState });
      if (openDialogOnResult && (nextState.status === 'updateAvailable' || nextState.status === 'readyToInstall' || nextState.status === 'error')) {
        set({ dialogOpen: true });
      } else if (manual && nextState.status === 'upToDate') {
        showToast(`当前已是最新版本 v${get().currentVersion}`, 'success');
      } else if (manual && nextState.status === 'updateAvailable') {
        set({ dialogOpen: true });
      }
    } catch (err) {
      if (manual) {
        showToast(`检查更新失败：${String(err)}`, 'error');
      }
    }
  },

  startDownload: async () => {
    const showToast = useAppStore.getState().showToast;
    try {
      await ipc.updaterDownload();
    } catch (err) {
      showToast(`下载更新失败：${String(err)}`, 'error');
    }
  },

  cancelDownload: async () => {
    const showToast = useAppStore.getState().showToast;
    try {
      await ipc.updaterCancelDownload();
      showToast('已取消下载更新', 'info');
    } catch (err) {
      showToast(`取消下载失败：${String(err)}`, 'error');
    }
  },

  installAndRestart: async (forceCloseSidecar = false) => {
    const showToast = useAppStore.getState().showToast;
    try {
      await ipc.updaterInstallAndRestart(forceCloseSidecar);
    } catch (err) {
      showToast(`安装更新失败：${String(err)}`, 'error');
    }
  },

  skipCurrentVersion: async () => {
    const cur = get().state;
    const version =
      cur.status === 'updateAvailable' ||
      cur.status === 'downloading' ||
      cur.status === 'readyToInstall'
        ? cur.info.latestVersion
        : cur.status === 'error'
          ? cur.info?.latestVersion
          : undefined;
    if (!version) return;

    const showToast = useAppStore.getState().showToast;
    try {
      const updated = await ipc.updaterSkipVersion(version);
      set({ config: updated, dialogOpen: false });
      showToast(`已忽略版本 v${version}，下次新版本将再提醒`, 'info');
    } catch (err) {
      showToast(`忽略版本失败：${String(err)}`, 'error');
    }
  },

  clearSkippedVersion: async () => {
    const showToast = useAppStore.getState().showToast;
    try {
      const updated = await ipc.updaterClearSkippedVersion();
      set({ config: updated });
      showToast('已恢复版本更新提醒', 'success');
    } catch (err) {
      showToast(`恢复提醒失败：${String(err)}`, 'error');
    }
  },

  remindLater: async (hours = 24) => {
    const showToast = useAppStore.getState().showToast;
    try {
      const updated = await ipc.updaterRemindLater(hours);
      set({ config: updated, dialogOpen: false });
      showToast(`将在 ${hours} 小时后再次提醒`, 'info');
    } catch (err) {
      showToast(`设置稍后提醒失败：${String(err)}`, 'error');
    }
  },

  saveConfig: async (patch) => {
    const cur = get().config;
    if (!cur) return false;
    const next: UpdaterConfig = { ...cur, ...patch };
    const showToast = useAppStore.getState().showToast;
    try {
      const saved = await ipc.updaterSaveConfig(next);
      set({ config: saved });
      return true;
    } catch (err) {
      showToast(`保存更新设置失败：${String(err)}`, 'error');
      return false;
    }
  },

  openInstallerDir: async () => {
    const showToast = useAppStore.getState().showToast;
    try {
      await ipc.updaterOpenInstallerDir();
    } catch (err) {
      showToast(`打开安装包目录失败：${String(err)}`, 'error');
    }
  },

  restartApp: async () => {
    try {
      await ipc.updaterRestartApp();
    } catch {
      // ignore
    }
  },
}));
