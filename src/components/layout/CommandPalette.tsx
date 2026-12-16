import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import {
  Activity,
  Gauge,
  KeyRound,
  PlusCircle,
  RefreshCw,
  Repeat2,
  Search,
  Settings,
  ShieldCheck,
  Sparkles,
  UserCircle2,
  Users,
} from 'lucide-react';
import { useAppStore, type NavSection } from '@/stores/appStore';
import { getQuotaColorVar, normalizeTier } from '@/lib/format';
import { KeyCap } from '@/components/ui/Primitives';
import { TierBadge } from '@/components/ui/TierBadge';
import {
  formatDisplayEmail,
  getOverallQuotaPercent,
  pickRecommendedAccount,
  projectEffectiveQuota,
} from '@/features/accounts/AccountEntryCard';

interface PaletteItem {
  id: string;
  icon: ReactNode;
  iconColorVar: string;
  title: string;
  subtitle?: string;
  trailing?: string;
  tierRaw?: string | null;
  percent?: number | null;
  group: '账号' | '操作' | '页面';
  keywords: string;
  run: () => void;
}

const ENDPOINT_HOST_LABEL: Record<string, string> = {
  daily_cloudcode: 'daily-cloudcode-pa.googleapis.com',
  prod_cloudcode: 'cloudcode-pa.googleapis.com',
  generativelanguage: 'generativelanguage.googleapis.com',
};

