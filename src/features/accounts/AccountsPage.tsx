import { useMemo, useState } from 'react';
import { save as saveFileDialog } from '@tauri-apps/plugin-dialog';
import {
  ChevronRight,
  Download,
  Gauge,
  History,
  KeyRound,
  LayoutGrid,
  List,
  Menu as MenuLinesIcon,
  Pause,
  Play,
  Plus,
  RotateCcw,
  Search,
  Sparkles,
  Trash2,
  Upload,
  UserPlus,
  X,
} from 'lucide-react';
import type {
  Account,
  AccountViewMode,
  DesktopLayoutPreset,
  DesktopPermissionPreset,
  PaidAccountRunwayEstimate,
} from '@/types/ipc';
import { ipc } from '@/lib/ipc';
import {
  compareEmails,
  formatCompactRunwayDuration,
  formatTokenRatePerHour,
  normalizeTier,
} from '@/lib/format';
import { useAppStore } from '@/stores/appStore';
import { SegmentedControl, SpinnerIcon } from '@/components/ui/Primitives';
import {
  AccountEntryCard,
  clientDisplayName,
  copyToClipboard,
  formatDisplayEmail,
  getOverallQuotaPercent,
  projectEffectiveQuota,
} from '@/features/accounts/AccountEntryCard';
import { LaunchSwitchModal } from '@/features/accounts/modals/LaunchSwitchModal';
import { AddAccountModal } from '@/features/accounts/modals/AddAccountModal';
import { RefreshTokenExtractorModal } from '@/features/accounts/modals/RefreshTokenExtractorModal';
import { AccountNotes2FAModal } from '@/features/accounts/modals/AccountNotes2FAModal';
import { AccountErrorDetailModal } from '@/features/accounts/modals/AccountErrorDetailModal';
import { RecycleBinModal } from '@/features/accounts/modals/RecycleBinModal';
import { SwitchHistoryModal } from '@/features/accounts/modals/SwitchHistoryModal';

type TierFilter = 'ALL' | 'ULTRA' | 'PRO' | 'PLUS' | 'FREE';
type SortMode = 'tier' | 'quota' | 'created' | 'lastSwitched';

const VIEW_MODE_OPTIONS = [
  { value: 'grid' as const, label: '', icon: <LayoutGrid size={13.5} /> },
  { value: 'list' as const, label: '', icon: <List size={13.5} /> },
  { value: 'compact' as const, label: '', icon: <MenuLinesIcon size={13.5} /> },
];

function AccountsHeaderRunwayPill({
  estimate,
  onClick,
}: {
  estimate: PaidAccountRunwayEstimate | null;
  onClick: () => void;
}) {
  if (!estimate || estimate.eligiblePaidCount <= 0) return null;

  const tintVar = (() => {
    switch (estimate.healthLevel) {
      case 'sustainable':
        return 'var(--color-green)';
      case 'healthy':
        return 'var(--color-accent)';
      case 'warning':
        return 'var(--color-orange)';
      case 'critical':
        return 'var(--color-red)';
      default:
        return 'var(--text-secondary)';
    }
  })();

  const horizonDays = Math.max(1, Math.round(estimate.horizonHours / 24));
  const hasRunway = estimate.continuousRunwayHours != null && !estimate.unavailableReason;

  return (
    <button
      type="button"
      onClick={onClick}
      title={`基于 ${estimate.eligiblePaidCount} 个付费账号（已忽略 ${estimate.ignoredFreeCount} 个免费账号）与实时消耗速度预估，点击前往 Token 用量页查看详情`}
      className="inline-flex items-center gap-1.5 rounded-full border px-2.5 py-[3px] transition-all hover:brightness-95"
      style={{
        backgroundColor: `color-mix(in srgb, ${tintVar} 11%, transparent)`,
        borderColor: `color-mix(in srgb, ${tintVar} 22%, transparent)`,
      }}
    >
      <Gauge size={11} strokeWidth={2.2} style={{ color: tintVar }} />
      {hasRunway ? (
        <>
          <span
            className="tabular-nums text-[11px] font-semibold"
            style={{ color: tintVar }}
          >
            付费续航{' '}
            {formatCompactRunwayDuration(
              estimate.continuousRunwayHours!,
              estimate.isSustainable,
              horizonDays,
            )}
          </span>
          <span style={{ color: tintVar, opacity: 0.45 }}>·</span>
          <span
            className="tabular-nums text-[10.5px] font-medium"
            style={{ color: 'var(--text-secondary)' }}
          >
            {formatTokenRatePerHour(estimate.activeBurnRate.tokensPerHour)}
          </span>
        </>
      ) : (
        <span className="text-[11px] font-medium" style={{ color: 'var(--text-secondary)' }}>
          {estimate.eligiblePaidCount} 个付费池待测速
        </span>
      )}
      <ChevronRight size={10} style={{ color: 'var(--text-tertiary)' }} />
    </button>
  );
}

