import { useEffect, useMemo, useState } from 'react';
import { Check, Copy, KeyRound, PlusCircle, QrCode, Search, Trash2, X } from 'lucide-react';
import type { MfaVaultEntry } from '@/types/ipc';
import { ipc } from '@/lib/ipc';
import { generateTotp, parseOtpAuthUri } from '@/lib/totp';
import { useAppStore } from '@/stores/appStore';
import { copyToClipboard } from '@/features/accounts/AccountEntryCard';
import { QrExportModal } from './QrExportModal';

export function MfaVaultPage() {
  const mfaEntries = useAppStore((s) => s.mfaEntries);
  const reloadMfaEntries = useAppStore((s) => s.reloadMfaEntries);
  const showToast = useAppStore((s) => s.showToast);

  const [search, setSearch] = useState('');
  const [newLabel, setNewLabel] = useState('');
  const [newIssuer, setNewIssuer] = useState('Antigravity');
  const [newSecret, setNewSecret] = useState('');
  const [saving, setSaving] = useState(false);
  const [qrExportEntry, setQrExportEntry] = useState<MfaVaultEntry | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    const timer = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, 1000);
    return () => window.clearInterval(timer);
  }, []);

  const filteredEntries = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return mfaEntries;
    return mfaEntries.filter(
      (entry) =>
        entry.label.toLowerCase().includes(q) ||
        (entry.issuer ?? '').toLowerCase().includes(q) ||
        (entry.accountEmail ?? '').toLowerCase().includes(q),
    );
  }, [mfaEntries, search]);

  const handleSecretChange = (value: string) => {
    setNewSecret(value);
    const trimmed = value.trim();
    if (trimmed.toLowerCase().startsWith('otpauth://')) {
      const parsed = parseOtpAuthUri(trimmed);
      if (parsed) {
        if (!newLabel.trim() && parsed.label) setNewLabel(parsed.label);
        if (parsed.issuer) setNewIssuer(parsed.issuer);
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
        issuer: newIssuer.trim() || parsed?.issuer || 'Antigravity',
        secretOrUri: trimmed,
        digits: parsed?.digits ?? 6,
        period: parsed?.period ?? 30,
      });
      setNewLabel('');
      setNewSecret('');
      await reloadMfaEntries();
      showToast('已加密保存 2FA 条目', 'success');
    } catch (err) {
      showToast(`保存 2FA 失败：${String(err)}`, 'error');
    } finally {
      setSaving(false);
    }
  };

  const handleCopyCode = async (entry: MfaVaultEntry, code: string) => {
    const ok = await copyToClipboard(code);
    if (ok) {
      setCopiedId(entry.id);
      showToast(`已复制验证码 ${code}`, 'success');
      window.setTimeout(() => {
        setCopiedId((cur) => (cur === entry.id ? null : cur));
      }, 1400);
    }
  };

  const handleDelete = async (entry: MfaVaultEntry) => {
    try {
      await ipc.deleteMfaEntry(entry.id);
      await reloadMfaEntries();
      showToast(`已删除 2FA 条目：${entry.label}`, 'info');
    } catch (err) {
      showToast(`删除失败：${String(err)}`, 'error');
    }
  };

  return (
    <div
      className="h-full w-full overflow-y-auto px-6 py-5"
      style={{ backgroundColor: 'var(--bg-canvas)' }}
    >
      <div className="mx-auto flex w-full max-w-[1440px] flex-col gap-4">
        {/* Page Header */}
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1
              className="font-rounded text-[22px] font-bold tracking-[-0.02em]"
              style={{ color: 'var(--text-primary)' }}
            >
              2FA 保险库
            </h1>
            <p className="mt-0.5 text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
              AES-256-GCM 本地子密钥加密 · 实时 RFC 6238 动态口令 · 二维码导出
            </p>
          </div>
          <span
            className="tabular-nums rounded-full border px-2.5 py-1 text-[11.5px] font-medium"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
              color: 'var(--text-secondary)',
            }}
          >
            共 {mfaEntries.length} 条目
          </span>
        </div>

        {/* Add Entry FormCard */}
        <section
          className="rounded-[16px] border p-4"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          <div className="mb-3 flex items-center gap-1.5 text-[13px] font-semibold">
            <PlusCircle size={15} style={{ color: 'var(--color-accent)' }} />
            <span style={{ color: 'var(--text-primary)' }}>添加条目</span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <input
              type="text"
              value={newLabel}
              onChange={(e) => setNewLabel(e.target.value)}
              placeholder="账号 / 标签"
              className="h-[32px] w-[180px] rounded-[8px] border px-2.5 text-[12.5px] outline-none focus:border-[var(--color-accent)]"
              style={{
                backgroundColor: 'var(--bg-well)',
                borderColor: 'var(--border-hairline)',
                color: 'var(--text-primary)',
              }}
            />
            <input
              type="text"
              value={newIssuer}
              onChange={(e) => setNewIssuer(e.target.value)}
              placeholder="签发方"
              className="h-[32px] w-[130px] rounded-[8px] border px-2.5 text-[12.5px] outline-none focus:border-[var(--color-accent)]"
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
              className="font-mono-code h-[32px] min-w-[240px] flex-1 rounded-[8px] border px-2.5 text-[12.5px] outline-none focus:border-[var(--color-accent)]"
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
              className="inline-flex h-[32px] items-center gap-1.5 rounded-[8px] px-3.5 text-[12.5px] font-medium text-white transition-all active:scale-95 disabled:opacity-45"
              style={{ backgroundColor: 'var(--color-accent)' }}
            >
              <Check size={14} />
              <span>{saving ? '保存中…' : '保存'}</span>
            </button>
          </div>
        </section>

        {/* Search Input */}
        <div
          className="flex h-[32px] w-full max-w-[280px] items-center gap-2 rounded-[8px] border px-2.5"
          style={{
            backgroundColor: 'var(--bg-pill)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          <Search size={13} style={{ color: 'var(--text-secondary)' }} />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="搜索 2FA 条目"
            className="w-full bg-transparent text-[12.5px] outline-none"
            style={{ color: 'var(--text-primary)' }}
          />
          {search && (
            <button
              type="button"
              onClick={() => setSearch('')}
              className="rounded-full p-0.5 hover:bg-[var(--bg-hover)]"
              style={{ color: 'var(--text-secondary)' }}
            >
              <X size={12} />
            </button>
          )}
        </div>

        {/* Vault Grid */}
        {filteredEntries.length === 0 ? (
          <div
            className="flex flex-col items-center justify-center gap-2.5 rounded-[16px] border py-14 text-center"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
            }}
          >
            <KeyRound size={32} strokeWidth={1.5} style={{ color: 'var(--text-tertiary)' }} />
            <div className="text-[14px] font-semibold" style={{ color: 'var(--text-primary)' }}>
              {mfaEntries.length === 0 ? '保险库为空' : '没有匹配的 2FA 条目'}
            </div>
            <p className="text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
              {mfaEntries.length === 0
                ? '粘贴 Base32 密钥或 otpauth:// 链接来添加第一个条目。'
                : '请调整搜索关键词或清空过滤条件。'}
            </p>
          </div>
        ) : (
          <div
            className="grid gap-3"
            style={{ gridTemplateColumns: 'repeat(auto-fill, minmax(320px, 1fr))' }}
          >
            {filteredEntries.map((entry) => {
              const totp = generateTotp(entry.secret, entry.digits || 6, entry.period || 30, nowSec);
              const remaining = totp?.remainingSeconds ?? 0;
              const period = Math.max(1, entry.period || 30);
              const urgent = remaining <= 5;
              const ratio = Math.max(0, Math.min(1, remaining / period));
              const r = 15;
              const circumference = 2 * Math.PI * r;
              const dashOffset = circumference * (1 - ratio);
              const isCopied = copiedId === entry.id;

              return (
                <div
                  key={entry.id}
                  className="group flex items-center gap-3 rounded-[16px] border p-3.5 transition-shadow hover:shadow-sm"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  {/* 36x36 Countdown Ring */}
                  <div className="relative flex h-[38px] w-[38px] shrink-0 items-center justify-center">
                    <svg width={38} height={38} viewBox="0 0 38 38" className="-rotate-90">
                      <circle
                        cx={19}
                        cy={19}
                        r={r}
                        fill="none"
                        stroke="currentColor"
                        strokeWidth={3.5}
                        className="opacity-10"
                      />
                      <circle
                        cx={19}
                        cy={19}
                        r={r}
                        fill="none"
                        stroke={urgent ? 'var(--color-red)' : 'var(--color-green)'}
                        strokeWidth={3.5}
                        strokeLinecap="round"
                        strokeDasharray={circumference}
                        strokeDashoffset={dashOffset}
                        style={{ transition: 'stroke-dashoffset 0.9s linear, stroke 0.2s ease' }}
                      />
                    </svg>
                    <span
                      className="font-rounded tabular-nums absolute text-[11px] font-semibold"
                      style={{ color: urgent ? 'var(--color-red)' : 'var(--text-primary)' }}
                    >
                      {remaining}
                    </span>
                  </div>

                  {/* Label + Issuer + 22px Monospace Code */}
                  <div className="min-w-0 flex-1">
                    <div
                      className="truncate text-[13px] font-semibold"
                      style={{ color: 'var(--text-primary)' }}
                      title={entry.label}
                    >
                      {entry.label}
                    </div>
                    <div
                      className="truncate text-[11.5px]"
                      style={{ color: 'var(--text-secondary)' }}
                    >
                      {entry.issuer || 'TOTP'}
                    </div>
                    {totp ? (
                      <button
                        type="button"
                        onClick={() => void handleCopyCode(entry, totp.code)}
                        title="点击复制验证码"
                        className="font-mono-code tabular-nums mt-0.5 text-left text-[22px] leading-tight font-bold tracking-[0.04em] transition-opacity hover:opacity-80"
                        style={{ color: urgent ? 'var(--color-red)' : 'var(--text-primary)' }}
                      >
                        {totp.formatted}
                      </button>
                    ) : (
                      <div className="mt-1 text-[12px]" style={{ color: 'var(--color-red)' }}>
                        无效密钥
                      </div>
                    )}
                  </div>

                  {/* Action Buttons */}
                  <div className="flex shrink-0 flex-col gap-1">
                    {totp && (
                      <button
                        type="button"
                        onClick={() => void handleCopyCode(entry, totp.code)}
                        title="复制验证码"
                        className="flex h-[26px] w-[26px] items-center justify-center rounded-[7px] transition-colors hover:bg-[var(--bg-hover)]"
                        style={{
                          color: isCopied ? 'var(--color-green)' : 'var(--text-secondary)',
                        }}
                      >
                        {isCopied ? <Check size={14} /> : <Copy size={14} />}
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => setQrExportEntry(entry)}
                      title="导出二维码"
                      className="flex h-[26px] w-[26px] items-center justify-center rounded-[7px] transition-colors hover:bg-[var(--bg-hover)]"
                      style={{ color: 'var(--text-secondary)' }}
                    >
                      <QrCode size={14} />
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleDelete(entry)}
                      title="删除"
                      className="flex h-[26px] w-[26px] items-center justify-center rounded-[7px] transition-colors hover:bg-[rgba(255,59,48,0.1)]"
                      style={{ color: 'var(--color-red)' }}
                    >
                      <Trash2 size={14} />
                    </button>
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
    </div>
  );
}
