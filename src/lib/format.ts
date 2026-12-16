/**
 * Pure TypeScript formatters, quota color thresholds, tier normalization,
 * refresh token masking, and sorting helpers aligned 1:1 with Swift/Rust core.
 */

// ---------------------------------------------------------------------------
// Tier Normalization & Sorting (matches TierNormalizer.swift / tier_normalizer.rs)
// ---------------------------------------------------------------------------

export type TierClass = 'FREE' | 'PRO' | 'ULTRA' | 'UNKNOWN';

export interface NormalizedTier {
  tierClass: TierClass;
  label: string;
  isPlus: boolean;
  /** Ultra (0) < Pro (1) < Plus (2) < Free (3) < Unknown (4) */
  sortRank: number;
}

const EXACT_TIER_MAP: Readonly<Record<string, readonly [TierClass, string]>> = {
  'g1-ultra-lite-tier': ['ULTRA', 'ULTRA 5X'],
  'g1-ultra-lite': ['ULTRA', 'ULTRA 5X'],
  'ultra-lite': ['ULTRA', 'ULTRA 5X'],
  'g1-ultra-tier': ['ULTRA', 'ULTRA 20X'],
  'g1-ultra': ['ULTRA', 'ULTRA 20X'],
  'gcp-ge-ultra-tier': ['ULTRA', 'ULTRA'],
  'ws-ai-ultra-business-tier': ['ULTRA', 'ULTRA'],
  'ultra-tier': ['ULTRA', 'ULTRA'],
  ultra: ['ULTRA', 'ULTRA'],

  'gcp-ge-edu-pro-tier': ['PRO', 'EDU PRO'],
  'gcp-ge-edu-pro-emerging-tier': ['PRO', 'EDU PRO'],
  'edu-pro': ['PRO', 'EDU PRO'],
  'gdp-premium-tier': ['PRO', 'PREMIUM'],
  'gdp-premium': ['PRO', 'PREMIUM'],
  premium: ['PRO', 'PREMIUM'],
  'g1-pro-tier': ['PRO', 'PRO'],
  'g1-pro': ['PRO', 'PRO'],
  'pro-tier': ['PRO', 'PRO'],
  pro: ['PRO', 'PRO'],
  'g1-plus-tier': ['PRO', 'PLUS'],
  'g1-plus': ['PRO', 'PLUS'],
  'gcp-ge-plus-tier': ['PRO', 'PLUS'],
  'plus-tier': ['PRO', 'PLUS'],
  plus: ['PRO', 'PLUS'],

  'free-tier': ['FREE', 'FREE'],
  free: ['FREE', 'FREE'],
  'standard-tier': ['FREE', 'FREE'],
  standard: ['FREE', 'FREE'],
  'cs-standard-tier': ['FREE', 'FREE'],
  'gcp-standard-tier': ['FREE', 'FREE'],
  'gcp-ge-standard-tier': ['FREE', 'FREE'],
  'gcp-ge-standard-emerging-tier': ['FREE', 'FREE'],
  'legacy-tier': ['FREE', 'FREE'],
  legacy: ['FREE', 'FREE'],
  'unlicensed-tier': ['FREE', 'FREE'],
  unlicensed: ['FREE', 'FREE'],

  'gcp-enterprise-tier': ['PRO', 'ENTERPRISE'],
  'enterprise-agent-tier': ['PRO', 'ENTERPRISE'],
  'enterprise-tier': ['PRO', 'ENTERPRISE'],
  enterprise: ['PRO', 'ENTERPRISE'],
  'ge-business-tier': ['PRO', 'BUSINESS'],
  'business-tier': ['PRO', 'BUSINESS'],
  business: ['PRO', 'BUSINESS'],
  'ge-business-trial-tier': ['PRO', 'TRIAL'],
  'trial-tier': ['PRO', 'TRIAL'],
  trial: ['PRO', 'TRIAL'],
  'agy-business-paygo-tier': ['PRO', 'PAYGO'],
  'gcp-ge-paygo-tier': ['PRO', 'PAYGO'],
  'paygo-tier': ['PRO', 'PAYGO'],
  paygo: ['PRO', 'PAYGO'],
  'gcp-ge-edu-tier': ['PRO', 'EDU'],
  'gcp-ge-edu-emerging-tier': ['PRO', 'EDU'],
  'edu-tier': ['PRO', 'EDU'],
  edu: ['PRO', 'EDU'],
  'gcp-ge-frontline-worker-tier': ['PRO', 'FRONTLINE'],
  'gcp-ge-frontline-starter-tier': ['PRO', 'FRONTLINE'],
  'googler-tier': ['PRO', 'GOOGLER'],
  'googler-dogfood-tier': ['PRO', 'GOOGLER'],
  'aida-tier': ['FREE', 'AIDA'],
};

