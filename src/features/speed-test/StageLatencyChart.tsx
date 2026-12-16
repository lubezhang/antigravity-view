import { BarChart2 } from 'lucide-react';
import type { GeminiSpeedTestReport } from '@/types/ipc';

export interface StageLatencyChartProps {
  report: GeminiSpeedTestReport;
}

interface StageBarItem {
  id: string;
  stage: string;
  seconds: number;
  target: number;
  failed: boolean;
}

function getBarColor(item: StageBarItem): string {
  if (item.failed) return 'var(--color-red)';
  if (item.seconds <= item.target) return 'var(--color-green)';
  if (item.seconds <= item.target * 1.75) return 'var(--color-orange)';
  return 'var(--color-red)';
}

export function StageLatencyChart({ report }: StageLatencyChartProps) {
  const latest = report.rounds[report.rounds.length - 1];
  if (!latest) return null;

  const items: StageBarItem[] = [
    {
      id: 'cold',
      stage: '冷启动握手',
      seconds: latest.coldHandshake.totalSeconds,
      target: 2.5,
      failed: !latest.coldHandshake.succeeded,
    },
    {
      id: 'u150',
      stage: '150KB 上行 (~40K)',
      seconds: latest.upload150KB.succeeded
        ? latest.upload150KB.warmTransferSeconds
        : latest.upload150KB.totalSeconds,
      target: 0.8,
      failed: !latest.upload150KB.succeeded,
    },
    {
      id: 'u500',
      stage: '500KB 上行 (~120K)',
      seconds: latest.upload500KB.succeeded
        ? latest.upload500KB.warmTransferSeconds
        : latest.upload500KB.totalSeconds,
      target: 2.0,
      failed: !latest.upload500KB.succeeded,
    },
    {
      id: 'u1500',
      stage: '1.5MB 上行 (~350K)',
      seconds: latest.upload1500KB.succeeded
        ? latest.upload1500KB.warmTransferSeconds
        : latest.upload1500KB.totalSeconds,
      target: 5.0,
      failed: !latest.upload1500KB.succeeded,
    },
    {
      id: 'conc',
      stage: '4×300KB 并发 Max',
      seconds: latest.concurrencyBurst.maxSeconds,
      target: 6.0,
      failed: latest.concurrencyBurst.failedCount > 0,
    },
  ];

  const maxSec = Math.max(
    1,
    ...items.map((item) => Math.max(item.seconds, item.target)),
  ) * 1.15;

  const axisTicks = [0, 0.25, 0.5, 0.75, 1].map((f) => f * maxSec);

  return (
    <div data-spotlight className="liquid-card flex flex-col gap-3 p-[16px]">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <BarChart2 size={14} style={{ color: 'var(--color-indigo)' }} />
          <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
            各阶段真实耗时分布（秒）
          </h3>
        </div>
        <span className="text-[11px] text-[var(--text-tertiary)]">
          绿色：达标 · 橙色：偏慢 · 红色：失败/超红线
        </span>
      </div>

      <div className="flex flex-col gap-2.5 pt-1">
        {items.map((item, idx) => {
          const barColor = getBarColor(item);
          const pct = Math.min(100, Math.max(1.5, (item.seconds / maxSec) * 100));
          const targetPct = Math.min(100, (item.target / maxSec) * 100);

          return (
            <div
              key={item.id}
              className="grid grid-cols-[142px_minmax(0,1fr)_128px] items-center gap-3"
            >
              <span className="truncate text-[11.5px] font-medium text-[var(--text-secondary)]">
                {item.stage}
              </span>

              <div
                className="relative h-[22px] w-full overflow-hidden rounded-[6px]"
                style={{ backgroundColor: 'var(--bg-well)' }}
              >
                {/* Target threshold vertical marker */}
                <div
                  title={`目标阈值 ${item.target.toFixed(1)}s`}
                  className="pointer-events-none absolute top-0 bottom-0 z-10 w-[1px] border-l border-dashed opacity-50"
                  style={{
                    left: `${targetPct}%`,
                    borderColor: 'var(--text-secondary)',
                  }}
                />
                {/* Actual luminous bar with staggered grow animation */}
                <div
                  className="animate-bar-grow h-full rounded-[6px] transition-[width] duration-500"
                  style={{
                    width: `${pct}%`,
                    animationDelay: `${idx * 70}ms`,
                    background: `linear-gradient(90deg, color-mix(in srgb, ${barColor} 78%, white), ${barColor})`,
                    boxShadow: `0 0 14px -3px color-mix(in srgb, ${barColor} 70%, transparent)`,
                  }}
                />
              </div>

              <span
                className="tabular-nums text-right text-[11px] font-medium whitespace-nowrap"
                style={{
                  color: item.failed ? 'var(--color-red)' : 'var(--text-secondary)',
                }}
              >
                {item.failed
                  ? `失败 (${item.seconds.toFixed(1)}s)`
                  : `${item.seconds.toFixed(2)}s / 目标 ${item.target.toFixed(1)}s`}
              </span>
            </div>
          );
        })}

        {/* Bottom X-axis ticks */}
        <div className="grid grid-cols-[142px_minmax(0,1fr)_128px] items-center gap-3 pt-1">
          <span />
          <div className="flex items-center justify-between border-t pt-1 text-[10px] text-[var(--text-tertiary)]" style={{ borderColor: 'var(--border-hairline)' }}>
            {axisTicks.map((v, idx) => (
              <span key={idx} className="tabular-nums">
                {v.toFixed(1)}s
              </span>
            ))}
          </div>
          <span />
        </div>
      </div>
    </div>
  );
}
