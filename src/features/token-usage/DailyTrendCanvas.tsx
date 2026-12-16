import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { DailyTrendPoint, TokenTrendMetric } from '@/types/ipc';
import { formatCompactTokens, formatExactInt, formatPercent } from '@/lib/format';

export interface DailyTrendCanvasProps {
  points: DailyTrendPoint[];
  includeCache: boolean;
  totalTokens: number;
  inputTokens: number;
  thinkingTokens: number;
  outputTokens: number;
  cacheTokens: number;
  callCount: number;
  cacheHitRate: number;
}

const METRIC_TABS: readonly { value: TokenTrendMetric; label: string }[] = [
  { value: 'total', label: '总计' },
  { value: 'input', label: '输入' },
  { value: 'thinking', label: '思考' },
  { value: 'output', label: '输出' },
  { value: 'cache', label: '缓存' },
  { value: 'calls', label: '调用数' },
  { value: 'cache_hit_rate', label: '缓存命中率' },
];

function metricValue(pt: DailyTrendPoint, metric: TokenTrendMetric, includeCache: boolean): number {
  switch (metric) {
    case 'total':
      return includeCache
        ? pt.totalTokens
        : pt.inputTokens + pt.thinkingTokens + pt.outputTokens;
    case 'input':
      return pt.inputTokens;
    case 'thinking':
      return pt.thinkingTokens;
    case 'output':
      return pt.outputTokens;
    case 'cache':
      return pt.cacheTokens;
    case 'calls':
      return pt.callCount;
    case 'cache_hit_rate':
      return pt.cacheHitRate;
  }
}

function formatMetricPoint(
  pt: DailyTrendPoint,
  metric: TokenTrendMetric,
  includeCache: boolean,
): string {
  const val = metricValue(pt, metric, includeCache);
  if (metric === 'calls') return `${formatExactInt(val)} 次`;
  if (metric === 'cache_hit_rate') return formatPercent(val);
  return formatCompactTokens(val);
}

function topPeakIndices(values: number[]): Set<number> {
  const nonZero = values
    .map((val, idx) => ({ val, idx }))
    .filter((item) => item.val > 0);
  if (nonZero.length === 0) return new Set();
  if (nonZero.length <= 4) return new Set(nonZero.map((i) => i.idx));
  const sorted = [...nonZero].sort((a, b) => b.val - a.val);
  const picked: number[] = [];
  const minGap = Math.max(2, Math.floor(values.length / 10));
  for (const item of sorted) {
    if (picked.every((p) => Math.abs(p - item.idx) >= minGap)) {
      picked.push(item.idx);
      if (picked.length >= 4) break;
    }
  }
  return new Set(picked);
}

function evenlySpacedIndices(count: number, maxTicks: number): number[] {
  if (count <= 0 || maxTicks <= 0) return [];
  if (count <= maxTicks) return Array.from({ length: count }, (_, i) => i);
  if (maxTicks === 1) return [count - 1];
  const out: number[] = [];
  for (let i = 0; i < maxTicks; i += 1) {
    const idx = Math.round((i * (count - 1)) / (maxTicks - 1));
    if (out[out.length - 1] !== idx) out.push(idx);
  }
  return out;
}

const CHART_HEIGHT = 175;
const PAD_L = 18;
const PAD_R = 18;
const PAD_T = 24;
const PAD_B = 8;

