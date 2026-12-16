import { useId, type CSSProperties, type ReactNode } from 'react';
import { getQuotaColorVar } from '../../lib/format';
import { useCountUp } from '../../lib/hooks';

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
  /** Enable subtle glowing tail effect (default true) */
  glow?: boolean;
  className?: string;
  ariaLabel?: string;
}

/**
 * Horizontal capsule quota bar with Liquid Glass luminous gradient fill.
 */
export function QuotaProgressBar({
  percent,
  height = 6,
  preferBlue = false,
  colorOverride,
  showShimmer = false,
  glow = true,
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
        className="h-full rounded-full transition-[width,background] duration-700"
        style={{
          width: `${clamped}%`,
          minWidth: clamped > 0 ? height : 0,
          transitionTimingFunction: 'var(--ease-out)',
          background: `linear-gradient(90deg, color-mix(in srgb, ${fillColor} 78%, white), ${fillColor})`,
          boxShadow: glow && clamped > 0 ? `0 0 10px -1px color-mix(in srgb, ${fillColor} 65%, transparent)` : undefined,
        }}
      />
      {showShimmer && <ShimmerOverlay active rounded="rounded-full" />}
    </div>
  );
}

export interface RingGaugeProps {
  /** Quota percentage (0..100), or null/undefined for unknown "—" state */
  percent: number | null | undefined;
  /** Outer diameter in pixels (default 56; Hero card uses 82–88) */
  size?: number;
  /** Stroke thickness in pixels (default 6; Hero card uses 6–7.5) */
  strokeWidth?: number;
  /** Optional concentric outer ring percentage (0..100), e.g. reset countdown progress */
  outerPercent?: number | null;
  /** Outer ring stroke thickness in pixels (default 2.6) */
  outerStrokeWidth?: number;
  /** Visual gap between outer ring and inner quota ring (default 3.5) */
  outerGap?: number;
  /** Outer ring color override (default `var(--color-teal)`) */
  outerColor?: string;
  /** Show centered numeric percentage label */
  showLabel?: boolean;
  /** Append "%" sign inside the ring */
  showPercentSign?: boolean;
  /** Use system blue when healthy (> 55%), e.g. weekly pools */
  preferBlue?: boolean;
  /** Optional explicit ring color override */
  colorOverride?: string;
  /** Enable luminous halo around the arc */
  glow?: boolean;
  /** Animate percentage numbers smoothly */
  animated?: boolean;
  /** Custom center node overriding default percentage text */
  label?: ReactNode;
  /** Native tooltip text */
  title?: string;
  className?: string;
}

/**
 * Luminous circular SVG quota gauge with optional concentric outer reset-progress ring.
 */
