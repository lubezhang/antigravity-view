import { Eye, EyeOff, Plus, RefreshCw, Search } from 'lucide-react';
import { useAppStore } from '@/stores/appStore';
import { SpinnerIcon } from '@/components/ui/Primitives';
import { NAV_BY_ID } from './navConfig';
import { NavTile } from './Sidebar';

export const TOPBAR_HEIGHT = 56;

/**
 * Unified floating glass toolbar matching the macOS 26 Liquid Glass design:
 * Left: active section title; Center: ⌘K command capsule; Right: crisp action icons.
 */
export function ContentTopBar({ scrolled }: { scrolled: boolean }) {
  const selectedSection = useAppStore((s) => s.selectedSection);
  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const setShowCommandPalette = useAppStore((s) => s.setShowCommandPalette);
  const openAddAccountModal = useAppStore((s) => s.openAddAccountModal);
  const refreshAllQuotas = useAppStore((s) => s.refreshAllQuotas);
  const refreshState = useAppStore((s) => s.refreshState);
  const privacyMode = useAppStore((s) => s.config?.privacyMode ?? false);
  const updateConfig = useAppStore((s) => s.updateConfig);
  const meta = NAV_BY_ID[selectedSection];

  const refreshingCount = refreshState.refreshingAccountIds.length;
  const isRefreshing = refreshState.isRefreshingAll || refreshingCount > 0;

  return (
    <header
      data-tauri-drag-region
      className={`absolute inset-x-0 top-0 z-20 grid grid-cols-[1fr_auto_1fr] items-center gap-3 px-6 transition-[background-color,box-shadow,backdrop-filter] duration-250 select-none ${
        scrolled ? 'topbar-scrolled' : ''
      }`}
      style={{
        height: TOPBAR_HEIGHT,
      }}
    >
      {/* Left: Section Title */}
      <div data-tauri-drag-region className="flex min-w-0 items-center gap-2.5">
        <span
          className="transition-[opacity,transform,width] duration-250"
          style={{
            opacity: scrolled ? 1 : 0,
            transform: scrolled ? 'scale(1)' : 'scale(0.8)',
            width: scrolled ? 20 : 0,
            overflow: 'hidden',
          }}
        >
          <NavTile item={meta} size={20} active />
        </span>
        <h1
          data-tauri-drag-region
          className="font-display truncate font-bold tracking-[-0.02em] transition-[font-size] duration-250"
          style={{
            fontSize: scrolled ? 15 : 19,
            color: 'var(--text-primary)',
          }}
        >
          {meta.title}
        </h1>
        {isRefreshing && (
          <span
            className="animate-badge-pop inline-flex h-[24px] shrink-0 items-center gap-1.5 rounded-full px-2.5 text-[11px] font-medium"
            style={{
              color: 'var(--color-accent)',
              backgroundColor: 'color-mix(in srgb, var(--color-accent) 14%, transparent)',
              border: '1px solid color-mix(in srgb, var(--color-accent) 26%, transparent)',
            }}
          >
            <SpinnerIcon size={10.5} color="var(--color-accent)" />
            <span className="hidden sm:inline">
              {refreshState.isRefreshingAll ? '同步配额中' : `刷新 ${refreshingCount} 项`}
            </span>
          </span>
        )}
      </div>

      {/* Center: ⌘K Command Capsule */}
      <button
        type="button"
        onClick={() => setShowCommandPalette(true)}
        title="打开全局命令面板 (⌘K)"
        className="group flex h-[32px] w-[240px] items-center gap-2 rounded-[10px] border px-3 text-[12px] transition-all duration-200 hover:border-[var(--border-strong)] active:scale-[0.985] sm:w-[290px]"
        style={{
          backgroundColor: 'var(--bg-well)',
          borderColor: 'var(--border-hairline)',
          color: 'var(--text-secondary)',
          boxShadow: 'inset 0 1px 0 var(--highlight-top)',
        }}
      >
        <Search size={13} strokeWidth={2} className="shrink-0 opacity-75 transition-opacity group-hover:opacity-100" />
        <span className="flex-1 truncate text-left opacity-80 transition-opacity group-hover:opacity-100">
          搜索账号、命令…
        </span>
        <kbd
          className="font-mono-code rounded-[5px] border px-1.5 py-[1px] text-[10px] font-medium"
          style={{
            backgroundColor: 'var(--bg-pill)',
            borderColor: 'var(--border-hairline)',
            color: 'var(--text-tertiary)',
          }}
        >
          ⌘K
        </kbd>
      </button>

      {/* Right: Crisp Action Icons */}
      <div className="flex shrink-0 items-center justify-end gap-1.5">
        <ToolbarIconButton
          title={refreshState.isRefreshingAll ? '正在刷新全部配额…' : '刷新全部配额 (⌘R)'}
          disabled={refreshState.isRefreshingAll}
          onClick={() => void refreshAllQuotas()}
        >
          <RefreshCw
            size={14.5}
            strokeWidth={2}
            className={refreshState.isRefreshingAll ? 'animate-spin-smooth' : ''}
          />
        </ToolbarIconButton>

        <ToolbarIconButton
          title={privacyMode ? '关闭隐私模式（显示完整邮箱）' : '开启隐私模式（遮蔽邮箱）'}
          active={privacyMode}
          onClick={() => void updateConfig({ privacyMode: !privacyMode })}
        >
          {privacyMode ? <EyeOff size={14.5} strokeWidth={1.9} /> : <Eye size={14.5} strokeWidth={1.9} />}
        </ToolbarIconButton>

        <ToolbarIconButton
          title="添加账号 (⌘N)"
          onClick={() => {
            setSelectedSection('accounts');
            openAddAccountModal();
          }}
        >
          <Plus size={15.5} strokeWidth={2.2} />
        </ToolbarIconButton>
      </div>
    </header>
  );
}

function ToolbarIconButton({
  children,
  title,
  onClick,
  disabled,
  active,
}: {
  children: React.ReactNode;
  title: string;
  onClick: () => void;
  disabled?: boolean;
  active?: boolean;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      disabled={disabled}
      onClick={onClick}
      className="inline-flex h-[32px] w-[32px] items-center justify-center rounded-[10px] border transition-all duration-150 hover:border-[var(--border-strong)] hover:bg-[var(--bg-hover)] active:scale-95 disabled:cursor-wait"
      style={{
        color: active ? 'var(--color-accent)' : 'var(--text-secondary)',
        backgroundColor: active
          ? 'color-mix(in srgb, var(--color-accent) 16%, var(--bg-well))'
          : 'var(--bg-well)',
        borderColor: active
          ? 'color-mix(in srgb, var(--color-accent) 40%, transparent)'
          : 'var(--border-hairline)',
        boxShadow: 'inset 0 1px 0 var(--highlight-top)',
      }}
    >
      {children}
    </button>
  );
}
