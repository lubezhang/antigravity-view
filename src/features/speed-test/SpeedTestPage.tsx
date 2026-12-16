import { useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  ArrowDownCircle,
  ArrowDownRight,
  ArrowUpCircle,
  ArrowUpRight,
  CheckCircle2,
  Circle,
  Copy,
  Crown,
  Disc,
  Equal,
  Gauge,
  History,
  Layers,
  Lightbulb,
  Play,
  RefreshCw,
  Shield,
  Square,
  Tag,
  Trash2,
  XCircle,
  XOctagon,
  Zap,
} from 'lucide-react';
import { ipc } from '@/lib/ipc';
import { useAppStore } from '@/stores/appStore';
import type {
  EnvironmentGateResult,
  ExitIPStatus,
  GeminiSpeedTestEndpoint,
  GeminiSpeedTestReport,
  SpeedProbeMetrics,
  SpeedTestGrade,
  SpeedTestNetworkMode,
  SpeedTestProgressSnapshot,
  SpeedTestRoundResult,
  SpeedTestStage,
} from '@/types/ipc';
import { GeminiSparkleIcon } from '@/components/icons/BrandIcons';
import { SegmentedControl, SpinnerIcon, StatusDot } from '@/components/ui/Primitives';
import { StatusPill, type PillTone } from '@/components/ui/TierBadge';
import { StageLatencyChart } from './StageLatencyChart';
import { IdleKeepAliveCard } from './IdleKeepAliveCard';

interface EndpointMeta {
  value: GeminiSpeedTestEndpoint;
  displayName: string;
  host: string;
  description: string;
}

const ENDPOINTS: readonly EndpointMeta[] = [
  {
    value: 'daily_cloudcode',
    displayName: 'Antigravity 主力 (daily)',
    host: 'daily-cloudcode-pa.googleapis.com',
    description: 'Antigravity Desktop / IDE 默认推理与安全审核域名',
  },
  {
    value: 'prod_cloudcode',
    displayName: 'Cloud Code 正式 (prod)',
    host: 'cloudcode-pa.googleapis.com',
    description: 'GCP ToS 企业/正式项目主力推理域名',
  },
  {
    value: 'generativelanguage',
    displayName: 'Gemini API 官方',
    host: 'generativelanguage.googleapis.com',
    description: 'Google AI Studio / Gemini SDK 直连推理域名',
  },
];

const NETWORK_MODE_OPTIONS: readonly { value: SpeedTestNetworkMode; label: string }[] = [
  { value: 'direct', label: '直连' },
  { value: 'system_proxy', label: '系统代理' },
  { value: 'custom_proxy', label: '自定义代理' },
];

const VISIBLE_STAGES: readonly { stage: SpeedTestStage; label: string }[] = [
  { stage: 'environmentGate', label: 'IP 门禁' },
  { stage: 'coldHandshake', label: '冷握手' },
  { stage: 'warmUpload150KB', label: '150KB' },
  { stage: 'warmUpload500KB', label: '500KB' },
  { stage: 'warmUpload1500KB', label: '1.5MB' },
  { stage: 'concurrencyBurst', label: '4路并发' },
  { stage: 'downlinkCheck', label: '下行验证' },
];

function getEndpointMeta(ep: GeminiSpeedTestEndpoint): EndpointMeta {
  return ENDPOINTS.find((e) => e.value === ep) ?? ENDPOINTS[0];
}

function getGradeMeta(grade: SpeedTestGrade): {
  title: string;
  color: string;
  gradient: string;
} {
  switch (grade) {
    case 'S':
      return {
        title: '极速流畅',
        color: 'var(--color-green)',
        gradient: 'linear-gradient(135deg, #34C759 0%, #24A148 100%)',
      };
    case 'A':
      return {
        title: '良好可用',
        color: 'var(--color-accent)',
        gradient: 'linear-gradient(135deg, #007AFF 0%, #0055D4 100%)',
      };
    case 'B':
      return {
        title: '轻度偏慢',
        color: 'var(--color-orange)',
        gradient: 'linear-gradient(135deg, #FF9F0A 0%, #E07A00 100%)',
      };
    case 'C':
      return {
        title: '明显卡顿',
        color: 'var(--color-orange)',
        gradient: 'linear-gradient(135deg, #FF8C00 0%, #CC5500 100%)',
      };
    case 'F':
      return {
        title: '未达红线',
        color: 'var(--color-red)',
        gradient: 'linear-gradient(135deg, #FF3B30 0%, #C71F16 100%)',
      };
  }
}

function getExitIpMeta(status: ExitIPStatus): {
  label: string;
  isHardFailure: boolean;
  tone: PillTone;
} {
  switch (status) {
    case 'pass':
      return { label: '单栈零漂移', isHardFailure: false, tone: 'green' };
    case 'warningDualStack':
      return { label: '检测到双栈 IPv6', isHardFailure: false, tone: 'orange' };
    case 'failDrift':
      return { label: '出口 IP 漂移', isHardFailure: true, tone: 'red' };
    case 'failDualStackLeak':
      return { label: '双栈泄漏', isHardFailure: true, tone: 'red' };
    case 'failUnreachable':
      return { label: '出口探测失败', isHardFailure: true, tone: 'red' };
  }
}

function formatHistoryTimestamp(unixSec: number): string {
  const ms = unixSec < 1_000_000_000_000 ? unixSec * 1000 : unixSec;
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function formatSecOrMs(sec: number): string {
  if (sec >= 1) return `${sec.toFixed(2)}s`;
  return `${Math.round(sec * 1000)}ms`;
}

async function copyText(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // fallback below
    }
  }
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

