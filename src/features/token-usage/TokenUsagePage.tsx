import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  ArrowDownRight,
  ArrowUpRight,
  BarChart3,
  Brain,
  CalendarClock,
  ChevronLeft,
  ChevronRight,
  Cpu,
  DollarSign,
  Flame,
  HardDrive,
  MessageSquare,
  RefreshCw,
  RotateCcw,
  Search,
  X,
  Zap,
} from 'lucide-react';
import { ipc } from '@/lib/ipc';
import { useAppStore } from '@/stores/appStore';
import type {
  ConversationSessionType,
  ModelDistributionRow,
  PaginatedTokenUsageReport,
  TokenSessionTypeFilter,
  TokenTimeRange,
  TokenUsageFilterState,
  TokenUsageQuery,
} from '@/types/ipc';
import {
  formatCallTimestamp,
  formatCompactK,
  formatCompactTokens,
  formatExactInt,
  formatPercent,
  formatUsd,
} from '@/lib/format';
import { SpinnerIcon } from '@/components/ui/Primitives';
import { PaidAccountRunwaySection } from './PaidAccountRunwaySection';
import { DailyTrendCanvas } from './DailyTrendCanvas';
import { HeatmapCanvas } from './HeatmapCanvas';
import { ConversationAuditModal } from './ConversationAuditModal';
import { QuotaForecastModal } from './QuotaForecastModal';

const TIME_RANGE_OPTIONS: readonly { value: TokenTimeRange; label: string }[] = [
  { value: 'today', label: '今天' },
  { value: 'all', label: '全部' },
  { value: '7d', label: '近 7 天' },
  { value: '30d', label: '近 30 天' },
  { value: '90d', label: '近 90 天' },
  { value: '365d', label: '近 365 天' },
];

const SESSION_TYPE_OPTIONS: readonly { value: TokenSessionTypeFilter; label: string }[] = [
  { value: 'all', label: '全部类型' },
  { value: 'main', label: '主会话' },
  { value: 'subagent', label: 'Subagent' },
  { value: 'other', label: '其他' },
];

const MODEL_PALETTE = [
  'var(--color-accent)',
  'var(--color-teal)',
  'var(--color-purple)',
  'var(--color-orange)',
  'var(--color-green)',
  'var(--color-pink)',
] as const;

const EXACT_MODEL_NAMES: Readonly<Record<string, string>> = {
  'gemini-4-neon': 'Gemini 4 Neon',
  'gemini-4-carbon': 'Gemini 4 Carbon',
  'gemini-4-hydrogen': 'Gemini 4 Hydrogen',
  'gemini-4-hydrogen-medium': 'Gemini 4 Hydrogen (Medium)',
  'gemini-4-hydrogen-high': 'Gemini 4 Hydrogen (High)',
  'gemini-4-hydrogen-xhigh': 'Gemini 4 Hydrogen (XHigh)',
  'gemini-3.8-flash': 'Gemini 3.8 Flash',
  'gemini-3.1-pro-low': 'Gemini 3.1 Pro (Low)',
  'gemini-3.1-pro-high': 'Gemini 3.1 Pro (High)',
  'gemini-3-pro-low': 'Gemini 3 Pro (Low)',
  'gemini-3-pro-high': 'Gemini 3 Pro (High)',
  'gemini-3-flash': 'Gemini 3 Flash',
  'claude-sonnet-4-5': 'Claude Sonnet 4.5',
  'claude-sonnet-4-6': 'Claude Sonnet 4.6',
  'claude-opus-4-5-thinking': 'Claude Opus 4.5 (Thinking)',
  'claude-opus-4-6': 'Claude Opus 4.6',
  'gpt-oss-120b-medium': 'GPT-OSS 120B (Medium)',
};

function getModelDisplayName(modelId: string): string {
  const clean = modelId.trim();
  if (!clean) return 'Unknown';
  const lower = clean.toLowerCase();
  if (lower === 'unknown') return 'Unknown';
  if (EXACT_MODEL_NAMES[lower]) return EXACT_MODEL_NAMES[lower];

  const tokens = lower.split(/[-_]+/).filter(Boolean);
  const out: string[] = [];
  let suffix: string | null = null;
  const suffixSet = new Set(['high', 'medium', 'low', 'xhigh', 'thinking']);

  tokens.forEach((tok, idx) => {
    if (idx === tokens.length - 1 && suffixSet.has(tok)) {
      suffix = tok === 'xhigh' ? 'XHigh' : tok[0].toUpperCase() + tok.slice(1);
    } else if (tok === 'gpt') {
      out.push('GPT');
    } else if (tok === 'oss') {
      out.push('OSS');
    } else if (tok === 'pro') {
      out.push('Pro');
    } else if (/^\d/.test(tok)) {
      out.push(tok.toUpperCase());
    } else {
      out.push(tok[0].toUpperCase() + tok.slice(1));
    }
  });

  const base = out.join(' ');
  if (suffix && base) return `${base} (${suffix})`;
  return base || clean;
}

function getProviderName(modelId: string): string {
  const m = modelId.trim().toLowerCase();
  if (!m || m === 'unknown') return 'Unknown';
  if (
    m.includes('gemini') ||
    m.includes('neon') ||
    m.includes('hydrogen') ||
    m.includes('carbon') ||
    m.includes('argon')
  ) {
    return 'Google / Gemini';
  }
  if (m.includes('claude')) return 'Anthropic / Claude';
  if (m.includes('gpt') || m.includes('o1') || m.includes('o3')) return 'OpenAI';
  return 'Other';
}

function getSessionTypeLabel(type: ConversationSessionType): string {
  switch (type) {
    case 'main':
      return '主会话';
    case 'subagent':
      return 'Subagent';
    case 'other':
      return '其他';
  }
}

const DEFAULT_FILTER: TokenUsageFilterState = {
  timeRange: 'today',
  sessionType: 'all',
  modelId: undefined,
  workspaceName: undefined,
  includeCache: true,
  searchText: '',
};

function isDefaultFilter(f: TokenUsageFilterState): boolean {
  return (
    f.timeRange === 'today' &&
    f.sessionType === 'all' &&
    !f.modelId &&
    !f.workspaceName &&
    f.includeCache &&
    f.searchText.trim().length === 0
  );
}

const EMPTY_REPORT: PaginatedTokenUsageReport = {
  revision: 0,
  totalTokens: 0,
  allExactTotalTokens: 0,
  inputTokens: 0,
  thinkingTokens: 0,
  outputTokens: 0,
  cacheReadTokens: 0,
  cacheWriteTokens: 0,
  cacheTokens: 0,
  nonCacheTokens: 0,
  estimatedOutputTokens: 0,
  conversationCount: 0,
  callCount: 0,
  avgTokensPerCall: 0,
  cacheHitRate: 0,
  totalCostUsd: 0,
  cacheSavingsUsd: 0,
  dailyTrend: [],
  heatmap365: [],
  heatmapStartDate: '—',
  heatmapEndDate: '—',
  sessionTypeRows: [],
  callsPage: { items: [], page: 1, pageSize: 20, totalItems: 0, totalPages: 1 },
  modelsPage: { items: [], page: 1, pageSize: 8, totalItems: 0, totalPages: 1 },
  workspacesPage: { items: [], page: 1, pageSize: 8, totalItems: 0, totalPages: 1 },
  conversationsPage: { items: [], page: 1, pageSize: 25, totalItems: 0, totalPages: 1 },
  availableModels: [],
  availableWorkspaces: [],
};

