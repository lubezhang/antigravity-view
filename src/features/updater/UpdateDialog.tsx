import { Fragment, useState, type ReactNode } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Sparkles,
  XCircle,
} from 'lucide-react';

import { Modal, SpinnerIcon } from '@/components/ui/Primitives';
import { StatusPill } from '@/components/ui/TierBadge';
import { useAppStore } from '@/stores/appStore';
import { useUpdaterStore } from '@/stores/updaterStore';

const INSTALL_SH_CMD =
  'curl -fsSL https://raw.githubusercontent.com/lubezhang/antigravity-view/main/scripts/install.sh | bash';

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '0 B';
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

function formatReleaseDate(raw?: string): string | null {
  if (!raw) return null;
  const parsed = new Date(raw);
  if (Number.isNaN(parsed.getTime())) return raw;
  return parsed.toLocaleDateString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  });
}

function renderInlineMarkdown(line: string): ReactNode[] {
  const parts: ReactNode[] = [];
  const regex = /(\*\*[^*]+\*\*|`[^`]+`)/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let keyIdx = 0;

  while ((match = regex.exec(line)) !== null) {
    if (match.index > lastIndex) {
      parts.push(line.slice(lastIndex, match.index));
    }
    const token = match[0];
    if (token.startsWith('**') && token.endsWith('**')) {
      parts.push(
        <strong key={keyIdx++} className="font-semibold" style={{ color: 'var(--text-primary)' }}>
          {token.slice(2, -2)}
        </strong>,
      );
    } else if (token.startsWith('`') && token.endsWith('`')) {
      parts.push(
        <code
          key={keyIdx++}
          className="font-mono-code rounded-[5px] px-1 py-0.5 text-[11.5px]"
          style={{
            backgroundColor: 'var(--bg-pill)',
            color: 'var(--text-primary)',
          }}
        >
          {token.slice(1, -1)}
        </code>,
      );
    }
    lastIndex = match.index + token.length;
  }

  if (lastIndex < line.length) {
    parts.push(line.slice(lastIndex));
  }
  return parts;
}

function ReleaseNotesView({ markdown }: { markdown: string }) {
  const lines = markdown.split(/\r?\n/);
  const nodes: ReactNode[] = [];
  let listItems: string[] = [];

  const flushList = (keyPrefix: string) => {
    if (listItems.length === 0) return;
    nodes.push(
      <ul key={`${keyPrefix}-ul`} className="my-1.5 flex flex-col gap-1 pl-4">
        {listItems.map((item, idx) => (
          <li
            key={idx}
            className="list-disc text-[12.5px] leading-[1.55]"
            style={{ color: 'var(--text-secondary)' }}
          >
            {renderInlineMarkdown(item)}
          </li>
        ))}
      </ul>,
    );
    listItems = [];
  };

  lines.forEach((rawLine, idx) => {
    const trimmed = rawLine.trim();
    if (!trimmed) {
      flushList(`blank-${idx}`);
      return;
    }
    if (trimmed.startsWith('### ') || trimmed.startsWith('## ')) {
      flushList(`h-${idx}`);
      const text = trimmed.replace(/^#{2,3}\s+/, '');
      nodes.push(
        <h4
          key={`h-${idx}`}
          className="mt-2.5 mb-1 text-[12.5px] font-semibold first:mt-0"
          style={{ color: 'var(--text-primary)' }}
        >
          {text}
        </h4>,
      );
      return;
    }
    if (trimmed.startsWith('- ') || trimmed.startsWith('* ')) {
      listItems.push(trimmed.slice(2));
      return;
    }
    flushList(`p-${idx}`);
    nodes.push(
      <p
        key={`p-${idx}`}
        className="my-1 text-[12.5px] leading-[1.55]"
        style={{ color: 'var(--text-secondary)' }}
      >
        {renderInlineMarkdown(trimmed)}
      </p>,
    );
  });
  flushList('end');

  return <div className="flex flex-col">{nodes}</div>;
}

export function UpdateDialog() {
  const open = useUpdaterStore((s) => s.dialogOpen);
  const setOpen = useUpdaterStore((s) => s.setDialogOpen);
  const state = useUpdaterStore((s) => s.state);
  const currentVersion = useUpdaterStore((s) => s.currentVersion);
  const targetPlatform = useUpdaterStore((s) => s.targetPlatform);
  const effectiveProxySummary = useUpdaterStore((s) => s.effectiveProxySummary);
  const releasePageUrl = useUpdaterStore((s) => s.releasePageUrl);

  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const startDownload = useUpdaterStore((s) => s.startDownload);
  const cancelDownload = useUpdaterStore((s) => s.cancelDownload);
  const installAndRestart = useUpdaterStore((s) => s.installAndRestart);
  const skipCurrentVersion = useUpdaterStore((s) => s.skipCurrentVersion);
  const remindLater = useUpdaterStore((s) => s.remindLater);
  const openInstallerDir = useUpdaterStore((s) => s.openInstallerDir);
  const restartApp = useUpdaterStore((s) => s.restartApp);

  const showToast = useAppStore((s) => s.showToast);
  const setShowSettings = useAppStore((s) => s.setShowSettings);

  const [showErrorDetail, setShowErrorDetail] = useState(false);

  const info =
    state.status === 'updateAvailable' ||
    state.status === 'downloading' ||
    state.status === 'readyToInstall' ||
    state.status === 'installing'
      ? state.info
      : state.status === 'error'
        ? state.info
        : undefined;

  const targetReleaseUrl = info?.releasePageUrl || releasePageUrl;

  const handleOpenManualDownload = async () => {
    try {
      await openUrl(targetReleaseUrl);
    } catch (err) {
      showToast(`无法打开浏览器：${String(err)}`, 'error');
    }
  };

  const handleCopyInstallSh = async () => {
    try {
      await writeText(INSTALL_SH_CMD);
      showToast('已复制终端一键升级命令，请在终端粘贴执行', 'success');
    } catch (err) {
      showToast(`复制失败：${String(err)}`, 'error');
    }
  };

  const releaseDateText = formatReleaseDate(info?.releaseDate);

  return (
    <Modal
      open={open}
      onClose={() => setOpen(false)}
      title="应用更新"
      size="lg"
      className="!max-w-[560px]"
    >
      <div className="flex flex-col gap-3.5">
        {/* Version Banner */}
        <div
          className="flex flex-wrap items-center justify-between gap-2.5 rounded-[13px] border px-3.5 py-3"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          <div className="flex items-center gap-2.5">
            <span
              className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-[10px]"
              style={{
                background:
                  'linear-gradient(135deg, color-mix(in srgb, var(--color-accent) 22%, transparent), color-mix(in srgb, var(--color-purple) 14%, transparent))',
                color: 'var(--color-accent)',
              }}
            >
              {state.status === 'readyToInstall' ? (
                <ShieldCheck size={18} strokeWidth={2} />
              ) : state.status === 'error' ? (
                <AlertTriangle size={18} strokeWidth={2} style={{ color: 'var(--color-orange)' }} />
              ) : (
                <Sparkles size={18} strokeWidth={2} />
              )}
            </span>
            <div className="flex flex-col gap-0.5">
              <div className="flex items-center gap-1.5 text-[13.5px] font-semibold">
                <span className="tabular-nums">v{currentVersion}</span>
                {info && (
                  <Fragment>
                    <ArrowRight size={13} style={{ color: 'var(--text-tertiary)' }} />
                    <span className="tabular-nums" style={{ color: 'var(--color-accent)' }}>
                      v{info.latestVersion}
                    </span>
                  </Fragment>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-1.5 text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
                <span>{targetPlatform}</span>
                {releaseDateText && (
                  <>
                    <span>·</span>
                    <span className="tabular-nums">发布于 {releaseDateText}</span>
                  </>
                )}
                <span>·</span>
                <span>网络：{effectiveProxySummary}</span>
              </div>
            </div>
          </div>

          <div>
            {state.status === 'checking' && <StatusPill tone="blue" text="检查中…" />}
            {state.status === 'upToDate' && <StatusPill tone="green" text="已是最新" />}
            {state.status === 'updateAvailable' && <StatusPill tone="blue" text="发现新版本" />}
            {state.status === 'downloading' && (
              <StatusPill
                tone="purple"
                text={
                  state.progress.percent != null
                    ? `下载中 ${Math.round(state.progress.percent)}%`
                    : '下载中…'
                }
              />
            )}
            {state.status === 'readyToInstall' && <StatusPill tone="green" text="已验签就绪" />}
            {state.status === 'installing' && <StatusPill tone="purple" text="正在安装…" />}
            {state.status === 'error' && <StatusPill tone="red" text="更新受阻" />}
          </div>
        </div>

        {/* Checking / UpToDate / Idle States */}
        {state.status === 'checking' && (
          <div
            className="flex items-center justify-center gap-2.5 rounded-[12px] border py-8 text-[13px]"
            style={{
              backgroundColor: 'var(--bg-well)',
              borderColor: 'var(--border-hairline)',
              color: 'var(--text-secondary)',
            }}
          >
            <SpinnerIcon size={15} color="var(--color-accent)" />
            <span>正在从 GitHub Releases 检查最新版本…</span>
          </div>
        )}

        {(state.status === 'idle' || state.status === 'upToDate') && (
          <div
            className="flex flex-col items-center gap-2 rounded-[12px] border py-7 text-center"
            style={{
              backgroundColor: 'var(--bg-well)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <CheckCircle2 size={24} style={{ color: 'var(--color-green)' }} />
            <div className="text-[13.5px] font-medium" style={{ color: 'var(--text-primary)' }}>
              当前已是最新版本 v{currentVersion}
            </div>
            <p className="text-[12px]" style={{ color: 'var(--text-tertiary)' }}>
              所有更新包均使用 minisign 非对称公钥本地离线验签
            </p>
          </div>
        )}

        {/* Release Notes (shown whenever update metadata is available) */}
        {info && (
          <div
            className="flex flex-col gap-1.5 rounded-[12px] border p-3.5"
            style={{
              backgroundColor: 'var(--bg-well)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <div className="flex items-center justify-between">
              <span className="text-[11.5px] font-semibold" style={{ color: 'var(--text-secondary)' }}>
                更新内容
              </span>
              <button
                type="button"
                onClick={() => void handleOpenManualDownload()}
                className="inline-flex items-center gap-1 text-[11px] font-medium transition-opacity hover:opacity-80"
                style={{ color: 'var(--color-accent)' }}
              >
                <span>查看完整 Release</span>
                <ExternalLink size={11} />
              </button>
            </div>
            <div className="max-h-[210px] overflow-y-auto pr-1">
              <ReleaseNotesView markdown={info.releaseNotes} />
            </div>
          </div>
        )}

        {/* Download Progress */}
        {state.status === 'downloading' && (
          <div
            className="flex flex-col gap-2 rounded-[12px] border p-3.5"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <div className="flex items-center justify-between text-[12px]">
              <span className="tabular-nums font-medium" style={{ color: 'var(--text-primary)' }}>
                {formatBytes(state.progress.downloadedBytes)}
                {state.progress.totalBytes != null
                  ? ` / ${formatBytes(state.progress.totalBytes)}`
                  : ''}
              </span>
              <span className="tabular-nums" style={{ color: 'var(--text-secondary)' }}>
                {state.progress.speedBytesPerSec > 0
                  ? `${formatBytes(state.progress.speedBytesPerSec)}/s`
                  : '计算速率中…'}
                {state.progress.percent != null ? ` · ${state.progress.percent.toFixed(1)}%` : ''}
              </span>
            </div>
            <div
              className="h-[6px] w-full overflow-hidden rounded-full"
              style={{ backgroundColor: 'var(--bg-pill)' }}
            >
              <div
                className="h-full rounded-full transition-all duration-200"
                style={{
                  width: `${Math.max(4, Math.min(100, state.progress.percent ?? 15))}%`,
                  backgroundImage: 'var(--grad-brand)',
                }}
              />
            </div>
            <span className="text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
              可关闭弹窗或最小化至托盘，下载将在后台持续进行并在完成后通知您
            </span>
          </div>
        )}

        {/* Ready To Install Verification Digest */}
        {state.status === 'readyToInstall' && (
          <div
            className="flex flex-col gap-1 rounded-[12px] border px-3.5 py-2.5"
            style={{
              backgroundColor: 'color-mix(in srgb, var(--color-green) 8%, var(--bg-card))',
              borderColor: 'color-mix(in srgb, var(--color-green) 32%, var(--border-hairline))',
            }}
          >
            <div className="flex items-center gap-1.5 text-[12.5px] font-medium" style={{ color: 'var(--color-green)' }}>
              <ShieldCheck size={14} />
              <span>安装包已下载并通过 minisign 安全签名校验</span>
            </div>
            <div className="font-mono-code truncate text-[10.5px]" style={{ color: 'var(--text-tertiary)' }}>
              SHA-256: {state.sha256}
            </div>
          </div>
        )}

        {/* Installing */}
        {state.status === 'installing' && (
          <div
            className="flex items-center gap-2.5 rounded-[12px] border px-3.5 py-3 text-[12.5px]"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
              color: 'var(--text-primary)',
            }}
          >
            <SpinnerIcon size={14} color="var(--color-accent)" />
            <span>正在有序停止后台服务并安装新版本，应用即将自动重启…</span>
          </div>
        )}

        {/* Error Card & Targeted Recovery Actions */}
        {state.status === 'error' && (
          <div
            className="flex flex-col gap-2.5 rounded-[12px] border p-3.5"
            style={{
              backgroundColor: 'color-mix(in srgb, var(--color-red) 7%, var(--bg-card))',
              borderColor: 'color-mix(in srgb, var(--color-red) 28%, var(--border-hairline))',
            }}
          >
            <div className="flex items-start gap-2">
              <AlertTriangle
                size={16}
                className="mt-0.5 shrink-0"
                style={{ color: 'var(--color-red)' }}
              />
              <div className="min-w-0 flex-1">
                <div className="text-[12.5px] font-medium leading-[1.45]" style={{ color: 'var(--text-primary)' }}>
                  {state.error.message}
                </div>
                {state.error.detail && (
                  <button
                    type="button"
                    onClick={() => setShowErrorDetail((v) => !v)}
                    className="mt-1 inline-flex items-center gap-1 text-[11px]"
                    style={{ color: 'var(--text-tertiary)' }}
                  >
                    <span>{showErrorDetail ? '收起技术详情' : '查看技术详情'}</span>
                    {showErrorDetail ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
                  </button>
                )}
                {showErrorDetail && state.error.detail && (
                  <pre
                    className="font-mono-code mt-1.5 max-h-[96px] overflow-auto rounded-[8px] p-2 text-[10.5px] whitespace-pre-wrap break-all"
                    style={{
                      backgroundColor: 'var(--bg-well)',
                      color: 'var(--text-secondary)',
                    }}
                  >
                    {state.error.detail}
                  </pre>
                )}
              </div>
            </div>

            {state.error.fallbackAction === 'copy_install_sh' && (
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => void handleCopyInstallSh()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-white transition-all active:scale-95"
                  style={{ backgroundColor: 'var(--color-accent)' }}
                >
                  <Copy size={12.5} />
                  <span>复制终端一键升级命令 (install.sh)</span>
                </button>
              </div>
            )}

            {state.error.fallbackAction === 'close_sidecar' && (
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => void installAndRestart(true)}
                  className="inline-flex items-center gap-1.5 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-white transition-all active:scale-95"
                  style={{ backgroundColor: 'var(--color-accent)' }}
                >
                  <RotateCcw size={12.5} />
                  <span>关闭后台 CLI / MCP 并继续安装</span>
                </button>
              </div>
            )}

            {state.error.fallbackAction === 'open_settings_network' && (
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => {
                    setOpen(false);
                    setShowSettings(true, 'backup');
                  }}
                  className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <span>前往设置开启全局外连</span>
                </button>
              </div>
            )}

            {state.error.fallbackAction === 'open_installer_dir' && (
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => void openInstallerDir()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-white transition-all active:scale-95"
                  style={{ backgroundColor: 'var(--color-accent)' }}
                >
                  <FolderOpen size={12.5} />
                  <span>打开安装包目录手动安装</span>
                </button>
                <button
                  type="button"
                  onClick={() => void restartApp()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <RotateCcw size={12.5} />
                  <span>重启应用恢复服务</span>
                </button>
              </div>
            )}
          </div>
        )}

        {/* Footer Actions */}
        <div
          className="flex flex-wrap items-center justify-between gap-2 border-t pt-3"
          style={{ borderColor: 'var(--border-hairline)' }}
        >
          <div className="flex items-center gap-2">
            {state.status === 'updateAvailable' && (
              <>
                <button
                  type="button"
                  onClick={() => void skipCurrentVersion()}
                  className="text-[12px] transition-opacity hover:opacity-80"
                  style={{ color: 'var(--text-tertiary)' }}
                >
                  忽略此版本
                </button>
                <span style={{ color: 'var(--border-strong)' }}>·</span>
              </>
            )}
            <button
              type="button"
              onClick={() => void handleOpenManualDownload()}
              className="inline-flex items-center gap-1 text-[12px] transition-opacity hover:opacity-80"
              style={{ color: 'var(--text-secondary)' }}
            >
              <span>前往 GitHub 手动下载</span>
              <ExternalLink size={11.5} />
            </button>
          </div>

          <div className="flex items-center gap-2">
            {(state.status === 'idle' || state.status === 'upToDate') && (
              <button
                type="button"
                onClick={() => void checkForUpdates(true, true)}
                className="inline-flex items-center gap-1.5 rounded-[8px] border px-3.5 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                style={{
                  backgroundColor: 'var(--bg-card)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              >
                <RefreshCw size={13} />
                <span>重新检查</span>
              </button>
            )}

            {state.status === 'updateAvailable' && (
              <>
                <button
                  type="button"
                  onClick={() => void remindLater(24)}
                  className="rounded-[8px] border px-3 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  稍后提醒
                </button>
                <button
                  type="button"
                  onClick={() => void startDownload()}
                  className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-medium text-white transition-all active:scale-95"
                  style={{ backgroundColor: 'var(--color-accent)' }}
                >
                  <Download size={13.5} />
                  <span>立即下载</span>
                </button>
              </>
            )}

            {state.status === 'downloading' && (
              <>
                <button
                  type="button"
                  onClick={() => void cancelDownload()}
                  className="inline-flex items-center gap-1 rounded-[8px] border px-3 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[rgba(255,59,48,0.1)]"
                  style={{
                    borderColor: 'color-mix(in srgb, var(--color-red) 35%, var(--border-hairline))',
                    color: 'var(--color-red)',
                  }}
                >
                  <XCircle size={13} />
                  <span>取消下载</span>
                </button>
                <button
                  type="button"
                  onClick={() => setOpen(false)}
                  className="rounded-[8px] border px-3 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  后台下载
                </button>
              </>
            )}

            {state.status === 'readyToInstall' && (
              <>
                <button
                  type="button"
                  onClick={() => setOpen(false)}
                  className="rounded-[8px] border px-3 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-primary)',
                  }}
                >
                  稍后重启
                </button>
                <button
                  type="button"
                  onClick={() => void installAndRestart(false)}
                  className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-medium text-white transition-all active:scale-95"
                  style={{ backgroundColor: 'var(--color-accent)' }}
                >
                  <RotateCcw size={13.5} />
                  <span>立即重启并安装</span>
                </button>
              </>
            )}

            {state.status === 'error' && state.error.recoverable && (
              <button
                type="button"
                onClick={() =>
                  info ? void startDownload() : void checkForUpdates(true, true)
                }
                className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-medium text-white transition-all active:scale-95"
                style={{ backgroundColor: 'var(--color-accent)' }}
              >
                <RefreshCw size={13} />
                <span>重试</span>
              </button>
            )}
          </div>
        </div>
      </div>
    </Modal>
  );
}