const RE_NON_ALNUM = /[^a-z0-9]+/g;
const RE_STRIP_PREFIX = /^(?:antigravity|google-one-ai|google-one|google-ai|g1)-/;
const RE_STRIP_SUFFIX = /-tier$/;
const RE_ULTRA_5X = /(?:^|-)ultra-(?:lite|5x)(?:-|$)/;
const RE_ULTRA_20X = /(?:^|-)ultra-20x(?:-|$)/;
const RE_ULTRA = /(?:^|-)ultra(?:-|$)/;
const RE_PRO = /(?:^|-)pro(?:-|$)/;
const RE_PLUS = /(?:^|-)plus(?:-|$)/;
const RE_FREE = /(?:^|-)(?:free|standard|legacy|unlicensed)(?:-|$)/;

function makeNormalizedTier(tierClass: TierClass, label: string): NormalizedTier {
  const isPlus = label.toUpperCase() === 'PLUS';
  let sortRank = 4;
  if (tierClass === 'ULTRA') sortRank = 0;
  else if (tierClass === 'PRO') sortRank = isPlus ? 2 : 1;
  else if (tierClass === 'FREE') sortRank = 3;
  return { tierClass, label, isPlus, sortRank };
}

export function isValidTierString(raw: string | null | undefined): boolean {
  const trimmed = raw?.trim() ?? '';
  return trimmed.length > 0 && trimmed.toLowerCase() !== 'unknown';
}

export function normalizeTier(rawTier: string | null | undefined): NormalizedTier {
  const raw = rawTier?.trim() ?? '';
  if (!raw || raw.toLowerCase() === 'unknown') {
    return makeNormalizedTier('UNKNOWN', '—');
  }

  const slug = raw
    .toLowerCase()
    .replace(RE_NON_ALNUM, '-')
    .replace(/^-+|-+$/g, '');
  const stripped = slug.replace(RE_STRIP_PREFIX, '').replace(RE_STRIP_SUFFIX, '');

  const exactSlug = EXACT_TIER_MAP[slug];
  if (exactSlug) return makeNormalizedTier(exactSlug[0], exactSlug[1]);

  const exactStripped = EXACT_TIER_MAP[stripped];
  if (exactStripped) return makeNormalizedTier(exactStripped[0], exactStripped[1]);

  const targets = [slug, stripped];
  if (targets.some((t) => RE_ULTRA_5X.test(t))) return makeNormalizedTier('ULTRA', 'ULTRA 5X');
  if (targets.some((t) => RE_ULTRA_20X.test(t))) return makeNormalizedTier('ULTRA', 'ULTRA 20X');
  if (targets.some((t) => RE_ULTRA.test(t))) return makeNormalizedTier('ULTRA', 'ULTRA');
  if (targets.some((t) => RE_PRO.test(t))) return makeNormalizedTier('PRO', 'PRO');
  if (targets.some((t) => RE_PLUS.test(t))) return makeNormalizedTier('PRO', 'PLUS');
  if (targets.some((t) => RE_FREE.test(t))) return makeNormalizedTier('FREE', 'FREE');

  return makeNormalizedTier('UNKNOWN', raw);
}

export function tierSortRank(tier: NormalizedTier | { tierClass: TierClass; label: string } | string | null | undefined): number {
  if (tier == null || typeof tier === 'string') {
    return normalizeTier(tier).sortRank;
  }
  const isPlus = tier.label.toUpperCase() === 'PLUS';
  if (tier.tierClass === 'ULTRA') return 0;
  if (tier.tierClass === 'PRO') return isPlus ? 2 : 1;
  if (tier.tierClass === 'FREE') return 3;
  return 4;
}

export function compareTiers(
  a: NormalizedTier | { tierClass: TierClass; label: string } | string | null | undefined,
  b: NormalizedTier | { tierClass: TierClass; label: string } | string | null | undefined
): number {
  return tierSortRank(a) - tierSortRank(b);
}

