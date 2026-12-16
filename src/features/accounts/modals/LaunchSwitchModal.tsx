import { useEffect, useState } from 'react';
import { Copy, Play, RefreshCw, Terminal } from 'lucide-react';
import type { Account, AntigravityLaunchClient } from '@/types/ipc';
import { ipc } from '@/lib/ipc';
import { useAppStore } from '@/stores/appStore';
import { Modal, SegmentedControl, SpinnerIcon } from '@/components/ui/Primitives';
import {
  copyToClipboard,
  formatDisplayEmail,
} from '@/features/accounts/AccountEntryCard';

export interface LaunchSwitchModalProps {
  open: boolean;
  account: Account | null;
  onClose: () => void;
}

const CLIENT_OPTIONS = [
  { value: 'antigravity' as const, label: 'Antigravity Desktop' },
  { value: 'antigravity_ide' as const, label: 'Antigravity IDE' },
  { value: 'cli' as const, label: 'agy CLI' },
];

export function LaunchSwitchModal({ open, account, onClose }: LaunchSwitchModalProps) {
  const config = useAppStore((s) => s.config);
  const currentAccountId = useAppStore((s) => s.currentAccountId);
  const reloadAllData = useAppStore((s) => s.reloadAllData);
  const showToast = useAppStore((s) => s.showToast);

  const [selectedClient, setSelectedClient] = useState<AntigravityLaunchClient>('antigravity');
  const [launchAfterSwitch, setLaunchAfterSwitch] = useState(true);
  const [cliWorkingDir, setCliWorkingDir] = useState('');
  const [isSwitching, setIsSwitching] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [launchOnlyRetry, setLaunchOnlyRetry] = useState(false);

  useEffect(() => {
    if (!open) return;
    setSelectedClient(config?.lastLaunchClient ?? 'antigravity');
    setLaunchAfterSwitch(config?.launchOnSwitch ?? true);
    setCliWorkingDir(config?.lastCliWorkingDir ?? '');
    setIsSwitching(false);
    setErrorMsg(null);
    setLaunchOnlyRetry(false);
  }, [open, account?.id, config?.lastLaunchClient, config?.launchOnSwitch, config?.lastCliWorkingDir]);

  const isCurrentAccount = Boolean(account && account.id === currentAccountId);
  const privacyMode = config?.privacyMode ?? false;

  const handleCopyCliCommand = async () => {
    if (!account) return;
    try {
      const cmd = await ipc.buildCliLaunchCommand(account.id, cliWorkingDir.trim());
      const ok = await copyToClipboard(cmd);
      if (ok) {
        showToast('已复制安全 CLI 启动命令', 'success');
      } else {
        showToast('复制到剪贴板失败', 'error');
      }
    } catch (err) {
      showToast(`生成 CLI 命令失败：${String(err)}`, 'error');
    }
  };

  const handleExecuteSwitch = async () => {
    if (!account || isSwitching) return;
    setIsSwitching(true);
    setErrorMsg(null);
    try {
      const res = await ipc.quickSwitch({
        accountId: account.id,
        client: selectedClient,
        launchAfterSwitch,
        cliWorkingDir: cliWorkingDir.trim() || undefined,
      });
      await reloadAllData();
      if (res.launchOnlyRetryAvailable) {
        setLaunchOnlyRetry(true);
        setErrorMsg(
          res.warnings.length > 0
            ? res.warnings.join('\n')
            : '凭据写入已成功，但启动客户端失败，可点击「仅重试启动」。',
        );
      } else {
        showToast(`已切换至 ${formatDisplayEmail(res.account.email, privacyMode)}`, 'success');
        onClose();
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setIsSwitching(false);
    }
  };

  const handleRetryLaunchOnly = async () => {
    if (isSwitching) return;
    setIsSwitching(true);
    setErrorMsg(null);
    try {
      await ipc.launchCurrentClient(selectedClient, cliWorkingDir.trim() || undefined);
      showToast('已重新启动客户端', 'success');
      onClose();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setIsSwitching(false);
    }
  };

  const primaryLabel = isSwitching
    ? isCurrentAccount
      ? '处理中…'
      : '切换中…'
    : isCurrentAccount
      ? launchAfterSwitch
        ? '重新应用并重启'
        : '仅重新写入凭据'
      : launchAfterSwitch
        ? '切号并启动'
        : '仅切号';

  return (
    <Modal
      open={open && Boolean(account)}
      onClose={() => {
        if (!isSwitching) onClose();
      }}
      title={isCurrentAccount ? '重启 / 切换客户端' : '切换账号并启动客户端'}
      subtitle={
        account ? `目标账号：${formatDisplayEmail(account.email, privacyMode)}` : undefined
      }
      size="sm"
      className="max-w-[468px]"
      footer={
        <>
          <button
            type="button"
            disabled={isSwitching}
            onClick={onClose}
            className="rounded-[8px] border px-3.5 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
              color: 'var(--text-primary)',
            }}
          >
            取消
          </button>

          {launchOnlyRetry ? (
            <button
              type="button"
              disabled={isSwitching}
              onClick={() => void handleRetryLaunchOnly()}
              className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 disabled:opacity-60"
              style={{ backgroundColor: 'var(--color-accent)' }}
            >
              {isSwitching ? (
                <SpinnerIcon size={13} color="#ffffff" />
              ) : (
                <Play size={13} strokeWidth={2.2} />
              )}
              <span>仅重试启动</span>
            </button>
          ) : (
            <button
              type="button"
              disabled={isSwitching}
              onClick={() => void handleExecuteSwitch()}
              className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 disabled:opacity-60"
              style={{ backgroundColor: 'var(--color-accent)' }}
            >
              {isSwitching ? (
                <SpinnerIcon size={13} color="#ffffff" />
              ) : (
                <RefreshCw size={13} strokeWidth={2.2} />
              )}
              <span>{primaryLabel}</span>
            </button>
          )}
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <div className="flex flex-col gap-1.5">
          <label
            className="text-[12px] font-semibold"
            style={{ color: 'var(--text-secondary)' }}
          >
            目标客户端
          </label>
          <SegmentedControl
            options={CLIENT_OPTIONS}
            value={selectedClient}
            onChange={setSelectedClient}
            fullWidth
            ariaLabel="目标客户端"
          />
        </div>

        {selectedClient === 'cli' && (
          <div className="flex flex-col gap-1.5">
            <label
              className="inline-flex items-center gap-1.5 text-[12px] font-semibold"
              style={{ color: 'var(--text-secondary)' }}
            >
              <Terminal size={12.5} />
              CLI 工作目录
            </label>
            <div className="flex items-center gap-2">
              <input
                type="text"
                value={cliWorkingDir}
                onChange={(e) => setCliWorkingDir(e.target.value)}
                placeholder="留空则使用主目录 (~)"
                className="font-mono-code min-w-0 flex-1 rounded-[8px] border px-2.5 py-1.5 text-[12.5px] outline-none focus:border-[var(--color-accent)]"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              />
              <button
                type="button"
                onClick={() => void handleCopyCliCommand()}
                className="inline-flex shrink-0 items-center gap-1.5 rounded-[8px] border px-2.5 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                <Copy size={12.5} />
                复制命令
              </button>
            </div>
          </div>
        )}

        <label className="flex cursor-pointer items-center justify-between gap-3 rounded-[10px] border px-3 py-2.5"
          style={{
            backgroundColor: 'var(--bg-well)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          <span className="text-[12.5px] font-medium" style={{ color: 'var(--text-primary)' }}>
            切换凭据后立即启动 / 重启客户端
          </span>
          <input
            type="checkbox"
            checked={launchAfterSwitch}
            onChange={(e) => setLaunchAfterSwitch(e.target.checked)}
            className="h-4 w-4 accent-[var(--color-accent)]"
          />
        </label>

        {errorMsg && (
          <div
            className="rounded-[9px] border px-3 py-2 text-[12px] whitespace-pre-wrap"
            style={{
              backgroundColor: 'color-mix(in srgb, var(--color-red) 10%, transparent)',
              borderColor: 'color-mix(in srgb, var(--color-red) 28%, transparent)',
              color: 'var(--color-red)',
            }}
          >
            {errorMsg}
          </div>
        )}
      </div>
    </Modal>
  );
}
