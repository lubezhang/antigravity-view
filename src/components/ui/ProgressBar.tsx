import type { CSSProperties, ReactNode } from 'react';
import { getQuotaColorVar } from '../../lib/format';

export interface QuotaProgressBarProps {
  /** Quota percentage (0..100) */
  percent: number;
  /** Bar thickness in pixels (default 6, compact 4.5) */
  height?: number;
  /** Use system blue instead of green when healthy (> 55%), e.g. weekly quota pools */
  preferBlue?: boolean;
  /** Override semantic fill color */
  colorOverride?: string;
  /** Show subtle shimmer sweep while refreshing */
  showShimmer?: boolean;
  className?: string;
  ariaLabel?: string;
}

/**
 * Horizontal capsule quota bar matching Swift `QuotaBar`.
 */
export function QuotaProgressBar({
  percent,
  height = 6,
  preferBlue = false,
  colorOverride,
  showShimmer = false,
  className = '',
  ariaLabel,
}: QuotaProgressBarProps) {
  const clamped = Number.isFinite(percent) ? Math.max(0, Math.min(100, percent)) : 0;
  const fillColor = colorOverride ?? getQuotaColorVar(clamped, preferBlue);

  return (
    <div
      role="progressbar"
      aria-label={ariaLabel}
      aria-valuenow={Math.round(clamped)}
      aria-valuemin={0}
      aria-valuemax={100}
      className={`relative w-full overflow-hidden rounded-full ${className}`.trim()}
      style={{
        height,
        backgroundColor: 'var(--bg-pill)',
      }}
    >
      <div
        className="h-full rounded-full transition-[width,background-color] duration-500 ease-out"
        style={{
          width: `${clamped}%`,
          minWidth: clamped > 0 ? height : 0,
          backgroundColor: fillColor,
        }}
      />
      {showShimmer && <ShimmerOverlay active rounded="rounded-full" />}
    </div>
  );
}

export interface RingGaugeProps {
  /** Quota percentage (0..100), or null/undefined for unknown "—" state */
  percent: number | null | undefined;
  /** Outer diameter in pixels (default 56; Hero card uses 82) */
  size?: number;
  /** Stroke thickness in pixels (default 6; Hero card uses 7.5) */
  strokeWidth?: number;
  /** Show centered numeric percentage label */
  showLabel?: boolean;
  /** Append "%" sign inside the ring */
  showPercentSign?: boolean;
  /** Use system blue when healthy (> 55%), e.g. weekly pools */
  preferBlue?: boolean;
  /** Optional explicit ring color override */
  colorOverride?: string;
  /** Custom center node overriding default percentage text */
  label?: ReactNode;
  className?: string;
}

/**
 * Circular SVG quota gauge matching Swift `QuotaRing`.
 */
export function RingGauge({
  percent,
  size = 56,
  strokeWidth = 6,
  showLabel = true,
  showPercentSign = false,
  preferBlue = false,
  colorOverride,
  label,
  className = '',
}: RingGaugeProps) {
  const hasValue = percent != null && Number.isFinite(percent);
  const clamped = hasValue ? Math.max(0, Math.min(100, percent)) : 0;
  const radius = Math.max(1, (size - strokeWidth) / 2);
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - clamped / 100);
  const strokeColor = colorOverride ?? getQuotaColorVar(hasValue ? clamped : null, preferBlue);
  const fontSize = Math.round(size * (showPercentSign ? 0.25 : 0.3) * 10) / 10;

  return (
    <div
      className={`relative inline-flex shrink-0 items-center justify-center select-none ${className}`.trim()}
      style={{ width: size, height: size }}
      role="img"
      aria-label={hasValue ? `${Math.round(clamped)}%` : '暂无数据'}
    >
      <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="-rotate-90">
        <circle
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          stroke="var(--bg-pill)"
          strokeWidth={strokeWidth}
        />
        {hasValue && (
          <circle
            cx={size / 2}
            cy={size / 2}
            r={radius}
            fill="none"
            stroke={strokeColor}
            strokeWidth={strokeWidth}
            strokeLinecap="round"
            strokeDasharray={circumference}
            strokeDashoffset={dashOffset}
            className="transition-[stroke-dashoffset,stroke] duration-500 ease-out"
          />
        )}
      </svg>

      {showLabel && (
        <div
          className="font-rounded tabular-nums pointer-events-none absolute inset-0 flex items-center justify-center font-bold tracking-tight"
          style={{
            fontSize,
            color: hasValue ? 'var(--text-primary)' : 'var(--text-tertiary)',
          }}
        >
          {label !== undefined
            ? label
            : hasValue
              ? `${Math.round(clamped)}${showPercentSign ? '%' : ''}`
              : '—'}
        </div>
      )}
    </div>
  );
}

export interface ShimmerOverlayProps {
  active: boolean;
  /** Tailwind border-radius class matching parent container (default `rounded-[var(--radius-well)]`) */
  rounded?: string;
  /** Tint CSS color (default `var(--color-accent)`) */
  tint?: string;
  /** Optional wrapped content; when provided, applies subtle breathing pulse while active */
  children?: ReactNode;
  className?: string;
  style?: CSSProperties;
}

/**
 * Diagonal light-sweep shimmer + gentle breathing pulse matching Swift `RefreshShimmerModifier`.
 * Can wrap children OR be rendered standalone inside a `relative overflow-hidden` container.
 */
export function ShimmerOverlay({
  active,
  rounded = 'rounded-[var(--radius-well)]',
  tint = 'var(--color-accent)',
  children,
  className = '',
  style,
}: ShimmerOverlayProps) {
  const sweepLayer = active ? (
    <div
      aria-hidden="true"
      className={`pointer-events-none absolute inset-0 overflow-hidden ${rounded}`.trim()}
    >
      <div
        className="animate-shimmer-sweep absolute inset-y-0 left-0 w-[44%] min-w-[70px]"
        style={{
          background: `linear-gradient(105deg, transparent 0%, color-mix(in srgb, ${tint} 10%, transparent) 28%, rgba(255, 255, 255, 0.24) 50%, color-mix(in srgb, ${tint} 12%, transparent) 72%, transparent 100%)`,
        }}
      />
    </div>
  ) : null;

  if (children === undefined) {
    return sweepLayer;
  }

  return (
    <div className={`relative ${className}`.trim()} style={style}>
      <div className={active ? 'animate-pulse-breath' : undefined}>{children}</div>
      {sweepLayer}
    </div>
  );
}