export function TokenUsagePage() {
  const tokenSnapshotSummary = useAppStore((s) => s.tokenSnapshotSummary);
  const defaultTokenReport = useAppStore((s) => s.defaultTokenReport);
  const paidRunwayEstimate = useAppStore((s) => s.paidRunwayEstimate);
  const runwayWindow = useAppStore((s) => s.runwayWindow);
  const rehydrateStatus = useAppStore((s) => s.rehydrateStatus);
  const isRefreshingTokenUsage = useAppStore((s) => s.isRefreshingTokenUsage);
  const refreshTokenUsage = useAppStore((s) => s.refreshTokenUsage);
  const setRunwayWindow = useAppStore((s) => s.setRunwayWindow);

  const [filter, setFilter] = useState<TokenUsageFilterState>(DEFAULT_FILTER);
  const [callsPage, setCallsPage] = useState(1);
  const [modelsPage, setModelsPage] = useState(1);
  const [workspacesPage, setWorkspacesPage] = useState(1);
  const [conversationsPage, setConversationsPage] = useState(1);

  const [report, setReport] = useState<PaginatedTokenUsageReport>(
    () => defaultTokenReport ?? EMPTY_REPORT,
  );
  const [topModelsCache, setTopModelsCache] = useState<ModelDistributionRow[]>(
    () => defaultTokenReport?.modelsPage.items.slice(0, 6) ?? [],
  );
  const [isQuerying, setIsQuerying] = useState(false);

  const [auditTarget, setAuditTarget] = useState<{ id: string; title: string } | null>(null);
  const [showForecastModal, setShowForecastModal] = useState(false);

  const prevFilterRef = useRef<TokenUsageFilterState>(DEFAULT_FILTER);
  const querySeqRef = useRef(0);

  // Trigger initial scan if bootstrap didn't populate a report yet
  useEffect(() => {
    if (!defaultTokenReport && !isRefreshingTokenUsage) {
      void refreshTokenUsage(false);
    }
  }, [defaultTokenReport, isRefreshingTokenUsage, refreshTokenUsage]);

  // Query backend report whenever filter, pagination, or underlying snapshot updates
  useEffect(() => {
    const prev = prevFilterRef.current;
    const isSearchOnlyChange =
      prev.searchText !== filter.searchText &&
      prev.timeRange === filter.timeRange &&
      prev.sessionType === filter.sessionType &&
      prev.modelId === filter.modelId &&
      prev.workspaceName === filter.workspaceName &&
      prev.includeCache === filter.includeCache;
    prevFilterRef.current = filter;

    const allFirstPage =
      callsPage === 1 && modelsPage === 1 && workspacesPage === 1 && conversationsPage === 1;

    if (isDefaultFilter(filter) && allFirstPage && defaultTokenReport) {
      setReport(defaultTokenReport);
      setTopModelsCache(defaultTokenReport.modelsPage.items.slice(0, 6));
      setIsQuerying(false);
      return;
    }

    const seq = ++querySeqRef.current;
    const query: TokenUsageQuery = {
      filter,
      callsPage,
      callsPageSize: 20,
      modelsPage,
      modelsPageSize: 8,
      workspacesPage,
      workspacesPageSize: 8,
      conversationsPage,
      conversationsPageSize: 25,
    };

    const run = () => {
      setIsQuerying(true);
      ipc
        .queryTokenUsageReport(query)
        .then((res) => {
          if (querySeqRef.current !== seq) return;
          setReport(res);
          if (res.modelsPage.page === 1) {
            setTopModelsCache(res.modelsPage.items.slice(0, 6));
          }
          setIsQuerying(false);
        })
        .catch(() => {
          if (querySeqRef.current === seq) {
            setIsQuerying(false);
          }
        });
    };

    if (isSearchOnlyChange) {
      const timer = window.setTimeout(run, 150);
      return () => window.clearTimeout(timer);
    }

    run();
    return undefined;
  }, [
    filter,
    callsPage,
    modelsPage,
    workspacesPage,
    conversationsPage,
    defaultTokenReport,
    tokenSnapshotSummary?.scannedAtMs,
  ]);

  const updateFilter = useCallback((patch: Partial<TokenUsageFilterState>) => {
    setFilter((prev) => ({ ...prev, ...patch }));
    setCallsPage(1);
    setModelsPage(1);
    setWorkspacesPage(1);
    setConversationsPage(1);
  }, []);

  const resetFilter = useCallback(() => {
    setFilter(DEFAULT_FILTER);
    setCallsPage(1);
    setModelsPage(1);
    setWorkspacesPage(1);
    setConversationsPage(1);
  }, []);

  const handleOpenAudit = useCallback((id: string, title: string) => {
    setAuditTarget({ id, title });
  }, []);

  const filterIsDefault = isDefaultFilter(filter);
  const timeRangeLabel =
    TIME_RANGE_OPTIONS.find((r) => r.value === filter.timeRange)?.label ?? filter.timeRange;

  const exactDenom = Math.max(1, report.allExactTotalTokens);

  const ratioTopModels = useMemo(() => {
    if (report.modelsPage.page === 1) {
      return report.modelsPage.items.slice(0, 6);
    }
    return topModelsCache;
  }, [report.modelsPage.page, report.modelsPage.items, topModelsCache]);

  const sessionRows = useMemo(() => {
    const order: ConversationSessionType[] = ['main', 'subagent', 'other'];
    const map = new Map(report.sessionTypeRows.map((r) => [r.sessionType, r]));
    return order.map(
      (st) =>
        map.get(st) ?? {
          sessionType: st,
          conversationCount: 0,
          callCount: 0,
          inputTokens: 0,
          thinkingTokens: 0,
          outputTokens: 0,
          cacheTokens: 0,
          totalTokens: 0,
          share: 0,
        },
    );
  }, [report.sessionTypeRows]);

  return (
    <div
      className="h-full w-full overflow-y-auto"
      style={{ backgroundColor: 'var(--token-bg-canvas)' }}
    >
      <div className="mx-auto flex w-full max-w-[1440px] flex-col px-6 pt-[18px] pb-8">
        {/* Module 1: Filter Toolbar & Data Source Meta */}
        <section className="flex flex-col gap-2.5 pb-[18px]">
          <div className="flex flex-wrap items-end gap-2">
            {/* Range Selector */}
            <FilterSelect
              label="时间范围"
              value={filter.timeRange}
              width="w-[108px]"
              onChange={(v) => updateFilter({ timeRange: v as TokenTimeRange })}
            >
              {TIME_RANGE_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </FilterSelect>

            {/* Session Type */}
            <FilterSelect
              label="会话类型"
              value={filter.sessionType}
              width="w-[110px]"
              onChange={(v) => updateFilter({ sessionType: v as TokenSessionTypeFilter })}
            >
              {SESSION_TYPE_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </FilterSelect>

            {/* Model Dropdown */}
            <FilterSelect
              label="模型"
              value={filter.modelId ?? ''}
              width="w-[158px]"
              onChange={(v) => updateFilter({ modelId: v || undefined })}
            >
              <option value="">全部模型</option>
              {report.availableModels.map((mid) => (
                <option key={mid} value={mid}>
                  {getModelDisplayName(mid)}
                </option>
              ))}
            </FilterSelect>

            {/* Workspace Dropdown */}
            <FilterSelect
              label="工作区"
              value={filter.workspaceName ?? ''}
              width="w-[158px]"
              onChange={(v) => updateFilter({ workspaceName: v || undefined })}
            >
              <option value="">全部工作区</option>
              {report.availableWorkspaces.map((ws) => (
                <option key={ws} value={ws}>
                  {ws}
                </option>
              ))}
            </FilterSelect>

            {/* Include Cache Switch */}
            <div className="flex flex-col gap-1">
              <span className="text-[10.5px] font-medium text-[var(--text-secondary)]">
                统计口径
              </span>
              <button
                type="button"
                role="switch"
                aria-checked={filter.includeCache}
                onClick={() => updateFilter({ includeCache: !filter.includeCache })}
                className="inline-flex h-[30px] items-center gap-2 rounded-[7px] border px-2.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors"
                style={{
                  backgroundColor: 'var(--token-bg-control)',
                  borderColor: filter.includeCache
                    ? 'color-mix(in srgb, var(--color-accent) 40%, transparent)'
                    : 'var(--token-border)',
                }}
              >
                <span className="whitespace-nowrap">包含缓存</span>
                <span
                  className="relative inline-flex h-[15px] w-[26px] items-center rounded-full transition-colors"
                  style={{
                    backgroundColor: filter.includeCache
                      ? 'var(--color-accent)'
                      : 'var(--bg-pill)',
                  }}
                >
                  <span
                    className="inline-block h-[11px] w-[11px] rounded-full bg-white shadow-xs transition-transform"
                    style={{
                      transform: filter.includeCache ? 'translateX(13px)' : 'translateX(2px)',
                    }}
                  />
                </span>
              </button>
            </div>

            {/* Search Input */}
            <div className="flex min-w-[200px] flex-1 flex-col gap-1">
              <span className="text-[10.5px] font-medium text-[var(--text-secondary)]">
                关键词搜索
              </span>
              <div
                className="flex h-[30px] items-center gap-1.5 rounded-[7px] border px-2.5"
                style={{
                  backgroundColor: 'var(--token-bg-control)',
                  borderColor: 'var(--token-border)',
                }}
              >
                <Search size={12} className="shrink-0 text-[var(--text-secondary)]" />
                <input
                  type="text"
                  value={filter.searchText}
                  onChange={(e) => updateFilter({ searchText: e.target.value })}
                  placeholder="搜索会话、工作区、模型、路径..."
                  className="w-full bg-transparent text-[12px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-tertiary)]"
                />
                {filter.searchText && (
                  <button
                    type="button"
                    onClick={() => updateFilter({ searchText: '' })}
                    aria-label="清空搜索"
                    className="text-[var(--text-tertiary)] hover:text-[var(--text-secondary)]"
                  >
                    <X size={12} />
                  </button>
                )}
              </div>
            </div>
          </div>

          {/* Action Buttons Row */}
          <div className="flex flex-wrap items-center justify-end gap-2">
            {isQuerying && (
              <span className="mr-auto inline-flex items-center gap-1.5 text-[11px] text-[var(--text-tertiary)]">
                <SpinnerIcon size={11} color="var(--color-accent)" />
                <span>聚合筛选中…</span>
              </span>
            )}

            <ToolbarActionButton
              title="配额预测与 Hook"
              icon={<CalendarClock size={12} />}
              badgeDot={Boolean(rehydrateStatus?.enabled)}
              onClick={() => setShowForecastModal(true)}
            />

            <ToolbarActionButton
              title={isRefreshingTokenUsage ? '刷新中…' : '刷新'}
              icon={
                isRefreshingTokenUsage ? (
                  <SpinnerIcon size={12} variant="refresh" color="var(--color-accent)" />
                ) : (
                  <RefreshCw size={12} />
                )
              }
              disabled={isRefreshingTokenUsage}
              onClick={() => void refreshTokenUsage(true)}
            />

            <ToolbarActionButton
              title="重置筛选"
              icon={<RotateCcw size={12} />}
              disabled={filterIsDefault}
              onClick={resetFilter}
            />
          </div>

          {/* Metadata Bar */}
          <div className="flex flex-col gap-1 pt-0.5">
            <div className="tabular-nums flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] text-[var(--text-secondary)]">
              <span>
                数据源：Antigravity Local DB ({tokenSnapshotSummary?.scannedRoots.length ?? 0}{' '}
                个目录)
              </span>
              <span className="text-[var(--text-tertiary)]">·</span>
              <span>时间范围：{timeRangeLabel}</span>
              <span className="text-[var(--text-tertiary)]">·</span>
              <span>
                扫描耗时：{tokenSnapshotSummary?.scanDurationMs ?? 0} ms · 共{' '}
                {tokenSnapshotSummary?.conversationCount ?? 0} 个会话 /{' '}
                {tokenSnapshotSummary?.callCount ?? 0} 次调用
              </span>
            </div>
            <p className="text-[11px] leading-relaxed text-[var(--text-tertiary)]">
              只读无锁扫描本地 Antigravity 会话库（steps.metadata / gen_metadata /
              transcript），严格按 128-bit message_id 去重并分离精确值与估算值。总 Token = 输入 +
              思考 + 输出
              {filter.includeCache ? ' + 缓存读/写' : '（当前已排除缓存）'}；主会话与 Subagent
              子代理按父子关系与 Swarm 标记自动归类。
            </p>
          </div>
        </section>

        <SectionDivider />

        {/* Module 2: Core KPI Overview */}
        <section className="flex flex-col gap-4 py-5">
          <div className="flex flex-wrap items-center justify-between gap-6">
            <div className="flex flex-col gap-1">
              <span className="text-[12px] font-medium text-[var(--text-secondary)]">
                {filter.includeCache ? '总 Token 用量' : '非缓存总 Token 用量'}
              </span>
              <div className="font-rounded tabular-nums text-[38px] leading-none font-bold tracking-tight text-[var(--text-primary)]">
                {formatCompactTokens(report.totalTokens)}
              </div>
              <span className="font-mono-code tabular-nums text-[12px] text-[var(--text-tertiary)]">
                {formatExactInt(report.totalTokens)} tokens
              </span>
            </div>

            <div className="flex w-full max-w-[260px] flex-col gap-1.5">
              <AuxStatRow
                icon={<MessageSquare size={12} />}
                label="会话数"
                value={formatExactInt(report.conversationCount)}
              />
              <AuxStatRow
                icon={<Zap size={12} />}
                label="调用数"
                value={formatExactInt(report.callCount)}
              />
              <AuxStatRow
                icon={<BarChart3 size={12} />}
                label="单次均值"
                value={formatCompactK(report.avgTokensPerCall)}
              />
              <AuxStatRow
                icon={<Cpu size={12} />}
                label="缓存命中率"
                value={formatPercent(report.cacheHitRate)}
              />
              <AuxStatRow
                icon={<Flame size={12} />}
                label="非缓存消耗"
                value={formatCompactTokens(report.nonCacheTokens)}
              />
              <AuxStatRow
                icon={<DollarSign size={12} />}
                label="预估费用"
                value={formatUsd(report.totalCostUsd)}
              />
            </div>
          </div>

          <div className="h-[1px] w-full opacity-75" style={{ backgroundColor: 'var(--token-border)' }} />

          {/* 4-Column Breakdown */}
          <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">
            <KpiBreakdownCol
              icon={<ArrowDownRight size={13} />}
              tint="var(--color-accent)"
              title="输入 Token"
              compactValue={formatCompactTokens(report.inputTokens)}
              exactValue={formatExactInt(report.inputTokens)}
              ratio={report.inputTokens / exactDenom}
            />
            <KpiBreakdownCol
              icon={<Brain size={13} />}
              tint="var(--color-purple)"
              title="思考 Token"
              compactValue={formatCompactTokens(report.thinkingTokens)}
              exactValue={formatExactInt(report.thinkingTokens)}
              ratio={report.thinkingTokens / exactDenom}
            />
            <KpiBreakdownCol
              icon={<ArrowUpRight size={13} />}
              tint="var(--color-green)"
              title="输出 Token"
              compactValue={formatCompactTokens(report.outputTokens)}
              exactValue={formatExactInt(report.outputTokens)}
              ratio={report.outputTokens / exactDenom}
            />
            <KpiBreakdownCol
              icon={<HardDrive size={13} />}
              tint="var(--color-teal)"
              title="缓存 Token"
              compactValue={formatCompactTokens(report.cacheTokens)}
              exactValue={formatExactInt(report.cacheTokens)}
              ratio={report.cacheTokens / exactDenom}
            />
          </div>
        </section>

        <SectionDivider />

        {/* Module 2.5: Paid Account Pool Runway */}
        <section className="py-[18px]">
          <PaidAccountRunwaySection
            estimate={paidRunwayEstimate}
            selectedWindow={runwayWindow}
            includeCache={filter.includeCache}
            isRefreshing={isRefreshingTokenUsage}
            onSelectWindow={(w) => void setRunwayWindow(w)}
            onOpenCalibration={() => setShowForecastModal(true)}
          />
        </section>

        <SectionDivider />

        {/* Module 3: Dual Horizontal Stacked Ratio Bars */}
        <section className="grid grid-cols-1 gap-7 py-[18px] lg:grid-cols-2">
          {/* Composition Ratio */}
          <div className="flex flex-col gap-2.5">
            <div className="flex items-center justify-between">
              <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">构成比例</h3>
              <span className="tabular-nums text-[11px] text-[var(--text-secondary)]">
                共 {formatCompactTokens(report.allExactTotalTokens)}
              </span>
            </div>

            <SegmentedRatioBar
              segments={[
                { value: report.inputTokens, color: 'var(--color-accent)' },
                { value: report.cacheTokens, color: 'var(--color-teal)' },
                { value: report.thinkingTokens, color: 'var(--color-purple)' },
                { value: report.outputTokens, color: 'var(--color-green)' },
              ]}
            />

            <div className="flex flex-wrap gap-x-4 gap-y-1.5">
              <LegendDotItem
                color="var(--color-accent)"
                label="输入 Token"
                value={formatCompactTokens(report.inputTokens)}
              />
              <LegendDotItem
                color="var(--color-teal)"
                label="缓存 Token"
                value={formatCompactTokens(report.cacheTokens)}
              />
              <LegendDotItem
                color="var(--color-purple)"
                label="思考 Token"
                value={formatCompactTokens(report.thinkingTokens)}
              />
              <LegendDotItem
                color="var(--color-green)"
                label="输出 Token"
                value={formatCompactTokens(report.outputTokens)}
              />
            </div>
          </div>

          {/* Model Distribution Top 6 */}
          <div className="flex flex-col gap-2.5">
            <div className="flex items-center justify-between">
              <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">模型分布</h3>
              <span className="tabular-nums text-[11px] text-[var(--text-secondary)]">
                {report.modelsPage.totalItems} 个模型
              </span>
            </div>

            <SegmentedRatioBar
              segments={ratioTopModels.map((row, idx) => ({
                value: row.totalTokens,
                color: MODEL_PALETTE[idx % MODEL_PALETTE.length],
              }))}
            />

            {ratioTopModels.length === 0 ? (
              <span className="text-[11.5px] text-[var(--text-tertiary)]">暂无模型调用记录</span>
            ) : (
              <div className="grid grid-cols-1 gap-x-3 gap-y-1.5 sm:grid-cols-2">
                {ratioTopModels.map((row, idx) => (
                  <LegendDotItem
                    key={row.modelId}
                    color={MODEL_PALETTE[idx % MODEL_PALETTE.length]}
                    label={row.displayName}
                    value={formatCompactTokens(row.totalTokens)}
                  />
                ))}
              </div>
            )}
          </div>
        </section>

        <SectionDivider />

        {/* Module 4: Daily Trend Area Chart */}
        <section className="py-5">
          <DailyTrendCanvas
            points={report.dailyTrend}
            includeCache={filter.includeCache}
            totalTokens={report.totalTokens}
            inputTokens={report.inputTokens}
            thinkingTokens={report.thinkingTokens}
            outputTokens={report.outputTokens}
            cacheTokens={report.cacheTokens}
            callCount={report.callCount}
            cacheHitRate={report.cacheHitRate}
          />
        </section>

        <SectionDivider />

        {/* Module 5: Call Audit 12-Column Paginated Table (20/page) */}
        <section className="flex flex-col gap-2.5 py-5">
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <div>
              <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">单次调用明细</h3>
              <p className="mt-0.5 text-[11px] text-[var(--text-tertiary)]">
                按时间倒序展示每轮模型请求的 Token 消耗与缓存命中详情；点击蓝色会话名可查看逐轮上下文审计。
              </p>
            </div>
            <span className="tabular-nums text-[11.5px] text-[var(--text-secondary)]">
              {formatExactInt(report.callsPage.totalItems)} 条记录
            </span>
          </div>

          {report.callsPage.items.length === 0 ? (
            <EmptyPlaceholder text="当前筛选条件下暂无单次调用记录" />
          ) : (
            <>
              <div className="overflow-x-auto">
                <table className="w-full min-w-[1140px] border-collapse text-left">
                  <thead>
                    <tr
                      className="border-b text-[11px] font-medium text-[var(--text-secondary)]"
                      style={{ borderColor: 'var(--token-border)' }}
                    >
                      <th className="w-[112px] px-1.5 py-2 font-medium">时间</th>
                      <th className="min-w-[160px] px-1.5 py-2 font-medium">会话</th>
                      <th className="w-[76px] px-1.5 py-2 font-medium">类型</th>
                      <th className="w-[175px] px-1.5 py-2 font-medium">模型 / 提供商</th>
                      <th className="w-[46px] px-1.5 py-2 text-right font-medium">步数</th>
                      <th className="w-[82px] px-1.5 py-2 text-right font-medium">输入 Token</th>
                      <th className="w-[78px] px-1.5 py-2 text-right font-medium">思考 Token</th>
                      <th className="w-[78px] px-1.5 py-2 text-right font-medium">输出 Token</th>
                      <th className="w-[88px] px-1.5 py-2 text-right font-medium">缓存读</th>
                      <th className="w-[68px] px-1.5 py-2 text-right font-medium">缓存写</th>
                      <th className="w-[74px] px-1.5 py-2 text-right font-medium">缓存命中率</th>
                      <th className="w-[92px] px-1.5 py-2 text-right font-medium">总计 Token</th>
                    </tr>
                  </thead>
                  <tbody>
                    {report.callsPage.items.map((call) => {
                      const nonCache =
                        call.exact.inputTokens +
                        call.exact.thinkingTokens +
                        call.exact.outputTokens;
                      const callTotal = filter.includeCache
                        ? nonCache + call.exact.cacheReadTokens + call.exact.cacheWriteTokens
                        : nonCache;
                      const hitDenom = call.exact.inputTokens + call.exact.cacheReadTokens;
                      const callHitRate =
                        hitDenom > 0 ? call.exact.cacheReadTokens / hitDenom : 0;

                      return (
                        <tr
                          key={call.id}
                          className="border-b text-[11.5px] transition-colors hover:bg-[var(--bg-hover)]"
                          style={{ borderColor: 'var(--border-hairline)' }}
                        >
                          <td className="font-mono-code tabular-nums px-1.5 py-2 whitespace-nowrap text-[var(--text-secondary)]">
                            {formatCallTimestamp(call.timestampMs)}
                          </td>
                          <td className="max-w-[240px] px-1.5 py-2">
                            <button
                              type="button"
                              onClick={() =>
                                handleOpenAudit(call.conversationId, call.conversationTitle)
                              }
                              title={call.conversationTitle}
                              className="block max-w-full truncate text-left font-medium text-[var(--color-accent)] hover:underline"
                            >
                              {call.conversationTitle || call.conversationId}
                            </button>
                          </td>
                          <td className="px-1.5 py-2 whitespace-nowrap text-[11px] text-[var(--text-secondary)]">
                            {getSessionTypeLabel(call.sessionType)}
                          </td>
                          <td className="px-1.5 py-2">
                            <div className="truncate font-medium text-[var(--text-primary)]">
                              {getModelDisplayName(call.modelId)}
                            </div>
                            <div className="truncate text-[10px] text-[var(--text-tertiary)]">
                              {getProviderName(call.modelId)}
                            </div>
                          </td>
                          <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-secondary)]">
                            {call.stepIndex}
                          </td>
                          <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                            {formatExactInt(call.exact.inputTokens)}
                          </td>
                          <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                            {formatExactInt(call.exact.thinkingTokens)}
                          </td>
                          <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                            {formatExactInt(call.exact.outputTokens)}
                          </td>
                          <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                            {formatExactInt(call.exact.cacheReadTokens)}
                          </td>
                          <td
                            className={`tabular-nums px-1.5 py-2 text-right ${
                              call.exact.cacheWriteTokens === 0
                                ? 'text-[var(--text-secondary)]'
                                : 'text-[var(--text-primary)]'
                            }`}
                          >
                            {formatExactInt(call.exact.cacheWriteTokens)}
                          </td>
                          <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                            {formatPercent(callHitRate, true)}
                          </td>
                          <td className="tabular-nums px-1.5 py-2 text-right font-semibold text-[var(--text-primary)]">
                            {formatExactInt(callTotal)}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>

              <PaginationBar
                currentPage={report.callsPage.page}
                totalPages={report.callsPage.totalPages}
                onPrev={() => setCallsPage((p) => Math.max(1, p - 1))}
                onNext={() =>
                  setCallsPage((p) => Math.min(report.callsPage.totalPages, p + 1))
                }
              />
            </>
          )}
        </section>

        <SectionDivider />

        {/* Module 6: 365-Day Activity Heatmap */}
        <section className="py-5">
          <HeatmapCanvas
            cells={report.heatmap365}
            startDate={report.heatmapStartDate}
            endDate={report.heatmapEndDate}
          />
        </section>

        <SectionDivider />

        {/* Module 7: Dual Cross-Filterable Paginated Tables (8/page) */}
        <section className="grid grid-cols-1 gap-6 py-5 xl:grid-cols-2">
          {/* Left: Model Breakdown */}
          <div className="flex min-w-0 flex-col gap-2.5">
            <div className="flex items-center justify-between gap-2">
              <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
                模型分布 ({report.modelsPage.totalItems})
              </h3>
              {filter.modelId && (
                <button
                  type="button"
                  onClick={() => updateFilter({ modelId: undefined })}
                  className="text-[11px] font-medium text-[var(--color-accent)] hover:underline"
                >
                  清除模型筛选
                </button>
              )}
            </div>

            {report.modelsPage.items.length === 0 ? (
              <EmptyPlaceholder text="暂无模型统计" />
            ) : (
              <>
                <div className="overflow-x-auto">
                  <table className="w-full min-w-[580px] border-collapse text-left">
                    <thead>
                      <tr
                        className="border-b text-[11px] font-medium text-[var(--text-secondary)]"
                        style={{ borderColor: 'var(--token-border)' }}
                      >
                        <th className="min-w-[160px] px-1.5 py-2 font-medium">模型</th>
                        <th className="w-[50px] px-1.5 py-2 text-right font-medium">调用</th>
                        <th className="w-[72px] px-1.5 py-2 text-right font-medium">Input</th>
                        <th className="w-[70px] px-1.5 py-2 text-right font-medium">Thinking</th>
                        <th className="w-[70px] px-1.5 py-2 text-right font-medium">Output</th>
                        <th className="w-[74px] px-1.5 py-2 text-right font-medium">Cache</th>
                        <th className="w-[78px] px-1.5 py-2 text-right font-medium">总计</th>
                      </tr>
                    </thead>
                    <tbody>
                      {report.modelsPage.items.map((row) => {
                        const selected = filter.modelId === row.modelId;
                        return (
                          <tr
                            key={row.modelId}
                            onClick={() =>
                              updateFilter({ modelId: selected ? undefined : row.modelId })
                            }
                            className="cursor-pointer border-b text-[11.5px] transition-colors hover:bg-[var(--bg-hover)]"
                            style={{
                              borderColor: 'var(--border-hairline)',
                              backgroundColor: selected
                                ? 'color-mix(in srgb, var(--color-accent) 10%, transparent)'
                                : undefined,
                            }}
                          >
                            <td className="max-w-[190px] px-1.5 py-2">
                              <div className="truncate text-[12px] font-semibold text-[var(--text-primary)]">
                                {row.displayName}
                              </div>
                              <div className="truncate text-[10px] text-[var(--text-tertiary)]">
                                {row.providerName}
                              </div>
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-secondary)]">
                              {formatExactInt(row.callCount)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.inputTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.thinkingTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.outputTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.cacheTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right font-semibold text-[var(--text-primary)]">
                              {formatCompactTokens(row.totalTokens)}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>

                {report.modelsPage.totalPages > 1 && (
                  <PaginationBar
                    currentPage={report.modelsPage.page}
                    totalPages={report.modelsPage.totalPages}
                    onPrev={() => setModelsPage((p) => Math.max(1, p - 1))}
                    onNext={() =>
                      setModelsPage((p) => Math.min(report.modelsPage.totalPages, p + 1))
                    }
                  />
                )}
              </>
            )}
          </div>

          {/* Right: Workspace Breakdown */}
          <div className="flex min-w-0 flex-col gap-2.5">
            <div className="flex items-center justify-between gap-2">
              <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
                按工作区分布 ({report.workspacesPage.totalItems})
              </h3>
              {filter.workspaceName && (
                <button
                  type="button"
                  onClick={() => updateFilter({ workspaceName: undefined })}
                  className="text-[11px] font-medium text-[var(--color-accent)] hover:underline"
                >
                  清除工作区筛选
                </button>
              )}
            </div>

            {report.workspacesPage.items.length === 0 ? (
              <EmptyPlaceholder text="暂无工作区统计" />
            ) : (
              <>
                <div className="overflow-x-auto">
                  <table className="w-full min-w-[620px] border-collapse text-left">
                    <thead>
                      <tr
                        className="border-b text-[11px] font-medium text-[var(--text-secondary)]"
                        style={{ borderColor: 'var(--token-border)' }}
                      >
                        <th className="min-w-[175px] px-1.5 py-2 font-medium">工作区</th>
                        <th className="w-[44px] px-1.5 py-2 text-right font-medium">会话</th>
                        <th className="w-[50px] px-1.5 py-2 text-right font-medium">调用</th>
                        <th className="w-[72px] px-1.5 py-2 text-right font-medium">Input</th>
                        <th className="w-[70px] px-1.5 py-2 text-right font-medium">Thinking</th>
                        <th className="w-[70px] px-1.5 py-2 text-right font-medium">Output</th>
                        <th className="w-[74px] px-1.5 py-2 text-right font-medium">Cache</th>
                        <th className="w-[78px] px-1.5 py-2 text-right font-medium">总计</th>
                      </tr>
                    </thead>
                    <tbody>
                      {report.workspacesPage.items.map((row) => {
                        const selected = filter.workspaceName === row.workspaceName;
                        return (
                          <tr
                            key={`${row.workspaceName}-${row.workspacePath}`}
                            onClick={() =>
                              updateFilter({
                                workspaceName: selected ? undefined : row.workspaceName,
                              })
                            }
                            className="cursor-pointer border-b text-[11.5px] transition-colors hover:bg-[var(--bg-hover)]"
                            style={{
                              borderColor: 'var(--border-hairline)',
                              backgroundColor: selected
                                ? 'color-mix(in srgb, var(--color-accent) 10%, transparent)'
                                : undefined,
                            }}
                          >
                            <td className="max-w-[200px] px-1.5 py-2">
                              <div className="truncate text-[12px] font-semibold text-[var(--text-primary)]">
                                {row.workspaceName}
                              </div>
                              <div
                                className="truncate text-[10px] text-[var(--text-tertiary)]"
                                title={row.workspacePath}
                              >
                                {row.workspacePath || '—'}
                              </div>
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-secondary)]">
                              {row.conversationCount}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-secondary)]">
                              {formatExactInt(row.callCount)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.inputTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.thinkingTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.outputTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right text-[var(--text-primary)]">
                              {formatCompactTokens(row.cacheTokens)}
                            </td>
                            <td className="tabular-nums px-1.5 py-2 text-right font-semibold text-[var(--text-primary)]">
                              {formatCompactTokens(row.totalTokens)}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>

                {report.workspacesPage.totalPages > 1 && (
                  <PaginationBar
                    currentPage={report.workspacesPage.page}
                    totalPages={report.workspacesPage.totalPages}
                    onPrev={() => setWorkspacesPage((p) => Math.max(1, p - 1))}
                    onNext={() =>
                      setWorkspacesPage((p) => Math.min(report.workspacesPage.totalPages, p + 1))
                    }
                  />
                )}
              </>
            )}
          </div>
        </section>

        <SectionDivider />

        {/* Module 8: Session Type Distribution Table (Fixed 3 rows) */}
        <section className="flex flex-col gap-2.5 py-5">
          <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
            按会话类型分布（主会话 / Subagent 子代理）
          </h3>

          <div className="overflow-x-auto">
            <table className="w-full min-w-[720px] border-collapse text-left">
              <thead>
                <tr
                  className="border-b text-[11px] font-medium text-[var(--text-secondary)]"
                  style={{ borderColor: 'var(--token-border)' }}
                >
                  <th className="w-[150px] px-1.5 py-2 font-medium">会话类型</th>
                  <th className="px-1.5 py-2 text-right font-medium">会话</th>
                  <th className="px-1.5 py-2 text-right font-medium">调用</th>
                  <th className="px-1.5 py-2 text-right font-medium">Input</th>
                  <th className="px-1.5 py-2 text-right font-medium">Thinking</th>
                  <th className="px-1.5 py-2 text-right font-medium">Output</th>
                  <th className="px-1.5 py-2 text-right font-medium">Cache</th>
                  <th className="px-1.5 py-2 text-right font-medium">总计</th>
                  <th className="w-[72px] px-1.5 py-2 text-right font-medium">%</th>
                </tr>
              </thead>
              <tbody>
                {sessionRows.map((row) => (
                  <tr
                    key={row.sessionType}
                    className="border-b text-[11.5px]"
                    style={{ borderColor: 'var(--border-hairline)' }}
                  >
                    <td className="px-1.5 py-2">
                      <SessionTypeBadge type={row.sessionType} />
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.conversationCount === 0
                          ? 'text-[var(--text-secondary)]'
                          : 'text-[var(--text-primary)]'
                      }`}
                    >
                      {row.conversationCount}
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.callCount === 0
                          ? 'text-[var(--text-secondary)]'
                          : 'text-[var(--text-primary)]'
                      }`}
                    >
                      {formatExactInt(row.callCount)}
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.inputTokens === 0
                          ? 'text-[var(--text-secondary)]'
                          : 'text-[var(--text-primary)]'
                      }`}
                    >
                      {formatCompactTokens(row.inputTokens)}
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.thinkingTokens === 0
                          ? 'text-[var(--text-secondary)]'
                          : 'text-[var(--text-primary)]'
                      }`}
                    >
                      {formatCompactTokens(row.thinkingTokens)}
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.outputTokens === 0
                          ? 'text-[var(--text-secondary)]'
                          : 'text-[var(--text-primary)]'
                      }`}
                    >
                      {formatCompactTokens(row.outputTokens)}
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.cacheTokens === 0
                          ? 'text-[var(--text-secondary)]'
                          : 'text-[var(--text-primary)]'
                      }`}
                    >
                      {formatCompactTokens(row.cacheTokens)}
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.totalTokens > 0
                          ? 'font-semibold text-[var(--text-primary)]'
                          : 'text-[var(--text-secondary)]'
                      }`}
                    >
                      {formatCompactTokens(row.totalTokens)}
                    </td>
                    <td
                      className={`tabular-nums px-1.5 py-2 text-right ${
                        row.share === 0
                          ? 'text-[var(--text-secondary)]'
                          : 'text-[var(--text-primary)]'
                      }`}
                    >
                      {formatPercent(row.share)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>

        <SectionDivider />

        {/* Module 9: Conversations Paginated Table (25/page) */}
        <section className="flex flex-col gap-2.5 pt-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
              按会话明细 ({report.conversationsPage.totalItems})
            </h3>
            <span className="text-[11px] text-[var(--text-tertiary)]">
              点击任意会话查看逐轮上下文与工具审计
            </span>
          </div>

          {report.conversationsPage.items.length === 0 ? (
            <EmptyPlaceholder text="当前筛选条件下暂无会话" />
          ) : (
            <>
              <div className="overflow-x-auto">
                <table className="w-full min-w-[880px] border-collapse text-left">
                  <thead>
                    <tr
                      className="border-b text-[11px] font-medium text-[var(--text-secondary)]"
                      style={{ borderColor: 'var(--token-border)' }}
                    >
                      <th className="min-w-[220px] px-1.5 py-2 font-medium">会话</th>
                      <th className="w-[116px] px-1.5 py-2 font-medium">会话类型</th>
                      <th className="w-[160px] px-1.5 py-2 font-medium">模型</th>
                      <th className="w-[54px] px-1.5 py-2 text-right font-medium">调用</th>
                      <th className="w-[80px] px-1.5 py-2 text-right font-medium">Input</th>
                      <th className="w-[74px] px-1.5 py-2 text-right font-medium">Thinking</th>
                      <th className="w-[74px] px-1.5 py-2 text-right font-medium">Output</th>
                      <th className="w-[84px] px-1.5 py-2 text-right font-medium">Cache</th>
                      <th className="w-[88px] px-1.5 py-2 text-right font-medium">总计</th>
                    </tr>
                  </thead>
                  <tbody>
                    {report.conversationsPage.items.map((row) => (
                      <tr
                        key={row.id}
                        onClick={() => handleOpenAudit(row.id, row.title)}
                        className="cursor-pointer border-b text-[11.5px] transition-colors hover:bg-[var(--bg-hover)]"
                        style={{ borderColor: 'var(--border-hairline)' }}
                      >
                        <td className="max-w-[320px] px-1.5 py-2.5">
                          <div className="truncate text-[12.5px] font-semibold text-[var(--text-primary)]">
                            {row.title || row.id}
                          </div>
                          <div className="tabular-nums mt-0.5 flex items-center gap-1.5 text-[10.5px] text-[var(--text-tertiary)]">
                            <span>{formatCallTimestamp(row.lastModifiedMs)}</span>
                            <span>·</span>
                            <span className="truncate">{row.workspaceName || '—'}</span>
                          </div>
                        </td>
                        <td className="px-1.5 py-2.5">
                          <div className="inline-flex items-center gap-1">
                            <SessionTypeBadge type={row.sessionType} />
                            {row.isEmptyCalls && (
                              <span
                                className="rounded-full px-1.5 py-[1.5px] text-[9.5px] font-semibold leading-none"
                                style={{
                                  color: 'var(--color-orange)',
                                  backgroundColor:
                                    'color-mix(in srgb, var(--color-orange) 16%, transparent)',
                                }}
                              >
                                空
                              </span>
                            )}
                          </div>
                        </td>
                        <td className="max-w-[160px] truncate px-1.5 py-2.5 text-[11.5px] text-[var(--text-secondary)]">
                          {row.primaryModelDisplayName || getModelDisplayName(row.primaryModelId)}
                        </td>
                        <td
                          className={`tabular-nums px-1.5 py-2.5 text-right ${
                            row.callCount === 0
                              ? 'text-[var(--text-secondary)]'
                              : 'text-[var(--text-primary)]'
                          }`}
                        >
                          {formatExactInt(row.callCount)}
                        </td>
                        <td
                          className={`tabular-nums px-1.5 py-2.5 text-right ${
                            row.inputTokens === 0
                              ? 'text-[var(--text-secondary)]'
                              : 'text-[var(--text-primary)]'
                          }`}
                        >
                          {formatCompactTokens(row.inputTokens)}
                        </td>
                        <td
                          className={`tabular-nums px-1.5 py-2.5 text-right ${
                            row.thinkingTokens === 0
                              ? 'text-[var(--text-secondary)]'
                              : 'text-[var(--text-primary)]'
                          }`}
                        >
                          {formatCompactTokens(row.thinkingTokens)}
                        </td>
                        <td
                          className={`tabular-nums px-1.5 py-2.5 text-right ${
                            row.outputTokens === 0
                              ? 'text-[var(--text-secondary)]'
                              : 'text-[var(--text-primary)]'
                          }`}
                        >
                          {formatCompactTokens(row.outputTokens)}
                        </td>
                        <td
                          className={`tabular-nums px-1.5 py-2.5 text-right ${
                            row.cacheTokens === 0
                              ? 'text-[var(--text-secondary)]'
                              : 'text-[var(--text-primary)]'
                          }`}
                        >
                          {formatCompactTokens(row.cacheTokens)}
                        </td>
                        <td
                          className={`tabular-nums px-1.5 py-2.5 text-right ${
                            row.totalTokens > 0
                              ? 'font-semibold text-[var(--text-primary)]'
                              : 'text-[var(--text-secondary)]'
                          }`}
                        >
                          {formatCompactTokens(row.totalTokens)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>

              {report.conversationsPage.totalPages > 1 && (
                <PaginationBar
                  currentPage={report.conversationsPage.page}
                  totalPages={report.conversationsPage.totalPages}
                  onPrev={() => setConversationsPage((p) => Math.max(1, p - 1))}
                  onNext={() =>
                    setConversationsPage((p) =>
                      Math.min(report.conversationsPage.totalPages, p + 1),
                    )
                  }
                />
              )}
            </>
          )}
        </section>
      </div>

      {/* 2 Modals */}
      <ConversationAuditModal
        open={auditTarget !== null}
        conversationId={auditTarget?.id ?? null}
        conversationTitle={auditTarget?.title ?? ''}
        onClose={() => setAuditTarget(null)}
      />

      <QuotaForecastModal
        open={showForecastModal}
        onClose={() => setShowForecastModal(false)}
      />
    </div>
  );
}

// ============================================================================
// Local Presentation Primitives
// ============================================================================

function SectionDivider() {
  return <div className="h-[1px] w-full" style={{ backgroundColor: 'var(--token-border)' }} />;
}

function FilterSelect({
  label,
  value,
  width,
  onChange,
  children,
}: {
  label: string;
  value: string;
  width: string;
  onChange: (value: string) => void;
  children: React.ReactNode;
}) {
  return (
    <label className="flex flex-col gap-1">
      <span className="text-[10.5px] font-medium text-[var(--text-secondary)]">{label}</span>
      <select
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className={`h-[30px] rounded-[7px] border px-2 text-[12px] font-medium text-[var(--text-primary)] outline-none focus:border-[var(--color-accent)] ${width}`}
        style={{
          backgroundColor: 'var(--token-bg-control)',
          borderColor: 'var(--token-border)',
        }}
      >
        {children}
      </select>
    </label>
  );
}

function ToolbarActionButton({
  title,
  icon,
  badgeDot = false,
  disabled = false,
  onClick,
}: {
  title: string;
  icon: React.ReactNode;
  badgeDot?: boolean;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="inline-flex h-[28px] items-center gap-1.5 rounded-[7px] border px-2.5 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:cursor-not-allowed disabled:opacity-45"
      style={{
        backgroundColor: 'var(--token-bg-control)',
        borderColor: 'var(--token-border)',
      }}
    >
      <span className="inline-flex shrink-0 items-center">{icon}</span>
      <span>{title}</span>
      {badgeDot && (
        <span
          className="h-1.5 w-1.5 rounded-full"
          style={{ backgroundColor: 'var(--color-green)' }}
        />
      )}
    </button>
  );
}

function AuxStatRow({
  icon,
  label,
  value,
}: {
  icon: React.ReactNode;
  label: string;
  value: string;
}) {
  return (
    <div className="flex items-center gap-2 text-[12px]">
      <span className="inline-flex w-3.5 shrink-0 items-center justify-center text-[var(--text-tertiary)]">
        {icon}
      </span>
      <span className="text-[var(--text-secondary)]">{label}</span>
      <span className="tabular-nums ml-auto text-[12.5px] font-semibold text-[var(--text-primary)]">
        {value}
      </span>
    </div>
  );
}

function KpiBreakdownCol({
  icon,
  tint,
  title,
  compactValue,
  exactValue,
  ratio,
}: {
  icon: React.ReactNode;
  tint: string;
  title: string;
  compactValue: string;
  exactValue: string;
  ratio: number;
}) {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-1.5">
        <span className="inline-flex items-center" style={{ color: tint }}>
          {icon}
        </span>
        <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">{title}</span>
      </div>
      <div className="font-rounded tabular-nums text-[20px] leading-snug font-bold text-[var(--text-primary)]">
        {compactValue}
      </div>
      <div className="flex items-center gap-1.5 text-[10.5px]">
        <span className="font-mono-code tabular-nums truncate text-[var(--text-tertiary)]">
          {exactValue}
        </span>
        <span className="text-[var(--text-tertiary)]">·</span>
        <span className="tabular-nums font-medium text-[var(--text-secondary)]">
          {formatPercent(ratio)}
        </span>
      </div>
    </div>
  );
}

function SegmentedRatioBar({ segments }: { segments: { value: number; color: string }[] }) {
  const nonZero = segments.filter((s) => s.value > 0);
  const total = nonZero.reduce((acc, s) => acc + s.value, 0);

  return (
    <div
      className="flex h-[7px] w-full gap-[1.5px] overflow-hidden rounded-[3.5px]"
      style={{ backgroundColor: 'var(--bg-pill)' }}
    >
      {total > 0 &&
        nonZero.map((seg, idx) => (
          <div
            key={idx}
            className="h-full rounded-[3px] transition-all duration-300"
            style={{
              width: `${(seg.value / total) * 100}%`,
              minWidth: '3px',
              backgroundColor: seg.color,
            }}
          />
        ))}
    </div>
  );
}

function LegendDotItem({
  color,
  label,
  value,
}: {
  color: string;
  label: string;
  value: string;
}) {
  return (
    <div className="flex min-w-0 items-center gap-1.5 text-[11.5px]">
      <span className="h-[6.5px] w-[6.5px] shrink-0 rounded-full" style={{ backgroundColor: color }} />
      <span className="truncate text-[var(--text-secondary)]" title={label}>
        {label}
      </span>
      <span className="tabular-nums shrink-0 font-semibold text-[var(--text-primary)]">
        {value}
      </span>
    </div>
  );
}

function SessionTypeBadge({ type }: { type: ConversationSessionType }) {
  const style =
    type === 'main'
      ? {
          color: 'var(--text-primary)',
          backgroundColor: 'var(--bg-pill)',
        }
      : type === 'subagent'
        ? {
            color: 'var(--color-teal)',
            backgroundColor: 'color-mix(in srgb, var(--color-teal) 16%, transparent)',
          }
        : {
            color: 'var(--text-secondary)',
            backgroundColor: 'var(--bg-hover)',
          };

  return (
    <span
      className="inline-flex rounded-[5px] px-1.5 py-[2.5px] text-[10.5px] leading-none font-semibold"
      style={style}
    >
      {getSessionTypeLabel(type)}
    </span>
  );
}

function EmptyPlaceholder({ text }: { text: string }) {
  return (
    <div
      className="flex min-h-[68px] items-center justify-center rounded-[8px] text-[12px] text-[var(--text-tertiary)]"
      style={{
        backgroundColor: 'color-mix(in srgb, var(--token-bg-control) 50%, transparent)',
      }}
    >
      {text}
    </div>
  );
}

function PaginationBar({
  currentPage,
  totalPages,
  onPrev,
  onNext,
}: {
  currentPage: number;
  totalPages: number;
  onPrev: () => void;
  onNext: () => void;
}) {
  const safePage = Math.max(1, Math.min(currentPage, Math.max(1, totalPages)));
  return (
    <div className="flex items-center justify-between pt-1">
      <span className="tabular-nums text-[11.5px] text-[var(--text-secondary)]">
        第 {safePage} / {Math.max(1, totalPages)} 页
      </span>
      <div className="flex items-center gap-1.5">
        <button
          type="button"
          disabled={safePage <= 1}
          onClick={onPrev}
          aria-label="上一页"
          className="inline-flex h-6 w-[26px] items-center justify-center rounded-[6px] border text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:cursor-not-allowed disabled:opacity-40"
          style={{
            backgroundColor: 'var(--token-bg-control)',
            borderColor: 'var(--token-border)',
          }}
        >
          <ChevronLeft size={12} />
        </button>
        <button
          type="button"
          disabled={safePage >= totalPages}
          onClick={onNext}
          aria-label="下一页"
          className="inline-flex h-6 w-[26px] items-center justify-center rounded-[6px] border text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:cursor-not-allowed disabled:opacity-40"
          style={{
            backgroundColor: 'var(--token-bg-control)',
            borderColor: 'var(--token-border)',
          }}
        >
          <ChevronRight size={12} />
        </button>
      </div>
    </div>
  );
}
