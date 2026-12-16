import { useEffect, useState } from 'react';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import {
  Copy,
  Download,
  ExternalLink,
  FileUp,
  FolderSync,
  Globe,
  HardDriveDownload,
  Link2,
  XCircle,
} from 'lucide-react';
import { ipc } from '@/lib/ipc';
import { useAppStore } from '@/stores/appStore';
import { Modal, SegmentedControl, SpinnerIcon } from '@/components/ui/Primitives';
import { copyToClipboard } from '@/features/accounts/AccountEntryCard';

export interface AddAccountModalProps {
  open: boolean;
  onClose: () => void;
}

type AddTab = 'oauth' | 'token' | 'migrate';

const ADD_TABS = [
  { value: 'oauth' as const, label: 'OAuth 授权' },
  { value: 'token' as const, label: 'Token / 批量文本' },
  { value: 'migrate' as const, label: '多源迁移导入' },
];

export function AddAccountModal({ open, onClose }: AddAccountModalProps) {
  const oauthStatus = useAppStore((s) => s.oauthStatus);
  const pendingDeepLink = useAppStore((s) => s.pendingDeepLink);
  const clearPendingDeepLink = useAppStore((s) => s.clearPendingDeepLink);
  const installedBrowsers = useAppStore((s) => s.installedBrowsers);
  const reloadAllData = useAppStore((s) => s.reloadAllData);
  const showToast = useAppStore((s) => s.showToast);

  const [tab, setTab] = useState<AddTab>('oauth');
  const [selectedBrowser, setSelectedBrowser] = useState<string>('');
  const [authUrl, setAuthUrl] = useState<string>('');
  const [manualCallback, setManualCallback] = useState('');
  const [oauthMessage, setOauthMessage] = useState('');
  const [isWaitingOAuth, setIsWaitingOAuth] = useState(false);
  const [submittingCallback, setSubmittingCallback] = useState(false);

  const [batchInput, setBatchInput] = useState('');
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [importMessage, setImportMessage] = useState('');
  const [importErrors, setImportErrors] = useState<string[]>([]);

  // Reset / Deep link pre-fill when opening
  useEffect(() => {
    if (!open) return;
    setImportMessage('');
    setImportErrors([]);
    setOauthMessage('');
    setManualCallback('');
    if (pendingDeepLink) {
      setTab('token');
      setBatchInput(pendingDeepLink.payload ?? pendingDeepLink.importUrl ?? '');
      setImportMessage(
        `已收到来自 ${pendingDeepLink.provider} 的外部导入链接，请确认内容后点击「开始解析导入」。`,
      );
    } else {
      setTab('oauth');
      setBatchInput('');
    }
  }, [open, pendingDeepLink]);

  // React to backend OAuth lifecycle events
  useEffect(() => {
    if (!open || !oauthStatus) return;
    if (oauthStatus.stage === 'started') {
      setIsWaitingOAuth(true);
      if (oauthStatus.authUrl) setAuthUrl(oauthStatus.authUrl);
      setOauthMessage('本地回调服务已就绪，请在浏览器完成 Google 授权（10 分钟超时）…');
    } else if (oauthStatus.stage === 'succeeded') {
      setIsWaitingOAuth(false);
      setOauthMessage('');
      void reloadAllData();
      showToast(
        oauthStatus.account
          ? `OAuth 授权成功：${oauthStatus.account.email}`
          : 'OAuth 授权成功',
        'success',
      );
      onClose();
    } else if (oauthStatus.stage === 'cancelled') {
      setIsWaitingOAuth(false);
      setOauthMessage('已取消 OAuth 授权');
    } else if (oauthStatus.stage === 'failed') {
      setIsWaitingOAuth(false);
      setOauthMessage(`授权未完成：${oauthStatus.error ?? '未知错误'}`);
    }
  }, [open, oauthStatus, reloadAllData, showToast, onClose]);

  const startOAuth = async (copyOnly: boolean) => {
    setIsWaitingOAuth(true);
    setOauthMessage('正在启动双栈本地回调服务…');
    try {
      const res = await ipc.oauthStartLogin(selectedBrowser || undefined);
      setAuthUrl(res.authUrl);
      if (copyOnly) {
        await copyToClipboard(res.authUrl);
        setOauthMessage('授权链接已复制到剪贴板，请粘贴至目标浏览器完成授权…');
        showToast('已复制 OAuth 授权链接', 'success');
      } else {
        setOauthMessage('已在浏览器打开授权页，等待回调（10 分钟超时）…');
      }
    } catch (err) {
      setIsWaitingOAuth(false);
      setOauthMessage(`启动授权失败：${String(err)}`);
    }
  };

  const cancelOAuth = async () => {
    try {
      await ipc.oauthCancelLogin();
    } catch {
      // ignore
    }
    setIsWaitingOAuth(false);
    setOauthMessage('已取消授权');
  };

  const submitManualCallback = async () => {
    const raw = manualCallback.trim();
    if (!raw || submittingCallback) return;
    setSubmittingCallback(true);
    setOauthMessage('正在提交手动回调 URL…');
    try {
      const acc = await ipc.oauthSubmitManualCallback(raw);
      if (acc) {
        await reloadAllData();
        showToast(`OAuth 授权成功：${acc.email}`, 'success');
        onClose();
      } else {
        setOauthMessage('已投递回调，正在交换令牌…');
      }
    } catch (err) {
      setOauthMessage(`提交失败：${String(err)}`);
    } finally {
      setSubmittingCallback(false);
    }
  };

  const applyImportReport = async (
    label: string,
    report: {
      importedCount: number;
      updatedCount: number;
      pendingDraftCount: number;
      skippedCount: number;
      errors: string[];
    },
  ) => {
    await reloadAllData();
    setImportErrors(report.errors);
    const msg = `${label}：新增 ${report.importedCount}，更新 ${report.updatedCount}，待授权草稿 ${report.pendingDraftCount}，跳过 ${report.skippedCount}${
      report.errors.length > 0 ? `，错误 ${report.errors.length}` : ''
    }`;
    setImportMessage(msg);
    if (report.importedCount > 0 || report.updatedCount > 0) {
      showToast(msg, report.errors.length > 0 ? 'warning' : 'success');
    }
  };

  const handleImportText = async () => {
    if (!batchInput.trim() || busyAction) return;
    setBusyAction('text');
    setImportErrors([]);
    try {
      const report = await ipc.importFromText(batchInput);
      if (pendingDeepLink) clearPendingDeepLink();
      await applyImportReport('解析导入完成', report);
    } catch (err) {
      setImportMessage(`导入失败：${String(err)}`);
    } finally {
      setBusyAction(null);
    }
  };

  const handleImportFiles = async () => {
    if (busyAction) return;
    try {
      const picked = await openFileDialog({
        multiple: true,
        title: '选择账号 JSON / 文本文件',
        filters: [{ name: '账号数据文件', extensions: ['json', 'txt', 'csv'] }],
      });
      if (!picked) return;
      const paths = Array.isArray(picked) ? picked : [picked];
      if (paths.length === 0) return;

      setBusyAction('files');
      setImportErrors([]);
      const report = await ipc.importFromFiles(paths);
      await applyImportReport(`多文件导入完成 (${paths.length} 个文件)`, report);
    } catch (err) {
      setImportMessage(`多文件导入失败：${String(err)}`);
    } finally {
      setBusyAction(null);
    }
  };

  const handleMigrate = async (source: 'cockpit' | 'local' | 'legacy') => {
    if (busyAction) return;
    setBusyAction(source);
    setImportErrors([]);
    try {
      if (source === 'cockpit') {
        const report = await ipc.importFromCockpitTools();
        await applyImportReport('只读迁移 ~/.cockpit_tools 完成（原目录零修改）', report);
      } else if (source === 'local') {
        const report = await ipc.importFromLocalClient();
        await applyImportReport('本机客户端账号导入完成', report);
      } else {
        const report = await ipc.importFromLegacyTools();
        await applyImportReport('旧版 ~/.antigravity_tools 导入完成', report);
      }
    } catch (err) {
      setImportMessage(`迁移失败：${String(err)}`);
    } finally {
      setBusyAction(null);
    }
  };

  const handleClose = () => {
    if (pendingDeepLink) clearPendingDeepLink();
    onClose();
  };

  return (
    <Modal
      open={open}
      onClose={handleClose}
      title="添加 / 导入 Antigravity 账号"
      size="md"
      className="max-w-[580px]"
      footer={
        <button
          type="button"
          onClick={handleClose}
          className="rounded-[8px] border px-4 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
            color: 'var(--text-primary)',
          }}
        >
          完成
        </button>
      }
    >
      <div className="flex flex-col gap-4">
        <SegmentedControl
          options={ADD_TABS}
          value={tab}
          onChange={setTab}
          fullWidth
          ariaLabel="添加账号方式"
        />

        {/* Tab 1: OAuth */}
        {tab === 'oauth' && (
          <div className="flex flex-col gap-3.5">
            {installedBrowsers.length > 0 && (
              <div className="flex items-center justify-between gap-3">
                <span
                  className="inline-flex items-center gap-1.5 text-[12px] font-medium"
                  style={{ color: 'var(--text-secondary)' }}
                >
                  <Globe size={13} />
                  授权浏览器
                </span>
                <select
                  value={selectedBrowser}
                  onChange={(e) => setSelectedBrowser(e.target.value)}
                  className="rounded-[7px] border px-2.5 py-1 text-[12px] outline-none"
                  style={{
                    backgroundColor: 'var(--bg-well)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <option value="">系统默认浏览器</option>
                  {installedBrowsers.map((b) => (
                    <option key={b.id} value={b.appPath}>
                      {b.name}
                    </option>
                  ))}
                </select>
              </div>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={isWaitingOAuth}
                onClick={() => void startOAuth(false)}
                className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-2 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 disabled:opacity-60"
                style={{ backgroundColor: 'var(--color-accent)' }}
              >
                {isWaitingOAuth ? (
                  <SpinnerIcon size={13} color="#ffffff" />
                ) : (
                  <ExternalLink size={13} />
                )}
                <span>{isWaitingOAuth ? '监听回调中…' : '一键拉起浏览器授权'}</span>
              </button>

              <button
                type="button"
                disabled={isWaitingOAuth}
                onClick={() => void startOAuth(true)}
                className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-2 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                <Copy size={13} />
                生成授权链接并复制
              </button>

              {isWaitingOAuth && (
                <button
                  type="button"
                  onClick={() => void cancelOAuth()}
                  className="inline-flex items-center gap-1 rounded-[8px] border px-2.5 py-2 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    borderColor: 'color-mix(in srgb, var(--color-red) 30%, transparent)',
                    color: 'var(--color-red)',
                  }}
                >
                  <XCircle size={13} />
                  取消
                </button>
              )}
            </div>

            {oauthMessage && (
              <div
                className="rounded-[9px] border px-3 py-2 text-[12px]"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-secondary)',
                }}
              >
                {oauthMessage}
                {authUrl && (
                  <div className="mt-1.5 flex items-center gap-2">
                    <span className="font-mono-code min-w-0 flex-1 truncate text-[11px]">
                      {authUrl}
                    </span>
                    <button
                      type="button"
                      onClick={async () => {
                        await copyToClipboard(authUrl);
                        showToast('已复制授权链接', 'success');
                      }}
                      className="shrink-0 text-[11px] font-medium hover:underline"
                      style={{ color: 'var(--color-accent)' }}
                    >
                      复制链接
                    </button>
                  </div>
                )}
              </div>
            )}

            <div className="h-px" style={{ backgroundColor: 'var(--border-hairline)' }} />

            <div className="flex flex-col gap-1.5">
              <label
                className="inline-flex items-center gap-1.5 text-[12px] font-semibold"
                style={{ color: 'var(--text-primary)' }}
              >
                <Link2 size={13} style={{ color: 'var(--text-secondary)' }} />
                手动提交回调 URL（可选）
              </label>
              <div className="flex items-center gap-2">
                <input
                  type="text"
                  value={manualCallback}
                  onChange={(e) => setManualCallback(e.target.value)}
                  placeholder="粘贴 http://localhost:.../oauth-callback?code=...&state=..."
                  className="font-mono-code min-w-0 flex-1 rounded-[8px] border px-2.5 py-1.5 text-[12px] outline-none focus:border-[var(--color-accent)]"
                  style={{
                    backgroundColor: 'var(--bg-well)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                />
                <button
                  type="button"
                  disabled={!manualCallback.trim() || submittingCallback}
                  onClick={() => void submitManualCallback()}
                  className="inline-flex shrink-0 items-center gap-1 rounded-[8px] border px-3 py-1.5 text-[12px] font-semibold transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-45"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  {submittingCallback ? <SpinnerIcon size={12} /> : null}
                  提交
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Tab 2: Token / Batch Text / Files */}
        {tab === 'token' && (
          <div className="flex flex-col gap-2.5">
            <p className="text-[12px]" style={{ color: 'var(--text-secondary)' }}>
              支持 Refresh Token (<code className="font-mono-code">1//...</code>)、
              <code className="font-mono-code">----</code> 3~5 列批量文本、简化或完整 Account JSON
            </p>
            <textarea
              rows={8}
              value={batchInput}
              onChange={(e) => setBatchInput(e.target.value)}
              placeholder={'1//0g...\n或 user@gmail.com----1//0g...\n或粘贴 JSON 数组 / 对象'}
              className="font-mono-code w-full resize-none rounded-[10px] border p-3 text-[12px] leading-relaxed outline-none focus:border-[var(--color-accent)]"
              style={{
                backgroundColor: 'var(--bg-well)',
                borderColor: 'var(--border-hairline)',
                color: 'var(--text-primary)',
              }}
            />
            <div className="flex items-center justify-between gap-2">
              <button
                type="button"
                disabled={Boolean(busyAction)}
                onClick={() => void handleImportFiles()}
                className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                {busyAction === 'files' ? <SpinnerIcon size={13} /> : <FileUp size={13} />}
                选择多文件 JSON 导入
              </button>

              <button
                type="button"
                disabled={!batchInput.trim() || Boolean(busyAction)}
                onClick={() => void handleImportText()}
                className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 disabled:opacity-50"
                style={{ backgroundColor: 'var(--color-accent)' }}
              >
                {busyAction === 'text' ? <SpinnerIcon size={13} color="#ffffff" /> : <Download size={13} />}
                开始解析导入
              </button>
            </div>
          </div>
        )}

        {/* Tab 3: Multi-source Migration */}
        {tab === 'migrate' && (
          <div className="flex flex-col gap-2.5">
            <button
              type="button"
              disabled={Boolean(busyAction)}
              onClick={() => void handleMigrate('cockpit')}
              className="flex w-full items-center gap-3 rounded-[11px] px-3.5 py-3 text-left text-white transition-all hover:brightness-105 disabled:opacity-60"
              style={{ backgroundColor: 'var(--color-accent)' }}
            >
              {busyAction === 'cockpit' ? (
                <SpinnerIcon size={16} color="#ffffff" />
              ) : (
                <FolderSync size={16} className="shrink-0" />
              )}
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-semibold">
                  从 ~/.cockpit_tools 一键只读迁移
                </div>
                <div className="text-[11.5px] text-white/80">
                  导入账号 / 分组 / 2FA / 配额历史（原目录零修改）
                </div>
              </div>
            </button>

            <button
              type="button"
              disabled={Boolean(busyAction)}
              onClick={() => void handleMigrate('local')}
              className="flex w-full items-center gap-3 rounded-[11px] border px-3.5 py-3 text-left transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-60"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
                color: 'var(--text-primary)',
              }}
            >
              {busyAction === 'local' ? (
                <SpinnerIcon size={16} />
              ) : (
                <HardDriveDownload size={16} style={{ color: 'var(--color-teal)' }} className="shrink-0" />
              )}
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-semibold">
                  从本机 Antigravity 客户端当前登录导入
                </div>
                <div className="text-[11.5px]" style={{ color: 'var(--text-secondary)' }}>
                  读取 Keychain / 独立回退文件 / IDE state.vscdb 凭据
                </div>
              </div>
            </button>

            <button
              type="button"
              disabled={Boolean(busyAction)}
              onClick={() => void handleMigrate('legacy')}
              className="flex w-full items-center gap-3 rounded-[11px] border px-3.5 py-3 text-left transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-60"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
                color: 'var(--text-primary)',
              }}
            >
              {busyAction === 'legacy' ? (
                <SpinnerIcon size={16} />
              ) : (
                <Download size={16} style={{ color: 'var(--color-purple)' }} className="shrink-0" />
              )}
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-semibold">
                  从旧版 ~/.antigravity_tools 迁移导入
                </div>
                <div className="text-[11.5px]" style={{ color: 'var(--text-secondary)' }}>
                  自动解析旧版多账号数据并安全迁移至本地加密库
                </div>
              </div>
            </button>
          </div>
        )}

        {/* Import feedback */}
        {importMessage && (
          <div
            className="rounded-[9px] border px-3 py-2 text-[12px]"
            style={{
              backgroundColor: 'color-mix(in srgb, var(--color-accent) 9%, transparent)',
              borderColor: 'color-mix(in srgb, var(--color-accent) 26%, transparent)',
              color: 'var(--color-accent)',
            }}
          >
            <p className="font-medium">{importMessage}</p>
            {importErrors.length > 0 && (
              <ul className="mt-1.5 list-disc space-y-0.5 pl-4 text-[11px]" style={{ color: 'var(--color-red)' }}>
                {importErrors.slice(0, 5).map((e, i) => (
                  <li key={i}>{e}</li>
                ))}
                {importErrors.length > 5 && <li>…其余 {importErrors.length - 5} 条错误</li>}
              </ul>
            )}
          </div>
        )}
      </div>
    </Modal>
  );
}