export function compareEmails(a: string, b: string): number {
  return a.localeCompare(b, undefined, { sensitivity: 'base' });
}

// ---------------------------------------------------------------------------
// Quota Window Labels & Ordering
// ---------------------------------------------------------------------------

export function isFiveHourWindow(period: string, id = ''): boolean {
  return period.toLowerCase().includes('5h') || id.toLowerCase().includes('5h');
}

export function isWeeklyWindow(period: string, id = ''): boolean {
  return period.toLowerCase().includes('week') || id.toLowerCase().includes('week');
}

/** 5h (0) > other short window (1) > weekly (2) */
export function windowPeriodSortRank(period: string, id = ''): number {
  if (isFiveHourWindow(period, id)) return 0;
  if (isWeeklyWindow(period, id)) return 2;
  return 1;
}

export function formatWindowPeriodLabel(period: string, id = ''): string {
  const p = period.toLowerCase();
  if (p.includes('5h')) return '5h';
  if (p.includes('week')) return '周';
  if (p.includes('day')) return '日';
  return period || id;
}

// ---------------------------------------------------------------------------
// Quota Color Thresholds
// ---------------------------------------------------------------------------

export type QuotaTone = 'red' | 'orange' | 'green' | 'blue' | 'muted';

/**
 * Main UI quota thresholds (matches DesignSystem.swift `Color.quota`):
 * <= 20 red, <= 55 orange, else blue (for weekly pools) or green.
 */
export function getQuotaTone(
  percent: number | null | undefined,
  preferBlueWhenHealthy = false
): QuotaTone {
  if (percent == null || !Number.isFinite(percent) || percent < 0) {
    return 'muted';
  }
  if (percent <= 20) return 'red';
  if (percent <= 55) return 'orange';
  return preferBlueWhenHealthy ? 'blue' : 'green';
}

export function getQuotaColorVar(
  percent: number | null | undefined,
  preferBlueWhenHealthy = false
): string {
  const tone = getQuotaTone(percent, preferBlueWhenHealthy);
  switch (tone) {
    case 'red':
      return 'var(--color-red)';
    case 'orange':
      return 'var(--color-orange)';
    case 'blue':
      return 'var(--color-accent)';
    case 'green':
      return 'var(--color-green)';
    case 'muted':
      return 'var(--text-tertiary)';
  }
}

/**
 * Menu bar quota thresholds (matches MenuBarController.swift `colorForPercent`):
 * < 0 muted, <= 30 red, <= 60 orange, else green.
 */
export function getMenuBarQuotaTone(percent: number | null | undefined): QuotaTone {
  if (percent == null || !Number.isFinite(percent) || percent < 0) {
    return 'muted';
  }
  if (percent <= 30) return 'red';
  if (percent <= 60) return 'orange';
  return 'green';
}

export function getMenuBarQuotaColorVar(percent: number | null | undefined): string {
  const tone = getMenuBarQuotaTone(percent);
  switch (tone) {
    case 'red':
      return 'var(--color-red)';
    case 'orange':
      return 'var(--color-orange)';
    case 'green':
      return 'var(--color-green)';
    case 'blue':
      return 'var(--color-accent)';
    case 'muted':
      return 'var(--text-secondary)';
  }
}

// ---------------------------------------------------------------------------
// Number / Token / Currency Formatters
// ---------------------------------------------------------------------------

const INT_FORMATTER = new Intl.NumberFormat('en-US', {
  maximumFractionDigits: 0,
});

const WAN_FORMATTER = new Intl.NumberFormat('en-US', {
  minimumFractionDigits: 1,
  maximumFractionDigits: 1,
});

/**
 * Exact comma-formatted integer: `1,234,567`.
 */
export function formatExactInt(count: number): string {
  if (!Number.isFinite(count)) return '0';
  return INT_FORMATTER.format(Math.round(count));
}

/**
 * Chinese compact token count matching Swift `TokenUsageAnalytics.compactChinese`:
 * `1.92 亿`, `2,473.1 万`, `798.4 万`, `2,648`.
 */
export function formatCompactTokens(count: number): string {
  if (!Number.isFinite(count) || count <= 0) return '0';
  if (count >= 100_000_000) {
    return `${(count / 100_000_000).toFixed(2)} 亿`;
  }
  if (count >= 10_000) {
    return `${WAN_FORMATTER.format(count / 10_000)} 万`;
  }
  return formatExactInt(count);
}