export function SpeedTestPage() {
  const config = useAppStore((s) => s.speedTestConfig);
  const history = useAppStore((s) => s.speedTestHistory);
  const currentReport = useAppStore((s) => s.currentSpeedTestReport);
  const progress = useAppStore((s) => s.speedTestProgress);
  const isRunning = useAppStore((s) => s.isRunningSpeedTest);
  const detectedSystemProxy = useAppStore((s) => s.detectedSystemProxy);

  const setSpeedTestConfig = useAppStore((s) => s.setSpeedTestConfig);
  const setCurrentSpeedTestReport = useAppStore((s) => s.setCurrentSpeedTestReport);
  const startSpeedTest = useAppStore((s) => s.startSpeedTest);
  const cancelSpeedTest = useAppStore((s) => s.cancelSpeedTest);
  const refreshSystemProxy = useAppStore((s) => s.refreshSystemProxy);
  const deleteSpeedTestReport = useAppStore((s) => s.deleteSpeedTestReport);
  const clearSpeedTestHistory = useAppStore((s) => s.clearSpeedTestHistory);
  const showToast = useAppStore((s) => s.showToast);

  const [historySortMode, setHistorySortMode] = useState<'time' | 'score'>('time');
  const [refreshingProxy, setRefreshingProxy] = useState(false);

  useEffect(() => {
    void refreshSystemProxy();
  }, [refreshSystemProxy]);

  const activeReport = currentReport ?? history[0] ?? null;

  const previousComparableReport = useMemo(() => {
    if (!activeReport) return null;
    const sameEndpoint = history.find(
      (r) =>
        r.id !== activeReport.id &&
        r.config.endpoint === activeReport.config.endpoint &&
        r.createdAt < activeReport.createdAt,
    );
    return sameEndpoint ?? history.find((r) => r.id !== activeReport.id) ?? null;
  }, [activeReport, history]);

  const bestHistoryId = useMemo(() => {
    let best: GeminiSpeedTestReport | null = null;
    for (const item of history) {
      if (item.redLineViolations.length > 0) continue;
      if (!best || item.finalScore < best.finalScore) {
        best = item;
      }
    }
    return best?.id ?? null;
  }, [history]);

  const sortedHistory = useMemo(() => {
    if (historySortMode === 'time') return history;
    return [...history].sort((a, b) => {
      const aPass = a.redLineViolations.length === 0;
      const bPass = b.redLineViolations.length === 0;
      if (aPass !== bPass) return aPass ? -1 : 1;
      return a.finalScore - b.finalScore;
    });
  }, [history, historySortMode]);

  const endpointMeta = getEndpointMeta(config.endpoint);

  const handleRefreshProxy = async () => {
    if (refreshingProxy) return;
    setRefreshingProxy(true);
    try {
      await refreshSystemProxy();
    } finally {
      setRefreshingProxy(false);
    }
  };

  const handleCopyMarkdown = async (report: GeminiSpeedTestReport) => {
    try {
      const md = await ipc.formatSpeedTestMarkdown(report.id);
      const ok = await copyText(md);
      if (ok) {
        showToast('已复制 Markdown 测速报告到剪贴板', 'success');
      } else {
        showToast('写入剪贴板失败', 'error');
      }
    } catch (err) {
      showToast(`生成测速报告失败：${String(err)}`, 'error');
    }
  };

  const networkCaption =
    config.networkMode === 'direct'
      ? '将绕过系统代理直连目标域名'
      : detectedSystemProxy
        ? `已检测到系统代理：${detectedSystemProxy}`
        : '未检测到系统代理（将直连）';

  return (
    <div
      className="h-full w-full overflow-y-auto"
      style={{ backgroundColor: 'var(--bg-canvas)' }}
    >
      <div className="mx-auto flex w-full max-w-[1360px] flex-col gap-5 px-6 py-5">
        {/* Page Header */}
        <header className="flex flex-wrap items-start justify-between gap-4">
          <div className="min-w-0 space-y-1">
            <h1 className="font-rounded text-[22px] leading-tight font-bold text-[var(--text-primary)]">
              Gemini 模型测速
            </h1>
            <p className="text-[12.5px] text-[var(--text-secondary)]">
              面向 Coding Agent 流量特征：大上下文上行、HTTP/2 长连接复用、多智能体并发与出口零漂移
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2.5">
            {/* Endpoint Selector */}
            <div
              className="relative inline-flex h-[32px] items-center gap-1.5 rounded-[8px] border px-2.5"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
              }}
              title={endpointMeta.description}
            >
              <GeminiSparkleIcon size={11} color="var(--color-accent)" />
              <select
                value={config.endpoint}
                disabled={isRunning}
                onChange={(e) =>
                  setSpeedTestConfig({ endpoint: e.target.value as GeminiSpeedTestEndpoint })
                }
                className="cursor-pointer bg-transparent pr-1 text-[12px] font-medium text-[var(--text-primary)] outline-none disabled:cursor-not-allowed disabled:opacity-50"
              >
                {ENDPOINTS.map((ep) => (
                  <option key={ep.value} value={ep.value}>
                    {ep.displayName} — {ep.host}
                  </option>
                ))}
              </select>
            </div>

            {isRunning ? (
              <button
                type="button"
                onClick={() => void cancelSpeedTest()}
                className="inline-flex h-[32px] items-center gap-1.5 rounded-[8px] px-3.5 text-[12.5px] font-semibold text-white shadow-xs transition-opacity hover:opacity-90"
                style={{ backgroundColor: 'var(--color-red)' }}
              >
                <Square size={12} fill="currentColor" />
                <span>停止测速</span>
              </button>
            ) : (
              <button
                type="button"
                onClick={() => void startSpeedTest()}
                className="inline-flex h-[32px] items-center gap-1.5 rounded-[8px] px-3.5 text-[12.5px] font-semibold text-white shadow-xs transition-opacity hover:opacity-90"
                style={{ backgroundColor: 'var(--color-accent)' }}
              >
                <Play size={12} fill="currentColor" />
                <span>开始测速</span>
              </button>
            )}
          </div>
        </header>

        {/* Config Card */}
        <section
          className="flex flex-col gap-3 rounded-[var(--radius-card)] border p-3.5"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          {/* Row 1: Network Mode + Proxy Status / Input + Route Label */}
          <div className="flex flex-wrap items-center gap-3">
            <div className="flex items-center gap-2">
              <span className="text-[12px] font-medium whitespace-nowrap text-[var(--text-secondary)]">
                网络模式
              </span>
              <SegmentedControl
                options={NETWORK_MODE_OPTIONS.map((o) => ({ ...o, disabled: isRunning }))}
                value={config.networkMode}
                onChange={(mode) => setSpeedTestConfig({ networkMode: mode })}
                size="sm"
                ariaLabel="测速网络模式"
              />
            </div>

            {config.networkMode === 'custom_proxy' ? (
              <input
                type="text"
                disabled={isRunning}
                value={config.customProxyURL}
                onChange={(e) => setSpeedTestConfig({ customProxyURL: e.target.value })}
                placeholder="代理地址，如 http://127.0.0.1:7897 或 socks5://127.0.0.1:7897"
                className="h-[28px] min-w-[240px] max-w-[340px] flex-1 rounded-[7px] border px-2.5 text-[12px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-tertiary)] focus:border-[var(--color-accent)] disabled:opacity-50"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                }}
              />
            ) : (
              <div
                className="inline-flex h-[28px] items-center gap-2 rounded-[7px] px-2.5 text-[12px] text-[var(--text-secondary)]"
                style={{ backgroundColor: 'var(--bg-well)' }}
              >
                <StatusDot
                  tone={
                    config.networkMode === 'direct'
                      ? 'orange'
                      : detectedSystemProxy
                        ? 'green'
                        : 'gray'
                  }
                  size={7}
                />
                <span className="max-w-[320px] truncate">{networkCaption}</span>
                {config.networkMode === 'system_proxy' && (
                  <button
                    type="button"
                    disabled={refreshingProxy}
                    onClick={() => void handleRefreshProxy()}
                    title="重新检测系统代理"
                    className="inline-flex h-5 w-5 items-center justify-center rounded hover:bg-[var(--bg-hover)] text-[var(--text-secondary)]"
                  >
                    {refreshingProxy ? (
                      <SpinnerIcon size={11} variant="refresh" />
                    ) : (
                      <RefreshCw size={11} />
                    )}
                  </button>
                )}
              </div>
            )}

            <div className="ml-auto flex h-[28px] w-[220px] items-center gap-1.5 rounded-[7px] border px-2.5" style={{ backgroundColor: 'var(--bg-well)', borderColor: 'var(--border-hairline)' }}>
              <Tag size={11.5} className="shrink-0 text-[var(--text-secondary)]" />
              <input
                type="text"
                disabled={isRunning}
                value={config.routeLabel}
                onChange={(e) => setSpeedTestConfig({ routeLabel: e.target.value })}
                placeholder="线路/节点备注（如 日本[CM]）"
                className="w-full bg-transparent text-[12px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-tertiary)] disabled:opacity-50"
              />
            </div>
          </div>

          <div className="h-[1px] w-full" style={{ backgroundColor: 'var(--border-hairline)' }} />

          {/* Row 2: Expected Exit IP + Checkboxes + Target Host */}
          <div className="flex flex-wrap items-center gap-3.5">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-[12px] font-medium text-[var(--text-secondary)]">
                预期固定出口 IP
              </span>
              <input
                type="text"
                disabled={isRunning}
                value={config.expectedExitIP}
                onChange={(e) => setSpeedTestConfig({ expectedExitIP: e.target.value })}
                placeholder="留空仅校验不漂移"
                className="font-mono-code h-[26px] w-[158px] rounded-[6px] border px-2 text-[12px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-tertiary)] focus:border-[var(--color-accent)] disabled:opacity-50"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                }}
              />

              {activeReport?.environment.primaryExitIP &&
                config.expectedExitIP !== activeReport.environment.primaryExitIP && (
                  <button
                    type="button"
                    disabled={isRunning}
                    onClick={() => {
                      const ip = activeReport.environment.primaryExitIP ?? '';
                      setSpeedTestConfig({ expectedExitIP: ip });
                      showToast(`已锁定预期固定出口 IP：${ip}`, 'success');
                    }}
                    className="text-[11.5px] font-medium text-[var(--color-accent)] hover:underline disabled:opacity-50"
                  >
                    锁定当前 {activeReport.environment.primaryExitIP}
                  </button>
                )}
            </div>

            <label
              className="inline-flex cursor-pointer items-center gap-1.5 text-[12px] text-[var(--text-primary)] select-none"
              title="连续测 2 轮并叠加方差惩罚 mean(r1, r2) + 0.5×|r1 - r2|，识别抖动线路"
            >
              <input
                type="checkbox"
                disabled={isRunning}
                checked={config.stabilityDoubleRound}
                onChange={(e) =>
                  setSpeedTestConfig({ stabilityDoubleRound: e.target.checked })
                }
                className="h-3.5 w-3.5 accent-[var(--color-accent)]"
              />
              <span>双轮稳定性校验</span>
            </label>

            <label className="inline-flex cursor-pointer items-center gap-1.5 text-[12px] text-[var(--text-primary)] select-none">
              <input
                type="checkbox"
                disabled={isRunning}
                checked={config.includeDownlinkCheck}
                onChange={(e) =>
                  setSpeedTestConfig({ includeDownlinkCheck: e.target.checked })
                }
                className="h-3.5 w-3.5 accent-[var(--color-accent)]"
              />
              <span>包含 512KB 下行检查</span>
            </label>

            <span className="font-mono-code ml-auto truncate text-[11px] text-[var(--text-tertiary)]">
              目标：{endpointMeta.host}
            </span>
          </div>
        </section>

        {/* Live Progress Card */}
        {isRunning && progress && <LiveProgressCard progress={progress} />}

        {/* Report Section or Empty State */}
        {activeReport ? (
          <>
            <HeroSummaryCard
              report={activeReport}
              previousReport={previousComparableReport}
              onCopyMarkdown={() => void handleCopyMarkdown(activeReport)}
            />
            <BentoMetricsGrid report={activeReport} />
            <StageLatencyChart report={activeReport} />
          </>
        ) : !isRunning ? (
          <div
            className="flex flex-col items-center justify-center gap-3 rounded-[var(--radius-card)] border px-6 py-12 text-center"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <Gauge size={32} className="text-[var(--text-tertiary)]" />
            <div className="text-[15px] font-semibold text-[var(--text-primary)]">
              尚未运行 Gemini 模型测速
            </div>
            <p className="max-w-[540px] text-[12.5px] leading-relaxed text-[var(--text-secondary)]">
              标准测速全程零配额消耗（~12 秒）：自动校验出口 IP 零漂移，并在同一条 HTTP/2
              长连接上实测 150KB / 500KB / 1.5MB 大上下文上行与 4 路并发尾延迟。
            </p>
            <button
              type="button"
              onClick={() => void startSpeedTest()}
              className="mt-1 inline-flex items-center gap-1.5 rounded-[8px] px-4 py-2 text-[12.5px] font-semibold text-white transition-opacity hover:opacity-90"
              style={{ backgroundColor: 'var(--color-accent)' }}
            >
              <Play size={12} fill="currentColor" />
              <span>立即开始测速</span>
            </button>
          </div>
        ) : null}

        {/* Layer 3: Idle Keep-Alive Card */}
        <IdleKeepAliveCard />

        {/* History Comparison Table (up to 20 rows) */}
        {history.length > 0 && (
          <section
            className="flex flex-col gap-3 rounded-[var(--radius-card)] border p-[15px]"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <History size={14} className="text-[var(--text-secondary)]" />
                <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                  历史测速与线路对比（最近 {history.length} 次）
                </h3>
              </div>

              <div className="flex items-center gap-3">
                <SegmentedControl
                  options={[
                    { value: 'time', label: '按时间' },
                    { value: 'score', label: '按综合分择优' },
                  ]}
                  value={historySortMode}
                  onChange={setHistorySortMode}
                  size="sm"
                  ariaLabel="历史测速排序"
                />
                <button
                  type="button"
                  onClick={() => void clearSpeedTestHistory()}
                  className="text-[12px] font-medium hover:underline"
                  style={{ color: 'var(--color-red)' }}
                >
                  清空历史
                </button>
              </div>
            </div>

            <div className="overflow-x-auto">
              <div className="flex min-w-[780px] flex-col gap-1">
                {/* Header Row */}
                <div className="grid grid-cols-[minmax(170px,1fr)_122px_62px_72px_78px_84px_68px_52px_28px] items-center gap-2.5 px-2.5 pb-1 text-[11px] font-semibold text-[var(--text-tertiary)]">
                  <span>时间 / 线路</span>
                  <span>出口 IP</span>
                  <span className="text-right">冷握手</span>
                  <span className="text-right">500KB</span>
                  <span className="text-right">1.5MB</span>
                  <span className="text-right">4路并发 Max</span>
                  <span className="text-right">综合分</span>
                  <span className="text-center">评级</span>
                  <span />
                </div>

                {sortedHistory.slice(0, 20).map((item) => {
                  const isSelected = activeReport?.id === item.id;
                  const isBest = item.id === bestHistoryId;
                  const latest = item.rounds[item.rounds.length - 1];
                  const gradeMeta = getGradeMeta(item.grade);
                  const epMeta = getEndpointMeta(item.config.endpoint);
                  const ipMeta = getExitIpMeta(item.environment.ipStatus);

                  const u500Ok = latest?.upload500KB.succeeded ?? false;
                  const u1500Ok = latest?.upload1500KB.succeeded ?? false;
                  const concOk = (latest?.concurrencyBurst.failedCount ?? 1) === 0;

                  return (
                    <div
                      key={item.id}
                      onClick={() => setCurrentSpeedTestReport(item)}
                      className="grid cursor-pointer grid-cols-[minmax(170px,1fr)_122px_62px_72px_78px_84px_68px_52px_28px] items-center gap-2.5 rounded-[8px] border px-2.5 py-2 transition-colors"
                      style={{
                        backgroundColor: isSelected
                          ? 'color-mix(in srgb, var(--color-accent) 10%, transparent)'
                          : 'color-mix(in srgb, var(--bg-well) 60%, transparent)',
                        borderColor: isSelected
                          ? 'color-mix(in srgb, var(--color-accent) 45%, transparent)'
                          : 'transparent',
                      }}
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5">
                          <span className="truncate text-[12px] font-medium text-[var(--text-primary)]">
                            {item.config.routeLabel || epMeta.displayName}
                          </span>
                          {isBest && (
                            <StatusPill
                              text="最优"
                              tone="green"
                              size="xs"
                              icon={<Crown size={9} />}
                            />
                          )}
                        </div>
                        <div className="truncate text-[10px] text-[var(--text-tertiary)]">
                          {formatHistoryTimestamp(item.createdAt)} · {epMeta.host}
                        </div>
                      </div>

                      <span
                        className="font-mono-code truncate text-[11px]"
                        style={{
                          color: ipMeta.isHardFailure
                            ? 'var(--color-red)'
                            : 'var(--text-secondary)',
                        }}
                      >
                        {item.environment.primaryExitIP ?? '失败'}
                      </span>

                      <span className="tabular-nums text-right text-[11.5px] text-[var(--text-secondary)]">
                        {latest ? `${latest.coldHandshake.totalSeconds.toFixed(2)}s` : '-'}
                      </span>

                      <span
                        className="tabular-nums text-right text-[11.5px] font-medium"
                        style={{
                          color: u500Ok ? 'var(--text-primary)' : 'var(--color-red)',
                        }}
                      >
                        {u500Ok && latest
                          ? `${latest.upload500KB.warmTransferSeconds.toFixed(2)}s`
                          : '失败'}
                      </span>

                      <span
                        className="tabular-nums text-right text-[11.5px] font-medium"
                        style={{
                          color: u1500Ok ? 'var(--text-primary)' : 'var(--color-red)',
                        }}
                      >
                        {u1500Ok && latest
                          ? `${latest.upload1500KB.warmTransferSeconds.toFixed(2)}s`
                          : '失败'}
                      </span>

                      <span
                        className="tabular-nums text-right text-[11.5px] font-medium"
                        style={{
                          color: concOk ? 'var(--text-primary)' : 'var(--color-red)',
                        }}
                      >
                        {concOk && latest
                          ? `${latest.concurrencyBurst.maxSeconds.toFixed(2)}s`
                          : '失败'}
                      </span>

                      <span
                        className="tabular-nums text-right text-[12px] font-bold"
                        style={{ color: gradeMeta.color }}
                      >
                        {item.finalScore.toFixed(2)}s
                      </span>

                      <div className="flex justify-center">
                        <span
                          className="font-rounded inline-flex h-[20px] w-[26px] items-center justify-center rounded-[6px] text-[11px] font-bold text-white"
                          style={{ backgroundColor: gradeMeta.color }}
                        >
                          {item.grade}
                        </span>
                      </div>

                      <button
                        type="button"
                        title="删除此条测速记录"
                        onClick={(e) => {
                          e.stopPropagation();
                          void deleteSpeedTestReport(item.id);
                        }}
                        className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--text-tertiary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--color-red)]"
                      >
                        <Trash2 size={12} />
                      </button>
                    </div>
                  );
                })}
              </div>
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

