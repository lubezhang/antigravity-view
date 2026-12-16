import { useCallback, useEffect, useMemo, useState } from 'react';
import { save as saveFileDialog } from '@tauri-apps/plugin-dialog';
import {
  AlertCircle,
  Check,
  Copy,
  Download,
  Eye,
  EyeOff,
  KeyRound,
  RefreshCw,
  Save,
  Search,
  Upload,
  X,
} from 'lucide-react';
import type {
  ExtractedRefreshToken,
  RefreshTokenExportFormat,
  RefreshTokenSource,
} from '@/types/ipc';
import { ipc } from '@/lib/ipc';
import { maskRefreshToken } from '@/lib/format';
import { useAppStore } from '@/stores/appStore';
import { AccountAvatar } from '@/components/icons/AccountAvatar';
import { Modal, SegmentedControl, SpinnerIcon } from '@/components/ui/Primitives';
import { StatusPill, TierBadge, type PillTone } from '@/components/ui/TierBadge';
import { copyToClipboard } from '@/features/accounts/AccountEntryCard';

export interface RefreshTokenExtractorModalProps {
  open: boolean;
  targetAccountIds: string[] | null;
  onClose: () => void;
}

const FORMAT_OPTIONS = [
  { value: 'email_and_token' as const, label: '邮箱 + RT' },
  { value: 'token_only' as const, label: '仅 RT' },
  { value: 'json' as const, label: 'JSON' },
];

function sourceDisplayName(source: RefreshTokenSource): string {
  switch (source) {
    case 'account_store':
      return '账号库';
    case 'local_standalone_fallback':
      return '本机回退文件';
    case 'local_cli_fallback':
      return 'agy CLI';
    case 'local_ide_state_db':
      return 'IDE 数据库';
    case 'local_keychain':
      return 'Keychain';
    case 'missing':
      return '缺失';
  }
}

function sourceTone(source: RefreshTokenSource): PillTone {
  switch (source) {
    case 'account_store':
      return 'blue';
    case 'missing':
      return 'orange';
    default:
      return 'purple';
  }
}

function isRecoveredFromLocal(item: ExtractedRefreshToken): boolean {
  return (
    item.refreshToken.trim().length > 0 &&
    item.source !== 'account_store' &&
    item.source !== 'missing'
  );
}

function formatExportText(
  items: ExtractedRefreshToken[],
  format: RefreshTokenExportFormat,
): string {
  const valid = items.filter((i) => i.refreshToken.trim().length > 0);
  if (valid.length === 0) return '';
  if (format === 'token_only') {
    return valid.map((i) => i.refreshToken.trim()).join('\n');
  }
  if (format === 'json') {
    return JSON.stringify(
      valid.map((i) => ({
        email: i.email,
        refresh_token: i.refreshToken.trim(),
        tier: i.tier.label,
        source: i.source,
      })),
      null,
      2,
    );
  }
  return valid.map((i) => `${i.email}----${i.refreshToken.trim()}`).join('\n');
}

