import { useCallback, useEffect, useMemo, useState, type CSSProperties } from 'react';
import {
  AlertTriangle,
  Check,
  Copy,
  KeyRound,
  Plus,
  QrCode,
  Search,
  ShieldCheck,
  Trash2,
  X,
} from 'lucide-react';
import type { MfaVaultEntry } from '@/types/ipc';
import { ipc } from '@/lib/ipc';
import { generateTotp, parseOtpAuthUri } from '@/lib/totp';
import { useAppStore } from '@/stores/appStore';
import { AccountAvatar } from '@/components/icons/AccountAvatar';
import { Modal, SpinnerIcon, StatusDot } from '@/components/ui/Primitives';
import { copyToClipboard } from '@/features/accounts/AccountEntryCard';
import { QrExportModal } from './QrExportModal';

export function MfaVaultPage() {
  const mfaEntries = useAppStore((s) => s.mfaEntries);
  const accounts = useAppStore((s) => s.accounts);
  const currentAccountId = useAppStore((s) => s.currentAccountId);
  const reloadMfaEntries = useAppStore((s) => s.reloadMfaEntries);
  const showToast = useAppStore((s) => s.showToast);

  const [search, setSearch] = useState('');
  const [showAddForm, setShowAddForm] = useState(false);
  const [newLabel, setNewLabel] = useState('');
  const [newSecret, setNewSecret] = useState('');
  const [saving, setSaving] = useState(false);
  const [qrExportEntry, setQrExportEntry] = useState<MfaVaultEntry | null>(null);
  const [pendingDeleteEntry, setPendingDeleteEntry] = useState<MfaVaultEntry | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [copiedSecretId, setCopiedSecretId] = useState<string | null>(null);
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    const timer = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, 1000);
    return () => window.clearInterval(timer);
  }, []);

  const currentAccountEmail = useMemo(
    () => accounts.find((a) => a.id === currentAccountId)?.email?.toLowerCase() ?? null,
    [accounts, currentAccountId],
  );

  const filteredEntries = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = !q
      ? mfaEntries
      : mfaEntries.filter(
          (entry) =>
            entry.label.toLowerCase().includes(q) ||
            (entry.issuer ?? '').toLowerCase().includes(q) ||
            (entry.accountEmail ?? '').toLowerCase().includes(q),
        );
    // Pin entry belonging to active account first
    return [...list].sort((a, b) => {
      const aCur =
        currentAccountEmail != null &&
        (a.accountEmail?.toLowerCase() === currentAccountEmail ||
          a.label.toLowerCase() === currentAccountEmail);
      const bCur =
        currentAccountEmail != null &&
        (b.accountEmail?.toLowerCase() === currentAccountEmail ||
          b.label.toLowerCase() === currentAccountEmail);
      if (aCur !== bCur) return aCur ? -1 : 1;
      return 0;
    });
  }, [mfaEntries, search, currentAccountEmail]);

  const handleCopyCode = useCallback(
    async (entry: MfaVaultEntry, code: string) => {
      const ok = await copyToClipboard(code);
      if (ok) {
        setCopiedId(entry.id);
        showToast(`已复制 ${entry.label} 验证码 ${code}`, 'success');
        window.setTimeout(() => {
          setCopiedId((cur) => (cur === entry.id ? null : cur));
        }, 1600);
      }
    },
    [showToast],
  );

  const handleCopySecret = useCallback(
    async (entry: MfaVaultEntry) => {
      const ok = await copyToClipboard(entry.secret);
      if (ok) {
        setCopiedSecretId(entry.id);
        showToast(`已复制 ${entry.label} 原始 2FA 密钥`, 'success');
        window.setTimeout(() => {
          setCopiedSecretId((cur) => (cur === entry.id ? null : cur));
        }, 1600);
      }
    },
    [showToast],
  );

  // ⌘C copies the primary/active entry's live TOTP when no text is selected
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== 'c' || e.shiftKey) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')) return;
      if (window.getSelection()?.toString()) return;
      const primary = filteredEntries[0];
      if (!primary) return;
      const totp = generateTotp(primary.secret, primary.digits || 6, primary.period || 30, nowSec);
      if (!totp) return;
      e.preventDefault();
      void handleCopyCode(primary, totp.code);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [filteredEntries, nowSec, handleCopyCode]);

  const handleSecretChange = (value: string) => {
    setNewSecret(value);
    const trimmed = value.trim();
    if (trimmed.toLowerCase().startsWith('otpauth://')) {
      const parsed = parseOtpAuthUri(trimmed);
      if (parsed) {
        if (!newLabel.trim() && parsed.label) setNewLabel(parsed.label);
      }
    }
  };

  const handleSave = async () => {
    const trimmed = newSecret.trim();
    if (!trimmed || saving) return;
    setSaving(true);
    try {
      const parsed = trimmed.toLowerCase().startsWith('otpauth://')
        ? parseOtpAuthUri(trimmed)
        : null;
      await ipc.saveMfaEntry({
        label: newLabel.trim() || parsed?.label || 'TOTP',
        issuer: parsed?.issuer || undefined,
        secretOrUri: trimmed,
        digits: parsed?.digits ?? 6,
        period: parsed?.period ?? 30,
      });
      setNewLabel('');
      setNewSecret('');
      setShowAddForm(false);
      await reloadMfaEntries();
      showToast('已加密保存 2FA 条目', 'success');
    } catch (err) {
      showToast(`保存 2FA 失败：${String(err)}`, 'error');
    } finally {
      setSaving(false);
    }
  };

  const handleConfirmDelete = async () => {
    if (!pendingDeleteEntry || deleting) return;
    const target = pendingDeleteEntry;
    setDeleting(true);
    try {
      await ipc.deleteMfaEntry(target.id);
      setPendingDeleteEntry(null);
      await reloadMfaEntries();
      showToast(`已删除 2FA 条目：${target.label}`, 'info');
    } catch (err) {
      showToast(`删除失败：${String(err)}`, 'error');
    } finally {
      setDeleting(false);
    }
  };

  const globalRemaining = 30 - (nowSec % 30);
  const globalRatio = globalRemaining / 30;
  const globalR = 9;
  const globalCirc = 2 * Math.PI * globalR;
  const globalUrgent = globalRemaining <= 5;

  return (
    <div className="h-full w-full overflow-y-auto px-6 pt-[66px] pb-7">
      <div className="stagger mx-auto flex w-full max-w-[1440px] flex-col gap-4">
        {/* Top Security Overview & Global Countdown Capsule */}
        <section
          data-spotlight
          className="liquid-card flex flex-wrap items-center justify-between gap-3 px-4 py-3"
          style={{
            ['--i' as string]: 0,
            ['--spot-color' as string]: '#8B5CF6',
          } as CSSProperties}
        >
          <div className="flex flex-wrap items-center gap-3">
            <span
              className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-[11px] text-white"
              style={{
                background: 'linear-gradient(145deg, #A78BFA 0%, #6D28D9 100%)',
                boxShadow: 'inset 0 1px 0 rgba(255,255,255,0.4), 0 6px 16px -4px rgba(139,92,246,0.65)',
              }}
            >
              <ShieldCheck size={18} strokeWidth={2.2} />
            </span>

            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[13px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                  本地 AES-256-GCM 加密保护 · 已绑定 {mfaEntries.length} 枚令牌
                </span>
                <span
                  className="inline-flex items-center gap-1 rounded-full px-2 py-[1px] text-[10.5px] font-semibold"
                  style={{
                    backgroundColor: 'color-mix(in srgb, var(--color-green) 14%, transparent)',
                    color: 'var(--color-green)',
                  }}
                >
                  <StatusDot tone="green" size={5.5} pulsing />
                  保险库已解锁
                </span>
              </div>
              <div className="mt-0.5 text-[11.5px]" style={{ color: 'var(--text-tertiary)' }}>
                点击任意验证码铭牌即可复制 · 按 ⌘C 快速复制主账号动态码
              </div>
            </div>
          </div>

          {/* Right: Global Sync Countdown + Search + Import Button */}
          <div className="flex flex-wrap items-center gap-2">
            {/* Global 30s countdown pill */}
            <div
              className="liquid-well inline-flex h-[32px] items-center gap-2 px-3"
              title="标准 30 秒 TOTP 全局同步倒计时"
            >
              <svg width={22} height={22} viewBox="0 0 22 22" className="-rotate-90">
                <circle cx={11} cy={11} r={globalR} fill="none" stroke="var(--bg-pill)" strokeWidth={2.4} />
                <circle
                  cx={11}
                  cy={11}
                  r={globalR}
                  fill="none"
                  stroke={globalUrgent ? 'var(--color-orange)' : 'var(--color-weekly)'}
                  strokeWidth={2.4}
                  strokeLinecap="round"
                  strokeDasharray={globalCirc}
                  strokeDashoffset={globalCirc * (1 - globalRatio)}
                  style={{ transition: 'stroke-dashoffset 0.9s linear, stroke 0.25s ease' }}
                />
              </svg>
              <span
                className="font-mono-code tabular-nums text-[11.5px] font-semibold"
                style={{ color: globalUrgent ? 'var(--color-orange)' : 'var(--text-secondary)' }}
              >
                {globalRemaining}s 后刷新
              </span>
            </div>

            {/* Search Input */}
            <div
              className="liquid-well flex h-[32px] w-[190px] items-center gap-1.5 px-2.5"
            >
              <Search size={13} style={{ color: 'var(--text-tertiary)' }} />
              <input
                type="text"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="筛选令牌…"
                className="w-full bg-transparent text-[12px] outline-none placeholder:text-[var(--text-tertiary)] focus-visible:outline-none"
                style={{ color: 'var(--text-primary)' }}
              />
              {search && (
                <button
                  type="button"
                  onClick={() => setSearch('')}
                  className="rounded-full p-0.5 hover:bg-[var(--bg-hover)]"
                  style={{ color: 'var(--text-tertiary)' }}
                >
                  <X size={11.5} />
                </button>
              )}
            </div>

            <button
              type="button"
              onClick={() => setShowAddForm((v) => !v)}
              className="btn-brand inline-flex h-[32px] items-center gap-1.5 rounded-[10px] px-3.5 text-[12.5px] font-semibold"
            >
              <Plus size={14} strokeWidth={2.4} />
              <span>{showAddForm ? '收起表单' : '导入令牌'}</span>
            </button>
          </div>
        </section>

        {/* Expandable Add Entry Form */}
        {(showAddForm || mfaEntries.length === 0) && (
          <section
            className="liquid-card animate-fade-up p-4"
            style={{ ['--i' as string]: 1 } as CSSProperties}
          >
            <div className="mb-3 flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-[13px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                <KeyRound size={14} style={{ color: 'var(--color-weekly)' }} />
                <span>添加或导入 TOTP 令牌</span>
              </div>
              <span className="text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
                粘贴 otpauth:// 链接可自动解析标题与密钥
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="text"
                value={newLabel}
                onChange={(e) => setNewLabel(e.target.value)}
                placeholder="标题"
                className="h-[34px] w-[220px] rounded-[9px] border px-3 text-[12.5px] outline-none transition-colors focus:border-[var(--color-accent)]"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              />
              <input
                type="text"
                value={newSecret}
                onChange={(e) => handleSecretChange(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') void handleSave();
                }}
                placeholder="Base32 密钥或 otpauth://totp/... URI"
                className="font-mono-code h-[34px] min-w-[260px] flex-1 rounded-[9px] border px-3 text-[12.5px] outline-none transition-colors focus:border-[var(--color-accent)]"
                style={{
                  backgroundColor: 'var(--bg-well)',
                  borderColor: 'var(--border-hairline)',
                  color: 'var(--text-primary)',
                }}
              />
              <button
                type="button"
                disabled={saving || !newSecret.trim()}
                onClick={() => void handleSave()}
                className="btn-brand inline-flex h-[34px] items-center gap-1.5 rounded-[9px] px-4 text-[12.5px] font-semibold disabled:opacity-45"
              >
                <Check size={14} strokeWidth={2.4} />
                <span>{saving ? '加密保存中…' : '保存令牌'}</span>
              </button>
            </div>
          </section>
        )}

        {/* Precision Glass Vault Grid */}
        {filteredEntries.length === 0 ? (
          <div className="liquid-card flex flex-col items-center justify-center gap-2.5 py-16 text-center">
            <KeyRound size={34} strokeWidth={1.4} style={{ color: 'var(--text-tertiary)' }} />
            <div className="text-[14.5px] font-semibold" style={{ color: 'var(--text-primary)' }}>
              {mfaEntries.length === 0 ? '2FA 保险库为空' : '没有匹配的 2FA 令牌'}
            </div>
            <p className="text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
              {mfaEntries.length === 0
                ? '在上方粘贴 Base32 密钥或 Google Authenticator 的 otpauth:// 链接即可添加。'
                : '尝试调整搜索关键词或清空过滤条件。'}
            </p>
          </div>
        ) : (
          <div
            className="grid gap-4"
            style={{ gridTemplateColumns: 'repeat(auto-fill, minmax(310px, 1fr))' }}
          >
            {filteredEntries.map((entry, idx) => {
              const totp = generateTotp(entry.secret, entry.digits || 6, entry.period || 30, nowSec);
              const remaining = totp?.remainingSeconds ?? 0;
              const period = Math.max(1, entry.period || 30);
              const urgent = remaining <= 5;
              const ratio = Math.max(0, Math.min(1, remaining / period));
              const r = 18;
              const circumference = 2 * Math.PI * r;
              const dashOffset = circumference * (1 - ratio);
              const isCopied = copiedId === entry.id;
              const isCurrentAcc =
                currentAccountEmail != null &&
                (entry.accountEmail?.toLowerCase() === currentAccountEmail ||
                  entry.label.toLowerCase() === currentAccountEmail);

              const ringColor = urgent
                ? '#FF6B4A'
                : isCopied
                  ? 'var(--color-green)'
                  : '#8B5CF6';

              return (
                <div
                  key={entry.id}
                  data-spotlight
                  role="button"
                  tabIndex={0}
                  onClick={() => totp && void handleCopyCode(entry, totp.code)}
                  onKeyDown={(e) => {
                    if ((e.key === 'Enter' || e.key === ' ') && totp) {
                      e.preventDefault();
                      void handleCopyCode(entry, totp.code);
                    }
                  }}
                  title="点击整张卡片复制 6 位动态验证码"
                  className={`liquid-card liquid-card-interactive group relative flex cursor-pointer flex-col justify-between gap-4 p-4 select-none ${
                    urgent ? 'animate-urgent-breath' : ''
                  }`}
                  style={{
                    ['--i' as string]: idx + 1,
                    ['--spot-color' as string]: urgent ? '#FF6B4A' : isCopied ? '#32D75B' : '#8B5CF6',
                    borderColor: isCopied
                      ? 'color-mix(in srgb, var(--color-green) 58%, transparent)'
                      : isCurrentAcc
                        ? 'color-mix(in srgb, #8B5CF6 48%, var(--border-hairline))'
                        : undefined,
                  } as CSSProperties}
                >
                  {/* Card Header: Identity */}
                  <div className="relative z-10 flex items-center gap-2.5">
                    <AccountAvatar email={entry.accountEmail || entry.label} size={32} />
                    <div className="min-w-0 flex-1">
                      <div
                        className="truncate text-[13.5px] font-semibold"
                        style={{ color: 'var(--text-primary)' }}
                        title={entry.label}
                      >
                        {entry.label}
                      </div>
                    </div>
                    {isCurrentAcc && (
                      <span
                        className="shrink-0 rounded-full px-2 py-[2px] text-[10px] font-semibold"
                        style={{
                          backgroundColor: 'color-mix(in srgb, var(--color-green) 15%, transparent)',
                          color: 'var(--color-green)',
                        }}
                      >
                        当前活跃
                      </span>
                    )}
                  </div>

                  {/* Card Center: Oversized Crisp SF Mono Code + Luminous Countdown Ring */}
                  <div className="relative z-10 flex items-center justify-between gap-3">
                    {totp ? (
                      <div
                        className="font-mono-code tabular-nums text-[30px] leading-none font-bold tracking-[0.06em] transition-colors duration-200"
                        style={{
                          color: urgent
                            ? '#FF7D54'
                            : isCopied
                              ? 'var(--color-green)'
                              : 'var(--text-primary)',
                          textShadow: urgent
                            ? '0 0 18px rgba(255, 107, 74, 0.35)'
                            : '0 0 18px rgba(139, 92, 246, 0.16)',
                        }}
                      >
                        {totp.formatted}
                      </div>
                    ) : (
                      <div className="text-[13px] font-medium" style={{ color: 'var(--color-red)' }}>
                        无效密钥
                      </div>
                    )}

                    {/* 44x44 Luminous Countdown Ring */}
                    <div className="relative flex h-[44px] w-[44px] shrink-0 items-center justify-center">
                      <svg width={44} height={44} viewBox="0 0 44 44" className="-rotate-90 overflow-visible">
                        <circle
                          cx={22}
                          cy={22}
                          r={r}
                          fill="none"
                          stroke="var(--bg-pill)"
                          strokeWidth={3.8}
                        />
                        <circle
                          cx={22}
                          cy={22}
                          r={r}
                          fill="none"
                          stroke={ringColor}
                          strokeWidth={3.8}
                          strokeLinecap="round"
                          strokeDasharray={circumference}
                          strokeDashoffset={dashOffset}
                          style={{
                            filter: `drop-shadow(0 0 6px ${ringColor})`,
                            transition: 'stroke-dashoffset 0.9s linear, stroke 0.25s ease',
                          }}
                        />
                      </svg>
                      <span
                        className="font-mono-code tabular-nums absolute text-[11.5px] font-bold"
                        style={{ color: urgent ? '#FF7D54' : 'var(--text-primary)' }}
                      >
                        {remaining}s
                      </span>
                    </div>
                  </div>

                  {/* Raw 2FA Secret */}
                  <div
                    className="liquid-well relative z-10 flex items-center gap-2 px-2.5 py-1.5"
                    onClick={(e) => e.stopPropagation()}
                  >
                    <KeyRound size={12} className="shrink-0" style={{ color: 'var(--text-tertiary)' }} />
                    <span
                      className="font-mono-code min-w-0 flex-1 break-all text-[11px] select-all"
                      style={{ color: 'var(--text-secondary)' }}
                      title={entry.secret}
                    >
                      {entry.secret}
                    </span>
                    <button
                      type="button"
                      onClick={() => void handleCopySecret(entry)}
                      title="复制原始 2FA 密钥"
                      aria-label="复制原始 2FA 密钥"
                      className="inline-flex h-[22px] w-[22px] shrink-0 items-center justify-center rounded-[6px] transition-colors hover:bg-[var(--bg-hover)]"
                      style={{
                        color: copiedSecretId === entry.id ? 'var(--color-green)' : 'var(--text-tertiary)',
                      }}
                    >
                      {copiedSecretId === entry.id ? <Check size={12} strokeWidth={2.5} /> : <Copy size={12} />}
                    </button>
                  </div>

                  {/* Card Footer: Copy Feedback Pill + Secondary Icon Actions */}
                  <div
                    className="relative z-10 flex items-center justify-between gap-2 border-t pt-2.5"
                    style={{ borderColor: 'var(--border-hairline)' }}
                  >
                    {isCopied ? (
                      <span
                        className="animate-badge-pop inline-flex items-center gap-1 rounded-full px-2.5 py-[3px] text-[11px] font-semibold"
                        style={{
                          backgroundColor: 'color-mix(in srgb, var(--color-green) 16%, transparent)',
                          color: 'var(--color-green)',
                        }}
                      >
                        <Check size={12} strokeWidth={2.5} />
                        已复制到剪贴板
                      </span>
                    ) : (
                      <span
                        className="text-[11px] transition-colors group-hover:text-[var(--text-primary)]"
                        style={{ color: urgent ? '#FF7D54' : 'var(--text-tertiary)' }}
                      >
                        {urgent ? '即将刷新，请注意时效' : '点击卡片复制验证码'}
                      </span>
                    )}

                    <div
                      className="flex shrink-0 items-center gap-1"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <button
                        type="button"
                        onClick={() => setQrExportEntry(entry)}
                        title="导出二维码"
                        aria-label="导出二维码"
                        className="inline-flex h-[26px] w-[26px] items-center justify-center rounded-[7px] transition-colors hover:bg-[var(--bg-hover)]"
                        style={{ color: 'var(--text-secondary)' }}
                      >
                        <QrCode size={13.5} />
                      </button>
                      <button
                        type="button"
                        onClick={() => setPendingDeleteEntry(entry)}
                        title="删除令牌"
                        aria-label="删除令牌"
                        className="inline-flex h-[26px] w-[26px] items-center justify-center rounded-[7px] transition-colors hover:bg-[rgba(255,85,74,0.14)]"
                        style={{ color: 'var(--color-red)' }}
                      >
                        <Trash2 size={13.5} />
                      </button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <QrExportModal
        entry={qrExportEntry}
        onClose={() => setQrExportEntry(null)}
        onCopied={(msg) => showToast(msg, 'success')}
      />

      <Modal
        open={Boolean(pendingDeleteEntry)}
        onClose={() => {
          if (!deleting) setPendingDeleteEntry(null);
        }}
        title={
          <span className="inline-flex items-center gap-2">
            <AlertTriangle size={16} style={{ color: 'var(--color-red)' }} />
            <span>确认删除 2FA 令牌？</span>
          </span>
        }
        size="sm"
        footer={
          <>
            <button
              type="button"
              disabled={deleting}
              onClick={() => setPendingDeleteEntry(null)}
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
              disabled={deleting}
              onClick={() => void handleConfirmDelete()}
              className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 active:scale-[0.98] disabled:opacity-60"
              style={{ backgroundColor: 'var(--color-red)' }}
            >
              {deleting ? (
                <SpinnerIcon size={13} color="#ffffff" />
              ) : (
                <Trash2 size={13} strokeWidth={2.2} />
              )}
              <span>{deleting ? '删除中…' : '确认删除'}</span>
            </button>
          </>
        }
      >
        {pendingDeleteEntry && (
          <div className="flex flex-col gap-3 text-[13px]">
            <div
              className="flex flex-col gap-1 rounded-[10px] border px-3 py-2.5"
              style={{
                backgroundColor: 'var(--bg-well)',
                borderColor: 'var(--border-hairline)',
              }}
            >
              <span className="truncate text-[13px] font-semibold" style={{ color: 'var(--text-primary)' }}>
                {pendingDeleteEntry.label}
              </span>
              <span
                className="font-mono-code break-all text-[11px] select-all"
                style={{ color: 'var(--text-tertiary)' }}
              >
                {pendingDeleteEntry.secret}
              </span>
            </div>
            <p className="leading-relaxed text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
              删除后该 2FA 密钥将从本地保险库中永久移除且无法恢复，请确认已做好备份。
            </p>
          </div>
        )}
      </Modal>
    </div>
  );
}
