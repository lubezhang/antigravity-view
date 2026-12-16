import { AlertTriangle, Copy, ExternalLink, Terminal } from 'lucide-react';
import type { Account } from '@/types/ipc';
import { formatCallTimestamp } from '@/lib/format';
import { useAppStore } from '@/stores/appStore';
import { Modal } from '@/components/ui/Primitives';
import { copyToClipboard, openExternalUrl } from '@/features/accounts/AccountEntryCard';

export interface AccountErrorDetailModalProps {
  open: boolean;
  account: Account | null;
  onClose: () => void;
}

function InfoRow({
  label,
  value,
  mono = false,
  url,
  onCopy,
}: {
  label: string;
  value: string;
  mono?: boolean;
  url?: string;
  onCopy?: () => void;
}) {
  return (
    <div className="flex items-start justify-between gap-3 py-1 text-[12px]">
      <span className="shrink-0 font-medium" style={{ color: 'var(--text-secondary)' }}>
        {label}
      </span>
      <div className="flex min-w-0 items-center gap-1.5 text-right">
        <span
          className={`break-all select-text ${mono ? 'font-mono-code text-[11.5px]' : ''}`}
          style={{ color: 'var(--text-primary)' }}
        >
          {value}
        </span>
        {url && (
          <button
            type="button"
            onClick={() => void openExternalUrl(url)}
            title="在浏览器中打开"
            className="inline-flex shrink-0 items-center justify-center rounded p-0.5 hover:bg-[var(--bg-hover)]"
            style={{ color: 'var(--color-accent)' }}
          >
            <ExternalLink size={12} />
          </button>
        )}
        {onCopy && (
          <button
            type="button"
            onClick={onCopy}
            title="复制"
            className="inline-flex shrink-0 items-center justify-center rounded p-0.5 hover:bg-[var(--bg-hover)]"
            style={{ color: 'var(--text-secondary)' }}
          >
            <Copy size={11.5} />
          </button>
        )}
      </div>
    </div>
  );
}

export function AccountErrorDetailModal({
  open,
  account,
  onClose,
}: AccountErrorDetailModalProps) {
  const showToast = useAppStore((s) => s.showToast);

  const copyField = async (label: string, text: string) => {
    const ok = await copyToClipboard(text);
    if (ok) showToast(`已复制${label}`, 'success');
  };

  return (
    <Modal
      open={open && Boolean(account)}
      onClose={onClose}
      title="账号错误与 agy 诊断详情"
      size="md"
      className="max-w-[540px]"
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
      {account && (
        <div className="flex flex-col gap-3.5">
          {/* Account Info */}
          <section
            className="rounded-[11px] border p-3"
            style={{
              backgroundColor: 'var(--bg-well)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <div
              className="mb-1.5 text-[11.5px] font-semibold"
              style={{ color: 'var(--text-secondary)' }}
            >
              账号信息
            </div>
            <InfoRow label="邮箱" value={account.email} />
            <InfoRow
              label="禁用状态"
              value={account.disabled ? account.disabled_reason || '已禁用' : '正常'}
            />
          </section>

          {/* Quota / Risk Error */}
          {account.quota_error && (
            <section
              className="rounded-[11px] border p-3"
              style={{
                backgroundColor: 'color-mix(in srgb, var(--color-orange) 7%, transparent)',
                borderColor: 'color-mix(in srgb, var(--color-orange) 26%, transparent)',
              }}
            >
              <div
                className="mb-1.5 inline-flex items-center gap-1.5 text-[11.5px] font-semibold"
                style={{ color: 'var(--color-orange)' }}
              >
                <AlertTriangle size={13} />
                配额 / 风控错误
              </div>
              <InfoRow label="原因" value={account.quota_error.reason || '—'} />
              {account.quota_error.code != null && (
                <InfoRow label="状态码" value={String(account.quota_error.code)} mono />
              )}
              <InfoRow
                label="记录时间"
                value={formatCallTimestamp(
                  account.quota_error.timestamp < 1e12
                    ? account.quota_error.timestamp * 1000
                    : account.quota_error.timestamp,
                )}
                mono
              />
              <div
                className="mt-2 rounded-[8px] border p-2.5 text-[12px] leading-relaxed break-words select-text"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                {account.quota_error.message}
              </div>

              {account.quota_error.validation_url && (
                <div className="mt-2">
                  <InfoRow
                    label="验证链接"
                    value={account.quota_error.validation_url}
                    mono
                    url={account.quota_error.validation_url}
                    onCopy={() =>
                      void copyField('验证链接', account.quota_error!.validation_url!)
                    }
                  />
                </div>
              )}
              {account.quota_error.appeal_url && (
                <InfoRow
                  label="申诉链接"
                  value={account.quota_error.appeal_url}
                  mono
                  url={account.quota_error.appeal_url}
                  onCopy={() => void copyField('申诉链接', account.quota_error!.appeal_url!)}
                />
              )}
              {account.quota_error.trajectory_id && (
                <InfoRow
                  label="Trajectory ID"
                  value={account.quota_error.trajectory_id}
                  mono
                  onCopy={() =>
                    void copyField('Trajectory ID', account.quota_error!.trajectory_id!)
                  }
                />
              )}
            </section>
          )}

          {/* agy CLI Diagnostics */}
          {account.agy_quota_check?.error && (
            <section
              className="rounded-[11px] border p-3"
              style={{
                backgroundColor: 'var(--bg-well)',
                borderColor: 'var(--border-hairline)',
              }}
            >
              <div
                className="mb-1.5 inline-flex items-center gap-1.5 text-[11.5px] font-semibold"
                style={{ color: 'var(--text-secondary)' }}
              >
                <Terminal size={13} />
                agy CLI 诊断（回退{account.agy_quota_check.fallback_succeeded ? '已成功' : '失败'}）
              </div>
              <InfoRow label="错误类型" value={account.agy_quota_check.error.reason} />
              <InfoRow
                label="CLI 路径"
                value={account.agy_quota_check.error.cli || '—'}
                mono
              />
              <InfoRow
                label="退出码"
                value={
                  account.agy_quota_check.error.exit_code != null
                    ? String(account.agy_quota_check.error.exit_code)
                    : '—'
                }
                mono
              />
              <div
                className="font-mono-code mt-2 max-h-[140px] overflow-y-auto rounded-[8px] border p-2.5 text-[11px] leading-relaxed whitespace-pre-wrap select-text"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                {account.agy_quota_check.error.detail}
              </div>
            </section>
          )}

          {!account.quota_error && !account.agy_quota_check?.error && (
            <div
              className="rounded-[10px] py-6 text-center text-[12.5px]"
              style={{ backgroundColor: 'var(--bg-well)', color: 'var(--text-secondary)' }}
            >
              当前账号暂无错误记录
            </div>
          )}
        </div>
      )}
    </Modal>
  );
}