export function AccountsPage() {
  const accounts = useAppStore((s) => s.accounts);
  const currentAccountId = useAppStore((s) => s.currentAccountId);
  const config = useAppStore((s) => s.config);
  const refreshState = useAppStore((s) => s.refreshState);
  const paidRunwayEstimate = useAppStore((s) => s.paidRunwayEstimate);
  const cockpitToolsDetected = useAppStore((s) => s.cockpitToolsDetected);
  const recycleBinItems = useAppStore((s) => s.recycleBinItems);
  const activeBatchDeleteJob = useAppStore((s) => s.activeBatchDeleteJob);

  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const updateConfig = useAppStore((s) => s.updateConfig);
  const reloadAllData = useAppStore((s) => s.reloadAllData);
  const reloadRecycleBin = useAppStore((s) => s.reloadRecycleBin);
  const requestQuickSwitch = useAppStore((s) => s.requestQuickSwitch);
  const refreshAccountQuota = useAppStore((s) => s.refreshAccountQuota);
  const setActiveBatchDeleteJob = useAppStore((s) => s.setActiveBatchDeleteJob);
  const showToast = useAppStore((s) => s.showToast);

  const addAccountModalOpen = useAppStore((s) => s.addAccountModalOpen);
  const openAddAccountModal = useAppStore((s) => s.openAddAccountModal);
  const closeAddAccountModal = useAppStore((s) => s.closeAddAccountModal);
  const rtExtractorModalOpen = useAppStore((s) => s.rtExtractorModalOpen);
  const rtExtractorAccountIds = useAppStore((s) => s.rtExtractorAccountIds);
  const openRtExtractorModal = useAppStore((s) => s.openRtExtractorModal);
  const closeRtExtractorModal = useAppStore((s) => s.closeRtExtractorModal);

  const [searchText, setSearchText] = useState('');
  const [tierFilter, setTierFilter] = useState<TierFilter>('ALL');
  const [sortMode, setSortMode] = useState<SortMode>('tier');
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [includeSensitiveExport, setIncludeSensitiveExport] = useState(false);

  const [switchTarget, setSwitchTarget] = useState<Account | null>(null);
  const [notesTarget, setNotesTarget] = useState<Account | null>(null);
  const [errorTarget, setErrorTarget] = useState<Account | null>(null);
  const [recycleBinOpen, setRecycleBinOpen] = useState(false);
  const [switchHistoryOpen, setSwitchHistoryOpen] = useState(false);
  const [importingCockpit, setImportingCockpit] = useState(false);

  const viewMode: AccountViewMode = config?.accountsViewMode ?? 'grid';
  const privacyMode = config?.privacyMode ?? false;
  const defaultClientName = clientDisplayName(config?.lastLaunchClient);

  const healthyCount = useMemo(
    () => accounts.filter((a) => !a.disabled && !a.pending_oauth).length,
    [accounts],
  );

  const refreshingSet = useMemo(
    () => new Set(refreshState.refreshingAccountIds),
    [refreshState.refreshingAccountIds],
  );
  const recentlyRefreshedSet = useMemo(
    () => new Set(refreshState.recentlyRefreshedAccountIds),
    [refreshState.recentlyRefreshedAccountIds],
  );
  const isAnyRefreshing =
    refreshState.isRefreshingAll || refreshState.refreshingAccountIds.length > 0;

  const filteredAccounts = useMemo(() => {
    const query = searchText.trim().toLowerCase();
    const list = accounts.filter((acc) => {
      if (query) {
        const matchEmail = acc.email.toLowerCase().includes(query);
        const matchName = (acc.name ?? '').toLowerCase().includes(query);
        const matchTag = acc.tags.some((t) => t.toLowerCase().includes(query));
        if (!matchEmail && !matchName && !matchTag) return false;
      }
      if (tierFilter !== 'ALL') {
        const eff = projectEffectiveQuota(acc.quota);
        const norm = normalizeTier(eff?.subscription_tier ?? acc.quota?.subscription_tier);
        if (tierFilter === 'ULTRA' && norm.tierClass !== 'ULTRA') return false;
        if (tierFilter === 'PRO' && !(norm.tierClass === 'PRO' && !norm.isPlus)) return false;
        if (tierFilter === 'PLUS' && !norm.isPlus) return false;
        if (tierFilter === 'FREE' && norm.tierClass !== 'FREE') return false;
      }
      return true;
    });

    return list.sort((a, b) => {
      // INVARIANT: current account ALWAYS pinned first
      const aCur = a.id === currentAccountId;
      const bCur = b.id === currentAccountId;
      if (aCur !== bCur) return aCur ? -1 : 1;

      const qa = getOverallQuotaPercent(a) ?? -1;
      const qb = getOverallQuotaPercent(b) ?? -1;

      if (sortMode === 'quota' && qa !== qb) return qb - qa;
      if (sortMode === 'created' && a.created_at !== b.created_at) {
        return b.created_at - a.created_at;
      }
      if (sortMode === 'lastSwitched') {
        const sa = a.last_switched_at ?? 0;
        const sb = b.last_switched_at ?? 0;
        if (sa !== sb) return sb - sa;
      }

      const ra = normalizeTier(
        projectEffectiveQuota(a.quota)?.subscription_tier ?? a.quota?.subscription_tier,
      ).sortRank;
      const rb = normalizeTier(
        projectEffectiveQuota(b.quota)?.subscription_tier ?? b.quota?.subscription_tier,
      ).sortRank;
      if (ra !== rb) return ra - rb;
      if (qa !== qb) return qb - qa;
      return compareEmails(a.email, b.email);
    });
  }, [accounts, currentAccountId, searchText, tierFilter, sortMode]);

  const hasActiveFilter = tierFilter !== 'ALL' || searchText.trim().length > 0;

  const activeSelectedInFilter = useMemo(
    () => filteredAccounts.filter((a) => selectedIds.has(a.id)),
    [filteredAccounts, selectedIds],
  );

  const toggleSelect = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleCopyEmail = async (acc: Account) => {
    const ok = await copyToClipboard(acc.email);
    if (ok) showToast(`已复制邮箱 ${acc.email}`, 'success');
  };

  const handleCopyRT = async (acc: Account) => {
    const rt = acc.token.refresh_token.trim();
    if (!rt) {
      showToast('该账号暂无可提取的 Refresh Token (RT)', 'warning');
      return;
    }
    const ok = await copyToClipboard(rt);
    if (ok) showToast(`已复制 ${acc.email} 的 RT`, 'success');
  };

  const handleCopyValidation = async (url: string) => {
    const ok = await copyToClipboard(url);
    if (ok) showToast('已复制验证链接', 'success');
  };

  const handleMoveToRecycleBin = async (acc: Account) => {
    try {
      await ipc.moveToRecycleBin(acc.id);
      setSelectedIds((prev) => {
        if (!prev.has(acc.id)) return prev;
        const next = new Set(prev);
        next.delete(acc.id);
        return next;
      });
      await Promise.all([reloadAllData(), reloadRecycleBin()]);
      showToast(`已将 ${acc.email} 移入回收站`, 'success');
    } catch (err) {
      showToast(`移入回收站失败：${String(err)}`, 'error');
    }
  };

  const handleImportCockpit = async () => {
    if (importingCockpit) return;
    setImportingCockpit(true);
    try {
      const report = await ipc.importFromCockpitTools();
      await reloadAllData();
      showToast(`已只读导入 ${report.importedCount} 个账号及分组/2FA/历史数据`, 'success');
    } catch (err) {
      showToast(`导入 ~/.cockpit_tools 失败：${String(err)}`, 'error');
    } finally {
      setImportingCockpit(false);
    }
  };

  const handleExportSelected = async () => {
    if (activeSelectedInFilter.length === 0) return;
    try {
      const targetPath = await saveFileDialog({
        title: '导出选中账号 JSON',
        defaultPath: 'antigravity-accounts-export.json',
        filters: [{ name: 'JSON', extensions: ['json'] }],
      });
      if (!targetPath) return;
      const count = await ipc.exportAccountsJson({
        accountIds: activeSelectedInFilter.map((a) => a.id),
        includeSensitiveNotes: includeSensitiveExport,
        targetPath,
      });
      showToast(`已导出 ${count} 个账号`, 'success');
    } catch (err) {
      showToast(`导出失败：${String(err)}`, 'error');
    }
  };

  const handleStartBatchDelete = async () => {
    const ids = activeSelectedInFilter.map((a) => a.id);
    if (ids.length === 0) return;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const id of ids) next.delete(id);
      return next;
    });
    try {
      const job = await ipc.startBatchDelete(ids);
      setActiveBatchDeleteJob(job);
    } catch (err) {
      showToast(`启动批量移入回收站失败：${String(err)}`, 'error');
    }
  };

  const showBatchBanner =
    activeBatchDeleteJob != null &&
    activeBatchDeleteJob.status !== 'completed' &&
    activeBatchDeleteJob.status !== 'cancelled';

  return (
    <div
      className="relative flex h-full w-full flex-col overflow-hidden"
      style={{ backgroundColor: 'var(--bg-canvas)' }}
    >
      <div
        className={`min-h-0 flex-1 overflow-y-auto overscroll-contain px-6 pt-5 ${
          activeSelectedInFilter.length > 0 ? 'pb-[88px]' : 'pb-6'
        }`}
      >
        <div className="mx-auto flex w-full max-w-[1320px] flex-col gap-3">
          {/* Header */}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex flex-col gap-1">
              <div className="flex items-center gap-2.5">
                <h1
                  className="font-rounded text-[24px] leading-tight font-bold tracking-tight"
                  style={{ color: 'var(--text-primary)' }}
                >
                  账号总览
                </h1>

                {isAnyRefreshing && (
                  <span
                    className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-[3px] text-[11px] font-medium"
                    style={{
                      color: 'var(--color-accent)',
                      backgroundColor: 'color-mix(in srgb, var(--color-accent) 11%, transparent)',
                    }}
                  >
                    <SpinnerIcon size={10} variant="refresh" color="var(--color-accent)" />
                    {refreshState.isRefreshingAll
                      ? '正在刷新全部配额…'
                      : `正在刷新 ${refreshState.refreshingAccountIds.length} 个账号…`}
                  </span>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-2.5">
                <span className="text-[13px]" style={{ color: 'var(--text-secondary)' }}>
                  {hasActiveFilter
                    ? `匹配 ${filteredAccounts.length} / ${accounts.length} 个账号`
                    : `${accounts.length} 个账号 · ${healthyCount} 个健康可用`}
                </span>
                <AccountsHeaderRunwayPill
                  estimate={paidRunwayEstimate}
                  onClick={() => setSelectedSection('tokenUsage')}
                />
              </div>
            </div>

            {/* Right action buttons */}
            <div className="flex items-center gap-2">
              {accounts.length === 0 && cockpitToolsDetected && (
                <button
                  type="button"
                  disabled={importingCockpit}
                  onClick={() => void handleImportCockpit()}
                  className="inline-flex h-[30px] items-center gap-1.5 rounded-[8px] border px-3 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-55"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  {importingCockpit ? <SpinnerIcon size={12.5} /> : <Download size={13} />}
                  导入 ~/.cockpit_tools
                </button>
              )}

              <button
                type="button"
                onClick={() => setSwitchHistoryOpen(true)}
                title="切号历史审计 (最近 200 条)"
                aria-label="切号历史审计"
                className="inline-flex h-[30px] w-[30px] items-center justify-center rounded-[8px] border transition-colors hover:bg-[var(--bg-hover)]"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                <History size={14} strokeWidth={1.9} />
              </button>

              <button
                type="button"
                onClick={() => setRecycleBinOpen(true)}
                title={`回收站${recycleBinItems.length > 0 ? ` (${recycleBinItems.length})` : ''}`}
                aria-label="回收站"
                className="relative inline-flex h-[30px] w-[30px] items-center justify-center rounded-[8px] border transition-colors hover:bg-[var(--bg-hover)]"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                <Trash2 size={14} strokeWidth={1.9} />
                {recycleBinItems.length > 0 && (
                  <span
                    className="absolute top-[4px] right-[4px] h-[5px] w-[5px] rounded-full"
                    style={{ backgroundColor: 'var(--color-orange)' }}
                  />
                )}
              </button>

              <button
                type="button"
                onClick={openAddAccountModal}
                className="inline-flex h-[30px] items-center gap-1.5 rounded-[8px] px-3 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 active:scale-[0.98]"
                style={{ backgroundColor: 'var(--color-accent)' }}
              >
                <Plus size={14} strokeWidth={2.5} />
                添加账号
              </button>
            </div>
          </div>

          {/* Collapsible Desktop Quick Bar */}
          {config?.showDesktopQuickBar && (
            <div
              className="flex flex-wrap items-center gap-3 rounded-[var(--radius-well)] px-3 py-1.5 text-[12px]"
              style={{
                backgroundColor: 'color-mix(in srgb, var(--color-accent) 7%, transparent)',
              }}
            >
              <span
                className="inline-flex items-center gap-1.5 font-semibold"
                style={{ color: 'var(--text-secondary)' }}
              >
                <Sparkles size={12.5} style={{ color: 'var(--color-accent)' }} />
                桌面增强
              </span>

              <label
                className="inline-flex cursor-pointer items-center gap-1.5 select-none"
                style={{ color: 'var(--text-primary)' }}
              >
                <input
                  type="checkbox"
                  checked={config.desktopChineseEnabled}
                  onChange={(e) => void updateConfig({ desktopChineseEnabled: e.target.checked })}
                  className="h-3.5 w-3.5 accent-[var(--color-accent)]"
                />
                中文化
              </label>

              <label
                className="inline-flex cursor-pointer items-center gap-1.5 select-none"
                style={{ color: 'var(--text-primary)' }}
              >
                <input
                  type="checkbox"
                  checked={config.desktopQuotaCapsuleEnabled}
                  onChange={(e) =>
                    void updateConfig({ desktopQuotaCapsuleEnabled: e.target.checked })
                  }
                  className="h-3.5 w-3.5 accent-[var(--color-accent)]"
                />
                额度胶囊
              </label>

              <label className="inline-flex items-center gap-1.5">
                <span style={{ color: 'var(--text-secondary)' }}>布局</span>
                <select
                  value={config.desktopLayout}
                  onChange={(e) =>
                    void updateConfig({
                      desktopLayout: e.target.value as DesktopLayoutPreset,
                    })
                  }
                  className="rounded-[6px] border px-2 py-0.5 text-[11.5px] outline-none"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <option value="software_engineering">软件工程</option>
                  <option value="knowledge_work">知识工作</option>
                </select>
              </label>

              <label className="inline-flex items-center gap-1.5">
                <span style={{ color: 'var(--text-secondary)' }}>权限</span>
                <select
                  value={config.desktopPermission}
                  onChange={(e) =>
                    void updateConfig({
                      desktopPermission: e.target.value as DesktopPermissionPreset,
                    })
                  }
                  className="rounded-[6px] border px-2 py-0.5 text-[11.5px] outline-none"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <option value="request_review">请求审核</option>
                  <option value="default">默认</option>
                  <option value="auto">自动</option>
                  <option value="turbo">Turbo</option>
                </select>
              </label>

              <button
                type="button"
                onClick={() => void updateConfig({ showDesktopQuickBar: false })}
                className="ml-auto text-[11.5px] font-medium hover:underline"
                style={{ color: 'var(--color-accent)' }}
              >
                隐藏
              </button>
            </div>
          )}

          {/* Active Batch Delete Banner */}
          {showBatchBanner && activeBatchDeleteJob && (
            <div
              className="flex flex-wrap items-center gap-2.5 rounded-[10px] border px-3 py-2 text-[12px]"
              style={{
                backgroundColor: 'color-mix(in srgb, var(--color-red) 8%, transparent)',
                borderColor: 'color-mix(in srgb, var(--color-red) 24%, transparent)',
              }}
            >
              <Trash2 size={14} style={{ color: 'var(--color-red)' }} />
              <span className="tabular-nums font-medium" style={{ color: 'var(--text-primary)' }}>
                批量删除 {activeBatchDeleteJob.completedIds.length}/
                {activeBatchDeleteJob.accountIds.length}（失败{' '}
                {Object.keys(activeBatchDeleteJob.failed).length}）
              </span>

              <div
                className="h-1.5 w-[150px] overflow-hidden rounded-full"
                style={{ backgroundColor: 'var(--bg-pill)' }}
              >
                <div
                  className="h-full rounded-full transition-all duration-300"
                  style={{
                    width: `${Math.min(
                      100,
                      Math.round(
                        (activeBatchDeleteJob.completedIds.length /
                          Math.max(1, activeBatchDeleteJob.accountIds.length)) *
                          100,
                      ),
                    )}%`,
                    backgroundColor: 'var(--color-red)',
                  }}
                />
              </div>

              {activeBatchDeleteJob.status === 'running' && (
                <button
                  type="button"
                  onClick={() => void ipc.pauseBatchDelete(activeBatchDeleteJob.id)}
                  className="inline-flex items-center gap-1 rounded-[6px] border px-2 py-0.5 text-[11px] font-medium hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <Pause size={10.5} />
                  暂停
                </button>
              )}

              {activeBatchDeleteJob.status === 'paused' && (
                <button
                  type="button"
                  onClick={() => void ipc.resumeBatchDelete(activeBatchDeleteJob.id)}
                  className="inline-flex items-center gap-1 rounded-[6px] border px-2 py-0.5 text-[11px] font-medium hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <Play size={10.5} />
                  恢复
                </button>
              )}

              {Object.keys(activeBatchDeleteJob.failed).length > 0 && (
                <button
                  type="button"
                  onClick={() => void ipc.retryFailedBatchDelete(activeBatchDeleteJob.id)}
                  className="inline-flex items-center gap-1 rounded-[6px] border px-2 py-0.5 text-[11px] font-medium hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <RotateCcw size={10.5} />
                  重试失败
                </button>
              )}

              <button
                type="button"
                onClick={async () => {
                  try {
                    await ipc.clearBatchDeleteJob(activeBatchDeleteJob.id);
                  } catch {
                    // ignore
                  }
                  setActiveBatchDeleteJob(null);
                }}
                className="ml-auto rounded-[6px] border px-2 py-0.5 text-[11px] font-medium hover:bg-[var(--bg-hover)]"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                }}
              >
                关闭
              </button>
            </div>
          )}

          {/* Main Content: Empty / Filter + Accounts */}
          {accounts.length === 0 ? (
            <div
              className="flex min-h-[280px] flex-col items-center justify-center gap-2.5 rounded-[var(--radius-card)] border p-8 text-center"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
              }}
            >
              <UserPlus size={36} strokeWidth={1.4} style={{ color: 'var(--text-tertiary)' }} />
              <div className="text-[15px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                还没有托管账号
              </div>
              <p
                className="max-w-[380px] text-[13px] leading-relaxed"
                style={{ color: 'var(--text-secondary)' }}
              >
                通过 OAuth 登录、Token、批量文本或从本机客户端 / ~/.cockpit_tools 导入你的
                Antigravity 账号。
              </p>
              <button
                type="button"
                onClick={openAddAccountModal}
                className="mt-1.5 inline-flex items-center gap-1.5 rounded-[8px] px-4 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105"
                style={{ backgroundColor: 'var(--color-accent)' }}
              >
                <Plus size={14} strokeWidth={2.5} />
                添加账号
              </button>
            </div>
          ) : (
            <>
              {/* Filter / Sort / View Bar */}
              <div className="flex flex-wrap items-center gap-2">
                <div
                  className="flex h-[30px] w-[220px] items-center gap-1.5 rounded-[8px] border px-2.5"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <Search size={12.5} style={{ color: 'var(--text-secondary)' }} />
                  <input
                    type="text"
                    value={searchText}
                    onChange={(e) => setSearchText(e.target.value)}
                    placeholder="筛选账号…"
                    className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-[var(--text-tertiary)]"
                    style={{ color: 'var(--text-primary)' }}
                  />
                  {searchText && (
                    <button
                      type="button"
                      onClick={() => setSearchText('')}
                      style={{ color: 'var(--text-tertiary)' }}
                    >
                      <X size={13} />
                    </button>
                  )}
                </div>

                {/* Tier Filter */}
                <select
                  aria-label="套餐筛选"
                  value={tierFilter}
                  onChange={(e) => setTierFilter(e.target.value as TierFilter)}
                  className="h-[30px] rounded-[8px] border px-2.5 text-[12px] font-medium outline-none"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor:
                      tierFilter !== 'ALL'
                        ? 'color-mix(in srgb, var(--color-accent) 45%, transparent)'
                        : 'var(--border-hairline)',
                    color: tierFilter !== 'ALL' ? 'var(--color-accent)' : 'var(--text-primary)',
                  }}
                >
                  <option value="ALL">全部套餐</option>
                  <option value="ULTRA">ULTRA</option>
                  <option value="PRO">PRO</option>
                  <option value="PLUS">PLUS</option>
                  <option value="FREE">FREE</option>
                </select>

                {/* Sort Select */}
                <select
                  aria-label="排序方式"
                  value={sortMode}
                  onChange={(e) => setSortMode(e.target.value as SortMode)}
                  className="h-[30px] rounded-[8px] border px-2.5 text-[12px] font-medium outline-none"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor:
                      sortMode !== 'tier'
                        ? 'color-mix(in srgb, var(--color-accent) 45%, transparent)'
                        : 'var(--border-hairline)',
                    color: sortMode !== 'tier' ? 'var(--color-accent)' : 'var(--text-primary)',
                  }}
                >
                  <option value="tier">排序: 套餐等级</option>
                  <option value="quota">排序: 配额剩余</option>
                  <option value="created">排序: 创建时间</option>
                  <option value="lastSwitched">排序: 最近切换</option>
                </select>

                <div className="ml-auto">
                  <SegmentedControl
                    options={VIEW_MODE_OPTIONS}
                    value={viewMode}
                    onChange={(mode) => void updateConfig({ accountsViewMode: mode })}
                    size="sm"
                    ariaLabel="账号视图模式"
                  />
                </div>
              </div>

              {/* Filtered List / Grid / Compact */}
              {filteredAccounts.length === 0 ? (
                <div
                  className="flex min-h-[220px] flex-col items-center justify-center gap-2 rounded-[var(--radius-card)] border p-8 text-center"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <Search size={30} strokeWidth={1.5} style={{ color: 'var(--text-tertiary)' }} />
                  <div
                    className="text-[14.5px] font-semibold"
                    style={{ color: 'var(--text-primary)' }}
                  >
                    没有符合条件的账号
                  </div>
                  <p className="text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
                    试试清除筛选条件或更换关键词。
                  </p>
                  <button
                    type="button"
                    onClick={() => {
                      setSearchText('');
                      setTierFilter('ALL');
                    }}
                    className="mt-1 rounded-[8px] px-3.5 py-1.5 text-[12px] font-semibold text-white"
                    style={{ backgroundColor: 'var(--color-accent)' }}
                  >
                    清除筛选
                  </button>
                </div>
              ) : (
                <div
                  className={
                    viewMode === 'grid'
                      ? 'grid gap-3.5 [grid-template-columns:repeat(auto-fill,minmax(300px,1fr))]'
                      : viewMode === 'list'
                        ? 'flex flex-col gap-2'
                        : 'flex flex-col gap-0.5'
                  }
                >
                  {filteredAccounts.map((acc) => (
                    <AccountEntryCard
                      key={acc.id}
                      layout={viewMode}
                      account={acc}
                      displayEmail={formatDisplayEmail(acc.email, privacyMode)}
                      defaultClientName={defaultClientName}
                      isCurrent={acc.id === currentAccountId}
                      isSwitching={refreshState.switchingAccountId === acc.id}
                      isRefreshing={refreshState.isRefreshingAll || refreshingSet.has(acc.id)}
                      justRefreshed={recentlyRefreshedSet.has(acc.id)}
                      isSelected={selectedIds.has(acc.id)}
                      selectionActive={selectedIds.size > 0}
                      onToggleSelect={() => toggleSelect(acc.id)}
                      onSwitch={() => requestQuickSwitch(acc)}
                      onAdvancedSwitch={() => setSwitchTarget(acc)}
                      onRefresh={() => void refreshAccountQuota(acc.id)}
                      onNotes={() => setNotesTarget(acc)}
                      onError={() => setErrorTarget(acc)}
                      onCopyEmail={() => void handleCopyEmail(acc)}
                      onCopyRefreshToken={() => void handleCopyRT(acc)}
                      onCopyValidation={(url) => void handleCopyValidation(url)}
                      onDelete={() => void handleMoveToRecycleBin(acc)}
                    />
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      </div>

      {/* Floating Bottom Batch Selection Pill */}
      {activeSelectedInFilter.length > 0 && (
        <div className="pointer-events-none fixed right-0 bottom-5 left-0 z-30 flex justify-center px-4">
          <div
            className="pointer-events-auto flex flex-wrap items-center gap-3 rounded-full border px-4 py-2 backdrop-blur-xl"
            style={{
              backgroundColor: 'color-mix(in srgb, var(--bg-card) 92%, transparent)',
              borderColor: 'var(--border-hairline)',
              boxShadow: '0 10px 30px rgba(0, 0, 0, 0.2)',
            }}
          >
            <span className="tabular-nums text-[13px] font-semibold">
              已选 {activeSelectedInFilter.length} 项
            </span>
            <button
              type="button"
              onClick={() =>
                setSelectedIds((prev) => {
                  const next = new Set(prev);
                  for (const a of filteredAccounts) next.add(a.id);
                  return next;
                })
              }
              className="text-[12px] font-medium hover:underline"
              style={{ color: 'var(--color-accent)' }}
            >
              全选当前
            </button>
            <button
              type="button"
              onClick={() => setSelectedIds(new Set())}
              className="text-[12px] font-medium hover:underline"
              style={{ color: 'var(--text-secondary)' }}
            >
              取消选择
            </button>

            <div className="h-4 w-px" style={{ backgroundColor: 'var(--border-hairline)' }} />

            <label
              className="inline-flex cursor-pointer items-center gap-1.5 text-[12px] select-none"
              style={{ color: 'var(--text-secondary)' }}
            >
              <input
                type="checkbox"
                checked={includeSensitiveExport}
                onChange={(e) => setIncludeSensitiveExport(e.target.checked)}
                className="h-3.5 w-3.5 accent-[var(--color-accent)]"
              />
              含敏感备注
            </label>

            <button
              type="button"
              onClick={() => openRtExtractorModal(activeSelectedInFilter.map((a) => a.id))}
              className="inline-flex items-center gap-1 rounded-[7px] border px-2.5 py-1 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
                color: 'var(--text-primary)',
              }}
            >
              <KeyRound size={12} />
              提取 RT
            </button>

            <button
              type="button"
              onClick={() => void handleExportSelected()}
              className="inline-flex items-center gap-1 rounded-[7px] border px-2.5 py-1 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
                color: 'var(--text-primary)',
              }}
            >
              <Upload size={12} />
              导出
            </button>

            <button
              type="button"
              onClick={() => void handleStartBatchDelete()}
              className="inline-flex items-center gap-1 rounded-[7px] border px-2.5 py-1 text-[12px] font-semibold transition-colors hover:brightness-95"
              style={{
                color: 'var(--color-red)',
                backgroundColor: 'color-mix(in srgb, var(--color-red) 12%, transparent)',
                borderColor: 'color-mix(in srgb, var(--color-red) 28%, transparent)',
              }}
            >
              <Trash2 size={12} />
              移入回收站
            </button>
          </div>
        </div>
      )}

      {/* All 7 Modals */}
      <LaunchSwitchModal
        open={Boolean(switchTarget)}
        account={switchTarget}
        onClose={() => setSwitchTarget(null)}
      />
      <AddAccountModal open={addAccountModalOpen} onClose={closeAddAccountModal} />
      <RefreshTokenExtractorModal
        open={rtExtractorModalOpen}
        targetAccountIds={rtExtractorAccountIds}
        onClose={closeRtExtractorModal}
      />
      <AccountNotes2FAModal
        open={Boolean(notesTarget)}
        account={notesTarget}
        onClose={() => setNotesTarget(null)}
      />
      <AccountErrorDetailModal
        open={Boolean(errorTarget)}
        account={errorTarget}
        onClose={() => setErrorTarget(null)}
      />
      <RecycleBinModal open={recycleBinOpen} onClose={() => setRecycleBinOpen(false)} />
      <SwitchHistoryModal
        open={switchHistoryOpen}
        onClose={() => setSwitchHistoryOpen(false)}
      />
    </div>
  );
}
