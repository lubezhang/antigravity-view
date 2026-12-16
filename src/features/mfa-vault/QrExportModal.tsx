import { useEffect, useMemo, useRef, useState } from 'react';
import QRCode from 'qrcode';
import { QrCode } from 'lucide-react';
import type { MfaVaultEntry } from '@/types/ipc';
import { buildOtpAuthUri } from '@/lib/totp';
import { CopyButton, Modal } from '@/components/ui/Primitives';
import { copyToClipboard } from '@/features/accounts/AccountEntryCard';

export interface QrExportModalProps {
  entry: MfaVaultEntry | null;
  onClose: () => void;
  onCopied?: (msg: string) => void;
}

export function QrExportModal({ entry, onClose, onCopied }: QrExportModalProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [error, setError] = useState<string | null>(null);

  const uri = useMemo(() => {
    if (!entry) return '';
    return buildOtpAuthUri({
      label: entry.label,
      issuer: entry.issuer,
      secret: entry.secret,
      digits: entry.digits,
      period: entry.period,
    });
  }, [entry]);

  useEffect(() => {
    if (!entry || !uri || !canvasRef.current) return;
    setError(null);
    QRCode.toCanvas(
      canvasRef.current,
      uri,
      {
        width: 220,
        margin: 2,
        errorCorrectionLevel: 'M',
        color: {
          dark: '#000000',
          light: '#FFFFFF',
        },
      },
      (err) => {
        if (err) {
          setError(err.message || '生成二维码失败');
        }
      },
    );
  }, [entry, uri]);

  return (
    <Modal
      open={Boolean(entry)}
      onClose={onClose}
      title={
        <span className="inline-flex items-center gap-2">
          <QrCode size={16} style={{ color: 'var(--color-accent)' }} />
          <span>导出 2FA 二维码</span>
        </span>
      }
      subtitle={entry ? `${entry.label}${entry.issuer ? ` · ${entry.issuer}` : ''}` : undefined}
      size="sm"
      footer={
        <>
          {uri && (
            <CopyButton
              text={uri}
              variant="pill"
              size="md"
              label="复制 otpauth:// URI"
              copiedLabel="已复制 URI"
              copyWriter={async (t) => {
                await copyToClipboard(t);
              }}
              onCopied={() => onCopied?.('已复制 otpauth:// URI')}
            />
          )}
          <button
            type="button"
            onClick={onClose}
            className="rounded-[8px] border px-3.5 py-1.5 text-[12.5px] font-medium transition-colors hover:bg-[var(--bg-hover)]"
            style={{
              backgroundColor: 'var(--bg-card)',
              borderColor: 'var(--border-hairline)',
              color: 'var(--text-primary)',
            }}
          >
            关闭
          </button>
        </>
      }
    >
      <div className="flex flex-col items-center gap-3 py-2">
        <div
          className="flex items-center justify-center rounded-[14px] border bg-white p-3 shadow-xs"
          style={{ borderColor: 'var(--border-hairline)' }}
        >
          {error ? (
            <div className="flex h-[220px] w-[220px] items-center justify-center text-center text-[12px] text-[var(--color-red)]">
              {error}
            </div>
          ) : (
            <canvas
              ref={canvasRef}
              width={220}
              height={220}
              style={{ imageRendering: 'pixelated', width: 220, height: 220 }}
            />
          )}
        </div>
        <p className="text-center text-[11.5px]" style={{ color: 'var(--text-secondary)' }}>
          使用任意兼容 RFC 6238 的验证器（Google Authenticator / 1Password / Apple 密码）扫描即可导入。
        </p>
      </div>
    </Modal>
  );
}
