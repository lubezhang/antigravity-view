import { useEffect, useMemo, useState } from 'react';
import { ask as confirmDialog } from '@tauri-apps/plugin-dialog';
import { ArrowDownToLine, Power, RefreshCw, RotateCcw, UserPlus } from 'lucide-react';
import type { Account, AppConfig, RefreshStatePayload, UpdateState } from '@/types/ipc';
import { ipc, onEvent } from '@/lib/ipc';
import { getQuotaColorVar, isWeeklyWindow, normalizeTier } from '@/lib/format';
import { applyThemeMode } from '@/stores/appStore';
import { AccountAvatar } from '@/components/icons/AccountAvatar';
import { SpinnerIcon, StatusDot } from '@/components/ui/Primitives';
import { QuotaProgressBar, RingGauge } from '@/components/ui/ProgressBar';
import { CreditsBadge, TierBadge } from '@/components/ui/TierBadge';
import {
  clientDisplayName,
  formatDisplayEmail,
  getOverallQuotaPercent,
  projectEffectiveQuota,
} from '@/features/accounts/AccountEntryCard';

interface HeroQuotaItem {
  id: string;
  title: string;
  percent: number;
  isWeekly: boolean;
}

function extractHeroQuotaItems(account: Account): HeroQuotaItem[] {
  const q = projectEffectiveQuota(account.quota);
  if (!q) return [];
  const items: HeroQuotaItem[] = [];
  const groups = q.quota_summary_groups ?? [];
  const findWin = (pred: (id: string, period: string) => boolean) => {
    for (const g of groups) {
      for (const w of g.windows) {
        if (pred(w.id.toLowerCase(), w.period.toLowerCase())) {
          return w;
        }
      }
    }
    return null;
  };
  const gemini5h = findWin((id, p) => id.includes('gemini') && p === '5h');
  if (gemini5h) {
    items.push({ id: gemini5h.id, title: 'Gemini 5h', percent: gemini5h.percentage, isWeekly: false });
  }
  const claude5h = findWin((id, p) => id.includes('claude') && p === '5h');
  if (claude5h) {
    items.push({ id: claude5h.id, title: 'Claude 5h', percent: claude5h.percentage, isWeekly: false });
  }
  const weekly =
    findWin((id, p) => id.includes('gemini') && p === 'weekly') ??
    findWin((id, p) => id.includes('claude') && p === 'weekly') ??
    findWin((_id, p) => isWeeklyWindow(p));
  if (weekly) {
    items.push({ id: weekly.id, title: 'Weekly', percent: weekly.percentage, isWeekly: true });
  }
  if (items.length === 0 && q.models.length > 0) {
    return q.models.slice(0, 3).map((m) => ({
      id: m.name,
      title: m.display_name || m.name,
      percent: m.percentage,
      isWeekly: false,
    }));
  }
  return items.slice(0, 3);
}

function totalCredits(account: Account): number {
  const credits = account.quota?.credits ?? [];
  let sum = 0;
  for (const c of credits) {
    const val = Number.parseFloat(c.credit_amount ?? '0');
    if (Number.isFinite(val)) sum += val;
  }
  return Math.floor(sum);
}

