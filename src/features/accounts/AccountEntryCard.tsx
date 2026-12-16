import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { writeText as tauriWriteClipboard } from '@tauri-apps/plugin-clipboard-manager';
import { openUrl as tauriOpenUrl } from '@tauri-apps/plugin-opener';
import {
  AlertTriangle,
  ArrowLeftRight,
  BarChart3,
  Check,
  CheckCircle2,
  Circle,
  Clock,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  KeyRound,
  RefreshCw,
  ShieldAlert,
  Trash2,
} from 'lucide-react';
import type {
  Account,
  AccountViewMode,
  AntigravityLaunchClient,
  QuotaData,
  QuotaSummaryWindow,
} from '@/types/ipc';
import {
  formatResetCompact,
  formatResetTooltip,
  formatWindowPeriodLabel,
  getQuotaColorVar,
  isWeeklyWindow,
  maskEmail,
  maskRefreshToken,
  normalizeTier,
  parseTimestampMs,
  windowPeriodSortRank,
} from '@/lib/format';
import { AccountAvatar } from '@/components/icons/AccountAvatar';
import { QuotaFamilyIcon } from '@/components/icons/BrandIcons';
import { SpinnerIcon, StatusDot } from '@/components/ui/Primitives';
import { QuotaProgressBar, ShimmerOverlay } from '@/components/ui/ProgressBar';
import {
  AccountStatusBadges,
  CurrentAccountBadge,
  StatusPill,
} from '@/components/ui/TierBadge';

// ============================================================================
// Shared Pure Helpers (1:1 with Swift DesignSystem & Rust Core)
// ============================================================================

export function clientDisplayName(client?: AntigravityLaunchClient | null): string {
  switch (client) {
    case 'antigravity_ide':
      return 'Antigravity IDE';
    case 'cli':
      return 'agy CLI';
    case 'antigravity':
    default:
      return 'Antigravity Desktop';
  }
}

export function formatDisplayEmail(email: string, privacyMode?: boolean): string {
  return privacyMode ? maskEmail(email) : email;
}

export async function copyToClipboard(text: string): Promise<boolean> {
  if (!text) return false;
  try {
    await tauriWriteClipboard(text);
    return true;
  } catch {
    // Fallback for browser preview or sandboxed webview
  }
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fallback below
    }
  }
  if (typeof document === 'undefined') return false;
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!url) return;
  try {
    await tauriOpenUrl(url);
  } catch {
    window.open(url, '_blank', 'noopener,noreferrer');
  }
}

type FamilyKey = 'gemini' | 'claude' | 'carbon' | 'other';

function detectQuotaFamily(identifier: string): FamilyKey {
  const lower = identifier.toLowerCase();
  if (lower.includes('gemini')) return 'gemini';
  if (lower.includes('claude')) return 'claude';
  if (lower.includes('carbon')) return 'carbon';
  return 'other';
}

/**
 * Mirrors Rust `QuotaProjection::effective_at` & Swift `QuotaProjection.effectiveNow`.
 */
export function projectEffectiveQuota(
  quota: QuotaData | undefined,
  nowMs = Date.now(),
): QuotaData | undefined {
  if (!quota) return undefined;
  if (quota.is_forbidden || quota.quota_data_stale) return quota;

  const weeklyState: Record<
    FamilyKey,
    { activeExhausted: boolean; expiredAndRestored: boolean }
  > = {
    gemini: { activeExhausted: false, expiredAndRestored: false },
    claude: { activeExhausted: false, expiredAndRestored: false },
    carbon: { activeExhausted: false, expiredAndRestored: false },
    other: { activeExhausted: false, expiredAndRestored: false },
  };

  const observeWeekly = (
    family: FamilyKey,
    percentage: number,
    resetTime: string,
    summaryExhausted?: boolean,
  ) => {
    if (family === 'other') return;
    const st = weeklyState[family];
    const resetMs = parseTimestampMs(resetTime);
    if (resetMs != null && resetMs <= nowMs) {
      st.expiredAndRestored = true;
      return;
    }
    if (percentage <= 0 || summaryExhausted === true) {
      st.activeExhausted = true;
    }
  };

  for (const g of quota.quota_summary_groups ?? []) {
    for (const w of g.windows) {
      if (isWeeklyWindow(w.period, w.id)) {
        observeWeekly(
          detectQuotaFamily(`${g.name} ${w.id}`),
          w.percentage,
          w.reset_time,
          w.summary_exhausted,
        );
      }
    }
  }
  for (const m of quota.models) {
    if (m.name.toLowerCase().includes('week')) {
      observeWeekly(
        detectQuotaFamily(m.name),
        m.percentage,
        m.reset_time,
        m.summary_exhausted,
      );
    }
  }

  const projectBucket = (
    family: FamilyKey,
    weekly: boolean,
    percentage: number,
    resetTime: string,
    summaryExhausted?: boolean,
  ): { percentage: number; summary_exhausted?: boolean } => {
    const resetMs = parseTimestampMs(resetTime);
    const expired = resetMs != null && resetMs <= nowMs;
    const st = weeklyState[family];

    if (weekly) {
      if (expired) return { percentage: 100, summary_exhausted: false };
      return { percentage, summary_exhausted: summaryExhausted };
    }
    if (expired) {
      if (st.activeExhausted && !st.expiredAndRestored) {
        return { percentage: 0, summary_exhausted: true };
      }
      return { percentage: 100, summary_exhausted: false };
    }
    if (st.expiredAndRestored && !st.activeExhausted && percentage <= 0) {
      return { percentage: 100, summary_exhausted: false };
    }
    return { percentage, summary_exhausted: summaryExhausted };
  };

  const projectedGroups = quota.quota_summary_groups?.map((g) => ({
    ...g,
    windows: g.windows.map((w) => {
      const fam = detectQuotaFamily(`${g.name} ${w.id}`);
      const proj = projectBucket(
        fam,
        isWeeklyWindow(w.period, w.id),
        w.percentage,
        w.reset_time,
        w.summary_exhausted,
      );
      return { ...w, ...proj };
    }),
  }));

  const projectedModels = quota.models.map((m) => {
    const fam = detectQuotaFamily(m.name);
    const proj = projectBucket(
      fam,
      m.name.toLowerCase().includes('week'),
      m.percentage,
      m.reset_time,
      m.summary_exhausted,
    );
    return { ...m, ...proj };
  });

  return {
    ...quota,
    quota_summary_groups: projectedGroups,
    models: projectedModels,
  };
}

export interface QuotaFamilySection {
  id: string;
  title: string;
  accentColorVar: string;
  windows: QuotaSummaryWindow[];
}

export interface HeroQuotaItem {
  id: string;
  title: string;
  percent: number;
  resetTime: string;
  isWeekly: boolean;
}