// ============================================================================
// Subcomponents
// ============================================================================

function LiveProgressCard({ progress }: { progress: SpeedTestProgressSnapshot }) {
  const currentIdx = VISIBLE_STAGES.findIndex((s) => s.stage === progress.stage);
  const resolvedIdx = currentIdx === -1 ? VISIBLE_STAGES.length : currentIdx;
  const pct = Math.min(100, Math.max(0, Math.round(progress.fractionCompleted * 100)));

  return (
    <section
      className="flex flex-col gap-3 rounded-[var(--radius-card)] border p-[15px]"
      style={{
        backgroundColor: 'var(--bg-card)',
        borderColor: 'color-mix(in srgb, var(--color-accent) 40%, var(--border-hairline))',
      }}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <SpinnerIcon size={14} color="var(--color-accent)" />
          <span className="text-[13px] font-semibold text-[var(--text-primary)]">
            {progress.statusMessage}
          </span>
        </div>
        <span
          className="tabular-nums text-[12px] font-semibold"
          style={{ color: 'var(--color-accent)' }}
        >
          {pct}%
        </span>
      </div>

      <div
        className="h-1.5 w-full overflow-hidden rounded-full"
        style={{ backgroundColor: 'var(--bg-pill)' }}
      >
        <div
          className="h-full rounded-full transition-[width] duration-300"
          style={{ width: `${pct}%`, backgroundColor: 'var(--color-accent)' }}
        />
      </div>

      {/* 7 Stage Pills */}
      <div className="flex flex-wrap items-center gap-1.5">
        {VISIBLE_STAGES.map((st, idx) => {
          const done = idx < resolvedIdx;
          const running = idx === resolvedIdx;
          return (
            <div
              key={st.stage}
              className="inline-flex items-center gap-1 rounded-[6px] px-2 py-1 text-[11px]"
              style={{
                backgroundColor: running
                  ? 'color-mix(in srgb, var(--color-accent) 14%, transparent)'
                  : 'var(--bg-well)',
                color: running ? 'var(--text-primary)' : 'var(--text-secondary)',
                fontWeight: running ? 600 : 400,
              }}
            >
              {done ? (
                <CheckCircle2 size={11} style={{ color: 'var(--color-green)' }} />
              ) : running ? (
                <Disc size={11} style={{ color: 'var(--color-accent)' }} />
              ) : (
                <Circle size={11} className="opacity-40" />
              )}
              <span>{st.label}</span>
            </div>
          );
        })}
      </div>

      {/* Partial Metric Chips */}
      <div className="flex flex-wrap items-center gap-2">
        {progress.partialEnvironment && (
          <LiveChip
            label="出口 IP"
            value={progress.partialEnvironment.primaryExitIP ?? '探测失败'}
            color={
              getExitIpMeta(progress.partialEnvironment.ipStatus).isHardFailure
                ? 'var(--color-red)'
                : 'var(--color-green)'
            }
          />
        )}
        {progress.partialCold && (
          <LiveChip
            label="冷握手"
            value={`${progress.partialCold.totalSeconds.toFixed(2)}s`}
            color={
              progress.partialCold.totalSeconds < 2.5
                ? 'var(--color-accent)'
                : 'var(--color-orange)'
            }
          />
        )}
        {progress.partialUpload150KB && (
          <LiveChip
            label="150KB 上行"
            value={
              progress.partialUpload150KB.succeeded
                ? `${progress.partialUpload150KB.warmTransferSeconds.toFixed(2)}s (${Math.round(progress.partialUpload150KB.pureThroughputKBps)} KB/s)`
                : '失败'
            }
            color={
              progress.partialUpload150KB.succeeded ? 'var(--color-green)' : 'var(--color-red)'
            }
          />
        )}
        {progress.partialUpload500KB && (
          <LiveChip
            label="500KB 上行"
            value={
              progress.partialUpload500KB.succeeded
                ? `${progress.partialUpload500KB.warmTransferSeconds.toFixed(2)}s (${Math.round(progress.partialUpload500KB.pureThroughputKBps)} KB/s)`
                : '失败'
            }
            color={
              progress.partialUpload500KB.succeeded ? 'var(--color-green)' : 'var(--color-red)'
            }
          />
        )}
        {progress.partialUpload1500KB && (
          <LiveChip
            label="1.5MB 上行"
            value={
              progress.partialUpload1500KB.succeeded
                ? `${progress.partialUpload1500KB.warmTransferSeconds.toFixed(2)}s (${Math.round(progress.partialUpload1500KB.pureThroughputKBps)} KB/s)`
                : '失败'
            }
            color={
              progress.partialUpload1500KB.succeeded ? 'var(--color-green)' : 'var(--color-red)'
            }
          />
        )}
        {progress.partialConcurrency && (
          <LiveChip
            label="4路并发 Max"
            value={
              progress.partialConcurrency.failedCount === 0
                ? `${progress.partialConcurrency.maxSeconds.toFixed(2)}s`
                : `${progress.partialConcurrency.failedCount}路失败`
            }
            color={
              progress.partialConcurrency.failedCount === 0
                ? 'var(--color-teal)'
                : 'var(--color-red)'
            }
          />
        )}
      </div>
    </section>
  );
}

