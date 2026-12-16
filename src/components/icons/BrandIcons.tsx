import type { CSSProperties, SVGProps } from 'react';

export interface BrandIconProps extends Omit<SVGProps<SVGSVGElement>, 'width' | 'height'> {
  size?: number;
  color?: string;
}

export interface AppBrandIconProps extends BrandIconProps {
  /**
   * - `"badge"` (default): deep-indigo macOS squircle with white anti-gravity prism glyph
   * - `"glyph"`: monochrome `currentColor` template mark for menu bar / inline usage
   */
  variant?: 'badge' | 'glyph';
}

/**
 * Compute exact 8-pointed 16-vertex Claude starburst points matching Swift
 * `ClaudeStarburstShape` (`outerR = 12`, `innerR = outerR * 0.36`, `points = 8`).
 */
const CLAUDE_STARBURST_POINTS: string = (() => {
  const cx = 12;
  const cy = 12;
  const outerR = 12;
  const innerR = outerR * 0.36;
  const points = 8;
  const coords: string[] = [];

  for (let i = 0; i < points * 2; i += 1) {
    const angle = (i * Math.PI) / points - Math.PI / 2;
    const r = i % 2 === 0 ? outerR : innerR;
    const x = (cx + Math.cos(angle) * r).toFixed(2);
    const y = (cy + Math.sin(angle) * r).toFixed(2);
    coords.push(`${x},${y}`);
  }
  return coords.join(' ');
})();

function AntiGravityGlyphPaths() {
  return (
    <>
      {/* 1. Anti-gravity A prism */}
      <path
        d="M 3.4 15.4 L 9 2.4 L 14.6 15.4"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.85"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      {/* Upward-arched inner crossbar */}
      <path
        d="M 6.2 10.6 Q 9 9.8 11.8 10.6"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.55"
        strokeLinecap="round"
      />
      {/* 2. Tilted -22deg orbital ring */}
      <g transform="translate(9 9.6) rotate(-22)">
        <ellipse
          cx="0"
          cy="0"
          rx="7.4"
          ry="2.4"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.25"
        />
      </g>
      {/* 3. Top-right star dot */}
      <circle cx="15.05" cy="5.15" r="1.15" fill="currentColor" />
    </>
  );
}

/**
 * Antigravity brand mark matching `MenuBarBrandIcon` & `AppBrandIconView` in Swift:
 * anti-gravity A prism + -22deg orbital ring + top-right orbital star.
 */
export function AppBrandIcon({
  size = 20,
  color,
  variant = 'badge',
  className = '',
  style,
  ...rest
}: AppBrandIconProps) {
  if (variant === 'glyph') {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 18 18"
        fill="none"
        aria-hidden="true"
        className={`shrink-0 ${className}`.trim()}
        style={{ color, ...style }}
        {...rest}
      >
        <AntiGravityGlyphPaths />
      </svg>
    );
  }

  const radius = Math.round(size * 0.24 * 100) / 100;
  const padding = Math.round(size * 0.16 * 100) / 100;
  const wrapperStyle: CSSProperties = {
    width: size,
    height: size,
    borderRadius: radius,
    padding,
    background: 'linear-gradient(135deg, rgb(36, 77, 184) 0%, rgb(13, 26, 61) 100%)',
    boxShadow: 'inset 0 0 0 0.5px rgba(255, 255, 255, 0.22)',
    ...style,
  };

  return (
    <span
      className={`inline-flex shrink-0 items-center justify-center text-white select-none ${className}`.trim()}
      style={wrapperStyle}
      aria-hidden="true"
    >
      <svg
        width="100%"
        height="100%"
        viewBox="0 0 18 18"
        fill="none"
        {...rest}
      >
        <AntiGravityGlyphPaths />
      </svg>
    </span>
  );
}

/**
 * Gemini 4-point sparkle matching Swift `GeminiSparkleShape` (concavity k = 0.22).
 */
export function GeminiSparkleIcon({
  size = 14,
  color = 'currentColor',
  className = '',
  style,
  ...rest
}: BrandIconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      aria-hidden="true"
      className={`shrink-0 ${className}`.trim()}
      style={style}
      {...rest}
    >
      <path
        d="M 12 0 Q 14.64 9.36 24 12 Q 14.64 14.64 12 24 Q 9.36 14.64 0 12 Q 9.36 9.36 12 0 Z"
        fill={color}
      />
    </svg>
  );
}

/**
 * Claude 8-pointed 16-vertex starburst matching Swift `ClaudeStarburstShape` (inner ratio = 0.36).
 */
export function ClaudeStarburstIcon({
  size = 14,
  color = 'currentColor',
  className = '',
  style,
  ...rest
}: BrandIconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      aria-hidden="true"
      className={`shrink-0 ${className}`.trim()}
      style={style}
      {...rest}
    >
      <polygon points={CLAUDE_STARBURST_POINTS} fill={color} />
    </svg>
  );
}

/**
 * Carbon model family diamond icon matching Swift `diamond.fill`.
 */
export function CarbonDiamondIcon({
  size = 14,
  color = 'currentColor',
  className = '',
  style,
  ...rest
}: BrandIconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      aria-hidden="true"
      className={`shrink-0 ${className}`.trim()}
      style={style}
      {...rest}
    >
      <path
        d="M 11.15 2.45 Q 12 1.6 12.85 2.45 L 21.55 11.15 Q 22.4 12 21.55 12.85 L 12.85 21.55 Q 12 22.4 11.15 21.55 L 2.45 12.85 Q 1.6 12 2.45 11.15 Z"
        fill={color}
      />
    </svg>
  );
}

export interface QuotaFamilyIconProps extends BrandIconProps {
  /** Family identifier or group name, e.g. "gemini", "claude", "carbon", "Claude 5h" */
  family: string;
}

/**
 * Model family glyph matching Swift `ModelFamilyGlyph`:
 * Gemini -> 4-point sparkle (accent blue), Claude -> 8-point starburst (orange),
 * Carbon -> diamond (teal), fallback -> dot (secondary).
 */
export function QuotaFamilyIcon({
  family,
  size = 12,
  color,
  className = '',
  style,
  ...rest
}: QuotaFamilyIconProps) {
  const lower = family.toLowerCase();

  if (lower.includes('gemini')) {
    return (
      <GeminiSparkleIcon
        size={size}
        color={color ?? 'var(--color-accent)'}
        className={className}
        style={style}
        {...rest}
      />
    );
  }

  if (lower.includes('claude')) {
    return (
      <ClaudeStarburstIcon
        size={size}
        color={color ?? 'var(--color-orange)'}
        className={className}
        style={style}
        {...rest}
      />
    );
  }

  if (lower.includes('carbon')) {
    return (
      <CarbonDiamondIcon
        size={size}
        color={color ?? 'var(--color-teal)'}
        className={className}
        style={style}
        {...rest}
      />
    );
  }

  const dotColor = color ?? 'var(--text-secondary)';
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      aria-hidden="true"
      className={`shrink-0 ${className}`.trim()}
      style={style}
      {...rest}
    >
      <circle cx="12" cy="12" r="7.2" fill={dotColor} />
    </svg>
  );
}