export function getEffectiveQuotaWindows(
  account: Account,
  nowMs = Date.now(),
): Array<{ group: string; window: QuotaSummaryWindow }> {
  const q = projectEffectiveQuota(account.quota, nowMs);
  if (!q) return [];
  const raw = (q.quota_summary_groups ?? []).flatMap((g) =>
    g.windows.map((w) => ({ group: g.name, window: w })),
  );
  return raw
    .map((el, idx) => ({ el, idx }))
    .sort((a, b) => {
      const ra = windowPeriodSortRank(a.el.window.period, a.el.window.id);
      const rb = windowPeriodSortRank(b.el.window.period, b.el.window.id);
      if (ra !== rb) return ra - rb;
      return a.idx - b.idx;
    })
    .map((x) => x.el);
}

/**
 * Family-grouped quota sections (Gemini -> Claude -> Carbon -> Other, 5h before weekly).
 */
export function getQuotaFamilySections(
  account: Account,
  nowMs = Date.now(),
): QuotaFamilySection[] {
  const q = projectEffectiveQuota(account.quota, nowMs);
  if (!q) return [];
  const raw = (q.quota_summary_groups ?? []).flatMap((g) =>
    g.windows.map((w) => ({ group: g.name, window: w })),
  );
  if (raw.length === 0) return [];

  const buckets = new Map<
    string,
    {
      title: string;
      rank: number;
      accentColorVar: string;
      order: number;
      windows: QuotaSummaryWindow[];
    }
  >();

  let nextOrder = 0;
  for (const item of raw) {
    const lower = `${item.group} ${item.window.id}`.toLowerCase();
    let key: string;
    let title: string;
    let rank: number;
    let accentColorVar: string;

    if (lower.includes('gemini')) {
      key = 'gemini';
      title = 'Gemini';
      rank = 0;
      accentColorVar = 'var(--color-accent)';
    } else if (lower.includes('claude')) {
      key = 'claude';
      title = 'Claude';
      rank = 1;
      accentColorVar = 'var(--color-orange)';
    } else if (lower.includes('carbon')) {
      key = 'carbon';
      title = 'Carbon';
      rank = 2;
      accentColorVar = 'var(--color-teal)';
    } else {
      const label = item.group.trim() || '其他';
      key = `other-${label.toLowerCase()}`;
      title = label;
      rank = 3;
      accentColorVar = 'var(--text-secondary)';
    }

    let bucket = buckets.get(key);
    if (!bucket) {
      bucket = { title, rank, accentColorVar, order: nextOrder++, windows: [] };
      buckets.set(key, bucket);
    }
    bucket.windows.push(item.window);
  }

  return Array.from(buckets.entries())
    .sort(([, a], [, b]) => (a.rank !== b.rank ? a.rank - b.rank : a.order - b.order))
    .map(([id, b]) => ({
      id,
      title: b.title,
      accentColorVar: b.accentColorVar,
      windows: b.windows
        .map((w, idx) => ({ w, idx }))
        .sort((a, c) => {
          const ra = windowPeriodSortRank(a.w.period, a.w.id);
          const rc = windowPeriodSortRank(c.w.period, c.w.id);
          if (ra !== rc) return ra - rc;
          return a.idx - c.idx;
        })
        .map((x) => x.w),
    }));
}

function windowShortTitle(group: string, w: QuotaSummaryWindow): string {
  const g = group.trim();
  const lower = `${g} ${w.id}`.toLowerCase();
  let base: string;
  if (lower.includes('claude')) base = 'Claude';
  else if (lower.includes('gemini')) base = 'Gemini';
  else if (lower.includes('carbon')) base = 'Carbon';
  else base = g || w.id;
  return `${base} ${formatWindowPeriodLabel(w.period, w.id)}`;
}

/**
 * Representative hero quota items sorted strictly by:
 * 1) Model family (Gemini -> Claude -> Carbon -> Other)
 * 2) Period within each family (5h windows before weekly windows)
 */
export function getHeroQuotaItems(account: Account, nowMs = Date.now()): HeroQuotaItem[] {
  const ws = getEffectiveQuotaWindows(account, nowMs);
  if (ws.length > 0) {
    const familyRank = (group: string, id: string): number => {
      const lower = `${group} ${id}`.toLowerCase();
      if (lower.includes('gemini')) return 0;
      if (lower.includes('claude')) return 1;
      if (lower.includes('carbon')) return 2;
      return 3;
    };

    const sorted = ws
      .map((item, idx) => ({ item, idx }))
      .sort((a, b) => {
        const fa = familyRank(a.item.group, a.item.window.id);
        const fb = familyRank(b.item.group, b.item.window.id);
        if (fa !== fb) return fa - fb;

        const wa = isWeeklyWindow(a.item.window.period, a.item.window.id) ? 1 : 0;
        const wb = isWeeklyWindow(b.item.window.period, b.item.window.id) ? 1 : 0;
        if (wa !== wb) return wa - wb;

        const pa = windowPeriodSortRank(a.item.window.period, a.item.window.id);
        const pb = windowPeriodSortRank(b.item.window.period, b.item.window.id);
        if (pa !== pb) return pa - pb;

        return a.idx - b.idx;
      });

    const picked: HeroQuotaItem[] = [];
    const usedIds = new Set<string>();
    for (const { item } of sorted) {
      if (picked.length >= 4) break;
      if (usedIds.has(item.window.id)) continue;
      usedIds.add(item.window.id);
      const weekly = isWeeklyWindow(item.window.period, item.window.id);
      const lower = `${item.group} ${item.window.id}`.toLowerCase();
      let title = windowShortTitle(item.group, item.window);
      if (!weekly) {
        if (lower.includes('gemini')) title = 'Gemini 5h';
        else if (lower.includes('claude')) title = 'Claude 5h';
      }
      picked.push({
        id: item.window.id,
        title,
        percent: item.window.percentage,
        resetTime: item.window.reset_time,
        isWeekly: weekly,
      });
    }
    return picked;
  }

  const q = projectEffectiveQuota(account.quota, nowMs);
  if (!q || q.models.length === 0) return [];
  const sortedModels = [...q.models].sort((a, b) => {
    const fa = a.name.toLowerCase().includes('gemini') ? 0 : a.name.toLowerCase().includes('claude') ? 1 : 2;
    const fb = b.name.toLowerCase().includes('gemini') ? 0 : b.name.toLowerCase().includes('claude') ? 1 : 2;
    if (fa !== fb) return fa - fb;
    const wa = a.name.toLowerCase().includes('week') ? 1 : 0;
    const wb = b.name.toLowerCase().includes('week') ? 1 : 0;
    return wa - wb;
  });
  return sortedModels.slice(0, 4).map((m) => ({
    id: m.name,
    title: m.display_name || m.name,
    percent: m.percentage,
    resetTime: m.reset_time,
    isWeekly: m.name.toLowerCase().includes('week'),
  }));
}

export function getOverallQuotaPercent(account: Account, nowMs = Date.now()): number | null {
  const ws = getEffectiveQuotaWindows(account, nowMs);
  if (ws.length > 0) {
    const sum = ws.reduce((acc, item) => acc + item.window.percentage, 0);
    return Math.floor(sum / ws.length);
  }
  const q = projectEffectiveQuota(account.quota, nowMs);
  if (!q || q.models.length === 0) return null;
  const sum = q.models.reduce((acc, m) => acc + m.percentage, 0);
  return Math.floor(sum / q.models.length);
}

