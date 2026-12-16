import { useState } from 'react';
import {
  AlertTriangle,
  CalendarClock,
  CheckCircle2,
  Crosshair,
  Info,
  RotateCcw,
  X,
} from 'lucide-react';
import { useAppStore } from '@/stores/appStore';
import { formatCompactTokens } from '@/lib/format';
import { Modal, SpinnerIcon } from '@/components/ui/Primitives';

export interface QuotaForecastModalProps {
  open: boolean;
  onClose: () => void;
}

export function QuotaForecastModal({ open, onClose }: QuotaForecastModalProps) {
  const forecastResult = useAppStore((s) => s.forecastResult);
  const calibrationResult = useAppStore((s) => s.calibrationResult);
  const rehydrateStatus = useAppStore((s) => s.rehydrateStatus);
  const isRefreshingTokenUsage = useAppStore((s) => s.isRefreshingTokenUsage);
  const refreshTokenUsage = useAppStore((s) => s.refreshTokenUsage);
  const setRehydrateHookEnabled = useAppStore((s) => s.setRehydrateHookEnabled);

  const [selectedDayOffset, setSelectedDayOffset] = useState<number | null>(null);
  const [togglingHook, setTogglingHook] = useState(false);

  const handleToggleHook = async () => {
    if (togglingHook) return;
    setTogglingHook(true);
    try {
      await setRehydrateHookEnabled(!(rehydrateStatus?.enabled ?? false));
    } finally {
      setTogglingHook(false);
    }
  };

  const selectedDay =
    selectedDayOffset != null
      ? forecastResult?.days.find((d) => d.dayOffset === selectedDayOffset) ?? null
      : null;

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="配额覆盖预测、容量校准与 Rehydrate Hook"
      className="max-w-[760px]"
      bodyClassName="flex flex-col gap-3.5 max-h-[460px]"
      headerExtra={
        <button
          type="button"
          disabled={isRefreshingTokenUsage}
          onClick={() => void refreshTokenUsage(true)}
          className="inline-flex h-7 items-center gap-1.5 rounded-[7px] border px-2.5 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
          style={{
            borderColor: 'var(--border-hairline)',
            backgroundColor: 'var(--bg-card)',
          }}
        >
          {isRefreshingTokenUsage ? (
            <SpinnerIcon size={11} color="var(--color-accent)" />
          ) : (
            <RotateCcw size={11} />
          )}
          <span>重算</span>
        </button>
      }
      footer={
        <button
          type="button"
          onClick={onClose}
          className="rounded-[7px] border px-3 py-1.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)]"
          style={{
            borderColor: 'var(--border-hairline)',
            backgroundColor: 'var(--bg-card)',
          }}
        >
          关闭
        </button>
      }
    >
      {/* 1. 14-Day Forecast Coverage Card */}
      <section
        className="flex flex-col gap-3 rounded-[12px] border p-4"
        style={{
          backgroundColor: 'var(--bg-well)',
          borderColor: 'var(--border-hairline)',
        }}
      >
        <div className="flex items-center gap-2 text-[14px] font-semibold text-[var(--text-primary)]">
          <CalendarClock size={15} style={{ color: 'var(--color-accent)' }} />
          <span>未来 14 天配额覆盖预测</span>
        </div>

        {!forecastResult ? (
          <div className="flex min-h-[44px] items-center gap-2 text-[12px] text-[var(--text-secondary)]">
            <SpinnerIcon size={14} color="var(--color-accent)" />
            <span>正在计算 14 天覆盖预测…</span>
          </div>
        ) : forecastResult.unavailableReason ? (
          <div className="flex flex-col gap-2">
            <div className="grid grid-cols-14 gap-1.5">
              {Array.from({ length: 14 }, (_, idx) => (
                <div
                  key={idx}
                  className="h-9 rounded-[4px]"
                  style={{ backgroundColor: 'var(--bg-pill)' }}
                />
              ))}
            </div>
            <div className="flex items-center gap-1.5 text-[11.5px] text-[var(--text-secondary)]">
              <Info size={13} className="shrink-0" />
              <span>{forecastResult.unavailableReason}</span>
            </div>
          </div>
        ) : (
          (() => {
            const days = forecastResult.days.slice(0, 14);
            const gaps = days.filter((d) => d.status === 'gap').length;

            return (
              <div className="flex flex-col gap-2.5">
                <div className="grid grid-cols-14 gap-1.5">
                  {days.map((day) => {
                    const isSelected = selectedDayOffset === day.dayOffset;
                    const barColor =
                      day.status === 'covered'
                        ? 'var(--color-green)'
                        : day.status === 'gap'
                          ? 'var(--color-orange)'
                          : 'var(--text-tertiary)';

                    return (
                      <button
                        key={day.dayOffset}
                        type="button"
                        onClick={() =>
                          setSelectedDayOffset(isSelected ? null : day.dayOffset)
                        }
                        title={
                          day.dayOffset === 0
                            ? '今天（点击查看详情）'
                            : `+${day.dayOffset} 天（点击查看详情）`
                        }
                        className="group relative h-[38px] w-full rounded-[4.5px] transition-transform hover:scale-[1.03]"
                        style={{
                          backgroundColor: barColor,
                          opacity: isSelected ? 1 : day.status === 'unknown' ? 0.38 : 0.76,
                          outline: isSelected
                            ? '1.5px solid var(--text-primary)'
                            : 'none',
                          outlineOffset: '1px',
                        }}
                      />
                    );
                  })}
                </div>

                <div className="flex flex-wrap items-center gap-2 text-[12px]">
                  {gaps === 0 ? (
                    <CheckCircle2 size={13.5} style={{ color: 'var(--color-green)' }} />
                  ) : (
                    <AlertTriangle size={13.5} style={{ color: 'var(--color-orange)' }} />
                  )}
                  <span className="text-[var(--text-secondary)]">
                    {gaps === 0
                      ? '未来 14 天预计全部覆盖（点击柱条查看每日明细）'
                      : `检测到 ${gaps} 天潜在配额缺口（点击柱条查看每日明细）`}
                  </span>
                  <span className="ml-auto text-[11px] text-[var(--text-tertiary)]">
                    {forecastResult.eligibleAccountCount} 个 Pro 池
                  </span>
                </div>

                {selectedDay && (
                  <div
                    className="flex flex-col gap-2 rounded-[10px] border p-3"
                    style={{
                      backgroundColor: 'var(--bg-card)',
                      borderColor: 'var(--border-hairline)',
                    }}
                  >
                    <div className="flex items-center justify-between">
                      <span className="text-[12px] font-semibold text-[var(--text-primary)]">
                        {selectedDay.dayOffset === 0
                          ? '今日分时段覆盖'
                          : `第 +${selectedDay.dayOffset} 天预测详情`}
                      </span>
                      <button
                        type="button"
                        onClick={() => setSelectedDayOffset(null)}
                        className="inline-flex h-5 w-5 items-center justify-center rounded hover:bg-[var(--bg-hover)] text-[var(--text-secondary)]"
                        aria-label="收起详情"
                      >
                        <X size={11} />
                      </button>
                    </div>

                    <div className="tabular-nums text-[11px] text-[var(--text-secondary)]">
                      需求 {formatCompactTokens(Math.max(0, selectedDay.demandTokens))} / 可覆盖{' '}
                      {formatCompactTokens(Math.max(0, selectedDay.coveredTokens))}
                    </div>

                    {selectedDay.dayOffset === 0 && selectedDay.todaySlots.length > 0 && (
                      <div className="flex flex-wrap gap-1.5 pt-0.5">
                        {selectedDay.todaySlots.map((slot) => {
                          const slotTone =
                            slot.status === 'covered'
                              ? 'var(--color-green)'
                              : slot.status === 'gap'
                                ? 'var(--color-orange)'
                                : 'var(--text-tertiary)';
                          return (
                            <span
                              key={slot.label}
                              className="tabular-nums rounded-md px-2 py-0.5 text-[10.5px] font-medium"
                              style={{
                                color: slotTone,
                                backgroundColor: `color-mix(in srgb, ${slotTone} 12%, transparent)`,
                              }}
                            >
                              {slot.label}: {formatCompactTokens(Math.max(0, slot.coveredTokens))} /{' '}
                              {formatCompactTokens(Math.max(0, slot.demandTokens))}
                            </span>
                          );
                        })}
                      </div>
                    )}

                    {selectedDay.contributions.length > 0 && (
                      <div className="flex flex-col gap-1 pt-0.5">
                        {selectedDay.contributions.slice(0, 5).map((c) => (
                          <div
                            key={c.accountId}
                            className="flex items-center justify-between gap-2 text-[11px]"
                          >
                            <span className="truncate text-[var(--text-primary)]">{c.email}</span>
                            <span className="tabular-nums shrink-0 text-[var(--text-secondary)]">
                              {formatCompactTokens(Math.max(0, c.tokensProvided))}
                            </span>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })()
        )}
      </section>

      {/* 2. Post-Compact Rehydrate Hook Toggle Card */}
      <section
        className="flex flex-col gap-2.5 rounded-[12px] border p-4"
        style={{
          backgroundColor: 'var(--bg-well)',
          borderColor: 'var(--border-hairline)',
        }}
      >
        <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
          <RotateCcw size={14} style={{ color: 'var(--color-accent)' }} />
          <span>压缩后自动重水合 Hook</span>
        </div>

        <div className="flex items-center justify-between gap-4">
          <div className="min-w-0 flex-1 space-y-1">
            <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
              {rehydrateStatus?.enabled
                ? `已启用（零侵入注册在 ${rehydrateStatus.hooksJsonPath || '~/.gemini/config/hooks.json'}）`
                : '未启用'}
            </div>
            <div className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
              Python 环境：{rehydrateStatus?.pythonVersion ?? '未检测到 3.10+'} · 常规轮次 &lt;2ms
              跳过，压缩后自动脱敏注入最近请求/文件/工具序列
            </div>
            {rehydrateStatus?.hooksJsonPath && (
              <div className="font-mono-code truncate text-[10.5px] text-[var(--text-tertiary)]">
                配置文件：{rehydrateStatus.hooksJsonPath}
              </div>
            )}
          </div>

          <button
            type="button"
            role="switch"
            aria-checked={rehydrateStatus?.enabled ?? false}
            disabled={togglingHook}
            onClick={handleToggleHook}
            className="relative inline-flex h-[22px] w-[38px] shrink-0 items-center rounded-full transition-colors disabled:opacity-50"
            style={{
              backgroundColor: rehydrateStatus?.enabled
                ? 'var(--color-green)'
                : 'var(--bg-pill)',
            }}
          >
            <span
              className="inline-block h-[18px] w-[18px] rounded-full bg-white shadow transition-transform"
              style={{
                transform: rehydrateStatus?.enabled ? 'translateX(18px)' : 'translateX(2px)',
              }}
            />
          </button>
        </div>
      </section>

      {/* 3. Capacity Calibration Summary Card */}
      {calibrationResult && (
        <section
          className="flex flex-col gap-3 rounded-[12px] border p-4"
          style={{
            backgroundColor: 'var(--bg-well)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          <div className="flex flex-wrap items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
            <Crosshair size={14} style={{ color: 'var(--color-purple)' }} />
            <span>
              配额容量校准 · 置信度 {calibrationResult.confidence} ·{' '}
              {calibrationResult.attributionMode}
            </span>
            {calibrationResult.crossAccountContaminated && (
              <span
                className="rounded-full px-2 py-0.5 text-[10.5px] font-semibold"
                style={{
                  color: 'var(--color-orange)',
                  backgroundColor: 'color-mix(in srgb, var(--color-orange) 14%, transparent)',
                }}
              >
                已保护跨账号污染
              </span>
            )}
          </div>

          <div className="tabular-nums flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-[var(--text-secondary)]">
            <span>观测跨度：{calibrationResult.calibrationSpanHours.toFixed(1)}h</span>
            <span>5h 降幅：{calibrationResult.fiveHourDrop.toFixed(0)}%</span>
            <span>周降幅：{calibrationResult.weeklyDrop.toFixed(0)}%</span>
            {calibrationResult.bestFiveHourUsd != null && (
              <span>Pro 5h ≈ ${calibrationResult.bestFiveHourUsd.toFixed(1)}</span>
            )}
            {calibrationResult.bestWeeklyUsd != null && (
              <span>Pro 周 ≈ ${calibrationResult.bestWeeklyUsd.toFixed(1)}</span>
            )}
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
            {calibrationResult.benchmarks.map((b) => (
              <div
                key={b.modelId}
                className="flex flex-col gap-1 rounded-[8px] border p-2.5"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                }}
              >
                <span className="truncate text-[11.5px] font-semibold text-[var(--text-primary)]">
                  {b.displayName}
                </span>
                <span className="tabular-nums text-[10.5px] text-[var(--text-secondary)]">
                  混合费率 ${b.blendedUsdPerMillion.toFixed(2)} / 1M
                </span>
                <span className="tabular-nums text-[10.5px] text-[var(--text-primary)]">
                  100% 周容量：
                  {b.fullWeeklyTokens != null
                    ? formatCompactTokens(Math.max(0, b.fullWeeklyTokens))
                    : '样本不足'}
                </span>
                <span
                  className="tabular-nums text-[10.5px] font-medium"
                  style={{ color: 'var(--color-accent)' }}
                >
                  预估剩余：
                  {b.remainingTokens != null
                    ? formatCompactTokens(Math.max(0, b.remainingTokens))
                    : '—'}
                </span>
              </div>
            ))}
          </div>
        </section>
      )}
    </Modal>
  );
}