export function TrayPopover() {
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [currentAccountId, setCurrentAccountId] = useState<string | null>(null);
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [refreshState, setRefreshState] = useState<RefreshStatePayload>({
    isRefreshingAll: false,
    refreshingAccountIds: [],
    recentlyRefreshedAccountIds: [],
  });
  const [hoverId, setHoverId] = useState<string | null>(null);
  const [updaterState, setUpdaterState] = useState<UpdateState>({ status: 'idle' });

  useEffect(() => {
    let active = true;
    const unlisteners: (() => void)[] = [];

    const hydrate = async () => {
      try {
        const p = await ipc.bootstrapState();
        if (!active) return;
        applyThemeMode(p.config.themeMode);
        setAccounts(p.accounts);
        setCurrentAccountId(p.currentAccountId ?? null);
        setConfig(p.config);
        setRefreshState(p.refreshState);
        if (p.updaterSnapshot) {
          setUpdaterState(p.updaterSnapshot.state);
        }
      } catch {
        // ignore in preview
      }
    };
    void hydrate();

    void Promise.all([
      onEvent.accountsChanged((ev) => {
        setAccounts(ev.accounts);
        setCurrentAccountId(ev.currentAccountId ?? null);
      }),
      onEvent.configChanged((cfg) => {
        applyThemeMode(cfg.themeMode);
        setConfig(cfg);
      }),
      onEvent.refreshStateChanged((st) => setRefreshState(st)),
      onEvent.updaterStateChanged((snap) => setUpdaterState(snap.state)),
      onEvent.updaterDownloadProgress((progress) => {
        setUpdaterState((cur) =>
          cur.status === 'downloading' ? { ...cur, progress } : cur,
        );
      }),
    ]).then((fns) => {
      if (active) {
        unlisteners.push(...fns);
      } else {
        fns.forEach((f) => f());
      }
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        void ipc.hideTrayPopover();
      }
    };
    window.addEventListener('keydown', onKeyDown);

    return () => {
      active = false;
      window.removeEventListener('keydown', onKeyDown);
      unlisteners.forEach((u) => u());
    };
  }, []);

  const privacyMode = config?.privacyMode ?? false;
  const currentAccount = useMemo(
    () => accounts.find((a) => a.id === currentAccountId) ?? accounts[0] ?? null,
    [accounts, currentAccountId],
  );
  const others = useMemo(() => {
    return accounts
      .filter((a) => a.id !== currentAccount?.id)
      .sort((a, b) => (getOverallQuotaPercent(b) ?? -1) - (getOverallQuotaPercent(a) ?? -1));
  }, [accounts, currentAccount]);

  const handleQuickSwitch = async (target: Account) => {
    const clientLabel = clientDisplayName(config?.lastLaunchClient);
    const launchText =
      (config?.launchOnSwitch ?? true) ? '并自动重启客户端' : '（不重启客户端）';
    const confirmed = await confirmDialog(
      `确认切换至 ${formatDisplayEmail(target.email, privacyMode)}？\n目标客户端：${clientLabel}${launchText}`,
      { title: '确认切换账号', kind: 'info', okLabel: '确认切换', cancelLabel: '取消' },
    );
    if (!confirmed) return;
    try {
      await ipc.quickSwitch({ accountId: target.id });
    } catch {
      // backend emits toast on failure
    }
  };

  const heroItems = currentAccount ? extractHeroQuotaItems(currentAccount) : [];
  const currentOverall = currentAccount ? getOverallQuotaPercent(currentAccount) : null;
  const currentCredits = currentAccount ? totalCredits(currentAccount) : 0;

  return (
    <div
      className="glass-strong flex h-[440px] w-[330px] flex-col overflow-hidden rounded-[16px] border"
      style={{
        borderColor: 'var(--border-strong)',
        boxShadow: 'var(--shadow-pop)',
      }}
    >
      {/* Current Account Hero */}
      <div className="shrink-0 p-3.5">
        {currentAccount ? (
          <div className="flex flex-col gap-3">
            <div className="flex items-center gap-2.5">
              <AccountAvatar email={currentAccount.email} size={40} masked={privacyMode} />
              <div className="min-w-0 flex-1">
                <div
                  className="truncate text-[13.5px] font-semibold"
                  style={{ color: 'var(--text-primary)' }}
                >
                  {formatDisplayEmail(currentAccount.email, privacyMode)}
                </div>
                <div className="mt-1 flex flex-wrap items-center gap-1.5">
                  <span className="inline-flex items-center gap-1 text-[11px]" style={{ color: 'var(--text-secondary)' }}>
                    <StatusDot tone="green" size={6.5} />
                    当前
                  </span>
                  <TierBadge tier={normalizeTier(currentAccount.quota?.subscription_tier)} />
                  {currentCredits > 0 && <CreditsBadge credits={currentCredits} />}
                </div>
              </div>
              <RingGauge
                percent={currentOverall}
                size={46}
                strokeWidth={4.5}
                showLabel
                showPercentSign
              />
            </div>

            {heroItems.length > 0 ? (
              <div className="grid grid-cols-3 gap-2.5">
                {heroItems.map((item) => (
                  <div key={item.id} className="flex flex-col gap-1">
                    <span
                      className="truncate text-[10.5px] font-medium"
                      style={{ color: 'var(--text-secondary)' }}
                    >
                      {item.title}
                    </span>
                    <div className="flex items-center gap-1.5">
                      <QuotaProgressBar
                        percent={item.percent}
                        height={4.5}
                        preferBlue={item.isWeekly}
                        className="flex-1"
                      />
                      <span
                        className="tabular-nums text-[10.5px] font-semibold"
                        style={{ color: getQuotaColorVar(item.percent, item.isWeekly) }}
                      >
                        {item.percent}%
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <div className="text-[11.5px]" style={{ color: 'var(--text-secondary)' }}>
                暂无配额快照，点击下方刷新
              </div>
            )}
          </div>
        ) : (
          <div className="flex flex-col items-center gap-2 py-4 text-center">
            <UserPlus size={26} strokeWidth={1.5} style={{ color: 'var(--text-tertiary)' }} />
            <span className="text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
              尚未添加账号
            </span>
          </div>
        )}
      </div>

      <div className="h-px w-full shrink-0" style={{ backgroundColor: 'var(--border-hairline)' }} />

      {/* Switch List */}
      <div className="flex min-h-0 flex-1 flex-col">
        {accounts.length === 0 ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-2.5 p-4">
            <button
              type="button"
              onClick={() => void ipc.showMainWindow()}
              className="rounded-full px-4 py-1.5 text-[12px] font-medium text-white"
              style={{ backgroundColor: 'var(--color-accent)' }}
            >
              打开主窗口添加
            </button>
          </div>
        ) : others.length === 0 ? (
          <div
            className="flex flex-1 items-center justify-center text-[12px]"
            style={{ color: 'var(--text-secondary)' }}
          >
            没有其他账号可切换
          </div>
        ) : (
          <>
            <div className="flex shrink-0 items-center justify-between px-3.5 pt-2.5 pb-1">
              <span
                className="text-[11px] font-semibold"
                style={{ color: 'var(--text-secondary)' }}
              >
                切换至
              </span>
            </div>
            <div className="flex-1 overflow-y-auto px-2 py-1">
              {others.map((acc) => {
                const isSwitching = refreshState.switchingAccountId === acc.id;
                const isDisabled = acc.pending_oauth || acc.disabled;
                const isHovered = hoverId === acc.id;
                const pct = getOverallQuotaPercent(acc);

                return (
                  <button
                    key={acc.id}
                    type="button"
                    disabled={isDisabled || isSwitching}
                    onMouseEnter={() => setHoverId(acc.id)}
                    onMouseLeave={() => setHoverId((cur) => (cur === acc.id ? null : cur))}
                    onClick={() => void handleQuickSwitch(acc)}
                    className="flex w-full items-center gap-2 rounded-[8px] px-2 py-[7px] text-left transition-colors disabled:opacity-45"
                    style={{
                      backgroundColor: isHovered ? 'var(--bg-hover)' : 'transparent',
                    }}
                  >
                    <span
                      className="truncate text-[12.5px] font-normal"
                      style={{ color: 'var(--text-primary)' }}
                    >
                      {formatDisplayEmail(acc.email, privacyMode)}
                    </span>
                    <div className="ml-auto flex shrink-0 items-center gap-1.5">
                      {isSwitching ? (
                        <SpinnerIcon size={12} color="var(--color-accent)" />
                      ) : isHovered && !isDisabled ? (
                        <span
                          className="w-[86px] text-right text-[11.5px] font-semibold"
                          style={{ color: 'var(--color-accent)' }}
                        >
                          切换
                        </span>
                      ) : pct != null ? (
                        <>
                          <QuotaProgressBar percent={pct} height={5} className="w-[52px]" />
                          <span
                            className="tabular-nums w-[32px] text-right text-[11.5px] font-semibold"
                            style={{ color: getQuotaColorVar(pct) }}
                          >
                            {pct}%
                          </span>
                        </>
                      ) : (
                        <span className="text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
                          —
                        </span>
                      )}
                    </div>
                  </button>
                );
              })}
            </div>
          </>
        )}
      </div>

      <div className="h-px w-full shrink-0" style={{ backgroundColor: 'var(--border-hairline)' }} />

      {/* Footer */}
      <div className="flex shrink-0 items-center justify-between gap-1.5 px-3 py-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <button
            type="button"
            onClick={() => void ipc.showMainWindow()}
            className="btn-bezel shrink-0 rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium"
          >
            主窗口
          </button>
          {(updaterState.status === 'updateAvailable' ||
            updaterState.status === 'downloading' ||
            updaterState.status === 'readyToInstall') && (
            <button
              type="button"
              onClick={() => void ipc.updaterOpenDialogFromTray()}
              title="打开主窗口查看应用更新"
              className="inline-flex min-w-0 items-center gap-1 rounded-full border px-2 py-0.5 text-[10.5px] font-semibold transition-all hover:brightness-105 active:scale-95"
              style={{
                backgroundColor:
                  updaterState.status === 'readyToInstall'
                    ? 'color-mix(in srgb, var(--color-green) 16%, var(--bg-card))'
                    : 'color-mix(in srgb, var(--color-accent) 16%, var(--bg-card))',
                borderColor:
                  updaterState.status === 'readyToInstall'
                    ? 'color-mix(in srgb, var(--color-green) 42%, var(--border-hairline))'
                    : 'color-mix(in srgb, var(--color-accent) 42%, var(--border-hairline))',
                color:
                  updaterState.status === 'readyToInstall'
                    ? 'var(--color-green)'
                    : 'var(--color-accent)',
              }}
            >
              {updaterState.status === 'downloading' ? (
                <SpinnerIcon size={10} color="var(--color-accent)" />
              ) : updaterState.status === 'readyToInstall' ? (
                <RotateCcw size={10.5} />
              ) : (
                <ArrowDownToLine size={10.5} />
              )}
              <span className="tabular-nums truncate">
                {updaterState.status === 'updateAvailable' && `v${updaterState.info.latestVersion}`}
                {updaterState.status === 'downloading' &&
                  (updaterState.progress.percent != null
                    ? `${Math.round(updaterState.progress.percent)}%`
                    : '下载中')}
                {updaterState.status === 'readyToInstall' && '重启更新'}
              </span>
            </button>
          )}
        </div>
        <div className="flex items-center gap-1">
          <button
            type="button"
            disabled={refreshState.isRefreshingAll}
            onClick={() => void ipc.refreshAllQuotas()}
            title="刷新全部配额"
            className="flex h-[26px] w-[26px] items-center justify-center rounded-[7px] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
            style={{ color: 'var(--text-secondary)' }}
          >
            {refreshState.isRefreshingAll ? (
              <SpinnerIcon size={13} color="var(--color-accent)" variant="refresh" />
            ) : (
              <RefreshCw size={13} />
            )}
          </button>
          <button
            type="button"
            onClick={() => void ipc.quitApp()}
            title="退出 Antigravity View"
            className="flex h-[26px] w-[26px] items-center justify-center rounded-[7px] transition-colors hover:bg-[rgba(255,59,48,0.12)]"
            style={{ color: 'var(--color-red)' }}
          >
            <Power size={13.5} />
          </button>
        </div>
      </div>
    </div>
  );
}