export function RingGauge({
  percent,
  size = 56,
  strokeWidth = 6,
  outerPercent,
  outerStrokeWidth = 2.6,
  outerGap = 3.5,
  outerColor = 'var(--color-teal)',
  showLabel = true,
  showPercentSign = false,
  preferBlue = false,
  colorOverride,
  glow = true,
  animated = true,
  label,
  title,
  className = '',
}: RingGaugeProps) {
  const uid = useId().replace(/:/g, '');
  const hasValue = percent != null && Number.isFinite(percent);
  const clamped = hasValue ? Math.max(0, Math.min(100, percent)) : 0;
  const displayNum = useCountUp(animated && hasValue ? clamped : clamped, animated ? 720 : 0);
  const effectivePct = animated && hasValue ? displayNum : clamped;

  const showOuter = outerPercent !== undefined;
  const hasOuterValue = outerPercent != null && Number.isFinite(outerPercent);
  const clampedOuter = hasOuterValue ? Math.max(0, Math.min(100, outerPercent)) : 0;
  const displayOuter = useCountUp(animated && hasOuterValue ? clampedOuter : clampedOuter, animated ? 820 : 0);
  const effectiveOuterPct = animated && hasOuterValue ? displayOuter : clampedOuter;

  const pad = glow ? Math.ceil(strokeWidth * 0.9) : 0;
  const viewSize = size + pad * 2;
  const center = viewSize / 2;

  const outerRadius = showOuter ? Math.max(1, (size - outerStrokeWidth) / 2) : 0;
  const outerCircumference = 2 * Math.PI * outerRadius;
  const outerDashOffset = outerCircumference * (1 - effectiveOuterPct / 100);

  const radius = showOuter
    ? Math.max(1, outerRadius - outerStrokeWidth / 2 - outerGap - strokeWidth / 2)
    : Math.max(1, (size - strokeWidth) / 2);
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - effectivePct / 100);
  const strokeColor = colorOverride ?? getQuotaColorVar(hasValue ? clamped : null, preferBlue);
  const innerDiameter = radius * 2;
  const fontSize = Math.round((showOuter ? innerDiameter * 0.34 : size * (showPercentSign ? 0.23 : 0.28)) * 10) / 10;

  // Endpoint dot coordinates for the outer ring (SVG is rotated -90deg so 0rad is 12 o'clock)
  const outerAngleRad = (effectiveOuterPct / 100) * Math.PI * 2;
  const dotX = center + Math.cos(outerAngleRad) * outerRadius;
  const dotY = center + Math.sin(outerAngleRad) * outerRadius;

  return (
    <div
      className={`relative inline-flex shrink-0 items-center justify-center select-none ${className}`.trim()}
      style={{ width: size, height: size }}
      role="img"
      title={title}
      aria-label={hasValue ? `${Math.round(clamped)}%` : '暂无数据'}
    >
      <svg
        width={viewSize}
        height={viewSize}
        viewBox={`0 0 ${viewSize} ${viewSize}`}
        className="pointer-events-none -rotate-90 overflow-visible"
        style={{ margin: -pad }}
      >
        {glow && (
          <defs>
            <filter id={`ring-glow-${uid}`} x="-35%" y="-35%" width="170%" height="170%">
              <feGaussianBlur stdDeviation="3.0" result="blur" />
              <feMerge>
                <feMergeNode in="blur" />
                <feMergeNode in="SourceGraphic" />
              </feMerge>
            </filter>
          </defs>
        )}

        {/* Concentric Outer Ring: Reset Countdown Progress */}
        {showOuter && (
          <g>
            <circle
              cx={center}
              cy={center}
              r={outerRadius}
              fill="none"
              stroke="var(--border-strong)"
              strokeOpacity={0.34}
              strokeWidth={outerStrokeWidth}
            />
            {hasOuterValue && effectiveOuterPct > 0.4 && (
              <>
                <circle
                  cx={center}
                  cy={center}
                  r={outerRadius}
                  fill="none"
                  stroke={outerColor}
                  strokeOpacity={0.9}
                  strokeWidth={outerStrokeWidth}
                  strokeLinecap="round"
                  strokeDasharray={outerCircumference}
                  strokeDashoffset={outerDashOffset}
                  style={{
                    filter: glow ? `drop-shadow(0 0 3.5px ${outerColor})` : undefined,
                    transition: animated
                      ? 'stroke 0.35s var(--ease-out)'
                      : 'stroke-dashoffset 0.7s var(--ease-out), stroke 0.35s var(--ease-out)',
                  }}
                />
                <circle
                  cx={dotX}
                  cy={dotY}
                  r={Math.max(1.8, outerStrokeWidth * 0.72)}
                  fill="#FFFFFF"
                  stroke={outerColor}
                  strokeWidth={1.2}
                />
              </>
            )}
          </g>
        )}

        {/* Inner Main Ring: Quota Remaining */}
        <circle
          cx={center}
          cy={center}
          r={radius}
          fill="none"
          stroke="var(--bg-pill)"
          strokeWidth={strokeWidth}
        />
        {hasValue && (
          <circle
            cx={center}
            cy={center}
            r={radius}
            fill="none"
            stroke={strokeColor}
            strokeWidth={strokeWidth}
            strokeLinecap="round"
            strokeDasharray={circumference}
            strokeDashoffset={dashOffset}
            filter={glow ? `url(#ring-glow-${uid})` : undefined}
            style={{
              transition: animated
                ? 'stroke 0.35s var(--ease-out)'
                : 'stroke-dashoffset 0.7s var(--ease-out), stroke 0.35s var(--ease-out)',
            }}
          />
        )}
      </svg>

      {showLabel && (
        <div
          className="font-mono-code tabular-nums pointer-events-none absolute inset-0 flex items-center justify-center font-bold tracking-tight"
          style={{
            fontSize,
            color: hasValue ? 'var(--text-primary)' : 'var(--text-tertiary)',
          }}
        >
          {label !== undefined
            ? label
            : hasValue
              ? `${Math.round(effectivePct)}${showPercentSign ? '%' : ''}`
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
 * Diagonal light-sweep shimmer + gentle breathing pulse.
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
          background: `linear-gradient(105deg, transparent 0%, color-mix(in srgb, ${tint} 12%, transparent) 28%, rgba(255, 255, 255, 0.24) 50%, color-mix(in srgb, ${tint} 14%, transparent) 72%, transparent 100%)`,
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
