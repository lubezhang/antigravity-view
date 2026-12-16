import { useState } from 'react';
import {
  BatteryCharging,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  DollarSign,
  Flame,
  Gauge,
  Info,
  RefreshCw,
} from 'lucide-react';
import type {
  PaidAccountRunwayContribution,
  PaidAccountRunwayEstimate,
  RunwayBottleneck,
  RunwayBurnRateWindow,
  RunwayHealthLevel,
  RunwayQuotaPool,
} from '@/types/ipc';
import {
  formatCompactRunwayDuration,
  formatExactClock,
  formatResetCompact,
  formatRunwayDuration,
  formatTokenRatePerHour,
  formatUsdRatePerHour,
  getQuotaColorVar,
} from '@/lib/format';
import { QuotaProgressBar } from '@/components/ui/ProgressBar';
import { TierBadge } from '@/components/ui/TierBadge';

export interface PaidAccountRunwaySectionProps {
  estimate: PaidAccountRunwayEstimate | null;
  selectedWindow: RunwayBurnRateWindow;
  includeCache: boolean;
  isRefreshing: boolean;
  onSelectWindow: (window: RunwayBurnRateWindow) => void;
  onOpenCalibration: () => void;
}

const RUNWAY_WINDOWS: readonly {
  value: RunwayBurnRateWindow;
  shortLabel: string;
  label: string;
}[] = [
  { value: 'auto', shortLabel: '实时', label: '智能实时' },
  { value: '15m', shortLabel: '15m', label: '近 15 分钟' },
  { value: '1h', shortLabel: '1h', label: '近 1 小时' },
  { value: 'today', shortLabel: '今天', label: '今天' },
  { value: '24h', shortLabel: '24h', label: '近 24 小时' },
  { value: '7d', shortLabel: '7d', label: '近 7 天' },
];

function getWindowLabel(win: RunwayBurnRateWindow): string {
  return RUNWAY_WINDOWS.find((w) => w.value === win)?.label ?? win;
}

function getPoolLabel(pool: RunwayQuotaPool): { label: string; shortLabel: string } {
  if (pool === 'claude') {
    return { label: 'Claude / 3P 池', shortLabel: 'Claude/3P' };
  }
  return { label: 'Gemini 共享池', shortLabel: 'Gemini' };
}

function getBottleneckLabel(bottleneck: RunwayBottleneck): string {
  switch (bottleneck) {
    case 'none':
      return '配额充足';
    case 'fiveHourRateLimited':
      return '5 小时窗口打满（冷却中）';
    case 'weeklyExhausted':
      return '周限额耗尽';
    case 'mixed':
      return '5h 与周限额同时触顶';
  }
}

function getHealthMeta(level: RunwayHealthLevel | string): {
  color: string;
  badgeText: string;
  isUnavailable: boolean;
} {
  switch (level) {
    case 'sustainable':
      return { color: 'var(--color-green)', badgeText: '可持续循环', isUnavailable: false };
    case 'healthy':
      return { color: 'var(--color-accent)', badgeText: '续航充裕', isUnavailable: false };
    case 'warning':
      return { color: 'var(--color-orange)', badgeText: '偏紧关注', isUnavailable: false };
    case 'critical':
      return { color: 'var(--color-red)', badgeText: '即将耗尽', isUnavailable: false };
    case 'unavailable':
    default:
      return { color: 'var(--text-secondary)', badgeText: '等待样本', isUnavailable: true };
  }
}

function formatMultiplier(m: number): string {
  if (Math.abs(m - Math.round(m)) < 0.001) {
    return `${Math.round(m)}×`;
  }
  return `${m.toFixed(1)}×`;
}

function hasBurnUsage(snap: PaidAccountRunwayEstimate['activeBurnRate']): boolean {
  return snap.callCount > 0 && (snap.totalCostUsd > 0 || snap.totalTokens > 0);
}

