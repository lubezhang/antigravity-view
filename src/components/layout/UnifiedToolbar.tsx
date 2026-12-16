import {
  Activity,
  Gauge,
  RefreshCw,
  Search,
  Settings,
  ShieldCheck,
  Users,
} from 'lucide-react';
import { useAppStore, type NavSection } from '@/stores/appStore';
import { AppBrandIcon } from '@/components/icons/BrandIcons';
import { KeyCap, SpinnerIcon, StatusDot } from '@/components/ui/Primitives';

interface NavTabMeta {
  id: NavSection;
  title: string;
  shortcut: string;
  icon: typeof Users;
}

const NAV_TABS: readonly NavTabMeta[] = [
  { id: 'accounts', title: '账号总览', shortcut: '⌘1', icon: Users },
  { id: 'tokenUsage', title: 'Token 用量', shortcut: '⌘2', icon: Activity },
  { id: 'speedTest', title: '模型测速', shortcut: '⌘3', icon: Gauge },
  { id: 'mfaVault', title: '2FA 保险库', shortcut: '⌘4', icon: ShieldCheck },
];

export function UnifiedToolbar() {
  const selectedSection = useAppStore((s) => s.selectedSection);
  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const setShowCommandPalette = useAppStore((s) => s.setShowCommandPalette);
  const setShowSettings = useAppStore((s) => s.setShowSettings);
  const refreshAllQuotas = useAppStore((s) => s.refreshAllQuotas);
  const isRefreshingAll = useAppStore((s) => s.refreshState.isRefreshingAll);
  const accountCount = useAppStore((s) => s.accounts.length);
  const activeWsPort = useAppStore((s) => s.activeWsPort);

  const wsTooltip =
    activeWsPort != null
      ? `本地 WS :${activeWsPort} 运行中 · 点击返回账号总览`
      : '本地 WS 未启动 · 点击返回账号总览';

  return (
    <header
      data-tauri-drag-region
      className="relative flex h-[44px] w-full shrink-0 items-center justify-between border-b pr-3 pl-[78px] select-none"
      style={{
        backgroundColor: 'color-mix(in srgb, var(--bg-card) 86%, var(--bg-canvas))',
        borderColor: 'var(--border-hairline)',
        backdropFilter: 'blur(16px)',
      }}
    >
      {/* Left: Brand icon + App name + Local WS StatusDot */}
      <div className="flex shrink-0 items-center">
        <button
          type="button"
          onClick={() => setSelectedSection('accounts')}
          title={wsTooltip}
          className="inline-flex h-[28px] items-center gap-2 rounded-[7px] px-1.5 transition-colors hover:bg-[var(--bg-hover)]"
        >
          <AppBrandIcon size={20} />
          <span
            className="font-rounded text-[13.5px] font-semibold tracking-[-0.01em] whitespace-nowrap"
            style={{ color: 'var(--text-primary)' }}
          >
            Antigravity View
          </span>
          <StatusDot
            tone={activeWsPort != null ? 'green' : 'gray'}
            pulsing={activeWsPort != null}
            className="ml-0.5"
          />
        </button>
      </div>

      {/* Center: 240x28px ⌘K search trigger bar */}
      <div
        data-tauri-drag-region
        className="flex flex-1 items-center justify-center px-3"
      >
        <button
          type="button"
          onClick={() => setShowCommandPalette(true)}
          title="打开命令面板 (⌘K)"
          className="flex h-[28px] w-[240px] items-center gap-2 rounded-[8px] border px-2.5 transition-colors hover:bg-[var(--bg-hover)]"
          style={{
            backgroundColor: 'var(--bg-pill)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          <Search size={12.5} style={{ color: 'var(--text-secondary)' }} className="shrink-0" />
          <span
            className="flex-1 truncate text-left text-[12.5px]"
            style={{ color: 'var(--text-secondary)' }}
          >
            搜索账号或命令…
          </span>
          <KeyCap>⌘K</KeyCap>
        </button>
      </div>

      {/* Right: 4-tab compact segmented switcher + Refresh All + Settings */}
      <div className="flex shrink-0 items-center gap-1.5">
        <nav
          aria-label="主导航"
          className="inline-flex h-[28px] items-center gap-[2px] rounded-[8px] border p-[2px]"
          style={{
            backgroundColor: 'var(--bg-pill)',
            borderColor: 'var(--border-hairline)',
          }}
        >
          {NAV_TABS.map((tab) => {
            const active = selectedSection === tab.id;
            const Icon = tab.icon;
            const count = tab.id === 'accounts' && accountCount > 0 ? accountCount : null;
            return (
              <button
                key={tab.id}
                type="button"
                onClick={() => setSelectedSection(tab.id)}
                title={`${tab.title} (${tab.shortcut})`}
                className="inline-flex h-[22px] items-center gap-[5px] rounded-[6px] px-[9px] text-[12px] whitespace-nowrap transition-all duration-150"
                style={
                  active
                    ? {
                        backgroundColor: 'var(--bg-card)',
                        color: 'var(--text-primary)',
                        fontWeight: 600,
                        boxShadow:
                          '0 1px 2px rgba(0, 0, 0, 0.08), 0 0 0 0.5px var(--border-hairline)',
                      }
                    : {
                        color: 'var(--text-secondary)',
                        fontWeight: 400,
                      }
                }
              >
                <Icon
                  size={12}
                  strokeWidth={active ? 2.2 : 1.8}
                  style={{ color: active ? 'var(--color-accent)' : 'var(--text-secondary)' }}
                />
                <span>{tab.title}</span>
                {count != null && (
                  <span
                    className="tabular-nums rounded-full px-[5px] py-[0.5px] text-[10px] leading-tight font-semibold"
                    style={{
                      backgroundColor: active
                        ? 'color-mix(in srgb, var(--color-accent) 13%, transparent)'
                        : 'var(--bg-hover)',
                      color: active ? 'var(--color-accent)' : 'var(--text-secondary)',
                    }}
                  >
                    {count}
                  </span>
                )}
              </button>
            );
          })}
        </nav>

        <button
          type="button"
          disabled={isRefreshingAll}
          onClick={() => void refreshAllQuotas()}
          title={isRefreshingAll ? '正在刷新全部配额…' : '刷新全部配额 (⌘R)'}
          aria-label="刷新全部配额"
          className="inline-flex h-[28px] w-[28px] items-center justify-center rounded-[7px] transition-colors hover:bg-[var(--bg-hover)] disabled:cursor-wait"
          style={{
            color: isRefreshingAll ? 'var(--color-accent)' : 'var(--text-secondary)',
          }}
        >
          {isRefreshingAll ? (
            <SpinnerIcon size={14} variant="refresh" color="var(--color-accent)" />
          ) : (
            <RefreshCw size={14} strokeWidth={2} />
          )}
        </button>

        <button
          type="button"
          onClick={() => setShowSettings(true)}
          title="设置 (⌘,)"
          aria-label="设置"
          className="inline-flex h-[28px] w-[28px] items-center justify-center rounded-[7px] transition-colors hover:bg-[var(--bg-hover)]"
          style={{ color: 'var(--text-secondary)' }}
        >
          <Settings size={14.5} strokeWidth={1.9} />
        </button>
      </div>
    </header>
  );
}
