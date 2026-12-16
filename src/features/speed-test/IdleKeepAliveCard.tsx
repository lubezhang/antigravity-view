import { useState } from 'react';
import { Activity, AlertTriangle, Hourglass, ShieldCheck, X } from 'lucide-react';
import { useAppStore } from '@/stores/appStore';
import { SegmentedControl, SpinnerIcon } from '@/components/ui/Primitives';
import { StatusPill } from '@/components/ui/TierBadge';

type IdleDurationOption = '30' | '65' | '95' | '120';

const DURATION_OPTIONS: readonly { value: IdleDurationOption; label: string }[] = [
  { value: '30', label: '30s' },
  { value: '65', label: '65s' },
  { value: '95', label: '95s' },
  { value: '120', label: '120s' },
];

export function IdleKeepAliveCard() {
  const isRunning = useAppStore((s) => s.isRunningIdleKeepAlive);
  const elapsed = useAppStore((s) => s.idleKeepAliveElapsed);
  const total = useAppStore((s) => s.idleKeepAliveTotal);
  const statusText = useAppStore((s) => s.idleKeepAliveStatusText);
  const result = useAppStore((s) => s.idleKeepAliveResult);
  const startIdleKeepAlive = useAppStore((s) => s.startIdleKeepAlive);
  const cancelIdleKeepAlive = useAppStore((s) => s.cancelIdleKeepAlive);

  const [duration, setDuration] = useState<IdleDurationOption>('65');
  const [customUrl, setCustomUrl] = useState('');

  const durationSec = Number(duration);
  const progressPct = Math.min(100, Math.max(0, (elapsed / Math.max(1, total)) * 100));

  return (
    <div data-spotlight className="liquid-card flex flex-col gap-3 p-[16px]">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Hourglass size={14} style={{ color: 'var(--color-purple)' }} />
          <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
            第 3 层 · 长思考静默保活探测（按需）
          </h3>
          {/* Live ECG Heartbeat Sparkline */}
          <svg
            width={68}
            height={18}
            viewBox="0 0 68 18"
            className="hidden shrink-0 sm:block"
            aria-hidden="true"
          >
            <path
              d="M0 9 L14 9 L19 9 L23 3 L27 15 L31 6 L35 9 L68 9"
              fill="none"
              stroke={isRunning ? 'var(--color-teal)' : result?.survived ? 'var(--color-green)' : 'var(--color-purple)'}
              strokeWidth={1.6}
              strokeLinecap="round"
              strokeLinejoin="round"
              className={isRunning ? 'animate-ecg-flow' : 'opacity-65'}
              style={{
                filter: isRunning ? 'drop-shadow(0 0 5px var(--color-teal))' : undefined,
              }}
            />
          </svg>
        </div>

        {isRunning ? (
          <button
            type="button"
            onClick={() => void cancelIdleKeepAlive()}
            className="inline-flex items-center gap-1.5 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)]"
            style={{
              borderColor: 'var(--border-hairline)',
              backgroundColor: 'var(--bg-card)',
            }}
          >
            <X size={12} />
            <span>取消探测</span>
          </button>
        ) : (
          <button
            type="button"
            onClick={() =>
              void startIdleKeepAlive(durationSec, customUrl.trim() ? customUrl.trim() : null)
            }
            className="inline-flex items-center gap-1.5 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)]"
            style={{
              borderColor: 'var(--border-hairline)',
              backgroundColor: 'var(--bg-card)',
            }}
          >
            <Activity size={12} style={{ color: 'var(--color-purple)' }} />
            <span>开始保活探测 ({durationSec}s)</span>
          </button>
        )}
      </div>

      <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
        排查深度思考（30–120 秒无下行包）期间是否被中转节点或 NAT 空闲超时静默掐断连接（EOF /
        Connection Reset）。默认采用零配置 HTTP/2 连接池静默复用验证，也可填入自建延迟回包测试
        URL。
      </p>

      {/* Controls */}
      <div className="flex flex-wrap items-center gap-3">
        <div className="flex items-center gap-2">
          <span className="text-[12px] font-medium whitespace-nowrap text-[var(--text-secondary)]">
            静默时长
          </span>
          <SegmentedControl
            options={DURATION_OPTIONS.map((o) => ({ ...o, disabled: isRunning }))}
            value={duration}
            onChange={setDuration}
            size="sm"
            ariaLabel="静默保活时长"
          />
        </div>

        <input
          type="text"
          value={customUrl}
          onChange={(e) => setCustomUrl(e.target.value)}
          disabled={isRunning}
          placeholder="可选：自建延迟回包 URL（留空则直接测目标域名 HTTP/2 长连接复用保活）"
          className="h-[30px] min-w-[260px] flex-1 rounded-[7px] border px-2.5 text-[12px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-tertiary)] focus:border-[var(--color-accent)] disabled:opacity-50"
          style={{
            backgroundColor: 'var(--bg-well)',
            borderColor: 'var(--border-hairline)',
          }}
        />
      </div>

      {/* Live Countdown Bar */}
      {isRunning ? (
        <div
          className="flex flex-col gap-2 rounded-[var(--radius-well)] p-3"
          style={{
            backgroundColor: 'color-mix(in srgb, var(--color-purple) 9%, transparent)',
          }}
        >
          <div className="flex items-center justify-between gap-2 text-[12px]">
            <div className="flex items-center gap-2 font-medium text-[var(--text-primary)]">
              <SpinnerIcon size={13} color="var(--color-purple)" />
              <span>{statusText || '静默等待中…'}</span>
            </div>
            <span
              className="tabular-nums font-semibold"
              style={{ color: 'var(--color-purple)' }}
            >
              {elapsed}s / {total}s
            </span>
          </div>
          <div
            className="h-1.5 w-full overflow-hidden rounded-full"
            style={{ backgroundColor: 'var(--bg-pill)' }}
          >
            <div
              className="h-full rounded-full transition-[width] duration-300"
              style={{
                width: `${progressPct}%`,
                backgroundColor: 'var(--color-purple)',
              }}
            />
          </div>
        </div>
      ) : result ? (
        <div
          className="flex items-start gap-2.5 rounded-[var(--radius-well)] p-3"
          style={{
            backgroundColor: result.survived
              ? 'color-mix(in srgb, var(--color-green) 10%, transparent)'
              : 'color-mix(in srgb, var(--color-orange) 10%, transparent)',
          }}
        >
          {result.survived ? (
            <ShieldCheck
              size={18}
              className="mt-0.5 shrink-0"
              style={{ color: 'var(--color-green)' }}
            />
          ) : (
            <AlertTriangle
              size={18}
              className="mt-0.5 shrink-0"
              style={{ color: 'var(--color-orange)' }}
            />
          )}
          <div className="min-w-0 flex-1 space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                {result.survived
                  ? `静默 ${result.idleDurationSeconds}s 保活通过`
                  : `静默 ${result.idleDurationSeconds}s 未保持原连接`}
              </span>
              <StatusPill
                text={result.reusedConnection ? '原连接存活复用' : '连接已重置/重建'}
                tone={result.survived ? 'green' : 'orange'}
                size="xs"
              />
            </div>
            <p className="text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
              {result.detail}
            </p>
          </div>
        </div>
      ) : null}
    </div>
  );
}