function LiveChip({ label, value, color }: { label: string; value: string; color: string }) {
  return (
    <span
      className="inline-flex items-center gap-1 rounded-[6px] px-2 py-[3px] text-[10.5px]"
      style={{ backgroundColor: `color-mix(in srgb, ${color} 11%, transparent)` }}
    >
      <span className="text-[var(--text-secondary)]">{label}</span>
      <span className="tabular-nums font-semibold" style={{ color }}>
        {value}
      </span>
    </span>
  );
}

function HeroSummaryCard({
  report,
  previousReport,
  onCopyMarkdown,
}: {
  report: GeminiSpeedTestReport;
  previousReport: GeminiSpeedTestReport | null;
  onCopyMarkdown: () => void;
}) {
  const gradeMeta = getGradeMeta(report.grade);
  const latest = report.rounds[report.rounds.length - 1];
  const ipMeta = getExitIpMeta(report.environment.ipStatus);

  const delta = previousReport ? report.finalScore - previousReport.finalScore : null;
  const improved = delta != null && delta < -0.05;
  const worse = delta != null && delta > 0.05;

  const hasAlerts =
    report.redLineViolations.length > 0 ||
    report.warnings.length > 0 ||
    report.recommendations.length > 0;

  return (
    <section
      className="flex flex-col gap-3.5 rounded-[var(--radius-card)] border p-[18px]"
      style={{
        backgroundColor: 'var(--bg-card)',
        borderColor: `color-mix(in srgb, ${gradeMeta.color} 35%, var(--border-hairline))`,
      }}
    >
      <div className="flex flex-wrap items-start gap-4">
        {/* 64x64 Grade Badge */}
        <div className="flex flex-col items-center gap-1">
          <div
            className="font-rounded flex h-[64px] w-[64px] items-center justify-center rounded-[16px] text-[34px] font-bold text-white"
            style={{
              background: gradeMeta.gradient,
              boxShadow: `0 6px 18px color-mix(in srgb, ${gradeMeta.color} 32%, transparent)`,
            }}
          >
            {report.grade}
          </div>
          <span className="text-[11.5px] font-semibold" style={{ color: gradeMeta.color }}>
            {gradeMeta.title}
          </span>
        </div>

        <div className="flex min-w-[260px] flex-1 flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="font-rounded tabular-nums text-[28px] leading-none font-bold text-[var(--text-primary)]">
              {report.finalScore.toFixed(2)}s
            </span>
            <span className="text-[12px] text-[var(--text-secondary)]">
              大模型综合体感耗时分（越低越好）
            </span>

            {delta != null && (
              <StatusPill
                text={
                  improved
                    ? `较上次快 ${Math.abs(delta).toFixed(2)}s`
                    : worse
                      ? `较上次慢 ${delta.toFixed(2)}s`
                      : '与上次基本持平'
                }
                tone={improved ? 'green' : worse ? 'red' : 'gray'}
                icon={
                  improved ? (
                    <ArrowDownRight size={10} />
                  ) : worse ? (
                    <ArrowUpRight size={10} />
                  ) : (
                    <Equal size={10} />
                  )
                }
              />
            )}

            {report.stabilityVariance != null && (
              <StatusPill
                text={`双轮抖动 Δ${report.stabilityVariance.toFixed(2)}s`}
                tone={report.stabilityVariance < 0.8 ? 'teal' : 'orange'}
              />
            )}

            <button
              type="button"
              onClick={onCopyMarkdown}
              className="ml-auto inline-flex items-center gap-1.5 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)]"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
              }}
            >
              <Copy size={12} />
              <span>复制报告</span>
            </button>
          </div>

          <p className="text-[13px] leading-relaxed text-[var(--text-primary)]">
            {report.diagnosisSummary}
          </p>

          {/* 4 Veto Gate Pills */}
          <div className="flex flex-wrap items-center gap-2 pt-0.5">
            <GatePill
              title="出口零漂移"
              passed={!ipMeta.isHardFailure}
              detail={report.environment.primaryExitIP ?? '不可达'}
            />
            <GatePill
              title="500KB 上行"
              passed={latest?.upload500KB.succeeded ?? false}
              detail={
                latest?.upload500KB.succeeded
                  ? `${latest.upload500KB.warmTransferSeconds.toFixed(2)}s`
                  : '失败'
              }
            />
            <GatePill
              title="1.5MB 大包"
              passed={latest?.upload1500KB.succeeded ?? false}
              detail={
                latest?.upload1500KB.succeeded
                  ? `${latest.upload1500KB.warmTransferSeconds.toFixed(2)}s`
                  : '失败'
              }
            />
            <GatePill
              title="4路并发"
              passed={(latest?.concurrencyBurst.failedCount ?? 1) === 0}
              detail={
                latest
                  ? `${latest.concurrencyBurst.succeededCount}/${latest.concurrencyBurst.concurrency} · Max ${latest.concurrencyBurst.maxSeconds.toFixed(2)}s`
                  : '-'
              }
            />
          </div>
        </div>
      </div>

      {hasAlerts && (
        <div
          className="flex flex-col gap-1.5 rounded-[var(--radius-well)] p-3"
          style={{ backgroundColor: 'var(--bg-well)' }}
        >
          {report.redLineViolations.map((v, i) => (
            <div key={`v-${i}`} className="flex items-start gap-1.5 text-[12px] font-medium" style={{ color: 'var(--color-red)' }}>
              <XOctagon size={13} className="mt-0.5 shrink-0" />
              <span>{v}</span>
            </div>
          ))}
          {report.warnings.map((w, i) => (
            <div key={`w-${i}`} className="flex items-start gap-1.5 text-[12px] text-[var(--text-secondary)]">
              <AlertTriangle size={13} className="mt-0.5 shrink-0" style={{ color: 'var(--color-orange)' }} />
              <span>{w}</span>
            </div>
          ))}
          {report.recommendations.map((rec, i) => (
            <div key={`r-${i}`} className="flex items-start gap-1.5 text-[12px] text-[var(--text-secondary)]">
              <Lightbulb size={13} className="mt-0.5 shrink-0" style={{ color: 'var(--color-accent)' }} />
              <span>{rec}</span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

function GatePill({
  title,
  passed,
  detail,
}: {
  title: string;
  passed: boolean;
  detail: string;
}) {
  const color = passed ? 'var(--color-green)' : 'var(--color-red)';
  return (
    <span
      className="inline-flex items-center gap-1.5 rounded-[7px] px-2 py-1 text-[11px]"
      style={{ backgroundColor: `color-mix(in srgb, ${color} 10%, transparent)` }}
    >
      {passed ? (
        <CheckCircle2 size={11.5} style={{ color }} />
      ) : (
        <XCircle size={11.5} style={{ color }} />
      )}
      <span className="font-medium text-[var(--text-primary)]">{title}</span>
      <span
        className="tabular-nums font-semibold"
        style={{ color: passed ? 'var(--text-secondary)' : 'var(--color-red)' }}
      >
        {detail}
      </span>
    </span>
  );
}

function BentoMetricsGrid({ report }: { report: GeminiSpeedTestReport }) {
  const latest = report.rounds[report.rounds.length - 1];
  return (
    <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-2">
      <EnvironmentCard env={report.environment} />
      {latest && <ColdHandshakeCard cold={latest.coldHandshake} />}
      {latest && <WarmContextUploadCard round={latest} />}
      {latest && <ConcurrencyAndDownlinkCard round={latest} />}
    </div>
  );
}

function EnvironmentCard({ env }: { env: EnvironmentGateResult }) {
  const ipMeta = getExitIpMeta(env.ipStatus);
  const uniqIpv4 = Array.from(new Set(env.ipv4Samples)).sort().join(', ');
  const uniqDual = Array.from(new Set(env.dualStackSamples)).sort().join(', ');

  return (
    <div
      className="flex min-h-[178px] flex-col gap-2.5 rounded-[var(--radius-card)] border p-[15px]"
      style={{
        backgroundColor: 'var(--bg-card)',
        borderColor: 'var(--border-hairline)',
      }}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Shield
            size={14}
            style={{ color: ipMeta.isHardFailure ? 'var(--color-red)' : 'var(--color-green)' }}
          />
          <h3 className="text-[13px] font-semibold text-[var(--text-primary)]">
            第 1 层 · 出口安全与本机代理
          </h3>
        </div>
        <StatusPill text={ipMeta.label} tone={ipMeta.tone} />
      </div>

      <div
        className="flex flex-col gap-1.5 rounded-[var(--radius-well)] p-2.5"
        style={{ backgroundColor: 'var(--bg-well)' }}
      >
        <KvRow label="生效网络" value={env.effectiveNetworkSummary} />
        <KvRow label="IPv4 出口" value={uniqIpv4 || '探测失败'} mono />
        <KvRow label="双栈探测" value={uniqDual || '探测失败'} mono />
        {env.expectedExitIP && <KvRow label="预期固定 IP" value={env.expectedExitIP} mono />}
      </div>

      {env.proxyProcesses.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
          <span className="text-[11px] font-medium text-[var(--text-secondary)]">本机代理内核</span>
          {env.proxyProcesses.slice(0, 3).map((p) => {
            const warn = p.cpuPercent >= 15;
            return (
              <span
                key={p.pid}
                className="tabular-nums rounded-full px-2 py-0.5 text-[10.5px] font-medium"
                style={{
                  color: warn ? 'var(--color-orange)' : 'var(--text-secondary)',
                  backgroundColor: warn
                    ? 'color-mix(in srgb, var(--color-orange) 12%, transparent)'
                    : 'var(--bg-pill)',
                }}
              >
                {p.processName} CPU {p.cpuPercent.toFixed(1)}%
              </span>
            );
          })}
        </div>
      )}
    </div>
  );
}

function ColdHandshakeCard({ cold }: { cold: SpeedProbeMetrics }) {
  const good = cold.succeeded && cold.totalSeconds <= 2.5;
  const proto = cold.protocolName?.trim();

  return (
    <div
      className="flex min-h-[178px] flex-col gap-2.5 rounded-[var(--radius-card)] border p-[15px]"
      style={{
        backgroundColor: 'var(--bg-card)',
        borderColor: 'var(--border-hairline)',
      }}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Zap
            size={14}
            style={{ color: good ? 'var(--color-accent)' : 'var(--color-orange)' }}
          />
          <h3 className="text-[13px] font-semibold text-[var(--text-primary)]">
            冷启动建连（T_cold）
          </h3>
        </div>
        {proto && (
          <StatusPill
            text={proto.toUpperCase()}
            tone={proto.toLowerCase().includes('h2') ? 'blue' : 'orange'}
          />
        )}
      </div>

      <div className="flex items-baseline gap-2.5">
        <span
          className="font-rounded tabular-nums text-[26px] leading-none font-bold"
          style={{
            color: cold.succeeded
              ? good
                ? 'var(--text-primary)'
                : 'var(--color-orange)'
              : 'var(--color-red)',
          }}
        >
          {cold.succeeded ? `${cold.totalSeconds.toFixed(2)}s` : '失败'}
        </span>
        <span className="text-[11.5px] text-[var(--text-secondary)]">
          目标 &lt; 2.5s · 仅影响首轮建连
        </span>
      </div>

      <div className="grid grid-cols-4 gap-2">
        <TimingChip label="DNS" sec={cold.dnsSeconds} />
        <TimingChip label="TCP" sec={cold.tcpSeconds} />
        <TimingChip label="TLS" sec={cold.tlsSeconds} />
        <TimingChip label="首字节" sec={cold.warmTransferSeconds} />
      </div>

      {cold.errorMessage ? (
        <p className="text-[11.5px]" style={{ color: 'var(--color-red)' }}>
          {cold.errorMessage}
        </p>
      ) : (
        <p className="text-[11.5px] text-[var(--text-tertiary)]">
          冷连接握手权重为 15%；Antigravity 实际对话会持续复用同一条 HTTP/2 连接。
        </p>
      )}
    </div>
  );
}

function WarmContextUploadCard({ round }: { round: SpeedTestRoundResult }) {
  const anyReused =
    round.upload150KB.reusedConnection ||
    round.upload500KB.reusedConnection ||
    round.upload1500KB.reusedConnection;

  return (
    <div
      className="flex min-h-[196px] flex-col gap-2.5 rounded-[var(--radius-card)] border p-[15px]"
      style={{
        backgroundColor: 'var(--bg-card)',
        borderColor: 'var(--border-hairline)',
      }}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <ArrowUpCircle size={14} style={{ color: 'var(--color-accent)' }} />
          <h3 className="text-[13px] font-semibold text-[var(--text-primary)]">
            第 2 层 · 长连接大上下文上行（核心）
          </h3>
        </div>
        <StatusPill
          text={anyReused ? 'HTTP/2 长连接复用' : '未复用连接'}
          tone={anyReused ? 'green' : 'orange'}
        />
      </div>

      <div
        className="flex flex-1 flex-col justify-center gap-2.5 rounded-[var(--radius-well)] p-2.5"
        style={{ backgroundColor: 'var(--bg-well)' }}
      >
        <UploadTierRow
          probe={round.upload150KB}
          title="150 KB"
          tokenHint="~40K token"
          targetSeconds={0.8}
        />
        <UploadTierRow
          probe={round.upload500KB}
          title="500 KB"
          tokenHint="~120K token"
          targetSeconds={2.0}
        />
        <UploadTierRow
          probe={round.upload1500KB}
          title="1.5 MB"
          tokenHint="~350K token"
          targetSeconds={5.0}
        />
      </div>
    </div>
  );
}

function UploadTierRow({
  probe,
  title,
  tokenHint,
  targetSeconds,
}: {
  probe: SpeedProbeMetrics;
  title: string;
  tokenHint: string;
  targetSeconds: number;
}) {
  const ratio = probe.succeeded
    ? Math.min(1, targetSeconds / Math.max(0.05, probe.warmTransferSeconds))
    : 0;
  const color = !probe.succeeded
    ? 'var(--color-red)'
    : probe.warmTransferSeconds <= targetSeconds
      ? 'var(--color-green)'
      : probe.warmTransferSeconds <= targetSeconds * 1.8
        ? 'var(--color-orange)'
        : 'var(--color-red)';

  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-1.5">
        <span className="text-[12px] font-semibold text-[var(--text-primary)]">{title}</span>
        <span className="text-[10.5px] text-[var(--text-tertiary)]">{tokenHint}</span>
        {probe.reusedConnection && (
          <StatusPill text="复用" tone="green" size="xs" />
        )}
        <div className="ml-auto flex items-center gap-1">
          {probe.succeeded ? (
            <>
              <span className="tabular-nums text-[12px] font-bold" style={{ color }}>
                {probe.warmTransferSeconds.toFixed(2)}s
              </span>
              <span className="tabular-nums text-[11px] text-[var(--text-secondary)]">
                · {Math.round(probe.pureThroughputKBps)} KB/s
              </span>
            </>
          ) : (
            <span className="text-[11px] font-semibold" style={{ color: 'var(--color-red)' }}>
              {probe.timedOut ? '超时 (>15s)' : (probe.errorMessage ?? '失败')}
            </span>
          )}
        </div>
      </div>

      <div
        className="h-[5px] w-full overflow-hidden rounded-full"
        style={{ backgroundColor: 'var(--bg-pill)' }}
      >
        <div
          className="h-full rounded-full transition-[width] duration-300"
          style={{
            width: `${Math.max(2, ratio * 100)}%`,
            backgroundColor: color,
          }}
        />
      </div>
    </div>
  );
}

function ConcurrencyAndDownlinkCard({ round }: { round: SpeedTestRoundResult }) {
  const burst = round.concurrencyBurst;
  const concGood = burst.failedCount === 0 && burst.maxSeconds <= 6;
  const down = round.downlinkCheck;

  return (
    <div
      className="flex min-h-[196px] flex-col gap-2.5 rounded-[var(--radius-card)] border p-[15px]"
      style={{
        backgroundColor: 'var(--bg-card)',
        borderColor: 'var(--border-hairline)',
      }}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Layers
            size={14}
            style={{ color: concGood ? 'var(--color-teal)' : 'var(--color-red)' }}
          />
          <h3 className="text-[13px] font-semibold text-[var(--text-primary)]">
            多智能体并发 &amp; SSE 下行
          </h3>
        </div>
        <StatusPill
          text={
            burst.failedCount === 0
              ? `${burst.succeededCount}/${burst.concurrency} 零丢包`
              : `${burst.failedCount} 路失败`
          }
          tone={burst.failedCount === 0 ? 'green' : 'red'}
        />
      </div>

      <div
        className="flex flex-1 flex-col justify-between gap-2.5 rounded-[var(--radius-well)] p-2.5"
        style={{ backgroundColor: 'var(--bg-well)' }}
      >
        <div className="grid grid-cols-3 gap-2.5">
          <StatBox
            title="并发尾延迟 (Max)"
            value={burst.failedCount === 0 ? `${burst.maxSeconds.toFixed(2)}s` : '失败'}
            subtitle="目标 < 6.0s"
            color={concGood ? 'var(--color-teal)' : 'var(--color-red)'}
          />
          <StatBox
            title="中位 / 最快"
            value={`${burst.medianSeconds.toFixed(2)}s / ${burst.minSeconds.toFixed(2)}s`}
            subtitle="4 × 300KB 同时上传"
            color="var(--text-primary)"
          />
          <StatBox
            title="聚合上行"
            value={`${Math.round(burst.aggregateThroughputKBps)} KB/s`}
            subtitle={`总耗时 ${burst.wallSeconds.toFixed(2)}s`}
            color="var(--color-accent)"
          />
        </div>

        <div className="h-[1px] w-full" style={{ backgroundColor: 'var(--border-hairline)' }} />

        {down ? (
          <div className="flex items-center justify-between gap-2 text-[12px]">
            <div className="flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
              <ArrowDownCircle
                size={14}
                style={{
                  color:
                    down.succeeded && down.pureThroughputKBps >= 300
                      ? 'var(--color-green)'
                      : 'var(--color-orange)',
                }}
              />
              <span>SSE 下行验证（512KB）</span>
            </div>
            {down.succeeded ? (
              <span
                className="tabular-nums font-semibold"
                style={{
                  color:
                    down.pureThroughputKBps >= 300
                      ? 'var(--color-green)'
                      : 'var(--color-orange)',
                }}
              >
                {Math.round(down.pureThroughputKBps)} KB/s ({down.warmTransferSeconds.toFixed(2)}s)
              </span>
            ) : (
              <span className="text-[11.5px]" style={{ color: 'var(--color-orange)' }}>
                {down.errorMessage ?? '验证失败'}
              </span>
            )}
          </div>
        ) : (
          <span className="text-[11.5px] text-[var(--text-tertiary)]">
            未勾选 512KB 下行检查
          </span>
        )}
      </div>
    </div>
  );
}

function KvRow({ label, value, mono = false }: { label: string; value: string; mono?: boolean }) {
  return (
    <div className="flex items-center gap-2 text-[11.5px]">
      <span className="w-[74px] shrink-0 text-[var(--text-secondary)]">{label}</span>
      <span
        title={value}
        className={`min-w-0 flex-1 truncate text-[var(--text-primary)] ${mono ? 'font-mono-code' : ''}`}
      >
        {value}
      </span>
    </div>
  );
}

function TimingChip({ label, sec }: { label: string; sec: number }) {
  return (
    <div
      className="flex flex-col gap-0.5 rounded-[8px] px-2.5 py-1.5"
      style={{ backgroundColor: 'var(--bg-well)' }}
    >
      <span className="text-[10px] text-[var(--text-tertiary)]">{label}</span>
      <span className="tabular-nums text-[11.5px] font-semibold text-[var(--text-primary)]">
        {formatSecOrMs(sec)}
      </span>
    </div>
  );
}

function StatBox({
  title,
  value,
  subtitle,
  color,
}: {
  title: string;
  value: string;
  subtitle: string;
  color: string;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="truncate text-[10.5px] text-[var(--text-secondary)]">{title}</span>
      <span className="tabular-nums truncate text-[14.5px] font-bold" style={{ color }}>
        {value}
      </span>
      <span className="truncate text-[10px] text-[var(--text-tertiary)]">{subtitle}</span>
    </div>
  );
}
