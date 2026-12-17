import { useEffect, useState, type ReactNode } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import {
  ArrowDownToLine,
  Check,
  Cloud,
  Database,
  ExternalLink,
  FolderOpen,
  Globe,
  Info,
  Monitor,
  Moon,
  RefreshCw,
  ShieldCheck,
  Sliders,
  Sun,
} from 'lucide-react';
import type {
  AppConfig,
  AppThemeMode,
  AutoSwitchConfig,
  DesktopLayoutPreset,
  DesktopPermissionPreset,
  MenuBarQuotaLayout,
  UpdaterConfig,
  WebDavRemoteBackupItem,
} from '@/types/ipc';
import { ipc } from '@/lib/ipc';
import { useAppStore, type SettingsTabId } from '@/stores/appStore';
import { useUpdaterStore } from '@/stores/updaterStore';
import { AppBrandIcon } from '@/components/icons/BrandIcons';
import { GlassSelect, Modal, SegmentedControl, SpinnerIcon } from '@/components/ui/Primitives';
import { StatusPill } from '@/components/ui/TierBadge';

type SettingsTab = SettingsTabId;

const TAB_OPTIONS: { value: SettingsTab; label: string }[] = [
  { value: 'general', label: '常用' },
  { value: 'quota', label: '配额与切号' },
  { value: 'backup', label: '数据与备份' },
  { value: 'about', label: '关于与更新' },
];

const THEME_OPTIONS: { value: AppThemeMode; label: string; icon: ReactNode }[] = [
  { value: 'system', label: '跟随系统', icon: <Monitor size={12.5} /> },
  { value: 'light', label: '浅色', icon: <Sun size={12.5} /> },
  { value: 'dark', label: '深色', icon: <Moon size={12.5} /> },
];

