import { useMemo, useState, type CSSProperties } from 'react';
import {
  ArrowRight,
  ArrowRightLeft,
  Flame,
  Plus,
  RefreshCw,
  Sparkles,
  Star,
} from 'lucide-react';
import { useAppStore } from '@/stores/appStore';
import { AccountAvatar } from '@/components/icons/AccountAvatar';
import { QuotaFamilyIcon } from '@/components/icons/BrandIcons';
import { TierBadge, CreditsBadge } from '@/components/ui/TierBadge';
import { QuotaProgressBar, RingGauge } from '@/components/ui/ProgressBar';
import { SpinnerIcon, StatusDot } from '@/components/ui/Primitives';
import {
  formatDisplayEmail,
  getHeroQuotaItems,
  getOverallQuotaPercent,
  getQuotaFamilySections,
  getTotalAvailableCredits,
  pickRecommendedAccount,
  projectEffectiveQuota,
  type HeroQuotaItem,
} from '@/features/accounts/AccountEntryCard';
import {
  formatCompactRunwayDuration,
  formatCompactTokens,
  formatResetCompact,
  formatUsd,
  formatWindowPeriodLabel,
  isWeeklyWindow,
  parseTimestampMs,
} from '@/lib/format';
import { useCountUp, useNow } from '@/lib/hooks';
import type { DailyTrendPoint, HeatmapDayCell } from '@/types/ipc';
import { AccountOrbitMap } from './AccountOrbitMap';

function getHeroRingColor(item: Pick<HeroQuotaItem, 'id' | 'title' | 'percent' | 'isWeekly'>): string {
  if (item.percent <= 15) return 'var(--color-red)';
  if (item.isWeekly) return 'var(--color-weekly)';
  const lower = `${item.id} ${item.title}`.toLowerCase();
  if (lower.includes('claude')) return 'var(--color-claude)';
  if (lower.includes('gemini')) return 'var(--color-gemini)';
  return 'var(--color-accent)';
}

function getFamilyAccent(familyId: string): string {
  const lower = familyId.toLowerCase();
  if (lower.includes('gemini')) return 'var(--color-gemini)';
  if (lower.includes('claude')) return 'var(--color-claude)';
  if (lower.includes('carbon')) return 'var(--color-teal)';
  return 'var(--color-accent)';
}

function formatResetCaption(resetTime: string, nowMs: number): string {
  const label = formatResetCompact(resetTime, nowMs);
  if (!label) return '暂无倒计时';
  if (label.includes('重置')) return label;
  return label.endsWith('后') ? `${label}重置` : `${label}后重置`;
}

/**
 * Compute elapsed reset-cycle progress (0..100%) for the concentric outer ring.
 * Closer to reset => higher percentage (reaches 100% at reset time).
 */
function computeResetProgress(
  resetTime: string,
  period: string,
  id: string,
  nowMs: number,
): number | null {
  const targetMs = parseTimestampMs(resetTime);
  if (targetMs == null) return null;

  const remainingMs = targetMs - nowMs;
  if (remainingMs <= 0) return 100;

  let cycleMs = 5 * 3_600_000; // default 5h window
  const lower = `${period} ${id}`.toLowerCase();
  if (isWeeklyWindow(period, id)) {
    cycleMs = 7 * 86_400_000;
  } else {
    const hMatch = lower.match(/(\d+)\s*h/);
    const dMatch = lower.match(/(\d+)\s*d/);
    if (hMatch) cycleMs = Math.max(1, Number(hMatch[1])) * 3_600_000;
    else if (dMatch) cycleMs = Math.max(1, Number(dMatch[1])) * 86_400_000;
  }

  const elapsedRatio = 1 - remainingMs / cycleMs;
  return Math.max(0, Math.min(100, elapsedRatio * 100));
}

