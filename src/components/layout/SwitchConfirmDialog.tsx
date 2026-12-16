import { useState } from 'react';
import { ArrowRight, RefreshCw } from 'lucide-react';
import { useAppStore } from '@/stores/appStore';
import { Modal, SpinnerIcon } from '@/components/ui/Primitives';
import {
  clientDisplayName,
  formatDisplayEmail,
} from '@/features/accounts/AccountEntryCard';

export function SwitchConfirmDialog() {
  const target = useAppStore((s) => s.pendingSwitchConfirmAccount);
  const setTarget = useAppStore((s) => s.setPendingSwitchConfirmAccount);
  const performQuickSwitch = useAppStore((s) => s.performQuickSwitch);
  const accounts = useAppStore((s) => s.accounts);
  const currentAccountId = useAppStore((s) => s.currentAccountId);
  const config = useAppStore((s) => s.config);

  const [submitting, setSubmitting] = useState(false);

  const currentAcc = accounts.find((a) => a.id === currentAccountId) ?? null;
  const privacyMode = config?.privacyMode ?? false;
  const clientLabel = clientDisplayName(config?.lastLaunchClient);
  const launchOnSwitch = config?.launchOnSwitch ?? true;

  const handleConfirm = async () => {
    if (!target || submitting) return;
    setSubmitting(true);
    try {
      await performQuickSwitch(target);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Modal
      open={Boolean(target)}
      onClose={() => {
        if (!submitting) setTarget(null);
      }}
      title="确认切换账号？"
      size="sm"
      footer={
        <>
          <button
            type="button"
            disabled={submitting}
            onClick={() => setTarget(null)}
            className="rounded-[8px] border px-3.5 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
              color: 'var(--text-primary)',
            }}
          >
            取消
          </button>
          <button
            type="button"
            disabled={submitting}
            onClick={() => void handleConfirm()}
            className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 active:scale-[0.98] disabled:opacity-60"
            style={{ backgroundColor: 'var(--color-accent)' }}
          >
            {submitting ? (
              <SpinnerIcon size={13} color="#ffffff" />
            ) : (
              <RefreshCw size={13} strokeWidth={2.2} />
            )}
            <span>{submitting ? '切换中…' : '确认切换'}</span>
          </button>
        </>
      }
    >
      {target && (
        <div className="flex flex-col gap-3 text-[13px]">
          <div
            className="flex flex-wrap items-center gap-1.5 rounded-[10px] border px-3 py-2.5"
            style={{
              backgroundColor: 'var(--bg-well)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            {currentAcc && currentAcc.id !== target.id ? (
              <>
                <span
                  className="max-w-[160px] truncate text-[12.5px]"
                  style={{ color: 'var(--text-secondary)' }}
                  title={formatDisplayEmail(currentAcc.email, privacyMode)}
                >
                  {formatDisplayEmail(currentAcc.email, privacyMode)}
                </span>
                <ArrowRight size={13} style={{ color: 'var(--text-tertiary)' }} className="shrink-0" />
                <span
                  className="min-w-0 flex-1 truncate text-[12.5px] font-semibold"
                  style={{ color: 'var(--text-primary)' }}
                  title={formatDisplayEmail(target.email, privacyMode)}
                >
                  {formatDisplayEmail(target.email, privacyMode)}
                </span>
              </>
            ) : (
              <span className="truncate font-semibold" style={{ color: 'var(--text-primary)' }}>
                {formatDisplayEmail(target.email, privacyMode)}
              </span>
            )}
          </div>

          <p className="leading-relaxed" style={{ color: 'var(--text-secondary)' }}>
            目标客户端：
            <strong className="font-semibold" style={{ color: 'var(--text-primary)' }}>
              {clientLabel}
            </strong>
            。
            {launchOnSwitch
              ? '切换时会自动关闭并重启 Antigravity 以加载新账号凭据，请确保当前任务已保存。'
              : '仅写入凭据与同步插件配置，不自动重启客户端。'}
          </p>
        </div>
      )}
    </Modal>
  );
}