export function SettingsDialog() {
  const open = useAppStore((s) => s.showSettings);
  const setOpen = useAppStore((s) => s.setShowSettings);
  const tab = useAppStore((s) => s.settingsTab);
  const setTab = useAppStore((s) => s.setSettingsTab);
  const config = useAppStore((s) => s.config);
  const updateConfig = useAppStore((s) => s.updateConfig);
  const clients = useAppStore((s) => s.clients);
  const dataDir = useAppStore((s) => s.dataDir);
  const reloadAllData = useAppStore((s) => s.reloadAllData);
  const showToast = useAppStore((s) => s.showToast);

  const updaterState = useUpdaterStore((s) => s.state);
  const updaterConfig = useUpdaterStore((s) => s.config);
  const currentVersion = useUpdaterStore((s) => s.currentVersion);
  const buildNumber = useUpdaterStore((s) => s.buildNumber);
  const targetPlatform = useUpdaterStore((s) => s.targetPlatform);
  const effectiveProxySummary = useUpdaterStore((s) => s.effectiveProxySummary);
  const releasePageUrl = useUpdaterStore((s) => s.releasePageUrl);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const saveUpdaterConfig = useUpdaterStore((s) => s.saveConfig);
  const clearSkippedVersion = useUpdaterStore((s) => s.clearSkippedVersion);
  const setUpdaterDialogOpen = useUpdaterStore((s) => s.setDialogOpen);
  const installAndRestart = useUpdaterStore((s) => s.installAndRestart);

  const [creatingBackup, setCreatingBackup] = useState(false);
  const [loadingWebDav, setLoadingWebDav] = useState(false);
  const [restoringFile, setRestoringFile] = useState<string | null>(null);
  const [webdavBackups, setWebdavBackups] = useState<WebDavRemoteBackupItem[]>([]);
  const [mirrorDraft, setMirrorDraft] = useState('');
  const [proxyDraft, setProxyDraft] = useState('');
  const [savingNetUpdater, setSavingNetUpdater] = useState(false);

  const activeUpdaterCfg: UpdaterConfig | undefined = updaterConfig ?? config?.updater;

  useEffect(() => {
    if (!open || !activeUpdaterCfg) return;
    setMirrorDraft(activeUpdaterCfg.customMirrorPrefix);
    setProxyDraft(activeUpdaterCfg.customProxyUrl);
  }, [open, activeUpdaterCfg?.customMirrorPrefix, activeUpdaterCfg?.customProxyUrl]);

  if (!config || !activeUpdaterCfg) return null;

  const patch = (partial: Partial<AppConfig>) => {
    void updateConfig(partial);
  };

  const patchAutoSwitch = (partial: Partial<AutoSwitchConfig>) => {
    void updateConfig({ autoSwitch: { ...config.autoSwitch, ...partial } });
  };

  const patchBackup = (partial: Partial<AppConfig['scheduledBackup']>) => {
    void updateConfig({
      scheduledBackup: { ...config.scheduledBackup, ...partial },
    });
  };

  const patchWebDav = (partial: Partial<AppConfig['webdav']>) => {
    void updateConfig({ webdav: { ...config.webdav, ...partial } });
  };

  const patchUpdater = (partial: Partial<UpdaterConfig>) => {
    void saveUpdaterConfig(partial);
  };

  const netDraftDirty =
    mirrorDraft.trim() !== activeUpdaterCfg.customMirrorPrefix.trim() ||
    proxyDraft.trim() !== activeUpdaterCfg.customProxyUrl.trim();

  const handleSaveUpdaterNetwork = async () => {
    if (savingNetUpdater) return;
    setSavingNetUpdater(true);
    try {
      const ok = await saveUpdaterConfig({
        customMirrorPrefix: mirrorDraft.trim(),
        customProxyUrl: proxyDraft.trim(),
      });
      if (ok) {
        showToast('更新网络与镜像设置已保存', 'success');
      }
    } finally {
      setSavingNetUpdater(false);
    }
  };

  const handleResetUpdaterNetwork = async () => {
    if (savingNetUpdater) return;
    setSavingNetUpdater(true);
    try {
      const ok = await saveUpdaterConfig({
        customMirrorPrefix: '',
        customProxyUrl: '',
      });
      if (ok) {
        setMirrorDraft('');
        setProxyDraft('');
        showToast('已恢复默认更新网络设置', 'info');
      }
    } finally {
      setSavingNetUpdater(false);
    }
  };

  const hasAnyClient =
    Boolean(clients.desktop?.installed) ||
    Boolean(clients.ide?.installed) ||
    Boolean(clients.cli?.installed);

  const handleCreateBackup = async () => {
    if (creatingBackup) return;
    setCreatingBackup(true);
    try {
      const path = await ipc.createLocalBackup(true, true);
      const name = path.split(/[/\\]/).pop() ?? path;
      showToast(`备份完成：${name}`, 'success');
    } catch (err) {
      showToast(`备份失败：${String(err)}`, 'error');
    } finally {
      setCreatingBackup(false);
    }
  };

  const handleListWebDav = async () => {
    if (loadingWebDav) return;
    setLoadingWebDav(true);
    try {
      const list = await ipc.listWebdavBackups();
      setWebdavBackups(list);
      showToast(`已拉取 ${list.length} 份远端备份`, 'info');
    } catch (err) {
      showToast(`WebDAV 拉取失败：${String(err)}`, 'error');
    } finally {
      setLoadingWebDav(false);
    }
  };

  const handleRestoreWebDav = async (filename: string) => {
    if (restoringFile) return;
    setRestoringFile(filename);
    try {
      const count = await ipc.restoreWebdavBackup(filename);
      await reloadAllData();
      showToast(`已从 WebDAV 还原 ${count} 个账号`, 'success');
    } catch (err) {
      showToast(`还原失败：${String(err)}`, 'error');
    } finally {
      setRestoringFile(null);
    }
  };

  return (
    <Modal
      open={open}
      onClose={() => setOpen(false)}
      title="设置"
      size="xl"
      headerExtra={
        <div className="flex items-center gap-3">
          <SegmentedControl
            options={TAB_OPTIONS}
            value={tab}
            onChange={setTab}
            size="sm"
          />
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-[8px] border px-3 py-1 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
              color: 'var(--text-primary)',
            }}
          >
            完成
          </button>
        </div>
      }
      className="!max-w-[760px]"
    >
      <div className="flex h-[480px] flex-col gap-3.5 overflow-y-auto pr-1">
        {tab === 'general' && (
          <>
            <SectionCard title="常用开关与外观" icon={<Sliders size={14} />}>
              <div className="flex items-center justify-between gap-4 py-1">
                <span className="text-[13px]" style={{ color: 'var(--text-primary)' }}>
                  外观主题
                </span>
                <SegmentedControl
                  options={THEME_OPTIONS}
                  value={config.themeMode}
                  onChange={(v) => patch({ themeMode: v })}
                  size="sm"
                />
              </div>

              <Divider />

              <ToggleRow
                label="智能自动切号"
                checked={config.autoSwitch.enabled}
                onChange={(v) => patchAutoSwitch({ enabled: v })}
              />
              <ToggleRow
                label="切号后自动启动 / 重启客户端"
                checked={config.launchOnSwitch}
                onChange={(v) => patch({ launchOnSwitch: v })}
              />
              <ToggleRow
                label="菜单栏配额直显"
                checked={config.menuBarQuotaEnabled}
                onChange={(v) => patch({ menuBarQuotaEnabled: v })}
              />
              <ToggleRow
                label="Composer 状态栏额度胶囊（CDP 90s 回传）"
                checked={config.desktopQuotaCapsuleEnabled}
                onChange={(v) => patch({ desktopQuotaCapsuleEnabled: v })}
              />
              <ToggleRow
                label="桌面端中文化注入（CDP 词典 + 模板）"
                checked={config.desktopChineseEnabled}
                onChange={(v) => patch({ desktopChineseEnabled: v })}
              />

              <Divider />

              <ToggleRow
                label="开机自启动"
                checked={config.launchAtLogin}
                onChange={(v) => patch({ launchAtLogin: v })}
              />
              <ToggleRow
                label="后台自动发现本机登录账号（仅读 state.vscdb，无 Keychain 弹窗）"
                checked={config.autoImportFromLocalEnabled}
                onChange={(v) => patch({ autoImportFromLocalEnabled: v })}
              />
              <ToggleRow
                label="隐私模式（隐藏邮箱明文）"
                checked={config.privacyMode}
                onChange={(v) => patch({ privacyMode: v })}
              />

              {hasAnyClient && (
                <>
                  <Divider />
                  <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                    <span className="text-[12px]" style={{ color: 'var(--text-secondary)' }}>
                      本机已检测客户端
                    </span>
                    <div className="flex flex-wrap items-center gap-1.5">
                      {clients.desktop?.installed && (
                        <StatusPill
                          tone="blue"
                          text={`App ${clients.desktop.version ?? '已安装'}`}
                        />
                      )}
                      {clients.ide?.installed && (
                        <StatusPill
                          tone="purple"
                          text={`IDE ${clients.ide.version ?? '已安装'}`}
                        />
                      )}
                      {clients.cli?.installed && (
                        <StatusPill
                          tone="green"
                          text={`agy ${clients.cli.version ?? 'OK'}`}
                        />
                      )}
                    </div>
                  </div>
                </>
              )}
            </SectionCard>

            <SectionCard title="macOS 菜单栏细节">
              <SelectRow
                label="菜单栏布局"
                value={config.menuBarQuotaLayout}
                onChange={(v) => patch({ menuBarQuotaLayout: v as MenuBarQuotaLayout })}
                options={[
                  { value: 'horizontal', label: '横向单行' },
                  { value: 'stacked', label: '紧凑双行' },
                ]}
              />
              <SelectRow
                label="监控指标"
                value={config.menuBarAntigravityMetric}
                onChange={(v) => patch({ menuBarAntigravityMetric: v })}
                options={[
                  { value: '', label: '自动（5h + 周配额）' },
                  { value: 'claude:5h', label: 'Claude 5h' },
                  { value: 'claude:weekly', label: 'Claude Weekly' },
                  { value: 'gemini:5h', label: 'Gemini 5h' },
                  { value: 'gemini:weekly', label: 'Gemini Weekly' },
                  { value: 'carbon:weekly', label: 'Carbon Weekly' },
                ]}
              />
            </SectionCard>

            <SectionCard title="客户端路径配置">
              <TextRow
                label="Antigravity Desktop 路径"
                value={config.antigravityLegacyAppPath}
                onChange={(v) => patch({ antigravityLegacyAppPath: v })}
                placeholder="/Applications/Antigravity.app"
              />
              <TextRow
                label="Antigravity IDE 路径"
                value={config.antigravityAppPath}
                onChange={(v) => patch({ antigravityAppPath: v })}
                placeholder="/Applications/Antigravity IDE.app"
              />
              <TextRow
                label="agy CLI 路径（留空自动探测）"
                value={config.antigravityCliPath}
                onChange={(v) => patch({ antigravityCliPath: v })}
                placeholder="自动探测 ~/.local/bin/agy"
              />
              <TextRow
                label="默认终端程序（Terminal / iTerm）"
                value={config.defaultTerminalApp}
                onChange={(v) => patch({ defaultTerminalApp: v })}
                placeholder="Terminal"
              />
            </SectionCard>
          </>
        )}

        {tab === 'quota' && (
          <>
            <SectionCard title="定时刷新与预警">
              <NumberRow
                label="全量自动刷新间隔"
                suffix="分钟"
                value={config.autoRefreshMinutes}
                min={0}
                max={1440}
                onChange={(v) => patch({ autoRefreshMinutes: v })}
              />
              <NumberRow
                label="当前账号高频刷新间隔"
                suffix="分钟"
                value={config.currentAccountRefreshMinutes}
                min={0}
                max={999}
                onChange={(v) => patch({ currentAccountRefreshMinutes: v })}
              />
              <ToggleRow
                label="IDE < 2.6 扩展无感双通道切号"
                checked={config.dualSwitchNoRestartEnabled}
                onChange={(v) => patch({ dualSwitchNoRestartEnabled: v })}
              />
              <ToggleRow
                label="启用低配额系统通知预警"
                checked={config.quotaAlertEnabled}
                onChange={(v) => patch({ quotaAlertEnabled: v })}
              />
              <NumberRow
                label="预警阈值"
                suffix="%"
                value={config.quotaAlertThreshold}
                min={1}
                max={90}
                onChange={(v) => patch({ quotaAlertThreshold: v })}
              />
            </SectionCard>

            <SectionCard title="智能自动切号策略（族级 > 5h/Weekly 分窗口 > 全局阈值）">
              <NumberRow
                label="全局统一阈值"
                suffix="%"
                value={config.autoSwitch.threshold}
                min={0}
                max={95}
                onChange={(v) => patchAutoSwitch({ threshold: v })}
              />
              <ToggleRow
                label="启用 5h / Weekly 分窗口双阈值"
                checked={config.autoSwitch.windowThresholdsEnabled}
                onChange={(v) => patchAutoSwitch({ windowThresholdsEnabled: v })}
              />
              {config.autoSwitch.windowThresholdsEnabled && (
                <div
                  className="ml-3 flex flex-col gap-2 border-l-2 pl-3"
                  style={{ borderColor: 'var(--border-hairline)' }}
                >
                  <NumberRow
                    label="5h 窗口阈值"
                    suffix="%"
                    value={config.autoSwitch.fiveHourThreshold}
                    min={0}
                    max={95}
                    onChange={(v) => patchAutoSwitch({ fiveHourThreshold: v })}
                  />
                  <NumberRow
                    label="Weekly 窗口阈值"
                    suffix="%"
                    value={config.autoSwitch.weeklyThreshold}
                    min={0}
                    max={95}
                    onChange={(v) => patchAutoSwitch({ weeklyThreshold: v })}
                  />
                </div>
              )}
              <ToggleRow
                label="监控 Claude 族"
                checked={config.autoSwitch.claudeEnabled}
                onChange={(v) => patchAutoSwitch({ claudeEnabled: v })}
              />
              <ToggleRow
                label="监控 Antigravity (Gemini/Carbon) 族"
                checked={config.autoSwitch.antigravityEnabled}
                onChange={(v) => patchAutoSwitch({ antigravityEnabled: v })}
              />
              <ToggleRow
                label="启用 AI Credits 积分监控"
                checked={config.autoSwitch.creditsEnabled}
                onChange={(v) => patchAutoSwitch({ creditsEnabled: v })}
              />
              {config.autoSwitch.creditsEnabled && (
                <div
                  className="ml-3 border-l-2 pl-3"
                  style={{ borderColor: 'var(--border-hairline)' }}
                >
                  <NumberRow
                    label="Credits 阈值"
                    value={config.autoSwitch.creditsThreshold}
                    min={0}
                    max={500}
                    onChange={(v) => patchAutoSwitch({ creditsThreshold: v })}
                  />
                </div>
              )}
            </SectionCard>

            <SectionCard title="桌面端 CDP 默认预设">
              <SelectRow
                label="默认布局预设"
                value={config.desktopLayout}
                onChange={(v) => patch({ desktopLayout: v as DesktopLayoutPreset })}
                options={[
                  { value: 'software_engineering', label: 'Software Engineering' },
                  { value: 'knowledge_work', label: 'Knowledge Work' },
                ]}
              />
              <SelectRow
                label="默认权限预设"
                value={config.desktopPermission}
                onChange={(v) => patch({ desktopPermission: v as DesktopPermissionPreset })}
                options={[
                  { value: 'request_review', label: 'Request Review' },
                  { value: 'default', label: 'Default' },
                  { value: 'auto', label: 'Auto' },
                  { value: 'turbo', label: 'Turbo' },
                ]}
              />
            </SectionCard>
          </>
        )}

        {tab === 'backup' && (
          <>
            <SectionCard
              title="数据目录与定时本地备份（.json + .zip 双格式）"
              icon={<Database size={14} />}
            >
              <div className="flex items-center justify-between gap-3 py-1">
                <span className="text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
                  当前数据目录
                </span>
                <span
                  className="font-mono-code max-w-[440px] truncate text-[12px]"
                  style={{ color: 'var(--text-primary)' }}
                  title={dataDir}
                >
                  {dataDir || '~/.antigravity_view'}
                </span>
              </div>
              <ToggleRow
                label="启用 24 小时定时本地自动备份"
                checked={config.scheduledBackup.enabled}
                onChange={(v) => patchBackup({ enabled: v })}
              />
              <NumberRow
                label="保留天数"
                suffix="天"
                value={config.scheduledBackup.retentionDays}
                min={1}
                max={365}
                onChange={(v) => patchBackup({ retentionDays: v })}
              />
              <div className="flex flex-wrap items-center gap-2 pt-1.5">
                <button
                  type="button"
                  disabled={creatingBackup}
                  onClick={() => void handleCreateBackup()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-medium text-white transition-all active:scale-95 disabled:opacity-50"
                  style={{ backgroundColor: 'var(--color-accent)' }}
                >
                  {creatingBackup && <SpinnerIcon size={12} color="#fff" />}
                  <span>立即创建双格式备份</span>
                </button>
                <button
                  type="button"
                  onClick={() => void ipc.openDataDir()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <FolderOpen size={13.5} />
                  <span>打开数据目录</span>
                </button>
              </div>
            </SectionCard>

            <SectionCard
              title="WebDAV 云同步（域名白名单 + 路径穿越防呆）"
              icon={<Cloud size={14} />}
            >
              <ToggleRow
                label="全局外连总开关"
                checked={config.globalOutboundEnabled}
                onChange={(v) => patch({ globalOutboundEnabled: v })}
              />
              <ToggleRow
                label="启用 WebDAV 自动同步"
                checked={config.webdav.enabled}
                onChange={(v) => patchWebDav({ enabled: v })}
              />
              <TextRow
                label="服务器地址 (https://...)"
                value={config.webdav.serverUrl}
                onChange={(v) => patchWebDav({ serverUrl: v })}
                placeholder="https://dav.example.com/dav"
              />
              <TextRow
                label="远端目录"
                value={config.webdav.remoteDir}
                onChange={(v) => patchWebDav({ remoteDir: v })}
                placeholder="antigravity-view"
              />
              <TextRow
                label="用户名"
                value={config.webdav.username}
                onChange={(v) => patchWebDav({ username: v })}
              />
              <TextRow
                label="密码（永不导出）"
                type="password"
                value={config.webdav.password}
                onChange={(v) => patchWebDav({ password: v })}
              />

              <div className="pt-1">
                <button
                  type="button"
                  disabled={loadingWebDav}
                  onClick={() => void handleListWebDav()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  {loadingWebDav ? <SpinnerIcon size={12} /> : <RefreshCw size={12.5} />}
                  <span>拉取远端备份列表</span>
                </button>
              </div>

              {webdavBackups.length > 0 && (
                <div
                  className="mt-2 divide-y rounded-[10px] border"
                  style={{
                    backgroundColor: 'var(--bg-well)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  {webdavBackups.map((item) => (
                    <div
                      key={item.filename}
                      className="flex items-center justify-between gap-2 px-3 py-2"
                    >
                      <span
                        className="font-mono-code truncate text-[11.5px]"
                        style={{ color: 'var(--text-primary)' }}
                      >
                        {item.filename}
                      </span>
                      <button
                        type="button"
                        disabled={restoringFile !== null}
                        onClick={() => void handleRestoreWebDav(item.filename)}
                        className="rounded-[6px] border px-2.5 py-0.5 text-[11px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                        style={{
                          backgroundColor: 'var(--bg-card)',
                          borderColor: 'var(--border-hairline)',
                          color: 'var(--color-accent)',
                        }}
                      >
                        {restoringFile === item.filename ? '还原中…' : '还原'}
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </SectionCard>
          </>
        )}

        {tab === 'about' && (
          <>
            <SectionCard title="版本信息与自动更新" icon={<Info size={14} />}>
              <div className="flex flex-wrap items-center justify-between gap-3 py-1">
                <div className="flex items-center gap-3">
                  <AppBrandIcon size={40} />
                  <div className="flex flex-col gap-0.5">
                    <div className="flex items-center gap-2">
                      <span className="font-display text-[14px] font-semibold">
                        Antigravity View
                      </span>
                      <span
                        className="tabular-nums rounded-full px-2 py-0.5 text-[11px] font-semibold"
                        style={{
                          backgroundColor: 'var(--bg-pill)',
                          color: 'var(--text-primary)',
                        }}
                      >
                        v{currentVersion} (Build {buildNumber})
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 text-[11.5px]" style={{ color: 'var(--text-tertiary)' }}>
                      <span>平台：{targetPlatform}</span>
                      {activeUpdaterCfg.lastCheckedAtMs && (
                        <>
                          <span>·</span>
                          <span className="tabular-nums">
                            上次检查：{new Date(activeUpdaterCfg.lastCheckedAtMs).toLocaleString('zh-CN')}
                          </span>
                        </>
                      )}
                    </div>
                  </div>
                </div>

                <div className="flex items-center gap-2">
                  {updaterState.status === 'checking' && <StatusPill tone="blue" text="检查中…" />}
                  {updaterState.status === 'upToDate' && <StatusPill tone="green" text="已是最新" />}
                  {updaterState.status === 'updateAvailable' && (
                    <StatusPill tone="blue" text={`新版本 v${updaterState.info.latestVersion}`} />
                  )}
                  {updaterState.status === 'downloading' && (
                    <StatusPill
                      tone="purple"
                      text={
                        updaterState.progress.percent != null
                          ? `下载中 ${Math.round(updaterState.progress.percent)}%`
                          : '下载中…'
                      }
                    />
                  )}
                  {updaterState.status === 'readyToInstall' && (
                    <StatusPill tone="green" text="已下载就绪" />
                  )}
                  {updaterState.status === 'error' && <StatusPill tone="red" text="检查受阻" />}

                  {updaterState.status === 'readyToInstall' ? (
                    <button
                      type="button"
                      onClick={() => void installAndRestart(false)}
                      className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-medium text-white transition-all active:scale-95"
                      style={{ backgroundColor: 'var(--color-green)' }}
                    >
                      <span>立即重启安装</span>
                    </button>
                  ) : updaterState.status === 'updateAvailable' ||
                    updaterState.status === 'downloading' ? (
                    <button
                      type="button"
                      onClick={() => {
                        setOpen(false);
                        setUpdaterDialogOpen(true);
                      }}
                      className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-medium text-white transition-all active:scale-95"
                      style={{ backgroundColor: 'var(--color-accent)' }}
                    >
                      <ArrowDownToLine size={13} />
                      <span>查看更新 v{updaterState.info.latestVersion}</span>
                    </button>
                  ) : (
                    <>
                      {updaterState.status === 'error' && (
                        <button
                          type="button"
                          onClick={() => {
                            setOpen(false);
                            setUpdaterDialogOpen(true);
                          }}
                          className="rounded-[8px] border px-3 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                          style={{
                            backgroundColor: 'var(--bg-card)',
                            borderColor: 'var(--border-hairline)',
                            color: 'var(--text-primary)',
                          }}
                        >
                          查看详情
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={updaterState.status === 'checking'}
                        onClick={() => void checkForUpdates(true, true)}
                        className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-medium text-white transition-all active:scale-95 disabled:opacity-50"
                        style={{ backgroundColor: 'var(--color-accent)' }}
                      >
                        {updaterState.status === 'checking' ? (
                          <SpinnerIcon size={12} color="#fff" />
                        ) : (
                          <RefreshCw size={12.5} />
                        )}
                        <span>检查更新</span>
                      </button>
                    </>
                  )}
                </div>
              </div>
            </SectionCard>

            <SectionCard title="自动更新策略" icon={<ShieldCheck size={14} />}>
              <ToggleRow
                label="后台自动检查更新"
                checked={activeUpdaterCfg.autoCheckEnabled}
                onChange={(v) => patchUpdater({ autoCheckEnabled: v })}
              />
              <ToggleRow
                label="发现新版本时后台自动下载（静默下载完成后提醒重启）"
                checked={activeUpdaterCfg.autoDownloadEnabled}
                onChange={(v) => patchUpdater({ autoDownloadEnabled: v })}
              />
              <SelectRow
                label="自动检查频率"
                value={String(activeUpdaterCfg.checkIntervalHours)}
                onChange={(v) => patchUpdater({ checkIntervalHours: Number.parseInt(v, 10) || 0 })}
                options={[
                  { value: '6', label: '每 6 小时' },
                  { value: '12', label: '每 12 小时' },
                  { value: '24', label: '每天一次' },
                  { value: '0', label: '仅启动时检查' },
                ]}
              />
              <div className="flex items-center justify-between gap-4 py-0.5">
                <span className="text-[12.5px]" style={{ color: 'var(--text-primary)' }}>
                  更新通道
                </span>
                <div className="flex items-center gap-2">
                  <StatusPill tone="blue" text="稳定版 (Stable)" />
                  <span className="text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
                    Beta 通道预留
                  </span>
                </div>
              </div>

              {activeUpdaterCfg.skippedVersion && (
                <>
                  <Divider />
                  <div className="flex items-center justify-between gap-3 py-0.5">
                    <span className="text-[12px]" style={{ color: 'var(--text-secondary)' }}>
                      已忽略版本：v{activeUpdaterCfg.skippedVersion}
                    </span>
                    <button
                      type="button"
                      onClick={() => void clearSkippedVersion()}
                      className="rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                      style={{
                        backgroundColor: 'var(--bg-card)',
                        borderColor: 'var(--border-hairline)',
                        color: 'var(--color-accent)',
                      }}
                    >
                      恢复提醒
                    </button>
                  </div>
                </>
              )}
            </SectionCard>

            <SectionCard title="网络代理与镜像加速" icon={<Globe size={14} />}>
              <div className="flex items-center justify-between gap-3 py-0.5">
                <span className="text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
                  当前生效网络路径
                </span>
                <StatusPill tone="gray" text={effectiveProxySummary} />
              </div>
              <TextRow
                label="自定义镜像加速前缀 (HTTPS)"
                value={mirrorDraft}
                onChange={setMirrorDraft}
                placeholder="留空直连 GitHub Releases（例：https://mirror.example.com）"
              />
              <TextRow
                label="更新专用代理（留空继承应用/系统代理）"
                value={proxyDraft}
                onChange={setProxyDraft}
                placeholder="例：http://127.0.0.1:7897 或 socks5://127.0.0.1:10808"
              />
              <div className="flex flex-wrap items-center gap-2 pt-0.5">
                <button
                  type="button"
                  disabled={!netDraftDirty || savingNetUpdater}
                  onClick={() => void handleSaveUpdaterNetwork()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-white transition-all active:scale-95 disabled:opacity-45"
                  style={{ backgroundColor: 'var(--color-accent)' }}
                >
                  {savingNetUpdater ? <SpinnerIcon size={11.5} color="#fff" /> : <Check size={12.5} />}
                  <span>保存网络设置</span>
                </button>
                {(mirrorDraft.trim() !== '' ||
                  proxyDraft.trim() !== '' ||
                  activeUpdaterCfg.customMirrorPrefix !== '' ||
                  activeUpdaterCfg.customProxyUrl !== '') && (
                  <button
                    type="button"
                    disabled={savingNetUpdater}
                    onClick={() => void handleResetUpdaterNetwork()}
                    className="rounded-[8px] border px-2.5 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-45"
                    style={{
                      backgroundColor: 'var(--bg-card)',
                      borderColor: 'var(--border-hairline)',
                      color: 'var(--text-secondary)',
                    }}
                  >
                    恢复默认
                  </button>
                )}
              </div>
              <p className="text-[11px] leading-[1.5]" style={{ color: 'var(--text-tertiary)' }}>
                镜像前缀会同步加速清单拉取与安装包下载，且失败时自动回退官方源。无论经由何种网络路径，安装包均强制使用客户端内置 minisign 公钥执行本地离线加密验签。
              </p>
              <div className="flex flex-wrap items-center gap-2 pt-1">
                <button
                  type="button"
                  onClick={() => void openUrl(releasePageUrl)}
                  className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <ExternalLink size={12.5} />
                  <span>查看 GitHub Releases</span>
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void openUrl('https://github.com/lubezhang/antigravity-view/blob/main/CHANGELOG.md')
                  }
                  className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <ExternalLink size={12.5} />
                  <span>查看更新日志</span>
                </button>
              </div>
            </SectionCard>
          </>
        )}
      </div>
    </Modal>
  );
}

// ============================================================================
// Form Building Blocks
// ============================================================================

function SectionCard({
  title,
  icon,
  children,
}: {
  title: string;
  icon?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section
      className="flex flex-col gap-2.5 rounded-[14px] border p-4"
      style={{
        backgroundColor: 'var(--bg-card)',
        borderColor: 'var(--border-hairline)',
      }}
    >
      <div className="flex items-center gap-1.5 text-[12.5px] font-semibold">
        {icon && <span style={{ color: 'var(--color-accent)' }}>{icon}</span>}
        <span style={{ color: 'var(--text-primary)' }}>{title}</span>
      </div>
      <div className="flex flex-col gap-2">{children}</div>
    </section>
  );
}

function Divider() {
  return <div className="my-0.5 h-px w-full" style={{ backgroundColor: 'var(--border-hairline)' }} />;
}

function ToggleRow({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <label className="flex cursor-pointer items-center justify-between gap-4 py-0.5">
      <span className="text-[12.5px]" style={{ color: 'var(--text-primary)' }}>
        {label}
      </span>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        onClick={() => onChange(!checked)}
        className="relative inline-flex h-[20px] w-[36px] shrink-0 items-center rounded-full transition-colors"
        style={{
          backgroundColor: checked ? 'var(--color-accent)' : 'var(--bg-pill)',
        }}
      >
        <span
          className="inline-block h-[16px] w-[16px] rounded-full bg-white shadow-xs transition-transform"
          style={{
            transform: checked ? 'translateX(18px)' : 'translateX(2px)',
          }}
        />
      </button>
    </label>
  );
}

function SelectRow({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string;
  options: { value: string; label: string }[];
  onChange: (next: string) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-4 py-0.5">
      <span className="text-[12.5px]" style={{ color: 'var(--text-primary)' }}>
        {label}
      </span>
      <GlassSelect
        ariaLabel={label}
        size="sm"
        className="min-w-[192px]"
        value={value}
        options={options}
        onChange={onChange}
      />
    </div>
  );
}

function NumberRow({
  label,
  value,
  min,
  max,
  suffix,
  onChange,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  suffix?: string;
  onChange: (next: number) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-4 py-0.5">
      <span className="text-[12.5px]" style={{ color: 'var(--text-primary)' }}>
        {label}
      </span>
      <div className="flex items-center gap-1.5">
        <input
          type="number"
          min={min}
          max={max}
          value={value}
          onChange={(e) => {
            const parsed = Number.parseInt(e.target.value, 10);
            if (!Number.isNaN(parsed)) {
              onChange(Math.max(min, Math.min(max, parsed)));
            }
          }}
          className="tabular-nums h-[28px] w-[84px] rounded-[7px] border px-2 text-right text-[12.5px] outline-none focus:border-[var(--color-accent)]"
          style={{
            backgroundColor: 'var(--bg-well)',
            borderColor: 'var(--border-hairline)',
            color: 'var(--text-primary)',
          }}
        />
        {suffix && (
          <span className="min-w-[28px] text-[12px]" style={{ color: 'var(--text-secondary)' }}>
            {suffix}
          </span>
        )}
      </div>
    </div>
  );
}

function TextRow({
  label,
  value,
  onChange,
  placeholder,
  type = 'text',
}: {
  label: string;
  value: string;
  onChange: (next: string) => void;
  placeholder?: string;
  type?: 'text' | 'password';
}) {
  return (
    <div className="flex items-center justify-between gap-4 py-0.5">
      <span className="shrink-0 text-[12.5px]" style={{ color: 'var(--text-primary)' }}>
        {label}
      </span>
      <input
        type={type}
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
        className="font-mono-code h-[28px] w-[340px] rounded-[7px] border px-2.5 text-[12px] outline-none focus:border-[var(--color-accent)]"
        style={{
          backgroundColor: 'var(--bg-well)',
          borderColor: 'var(--border-hairline)',
          color: 'var(--text-primary)',
        }}
      />
    </div>
  );
}