export function getTotalAvailableCredits(quota?: QuotaData): number {
  if (!quota?.credits?.length) return 0;
  let total = 0;
  for (const c of quota.credits) {
    const parsed = Number.parseFloat(c.credit_amount ?? '');
    if (Number.isFinite(parsed) && parsed > 0) {
      total += parsed;
    }
  }
  return total;
}

export function pickRecommendedAccount(
  accounts: Account[],
  excludingCurrentId?: string | null,
  nowMs = Date.now(),
): Account | null {
  const ranked: Array<{ account: Account; avg: number }> = [];
  for (const acc of accounts) {
    if (acc.id === excludingCurrentId || acc.disabled || acc.pending_oauth) continue;
    const q = projectEffectiveQuota(acc.quota, nowMs);
    if (!q || q.is_forbidden) continue;
    if (q.models.length > 0) {
      const avg = q.models.reduce((s, m) => s + m.percentage, 0) / q.models.length;
      ranked.push({ account: acc, avg });
    } else {
      const overall = getOverallQuotaPercent(acc, nowMs);
      if (overall != null) {
        ranked.push({ account: acc, avg: overall });
      }
    }
  }
  ranked.sort((a, b) => {
    if (Math.abs(a.avg - b.avg) > 0.0001) return b.avg - a.avg;
    return a.account.last_used - b.account.last_used;
  });
  return ranked[0]?.account ?? null;
}

// ============================================================================
// Inline Refresh Token Strip
// ============================================================================

export interface AccountRefreshTokenStripProps {
  refreshToken: string;
  pendingOAuth: boolean;
  compact?: boolean;
  onCopy: () => void;
}

export function AccountRefreshTokenStrip({
  refreshToken,
  pendingOAuth,
  compact = false,
  onCopy,
}: AccountRefreshTokenStripProps) {
  const [revealed, setRevealed] = useState(false);
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    };
  }, []);

  const cleanToken = refreshToken.trim();
  const hasToken = cleanToken.length > 0;
  const displayedText = !hasToken
    ? pendingOAuth
      ? '待完成授权'
      : '暂无 RT'
    : revealed
      ? cleanToken
      : maskRefreshToken(cleanToken);

  const triggerCopy = (e: ReactMouseEvent) => {
    e.stopPropagation();
    if (!hasToken) return;
    onCopy();
    setCopied(true);
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => setCopied(false), 1400);
  };

  if (compact) {
    return (
      <div
        className="inline-flex max-w-full items-center gap-1.5 rounded-[6px] border px-[7px] py-[2.5px]"
        style={{
          backgroundColor: 'var(--bg-well)',
          borderColor: 'var(--border-hairline)',
        }}
      >
        <span
          className="font-rounded inline-flex shrink-0 items-center gap-[3px] text-[9px] font-bold"
          style={{ color: hasToken ? 'var(--color-purple)' : 'var(--text-secondary)' }}
        >
          <KeyRound size={9} strokeWidth={2.3} />
          RT
        </span>
        <span
          className="font-mono-code truncate text-[10px] select-text"
          style={{
            color: hasToken ? 'var(--text-primary)' : 'var(--text-secondary)',
            opacity: hasToken ? 0.82 : 1,
            maxWidth: revealed ? 260 : 148,
          }}
          title={revealed ? cleanToken : displayedText}
        >
          {displayedText}
        </span>
        {hasToken && (
          <>
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                setRevealed((r) => !r);
              }}
              title={revealed ? '隐藏 RT' : '显示 RT 明文'}
              className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded transition-colors hover:bg-[var(--bg-hover)]"
              style={{ color: revealed ? 'var(--color-purple)' : 'var(--text-secondary)' }}
            >
              {revealed ? <EyeOff size={10} /> : <Eye size={10} />}
            </button>
            <button
              type="button"
              onClick={triggerCopy}
              title={copied ? '已复制 RT' : '复制 RT'}
              className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded transition-colors hover:bg-[var(--bg-hover)]"
              style={{ color: copied ? 'var(--color-green)' : 'var(--text-secondary)' }}
            >
              {copied ? <Check size={10} strokeWidth={2.5} /> : <Copy size={10} />}
            </button>
          </>
        )}
      </div>
    );
  }

  return (
    <div
      className="flex flex-col gap-1.5 rounded-[8px] border px-[9px] py-[6px] transition-colors"
      style={{
        backgroundColor: 'var(--bg-well)',
        borderColor: revealed
          ? 'color-mix(in srgb, var(--color-purple) 34%, transparent)'
          : 'var(--border-hairline)',
      }}
    >
      <div className="flex items-center gap-1.5">
        <span
          className="font-rounded inline-flex shrink-0 items-center gap-[3.5px] rounded-full px-[5.5px] py-[2px] text-[9.5px] leading-none font-bold"
          style={{
            color: hasToken ? 'var(--color-purple)' : 'var(--text-secondary)',
            backgroundColor: hasToken
              ? 'color-mix(in srgb, var(--color-purple) 13%, transparent)'
              : 'var(--bg-pill)',
          }}
        >
          <KeyRound size={8.5} strokeWidth={2.3} />
          RT
        </span>

        {!revealed ? (
          <span
            className="font-mono-code min-w-0 flex-1 truncate text-[10.5px] font-medium select-text"
            style={{
              color: hasToken ? 'var(--text-primary)' : 'var(--text-secondary)',
              opacity: hasToken ? 0.84 : 1,
            }}
          >
            {displayedText}
          </span>
        ) : (
          <span
            className="min-w-0 flex-1 text-[10px] font-medium"
            style={{ color: 'var(--text-secondary)' }}
          >
            完整 Refresh Token
          </span>
        )}

        {hasToken && (
          <div className="flex shrink-0 items-center gap-0.5">
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                setRevealed((r) => !r);
              }}
              title={revealed ? '隐藏 RT 明文' : '显示完整 RT'}
              className="inline-flex h-5 w-5 items-center justify-center rounded-[5px] transition-colors hover:bg-[var(--bg-hover)]"
              style={{ color: revealed ? 'var(--color-purple)' : 'var(--text-secondary)' }}
            >
              {revealed ? <EyeOff size={11} /> : <Eye size={11} />}
            </button>
            <button
              type="button"
              onClick={triggerCopy}
              title={copied ? '已复制 RT' : '复制 RT'}
              className="inline-flex h-5 w-5 items-center justify-center rounded-[5px] transition-colors hover:bg-[var(--bg-hover)]"
              style={{ color: copied ? 'var(--color-green)' : 'var(--text-secondary)' }}
            >
              {copied ? <Check size={11} strokeWidth={2.5} /> : <Copy size={11} />}
            </button>
          </div>
        )}
      </div>

      {revealed && hasToken && (
        <div
          className="font-mono-code break-all rounded-[6px] border px-[7px] py-[5px] text-[10.5px] leading-snug select-text"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'color-mix(in srgb, var(--color-purple) 24%, transparent)',
            color: 'var(--text-primary)',
          }}
        >
          {cleanToken}
        </div>
      )}
    </div>
  );
}