/**
 * English compact K/M count: `1.23M`, `12.4k`, `950`.
 */
export function formatCompactK(count: number): string {
  if (!Number.isFinite(count) || count <= 0) return '0';
  if (count >= 1_000_000) {
    return `${(count / 1_000_000).toFixed(2)}M`;
  }
  if (count >= 1_000) {
    return `${(count / 1_000).toFixed(1)}k`;
  }
  return String(Math.round(count));
}

/**
 * Format ratio (0..1) as percentage: `12.3%` (or `0%` when `zeroAsInt` and < 0.05%).
 */
export function formatPercent(ratio: number, zeroAsInt = false): string {
  if (!Number.isFinite(ratio)) return '0%';
  const pct = Math.max(0, Math.min(100, ratio * 100));
  if (zeroAsInt && pct < 0.05) return '0%';
  return `${pct.toFixed(1)}%`;
}

/**
 * Format USD amount: `$12.34` (or `≈ $12.34` when `approx: true`).
 * Uses 4 decimals for positive values under `$0.01`.
 */
export function formatUsd(amount: number, options?: { approx?: boolean }): string {
  const prefix = options?.approx ? '≈ ' : '';
  if (!Number.isFinite(amount) || amount <= 0) return `${prefix}$0.00`;
  if (amount < 0.01) return `${prefix}$${amount.toFixed(4)}`;
  return `${prefix}$${amount.toFixed(2)}`;
}

/**
 * Token burn rate per hour: `1.92 亿 / h`, `12.5 万 / h`, `2,648 / h`, `0 / h`.
 */
export function formatTokenRatePerHour(tokensPerHour: number): string {
  if (!Number.isFinite(tokensPerHour) || tokensPerHour <= 0) return '0 / h';
  if (tokensPerHour >= 100_000_000) {
    return `${(tokensPerHour / 100_000_000).toFixed(2)} 亿 / h`;
  }
  if (tokensPerHour >= 10_000) {
    return `${(tokensPerHour / 10_000).toFixed(1)} 万 / h`;
  }
  return `${formatExactInt(tokensPerHour)} / h`;
}

/**
 * USD burn rate per hour: `$0.00 / h`, `$0.0042 / h`, `$1.25 / h`.
 */
export function formatUsdRatePerHour(usdPerHour: number): string {
  if (!Number.isFinite(usdPerHour) || usdPerHour <= 0) return '$0.00 / h';
  if (usdPerHour < 0.01) return `$${usdPerHour.toFixed(4)} / h`;
  return `$${usdPerHour.toFixed(2)} / h`;
}

// ---------------------------------------------------------------------------
// Timestamp, Countdown, Reset Tooltip & Relative Time Formatters
// ---------------------------------------------------------------------------

function pad2(n: number): string {
  return String(n).padStart(2, '0');
}

function isSameLocalDay(a: Date, b: Date): boolean {
  return (
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate()
  );
}

/**
 * Parse an RFC 3339 date string, numeric epoch ms, or numeric epoch seconds into epoch ms.
 */
export function parseTimestampMs(raw: string | number | Date | null | undefined): number | null {
  if (raw == null) return null;
  if (raw instanceof Date) {
    const t = raw.getTime();
    return Number.isFinite(t) ? t : null;
  }
  if (typeof raw === 'number') {
    if (!Number.isFinite(raw) || raw <= 0) return null;
    // Heuristic: values below 1e12 are Unix seconds
    return raw < 1_000_000_000_000 ? Math.round(raw * 1000) : Math.round(raw);
  }
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const parsed = Date.parse(trimmed);
  return Number.isFinite(parsed) ? parsed : null;
}

/**
 * Format remaining reset time (matches Swift `ResetFormatter.remaining`):
 * `"2小时15分后重置"` / `"3天2小时后重置"` / `"3天后重置"` / `"12分钟后重置"` / `"已重置"`
 */