export function RefreshTokenExtractorModal({
  open,
  targetAccountIds,
  onClose,
}: RefreshTokenExtractorModalProps) {
  const accounts = useAppStore((s) => s.accounts);
  const showToast = useAppStore((s) => s.showToast);

  const [items, setItems] = useState<ExtractedRefreshToken[]>([]);
  const [loading, setLoading] = useState(false);
  const [scanningLocal, setScanningLocal] = useState(false);
  const [usedKeychainScan, setUsedKeychainScan] = useState(false);
  const [searchText, setSearchText] = useState('');
  const [onlyWithToken, setOnlyWithToken] = useState(false);
  const [revealAll, setRevealAll] = useState(false);
  const [revealedIds, setRevealedIds] = useState<Set<string>>(() => new Set());
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [copiedAll, setCopiedAll] = useState(false);
  const [persistingId, setPersistingId] = useState<string | null>(null);
  const [exportFormat, setExportFormat] = useState<RefreshTokenExportFormat>('email_and_token');

  const runExtraction = useCallback(
    async (includeLocalFallback: boolean, includeKeychain: boolean) => {
      setLoading(true);
      try {
        const res = await ipc.extractRefreshTokens({
          accountIds: targetAccountIds && targetAccountIds.length > 0 ? targetAccountIds : null,
          includeLocalFallback,
          includeKeychain,
        });
        setItems(res);
        return res;
      } catch (err) {
        showToast(`提取 Refresh Token 失败：${String(err)}`, 'error');
        return [];
      } finally {
        setLoading(false);
      }
    },
    [targetAccountIds, showToast],
  );

  useEffect(() => {
    if (!open) return;
    setSearchText('');
    setOnlyWithToken(false);
    setRevealAll(false);
    setRevealedIds(new Set());
    setUsedKeychainScan(false);
    void runExtraction(true, false);
  }, [open, targetAccountIds, runExtraction]);

  // Refresh when underlying account store updates while open
  useEffect(() => {
    if (!open) return;
    void runExtraction(true, usedKeychainScan);
  }, [accounts.length]); // eslint-disable-line react-hooks/exhaustive-deps

  const filteredItems = useMemo(() => {
    const q = searchText.trim().toLowerCase();
    return items.filter((item) => {
      const hasToken = item.refreshToken.trim().length > 0;
      if (onlyWithToken && !hasToken) return false;
      if (!q) return true;
      return (
        item.email.toLowerCase().includes(q) ||
        (item.name ?? '').toLowerCase().includes(q) ||
        item.tags.some((t) => t.toLowerCase().includes(q)) ||
        item.refreshToken.toLowerCase().includes(q)
      );
    });
  }, [items, searchText, onlyWithToken]);

  const validCount = useMemo(
    () => items.filter((i) => i.refreshToken.trim().length > 0).length,
    [items],
  );
  const missingCount = items.length - validCount;
  const recoveredCount = useMemo(
    () => items.filter((i) => isRecoveredFromLocal(i)).length,
    [items],
  );
  const filteredValidItems = useMemo(
    () => filteredItems.filter((i) => i.refreshToken.trim().length > 0),
    [filteredItems],
  );

  const handleScanLocalWithKeychain = async () => {
    if (scanningLocal) return;
    setScanningLocal(true);
    setUsedKeychainScan(true);
    try {
      const extracted = await runExtraction(true, true);
      const recovered = extracted.filter((i) => isRecoveredFromLocal(i)).length;
      if (recovered > 0) {
        showToast(`已从本机凭据补提到 ${recovered} 个账号的 RT`, 'success');
      } else {
        showToast('未在本机凭据中找到可匹配缺失账号的 RT', 'info');
      }
    } finally {
      setScanningLocal(false);
    }
  };

  const handlePersistRecovered = async (item: ExtractedRefreshToken) => {
    if (persistingId) return;
    setPersistingId(item.accountId);
    try {
      await ipc.persistRecoveredRt(item.accountId, item.refreshToken);
      await runExtraction(true, usedKeychainScan);
    } catch (err) {
      showToast(`写回账号库失败：${String(err)}`, 'error');
    } finally {
      setPersistingId(null);
    }
  };

  const handleCopySingle = async (item: ExtractedRefreshToken) => {
    const rt = item.refreshToken.trim();
    if (!rt) return;
    const ok = await copyToClipboard(rt);
    if (!ok) return;
    setCopiedId(item.accountId);
    showToast(`已复制 ${item.email} 的 RT`, 'success');
    window.setTimeout(() => {
      setCopiedId((cur) => (cur === item.accountId ? null : cur));
    }, 1400);
  };

  const handleCopyAll = async () => {
    const text = formatExportText(filteredValidItems, exportFormat);
    if (!text) return;
    const ok = await copyToClipboard(text);
    if (!ok) return;
    setCopiedAll(true);
    const fmtLabel = FORMAT_OPTIONS.find((f) => f.value === exportFormat)?.label ?? exportFormat;
    showToast(`已按「${fmtLabel}」格式复制 ${filteredValidItems.length} 条 RT`, 'success');
    window.setTimeout(() => setCopiedAll(false), 1600);
  };

  const handleExportToFile = async () => {
    if (filteredValidItems.length === 0) return;
    const ext = exportFormat === 'json' ? 'json' : 'txt';
    try {
      const targetPath = await saveFileDialog({
        title: '导出 Refresh Token',
        defaultPath: `antigravity-refresh-tokens.${ext}`,
        filters: [
          exportFormat === 'json'
            ? { name: 'JSON', extensions: ['json'] }
            : { name: 'Text', extensions: ['txt'] },
        ],
      });
      if (!targetPath) return;
      const count = await ipc.exportRefreshTokens({
        itemsOrIds: filteredValidItems,
        format: exportFormat,
        targetPath,
      });
      showToast(`已导出 ${count} 条 RT（权限 0600）`, 'success');
    } catch (err) {
      showToast(`导出文件失败：${String(err)}`, 'error');
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      size="xl"
      className="h-[580px] max-w-[780px]"
      title={
        <div className="flex flex-wrap items-center gap-2">
          <span
            className="inline-flex h-8 w-8 items-center justify-center rounded-[9px]"
            style={{
              color: 'var(--color-purple)',
              backgroundColor: 'color-mix(in srgb, var(--color-purple) 14%, transparent)',
            }}
          >
            <KeyRound size={16} strokeWidth={2.2} />
          </span>
          <span>
            {targetAccountIds && targetAccountIds.length > 0
              ? '提取已选账号 Refresh Token (RT)'
              : '提取全部账号 Refresh Token (RT)'}
          </span>
          <StatusPill
            text={`已提取 ${validCount}/${items.length}`}
            tone={validCount === items.length && items.length > 0 ? 'green' : 'blue'}
            size="sm"
          />
          {missingCount > 0 && <StatusPill text={`缺失 ${missingCount}`} tone="orange" size="sm" />}
          {recoveredCount > 0 && (
            <StatusPill text={`本机补提 ${recoveredCount}`} tone="purple" size="sm" />
          )}
        </div>
      }
      subtitle="默认脱敏展示以防旁窥；支持单条/全量明文查看、一键复制与按格式导出。"
      bodyClassName="flex flex-col gap-3 overflow-hidden"
      footer={
        <div className="flex w-full flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <span className="text-[12px]" style={{ color: 'var(--text-secondary)' }}>
              导出格式
            </span>
            <SegmentedControl
              options={FORMAT_OPTIONS}
              value={exportFormat}
              onChange={setExportFormat}
              size="sm"
              ariaLabel="RT 导出格式"
            />
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={filteredValidItems.length === 0}
              onClick={() => void handleExportToFile()}
              className="inline-flex items-center gap-1.5 rounded-[8px] border px-3 py-1.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-45"
              style={{
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
                color: 'var(--text-primary)',
              }}
            >
              <Upload size={12.5} />
              导出文件…
            </button>

            <button
              type="button"
              disabled={filteredValidItems.length === 0}
              onClick={() => void handleCopyAll()}
              className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 disabled:opacity-45"
              style={{
                backgroundColor: copiedAll ? 'var(--color-green)' : 'var(--color-accent)',
              }}
            >
              {copiedAll ? <Check size={13} strokeWidth={2.5} /> : <Copy size={13} />}
              <span>
                {copiedAll
                  ? `已复制 ${filteredValidItems.length} 条 RT`
                  : `复制全部 RT (${filteredValidItems.length})`}
              </span>
            </button>
          </div>
        </div>
      }
    >
      {/* Control Bar */}
      <div className="flex shrink-0 flex-wrap items-center gap-2">
        <div
          className="flex h-[30px] min-w-[200px] flex-1 items-center gap-1.5 rounded-[8px] border px-2.5"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          <Search size={12.5} style={{ color: 'var(--text-secondary)' }} className="shrink-0" />
          <input
            type="text"
            value={searchText}
            onChange={(e) => setSearchText(e.target.value)}
            placeholder="搜索邮箱、标签或 RT 片段…"
            className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-[var(--text-tertiary)]"
            style={{ color: 'var(--text-primary)' }}
          />
          {searchText && (
            <button
              type="button"
              onClick={() => setSearchText('')}
              style={{ color: 'var(--text-tertiary)' }}
            >
              <X size={13} />
            </button>
          )}
        </div>

        <label
          className="inline-flex cursor-pointer items-center gap-1.5 text-[12px] select-none"
          style={{ color: 'var(--text-secondary)' }}
        >
          <input
            type="checkbox"
            checked={onlyWithToken}
            onChange={(e) => setOnlyWithToken(e.target.checked)}
            className="h-3.5 w-3.5 accent-[var(--color-accent)]"
          />
          仅看有效 RT
        </label>

        <button
          type="button"
          onClick={() => {
            setRevealAll((prev) => {
              if (prev) setRevealedIds(new Set());
              return !prev;
            });
          }}
          className="inline-flex h-[30px] items-center gap-1.5 rounded-[8px] border px-2.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
            color: 'var(--text-primary)',
          }}
        >
          {revealAll ? <EyeOff size={12.5} /> : <Eye size={12.5} />}
          {revealAll ? '全部脱敏' : '全部显示明文'}
        </button>

        {missingCount > 0 && (
          <button
            type="button"
            disabled={scanningLocal}
            onClick={() => void handleScanLocalWithKeychain()}
            title="尝试从本机回退文件、agy CLI、IDE state.vscdb 及 macOS Keychain 精准补提缺失的 RT"
            className="inline-flex h-[30px] items-center gap-1.5 rounded-[8px] border px-2.5 text-[12px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-55"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'color-mix(in srgb, var(--color-purple) 34%, transparent)',
              color: 'var(--color-purple)',
            }}
          >
            {scanningLocal ? (
              <SpinnerIcon size={12.5} variant="refresh" color="var(--color-purple)" />
            ) : (
              <RefreshCw size={12.5} />
            )}
            {scanningLocal ? '补提中…' : '从本机补提'}
          </button>
        )}
      </div>

      {/* List */}
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain pr-0.5">
        {loading && items.length === 0 ? (
          <div
            className="flex h-full items-center justify-center gap-2 text-[13px]"
            style={{ color: 'var(--text-secondary)' }}
          >
            <SpinnerIcon size={16} />
            正在提取 Refresh Token…
          </div>
        ) : filteredItems.length === 0 ? (
          <div
            className="flex h-full flex-col items-center justify-center gap-2 rounded-[12px] p-6 text-center"
            style={{ backgroundColor: 'var(--bg-well)' }}
          >
            <KeyRound size={28} strokeWidth={1.5} style={{ color: 'var(--text-tertiary)' }} />
            <div className="text-[14px] font-semibold" style={{ color: 'var(--text-primary)' }}>
              {items.length === 0 ? '没有可提取的账号' : '没有匹配的账号'}
            </div>
            <p className="text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
              {items.length === 0
                ? '请先添加至少一个 Antigravity 账号。'
                : '试试清除搜索关键词或关闭「仅看有效 RT」筛选。'}
            </p>
          </div>
        ) : (
          <div className="flex flex-col gap-2">
            {filteredItems.map((item) => {
              const hasToken = item.refreshToken.trim().length > 0;
              const isRevealed = revealAll || revealedIds.has(item.accountId);
              const isCopied = copiedId === item.accountId;
              const recovered = isRecoveredFromLocal(item);

              return (
                <div
                  key={item.accountId}
                  className="flex flex-col gap-2 rounded-[12px] border p-3"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: item.isCurrent
                      ? 'color-mix(in srgb, var(--color-green) 42%, transparent)'
                      : 'var(--border-hairline)',
                  }}
                >
                  <div className="flex items-center gap-2.5">
                    <AccountAvatar email={item.email} size={30} />
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span
                          className="truncate text-[13px] font-semibold"
                          style={{ color: 'var(--text-primary)' }}
                        >
                          {item.email}
                        </span>
                        <TierBadge tier={item.tier} size="xs" />
                        {item.isCurrent && <StatusPill text="当前" tone="green" size="xs" />}
                        <StatusPill
                          text={sourceDisplayName(item.source)}
                          tone={sourceTone(item.source)}
                          size="xs"
                        />
                        {item.isDisabled && <StatusPill text="已禁用" tone="red" size="xs" />}
                      </div>
                      {item.name && (
                        <div
                          className="truncate text-[11px]"
                          style={{ color: 'var(--text-secondary)' }}
                        >
                          {item.name}
                        </div>
                      )}
                    </div>

                    <div className="flex shrink-0 items-center gap-1.5">
                      {recovered && (
                        <button
                          type="button"
                          disabled={persistingId === item.accountId}
                          onClick={() => void handlePersistRecovered(item)}
                          title="将本机补提到的 RT 加密保存回该账号记录"
                          className="inline-flex h-[26px] items-center gap-1 rounded-[7px] border px-2 text-[11px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                          style={{
                            borderColor: 'color-mix(in srgb, var(--color-purple) 36%, transparent)',
                            color: 'var(--color-purple)',
                          }}
                        >
                          {persistingId === item.accountId ? (
                            <SpinnerIcon size={11} />
                          ) : (
                            <Save size={11} />
                          )}
                          写回账号库
                        </button>
                      )}

                      {hasToken && (
                        <>
                          <button
                            type="button"
                            disabled={revealAll}
                            onClick={() => {
                              setRevealedIds((prev) => {
                                const next = new Set(prev);
                                if (next.has(item.accountId)) next.delete(item.accountId);
                                else next.add(item.accountId);
                                return next;
                              });
                            }}
                            title={isRevealed ? '隐藏明文' : '显示完整明文'}
                            className="inline-flex h-[26px] w-[26px] items-center justify-center rounded-[7px] border transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-45"
                            style={{
                              backgroundColor: 'var(--bg-card)',
                              borderColor: 'var(--border-hairline)',
                              color: isRevealed ? 'var(--color-purple)' : 'var(--text-secondary)',
                            }}
                          >
                            {isRevealed ? <EyeOff size={12.5} /> : <Eye size={12.5} />}
                          </button>

                          <button
                            type="button"
                            onClick={() => void handleCopySingle(item)}
                            className="inline-flex h-[26px] items-center gap-1 rounded-[7px] border px-2.5 text-[11.5px] font-medium transition-colors"
                            style={
                              isCopied
                                ? {
                                    color: 'var(--color-green)',
                                    backgroundColor:
                                      'color-mix(in srgb, var(--color-green) 13%, transparent)',
                                    borderColor:
                                      'color-mix(in srgb, var(--color-green) 35%, transparent)',
                                  }
                                : {
                                    color: 'var(--text-primary)',
                                    backgroundColor: 'var(--bg-hover)',
                                    borderColor: 'var(--border-hairline)',
                                  }
                            }
                          >
                            {isCopied ? (
                              <Check size={11.5} strokeWidth={2.4} />
                            ) : (
                              <Copy size={11.5} />
                            )}
                            {isCopied ? '已复制' : '复制 RT'}
                          </button>
                        </>
                      )}
                    </div>
                  </div>

                  {/* RT Value Well */}
                  <div
                    className="rounded-[8px] border px-2.5 py-1.5"
                    style={{
                      backgroundColor: 'var(--bg-well)',
                      borderColor:
                        isRevealed && hasToken
                          ? 'color-mix(in srgb, var(--color-purple) 30%, transparent)'
                          : 'var(--border-hairline)',
                    }}
                  >
                    {hasToken ? (
                      <div
                        className="font-mono-code break-all text-[11.5px] leading-snug select-text"
                        style={{
                          color: 'var(--text-primary)',
                          opacity: isRevealed ? 1 : 0.8,
                        }}
                      >
                        {isRevealed ? item.refreshToken : maskRefreshToken(item.refreshToken)}
                      </div>
                    ) : (
                      <div
                        className="flex items-center gap-1.5 text-[12px]"
                        style={{ color: 'var(--text-secondary)' }}
                      >
                        <AlertCircle size={12.5} style={{ color: 'var(--color-orange)' }} />
                        <span>
                          {item.pendingOauth
                            ? '该账号处于待授权状态，完成 OAuth 后即可提取 RT。'
                            : '该账号记录中未包含 Refresh Token。'}
                        </span>
                      </div>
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
