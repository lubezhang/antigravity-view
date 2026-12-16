import { useEffect, useState } from 'react';
import { ipc } from '@/lib/ipc';
import type { ConversationAuditDetail } from '@/types/ipc';
import { formatCompactTokens, formatExactInt } from '@/lib/format';
import { Modal, SpinnerIcon } from '@/components/ui/Primitives';

export interface ConversationAuditModalProps {
  open: boolean;
  conversationId: string | null;
  conversationTitle: string;
  onClose: () => void;
}

const EXACT_MODEL_NAMES: Readonly<Record<string, string>> = {
  'gemini-4-neon': 'Gemini 4 Neon',
  'gemini-4-carbon': 'Gemini 4 Carbon',
  'gemini-4-hydrogen': 'Gemini 4 Hydrogen',
  'gemini-4-hydrogen-medium': 'Gemini 4 Hydrogen (Medium)',
  'gemini-4-hydrogen-high': 'Gemini 4 Hydrogen (High)',
  'gemini-4-hydrogen-xhigh': 'Gemini 4 Hydrogen (XHigh)',
  'gemini-3.8-flash': 'Gemini 3.8 Flash',
  'gemini-3.1-pro-low': 'Gemini 3.1 Pro (Low)',
  'gemini-3.1-pro-high': 'Gemini 3.1 Pro (High)',
  'gemini-3-pro-low': 'Gemini 3 Pro (Low)',
  'gemini-3-pro-high': 'Gemini 3 Pro (High)',
  'gemini-3-flash': 'Gemini 3 Flash',
  'claude-sonnet-4-5': 'Claude Sonnet 4.5',
  'claude-sonnet-4-6': 'Claude Sonnet 4.6',
  'claude-opus-4-5-thinking': 'Claude Opus 4.5 (Thinking)',
  'claude-opus-4-6': 'Claude Opus 4.6',
  'gpt-oss-120b-medium': 'GPT-OSS 120B (Medium)',
};

function formatModelDisplayName(modelId: string): string {
  const clean = modelId.trim();
  if (!clean) return 'Unknown';
  const lower = clean.toLowerCase();
  if (lower === 'unknown') return 'Unknown';
  if (EXACT_MODEL_NAMES[lower]) return EXACT_MODEL_NAMES[lower];

  const tokens = lower.split(/[-_]+/).filter(Boolean);
  const out: string[] = [];
  let suffix: string | null = null;
  const suffixSet = new Set(['high', 'medium', 'low', 'xhigh', 'thinking']);

  tokens.forEach((tok, idx) => {
    if (idx === tokens.length - 1 && suffixSet.has(tok)) {
      suffix = tok === 'xhigh' ? 'XHigh' : tok[0].toUpperCase() + tok.slice(1);
    } else if (tok === 'gpt') {
      out.push('GPT');
    } else if (tok === 'oss') {
      out.push('OSS');
    } else if (tok === 'pro') {
      out.push('Pro');
    } else if (/^\d/.test(tok)) {
      out.push(tok.toUpperCase());
    } else {
      out.push(tok[0].toUpperCase() + tok.slice(1));
    }
  });

  const base = out.join(' ');
  if (suffix && base) return `${base} (${suffix})`;
  return base || clean;
}

