import { useEffect, useMemo, useState } from 'react';
import { save as saveFileDialog } from '@tauri-apps/plugin-dialog';
import { RotateCcw, Search, Trash2, Upload, X } from 'lucide-react';
import { ipc } from '@/lib/ipc';
import { formatRelativeTime } from '@/lib/format';
import { useAppStore } from '@/stores/appStore';
import { Modal, SpinnerIcon } from '@/components/ui/Primitives';
import { TierBadge } from '@/components/ui/TierBadge';

export interface RecycleBinModalProps {
  open: boolean;
  onClose: () => void;
}

export function RecycleBinModal({ open, onClose }: RecycleBinModalProps) {
  const items = useAppStore((s) => s.recycleBinItems);
  const reloadRecycleBin = useAppStore((s) => s.reloadRecycleBin);
  const reloadAllData = useAppStore((s) => s.reloadAllData);
  const showToast = useAppStore((s) => s.showToast);

  const [search, setSearch] = useState('');
  const [busyId, setBusyId] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);

  useEffect(() => {
    if (!open) return;
    setSearch('');
    void reloadRecycleBin();
  }, [open, reloadRecycleBin]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (snap) =>
        snap.meta.email.toLowerCase().includes(q) ||
        (snap.meta.name ?? '').toLowerCase().includes(q),
    );
  }, [items, search]);

  const handleRestore = async (recycleId: string, email: string) => {
    if (busyId) return;
    setBusyId(recycleId);
    try {
      await ipc.restoreFromRecycleBin(recycleId);
      await Promise.all([reloadRecycleBin(), reloadAllData()]);
      showToast(`已还原账号 ${email}`, 'success');
    } catch (err) {
      showToast(`还原失败：${String(err)}`, 'error');
    } finally {
      setBusyId(null);
    }
  };

  const handleDelete = async (recycleId: string, email: string) => {
    if (busyId) return;
    setBusyId(recycleId);
    try {
      await ipc.deleteRecycleBinItem(recycleId);
      await reloadRecycleBin();
      showToast(`已彻底删除 ${email}`, 'info');
    } catch (err) {
      showToast(`彻底删除失败：${String(err)}`, 'error');
    } finally {
      setBusyId(null);
    }
  };

  const handleExportAndClear = async () => {
    if (items.length === 0 || exporting) return;
    try {
      const targetPath = await saveFileDialog({
        title: '导出并清空回收站',
        defaultPath: 'recycle-bin-export.json',
        filters: [{ name: 'JSON', extensions: ['json'] }],
      });
      if (!targetPath) return;
      setExporting(true);
      const count = await ipc.exportAndClearRecycleBin(targetPath);
      await reloadRecycleBin();
      showToast(`已导出 ${count} 个回收站账号并清空`, 'success');
    } catch (err) {
      showToast(`导出并清空失败：${String(err)}`, 'error');
    } finally {
      setExporting(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={`账号回收站 (${items.length})`}
      size="lg"
      className="h-[460px] max-w-[620px]"
      headerExtra={
        <button
          type="button"
          disabled={items.length === 0 || exporting}
          onClick={() => void handleExportAndClear()}
          className="inline-flex items-center gap-1.5 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-45"
          style={{
            backgroundColor: 'var(--bg-card)',
            borderColor: 'var(--border-hairline)',
            color: 'var(--text-primary)',
          }}
        >
          {exporting ? <SpinnerIcon size={12} /> : <Upload size={12} />}
          导出并清空
        </button>
      }
      bodyClassName="flex flex-col gap-3 overflow-hidden"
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
      <div
        className="flex h-[30px] shrink-0 items-center gap-2 rounded-[8px] border px-2.5"
        style={{
          backgroundColor: 'var(--bg-well)',
          borderColor: 'var(--border-hairline)',
        }}
      >
        <Search size={12.5} style={{ color: 'var(--text-secondary)' }} />
        <input
          type="text"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="搜索邮箱…"
          className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-[var(--text-tertiary)]"
          style={{ color: 'var(--text-primary)' }}
        />
        {search && (
          <button
            type="button"
            onClick={() => setSearch('')}
            style={{ color: 'var(--text-tertiary)' }}
          >
            <X size={13} />
          </button>
        )}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        {filtered.length === 0 ? (
          <div
            className="flex h-full flex-col items-center justify-center gap-2 rounded-[10px] text-[13px]"
            style={{ backgroundColor: 'var(--bg-well)', color: 'var(--text-secondary)' }}
          >
            <Trash2 size={24} strokeWidth={1.5} style={{ color: 'var(--text-tertiary)' }} />
            <span>{items.length === 0 ? '回收站为空' : '没有匹配的回收站记录'}</span>
          </div>
        ) : (
          <div className="flex flex-col gap-1.5">
            {filtered.map((snap) => {
              const isBusy = busyId === snap.meta.recycleId;
              return (
                <div
                  key={snap.meta.recycleId}
                  className="flex items-center justify-between gap-3 rounded-[10px] border px-3 py-2.5"
                  style={{
                    backgroundColor: 'var(--bg-well)',
                    borderColor: 'var(--border-hairline)',
                  }}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span
                        className="truncate text-[13px] font-medium"
                        style={{ color: 'var(--text-primary)' }}
                      >
                        {snap.meta.email}
                      </span>
                      <TierBadge tier={snap.meta.subscriptionTier} size="xs" />
                    </div>
                    <div
                      className="mt-0.5 text-[11px]"
                      style={{ color: 'var(--text-secondary)' }}
                    >
                      删除于 {formatRelativeTime(snap.meta.deletedAt)}
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-1.5">
                    <button
                      type="button"
                      disabled={Boolean(busyId)}
                      onClick={() => void handleRestore(snap.meta.recycleId, snap.meta.email)}
                      className="inline-flex items-center gap-1 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-45"
                      style={{
                        backgroundColor: 'var(--bg-card)',
                        borderColor: 'var(--border-hairline)',
                        color: 'var(--text-primary)',
                      }}
                    >
                      {isBusy ? <SpinnerIcon size={11} /> : <RotateCcw size={11.5} />}
                      还原
                    </button>
                    <button
                      type="button"
                      disabled={Boolean(busyId)}
                      onClick={() => void handleDelete(snap.meta.recycleId, snap.meta.email)}
                      className="inline-flex items-center gap-1 rounded-[7px] border px-2.5 py-1 text-[11.5px] font-medium transition-colors hover:bg-[color-mix(in_srgb,var(--color-red)_12%,transparent)] disabled:opacity-45"
                      style={{
                        borderColor: 'color-mix(in srgb, var(--color-red) 30%, transparent)',
                        color: 'var(--color-red)',
                      }}
                    >
                      彻底删除
                    </button>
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