export function PaidAccountRunwaySection({
  estimate,
  selectedWindow,
  includeCache,
  isRefreshing,
  onSelectWindow,
  onOpenCalibration,
}: PaidAccountRunwaySectionProps) {
  const [showAccountBreakdown, setShowAccountBreakdown] = useState(false);

  if (!estimate) {
    return (
      <div className="flex items-center justify-between py-3 text-[12px] text-[var(--text-secondary)]">
        <div className="flex items-center gap-2">
          <Gauge size={14} className="text-[var(--text-tertiary)]" />
          <span className="font-semibold text-[var(--text-primary)]">付费账号池续航预估</span>
          <span className="text-[var(--text-tertiary)]">正在计算付费池实时续航…</span>
        </div>
        <button
          type="button"
          onClick={onOpenCalibration}
          className="text-[11px] font-medium text-[var(--color-accent)] hover:underline"
        >
          查看配额校准详情
        </button>
      </div>
    );
  }

  const health = getHealthMeta(estimate.healthLevel);
  const poolMeta = getPoolLabel(estimate.bindingPool);
  const horizonDays = Math.max(1, Math.round((estimate.horizonHours || 720) / 24));
  const displayedTokenRate = includeCache
    ? estimate.activeBurnRate.tokensPerHour
    : estimate.activeBurnRate.nonCacheTokensPerHour;
  const displayedInstant15mRate = includeCache
    ? estimate.instant15mBurnRate.tokensPerHour
    : estimate.instant15mBurnRate.nonCacheTokensPerHour;
  const activeHasUsage = hasBurnUsage(estimate.activeBurnRate);
  const instantHasUsage = hasBurnUsage(estimate.instant15mBurnRate);
  const activeNowPaidCount = estimate.accountContributions.filter((c) => !c.isExhaustedNow).length;

  const tierDistributionText = estimate.tierBreakdown
    .map((t) => `${t.count}× ${t.label}`)
    .join(' · ');

  const capacityFootnote = (() => {
    const parts: string[] = [];
    if (estimate.capacitySource === 'calibrated') {
      const spanText =
        estimate.calibrationSpanHours != null
          ? `近 ${estimate.calibrationSpanHours.toFixed(1)}h`
          : '历史观测';
      parts.push(
        `容量口径：实测校准（${spanText} · 5h降幅 ${estimate.calibrationFiveHourDrop.toFixed(0)}% / 周降幅 ${estimate.calibrationWeeklyDrop.toFixed(0)}% · Pro 5h≈$${estimate.proFiveHourCapacityUsd.toFixed(1)} / 周≈$${estimate.proWeeklyCapacityUsd.toFixed(1)}）`,
      );
    } else {
      parts.push(
        `容量口径：基准经验估算（Pro 5h≈$${estimate.proFiveHourCapacityUsd.toFixed(0)} / 周≈$${estimate.proWeeklyCapacityUsd.toFixed(0)}，随使用自动校准）`,
      );
    }
    const ignored: string[] = [];
    if (estimate.ignoredFreeCount > 0) ignored.push(`${estimate.ignoredFreeCount} 免费`);
    if (estimate.unavailablePaidCount > 0)
      ignored.push(`${estimate.unavailablePaidCount} 不可用付费`);
    if (estimate.ignoredUnknownCount > 0)
      ignored.push(`${estimate.ignoredUnknownCount} 未识别套餐`);
    if (ignored.length > 0) {
      parts.push(`已过滤：${ignored.join(' / ')}`);
    }
    return parts.join(' · ');
  })();

  return (
    <div className="flex flex-col gap-3.5">
      {/* Header Row */}
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <Gauge size={15} style={{ color: health.color }} />
          <h3 className="text-[14.5px] font-semibold text-[var(--text-primary)]">
            付费账号池续航预估
          </h3>

          <span
            className="inline-flex items-center gap-1 rounded-full px-2 py-[2.5px] text-[10.5px] font-semibold leading-none"
            style={{
              color: health.color,
              backgroundColor: `color-mix(in srgb, ${health.color} 12%, transparent)`,
            }}
          >
            <span
              className="h-1.5 w-1.5 rounded-full"
              style={{
                backgroundColor: health.isUnavailable ? 'var(--text-tertiary)' : health.color,
              }}
            />
            {health.badgeText}
          </span>

          {estimate.ignoredFreeCount > 0 && (
            <span
              className="rounded-full px-2 py-[2.5px] text-[10.5px] font-medium leading-none text-[var(--text-secondary)]"
              style={{ backgroundColor: 'var(--bg-pill)' }}
            >
              已忽略 {estimate.ignoredFreeCount} 个免费账号
            </span>
          )}

          {!estimate.unavailableReason && (
            <span
              className="rounded-full px-2 py-[2.5px] text-[10.5px] font-medium leading-none"
              style={{
                color: 'var(--color-accent)',
                backgroundColor: 'color-mix(in srgb, var(--color-accent) 11%, transparent)',
              }}
            >
              {poolMeta.label}
            </span>
          )}
        </div>

        {/* Burn rate window switcher */}
        <div
          className="inline-flex items-center gap-0.5 rounded-[7px] border p-0.5"
          style={{
            backgroundColor: 'var(--token-bg-control)',
            borderColor: 'var(--token-border)',
          }}
        >
          {RUNWAY_WINDOWS.map((win) => {
            const active = selectedWindow === win.value;
            return (
              <button
                key={win.value}
                type="button"
                title={`按「${win.label}」的 Token 消耗速度预估可用时长`}
                onClick={() => onSelectWindow(win.value)}
                className="h-[22px] rounded-[5px] px-2 text-[11px] transition-colors"
                style={{
                  fontWeight: active ? 600 : 400,
                  color: active ? 'var(--text-primary)' : 'var(--text-secondary)',
                  backgroundColor: active ? 'var(--bg-pill)' : 'transparent',
                }}
              >
                {win.shortLabel}
              </button>
            );
          })}
        </div>
      </div>

      {/* Main Content: Left Hero Duration + Right 2x2 Metrics Grid */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(416px,490px)]">
        {/* Hero Continuous Runtime Card */}
        <div
          className="flex min-h-[126px] flex-col justify-between gap-2.5 rounded-[10px] border p-3.5"
          style={{
            backgroundColor: `color-mix(in srgb, ${health.color} ${health.isUnavailable ? 4 : 7}%, transparent)`,
            borderColor: `color-mix(in srgb, ${health.color} ${health.isUnavailable ? 14 : 22}%, transparent)`,
          }}
        >
          {estimate.unavailableReason ? (
            <>
              <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                预计连续可用时长
              </span>
              <div className="font-rounded text-[28px] leading-tight font-bold text-[var(--text-secondary)]">
                暂无法预估
              </div>
              <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
                {estimate.unavailableReason}
              </p>
            </>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                  按当前速率预计可用（含 5h / 周自动重置轮切）
                </span>
                {selectedWindow === 'auto' && estimate.activeBurnRate.window !== '1h' && (
                  <span
                    className="rounded-full px-1.5 py-[1.5px] text-[10px] font-medium text-[var(--text-secondary)]"
                    style={{ backgroundColor: 'var(--bg-pill)' }}
                  >
                    自动回退：{getWindowLabel(estimate.activeBurnRate.window)}
                  </span>
                )}
              </div>

              <div
                className="font-rounded tabular-nums text-[32px] leading-tight font-bold tracking-tight"
                style={{
                  color: estimate.isSustainable ? health.color : 'var(--text-primary)',
                }}
              >
                {estimate.continuousRunwayHours != null
                  ? formatRunwayDuration(
                      estimate.continuousRunwayHours,
                      estimate.isSustainable,
                      horizonDays,
                    )
                  : '—'}
              </div>

              {estimate.isSustainable ? (
                <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
                  付费池周再生速率高于当前消耗速度（稳态负载{' '}
                  {estimate.steadyStateLoadRatio != null
                    ? `${Math.round(estimate.steadyStateLoadRatio * 100)}%`
                    : '—'}
                  ），多账号自动轮切可长期不断供。
                </p>
              ) : (
                <div className="flex flex-col gap-1">
                  <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
                    {estimate.estimatedExhaustedAtMs != null && (
                      <span
                        className="tabular-nums inline-flex items-center gap-1 font-medium"
                        style={{ color: health.color }}
                      >
                        <Clock size={12} />
                        预计耗尽：{formatExactClock(estimate.estimatedExhaustedAtMs)}
                      </span>
                    )}
                    <span className="text-[var(--text-tertiary)]">·</span>
                    <span className="text-[var(--text-secondary)]">
                      瓶颈：{getBottleneckLabel(estimate.bottleneck)}
                    </span>
                  </div>
                  {estimate.nextRecoveryAtMs != null && (
                    <div className="tabular-nums text-[11px] text-[var(--text-tertiary)]">
                      耗尽后最近一次恢复：{formatExactClock(estimate.nextRecoveryAtMs)}（
                      {formatResetCompact(estimate.nextRecoveryAtMs, estimate.generatedAtMs) ?? '—'}
                      ）
                    </div>
                  )}
                </div>
              )}
            </>
          )}
        </div>

        {/* 2x2 Live Metrics Grid */}
        <div className="grid grid-cols-2 gap-2">
          <MetricCell
            icon={<Flame size={11} style={{ color: 'var(--color-orange)' }} />}
            title={includeCache ? '实时 Token 速度' : '实时非缓存速度'}
            value={activeHasUsage ? formatTokenRatePerHour(displayedTokenRate) : '0 / h'}
            subtitle={
              instantHasUsage
                ? `近 15m 瞬时：${formatTokenRatePerHour(displayedInstant15mRate)}`
                : '近 15m 暂无新调用'
            }
          />
          <MetricCell
            icon={<DollarSign size={11} style={{ color: 'var(--color-accent)' }} />}
            title={`${poolMeta.shortLabel} 配额速率`}
            value={
              estimate.bindingPoolUsdPerHour > 0
                ? formatUsdRatePerHour(estimate.bindingPoolUsdPerHour)
                : '$0.00 / h'
            }
            subtitle={`${getWindowLabel(estimate.activeBurnRate.window)} · ${estimate.activeBurnRate.callCount} 次调用`}
          />
          <MetricCell
            icon={<BatteryCharging size={11} style={{ color: 'var(--color-teal)' }} />}
            title="当前存量直算"
            value={
              estimate.stockRunwayHours != null
                ? formatRunwayDuration(estimate.stockRunwayHours)
                : '—'
            }
            subtitle={
              estimate.pendingLocalDeductionUsd >= 0.01
                ? `立即可用 ≈ $${estimate.totalImmediateAvailableUsd.toFixed(1)}（已预扣 $${estimate.pendingLocalDeductionUsd.toFixed(2)}）`
                : `不计重置 · 立即可用 ≈ $${estimate.totalImmediateAvailableUsd.toFixed(1)}`
            }
          />
          <MetricCell
            icon={<RefreshCw size={11} style={{ color: 'var(--color-purple)' }} />}
            title="付费池稳态负载"
            value={
              estimate.steadyStateLoadRatio != null
                ? `${(estimate.steadyStateLoadRatio * 100).toFixed(1)}%`
                : '—'
            }
            subtitle={`周再生 ${formatUsdRatePerHour(estimate.weeklyRegenUsdPerHour)} · ${estimate.eligiblePaidCount} 付费号`}
          />
        </div>
      </div>

      {/* Collapsible Per-Account Paid Breakdown */}
      {estimate.accountContributions.length > 0 && (
        <div className="flex flex-col gap-2">
          <button
            type="button"
            onClick={() => setShowAccountBreakdown((v) => !v)}
            className="flex w-full items-center gap-1.5 text-left transition-opacity hover:opacity-85"
          >
            <span className="inline-flex w-3 items-center justify-center text-[var(--text-secondary)]">
              {showAccountBreakdown ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
            </span>
            <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">
              参与预估的付费账号明细（{estimate.eligiblePaidCount} 个付费 · 当前有余量{' '}
              {activeNowPaidCount} 个）
            </span>
            {tierDistributionText && (
              <span className="text-[11px] text-[var(--text-tertiary)]">
                · {tierDistributionText}
              </span>
            )}
            <span className="ml-auto text-[11px] font-medium text-[var(--color-accent)]">
              {showAccountBreakdown ? '收起' : '展开'}
            </span>
          </button>

          {showAccountBreakdown && (
            <div
              className="overflow-hidden rounded-[9px] border"
              style={{
                backgroundColor: 'var(--token-bg-control)',
                borderColor: 'var(--token-border)',
              }}
            >
              {estimate.accountContributions.map((item, idx) => (
                <AccountContributionRow
                  key={item.accountId}
                  item={item}
                  generatedAtMs={estimate.generatedAtMs}
                  showTopDivider={idx > 0}
                />
              ))}
            </div>
          )}
        </div>
      )}

      {/* Footer Meta */}
      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
        <div className="flex min-w-0 items-center gap-1.5 text-[var(--text-secondary)]">
          {estimate.capacitySource === 'calibrated' ? (
            <CheckCircle2 size={12} className="shrink-0" style={{ color: 'var(--color-green)' }} />
          ) : (
            <Info size={12} className="shrink-0 text-[var(--text-secondary)]" />
          )}
          <span className="truncate" title={capacityFootnote}>
            {capacityFootnote}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-2.5">
          {isRefreshing && <span className="text-[10.5px] text-[var(--text-tertiary)]">实时同步中…</span>}
          <button
            type="button"
            onClick={onOpenCalibration}
            className="text-[11px] font-medium text-[var(--color-accent)] hover:underline"
          >
            查看配额校准详情
          </button>
        </div>
      </div>
    </div>
  );
}

function MetricCell({
  icon,
  title,
  value,
  subtitle,
}: {
  icon: React.ReactNode;
  title: string;
  value: string;
  subtitle: string;
}) {
  return (
    <div
      className="flex min-h-[60px] flex-col justify-center gap-1 rounded-[8.5px] border px-3 py-2"
      style={{
        backgroundColor: 'var(--token-bg-control)',
        borderColor: 'var(--token-border)',
      }}
    >
      <div className="flex items-center gap-1.5">
        <span className="inline-flex shrink-0 items-center">{icon}</span>
        <span className="truncate text-[10.5px] font-medium text-[var(--text-secondary)]">
          {title}
        </span>
      </div>
      <div className="font-rounded tabular-nums truncate text-[15px] leading-snug font-bold text-[var(--text-primary)]">
        {value}
      </div>
      <div
        className="tabular-nums truncate text-[10px] text-[var(--text-tertiary)]"
        title={subtitle}
      >
        {subtitle}
      </div>
    </div>
  );
}

function AccountContributionRow({
  item,
  generatedAtMs,
  showTopDivider,
}: {
  item: PaidAccountRunwayContribution;
  generatedAtMs: number;
  showTopDivider: boolean;
}) {
  const shortPercent = Math.round(item.shortFraction * 100);
  const weeklyPercent = Math.round(item.weeklyFraction * 100);

  return (
    <div
      className="flex flex-wrap items-center gap-3 px-3 py-2.5"
      style={{
        borderTop: showTopDivider ? '1px solid var(--border-hairline)' : undefined,
      }}
    >
      <div className="min-w-[200px] flex-1">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="max-w-[220px] truncate text-[12px] font-medium text-[var(--text-primary)]">
            {item.email}
          </span>
          <TierBadge tier={{ tierClass: item.tierClass, label: item.tierLabel }} size="xs" />
          <span
            className="tabular-nums rounded-full px-1.5 py-[1px] text-[10px] font-medium text-[var(--text-secondary)]"
            style={{ backgroundColor: 'var(--bg-pill)' }}
          >
            {formatMultiplier(item.capacityMultiplier)}
          </span>
        </div>
        <div className="tabular-nums mt-0.5 flex flex-wrap items-center gap-2 text-[10px] text-[var(--text-tertiary)]">
          {item.shortResetAtMs != null && (
            <span>5h 重置：{formatResetCompact(item.shortResetAtMs, generatedAtMs) ?? '—'}</span>
          )}
          {item.hasWeeklyWindow && item.weeklyResetAtMs != null && (
            <span>周重置：{formatResetCompact(item.weeklyResetAtMs, generatedAtMs) ?? '—'}</span>
          )}
        </div>
      </div>

      {/* 5h Bar */}
      <div className="flex w-[96px] shrink-0 flex-col gap-1">
        <div className="flex items-center justify-between text-[10px]">
          <span className="text-[var(--text-secondary)]">5h</span>
          <span
            className="tabular-nums text-[10.5px] font-semibold"
            style={{ color: getQuotaColorVar(shortPercent, true) }}
          >
            {shortPercent}%
          </span>
        </div>
        <QuotaProgressBar percent={shortPercent} height={4.5} preferBlue />
      </div>

      {/* Weekly Bar */}
      <div className="flex w-[96px] shrink-0 flex-col gap-1">
        <div className="flex items-center justify-between text-[10px]">
          <span className="text-[var(--text-secondary)]">周限额</span>
          <span
            className="tabular-nums text-[10.5px] font-semibold"
            style={{
              color: item.hasWeeklyWindow
                ? getQuotaColorVar(weeklyPercent, false)
                : 'var(--text-tertiary)',
            }}
          >
            {item.hasWeeklyWindow ? `${weeklyPercent}%` : '—'}
          </span>
        </div>
        <div className={item.hasWeeklyWindow ? '' : 'opacity-35'}>
          <QuotaProgressBar percent={item.hasWeeklyWindow ? weeklyPercent : 100} height={4.5} />
        </div>
      </div>

      {/* Stock Runway */}
      <div className="flex w-[104px] shrink-0 flex-col items-end gap-0.5 text-right">
        {item.isWeeklyBlockedNow ? (
          <span className="text-[11px] font-semibold" style={{ color: 'var(--color-red)' }}>
            周限额耗尽
          </span>
        ) : item.isExhaustedNow ? (
          <span className="text-[11px] font-semibold" style={{ color: 'var(--color-orange)' }}>
            5h 冷却中
          </span>
        ) : item.stockRunwayHours != null ? (
          <span className="tabular-nums text-[11.5px] font-semibold text-[var(--text-primary)]">
            存量约 {formatCompactRunwayDuration(item.stockRunwayHours)}
          </span>
        ) : (
          <span className="text-[11px] text-[var(--text-secondary)]">待测速</span>
        )}
        <span className="tabular-nums text-[10px] text-[var(--text-tertiary)]">
          可用 ≈ ${item.immediateAvailableUsd.toFixed(1)}
        </span>
      </div>
    </div>
  );
}
