import type { ReactNode } from 'react';
import { Ban, Coins, Hourglass, Sparkles } from 'lucide-react';
import { normalizeTier, type NormalizedTier, type TierClass } from '../../lib/format';

export type PillTone =
  | 'purple'
  | 'blue'
  | 'teal'
  | 'indigo'
  | 'green'
  | 'orange'
  | 'red'
  | 'gray';

const TONE_COLOR_MAP: Record<PillTone, string> = {
  purple: 'var(--color-purple)',
  blue: 'var(--color-accent)',
  teal: 'var(--color-teal)',
  indigo: '#5856D6',
  green: 'var(--color-green)',
  orange: 'var(--color-orange)',
  red: 'var(--color-red)',
  gray: 'var(--text-secondary)',
};

export interface StatusPillProps {
  text: string;
  tone?: PillTone;
  icon?: ReactNode;
  size?: 'xs' | 'sm' | 'md';
  title?: string;
  className?: string;
}

/**
 * macOS translucent tinted capsule pill matching Swift `Badge` (`color.opacity(0.13)`).
 */
export function StatusPill({
  text,
  tone = 'gray',
  icon,
  size = 'sm',
  title,
  className = '',
}: StatusPillProps) {
  const color = TONE_COLOR_MAP[tone];
  const sizeClass =
    size === 'xs'
      ? 'px-1.5 py-[1.5px] text-[10px] gap-0.5'
      : size === 'md'
        ? 'px-2.5 py-[3px] text-[11.5px] gap-1'
        : 'px-[7px] py-[2px] text-[10.5px] gap-[3px]';

  return (
    <span
      title={title}
      className={`inline-flex shrink-0 items-center rounded-full font-semibold leading-none whitespace-nowrap select-none ${sizeClass} ${className}`.trim()}
      style={{
        color,
        backgroundColor:
          tone === 'gray'
            ? 'var(--bg-pill)'
            : `color-mix(in srgb, ${color} 14%, transparent)`,
      }}
    >
      {icon && <span className="inline-flex shrink-0 items-center">{icon}</span>}
      <span>{text}</span>
    </span>
  );
}

export type TierInput =
  | NormalizedTier
  | { tierClass: TierClass; label: string }
  | string
  | null
  | undefined;

export interface TierBadgeProps {
  tier: TierInput;
  size?: 'xs' | 'sm' | 'md';
  className?: string;
}

function resolveTier(input: TierInput): { tierClass: TierClass; label: string; isPlus: boolean } {
  if (input == null || typeof input === 'string') {
    const norm = normalizeTier(input);
    return { tierClass: norm.tierClass, label: norm.label, isPlus: norm.isPlus };
  }
  return {
    tierClass: input.tierClass,
    label: input.label,
    isPlus: input.label.toUpperCase() === 'PLUS',
  };
}

/**
 * Subscription tier capsule badge:
 * - Ultra -> purple + sparkles
 * - Plus -> teal
 * - Pro / Business / Enterprise / Edu -> blue
 * - Free / Unknown -> neutral gray
 */
export function TierBadge({ tier, size = 'sm', className = '' }: TierBadgeProps) {
  const resolved = resolveTier(tier);
  const iconSize = size === 'xs' ? 8.5 : size === 'md' ? 10.5 : 9.5;

  let tone: PillTone = 'gray';
  let icon: ReactNode = null;

  if (resolved.tierClass === 'ULTRA') {
    tone = 'purple';
    icon = <Sparkles size={iconSize} strokeWidth={2.4} />;
  } else if (resolved.isPlus) {
    tone = 'teal';
  } else if (resolved.tierClass === 'PRO') {
    tone = 'blue';
  }

  return (
    <StatusPill
      text={resolved.label}
      tone={tone}
      icon={icon}
      size={size}
      className={className}
    />
  );
}

export function GcpTosBadge({ size = 'sm', className = '' }: { size?: 'xs' | 'sm' | 'md'; className?: string }) {
  return <StatusPill text="GCP ToS" tone="indigo" size={size} className={className} />;
}

export function PendingOAuthBadge({ size = 'sm', className = '' }: { size?: 'xs' | 'sm' | 'md'; className?: string }) {
  const iconSize = size === 'xs' ? 8.5 : 9.5;
  return (
    <StatusPill
      text="待授权"
      tone="orange"
      icon={<Hourglass size={iconSize} strokeWidth={2.3} />}
      size={size}
      className={className}
    />
  );
}

export function DisabledBadge({
  reason,
  size = 'sm',
  className = '',
}: {
  reason?: string | null;
  size?: 'xs' | 'sm' | 'md';
  className?: string;
}) {
  const iconSize = size === 'xs' ? 8.5 : 9.5;
  return (
    <StatusPill
      text={reason?.trim() || '已禁用'}
      tone="red"
      icon={<Ban size={iconSize} strokeWidth={2.3} />}
      size={size}
      className={className}
    />
  );
}

export function CreditsBadge({
  credits,
  size = 'sm',
  className = '',
}: {
  credits: number;
  size?: 'xs' | 'sm' | 'md';
  className?: string;
}) {
  if (!Number.isFinite(credits) || credits <= 0) return null;
  const iconSize = size === 'xs' ? 8.5 : 9.5;
  return (
    <StatusPill
      text={`积分 ${Math.floor(credits)}`}
      tone="teal"
      icon={<Coins size={iconSize} strokeWidth={2.2} />}
      size={size}
      className={className}
    />
  );
}

export function CurrentAccountBadge({
  size = 'sm',
  className = '',
}: {
  size?: 'xs' | 'sm' | 'md';
  className?: string;
}) {
  return <StatusPill text="当前" tone="green" size={size} className={className} />;
}

export interface AccountStatusBadgesProps {
  tier: TierInput;
  isGcpTos?: boolean;
  pendingOAuth?: boolean;
  disabled?: boolean;
  disabledReason?: string | null;
  availableCredits?: number | null;
  size?: 'xs' | 'sm' | 'md';
  className?: string;
}

/**
 * Convenience row combining TierBadge + GCP ToS / Pending OAuth / Disabled / Credits pills.
 */
export function AccountStatusBadges({
  tier,
  isGcpTos = false,
  pendingOAuth = false,
  disabled = false,
  disabledReason,
  availableCredits,
  size = 'sm',
  className = '',
}: AccountStatusBadgesProps) {
  return (
    <div className={`inline-flex flex-wrap items-center gap-[5px] ${className}`.trim()}>
      <TierBadge tier={tier} size={size} />
      {isGcpTos && <GcpTosBadge size={size} />}
      {pendingOAuth && <PendingOAuthBadge size={size} />}
      {disabled && <DisabledBadge reason={disabledReason} size={size} />}
      {availableCredits != null && availableCredits > 0 && (
        <CreditsBadge credits={availableCredits} size={size} />
      )}
    </div>
  );
}