export function formatResetRemaining(
  raw: string | number | Date | null | undefined,
  nowMs = Date.now()
): string | null {
  const targetMs = parseTimestampMs(raw);
  if (targetMs == null) return null;

  const secs = Math.floor((targetMs - nowMs) / 1000);
  if (secs <= 0) return '已重置';

  const d = Math.floor(secs / 86_400);
  const h = Math.floor((secs % 86_400) / 3600);
  const m = Math.floor((secs % 3600) / 60);

  if (d >= 1) return h > 0 ? `${d}天${h}小时后重置` : `${d}天后重置`;
  if (h >= 1) return `${h}小时${m}分后重置`;
  return `${Math.max(1, m)}分钟后重置`;
}

/**
 * Compact countdown for cards and dense tables (matches Swift `ResetFormatter.compact`):
 * `"3时42分后"` / `"3小时后"` / `"6天23时后"` / `"6天后"` / `"12分钟后"` / `"已刷新"`
 */
export function formatResetCompact(
  raw: string | number | Date | null | undefined,
  nowMs = Date.now()
): string | null {
  const targetMs = parseTimestampMs(raw);
  if (targetMs == null) return null;

  const secs = Math.floor((targetMs - nowMs) / 1000);
  if (secs <= 0) return '已刷新';

  const d = Math.floor(secs / 86_400);
  const h = Math.floor((secs % 86_400) / 3600);
  const m = Math.floor((secs % 3600) / 60);

  if (d >= 1) return h > 0 ? `${d}天${h}时后` : `${d}天后`;
  if (h >= 1) return m > 0 ? `${h}时${m}分后` : `${h}小时后`;
  return `${Math.max(1, m)}分钟后`;
}

/**
 * Format exact clock relative to today/tomorrow: `"今天 18:15"` / `"明天 09:00"` / `"05-12 18:15"`.
 */
export function formatExactClock(ms: number, nowMs = Date.now()): string {
  const target = new Date(ms);
  const now = new Date(nowMs);
  const tomorrow = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
  const hm = `${pad2(target.getHours())}:${pad2(target.getMinutes())}`;

  if (isSameLocalDay(target, now)) return `今天 ${hm}`;
  if (isSameLocalDay(target, tomorrow)) return `明天 ${hm}`;
  return `${pad2(target.getMonth() + 1)}-${pad2(target.getDate())} ${hm}`;
}

/**
 * Precise hover tooltip for reset time (matches Swift `ResetFormatter.exactTooltip`):
 * `"预计 今天 18:15 刷新（3小时42分后重置）"`
 */
export function formatResetTooltip(
  raw: string | number | Date | null | undefined,
  nowMs = Date.now()
): string | null {
  const targetMs = parseTimestampMs(raw);
  if (targetMs == null) return null;

  const target = new Date(targetMs);
  const now = new Date(nowMs);
  const hm = `${pad2(target.getHours())}:${pad2(target.getMinutes())}`;
  const exact = isSameLocalDay(target, now)
    ? `今天 ${hm}`
    : `${pad2(target.getMonth() + 1)}-${pad2(target.getDate())} ${hm}`;

  const remaining = formatResetRemaining(targetMs, nowMs);
  if (remaining) {
    return `预计 ${exact} 刷新（${remaining}）`;
  }
  return `预计 ${exact} 刷新`;
}

/**
 * Format call timestamp in ms: `"05-12 14:22:08"` or `"—"`.
 */
