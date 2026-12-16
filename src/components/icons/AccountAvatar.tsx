import type { CSSProperties } from 'react';

export interface AccountAvatarProps {
  email: string;
  size?: number;
  masked?: boolean;
  className?: string;
  style?: CSSProperties;
}

const FIRST_ALNUM_RE = /[\p{L}\p{N}]/u;

/**
 * Deterministic hue degree [0, 359] matching Swift `AccountAvatar`:
 * `let seed = abs(email.lowercased().unicodeScalars.reduce(0) { ($0 &* 31) &+ Int($1.value) })`
 * `let hue = Double(seed % 360) / 360.0`
 *
 * Uses 64-bit signed wrapping via `BigInt.asIntN(64, ...)` so overflow matches
 * 64-bit macOS Swift `Int` identically.
 */
export function computeAvatarHue(email: string): number {
  const lower = email.toLowerCase();
  let h = 0n;
  for (const ch of lower) {
    const cp = ch.codePointAt(0);
    if (cp !== undefined) {
      h = BigInt.asIntN(64, h * 31n + BigInt(cp));
    }
  }
  const absSeed = h < 0n ? -h : h;
  return Number(absSeed % 360n);
}

/**
 * Convert SwiftUI HSB `(hueDeg, saturation, brightness)` to CSS `hsl(...)`.
 */
export function hsbToCssHsl(hueDeg: number, saturation: number, brightness: number): string {
  const h = ((hueDeg % 360) + 360) % 360;
  const l = brightness * (1 - saturation / 2);
  const sHsl = l === 0 || l === 1 ? 0 : (brightness - l) / Math.min(l, 1 - l);
  return `hsl(${h.toFixed(1)} ${(sHsl * 100).toFixed(1)}% ${(l * 100).toFixed(1)}%)`;
}

function getAvatarInitial(email: string, masked: boolean): string {
  if (masked) return '•';
  const match = FIRST_ALNUM_RE.exec(email);
  return match ? match[0].toUpperCase() : '?';
}

/**
 * Deterministic gradient circle avatar matching Swift `AccountAvatar` 1:1.
 */
export function AccountAvatar({
  email,
  size = 36,
  masked = false,
  className = '',
  style,
}: AccountAvatarProps) {
  const hue = computeAvatarHue(email);
  const hueEnd = (hue + 25.2) % 360; // Swift: (hue + 0.07).truncatingRemainder(dividingBy: 1)
  const startColor = hsbToCssHsl(hue, 0.56, 0.88);
  const endColor = hsbToCssHsl(hueEnd, 0.72, 0.68);
  const initial = getAvatarInitial(email, masked);

  return (
    <div
      aria-hidden="true"
      className={`font-rounded inline-flex shrink-0 items-center justify-center rounded-full font-bold text-white select-none ${className}`.trim()}
      style={{
        width: size,
        height: size,
        fontSize: Math.round(size * 0.42 * 10) / 10,
        lineHeight: 1,
        background: `linear-gradient(135deg, ${startColor} 0%, ${endColor} 100%)`,
        boxShadow: 'inset 0 0 0 0.5px rgba(255, 255, 255, 0.22)',
        ...style,
      }}
    >
      {initial}
    </div>
  );
}