export function DashboardPage() {
  const accounts = useAppStore((s) => s.accounts);
  const currentAccountId = useAppStore((s) => s.currentAccountId);
  const config = useAppStore((s) => s.config);
  const refreshState = useAppStore((s) => s.refreshState);
  const defaultTokenReport = useAppStore((s) => s.defaultTokenReport);
  const paidRunwayEstimate = useAppStore((s) => s.paidRunwayEstimate);
  const isRefreshingTokenUsage = useAppStore((s) => s.isRefreshingTokenUsage);

  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const openAddAccountModal = useAppStore((s) => s.openAddAccountModal);
  const refreshAllQuotas = useAppStore((s) => s.refreshAllQuotas);
  const refreshAccountQuota = useAppStore((s) => s.refreshAccountQuota);
  const requestQuickSwitch = useAppStore((s) => s.requestQuickSwitch);
  const switchToRecommended = useAppStore((s) => s.switchToRecommended);
  const refreshTokenUsage = useAppStore((s) => s.refreshTokenUsage);

  const now = useNow(30_000);
  const privacyMode = config?.privacyMode ?? false;

  const currentAccount = useMemo(
    () => accounts.find((a) => a.id === currentAccountId) ?? accounts[0] ?? null,
    [accounts, currentAccountId],
  );

  const recommended = useMemo(
    () => pickRecommendedAccount(accounts, currentAccount?.id ?? null, now),
    [accounts, currentAccount?.id, now],
  );

  const heroFamilySections = useMemo(
    () => (currentAccount ? getQuotaFamilySections(currentAccount, now) : []),
    [currentAccount, now],
  );

  const heroFallbackItems = useMemo(
    () => (currentAccount && heroFamilySections.length === 0 ? getHeroQuotaItems(currentAccount, now) : []),
    [currentAccount, heroFamilySections.length, now],
  );

  const currentEffectiveQuota = currentAccount
    ? projectEffectiveQuota(currentAccount.quota, now)
    : null;
  const currentTier = currentEffectiveQuota?.subscription_tier ?? currentAccount?.quota?.subscription_tier ?? null;
  const currentCredits = currentAccount
    ? getTotalAvailableCredits(currentEffectiveQuota ?? undefined)
    : 0;

  const quickSwitchList = useMemo(() => {
    const recId = recommended?.id;
    return accounts
      .filter((a) => a.id !== currentAccount?.id)
      .sort((a, b) => {
        if (a.id === recId) return -1;
        if (b.id === recId) return 1;
        return (getOverallQuotaPercent(b, now) ?? -1) - (getOverallQuotaPercent(a, now) ?? -1);
      })
      .slice(0, 4);
  }, [accounts, currentAccount?.id, recommended?.id, now]);

  const isRefreshingCurrent = Boolean(
    currentAccount &&
      (refreshState.isRefreshingAll ||
        refreshState.refreshingAccountIds.includes(currentAccount.id)),
  );
  const isSwitching = refreshState.switchingAccountId != null;

  const totalTokens = defaultTokenReport?.totalTokens ?? 0;
  const totalCostUsd = defaultTokenReport?.totalCostUsd ?? 0;
  const animatedTokens = useCountUp(totalTokens, 820);
  const animatedCost = useCountUp(totalCostUsd, 820);

  const trendPoints = useMemo<DailyTrendPoint[]>(() => {
    const pts = defaultTokenReport?.dailyTrend ?? [];
    if (pts.length >= 2) {
      return pts.slice(-14);
    }
    const cells = defaultTokenReport?.heatmap365 ?? [];
    const recentCells = cells.slice(-14);
    if (recentCells.length >= 2) {
      return recentCells.map((cell) => {
        const d = new Date(cell.dateMs);
        const label = `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
        return {
          id: cell.id,
          dateMs: cell.dateMs,
          shortDateLabel: label,
          totalTokens: cell.totalTokens,
          inputTokens: 0,
          thinkingTokens: 0,
          outputTokens: 0,
          cacheTokens: 0,
          cacheReadTokens: 0,
          callCount: cell.callCount,
          cacheHitRate: 0,
        };
      });
    }
    return pts;
  }, [defaultTokenReport?.dailyTrend, defaultTokenReport?.heatmap365]);

  const heatmapCells = useMemo(() => {
    const cells = defaultTokenReport?.heatmap365 ?? [];
    // Show recent 112 days (16 weeks x 7 days) or compact rows
    return cells.slice(-140);
  }, [defaultTokenReport?.heatmap365]);

  return (
    <div className="h-full w-full overflow-y-auto px-6 pt-[66px] pb-7">
      <div className="stagger mx-auto flex w-full max-w-[1440px] flex-col gap-4">
        {/* ================================================================
            Row 1: Hero Spotlight — Active Account + 3 Luminous Ring Gauges
           ================================================================ */}
        <section
          data-spotlight
          className="liquid-card relative overflow-hidden p-5 sm:p-6"
          style={{
            ['--i' as string]: 0,
            ['--spot-color' as string]: '#7C6BFF',
          }}
        >
          {/* Subtle Hero Ambient Sheen */}
          <div
            aria-hidden
            className="pointer-events-none absolute -top-24 -right-24 h-64 w-64 rounded-full blur-3xl"
            style={{ background: 'radial-gradient(circle, rgba(124,107,255,0.22), transparent 70%)' }}
          />

          {currentAccount ? (
            <div className="relative z-10 flex flex-col justify-between gap-6 lg:flex-row lg:items-center">
              {/* Left: Identity + Primary Actions */}
              <div className="flex min-w-0 flex-col gap-4">
                <div className="flex items-center gap-2">
                  <span className="text-[12px] font-semibold tracking-[0.02em]" style={{ color: 'var(--text-secondary)' }}>
                    当前活跃账号
                  </span>
                  <span
                    className="inline-flex items-center gap-1 rounded-full px-2 py-[1px] text-[10.5px] font-semibold"
                    style={{
                      backgroundColor: 'color-mix(in srgb, var(--color-green) 14%, transparent)',
                      color: 'var(--color-green)',
                    }}
                  >
                    <StatusDot tone="green" size={5.5} pulsing />
                    运行中
                  </span>
                </div>

                <div className="flex items-center gap-4">
                  <div className="relative shrink-0">
                    <div
                      aria-hidden
                      className="absolute -inset-1 rounded-full opacity-55 blur-md"
                      style={{ background: 'linear-gradient(135deg, #32D75B, #3FA2FF)' }}
                    />
                    <div className="relative">
                      <AccountAvatar email={currentAccount.email} size={54} masked={privacyMode} />
                      <span
                        className="absolute right-0 bottom-0 h-[13px] w-[13px] rounded-full border-2"
                        style={{
                          backgroundColor: 'var(--color-green)',
                          borderColor: 'var(--bg-card-solid)',
                          boxShadow: '0 0 8px var(--color-green)',
                        }}
                      />
                    </div>
                  </div>

                  <div className="min-w-0">
                    <div
                      className="font-display truncate text-[19px] font-bold tracking-[-0.02em]"
                      style={{ color: 'var(--text-primary)' }}
                      title={formatDisplayEmail(currentAccount.email, privacyMode)}
                    >
                      {formatDisplayEmail(currentAccount.email, privacyMode)}
                    </div>
                    <div className="mt-1.5 flex flex-wrap items-center gap-2">
                      <TierBadge tier={currentTier} size="sm" />
                      {currentCredits > 0 && <CreditsBadge credits={currentCredits} />}
                      {recommended && (
                        <span
                          className="inline-flex items-center gap-1 rounded-full px-2 py-[1px] text-[11px]"
                          style={{
                            backgroundColor: 'var(--bg-pill)',
                            color: 'var(--text-secondary)',
                          }}
                        >
                          <Sparkles size={10.5} style={{ color: 'var(--color-green)' }} />
                          最佳备选：{formatDisplayEmail(recommended.email, privacyMode)}
                        </span>
                      )}
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2.5 pt-0.5">
                  <button
                    type="button"
                    disabled={isSwitching || accounts.length < 2}
                    onClick={() => void switchToRecommended()}
                    title="智能切换到配额最充裕的账号 (⇧⌘S)"
                    className="btn-brand inline-flex h-[34px] items-center gap-2 rounded-[10px] px-4 text-[13px] font-semibold disabled:cursor-not-allowed disabled:opacity-50"
                  >
                    {isSwitching ? (
                      <SpinnerIcon size={13} color="#fff" />
                    ) : (
                      <ArrowRightLeft size={13.5} strokeWidth={2.3} />
                    )}
                    <span>{isSwitching ? '正在切换…' : '智能切换'}</span>
                  </button>

                  <button
                    type="button"
                    disabled={isRefreshingCurrent}
                    onClick={() => void refreshAccountQuota(currentAccount.id)}
                    className="btn-bezel inline-flex h-[34px] items-center gap-1.5 rounded-[10px] px-3.5 text-[12.5px] font-medium disabled:opacity-55"
                  >
                    <RefreshCw
                      size={13.5}
                      strokeWidth={2}
                      className={isRefreshingCurrent ? 'animate-spin-smooth' : ''}
                    />
                    <span>{isRefreshingCurrent ? '同步中…' : '刷新'}</span>
                  </button>
                </div>
              </div>

              {/* Right: Model-Family Grouped Luminous Ring Gauges (Gemini first, 5h before Weekly) */}
              <div className="flex flex-wrap items-stretch justify-start gap-3 lg:justify-end">
                {heroFamilySections.length > 0 ? (
                  heroFamilySections.map((family) => {
                    const accent = getFamilyAccent(family.id);
                    return (
                      <div
                        key={family.id}
                        className="liquid-well flex flex-col gap-2.5 px-4 py-3"
                        style={{
                          borderColor: `color-mix(in srgb, ${accent} 22%, var(--border-hairline))`,
                        }}
                      >
                        {/* Family Group Header */}
                        <div className="flex items-center justify-between gap-2">
                          <span
                            className="inline-flex items-center gap-1.5 text-[11.5px] font-semibold tracking-[0.01em]"
                            style={{ color: 'var(--text-primary)' }}
                          >
                            <QuotaFamilyIcon family={family.id} size={12} color={accent} />
                            {family.title}
                          </span>
                          <span
                            className="h-[5px] w-[5px] rounded-full"
                            style={{
                              backgroundColor: accent,
                              boxShadow: `0 0 8px ${accent}`,
                            }}
                          />
                        </div>

                        {/* Windows inside family: 5h first, Weekly second */}
                        <div className="flex items-center gap-5">
                          {family.windows.map((w) => {
                            const weekly = isWeeklyWindow(w.period, w.id);
                            const periodLabel = formatWindowPeriodLabel(w.period, w.id);
                            const ringColor = getHeroRingColor({
                              id: `${family.id}-${w.id}`,
                              title: family.title,
                              percent: w.percentage,
                              isWeekly: weekly,
                            });
                            const resetProgress = computeResetProgress(w.reset_time, w.period, w.id, now);
                            const resetCaption = formatResetCaption(w.reset_time, now);
                            const tooltip =
                              resetProgress != null
                                ? `${family.title} ${periodLabel} · 剩余 ${Math.round(w.percentage)}% · 重置进度 ${Math.round(resetProgress)}%（${resetCaption}）`
                                : `${family.title} ${periodLabel} · 剩余 ${Math.round(w.percentage)}%`;
                            return (
                              <div key={w.id} className="flex min-w-[82px] flex-col items-center gap-1.5">
                                <RingGauge
                                  percent={w.percentage}
                                  size={82}
                                  strokeWidth={6}
                                  outerPercent={resetProgress}
                                  outerStrokeWidth={2.6}
                                  outerGap={3.5}
                                  outerColor="var(--color-teal)"
                                  colorOverride={ringColor}
                                  showLabel
                                  showPercentSign
                                  glow
                                  animated
                                  title={tooltip}
                                />
                                <div className="text-center leading-tight">
                                  <div
                                    className="text-[11.5px] font-semibold"
                                    style={{ color: 'var(--text-primary)' }}
                                  >
                                    {periodLabel}
                                  </div>
                                  <div
                                    className="font-mono-code tabular-nums mt-0.5 text-[10px] whitespace-nowrap"
                                    style={{ color: 'var(--text-tertiary)' }}
                                  >
                                    {resetCaption}
                                  </div>
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    );
                  })
                ) : heroFallbackItems.length > 0 ? (
                  heroFallbackItems.map((item) => {
                    const ringColor = getHeroRingColor(item);
                    const resetProgress = computeResetProgress(
                      item.resetTime,
                      item.isWeekly ? 'weekly' : '5h',
                      item.id,
                      now,
                    );
                    const resetCaption = formatResetCaption(item.resetTime, now);
                    return (
                      <div key={item.id} className="flex min-w-[88px] flex-col items-center gap-2">
                        <RingGauge
                          percent={item.percent}
                          size={86}
                          strokeWidth={6.5}
                          outerPercent={resetProgress}
                          outerStrokeWidth={2.6}
                          outerGap={3.5}
                          outerColor="var(--color-teal)"
                          colorOverride={ringColor}
                          showLabel
                          showPercentSign
                          glow
                          animated
                          title={
                            resetProgress != null
                              ? `${item.title} · 剩余 ${Math.round(item.percent)}% · 重置进度 ${Math.round(resetProgress)}%（${resetCaption}）`
                              : `${item.title} · 剩余 ${Math.round(item.percent)}%`
                          }
                        />
                        <div className="text-center leading-tight">
                          <div className="text-[12px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                            {item.title}
                          </div>
                          <div
                            className="font-mono-code tabular-nums mt-0.5 text-[10px] whitespace-nowrap"
                            style={{ color: 'var(--text-tertiary)' }}
                          >
                            {resetCaption}
                          </div>
                        </div>
                      </div>
                    );
                  })
                ) : (
                  <div
                    className="liquid-well flex items-center gap-3 px-4 py-3 text-[12.5px]"
                    style={{ color: 'var(--text-secondary)' }}
                  >
                    <span>暂无配额快照</span>
                    <button
                      type="button"
                      onClick={() => void refreshAllQuotas()}
                      className="btn-bezel rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium"
                    >
                      立即拉取
                    </button>
                  </div>
                )}
              </div>
            </div>
          ) : (
            <div className="relative z-10 flex flex-col items-center justify-center gap-3 py-8 text-center">
              <div className="font-display text-[16px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                还没有托管任何 Antigravity 账号
              </div>
              <p className="max-w-[420px] text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
                导入或登录你的第一个账号，即可在此一览 Claude / Gemini 实时配额环、星图切号与 Token 续航。
              </p>
              <button
                type="button"
                onClick={() => {
                  setSelectedSection('accounts');
                  openAddAccountModal();
                }}
                className="btn-brand inline-flex h-[34px] items-center gap-1.5 rounded-[10px] px-4 text-[13px] font-semibold"
              >
                <Plus size={14} strokeWidth={2.4} />
                添加第一个账号
              </button>
            </div>
          )}
        </section>

        {/* ================================================================
            Row 2: 3-Column Bento — Quick Switch | Token Usage | Account Orbit
           ================================================================ */}
        <div
          className="grid grid-cols-1 gap-4 lg:grid-cols-12"
          style={{ ['--i' as string]: 1 } as CSSProperties}
        >
          {/* Col 1: Quick Switch List */}
          <section
            data-spotlight
            className="liquid-card flex flex-col justify-between p-4 lg:col-span-4"
            style={{ ['--spot-color' as string]: '#32D75B' } as CSSProperties}
          >
            <div>
              <div className="mb-3 flex items-center justify-between gap-2">
                <span className="text-[13.5px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                  快速切换
                </span>
                <button
                  type="button"
                  onClick={() => setSelectedSection('accounts')}
                  className="inline-flex items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{ color: 'var(--text-secondary)' }}
                >
                  全部 {accounts.length}
                  <ArrowRight size={11} />
                </button>
              </div>

              {quickSwitchList.length === 0 ? (
                <div
                  className="liquid-well flex flex-col items-center justify-center gap-2 py-10 text-center text-[12px]"
                  style={{ color: 'var(--text-tertiary)' }}
                >
                  <span>暂无其他备选账号</span>
                  <button
                    type="button"
                    onClick={() => {
                      setSelectedSection('accounts');
                      openAddAccountModal();
                    }}
                    className="btn-bezel rounded-[8px] px-2.5 py-1 text-[11.5px]"
                  >
                    + 添加账号
                  </button>
                </div>
              ) : (
                <div className="flex flex-col gap-2">
                  {quickSwitchList.map((acc) => {
                    const isRec = acc.id === recommended?.id;
                    const qItems = getHeroQuotaItems(acc, now).slice(0, 2);
                    const switchingThis = refreshState.switchingAccountId === acc.id;

                    return (
                      <div
                        key={acc.id}
                        className="group flex items-center gap-2.5 rounded-[12px] border px-2.5 py-2 transition-all duration-200 hover:-translate-y-[1px]"
                        style={
                          isRec
                            ? {
                                background:
                                  'linear-gradient(135deg, color-mix(in srgb, var(--color-green) 14%, var(--bg-well)), color-mix(in srgb, var(--color-teal) 6%, var(--bg-well)))',
                                borderColor: 'color-mix(in srgb, var(--color-green) 36%, var(--border-hairline))',
                                boxShadow: '0 4px 16px -8px color-mix(in srgb, var(--color-green) 45%, transparent)',
                              }
                            : {
                                backgroundColor: 'var(--bg-well)',
                                borderColor: 'var(--border-hairline)',
                              }
                        }
                      >
                        <AccountAvatar email={acc.email} size={28} masked={privacyMode} />

                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1">
                            <span
                              className="truncate text-[12px] font-medium"
                              style={{ color: 'var(--text-primary)' }}
                              title={formatDisplayEmail(acc.email, privacyMode)}
                            >
                              {formatDisplayEmail(acc.email, privacyMode)}
                            </span>
                            {isRec && (
                              <Star
                                size={11}
                                fill="var(--color-green)"
                                style={{ color: 'var(--color-green)' }}
                                className="shrink-0"
                              />
                            )}
                          </div>

                          {/* Dual mini quota bars */}
                          <div className="mt-1.5 flex items-center gap-1.5">
                            {qItems.length > 0 ? (
                              qItems.map((qi) => (
                                <div key={qi.id} className="flex-1" title={`${qi.title}: ${Math.round(qi.percent)}%`}>
                                  <QuotaProgressBar
                                    percent={qi.percent}
                                    height={3.5}
                                    colorOverride={getHeroRingColor(qi)}
                                    glow={false}
                                  />
                                </div>
                              ))
                            ) : (
                              <div
                                className="h-[3.5px] flex-1 rounded-full"
                                style={{ backgroundColor: 'var(--bg-pill)' }}
                              />
                            )}
                          </div>
                        </div>

                        <button
                          type="button"
                          disabled={isSwitching}
                          onClick={() => requestQuickSwitch(acc)}
                          className="btn-bezel shrink-0 rounded-[8px] px-2.5 py-1 text-[11px] font-semibold disabled:opacity-50"
                        >
                          {switchingThis ? <SpinnerIcon size={11} /> : '切换'}
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </section>

          {/* Col 2: Token Usage & Smooth Dual-Curve Area Chart */}
          <section
            data-spotlight
            className="liquid-card flex flex-col justify-between p-4 lg:col-span-4"
            style={{ ['--spot-color' as string]: '#3FA2FF' } as CSSProperties}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-[13.5px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                Token 用量
              </span>
              <button
                type="button"
                onClick={() => setSelectedSection('tokenUsage')}
                className="inline-flex items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                style={{ color: 'var(--text-secondary)' }}
              >
                深度分析
                <ArrowRight size={11} />
              </button>
            </div>

            <div className="mt-2">
              <div className="flex items-baseline gap-1.5">
                <span
                  className="font-mono-code tabular-nums text-[26px] leading-none font-bold tracking-[-0.03em]"
                  style={{ color: 'var(--text-primary)' }}
                >
                  {formatCompactTokens(animatedTokens)}
                </span>
                <span className="text-[12px] font-medium" style={{ color: 'var(--text-secondary)' }}>
                  tokens
                </span>
              </div>
              <div className="mt-1 flex items-center justify-between text-[12px]" style={{ color: 'var(--text-secondary)' }}>
                <span className="font-mono-code tabular-nums">≈ {formatUsd(animatedCost)}</span>
                {paidRunwayEstimate?.stockRunwayHours != null && (
                  <span
                    className="inline-flex items-center gap-1 rounded-full px-2 py-[1px] text-[10.5px] font-semibold"
                    style={{
                      backgroundColor: 'color-mix(in srgb, var(--color-teal) 14%, transparent)',
                      color: 'var(--color-teal)',
                    }}
                  >
                    续航 {formatCompactRunwayDuration(paidRunwayEstimate.stockRunwayHours)}
                  </span>
                )}
              </div>
            </div>

            <div className="mt-3 flex-1">
              <DashboardTrendChart
                points={trendPoints}
                isRefreshing={isRefreshingTokenUsage}
                onScan={() => void refreshTokenUsage(true)}
              />
            </div>
          </section>

          {/* Col 3: Interactive Account Orbit Constellation */}
          <section
            data-spotlight
            className="liquid-card p-4 lg:col-span-4"
            style={{ ['--spot-color' as string]: '#A855F7' } as CSSProperties}
          >
            <AccountOrbitMap
              accounts={accounts}
              currentAccountId={currentAccount?.id ?? null}
              recommendedId={recommended?.id ?? null}
              privacyMode={privacyMode}
              now={now}
              onSelectAccount={(acc) => requestQuickSwitch(acc)}
              onAddAccount={() => {
                setSelectedSection('accounts');
                openAddAccountModal();
              }}
            />
          </section>
        </div>

        {/* ================================================================
            Row 3: Bottom Full-Width Activity & Coverage Heatmap Strip
           ================================================================ */}
        <section
          data-spotlight
          className="liquid-card p-4"
          style={{
            ['--i' as string]: 2,
            ['--spot-color' as string]: '#8B5CF6',
          } as CSSProperties}
        >
          <DashboardHeatmapStrip
            cells={heatmapCells}
            onOpenDetail={() => setSelectedSection('tokenUsage')}
          />
        </section>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Smooth Luminous Area Sparkline (SVG with Hover Crosshair Tooltip)
// ---------------------------------------------------------------------------

function DashboardTrendChart({
  points,
  isRefreshing,
  onScan,
}: {
  points: DailyTrendPoint[];
  isRefreshing: boolean;
  onScan: () => void;
}) {
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  const chart = useMemo(() => {
    if (points.length === 0) return null;
    const W = 320;
    const H = 112;
    const padX = 6;
    const padTop = 12;
    const padBottom = 6;
    const innerW = W - padX * 2;
    const innerH = H - padTop - padBottom;

    const maxVal = Math.max(1, ...points.map((p) => p.totalTokens));
    const coords = points.map((p, idx) => {
      const x =
        points.length === 1
          ? padX + innerW / 2
          : padX + (idx / (points.length - 1)) * innerW;
      const y = padTop + innerH - (p.totalTokens / maxVal) * innerH;
      const nonCache = Math.max(0, p.totalTokens - p.cacheTokens);
      const y2 = padTop + innerH - (nonCache / maxVal) * innerH;
      return { x, y, y2, p };
    });

    const smoothPath = (pts: { x: number; y: number }[]) => {
      if (pts.length === 1) return `M ${pts[0].x} ${pts[0].y}`;
      let d = `M ${pts[0].x} ${pts[0].y}`;
      for (let i = 0; i < pts.length - 1; i += 1) {
        const p0 = pts[i];
        const p1 = pts[i + 1];
        const cx = (p0.x + p1.x) / 2;
        d += ` C ${cx} ${p0.y}, ${cx} ${p1.y}, ${p1.x} ${p1.y}`;
      }
      return d;
    };

    const mainLine = smoothPath(coords.map((c) => ({ x: c.x, y: c.y })));
    const mainArea =
      coords.length === 1
        ? `M ${padX} ${coords[0].y} L ${W - padX} ${coords[0].y} L ${W - padX} ${H} L ${padX} ${H} Z`
        : `${mainLine} L ${coords[coords.length - 1].x} ${H} L ${coords[0].x} ${H} Z`;
    const subLine = smoothPath(coords.map((c) => ({ x: c.x, y: c.y2 })));

    return { W, H, coords, mainLine, mainArea, subLine };
  }, [points]);

  if (!chart) {
    return (
      <div
        className="liquid-well flex h-[126px] flex-col items-center justify-center gap-2 text-center text-[12px]"
        style={{ color: 'var(--text-tertiary)' }}
      >
        <span>尚未扫描本地 Token 用量日志</span>
        <button
          type="button"
          disabled={isRefreshing}
          onClick={onScan}
          className="btn-bezel inline-flex items-center gap-1.5 rounded-[8px] px-2.5 py-1 text-[11px] font-medium"
        >
          {isRefreshing ? <SpinnerIcon size={11} /> : <RefreshCw size={11} />}
          {isRefreshing ? '扫描中…' : '立即扫描'}
        </button>
      </div>
    );
  }

  const active = hoverIdx != null ? chart.coords[hoverIdx] : null;

  return (
    <div className="relative h-[126px] w-full select-none">
      {active && (
        <div
          className="glass-strong animate-badge-pop pointer-events-none absolute top-0 right-0 z-10 flex items-center gap-2 rounded-[9px] border px-2 py-1 text-[10.5px]"
          style={{
            borderColor: 'var(--border-strong)',
            color: 'var(--text-primary)',
          }}
        >
          <span style={{ color: 'var(--text-secondary)' }}>{active.p.shortDateLabel}</span>
          <span className="font-mono-code tabular-nums font-bold" style={{ color: 'var(--color-teal)' }}>
            {formatCompactTokens(active.p.totalTokens)}
          </span>
          <span className="tabular-nums" style={{ color: 'var(--text-tertiary)' }}>
            {active.p.callCount} 次
          </span>
        </div>
      )}

      <svg
        viewBox={`0 0 ${chart.W} ${chart.H}`}
        preserveAspectRatio="none"
        className="h-full w-full overflow-visible"
        onMouseLeave={() => setHoverIdx(null)}
      >
        <defs>
          <linearGradient id="dash-trend-stroke" x1="0%" y1="0%" x2="100%" y2="0%">
            <stop offset="0%" stopColor="#8B5CF6" />
            <stop offset="55%" stopColor="#4F94FF" />
            <stop offset="100%" stopColor="#2AD4E8" />
          </linearGradient>
          <linearGradient id="dash-trend-fill" x1="0%" y1="0%" x2="0%" y2="100%">
            <stop offset="0%" stopColor="#4F94FF" stopOpacity="0.34" />
            <stop offset="65%" stopColor="#8B5CF6" stopOpacity="0.12" />
            <stop offset="100%" stopColor="#8B5CF6" stopOpacity="0" />
          </linearGradient>
        </defs>

        {/* Area fill */}
        <path d={chart.mainArea} fill="url(#dash-trend-fill)" />

        {/* Secondary non-cache curve */}
        <path
          d={chart.subLine}
          fill="none"
          stroke="rgba(167, 139, 250, 0.38)"
          strokeWidth={1.4}
          strokeDasharray="3 3"
        />

        {/* Primary glowing line */}
        <path
          d={chart.mainLine}
          fill="none"
          stroke="url(#dash-trend-stroke)"
          strokeWidth={2.4}
          strokeLinecap="round"
        />

        {/* Hover crosshair & dot */}
        {active && (
          <g>
            <line
              x1={active.x}
              y1={8}
              x2={active.x}
              y2={chart.H}
              stroke="rgba(255,255,255,0.22)"
              strokeWidth={1}
              strokeDasharray="2 3"
            />
            <circle cx={active.x} cy={active.y} r={7} fill="#2AD4E8" fillOpacity={0.25} />
            <circle cx={active.x} cy={active.y} r={3.5} fill="#2AD4E8" stroke="#fff" strokeWidth={1.4} />
          </g>
        )}

        {/* Invisible hover columns */}
        {chart.coords.map((c, idx) => {
          const colW = chart.W / Math.max(1, chart.coords.length);
          return (
            <rect
              key={c.p.id}
              x={c.x - colW / 2}
              y={0}
              width={colW}
              height={chart.H}
              fill="transparent"
              onMouseEnter={() => setHoverIdx(idx)}
            />
          );
        })}
      </svg>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Bottom Violet Heatmap Strip
// ---------------------------------------------------------------------------

const HEAT_VARS = [
  'var(--token-heat-0)',
  'var(--token-heat-1)',
  'var(--token-heat-2)',
  'var(--token-heat-3)',
  'var(--token-heat-4)',
];

function DashboardHeatmapStrip({
  cells,
  onOpenDetail,
}: {
  cells: HeatmapDayCell[];
  onOpenDetail: () => void;
}) {
  const [hovered, setHovered] = useState<HeatmapDayCell | null>(null);

  const displayCells = useMemo(() => {
    if (cells.length > 0) return cells;
    // Render calm placeholder grid when not scanned yet
    return Array.from({ length: 112 }, (_, idx) => ({
      id: `placeholder-${idx}`,
      dateMs: 0,
      weekIndex: Math.floor(idx / 4),
      weekdayIndex: idx % 4,
      totalTokens: 0,
      callCount: 0,
      level: 0,
      isToday: false,
    }));
  }, [cells]);

  const activeDays = useMemo(
    () => cells.filter((c) => c.totalTokens > 0).length,
    [cells],
  );

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Flame size={14} style={{ color: 'var(--color-weekly)' }} />
          <span className="text-[13px] font-semibold" style={{ color: 'var(--text-primary)' }}>
            近期活跃度与配额覆盖热力阵
          </span>
          {cells.length > 0 && (
            <span
              className="tabular-nums rounded-full px-2 py-[1px] text-[10.5px]"
              style={{ backgroundColor: 'var(--bg-pill)', color: 'var(--text-secondary)' }}
            >
              近 {cells.length} 天 · 活跃 {activeDays} 天
            </span>
          )}
        </div>

        <div className="flex items-center gap-3 text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
          {hovered && hovered.dateMs > 0 ? (
            <span className="animate-badge-pop font-mono-code tabular-nums" style={{ color: 'var(--text-primary)' }}>
              {new Date(hovered.dateMs).toLocaleDateString('zh-CN')} · {formatCompactTokens(hovered.totalTokens)} tokens ({hovered.callCount} 次)
            </span>
          ) : (
            <div className="flex items-center gap-1">
              <span>低</span>
              {HEAT_VARS.map((v, i) => (
                <span
                  key={i}
                  className="inline-block h-[9px] w-[9px] rounded-[2.5px]"
                  style={{ backgroundColor: v }}
                />
              ))}
              <span>高</span>
            </div>
          )}

          <button
            type="button"
            onClick={onOpenDetail}
            className="inline-flex items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
            style={{ color: 'var(--text-secondary)' }}
          >
            查看完整年历
            <ArrowRight size={11} />
          </button>
        </div>
      </div>

      {/* Compact multi-row luminous violet tile matrix */}
      <div
        className="grid gap-[4px] overflow-x-auto pb-0.5"
        style={{
          gridTemplateRows: 'repeat(4, 12px)',
          gridAutoFlow: 'column',
          gridAutoColumns: 'minmax(12px, 1fr)',
        }}
        onMouseLeave={() => setHovered(null)}
      >
        {displayCells.map((cell) => {
          const level = Math.max(0, Math.min(4, cell.level));
          const isHov = hovered?.id === cell.id;
          return (
            <div
              key={cell.id}
              onMouseEnter={() => setHovered(cell)}
              className="rounded-[3px] transition-transform duration-150"
              style={{
                backgroundColor: HEAT_VARS[level],
                transform: isHov ? 'scale(1.28)' : undefined,
                boxShadow:
                  level >= 3
                    ? '0 0 8px -1px rgba(167, 139, 250, 0.55)'
                    : cell.isToday
                      ? '0 0 0 1px var(--color-teal)'
                      : undefined,
              }}
            />
          );
        })}
      </div>
    </div>
  );
}