export function formatCallTimestamp(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms) || ms <= 0) return '—';
  const d = new Date(ms);
  return `${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

/**
 * Format duration in seconds into concise Chinese text (`"3时42分"`, `"12分30秒"`, `"45秒"`).
 */
export function formatDurationSeconds(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return '—';
  const total = Math.floor(seconds);
  if (total < 60) return `${total}秒`;
  const d = Math.floor(total / 86_400);
  const h = Math.floor((total % 86_400) / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (d >= 1) return h > 0 ? `${d}天${h}时` : `${d}天`;
  if (h >= 1) return m > 0 ? `${h}时${m}分` : `${h}小时`;
  return s > 0 ? `${m}分${s}秒` : `${m}分钟`;
}

/**
 * Runway duration formatter (matches Swift `TokenUsageAnalytics.runwayDuration`).
 */
export function formatRunwayDuration(
  hours: number,
  isSustainable = false,
  horizonDays = 30
): string {
  if (isSustainable) return `可持续使用 (${horizonDays}天+)`;
  if (!Number.isFinite(hours) || hours < 0) return '—';
  const totalMinutes = Math.round(hours * 60);
  if (totalMinutes <= 0) return '已耗尽';
  if (totalMinutes < 60) return `${totalMinutes} 分钟`;
  const totalHours = Math.floor(totalMinutes / 60);
  const remMinutes = totalMinutes % 60;
  if (totalHours < 24) {
    return remMinutes > 0 ? `${totalHours} 小时 ${remMinutes} 分` : `${totalHours} 小时`;
  }
  const days = Math.floor(totalHours / 24);
  const remHours = totalHours % 24;
  return remHours > 0 ? `${days} 天 ${remHours} 小时` : `${days} 天`;
}

/**
 * Compact runway duration formatter (matches Swift `TokenUsageAnalytics.compactRunwayDuration`).
 */
export function formatCompactRunwayDuration(
  hours: number,
  isSustainable = false,
  horizonDays = 30
): string {
  if (isSustainable) return `${horizonDays}天+`;
  if (!Number.isFinite(hours) || hours < 0) return '—';
  const totalMinutes = Math.round(hours * 60);
  if (totalMinutes <= 0) return '已耗尽';
  if (totalMinutes < 60) return `${totalMinutes}分`;
  const totalHours = Math.floor(totalMinutes / 60);
  const remMinutes = totalMinutes % 60;
  if (totalHours < 24) {
    return remMinutes > 0 ? `${totalHours}h ${remMinutes}m` : `${totalHours}h`;
  }
  const days = Math.floor(totalHours / 24);
  const remHours = totalHours % 24;
  return remHours > 0 ? `${days}天${remHours}h` : `${days}天`;
}

/**
 * Relative time formatter in Simplified Chinese:
 * `"刚刚"`, `"3 分钟前"`, `"2 小时前"`, `"3 天前"`, `"1 个月前"`, or future `"5 分钟后"`.
 */
export function formatRelativeTime(
  input: string | number | Date | null | undefined,
  nowMs = Date.now()
): string {
  const ts = parseTimestampMs(input);
  if (ts == null) return '—';

  const diffSec = Math.round((nowMs - ts) / 1000);
  const absSec = Math.abs(diffSec);
  const suffix = diffSec >= 0 ? '前' : '后';

  if (absSec < 45) return diffSec >= 0 ? '刚刚' : '即将';
  const mins = Math.floor(absSec / 60);
  if (mins < 60) return `${Math.max(1, mins)} 分钟${suffix}`;
  const hours = Math.floor(absSec / 3600);
  if (hours < 24) return `${hours} 小时${suffix}`;
  const days = Math.floor(absSec / 86_400);
  if (days < 30) return `${days} 天${suffix}`;
  const months = Math.floor(days / 30);
  if (months < 12) return `${months} 个月${suffix}`;
  const years = Math.floor(days / 365);
  return `${years} 年${suffix}`;
}

// ---------------------------------------------------------------------------
// Credential & Email Masking
// ---------------------------------------------------------------------------

/**
 * Mask a refresh token for safe on-screen display.
 * Matches Swift `RefreshTokenExtractor.mask` character-for-character.
 */
export function maskRefreshToken(rawToken: string | null | undefined): string {
  const token = rawToken?.trim() ?? '';
  if (!token) return '';
  const chars = Array.from(token);
  const count = chars.length;
  if (count <= 4) return '••••';
  if (count <= 8) return `${chars.slice(0, 2).join('')}••••`;
  if (count <= 18) return `${chars.slice(0, 4).join('')}••••${chars.slice(-4).join('')}`;
  return `${chars.slice(0, 10).join('')}••••••${chars.slice(-6).join('')}`;
}

/**
 * Privacy-safe email masking (`alice@gmail.com` -> `al•••e@gmail.com`).
 */
export function maskEmail(email: string | null | undefined): string {
  const clean = email?.trim() ?? '';
  if (!clean) return '';
  const atIdx = clean.indexOf('@');
  if (atIdx <= 0) {
    return clean.length <= 2 ? '••' : `${clean.slice(0, 2)}•••`;
  }
  const local = Array.from(clean.slice(0, atIdx));
  const domain = clean.slice(atIdx);
  if (local.length <= 2) {
    return `${local[0]}••${domain}`;
  }
  if (local.length <= 4) {
    return `${local.slice(0, 1).join('')}•••${local.slice(-1).join('')}${domain}`;
  }
  return `${local.slice(0, 2).join('')}•••${local.slice(-1).join('')}${domain}`;
}