export function DailyTrendCanvas({
  points,
  includeCache,
  totalTokens,
  inputTokens,
  thinkingTokens,
  outputTokens,
  cacheTokens,
  callCount,
  cacheHitRate,
}: DailyTrendCanvasProps) {
  const [selectedMetric, setSelectedMetric] = useState<TokenTrendMetric>('total');
  const [hoveredIndex, setHoveredIndex] = useState<number | null>(null);
  const [containerWidth, setContainerWidth] = useState(640);
  const [themeVersion, setThemeVersion] = useState(0);

  const wrapperRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const values = useMemo(
    () => points.map((pt) => metricValue(pt, selectedMetric, includeCache)),
    [points, selectedMetric, includeCache],
  );

  const peakSet = useMemo(() => topPeakIndices(values), [values]);
  const maxVal = useMemo(() => Math.max(1, ...values), [values]);

  const summaryText = useMemo(() => {
    switch (selectedMetric) {
      case 'total':
        return formatCompactTokens(totalTokens);
      case 'input':
        return formatCompactTokens(inputTokens);
      case 'thinking':
        return formatCompactTokens(thinkingTokens);
      case 'output':
        return formatCompactTokens(outputTokens);
      case 'cache':
        return formatCompactTokens(cacheTokens);
      case 'calls':
        return `${formatExactInt(callCount)} 次`;
      case 'cache_hit_rate':
        return formatPercent(cacheHitRate);
    }
  }, [
    selectedMetric,
    totalTokens,
    inputTokens,
    thinkingTokens,
    outputTokens,
    cacheTokens,
    callCount,
    cacheHitRate,
  ]);

  // Observe container resize
  useEffect(() => {
    const el = wrapperRef.current;
    if (!el) return;
    const update = () => {
      const w = el.clientWidth;
      if (w > 0) setContainerWidth(w);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Observe data-theme changes so canvas repaints with updated CSS tokens
  useEffect(() => {
    if (typeof MutationObserver === 'undefined') return;
    const obs = new MutationObserver(() => setThemeVersion((v) => v + 1));
    obs.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme'],
    });
    return () => obs.disconnect();
  }, []);

  // Draw chart on high-DPI canvas
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || points.length === 0) return;

    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    const width = Math.max(100, containerWidth);
    const height = CHART_HEIGHT;

    if (canvas.width !== Math.round(width * dpr) || canvas.height !== Math.round(height * dpr)) {
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
    }

    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);

    const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
    const styles = getComputedStyle(document.documentElement);
    const accent = styles.getPropertyValue('--color-accent').trim() || '#007AFF';
    const canvasBg =
      styles.getPropertyValue('--token-bg-canvas').trim() || (isDark ? '#1C212D' : '#F5F6F9');
    const strokeColor = isDark ? 'rgba(217, 230, 247, 0.95)' : accent;
    const guideColor = isDark ? 'rgba(56, 66, 87, 0.65)' : 'rgba(0, 0, 0, 0.08)';
    const labelColor = isDark ? 'rgba(255, 255, 255, 0.88)' : 'rgba(0, 0, 0, 0.85)';

    const innerW = Math.max(1, width - PAD_L - PAD_R);
    const innerH = Math.max(1, height - PAD_T - PAD_B);

    // 1. Horizontal guide lines
    ctx.strokeStyle = guideColor;
    ctx.lineWidth = 0.75;
    for (let step = 0; step <= 2; step += 1) {
      const y = PAD_T + (innerH * step) / 2;
      ctx.beginPath();
      ctx.moveTo(PAD_L, y);
      ctx.lineTo(PAD_L + innerW, y);
      ctx.stroke();
    }

    // 2. Compute coordinates
    const count = points.length;
    const coords: { x: number; y: number }[] = new Array(count);
    for (let i = 0; i < count; i += 1) {
      const x =
        count === 1 ? PAD_L + innerW * 0.5 : PAD_L + (innerW * i) / (count - 1);
      const ratio = Math.min(1, Math.max(0, values[i] / (maxVal * 1.12)));
      const y = PAD_T + innerH * (1 - ratio);
      coords[i] = { x, y };
    }

    // Helper for smooth cubic Bezier curve
    const traceCurve = () => {
      ctx.beginPath();
      ctx.moveTo(coords[0].x, coords[0].y);
      for (let i = 1; i < count; i += 1) {
        const p0 = coords[i - 1];
        const p1 = coords[i];
        const midX = (p0.x + p1.x) * 0.5;
        ctx.bezierCurveTo(midX, p0.y, midX, p1.y, p1.x, p1.y);
      }
    };

    // 3. Area gradient fill
    if (count > 1) {
      traceCurve();
      ctx.lineTo(coords[count - 1].x, PAD_T + innerH);
      ctx.lineTo(coords[0].x, PAD_T + innerH);
      ctx.closePath();

      const grad = ctx.createLinearGradient(0, PAD_T, 0, PAD_T + innerH);
      if (isDark) {
        grad.addColorStop(0, 'rgba(217, 230, 247, 0.22)');
        grad.addColorStop(1, 'rgba(217, 230, 247, 0.01)');
      } else {
        grad.addColorStop(0, 'rgba(0, 122, 255, 0.22)');
        grad.addColorStop(1, 'rgba(0, 122, 255, 0.01)');
      }
      ctx.fillStyle = grad;
      ctx.fill();
    }

    // 4. Line stroke
    traceCurve();
    ctx.strokeStyle = strokeColor;
    ctx.lineWidth = 2;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.stroke();

    // 5. Hover vertical dashed crosshair
    if (hoveredIndex != null && hoveredIndex >= 0 && hoveredIndex < count) {
      const pt = coords[hoveredIndex];
      ctx.save();
      ctx.strokeStyle = isDark ? 'rgba(10, 132, 255, 0.55)' : 'rgba(0, 122, 255, 0.45)';
      ctx.lineWidth = 1;
      ctx.setLineDash([3, 3]);
      ctx.beginPath();
      ctx.moveTo(pt.x, PAD_T);
      ctx.lineTo(pt.x, PAD_T + innerH);
      ctx.stroke();
      ctx.restore();
    }

    // 6. Hollow dots & peak/hover annotations
    ctx.font = '600 10px -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';

    for (let i = 0; i < count; i += 1) {
      const pt = coords[i];
      const isHover = hoveredIndex === i;
      const isPeak = peakSet.has(i);

      if (values[i] > 0 || isHover) {
        const r = isHover ? 4.5 : 3.2;
        ctx.beginPath();
        ctx.arc(pt.x, pt.y, r, 0, Math.PI * 2);
        ctx.fillStyle = canvasBg;
        ctx.fill();
        ctx.strokeStyle = isHover ? accent : strokeColor;
        ctx.lineWidth = isHover ? 2 : 1.6;
        ctx.stroke();
      }

      if ((isPeak && values[i] > 0) || isHover) {
        const text = formatMetricPoint(points[i], selectedMetric, includeCache);
        const labelY = Math.max(10, pt.y - 12);
        const clampedX = Math.min(Math.max(PAD_L + 30, pt.x), PAD_L + innerW - 30);
        ctx.fillStyle = isHover ? accent : labelColor;
        ctx.fillText(text, clampedX, labelY);
      }
    }

    ctx.restore();
  }, [points, values, maxVal, peakSet, hoveredIndex, containerWidth, selectedMetric, includeCache, themeVersion]);

  const handleMouseMove = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      if (points.length === 0) return;
      const rect = e.currentTarget.getBoundingClientRect();
      const x = e.clientX - rect.left;
      if (points.length === 1) {
        setHoveredIndex(0);
        return;
      }
      const innerW = Math.max(1, rect.width - PAD_L - PAD_R);
      const norm = (x - PAD_L) / innerW;
      const idx = Math.round(norm * (points.length - 1));
      const clamped = Math.min(Math.max(0, idx), points.length - 1);
      setHoveredIndex((prev) => (prev === clamped ? prev : clamped));
    },
    [points.length],
  );

  const handleMouseLeave = useCallback(() => {
    setHoveredIndex(null);
  }, []);

  const tickIndices = useMemo(
    () => evenlySpacedIndices(points.length, Math.min(10, points.length)),
    [points.length],
  );

  const hoveredPoint =
    hoveredIndex != null && hoveredIndex >= 0 && hoveredIndex < points.length
      ? points[hoveredIndex]
      : null;

  const hoverLeftPercent =
    hoveredIndex != null && points.length > 1
      ? ((PAD_L + ((containerWidth - PAD_L - PAD_R) * hoveredIndex) / (points.length - 1)) /
          Math.max(1, containerWidth)) *
        100
      : 50;

  return (
    <div className="flex flex-col gap-3.5">
      {/* Header + 7 Metric Tabs */}
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-2.5">
          <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">按天趋势</h3>
          {hoveredPoint && (
            <span
              className="tabular-nums rounded-full px-2 py-[2.5px] text-[11.5px] font-medium"
              style={{
                color: 'var(--color-accent)',
                backgroundColor: 'color-mix(in srgb, var(--color-accent) 12%, transparent)',
              }}
            >
              {hoveredPoint.id} · {formatMetricPoint(hoveredPoint, selectedMetric, includeCache)}
            </span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <span className="tabular-nums text-[13.5px] font-bold text-[var(--text-primary)]">
            {summaryText}
          </span>

          <div
            className="inline-flex flex-wrap items-center gap-0.5 rounded-[8px] border p-[2.5px]"
            style={{
              backgroundColor: 'var(--token-bg-control)',
              borderColor: 'var(--token-border)',
            }}
          >
            {METRIC_TABS.map((tab) => {
              const active = selectedMetric === tab.value;
              return (
                <button
                  key={tab.value}
                  type="button"
                  onClick={() => setSelectedMetric(tab.value)}
                  className="rounded-[6px] px-2 py-1 text-[11px] transition-colors"
                  style={{
                    fontWeight: active ? 600 : 400,
                    color: active ? 'var(--text-primary)' : 'var(--text-secondary)',
                    backgroundColor: active ? 'var(--bg-pill)' : 'transparent',
                  }}
                >
                  {tab.label}
                </button>
              );
            })}
          </div>
        </div>
      </div>

      {points.length === 0 ? (
        <div
          className="flex min-h-[68px] items-center justify-center rounded-[8px] text-[12px] text-[var(--text-tertiary)]"
          style={{
            backgroundColor: 'color-mix(in srgb, var(--token-bg-control) 50%, transparent)',
          }}
        >
          暂无趋势数据
        </div>
      ) : (
        <>
          <div
            ref={wrapperRef}
            className="relative w-full select-none"
            style={{ height: CHART_HEIGHT }}
            onMouseMove={handleMouseMove}
            onMouseLeave={handleMouseLeave}
          >
            <canvas
              ref={canvasRef}
              className="block h-full w-full cursor-crosshair"
            />
            {hoveredPoint && (
              <div
                className="pointer-events-none absolute top-1 z-10 -translate-x-1/2 rounded-full border px-2.5 py-0.5 text-[10.5px] font-medium whitespace-nowrap shadow-sm"
                style={{
                  left: `${Math.min(88, Math.max(12, hoverLeftPercent))}%`,
                  backgroundColor: 'var(--token-bg-control)',
                  borderColor: 'var(--token-border)',
                  color: 'var(--text-primary)',
                }}
              >
                <span className="tabular-nums text-[var(--text-secondary)]">
                  {hoveredPoint.id}
                </span>
                <span className="mx-1 text-[var(--text-tertiary)]">·</span>
                <span className="tabular-nums font-semibold text-[var(--color-accent)]">
                  {formatMetricPoint(hoveredPoint, selectedMetric, includeCache)}
                </span>
              </div>
            )}
          </div>

          {/* Dual-row X-axis ticks */}
          <div className="flex items-start justify-between">
            {tickIndices.map((idx) => {
              const pt = points[idx];
              return (
                <div
                  key={pt.id}
                  className="flex flex-1 flex-col items-center gap-0.5 text-center"
                >
                  <span className="tabular-nums text-[10.5px] text-[var(--text-secondary)]">
                    {pt.shortDateLabel}
                  </span>
                  <span className="tabular-nums max-w-full truncate text-[10px] text-[var(--text-tertiary)]">
                    {formatMetricPoint(pt, selectedMetric, includeCache)}
                  </span>
                </div>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}