function fileBasename(path: string): string {
  const normalized = path.replace(/\\/g, '/');
  const parts = normalized.split('/').filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export function ConversationAuditModal({
  open,
  conversationId,
  conversationTitle,
  onClose,
}: ConversationAuditModalProps) {
  const [detail, setDetail] = useState<ConversationAuditDetail | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !conversationId) {
      setDetail(null);
      setError(null);
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);
    setDetail(null);

    ipc
      .loadConversationAudit(conversationId)
      .then((res) => {
        if (!cancelled) {
          setDetail(res);
          setLoading(false);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
          setLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [open, conversationId]);

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={conversationTitle || '会话审计'}
      subtitle={
        conversationId ? (
          <span className="font-mono-code text-[11px] text-[var(--text-secondary)]">
            ID: {conversationId}
          </span>
        ) : undefined
      }
      className="max-w-[780px]"
      bodyClassName="flex flex-col gap-3 min-h-[380px] max-h-[460px]"
      footer={
        <button
          type="button"
          onClick={onClose}
          className="rounded-[7px] border px-3 py-1.5 text-[12px] font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)]"
          style={{
            borderColor: 'var(--border-hairline)',
            backgroundColor: 'var(--bg-card)',
          }}
        >
          关闭
        </button>
      }
    >
      {loading ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-2.5 py-12 text-[12.5px] text-[var(--text-secondary)]">
          <SpinnerIcon size={18} color="var(--color-accent)" />
          <span>正在加载逐轮审计数据…</span>
        </div>
      ) : error ? (
        <div
          className="rounded-[10px] border p-4 text-[12.5px]"
          style={{
            borderColor: 'color-mix(in srgb, var(--color-red) 30%, transparent)',
            backgroundColor: 'color-mix(in srgb, var(--color-red) 8%, transparent)',
            color: 'var(--color-red)',
          }}
        >
          读取会话审计失败：{error}
        </div>
      ) : detail ? (
        <>
          {/* Summary Meta */}
          <div className="tabular-nums flex flex-wrap items-center gap-x-4 gap-y-1 text-[12px] text-[var(--text-secondary)]">
            <span>
              峰值上下文：
              <strong className="font-semibold text-[var(--text-primary)]">
                {formatCompactTokens(detail.peakContextTokens)}
              </strong>{' '}
              / {formatCompactTokens(detail.contextWindowLimit)}
            </span>
            <span>
              压缩次数：
              <strong className="font-semibold text-[var(--text-primary)]">
                {detail.compactionStepIndices.length}
              </strong>
            </span>
            <span>
              子会话数：
              <strong className="font-semibold text-[var(--text-primary)]">
                {detail.childConversationIds.length}
              </strong>
            </span>
          </div>

          {detail.childConversationIds.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--text-secondary)]">
              <span className="shrink-0">子代理 ID：</span>
              {detail.childConversationIds.slice(0, 6).map((cid) => (
                <span
                  key={cid}
                  className="font-mono-code rounded px-1.5 py-0.5 text-[10px]"
                  style={{ backgroundColor: 'var(--bg-pill)' }}
                >
                  {cid.slice(0, 12)}
                </span>
              ))}
              {detail.childConversationIds.length > 6 && (
                <span className="text-[10.5px] text-[var(--text-tertiary)]">
                  +{detail.childConversationIds.length - 6}
                </span>
              )}
            </div>
          )}

          {detail.topTools.length > 0 && (
            <div className="text-[11.5px] text-[var(--text-primary)]">
              <span className="text-[var(--text-secondary)]">Top 工具：</span>
              {detail.topTools
                .slice(0, 6)
                .map((t) => `${t.name}(${t.count})`)
                .join(' · ')}
            </div>
          )}

          {detail.activeFiles.length > 0 && (
            <div className="flex flex-wrap items-center gap-1 text-[11px] text-[var(--text-secondary)]">
              <span>活跃文件：</span>
              {detail.activeFiles.slice(0, 5).map((f) => (
                <span
                  key={f}
                  title={f}
                  className="font-mono-code rounded px-1.5 py-0.5 text-[10.5px]"
                  style={{ backgroundColor: 'var(--bg-well)' }}
                >
                  {fileBasename(f)}
                </span>
              ))}
            </div>
          )}

          {/* Per-turn table */}
          <div
            className="min-h-0 flex-1 overflow-y-auto rounded-[10px] border"
            style={{
              borderColor: 'var(--border-hairline)',
              backgroundColor: 'var(--bg-well)',
            }}
          >
            {detail.turns.length === 0 ? (
              <div className="flex h-[140px] items-center justify-center text-[12px] text-[var(--text-tertiary)]">
                暂无逐轮调用明细
              </div>
            ) : (
              <div className="divide-y divide-[var(--border-hairline)]">
                {detail.turns.map((t, idx) => (
                  <div
                    key={`${t.stepIndex}-${t.messageId ?? idx}`}
                    className="flex items-center gap-2.5 px-3 py-2 text-[11.5px]"
                  >
                    <span className="tabular-nums w-[42px] shrink-0 font-medium text-[var(--text-secondary)]">
                      #{t.stepIndex}
                    </span>
                    <span
                      className="w-[165px] shrink-0 truncate font-medium text-[var(--text-primary)]"
                      title={t.modelId}
                    >
                      {formatModelDisplayName(t.modelId)}
                    </span>
                    <div className="min-w-0 flex-1 truncate">
                      {t.exact ? (
                        <span className="tabular-nums text-[11px] text-[var(--text-secondary)]">
                          in {formatExactInt(t.exact.inputTokens)} · out{' '}
                          {formatExactInt(t.exact.outputTokens)} · think{' '}
                          {formatExactInt(t.exact.thinkingTokens)} · cr{' '}
                          {formatExactInt(t.exact.cacheReadTokens)}
                        </span>
                      ) : (
                        <span
                          className="tabular-nums text-[11px] font-medium"
                          style={{ color: 'var(--color-orange)' }}
                        >
                          估算输出 {formatExactInt(t.estimatedOutputTokens)}
                        </span>
                      )}
                    </div>
                    {t.ttftSeconds != null && (
                      <span className="tabular-nums shrink-0 text-[10.5px] text-[var(--text-secondary)]">
                        TTFT {t.ttftSeconds.toFixed(2)}s
                      </span>
                    )}
                    <span className="tabular-nums w-[62px] shrink-0 text-right text-[11px] font-medium text-[var(--text-primary)]">
                      ${t.costUsd.toFixed(4)}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>
        </>
      ) : null}
    </Modal>
  );
}
