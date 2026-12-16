import { useMemo, useState } from 'react';
import { Sparkles } from 'lucide-react';
import type { Account } from '@/types/ipc';
import {
  formatDisplayEmail,
  getHeroQuotaItems,
  getOverallQuotaPercent,
} from '@/features/accounts/AccountEntryCard';

interface AccountOrbitMapProps {
  accounts: Account[];
  currentAccountId: string | null;
  recommendedId: string | null;
  privacyMode: boolean;
  now: number;
  onSelectAccount: (account: Account) => void;
  onAddAccount: () => void;
}

interface OrbitNode {
  account: Account;
  pct: number | null;
  x: number;
  y: number;
  ring: 1 | 2 | 3;
  color: string;
  isRecommended: boolean;
}

const CX = 130;
const CY = 112;
const RING_RADII: Record<1 | 2 | 3, number> = {
  1: 44,
  2: 72,
  3: 98,
};

function getNodeColor(pct: number | null, disabled: boolean): string {
  if (disabled) return '#FF554A';
  if (pct == null) return '#8E99B8';
  if (pct >= 65) return '#32D75B';
  if (pct >= 28) return '#FF9442';
  return '#FF554A';
}

function getNodeRing(pct: number | null, disabled: boolean): 1 | 2 | 3 {
  if (disabled || (pct != null && pct < 28)) return 3;
  if (pct != null && pct >= 65) return 1;
  return 2;
}

/**
 * Interactive orbital constellation visualizing the entire account pool.
 * Center = active account; concentric rings group standby accounts by quota health.
 * Hover reveals a floating glass quick-peek; click triggers an instant switch.
 */