// ============================================================================
// Primary Action Button & Action Dock
// ============================================================================

function PrimarySwitchButton({
  isCurrent,
  defaultClientName,
  isSwitching,
  disabled,
  size = 27,
  onQuickSwitch,
  onChooseClient,
}: {
  isCurrent: boolean;
  defaultClientName: string;
  isSwitching: boolean;
  disabled: boolean;
  size?: number;
  onQuickSwitch: () => void;
  onChooseClient: () => void;
}) {
  const baseColor = isCurrent ? 'var(--color-green)' : 'var(--color-accent)';
  const tooltip = isCurrent
    ? '重启或选择客户端…'
    : `一键切换（${defaultClientName}）· 按住 ⌥ 可选择客户端`;

  return (
    <button
      type="button"
      disabled={disabled || isSwitching}
      title={tooltip}
      aria-label={tooltip}
      onClick={(e) => {
        e.stopPropagation();
        if (isCurrent || e.altKey) {
          onChooseClient();
        } else {
          onQuickSwitch();
        }
      }}
      className="inline-flex shrink-0 items-center justify-center rounded-[7px] text-white transition-all duration-150 hover:brightness-105 active:scale-[0.92] disabled:cursor-not-allowed disabled:opacity-45"
      style={{
        width: size,
        height: size,
        backgroundColor: baseColor,
        boxShadow: `0 2px 6px color-mix(in srgb, ${baseColor} 30%, transparent), inset 0 0 0 0.7px rgba(255,255,255,0.2)`,
      }}
    >
      {isSwitching ? (
        <SpinnerIcon size={Math.round(size * 0.48)} color="#ffffff" />
      ) : isCurrent ? (
        <RefreshCw size={Math.round(size * 0.46)} strokeWidth={2.3} />
      ) : (
        <ArrowLeftRight size={Math.round(size * 0.46)} strokeWidth={2.3} />
      )}
    </button>
  );
}

function ActionDock({
  hasError,
  hasVaultMeta,
  isRefreshing,
  justRefreshed,
  size = 27,
  onError,
  onRefresh,
  onNotes,
  onCopyEmail,
  onDelete,
}: {
  hasError: boolean;
  hasVaultMeta: boolean;
  isRefreshing: boolean;
  justRefreshed: boolean;
  size?: number;
  onError: () => void;
  onRefresh: () => void;
  onNotes: () => void;
  onCopyEmail: () => void;
  onDelete: () => void;
}) {
  const [copiedEmail, setCopiedEmail] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    };
  }, []);

  const iconPx = Math.round(size * 0.46);

  const btnStyle = (
    active: boolean,
    tint: string,
  ): React.CSSProperties => ({
    width: size,
    height: size,
    color: active ? tint : 'var(--text-secondary)',
    backgroundColor: active
      ? `color-mix(in srgb, ${tint} 15%, transparent)`
      : 'var(--bg-hover)',
    borderColor: active
      ? `color-mix(in srgb, ${tint} 36%, transparent)`
      : 'var(--border-hairline)',
  });

  return (
    <div className="inline-flex shrink-0 items-center gap-[5px]">
      {hasError && (
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onError();
          }}
          title="错误与诊断详情"
          className="inline-flex items-center justify-center rounded-[7px] border transition-all duration-150 hover:brightness-105 active:scale-[0.92]"
          style={btnStyle(true, 'var(--color-orange)')}
        >
          <AlertTriangle size={iconPx} strokeWidth={2.2} />
        </button>
      )}

      <button
        type="button"
        disabled={isRefreshing}
        onClick={(e) => {
          e.stopPropagation();
          onRefresh();
        }}
        title={isRefreshing ? '正在刷新配额…' : justRefreshed ? '配额已更新' : '刷新配额'}
        className="group inline-flex items-center justify-center rounded-[7px] border transition-all duration-150 hover:border-[color-mix(in_srgb,var(--color-accent)_36%,transparent)] hover:bg-[color-mix(in_srgb,var(--color-accent)_14%,transparent)] hover:text-[var(--color-accent)] active:scale-[0.92] disabled:cursor-wait"
        style={
          isRefreshing
            ? btnStyle(true, 'var(--color-accent)')
            : justRefreshed
              ? btnStyle(true, 'var(--color-green)')
              : btnStyle(false, 'var(--color-accent)')
        }
      >
        {isRefreshing ? (
          <SpinnerIcon size={iconPx} variant="refresh" color="var(--color-accent)" />
        ) : justRefreshed ? (
          <Check size={iconPx} strokeWidth={2.5} />
        ) : (
          <RefreshCw size={iconPx} strokeWidth={2} />
        )}
      </button>

      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          onNotes();
        }}
        title="备注 / 2FA / 凭据"
        className="relative inline-flex items-center justify-center rounded-[7px] border transition-all duration-150 hover:border-[color-mix(in_srgb,var(--color-purple)_36%,transparent)] hover:bg-[color-mix(in_srgb,var(--color-purple)_14%,transparent)] hover:text-[var(--color-purple)] active:scale-[0.92]"
        style={btnStyle(false, 'var(--color-purple)')}
      >
        <KeyRound size={iconPx} strokeWidth={2} />
        {hasVaultMeta && (
          <span
            className="absolute top-[3px] right-[3px] h-[5px] w-[5px] rounded-full"
            style={{ backgroundColor: 'var(--color-purple)' }}
          />
        )}
      </button>

      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          onCopyEmail();
          setCopiedEmail(true);
          if (timerRef.current !== null) window.clearTimeout(timerRef.current);
          timerRef.current = window.setTimeout(() => setCopiedEmail(false), 1400);
        }}
        title={copiedEmail ? '已复制邮箱' : '复制邮箱'}
        className="inline-flex items-center justify-center rounded-[7px] border transition-all duration-150 hover:border-[color-mix(in_srgb,var(--color-teal)_36%,transparent)] hover:bg-[color-mix(in_srgb,var(--color-teal)_14%,transparent)] hover:text-[var(--color-teal)] active:scale-[0.92]"
        style={
          copiedEmail
            ? btnStyle(true, 'var(--color-green)')
            : btnStyle(false, 'var(--color-teal)')
        }
      >
        {copiedEmail ? (
          <Check size={iconPx} strokeWidth={2.5} />
        ) : (
          <Copy size={iconPx} strokeWidth={2} />
        )}
      </button>

      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          onDelete();
        }}
        title="移入回收站"
        className="inline-flex items-center justify-center rounded-[7px] border transition-all duration-150 hover:border-[color-mix(in_srgb,var(--color-red)_36%,transparent)] hover:bg-[color-mix(in_srgb,var(--color-red)_14%,transparent)] hover:text-[var(--color-red)] active:scale-[0.92]"
        style={btnStyle(false, 'var(--color-red)')}
      >
        <Trash2 size={iconPx} strokeWidth={2} />
      </button>
    </div>
  );
}

// ============================================================================
// AccountEntryCard (Grid / List / Compact + Context Menu)
// ============================================================================

