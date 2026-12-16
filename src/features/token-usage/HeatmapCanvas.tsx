import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Grid3X3, X } from 'lucide-react';
import type { HeatmapDayCell } from '@/types/ipc';
import { formatCompactTokens } from '@/lib/format';

export interface HeatmapCanvasProps {
  cells: HeatmapDayCell[];
  startDate: string;
  endDate: string;
}

const HEAT_VAR_NAMES = [
  '--token-heat-0',
  '--token-heat-1',
  '--token-heat-2',
  '--token-heat-3',
  '--token-heat-4',
] as const;

function drawRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

export function HeatmapCanvas({ cells, startDate, endDate }: HeatmapCanvasProps) {
  const [selectedCell, setSelectedCell] = useState<HeatmapDayCell | null>(null);
  const [hoveredCell, setHoveredCell] = useState<HeatmapDayCell | null>(null);
  const [containerWidth, setContainerWidth] = useState(760);
  const [themeVersion, setThemeVersion] = useState(0);

  const wrapperRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const weekCount = useMemo(() => {
    let maxWeek = 52;
    for (const c of cells) {
      if (c.weekIndex > maxWeek) maxWeek = c.weekIndex;
    }
    return Math.max(1, maxWeek + 1);
  }, [cells]);

  const cellLookup = useMemo(() => {
    const map = new Map<string, HeatmapDayCell>();
    for (const c of cells) {
      map.set(`${c.weekIndex}:${c.weekdayIndex}`, c);
    }
    return map;
  }, [cells]);

  // Reset locked selection when cells dataset changes
  useEffect(() => {
    setSelectedCell((prev) => {
      if (!prev) return null;
      return cells.find((c) => c.id === prev.id) ?? null;
    });
  }, [cells]);

  // Observe container resize
  useEffect(() => {
    const el = wrapperRef.current;
    if (!el) return;
    const update = () => {
      if (el.clientWidth > 0) setContainerWidth(el.clientWidth);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Observe theme changes
  useEffect(() => {
    if (typeof MutationObserver === 'undefined') return;
    const obs = new MutationObserver(() => setThemeVersion((v) => v + 1));
    obs.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme'],
    });
    return () => obs.disconnect();
  }, []);

  const layout = useMemo(() => {
    const gap = containerWidth >= 760 ? 3 : 2;
    const rawCell = (containerWidth - Math.max(1, weekCount - 1) * gap) / weekCount;
    const cellSize = Math.max(6, Math.min(15, Math.floor(rawCell)));
    const step = cellSize + gap;
    const totalW = weekCount * step - gap;
    const totalH = 7 * step - gap;
    return { gap, cellSize, step, totalW, totalH };
  }, [containerWidth, weekCount]);

  // Render single-layer Canvas
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.ceil(layout.totalW + 2));
    const h = Math.max(1, Math.ceil(layout.totalH + 2));

    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }

    const styles = getComputedStyle(document.documentElement);
    const heatColors = HEAT_VAR_NAMES.map(
      (name) => styles.getPropertyValue(name).trim() || '#EAEFF6',
    );
    const accent = styles.getPropertyValue('--color-accent').trim() || '#007AFF';

    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    const { step, cellSize } = layout;

    for (const cell of cells) {
      const x = cell.weekIndex * step + 1;
      const y = cell.weekdayIndex * step + 1;
      const lvl = Math.min(4, Math.max(0, cell.level));

      drawRoundedRect(ctx, x, y, cellSize, cellSize, 2.5);
      ctx.fillStyle = heatColors[lvl];
      ctx.fill();

      const isActive = selectedCell?.id === cell.id || hoveredCell?.id === cell.id;
      if (isActive) {
        ctx.strokeStyle = accent;
        ctx.lineWidth = 1.5;
        ctx.stroke();
      } else if (cell.isToday) {
        ctx.save();
        ctx.globalAlpha = 0.75;
        ctx.strokeStyle = accent;
        ctx.lineWidth = 1;
        ctx.stroke();
        ctx.restore();
      }
    }

    ctx.restore();
  }, [cells, layout, selectedCell, hoveredCell, themeVersion]);

  const hitTest = useCallback(
    (clientX: number, clientY: number): HeatmapDayCell | null => {
      const canvas = canvasRef.current;
      if (!canvas) return null;
      const rect = canvas.getBoundingClientRect();
      const px = clientX - rect.left - 1;
      const py = clientY - rect.top - 1;
      if (px < 0 || py < 0 || layout.step <= 0) return null;
      const week = Math.floor(px / layout.step);
      const wd = Math.floor(py / layout.step);
      if (wd < 0 || wd >= 7 || week < 0 || week >= weekCount) return null;
      const localX = px - week * layout.step;
      const localY = py - wd * layout.step;
      if (localX > layout.cellSize || localY > layout.cellSize) return null;
      return cellLookup.get(`${week}:${wd}`) ?? null;
    },
    [layout, weekCount, cellLookup],
  );

  const handleMouseMove = useCallback(
    (e: React.MouseEvent<HTMLCanvasElement>) => {
      const hit = hitTest(e.clientX, e.clientY);
      setHoveredCell((prev) => (prev?.id === hit?.id ? prev : hit));
    },
    [hitTest],
  );

  const handleMouseLeave = useCallback(() => {
    setHoveredCell(null);
  }, []);

  const handleClick = useCallback(
    (e: React.MouseEvent<HTMLCanvasElement>) => {
      const hit = hitTest(e.clientX, e.clientY);
      if (!hit) return;
      setSelectedCell((prev) => (prev?.id === hit.id ? null : hit));
    },
    [hitTest],
  );

  const activeCell = hoveredCell ?? selectedCell;
  const tooltipX = activeCell ? activeCell.weekIndex * layout.step + layout.cellSize / 2 : 0;

  return (
    <div className="flex flex-col gap-3">
      {/* Header Row */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <Grid3X3 size={13.5} style={{ color: 'var(--color-accent)' }} />
          <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
            365 天活跃热力图
          </h3>
          <span className="text-[var(--text-tertiary)]">/</span>
          <span className="tabular-nums text-[11.5px] text-[var(--text-secondary)]">
            {startDate} ~ {endDate}
          </span>

          {activeCell && (
            <span
              className="tabular-nums inline-flex items-center gap-1.5 rounded-full px-2 py-[2px] text-[11px] font-medium"
              style={{
                color: 'var(--color-accent)',
                backgroundColor: 'color-mix(in srgb, var(--color-accent) 14%, transparent)',
              }}
            >
              <span>
                {activeCell.id} · {formatCompactTokens(activeCell.totalTokens)}（
                {activeCell.callCount} 次调用）
              </span>
              {selectedCell && !hoveredCell && (
                <button
                  type="button"
                  onClick={() => setSelectedCell(null)}
                  title="取消锁定"
                  className="inline-flex h-3.5 w-3.5 items-center justify-center rounded-full hover:bg-black/10 dark:hover:bg-white/10"
                >
                  <X size={9} />
                </button>
              )}
            </span>
          )}
        </div>

        {/* 5-level Legend */}
        <div className="flex items-center gap-1">
          <span className="text-[10px] text-[var(--text-tertiary)]">少</span>
          {HEAT_VAR_NAMES.map((varName) => (
            <span
              key={varName}
              className="h-[10px] w-[10px] rounded-[2.5px]"
              style={{ backgroundColor: `var(${varName})` }}
            />
          ))}
          <span className="text-[10px] text-[var(--text-tertiary)]">多</span>
        </div>
      </div>

      {/* Canvas Container */}
      <div ref={wrapperRef} className="relative w-full overflow-x-auto pt-1 pb-1">
        <canvas
          ref={canvasRef}
          onMouseMove={handleMouseMove}
          onMouseLeave={handleMouseLeave}
          onClick={handleClick}
          style={{
            width: Math.ceil(layout.totalW + 2),
            height: Math.ceil(layout.totalH + 2),
          }}
          className="block cursor-pointer select-none"
        />

        {activeCell && (
          <div
            className="pointer-events-none absolute -top-7 z-10 -translate-x-1/2 rounded-md border px-2 py-0.5 text-[10.5px] whitespace-nowrap shadow-sm"
            style={{
              left: Math.min(Math.max(84, tooltipX), Math.max(84, layout.totalW - 84)),
              backgroundColor: 'var(--token-bg-control)',
              borderColor: 'var(--token-border)',
              color: 'var(--text-primary)',
            }}
          >
            <span className="tabular-nums font-medium">{activeCell.id}</span>
            <span className="mx-1 text-[var(--text-tertiary)]">·</span>
            <span className="tabular-nums font-semibold text-[var(--color-accent)]">
              {formatCompactTokens(activeCell.totalTokens)}
            </span>
            <span className="ml-1 tabular-nums text-[var(--text-secondary)]">
              ({activeCell.callCount} 次)
            </span>
          </div>
        )}
      </div>
    </div>
  );
}