export function AccountOrbitMap({
  accounts,
  currentAccountId,
  recommendedId,
  privacyMode,
  now,
  onSelectAccount,
  onAddAccount,
}: AccountOrbitMapProps) {
  const [hoveredId, setHoveredId] = useState<string | null>(null);
  const [warpingId, setWarpingId] = useState<string | null>(null);

  const currentAccount = useMemo(
    () => accounts.find((a) => a.id === currentAccountId) ?? accounts[0] ?? null,
    [accounts, currentAccountId],
  );

  const nodes = useMemo<OrbitNode[]>(() => {
    const others = accounts.filter((a) => a.id !== currentAccount?.id).slice(0, 12);
    const buckets: Record<1 | 2 | 3, Account[]> = { 1: [], 2: [], 3: [] };

    for (const acc of others) {
      const pct = getOverallQuotaPercent(acc, now);
      const ring = getNodeRing(pct, Boolean(acc.disabled));
      buckets[ring].push(acc);
    }

    const result: OrbitNode[] = [];
    const baseOffsets: Record<1 | 2 | 3, number> = {
      1: -Math.PI * 0.68,
      2: -Math.PI * 0.22,
      3: Math.PI * 0.28,
    };

    ([1, 2, 3] as const).forEach((ring) => {
      const list = buckets[ring];
      const r = RING_RADII[ring];
      list.forEach((acc, idx) => {
        const pct = getOverallQuotaPercent(acc, now);
        const angle = baseOffsets[ring] + (idx * (Math.PI * 2)) / Math.max(1, list.length);
        result.push({
          account: acc,
          pct,
          x: CX + Math.cos(angle) * r,
          y: CY + Math.sin(angle) * r,
          ring,
          color: getNodeColor(pct, Boolean(acc.disabled)),
          isRecommended: acc.id === recommendedId,
        });
      });
    });

    return result;
  }, [accounts, currentAccount?.id, now, recommendedId]);

  const hoveredNode = useMemo(
    () => nodes.find((n) => n.account.id === hoveredId) ?? null,
    [nodes, hoveredId],
  );

  const hoveredHero = useMemo(
    () => (hoveredNode ? getHeroQuotaItems(hoveredNode.account, now).slice(0, 3) : []),
    [hoveredNode, now],
  );

  const handleNodeClick = (node: OrbitNode) => {
    setWarpingId(node.account.id);
    window.setTimeout(() => setWarpingId(null), 500);
    onSelectAccount(node.account);
  };

  return (
    <div className="relative flex h-full min-h-[224px] flex-col">
      {/* Header */}
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5">
          <span className="text-[13.5px] font-semibold" style={{ color: 'var(--text-primary)' }}>
            账号星图
          </span>
          <span
            className="tabular-nums rounded-full px-1.5 py-[1px] text-[10px] font-medium"
            style={{ backgroundColor: 'var(--bg-pill)', color: 'var(--text-secondary)' }}
          >
            {accounts.length}
          </span>
        </div>
        <span className="text-[10.5px]" style={{ color: 'var(--text-tertiary)' }}>
          点击节点切号
        </span>
      </div>

      {/* SVG Orbital Canvas */}
      <div className="relative mt-1 flex flex-1 items-center justify-center">
        <svg
          viewBox="0 0 260 224"
          className="h-[210px] w-full max-w-[260px] overflow-visible select-none"
          role="img"
          aria-label="账号配额健康度星图"
        >
          <defs>
            <radialGradient id="orbit-core-glow" cx="50%" cy="50%" r="50%">
              <stop offset="0%" stopColor="#7C6BFF" stopOpacity="0.45" />
              <stop offset="55%" stopColor="#3B82F6" stopOpacity="0.14" />
              <stop offset="100%" stopColor="#3B82F6" stopOpacity="0" />
            </radialGradient>
            <linearGradient id="orbit-ring-grad" x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#8B5CF6" stopOpacity="0.55" />
              <stop offset="50%" stopColor="#3FA2FF" stopOpacity="0.3" />
              <stop offset="100%" stopColor="#2DD4EE" stopOpacity="0.5" />
            </linearGradient>
            <filter id="node-glow" x="-60%" y="-60%" width="220%" height="220%">
              <feGaussianBlur stdDeviation="3.5" result="blur" />
              <feMerge>
                <feMergeNode in="blur" />
                <feMergeNode in="SourceGraphic" />
              </feMerge>
            </filter>
          </defs>

          {/* Ambient center glow */}
          <circle cx={CX} cy={CY} r={54} fill="url(#orbit-core-glow)" />

          {/* Concentric orbital rings */}
          {([3, 2, 1] as const).map((ring) => {
            const highlighted = hoveredNode?.ring === ring;
            return (
              <circle
                key={ring}
                cx={CX}
                cy={CY}
                r={RING_RADII[ring]}
                fill="none"
                stroke={highlighted ? 'url(#orbit-ring-grad)' : 'var(--text-tertiary)'}
                strokeWidth={highlighted ? 1.6 : 1}
                strokeOpacity={highlighted ? 0.95 : ring === 1 ? 0.42 : ring === 2 ? 0.28 : 0.2}
                strokeDasharray={ring === 3 ? '3 4' : undefined}
                style={{ transition: 'stroke-opacity 0.25s ease, stroke-width 0.25s ease' }}
              />
            );
          })}

          {/* Subtle orbital tether lines from core to each node */}
          {nodes.map((node) => {
            const isActive = hoveredId === node.account.id || node.isRecommended;
            return (
              <line
                key={`line-${node.account.id}`}
                x1={CX}
                y1={CY}
                x2={node.x}
                y2={node.y}
                stroke={isActive ? node.color : 'var(--text-tertiary)'}
                strokeWidth={isActive ? 1.3 : 0.8}
                strokeOpacity={hoveredId === node.account.id ? 0.8 : node.isRecommended ? 0.5 : 0.22}
                strokeDasharray={node.isRecommended ? undefined : '2 3'}
                style={{ transition: 'stroke-opacity 0.25s ease, stroke-width 0.25s ease' }}
              />
            );
          })}

          {/* Center active account core */}
          <g>
            <circle
              cx={CX}
              cy={CY}
              r={18}
              fill="none"
              stroke="#7C6BFF"
              strokeWidth={1.2}
              className="animate-orbit-ripple origin-center"
              style={{ transformOrigin: `${CX}px ${CY}px` }}
            />
            <circle
              cx={CX}
              cy={CY}
              r={17}
              fill="var(--bg-card-solid)"
              stroke="url(#orbit-ring-grad)"
              strokeWidth={1.8}
              filter="url(#node-glow)"
            />
            <circle cx={CX} cy={CY} r={7.5} fill="#8B5CF6" filter="url(#node-glow)" />
            <circle cx={CX} cy={CY} r={3.5} fill="#E0E7FF" />
          </g>

          {/* Orbiting standby account planets */}
          {nodes.map((node) => {
            const isHovered = hoveredId === node.account.id;
            const isWarping = warpingId === node.account.id;
            const baseR = node.isRecommended ? 7.2 : 5.6;
            const r = isHovered ? baseR + 2.4 : baseR;
            const tx = isWarping ? CX : node.x;
            const ty = isWarping ? CY : node.y;

            return (
              <g
                key={node.account.id}
                transform={`translate(${tx}, ${ty})`}
                onMouseEnter={() => setHoveredId(node.account.id)}
                onMouseLeave={() => setHoveredId((cur) => (cur === node.account.id ? null : cur))}
                onClick={() => handleNodeClick(node)}
                className="cursor-pointer"
                style={{
                  transition: 'transform 0.46s var(--ease-spring)',
                }}
              >
                {/* Invisible generous hit area */}
                <circle r={16} fill="transparent" />
                {/* Outer aura */}
                <circle
                  r={r + 5}
                  fill={node.color}
                  fillOpacity={isHovered ? 0.28 : node.isRecommended ? 0.2 : 0.1}
                  style={{ transition: 'all 0.25s var(--ease-out)' }}
                />
                {/* Planet core */}
                <circle
                  r={r}
                  fill={node.color}
                  filter="url(#node-glow)"
                  stroke="rgba(255,255,255,0.65)"
                  strokeWidth={isHovered || node.isRecommended ? 1.4 : 0.8}
                  style={{ transition: 'all 0.25s var(--ease-spring)' }}
                />
              </g>
            );
          })}
        </svg>

        {/* Empty / Single-account hint */}
        {nodes.length === 0 && (
          <button
            type="button"
            onClick={onAddAccount}
            className="btn-bezel absolute bottom-1 inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-[11px] font-medium"
          >
            <Sparkles size={11.5} style={{ color: 'var(--color-indigo)' }} />
            添加更多账号点亮星图
          </button>
        )}

        {/* Floating Liquid Glass Hover Quick-Peek */}
        {hoveredNode && (
          <div
            className="glass-strong animate-badge-pop pointer-events-none absolute inset-x-1 bottom-0 z-20 rounded-[12px] border px-2.5 py-2"
            style={{
              borderColor: `color-mix(in srgb, ${hoveredNode.color} 42%, var(--border-strong))`,
              boxShadow: 'var(--shadow-pop)',
            }}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="truncate text-[11.5px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                {formatDisplayEmail(hoveredNode.account.email, privacyMode)}
              </span>
              <span
                className="tabular-nums shrink-0 rounded-full px-1.5 py-[1px] text-[10px] font-bold"
                style={{
                  backgroundColor: `${hoveredNode.color}26`,
                  color: hoveredNode.color,
                }}
              >
                {hoveredNode.pct != null ? `${Math.round(hoveredNode.pct)}%` : '未知'}
              </span>
            </div>
            {hoveredHero.length > 0 && (
              <div className="mt-1 flex items-center gap-2.5 text-[10px]" style={{ color: 'var(--text-secondary)' }}>
                {hoveredHero.map((h) => (
                  <span key={h.id} className="tabular-nums truncate">
                    {h.title}: <strong style={{ color: 'var(--text-primary)' }}>{Math.round(h.percent)}%</strong>
                  </span>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Legend */}
      <div className="mt-1 flex items-center justify-center gap-3 text-[10.5px]" style={{ color: 'var(--text-tertiary)' }}>
        <span className="inline-flex items-center gap-1">
          <span className="h-[6px] w-[6px] rounded-full" style={{ backgroundColor: '#32D75B' }} />
          充裕
        </span>
        <span className="inline-flex items-center gap-1">
          <span className="h-[6px] w-[6px] rounded-full" style={{ backgroundColor: '#FF9442' }} />
          中等
        </span>
        <span className="inline-flex items-center gap-1">
          <span className="h-[6px] w-[6px] rounded-full" style={{ backgroundColor: '#FF554A' }} />
          紧张
        </span>
      </div>
    </div>
  );
}