export function CommandPalette() {
  const open = useAppStore((s) => s.showCommandPalette);
  const setOpen = useAppStore((s) => s.setShowCommandPalette);
  const accounts = useAppStore((s) => s.accounts);
  const currentAccountId = useAppStore((s) => s.currentAccountId);
  const config = useAppStore((s) => s.config);
  const speedTestConfig = useAppStore((s) => s.speedTestConfig);
  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const setShowSettings = useAppStore((s) => s.setShowSettings);
  const openAddAccountModal = useAppStore((s) => s.openAddAccountModal);
  const openRtExtractorModal = useAppStore((s) => s.openRtExtractorModal);
  const requestQuickSwitch = useAppStore((s) => s.requestQuickSwitch);
  const switchToRecommended = useAppStore((s) => s.switchToRecommended);
  const refreshAllQuotas = useAppStore((s) => s.refreshAllQuotas);
  const startSpeedTest = useAppStore((s) => s.startSpeedTest);
  const updateConfig = useAppStore((s) => s.updateConfig);
  const showToast = useAppStore((s) => s.showToast);

  const [query, setQuery] = useState('');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  const privacyMode = config?.privacyMode ?? false;

  const allItems = useMemo<PaletteItem[]>(() => {
    const items: PaletteItem[] = [];

    // 1. 账号 (current account first, rest sorted by overall quota desc)
    const sortedAccounts = [...accounts].sort((a, b) => {
      if (a.id === currentAccountId) return -1;
      if (b.id === currentAccountId) return 1;
      return (getOverallQuotaPercent(b) ?? -1) - (getOverallQuotaPercent(a) ?? -1);
    });

    for (const acc of sortedAccounts) {
      const isCurrent = acc.id === currentAccountId;
      const effQuota = projectEffectiveQuota(acc.quota);
      const tierRaw = effQuota?.subscription_tier ?? acc.quota?.subscription_tier;
      const tier = normalizeTier(tierRaw);
      const percent = getOverallQuotaPercent(acc);

      items.push({
        id: `acc-${acc.id}`,
        icon: <UserCircle2 size={15} strokeWidth={2} />,
        iconColorVar: 'var(--color-accent)',
        title: formatDisplayEmail(acc.email, privacyMode),
        subtitle: isCurrent ? '当前账号' : acc.name?.trim() || '切换到此账号',
        tierRaw: tier.label !== '—' ? tierRaw : null,
        percent,
        group: '账号',
        keywords: [acc.email, acc.name ?? '', tier.label, ...acc.tags].join(' '),
        run: () => {
          if (isCurrent) {
            showToast('已是当前账号', 'info');
          } else if (acc.pending_oauth) {
            showToast('该账号尚未完成授权', 'warning');
          } else {
            requestQuickSwitch(acc);
          }
        },
      });
    }

    // 2. 操作
    const recommended = pickRecommendedAccount(accounts, currentAccountId);
    const autoSwitchEnabled = config?.autoSwitch.enabled ?? false;

    items.push(
      {
        id: 'act-recommend',
        icon: <Sparkles size={15} strokeWidth={2} />,
        iconColorVar: 'var(--color-green)',
        title: '切换到推荐账号',
        subtitle: recommended
          ? formatDisplayEmail(recommended.email, privacyMode)
          : '暂无推荐',
        trailing: '⇧⌘S',
        group: '操作',
        keywords: 'recommend switch 推荐 智能 切号',
        run: () => void switchToRecommended(),
      },
      {
        id: 'act-refresh',
        icon: <RefreshCw size={15} strokeWidth={2} />,
        iconColorVar: 'var(--color-accent)',
        title: '刷新全部配额',
        trailing: '⌘R',
        group: '操作',
        keywords: 'refresh quota 刷新 配额',
        run: () => void refreshAllQuotas(),
      },
      {
        id: 'act-speedtest',
        icon: <Gauge size={15} strokeWidth={2} />,
        iconColorVar: 'var(--color-teal)',
        title: '开始 Gemini 模型服务测速',
        subtitle: ENDPOINT_HOST_LABEL[speedTestConfig.endpoint] ?? speedTestConfig.endpoint,
        group: '操作',
        keywords: 'speed test latency upload gemini 测速 延迟 上行',
        run: () => {
          setSelectedSection('speedTest');
          void startSpeedTest();
        },
      },
      {
        id: 'act-add',
        icon: <PlusCircle size={15} strokeWidth={2} />,
        iconColorVar: 'var(--color-accent)',
        title: '添加账号…',
        trailing: '⌘N',
        group: '操作',
        keywords: 'add oauth import 添加 导入 授权',
        run: () => {
          setSelectedSection('accounts');
          openAddAccountModal();
        },
      },
      {
        id: 'act-extract-rt',
        icon: <KeyRound size={15} strokeWidth={2} />,
        iconColorVar: 'var(--color-purple)',
        title: '提取全部账号 Refresh Token (RT)…',
        subtitle: '查看、复制或导出每个账号的 RT',
        group: '操作',
        keywords: 'rt refresh token extract copy export 提取 刷新令牌',
        run: () => {
          setSelectedSection('accounts');
          openRtExtractorModal(null);
        },
      },
      {
        id: 'act-autoswitch',
        icon: <Repeat2 size={15} strokeWidth={2} />,
        iconColorVar: 'var(--color-accent)',
        title: autoSwitchEnabled ? '关闭自动切号' : '开启自动切号',
        group: '操作',
        keywords: 'auto switch 自动切号',
        run: () => {
          if (!config) return;
          void updateConfig({
            autoSwitch: { ...config.autoSwitch, enabled: !config.autoSwitch.enabled },
          });
          showToast(autoSwitchEnabled ? '已关闭自动切号' : '已开启自动切号', 'success');
        },
      },
      {
        id: 'act-settings',
        icon: <Settings size={15} strokeWidth={2} />,
        iconColorVar: 'var(--text-secondary)',
        title: '打开设置',
        trailing: '⌘,',
        group: '操作',
        keywords: 'settings preferences 设置 偏好 快捷',
        run: () => setShowSettings(true),
      },
    );

    // 3. 页面
    const navItems: Array<{
      sec: NavSection;
      title: string;
      trailing: string;
      icon: ReactNode;
      keywords: string;
    }> = [
      {
        sec: 'accounts',
        title: '前往 账号总览',
        trailing: '⌘1',
        icon: <Users size={15} strokeWidth={2} />,
        keywords: 'accounts 账号 总览',
      },
      {
        sec: 'tokenUsage',
        title: '前往 Token 用量',
        trailing: '⌘2',
        icon: <Activity size={15} strokeWidth={2} />,
        keywords: 'token usage analytics runway 用量 续航 统计',
      },
      {
        sec: 'speedTest',
        title: '前往 模型测速',
        trailing: '⌘3',
        icon: <Gauge size={15} strokeWidth={2} />,
        keywords: 'speedtest gemini latency 测速',
      },
      {
        sec: 'mfaVault',
        title: '前往 2FA 保险库',
        trailing: '⌘4',
        icon: <ShieldCheck size={15} strokeWidth={2} />,
        keywords: 'mfa 2fa totp vault 验证码 保险库',
      },
    ];

    for (const nav of navItems) {
      items.push({
        id: `nav-${nav.sec}`,
        icon: nav.icon,
        iconColorVar: 'var(--color-accent)',
        title: nav.title,
        trailing: nav.trailing,
        group: '页面',
        keywords: nav.keywords,
        run: () => setSelectedSection(nav.sec),
      });
    }

    return items;
  }, [
    accounts,
    currentAccountId,
    config,
    privacyMode,
    speedTestConfig.endpoint,
    setSelectedSection,
    setShowSettings,
    openAddAccountModal,
    openRtExtractorModal,
    requestQuickSwitch,
    switchToRecommended,
    refreshAllQuotas,
    startSpeedTest,
    updateConfig,
    showToast,
  ]);

  const results = useMemo(() => {
    const trimmed = query.trim().toLowerCase();
    if (!trimmed) return allItems;
    const tokens = trimmed.split(/\s+/).filter(Boolean);
    return allItems.filter((item) => {
      const hay = `${item.title} ${item.subtitle ?? ''} ${item.keywords}`.toLowerCase();
      return tokens.every((tok) => hay.includes(tok));
    });
  }, [allItems, query]);

  const grouped = useMemo(() => {
    const groups: Array<{ key: PaletteItem['group']; items: PaletteItem[] }> = [];
    for (const item of results) {
      let existing = groups.find((g) => g.key === item.group);
      if (!existing) {
        existing = { key: item.group, items: [] };
        groups.push(existing);
      }
      existing.items.push(item);
    }
    return groups;
  }, [results]);

  // Reset on open
  useEffect(() => {
    if (!open) return;
    setQuery('');
    setSelectedId(allItems[0]?.id ?? null);
    const raf = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(raf);
  }, [open]);

  // Keep valid selection when filter changes
  useEffect(() => {
    if (!open) return;
    if (!results.some((r) => r.id === selectedId)) {
      setSelectedId(results[0]?.id ?? null);
    }
  }, [open, results, selectedId]);

  // Scroll selected item into view
  useEffect(() => {
    if (!open || !selectedId || !listRef.current) return;
    const el = listRef.current.querySelector<HTMLElement>(
      `[data-palette-id="${CSS.escape(selectedId)}"]`,
    );
    el?.scrollIntoView({ block: 'nearest' });
  }, [open, selectedId]);

  const runSelected = () => {
    const item = results.find((r) => r.id === selectedId) ?? results[0];
    if (!item) return;
    setOpen(false);
    window.setTimeout(() => item.run(), 0);
  };

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
      } else if (e.key === 'ArrowDown') {
        e.preventDefault();
        if (results.length === 0) return;
        const idx = results.findIndex((r) => r.id === selectedId);
        const next = results[(idx + 1 + results.length) % results.length];
        if (next) setSelectedId(next.id);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        if (results.length === 0) return;
        const idx = results.findIndex((r) => r.id === selectedId);
        const prev = results[(idx <= 0 ? results.length - 1 : idx - 1)];
        if (prev) setSelectedId(prev.id);
      } else if (e.key === 'Enter') {
        e.preventDefault();
        runSelected();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  });

  if (!open || typeof document === 'undefined') return null;

  return createPortal(
    <div
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) setOpen(false);
      }}
      className="fixed inset-0 z-50 flex items-start justify-center pt-[86px]"
      style={{
        backgroundColor: 'rgba(0, 0, 0, 0.28)',
        backdropFilter: 'blur(3px)',
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="命令面板"
        className="flex w-[600px] max-w-[92vw] flex-col overflow-hidden rounded-[16px] border"
        style={{
          backgroundColor: 'color-mix(in srgb, var(--bg-card) 94%, transparent)',
          borderColor: 'color-mix(in srgb, var(--text-primary) 12%, transparent)',
          backdropFilter: 'blur(24px)',
          boxShadow: '0 24px 64px rgba(0, 0, 0, 0.3), 0 4px 16px rgba(0, 0, 0, 0.14)',
        }}
      >
        {/* Search Input Row */}
        <div className="flex items-center gap-2.5 px-4 py-3.5">
          <Search size={17} style={{ color: 'var(--text-secondary)' }} className="shrink-0" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索账号、页面或操作…"
            className="min-w-0 flex-1 bg-transparent text-[16px] outline-none placeholder:text-[var(--text-tertiary)]"
            style={{ color: 'var(--text-primary)' }}
          />
          <KeyCap>esc</KeyCap>
        </div>

        <div className="h-px" style={{ backgroundColor: 'var(--border-hairline)' }} />

        {/* Results */}
        {results.length === 0 ? (
          <div
            className="flex h-[120px] items-center justify-center text-[13px]"
            style={{ color: 'var(--text-secondary)' }}
          >
            没有匹配的结果
          </div>
        ) : (
          <div
            ref={listRef}
            className="max-h-[380px] overflow-y-auto overscroll-contain p-2"
          >
            {grouped.map((g) => (
              <div key={g.key} className="mb-1 last:mb-0">
                <div
                  className="px-2.5 pt-2 pb-1 text-[11px] font-semibold"
                  style={{ color: 'var(--text-tertiary)' }}
                >
                  {g.key}
                </div>
                <div className="flex flex-col gap-0.5">
                  {g.items.map((item) => {
                    const selected = selectedId === item.id;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        data-palette-id={item.id}
                        onMouseEnter={() => setSelectedId(item.id)}
                        onClick={() => {
                          setSelectedId(item.id);
                          setOpen(false);
                          window.setTimeout(() => item.run(), 0);
                        }}
                        className="flex w-full items-center gap-2.5 rounded-[9px] px-2.5 py-1.5 text-left transition-colors"
                        style={{
                          backgroundColor: selected ? 'var(--color-accent)' : 'transparent',
                          color: selected ? '#ffffff' : 'var(--text-primary)',
                        }}
                      >
                        <span
                          className="inline-flex h-[28px] w-[28px] shrink-0 items-center justify-center rounded-[7px]"
                          style={{
                            color: selected ? '#ffffff' : item.iconColorVar,
                            backgroundColor: selected
                              ? 'rgba(255, 255, 255, 0.2)'
                              : `color-mix(in srgb, ${item.iconColorVar} 14%, transparent)`,
                          }}
                        >
                          {item.icon}
                        </span>

                        <div className="min-w-0 flex-1">
                          <div className="truncate text-[13.5px] font-medium">{item.title}</div>
                          {item.subtitle && (
                            <div
                              className="truncate text-[11.5px]"
                              style={{
                                color: selected
                                  ? 'rgba(255, 255, 255, 0.8)'
                                  : 'var(--text-secondary)',
                              }}
                            >
                              {item.subtitle}
                            </div>
                          )}
                        </div>

                        {item.tierRaw && (
                          <div className="shrink-0">
                            {selected ? (
                              <span className="rounded-full bg-white/22 px-1.5 py-0.5 text-[10px] font-bold text-white">
                                {normalizeTier(item.tierRaw).label}
                              </span>
                            ) : (
                              <TierBadge tier={item.tierRaw} size="xs" />
                            )}
                          </div>
                        )}

                        {item.percent != null && (
                          <span
                            className="tabular-nums w-[38px] shrink-0 text-right text-[12px] font-semibold"
                            style={{
                              color: selected ? '#ffffff' : getQuotaColorVar(item.percent),
                            }}
                          >
                            {item.percent}%
                          </span>
                        )}

                        {item.trailing && (
                          <span
                            className="font-rounded shrink-0 text-[11px]"
                            style={{
                              color: selected
                                ? 'rgba(255, 255, 255, 0.82)'
                                : 'var(--text-secondary)',
                            }}
                          >
                            {item.trailing}
                          </span>
                        )}
                      </button>
                    );
                  })}
                </div>
              </div>
            ))}
          </div>
        )}

        <div className="h-px" style={{ backgroundColor: 'var(--border-hairline)' }} />

        {/* Footer Hints */}
        <div
          className="flex items-center gap-3.5 px-3.5 py-2 text-[11.5px]"
          style={{ color: 'var(--text-tertiary)' }}
        >
          <span className="inline-flex items-center gap-1">
            <KeyCap>↑↓</KeyCap> 选择
          </span>
          <span className="inline-flex items-center gap-1">
            <KeyCap>↵</KeyCap> 执行
          </span>
          <span className="inline-flex items-center gap-1">
            <KeyCap>esc</KeyCap> 关闭
          </span>
          <span className="tabular-nums ml-auto">{results.length} 项</span>
        </div>
      </div>
    </div>,
    document.body,
  );
}
