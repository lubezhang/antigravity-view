import { useEffect, useState } from 'react';
import { AlertCircle, AlertTriangle, CheckCircle2, Info, X } from 'lucide-react';
import type { ActiveToast } from '@/stores/appStore';

/**
 * Section-reactive silk aurora painted behind the content sheet.
 * The primary glow takes the active section's tint and cross-fades smoothly on navigation.
 */
export function AuroraBackdrop({ tint }: { tint: string }) {
  return (
    <div aria-hidden className="pointer-events-none absolute inset-0 overflow-hidden">
      <div
        className="absolute -top-[34%] -left-[12%] h-[78%] w-[64%] rounded-full"
        style={{
          background: `radial-gradient(closest-side, color-mix(in srgb, ${tint} 28%, transparent), transparent)`,
          filter: 'blur(48px)',
          animation: 'aurora-drift-a 26s ease-in-out infinite',
          transition: 'background 0.9s var(--ease-out)',
        }}
      />
      <div
        className="absolute -top-[24%] right-[-18%] h-[70%] w-[58%] rounded-full"
        style={{
          background: 'radial-gradient(closest-side, var(--grad-aurora-2), transparent)',
          filter: 'blur(56px)',
          animation: 'aurora-drift-b 32s ease-in-out infinite',
        }}
      />
      <div
        className="absolute top-[36%] left-[28%] h-[62%] w-[54%] rounded-full"
        style={{
          background: 'radial-gradient(closest-side, var(--grad-aurora-3), transparent)',
          filter: 'blur(64px)',
          animation: 'aurora-drift-c 38s ease-in-out infinite',
        }}
      />
      {/* Subtle architectural dot matrix */}
      <div
        className="absolute inset-0"
        style={{
          backgroundImage:
            'radial-gradient(color-mix(in srgb, var(--text-primary) 6%, transparent) 0.6px, transparent 0.6px)',
          backgroundSize: '24px 24px',
          maskImage: 'linear-gradient(180deg, rgba(0,0,0,0.85), rgba(0,0,0,0) 42%)',
          WebkitMaskImage: 'linear-gradient(180deg, rgba(0,0,0,0.85), rgba(0,0,0,0) 42%)',
        }}
      />
    </div>
  );
}

const TONE_META = {
  success: { icon: CheckCircle2, color: '#32D75B' },
  error: { icon: AlertCircle, color: '#FF554A' },
  warning: { icon: AlertTriangle, color: '#FF9442' },
  info: { icon: Info, color: '#4F94FF' },
} as const;

/**
 * Floating Liquid Glass Toast capsule anchored at bottom-right (matching design mockup 01)
 * so it never collides with the centered ⌘K command bar.
 */
export function IslandToast({
  toast,
  onDismiss,
}: {
  toast: ActiveToast | null;
  onDismiss: () => void;
}) {
  const [shown, setShown] = useState<ActiveToast | null>(toast);
  const [leaving, setLeaving] = useState(false);

  useEffect(() => {
    if (toast) {
      setShown(toast);
      setLeaving(false);
      return;
    }
    if (!shown) return;
    setLeaving(true);
    const t = window.setTimeout(() => {
      setShown(null);
      setLeaving(false);
    }, 240);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [toast]);

  if (!shown) return null;
  const meta = TONE_META[shown.kind] ?? TONE_META.info;
  const Icon = meta.icon;

  return (
    <div className="pointer-events-none absolute right-5 bottom-5 z-[60] flex justify-end">
      <div
        key={shown.id}
        role="status"
        aria-live="polite"
        className={`glass-strong pointer-events-auto flex max-w-[440px] items-center gap-2.5 rounded-[14px] border py-2.5 pr-2.5 pl-3 text-[12.5px] font-medium ${
          leaving ? '' : 'animate-toast-in'
        }`}
        style={{
          color: 'var(--text-primary)',
          borderColor: `color-mix(in srgb, ${meta.color} 32%, var(--border-strong))`,
          boxShadow: `inset 0 1px 0 var(--highlight-top), 0 16px 40px -10px rgba(0,0,0,0.48), 0 0 26px -8px ${meta.color}66`,
          transition: 'opacity 0.24s var(--ease-out), transform 0.24s var(--ease-out)',
          opacity: leaving ? 0 : 1,
          transform: leaving ? 'translateY(10px) scale(0.94)' : undefined,
        }}
      >
        <span
          className="inline-flex h-[22px] w-[22px] shrink-0 items-center justify-center rounded-full"
          style={{
            backgroundColor: `color-mix(in srgb, ${meta.color} 18%, transparent)`,
            color: meta.color,
            boxShadow: `0 0 12px -2px ${meta.color}80`,
          }}
        >
          <Icon size={13.5} strokeWidth={2.3} />
        </span>
        <span className="truncate">{shown.message}</span>
        <button
          type="button"
          onClick={onDismiss}
          aria-label="关闭提示"
          className="ml-0.5 inline-flex h-[20px] w-[20px] shrink-0 items-center justify-center rounded-full transition-colors hover:bg-[var(--bg-hover)]"
          style={{ color: 'var(--text-tertiary)' }}
        >
          <X size={12} strokeWidth={2.2} />
        </button>
      </div>
    </div>
  );
}
