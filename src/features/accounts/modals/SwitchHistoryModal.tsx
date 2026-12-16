import { useState } from 'react';
import { CheckCircle2, History, Trash2, XCircle } from 'lucide-react';
import { ipc } from '@/lib/ipc';
import { formatCallTimestamp } from '@/lib/format';
import { useAppStore } from '@/stores/appStore';
import { Modal, SpinnerIcon } from '@/components/ui/Primitives';
import { StatusPill } from '@/components/ui/TierBadge';
import { clientDisplayName } from '@/features/accounts/AccountEntryCard';

export interface SwitchHistoryModalProps {
  open: boolean;
  onClose: () => void;
}

export function SwitchHistoryModal({ open, onClose }: SwitchHistoryModalProps) {
  const switchHistory = useAppStore((s) => s.switchHistory);
  const reloadAllData = useAppStore((s) => s.reloadAllData);
  const showToast = useAppStore((s) => s.showToast);

  const [clearing, setClearing] = useState(false);

  const handleClear = async () => {
    if (switchHistory.length === 0 || clearing) return;
    setClearing(true);
    try {
      await ipc.clearSwitchHistory();
      await reloadAllData();
      showToast('已清空切号审计历史', 'success');
    } catch (err) {
      showToast(`清空失败：${String(err)}`, 'error');
    } finally {
      setClearing(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={`切号审计记录（最近 ${switchHistory.length} / 200 条）`}
      size="lg"
      className="h-[480px] max-w-[660px]"
      headerExtra={
        <button
          type="button"
          disabled={switchHistory.length === 0 || clearing}
          onClick={() => void handleClear()}
          className="inline-flex items-center gap-1 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium transition-colors hover:bg-[color-mix(in_srgb,var(--color-red)_12%,transparent)] disabled:opacity-45"
          style={{
            borderColor: 'color-mix(in srgb, var(--color-red) 32%, transparent)',
            color: 'var(--color-red)',
          }}
        >
          {clearing ? <SpinnerIcon size={11.5} /> : <Trash2 size={11.5} />}
          清空记录
        </button>
      }
      bodyClassName="flex flex-col overflow-hidden"
      footer={
        <button
          type="button"
          onClick={onClose}
          className="rounded-[8px] border px-4 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
            color: 'var(--text-primary)',
          }}
        >
          关闭
        </button>
      }
    >
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        {switchHistory.length === 0 ? (
          <div
            className="flex h-full flex-col items-center justify-center gap-2 rounded-[10px] text-[13px]"
            style={{ backgroundColor: 'var(--bg-well)', color: 'var(--text-secondary)' }}
          >
            <History size={24} strokeWidth={1.5} style={{ color: 'var(--text-tertiary)' }} />
            <span>暂无切号记录</span>
          </div>
        ) : (
          <div className="flex flex-col gap-1.5">
            {switchHistory.map((item) => {
              const hasErr = Boolean(item.errorMessage);
              const tsMs = item.timestamp < 1e12 ? item.timestamp * 1000 : item.timestamp;
              return (
                <div
                  key={item.id}
                  className="flex items-start justify-between gap-3 rounded-[10px] border px-3 py-2.5"
                  style={{
                    backgroundColor: 'var(--bg-well)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span
                        className="truncate text-[13px] font-medium"
                        style={{ color: 'var(--text-primary)' }}
                      >
                        {item.targetEmail} → {clientDisplayName(item.client)}
                      </span>
                      {item.seamlessSwitchAttempted && (
                        <StatusPill
                          text={item.seamlessSwitchSucceeded ? '无感切号' : '回退重启'}
                          tone={item.seamlessSwitchSucceeded ? 'teal' : 'gray'}
                          size="xs"
                        />
                      )}
                    </div>
                    <div
                      className="tabular-nums mt-0.5 text-[11px]"
                      style={{ color: 'var(--text-secondary)' }}
                    >
                      {formatCallTimestamp(tsMs)} · 触发：{item.triggerType} ({item.triggerSource}) ·
                      耗时 {item.totalDurationMs}ms
                    </div>
                    {item.errorMessage && (
                      <div
                        className="mt-1 text-[11px] break-words"
                        style={{ color: 'var(--color-red)' }}
                      >
                        错误 [{item.errorStage ?? 'unknown'}]: {item.errorMessage}
                      </div>
                    )}
                  </div>

                  <div className="mt-0.5 shrink-0">
                    {hasErr ? (
                      <XCircle size={16} style={{ color: 'var(--color-red)' }} />
                    ) : (
                      <CheckCircle2 size={16} style={{ color: 'var(--color-green)' }} />
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </Modal>
  );
}