export interface AccountEntryCardProps {
  layout: AccountViewMode;
  account: Account;
  displayEmail: string;
  defaultClientName: string;
  isCurrent: boolean;
  isSwitching: boolean;
  isRefreshing: boolean;
  justRefreshed: boolean;
  isSelected: boolean;
  selectionActive: boolean;
  onToggleSelect: () => void;
  onSwitch: () => void;
  onAdvancedSwitch: () => void;
  onRefresh: () => void;
  onNotes: () => void;
  onError: () => void;
  onCopyEmail: () => void;
  onCopyRefreshToken: () => void;
  onCopyValidation: (url: string) => void;
  onDelete: () => void;
}

export function AccountEntryCard({
  layout,
  account,
  displayEmail,
  defaultClientName,
  isCurrent,
  isSwitching,
  isRefreshing,
  justRefreshed,
  isSelected,
  selectionActive,
  onToggleSelect,
  onSwitch,
  onAdvancedSwitch,
  onRefresh,
  onNotes,
  onError,
  onCopyEmail,
  onCopyRefreshToken,
  onCopyValidation,
  onDelete,
}: AccountEntryCardProps) {
  const [hovering, setHovering] = useState(false);
  const [ctxPos, setCtxPos] = useState<{ x: number; y: number } | null>(null);

  const q = projectEffectiveQuota(account.quota);
  const tier = normalizeTier(q?.subscription_tier ?? account.quota?.subscription_tier);
  const credits = getTotalAvailableCredits(q);
  const families = getQuotaFamilySections(account);
  const overall = getOverallQuotaPercent(account);
  const hasRefreshToken = account.token.refresh_token.trim().length > 0;
  const hasError = Boolean(account.quota_error || account.agy_quota_check?.error);
  const hasVaultMeta = Boolean(
    account.notes?.trim() || account.two_factor_secret?.trim() || account.phone_number?.trim(),
  );

  const isLowQuota = !isCurrent && overall != null && overall < 25;
  const highlightActive = isCurrent || isSelected || isRefreshing || justRefreshed;
  const highlightTint = isSelected
    ? 'var(--color-accent)'
    : isRefreshing
      ? 'var(--color-accent)'
      : 'var(--color-green)';

  const closeContextMenu = useCallback(() => setCtxPos(null), []);

  useEffect(() => {
    if (!ctxPos) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeContextMenu();
    };
    const onClick = () => closeContextMenu();
    window.addEventListener('keydown', onKey);
    window.addEventListener('mousedown', onClick);
    window.addEventListener('scroll', onClick, true);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('mousedown', onClick);
      window.removeEventListener('scroll', onClick, true);
    };
  }, [ctxPos, closeContextMenu]);

  const handleContextMenu = (e: ReactMouseEvent) => {
    e.preventDefault();
    const x = Math.min(e.clientX, window.innerWidth - 220);
    const y = Math.min(e.clientY, window.innerHeight - 260);
    setCtxPos({ x: Math.max(8, x), y: Math.max(8, y) });
  };

  const renderContextMenu = () => {
    if (!ctxPos || typeof document === 'undefined') return null;

    const itemCls =
      'flex w-full items-center gap-2 rounded-[6px] px-2.5 py-1.5 text-left text-[12.5px] transition-colors hover:bg-[var(--color-accent)] hover:text-white disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-[var(--text-primary)]';

    return createPortal(
      <div
        role="menu"
        onMouseDown={(e) => e.stopPropagation()}
        className="glass-strong animate-badge-pop fixed z-[70] w-[212px] rounded-[12px] border p-1.5 select-none"
        style={{
          left: ctxPos.x,
          top: ctxPos.y,
          borderColor: 'var(--border-strong)',
          boxShadow: 'var(--shadow-pop)',
          color: 'var(--text-primary)',
        }}
      >
        {isCurrent ? (
          <button
            type="button"
            className={itemCls}
            onClick={() => {
              closeContextMenu();
              onAdvancedSwitch();
            }}
          >
            重启 / 选择客户端…
          </button>
        ) : (
          <>
            <button
              type="button"
              disabled={account.pending_oauth}
              className={itemCls}
              onClick={() => {
                closeContextMenu();
                onSwitch();
              }}
            >
              一键切换（{defaultClientName}）
            </button>
            <button
              type="button"
              disabled={account.pending_oauth}
              className={itemCls}
              onClick={() => {
                closeContextMenu();
                onAdvancedSwitch();
              }}
            >
              选择客户端切换…
            </button>
          </>
        )}

        <button
          type="button"
          className={itemCls}
          onClick={() => {
            closeContextMenu();
            onRefresh();
          }}
        >
          刷新配额
        </button>

        <div className="my-1 h-px" style={{ backgroundColor: 'var(--border-hairline)' }} />

        <button
          type="button"
          className={itemCls}
          onClick={() => {
            closeContextMenu();
            onNotes();
          }}
        >
          备注 / 2FA / 凭据
        </button>
        <button
          type="button"
          className={itemCls}
          onClick={() => {
            closeContextMenu();
            onCopyEmail();
          }}
        >
          复制邮箱
        </button>
        <button
          type="button"
          disabled={!hasRefreshToken}
          className={itemCls}
          onClick={() => {
            closeContextMenu();
            onCopyRefreshToken();
          }}
        >
          复制 Refresh Token (RT)
        </button>
        {hasError && (
          <button
            type="button"
            className={itemCls}
            onClick={() => {
              closeContextMenu();
              onError();
            }}
          >
            错误与诊断详情
          </button>
        )}

        <div className="my-1 h-px" style={{ backgroundColor: 'var(--border-hairline)' }} />

        <button
          type="button"
          className="flex w-full items-center gap-2 rounded-[6px] px-2.5 py-1.5 text-left text-[12.5px] transition-colors hover:bg-[var(--color-red)] hover:text-white"
          style={{ color: 'var(--color-red)' }}
          onClick={() => {
            closeContextMenu();
            onDelete();
          }}
        >
          移入回收站
        </button>
      </div>,
      document.body,
    );
  };

  const selectionControl = (
    <button
      type="button"
      onClick={(e) => {
        e.stopPropagation();
        onToggleSelect();
      }}
      title={isSelected ? '取消选择' : '多选'}
      className={`inline-flex shrink-0 items-center justify-center transition-opacity duration-150 ${
        isSelected || hovering || selectionActive ? 'opacity-100' : 'pointer-events-none opacity-0'
      }`}
      style={{
        color: isSelected ? 'var(--color-accent)' : 'var(--text-tertiary)',
      }}
    >
      {isSelected ? (
        <CheckCircle2 size={16} strokeWidth={2.2} />
      ) : (
        <Circle size={16} strokeWidth={1.8} />
      )}
    </button>
  );

  const refreshingPill = (
    <StatusPill
      text="刷新中"
      tone="blue"
      size="xs"
      icon={<SpinnerIcon size={9} variant="refresh" color="var(--color-accent)" />}
    />
  );

  const cardSurfaceStyle: React.CSSProperties = {
    backgroundColor: 'var(--bg-card)',
    backdropFilter: 'saturate(165%) blur(20px)',
    WebkitBackdropFilter: 'saturate(165%) blur(20px)',
    borderColor: highlightActive
      ? `color-mix(in srgb, ${highlightTint} 68%, transparent)`
      : isLowQuota
        ? 'color-mix(in srgb, var(--color-orange) 42%, var(--border-hairline))'
        : hovering
          ? 'var(--border-strong)'
          : 'var(--border-hairline)',
    borderWidth: highlightActive ? 1.25 : 1,
    boxShadow: highlightActive
      ? `inset 0 1px 0 var(--highlight-top), 0 14px 34px -16px color-mix(in srgb, ${highlightTint} 45%, rgba(0,0,0,0.65)), 0 0 0 0.5px color-mix(in srgb, ${highlightTint} 35%, transparent)`
      : hovering
        ? 'var(--shadow-card-hover)'
        : 'var(--shadow-card)',
    transform: hovering ? 'translateY(-2px)' : undefined,
    ['--spot-color' as string]: highlightActive
      ? highlightTint
      : isLowQuota
        ? 'var(--color-orange)'
        : '#6284FF',
  };

  // --------------------------------------------------------------------------
  // COMPACT LAYOUT
  // --------------------------------------------------------------------------
  if (layout === 'compact') {
    const rowBg = isRefreshing
      ? 'color-mix(in srgb, var(--color-accent) 9%, transparent)'
      : justRefreshed
        ? 'color-mix(in srgb, var(--color-green) 9%, transparent)'
        : hovering
          ? 'var(--bg-card)'
          : isSelected
            ? 'color-mix(in srgb, var(--color-accent) 10%, transparent)'
            : 'transparent';

    return (
      <>
        <div
          onMouseEnter={() => setHovering(true)}
          onMouseLeave={() => setHovering(false)}
          onDoubleClick={() => {
            if (!isCurrent && !account.pending_oauth) onSwitch();
          }}
          onContextMenu={handleContextMenu}
          className="flex min-h-[36px] items-center gap-2.5 rounded-[8px] px-2.5 py-1 transition-colors duration-150"
          style={{ backgroundColor: rowBg }}
        >
          <div className="flex w-[18px] shrink-0 items-center justify-center">
            {selectionControl}
          </div>

          <StatusDot
            tone={isCurrent ? 'green' : account.disabled ? 'red' : 'gray'}
            pulsing={isCurrent}
          />

          <span
            className="w-[210px] shrink-0 truncate text-[12.5px] font-medium"
            style={{ color: 'var(--text-primary)' }}
            title={displayEmail}
          >
            {displayEmail}
          </span>

          <span
            className="w-[54px] shrink-0 truncate text-[11px] font-medium"
            style={{ color: 'var(--text-secondary)' }}
          >
            {tier.label}
          </span>

          <button
            type="button"
            disabled={!hasRefreshToken}
            onClick={(e) => {
              e.stopPropagation();
              if (hasRefreshToken) onCopyRefreshToken();
            }}
            title={
              hasRefreshToken
                ? `点击复制 RT：${maskRefreshToken(account.token.refresh_token)}`
                : '该账号暂无 RT'
            }
            className="inline-flex max-w-[152px] shrink-0 items-center gap-1 rounded-[5px] px-1.5 py-[2.5px] text-[10px] transition-opacity hover:opacity-85 disabled:cursor-default"
            style={{
              color: hasRefreshToken ? 'var(--color-purple)' : 'var(--text-secondary)',
              backgroundColor: hasRefreshToken
                ? 'color-mix(in srgb, var(--color-purple) 10%, transparent)'
                : 'var(--bg-pill)',
            }}
          >
            <KeyRound size={9} strokeWidth={2.2} />
            <span className="font-mono-code truncate">
              {hasRefreshToken ? maskRefreshToken(account.token.refresh_token) : '无 RT'}
            </span>
          </button>

          <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
            {families.map((family) => (
              <ShimmerOverlay
                key={family.id}
                active={isRefreshing}
                rounded="rounded-[6px]"
                className="shrink-0"
              >
                <div
                  className="inline-flex items-center gap-1.5 rounded-[6px] border px-[7px] py-[2.5px]"
                  style={{
                    backgroundColor: 'var(--bg-well)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <span
                    className="inline-flex items-center gap-1 text-[10.5px] font-semibold"
                    style={{ color: 'var(--text-secondary)' }}
                  >
                    <QuotaFamilyIcon
                      family={family.id}
                      size={9.5}
                      color={family.accentColorVar}
                    />
                    {family.title}
                  </span>
                  {family.windows.slice(0, 2).map((w) => {
                    const weekly = isWeeklyWindow(w.period, w.id);
                    const resetText = formatResetCompact(w.reset_time);
                    const tooltip = formatResetTooltip(w.reset_time) ?? '';
                    return (
                      <span
                        key={w.id}
                        title={tooltip}
                        className="tabular-nums inline-flex items-center gap-1 text-[11px] font-medium whitespace-nowrap"
                      >
                        <span style={{ color: getQuotaColorVar(w.percentage, weekly) }}>
                          {formatWindowPeriodLabel(w.period, w.id)} {w.percentage}%
                        </span>
                        {resetText && (
                          <span
                            className="text-[9.5px]"
                            style={{ color: 'var(--text-tertiary)' }}
                          >
                            · {resetText}
                          </span>
                        )}
                      </span>
                    );
                  })}
                </div>
              </ShimmerOverlay>
            ))}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            {hovering || isSwitching || isRefreshing || justRefreshed ? (
              <>
                <PrimarySwitchButton
                  isCurrent={isCurrent}
                  defaultClientName={defaultClientName}
                  isSwitching={isSwitching}
                  disabled={!isCurrent && account.pending_oauth}
                  size={23}
                  onQuickSwitch={onSwitch}
                  onChooseClient={onAdvancedSwitch}
                />
                <ActionDock
                  hasError={hasError}
                  hasVaultMeta={hasVaultMeta}
                  isRefreshing={isRefreshing}
                  justRefreshed={justRefreshed}
                  size={23}
                  onError={onError}
                  onRefresh={onRefresh}
                  onNotes={onNotes}
                  onCopyEmail={onCopyEmail}
                  onDelete={onDelete}
                />
              </>
            ) : isCurrent ? (
              <CurrentAccountBadge size="sm" />
            ) : null}
          </div>
        </div>
        {renderContextMenu()}
      </>
    );
  }

  // --------------------------------------------------------------------------
  // LIST LAYOUT
  // --------------------------------------------------------------------------
  if (layout === 'list') {
    const geminiFamily = families.find((f) => f.id === 'gemini');
    const claudeFamily = families.find((f) => f.id === 'claude');
    const extraFamilies = families.filter((f) => f.id !== 'gemini' && f.id !== 'claude');

    const renderRowFamilyCol = (family: QuotaFamilySection | undefined, slotKey: string) => {
      if (!family) {
        return <div key={slotKey} className="min-h-[66px] min-w-0 w-full" />;
      }
      const visibleWindows = family.windows.slice(0, 2);
      return (
        <ShimmerOverlay
          key={family.id}
          active={isRefreshing}
          rounded="rounded-[9px]"
          className="min-w-0 w-full"
        >
          <div
            className="flex min-h-[66px] w-full flex-col justify-between gap-1 rounded-[9px] border px-2.5 py-1.5"
            style={{
              backgroundColor: 'var(--bg-well)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <div className="flex justify-end">
              <span
                className="inline-flex items-center gap-1 rounded-full px-1.5 py-[1.5px] text-[10px] leading-none font-semibold"
                style={{
                  color: family.accentColorVar,
                  backgroundColor: `color-mix(in srgb, ${family.accentColorVar} 13%, transparent)`,
                }}
              >
                <QuotaFamilyIcon family={family.id} size={9} color={family.accentColorVar} />
                {family.title}
              </span>
            </div>

            <div
              className={`grid w-full gap-3 ${
                visibleWindows.length <= 1 ? 'grid-cols-1' : 'grid-cols-2'
              }`}
            >
              {visibleWindows.map((w) => {
                const weekly = isWeeklyWindow(w.period, w.id);
                const resetText = formatResetCompact(w.reset_time);
                const tooltip = formatResetTooltip(w.reset_time) ?? '';
                return (
                  <div key={w.id} title={tooltip} className="flex min-w-0 flex-col gap-[3px]">
                    <div className="flex items-center justify-between gap-1">
                      <span
                        className="truncate text-[10.5px]"
                        style={{ color: 'var(--text-secondary)' }}
                      >
                        {formatWindowPeriodLabel(w.period, w.id)}
                      </span>
                      <span
                        className="tabular-nums text-[11px] font-semibold"
                        style={{ color: getQuotaColorVar(w.percentage, weekly) }}
                      >
                        {w.percentage}%
                      </span>
                    </div>
                    <QuotaProgressBar percent={w.percentage} height={4.5} preferBlue={weekly} />
                    {resetText && (
                      <div
                        className="tabular-nums inline-flex items-center gap-[3px] truncate text-[9.5px]"
                        style={{ color: 'var(--text-tertiary)' }}
                      >
                        <Clock size={8.5} className="shrink-0" />
                        <span className="truncate">{resetText}</span>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </ShimmerOverlay>
      );
    };

    const listColCount = 2 + extraFamilies.length;

    return (
      <>
        <div
          data-spotlight
          onMouseEnter={() => setHovering(true)}
          onMouseLeave={() => setHovering(false)}
          onContextMenu={handleContextMenu}
          className="flex w-full items-center gap-3 rounded-[var(--radius-card)] px-3.5 py-2.5 transition-all duration-250"
          style={cardSurfaceStyle}
        >
          <div className="flex w-[18px] shrink-0 items-center justify-center">
            {selectionControl}
          </div>

          <AccountAvatar email={account.email} size={32} />

          <div className="flex w-[240px] shrink-0 flex-col gap-1">
            <div className="flex items-center gap-1.5">
              <span
                className="truncate text-[13px] font-medium"
                style={{ color: 'var(--text-primary)' }}
                title={displayEmail}
              >
                {displayEmail}
              </span>
              {isRefreshing ? refreshingPill : isCurrent ? <CurrentAccountBadge size="xs" /> : null}
            </div>
            <AccountStatusBadges
              tier={tier}
              isGcpTos={account.token.is_gcp_tos}
              pendingOAuth={account.pending_oauth}
              disabled={account.disabled}
              disabledReason={account.disabled_reason}
              availableCredits={credits}
              size="xs"
            />
            <AccountRefreshTokenStrip
              refreshToken={account.token.refresh_token}
              pendingOAuth={account.pending_oauth}
              compact
              onCopy={onCopyRefreshToken}
            />
          </div>

          <div
            className="grid min-w-0 flex-1 items-center gap-2"
            style={
              families.length > 0
                ? { gridTemplateColumns: `repeat(${listColCount}, minmax(0, 1fr))` }
                : undefined
            }
          >
            {families.length === 0 ? (
              overall != null ? (
                <div className="flex w-full max-w-[260px] flex-col gap-1">
                  <div className="flex items-center justify-between text-[11px]">
                    <span style={{ color: 'var(--text-secondary)' }}>综合</span>
                    <span
                      className="tabular-nums font-semibold"
                      style={{ color: getQuotaColorVar(overall) }}
                    >
                      {overall}%
                    </span>
                  </div>
                  <QuotaProgressBar percent={overall} height={5} />
                </div>
              ) : (
                <span
                  className="ml-auto text-[12px]"
                  style={{ color: 'var(--text-tertiary)' }}
                >
                  无配额数据
                </span>
              )
            ) : (
              <>
                {renderRowFamilyCol(geminiFamily, 'slot-gemini')}
                {renderRowFamilyCol(claudeFamily, 'slot-claude')}
                {extraFamilies.map((extra) => renderRowFamilyCol(extra, extra.id))}
              </>
            )}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <PrimarySwitchButton
              isCurrent={isCurrent}
              defaultClientName={defaultClientName}
              isSwitching={isSwitching}
              disabled={!isCurrent && account.pending_oauth}
              size={25}
              onQuickSwitch={onSwitch}
              onChooseClient={onAdvancedSwitch}
            />
            <ActionDock
              hasError={hasError}
              hasVaultMeta={hasVaultMeta}
              isRefreshing={isRefreshing}
              justRefreshed={justRefreshed}
              size={25}
              onError={onError}
              onRefresh={onRefresh}
              onNotes={onNotes}
              onCopyEmail={onCopyEmail}
              onDelete={onDelete}
            />
          </div>
        </div>
        {renderContextMenu()}
      </>
    );
  }

  // --------------------------------------------------------------------------
  // GRID CARD LAYOUT (Bento 3-Section Card)
  // --------------------------------------------------------------------------
  const valUrl = account.quota_error?.validation_url;

  return (
    <>
      <div
        data-spotlight
        onMouseEnter={() => setHovering(true)}
        onMouseLeave={() => setHovering(false)}
        onContextMenu={handleContextMenu}
        className="flex flex-col gap-3 rounded-[var(--radius-card)] p-[15px] transition-all duration-250"
        style={cardSurfaceStyle}
      >
        {/* Section 1: Identity Header */}
        <div className="flex items-start gap-2.5">
          <AccountAvatar email={account.email} size={38} />
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <span
              className="truncate text-[13.5px] leading-tight font-semibold"
              style={{ color: 'var(--text-primary)' }}
              title={displayEmail}
            >
              {displayEmail}
            </span>
            <AccountStatusBadges
              tier={tier}
              isGcpTos={account.token.is_gcp_tos}
              pendingOAuth={account.pending_oauth}
              disabled={account.disabled}
              disabledReason={account.disabled_reason}
              availableCredits={credits}
              size="xs"
            />
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {isRefreshing ? refreshingPill : isCurrent ? <CurrentAccountBadge size="sm" /> : null}
            {(selectionActive || hovering || isSelected) && selectionControl}
          </div>
        </div>

        {/* Validation URL alert bar */}
        {valUrl && (
          <div
            className="flex items-center gap-2 rounded-[8px] px-2.5 py-2 text-[12px]"
            style={{
              backgroundColor: 'color-mix(in srgb, var(--color-orange) 11%, transparent)',
              color: 'var(--color-orange)',
            }}
          >
            <ShieldAlert size={14} className="shrink-0" />
            <button
              type="button"
              onClick={() => void openExternalUrl(valUrl)}
              className="inline-flex items-center gap-1 font-medium underline-offset-2 hover:underline"
            >
              打开网页验证
              <ExternalLink size={11} />
            </button>
            <button
              type="button"
              onClick={() => onCopyValidation(valUrl)}
              className="ml-auto text-[11.5px] font-medium underline-offset-2 hover:underline"
              style={{ color: 'var(--color-accent)' }}
            >
              复制链接
            </button>
          </div>
        )}

        {/* Section 2: Recessed Family-Grouped Quota Well */}
        <div className="min-h-[146px]">
          {families.length > 0 ? (
            <div className="flex flex-col gap-2">
              {families.map((family) => (
                <ShimmerOverlay
                  key={family.id}
                  active={isRefreshing}
                  rounded="rounded-[var(--radius-well)]"
                >
                  <div
                    className="flex flex-col gap-[7px] rounded-[var(--radius-well)] border px-[11px] py-[9px]"
                    style={{
                      backgroundColor: 'var(--bg-well)',
                      borderColor: 'var(--border-hairline)',
                    }}
                  >
                    <div className="flex justify-end">
                      <span
                        className="inline-flex items-center gap-1 rounded-full px-[7px] py-[2px] text-[10.5px] leading-none font-semibold"
                        style={{
                          color: family.accentColorVar,
                          backgroundColor: `color-mix(in srgb, ${family.accentColorVar} 13%, transparent)`,
                        }}
                      >
                        <QuotaFamilyIcon
                          family={family.id}
                          size={9.5}
                          color={family.accentColorVar}
                        />
                        {family.title}
                      </span>
                    </div>

                    <div className="grid grid-cols-2 gap-x-3 gap-y-2">
                      {family.windows.slice(0, 4).map((w) => {
                        const weekly = isWeeklyWindow(w.period, w.id);
                        const resetText = formatResetCompact(w.reset_time);
                        const tooltip = formatResetTooltip(w.reset_time) ?? '';
                        return (
                          <div key={w.id} title={tooltip} className="flex min-w-0 flex-col gap-1">
                            <div className="flex items-center justify-between gap-1">
                              <span
                                className="truncate text-[11px] font-medium"
                                style={{ color: 'var(--text-secondary)' }}
                              >
                                {formatWindowPeriodLabel(w.period, w.id)}
                              </span>
                              <span
                                className="tabular-nums text-[11.5px] font-semibold"
                                style={{ color: getQuotaColorVar(w.percentage, weekly) }}
                              >
                                {w.percentage}%
                              </span>
                            </div>
                            <QuotaProgressBar
                              percent={w.percentage}
                              height={5}
                              preferBlue={weekly}
                            />
                            {resetText && (
                              <div
                                className="tabular-nums inline-flex items-center gap-[3px] truncate text-[10px]"
                                style={{ color: 'var(--text-tertiary)' }}
                              >
                                <Clock size={8.5} className="shrink-0" />
                                <span className="truncate">{resetText}</span>
                              </div>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                </ShimmerOverlay>
              ))}
            </div>
          ) : q && q.models.length > 0 ? (
            <ShimmerOverlay active={isRefreshing} rounded="rounded-[var(--radius-well)]">
              <div
                className="grid min-h-[146px] grid-cols-2 content-start gap-x-3 gap-y-2.5 rounded-[var(--radius-well)] border p-[11px]"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                }}
              >
                {q.models.slice(0, 4).map((m) => {
                  const resetText = formatResetCompact(m.reset_time);
                  const tooltip = formatResetTooltip(m.reset_time) ?? '';
                  return (
                    <div key={m.name} title={tooltip} className="flex min-w-0 flex-col gap-1">
                      <div className="flex items-center justify-between gap-1">
                        <span
                          className="truncate text-[11px] font-medium"
                          style={{ color: 'var(--text-secondary)' }}
                        >
                          {m.display_name || m.name}
                        </span>
                        <span
                          className="tabular-nums text-[11.5px] font-semibold"
                          style={{ color: getQuotaColorVar(m.percentage) }}
                        >
                          {m.percentage}%
                        </span>
                      </div>
                      <QuotaProgressBar percent={m.percentage} height={5} />
                      {resetText && (
                        <div
                          className="tabular-nums inline-flex items-center gap-[3px] truncate text-[10px]"
                          style={{ color: 'var(--text-tertiary)' }}
                        >
                          <Clock size={8.5} className="shrink-0" />
                          <span className="truncate">{resetText}</span>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </ShimmerOverlay>
          ) : (
            <ShimmerOverlay active={isRefreshing} rounded="rounded-[var(--radius-well)]">
              <div
                className="flex min-h-[146px] items-center justify-between gap-2 rounded-[var(--radius-well)] border px-3.5 py-3"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                }}
              >
                <div className="flex items-center gap-2 text-[12px]">
                  <BarChart3 size={14} style={{ color: 'var(--text-tertiary)' }} />
                  <span style={{ color: 'var(--text-secondary)' }}>
                    {isRefreshing ? '正在获取最新配额…' : '暂无配额数据'}
                  </span>
                </div>
                {!isRefreshing && (
                  <button
                    type="button"
                    onClick={onRefresh}
                    className="text-[12px] font-medium hover:underline"
                    style={{ color: 'var(--color-accent)' }}
                  >
                    立即获取
                  </button>
                )}
              </div>
            </ShimmerOverlay>
          )}
        </div>

        {/* Section 2.5: Refresh Token (RT) Strip */}
        <AccountRefreshTokenStrip
          refreshToken={account.token.refresh_token}
          pendingOAuth={account.pending_oauth}
          compact={false}
          onCopy={onCopyRefreshToken}
        />

        {/* Notes Preview */}
        {account.notes?.trim() && (
          <p
            className="truncate text-[11.5px]"
            style={{ color: 'var(--text-secondary)' }}
            title={account.notes}
          >
            {account.notes}
          </p>
        )}

        {/* Section 3: Focused Action Footer */}
        <div className="mt-auto flex items-center justify-between gap-1.5 pt-0.5">
          <PrimarySwitchButton
            isCurrent={isCurrent}
            defaultClientName={defaultClientName}
            isSwitching={isSwitching}
            disabled={!isCurrent && account.pending_oauth}
            size={27}
            onQuickSwitch={onSwitch}
            onChooseClient={onAdvancedSwitch}
          />
          <ActionDock
            hasError={hasError}
            hasVaultMeta={hasVaultMeta}
            isRefreshing={isRefreshing}
            justRefreshed={justRefreshed}
            size={27}
            onError={onError}
            onRefresh={onRefresh}
            onNotes={onNotes}
            onCopyEmail={onCopyEmail}
            onDelete={onDelete}
          />
        </div>
      </div>

      {renderContextMenu()}
    </>
  );
}
