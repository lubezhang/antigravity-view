import { useEffect, useState } from 'react';
import { Check, Copy, Eye, EyeOff, KeyRound, ShieldCheck } from 'lucide-react';
import type { Account } from '@/types/ipc';
import { ipc } from '@/lib/ipc';
import { maskRefreshToken } from '@/lib/format';
import { generateTotp } from '@/lib/totp';
import { useAppStore } from '@/stores/appStore';
import { Modal, SpinnerIcon } from '@/components/ui/Primitives';
import { copyToClipboard } from '@/features/accounts/AccountEntryCard';

export interface AccountNotes2FAModalProps {
  open: boolean;
  account: Account | null;
  onClose: () => void;
}

export function AccountNotes2FAModal({ open, account, onClose }: AccountNotes2FAModalProps) {
  const reloadMfaEntries = useAppStore((s) => s.reloadMfaEntries);
  const showToast = useAppStore((s) => s.showToast);

  const [tagsText, setTagsText] = useState('');
  const [notes, setNotes] = useState('');
  const [twoFactorSecret, setTwoFactorSecret] = useState('');
  const [phoneNumber, setPhoneNumber] = useState('');
  const [revealRT, setRevealRT] = useState(false);
  const [copiedRT, setCopiedRT] = useState(false);
  const [copiedTotp, setCopiedTotp] = useState(false);
  const [saving, setSaving] = useState(false);
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    if (!open || !account) return;
    setTagsText(account.tags.join(', '));
    setNotes(account.notes ?? '');
    setTwoFactorSecret(account.two_factor_secret ?? '');
    setPhoneNumber(account.phone_number ?? '');
    setRevealRT(false);
    setCopiedRT(false);
    setCopiedTotp(false);
    setSaving(false);
  }, [open, account]);

  // 1s live TOTP ticker while modal is open
  useEffect(() => {
    if (!open) return;
    setNowSec(Math.floor(Date.now() / 1000));
    const timer = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [open]);

  const cleanRT = account?.token.refresh_token.trim() ?? '';
  const totp = twoFactorSecret.trim() ? generateTotp(twoFactorSecret.trim(), 6, 30, nowSec) : null;

  const handleCopyRT = async () => {
    if (!cleanRT) return;
    const ok = await copyToClipboard(cleanRT);
    if (!ok) return;
    setCopiedRT(true);
    showToast(`已复制 ${account?.email ?? ''} 的 RT`, 'success');
    window.setTimeout(() => setCopiedRT(false), 1400);
  };

  const handleCopyTotp = async () => {
    if (!totp) return;
    const ok = await copyToClipboard(totp.code);
    if (!ok) return;
    setCopiedTotp(true);
    showToast('已复制 2FA 验证码', 'success');
    window.setTimeout(() => setCopiedTotp(false), 1400);
  };

  const handleSave = async () => {
    if (!account || saving) return;
    setSaving(true);
    try {
      const normalizedTags = Array.from(
        new Set(
          tagsText
            .split(/[,，]/)
            .map((t) => t.trim())
            .filter(Boolean),
        ),
      ).slice(0, 10);

      await ipc.updateAccountNotesAnd2fa({
        accountId: account.id,
        tags: normalizedTags,
        notes: notes.trim() ? notes.trim().slice(0, 200) : null,
        twoFactorSecret: twoFactorSecret.trim() || null,
        phoneNumber: phoneNumber.trim() || null,
      });
      await reloadMfaEntries();
      showToast('已保存账号备注与加密凭据', 'success');
      onClose();
    } catch (err) {
      showToast(`保存失败：${String(err)}`, 'error');
    } finally {
      setSaving(false);
    }
  };

  const inputCls =
    'w-full rounded-[8px] border px-3 py-1.5 text-[12.5px] outline-none focus:border-[var(--color-accent)]';
  const inputStyle = {
    backgroundColor: 'var(--bg-well)',
    borderColor: 'var(--border-hairline)',
    color: 'var(--text-primary)',
  };

  return (
    <Modal
      open={open && Boolean(account)}
      onClose={() => {
        if (!saving) onClose();
      }}
      title={`账号备注与加密凭据 — ${account?.email ?? ''}`}
      size="md"
      className="max-w-[540px]"
      footer={
        <>
          <button
            type="button"
            disabled={saving}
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
          <button
            type="button"
            disabled={saving}
            onClick={() => void handleSave()}
            className="inline-flex items-center gap-1.5 rounded-[8px] px-3.5 py-1.5 text-[12.5px] font-semibold text-white transition-all hover:brightness-105 disabled:opacity-60"
            style={{ backgroundColor: 'var(--color-accent)' }}
          >
            {saving ? <SpinnerIcon size={13} color="#ffffff" /> : <ShieldCheck size={13.5} />}
            <span>{saving ? '保存中…' : '保存（本地 AES-256-GCM 加密）'}</span>
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-4">
        {/* RT Viewer */}
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between gap-2">
            <span
              className="inline-flex items-center gap-1.5 text-[12px] font-semibold"
              style={{ color: 'var(--color-purple)' }}
            >
              <KeyRound size={13} />
              Refresh Token (RT)
            </span>
            {cleanRT && (
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => setRevealRT((r) => !r)}
                  className="inline-flex items-center gap-1 rounded-[6px] border px-2 py-0.5 text-[11px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    borderColor: 'var(--border-hairline)',
                    color: 'var(--text-secondary)',
                  }}
                >
                  {revealRT ? <EyeOff size={11} /> : <Eye size={11} />}
                  {revealRT ? '隐藏明文' : '显示明文'}
                </button>
                <button
                  type="button"
                  onClick={() => void handleCopyRT()}
                  className="inline-flex items-center gap-1 rounded-[6px] border px-2 py-0.5 text-[11px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    borderColor: copiedRT
                      ? 'color-mix(in srgb, var(--color-green) 36%, transparent)'
                      : 'var(--border-hairline)',
                    color: copiedRT ? 'var(--color-green)' : 'var(--text-primary)',
                  }}
                >
                  {copiedRT ? <Check size={11} /> : <Copy size={11} />}
                  {copiedRT ? '已复制' : '复制 RT'}
                </button>
              </div>
            )}
          </div>
          <div
            className="font-mono-code break-all rounded-[8px] border p-2.5 text-[11px] leading-snug select-text"
            style={{
              backgroundColor: 'var(--bg-well)',
              borderColor: 'var(--border-hairline)',
              color: cleanRT ? 'var(--text-primary)' : 'var(--text-secondary)',
            }}
          >
            {cleanRT ? (revealRT ? cleanRT : maskRefreshToken(cleanRT)) : '该账号暂无 Refresh Token'}
          </div>
        </div>

        {/* Form Fields */}
        <div className="flex flex-col gap-3">
          <div className="flex flex-col gap-1">
            <label className="text-[12px] font-medium" style={{ color: 'var(--text-secondary)' }}>
              标签（逗号分隔，最多 10 个）
            </label>
            <input
              type="text"
              value={tagsText}
              onChange={(e) => setTagsText(e.target.value)}
              placeholder="例如：主力, 工作, Ultra"
              className={inputCls}
              style={inputStyle}
            />
          </div>

          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between">
              <label className="text-[12px] font-medium" style={{ color: 'var(--text-secondary)' }}>
                自由备注（上限 200 字）
              </label>
              <span
                className="tabular-nums text-[11px]"
                style={{ color: 'var(--text-tertiary)' }}
              >
                {notes.length} / 200
              </span>
            </div>
            <textarea
              rows={2}
              maxLength={200}
              value={notes}
              onChange={(e) => setNotes(e.target.value.slice(0, 200))}
              placeholder="输入账号用途、到期日等备注…"
              className={`${inputCls} resize-none`}
              style={inputStyle}
            />
          </div>

          <div className="flex flex-col gap-1.5">
            <label className="text-[12px] font-medium" style={{ color: 'var(--text-secondary)' }}>
              2FA TOTP Base32 密钥
            </label>
            <input
              type="text"
              value={twoFactorSecret}
              onChange={(e) => setTwoFactorSecret(e.target.value)}
              placeholder="例如：JBSWY3DPEHPK3PXP"
              className={`${inputCls} font-mono-code`}
              style={inputStyle}
            />

            {totp && (
              <div
                className="flex items-center justify-between gap-3 rounded-[9px] border px-3 py-2"
                style={{
                  backgroundColor: 'color-mix(in srgb, var(--color-green) 8%, transparent)',
                  borderColor: 'color-mix(in srgb, var(--color-green) 26%, transparent)',
                }}
              >
                <div className="flex items-baseline gap-2">
                  <span className="text-[12px]" style={{ color: 'var(--text-secondary)' }}>
                    实时验证码
                  </span>
                  <span
                    className="font-rounded tabular-nums text-[20px] font-bold tracking-wider"
                    style={{ color: 'var(--color-green)' }}
                  >
                    {totp.formatted}
                  </span>
                  <span
                    className="tabular-nums text-[11.5px]"
                    style={{
                      color:
                        totp.remainingSeconds <= 5
                          ? 'var(--color-orange)'
                          : 'var(--text-secondary)',
                    }}
                  >
                    剩余 {totp.remainingSeconds}s
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => void handleCopyTotp()}
                  className="inline-flex items-center gap-1 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
                  style={{
                    backgroundColor: 'var(--bg-card)',
                    borderColor: 'var(--border-hairline)',
                    color: copiedTotp ? 'var(--color-green)' : 'var(--text-primary)',
                  }}
                >
                  {copiedTotp ? <Check size={12} /> : <Copy size={12} />}
                  {copiedTotp ? '已复制' : '复制'}
                </button>
              </div>
            )}
          </div>

          <div className="flex flex-col gap-1">
            <label className="text-[12px] font-medium" style={{ color: 'var(--text-secondary)' }}>
              绑定手机号
            </label>
            <input
              type="text"
              value={phoneNumber}
              onChange={(e) => setPhoneNumber(e.target.value)}
              placeholder="可选"
              className={inputCls}
              style={inputStyle}
            />
          </div>
        </div>
      </div>
    </Modal>
  );
}
