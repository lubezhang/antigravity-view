import { useMemo } from 'react';
import {
  ArrowDownToLine,
  Monitor,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  RotateCcw,
  Settings,
  Sun,
} from 'lucide-react';
import { useAppStore } from '@/stores/appStore';
import { useUpdaterStore } from '@/stores/updaterStore';
import { AppBrandIcon } from '@/components/icons/BrandIcons';
import { AccountAvatar } from '@/components/icons/AccountAvatar';
import { SpinnerIcon, StatusDot } from '@/components/ui/Primitives';
import { getOverallQuotaPercent } from '@/features/accounts/AccountEntryCard';
import { getQuotaColorVar, maskEmail } from '@/lib/format';
import type { AppThemeMode } from '@/types/ipc';
import { NAV_GROUP_LABEL, NAV_ITEMS, type NavItemMeta } from './navConfig';

export const SIDEBAR_EXPANDED_WIDTH = 236;
export const SIDEBAR_COLLAPSED_WIDTH = 72;

const THEME_CYCLE: AppThemeMode[] = ['system', 'light', 'dark'];
const THEME_META: Record<AppThemeMode, { label: string; icon: typeof Sun }> = {
  system: { label: '跟随系统', icon: Monitor },
  light: { label: '浅色', icon: Sun },
  dark: { label: '深色', icon: Moon },
};

export function NavTile({
  item,
  size = 24,
  active = false,
}: {
  item: NavItemMeta;
  size?: number;
  active?: boolean;
}) {
  const Icon = item.icon;
  return (
    <span
      className="relative inline-flex shrink-0 items-center justify-center text-white transition-transform duration-200"
      style={{
        width: size,
        height: size,
        borderRadius: Math.round(size * 0.3),
        backgroundImage: item.tile,
        boxShadow: active
          ? `inset 0 0.5px 0 rgba(255,255,255,0.52), 0 4px 14px -2px ${item.tint}aa`
          : 'inset 0 0.5px 0 rgba(255,255,255,0.42), 0 1px 3px rgba(0,0,0,0.2)',
      }}
    >
      <Icon size={Math.round(size * 0.56)} strokeWidth={2.2} />
    </span>
  );
}

export function Sidebar({ collapsed }: { collapsed: boolean }) {
  const selectedSection = useAppStore((s) => s.selectedSection);
  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const toggleSidebar = useAppStore((s) => s.toggleSidebar);
  const setShowSettings = useAppStore((s) => s.setShowSettings);
  const accounts = useAppStore((s) => s.accounts);
  const currentAccountId = useAppStore((s) => s.currentAccountId);
  const mfaCount = useAppStore((s) => s.mfaEntries.length);
  const activeWsPort = useAppStore((s) => s.activeWsPort);
  const config = useAppStore((s) => s.config);
  const updateConfig = useAppStore((s) => s.updateConfig);
  const isRunningSpeedTest = useAppStore((s) => s.isRunningSpeedTest);
  const updaterState = useUpdaterStore((s) => s.state);
  const setUpdaterDialogOpen = useUpdaterStore((s) => s.setDialogOpen);

  const hasUpdateBadge =
    updaterState.status === 'updateAvailable' ||
    updaterState.status === 'downloading' ||
    updaterState.status === 'readyToInstall';

  const themeMode: AppThemeMode = config?.themeMode ?? 'system';
  const privacyMode = config?.privacyMode ?? false;
  const ThemeIcon = THEME_META[themeMode].icon;
  const nextTheme = THEME_CYCLE[(THEME_CYCLE.indexOf(themeMode) + 1) % THEME_CYCLE.length];

  const currentAccount = useMemo(
    () => accounts.find((a) => a.id === currentAccountId) ?? accounts[0] ?? null,
    [accounts, currentAccountId],
  );
  const currentOverall = useMemo(
    () => (currentAccount ? getOverallQuotaPercent(currentAccount) : null),
    [currentAccount],
  );

  const badgeFor = (id: NavItemMeta['id']): number | null => {
    if (id === 'accounts' && accounts.length > 0) return accounts.length;
    if (id === 'mfaVault' && mfaCount > 0) return mfaCount;
    return null;
  };

  const groups = (['overview', 'tools'] as const).map((g) => ({
    id: g,
    label: NAV_GROUP_LABEL[g],
    items: NAV_ITEMS.filter((n) => n.group === g),
  }));

  const displayName = currentAccount
    ? privacyMode
      ? maskEmail(currentAccount.email)
      : currentAccount.name?.trim() || currentAccount.email.split('@')[0]
    : '未连接账号';

  return (
    <aside
      className="relative z-10 flex h-full shrink-0 flex-col py-2 pl-2 select-none"
      style={{
        width: (collapsed ? SIDEBAR_COLLAPSED_WIDTH : SIDEBAR_EXPANDED_WIDTH) + 8,
        transition: 'width 0.36s var(--ease-out)',
      }}
    >
      {/* Floating Liquid Glass Sidebar Shell */}
      <div className="liquid-sidebar flex h-full w-full flex-col overflow-hidden rounded-[16px]">
        {/* Traffic-light drag lane */}
        <div data-tauri-drag-region className="relative flex h-[44px] shrink-0 items-center justify-end px-2.5">
          <button
            type="button"
            onClick={toggleSidebar}
            title={collapsed ? '展开侧边栏 (⌘\\)' : '收起侧边栏 (⌘\\)'}
            aria-label={collapsed ? '展开侧边栏' : '收起侧边栏'}
            className="inline-flex h-7 w-7 items-center justify-center rounded-[8px] transition-all hover:bg-[var(--bg-hover)] active:scale-95"
            style={{ color: 'var(--text-secondary)' }}
          >
            {collapsed ? <PanelLeftOpen size={15} strokeWidth={1.8} /> : <PanelLeftClose size={15} strokeWidth={1.8} />}
          </button>
        </div>

        {/* Brand Identity */}
        <div className={`flex items-center gap-2.5 pb-4 ${collapsed ? 'justify-center px-0' : 'px-3.5'}`}>
          <div className="relative shrink-0">
            <div
              aria-hidden
              className="animate-glow-pulse absolute -inset-1.5 rounded-[12px] blur-md"
              style={{ backgroundImage: 'var(--grad-brand)', opacity: 0.45 }}
            />
            <AppBrandIcon size={collapsed ? 30 : 28} className="relative" />
          </div>
          {!collapsed && (
            <div className="min-w-0 leading-tight">
              <div className="font-display text-[14.5px] font-semibold tracking-[-0.015em] whitespace-nowrap">
                Antigravity View
              </div>
              <div
                className="mt-0.5 flex items-center gap-1.5 text-[10.5px] whitespace-nowrap"
                style={{ color: 'var(--text-tertiary)' }}
                title={activeWsPort != null ? `本地 WebSocket 服务运行于 :${activeWsPort}` : '本地 WebSocket 服务未启动'}
              >
                <StatusDot tone={activeWsPort != null ? 'green' : 'gray'} pulsing={activeWsPort != null} size={5.5} />
                {activeWsPort != null ? `在线 · WS :${activeWsPort}` : '离线模式'}
              </div>
            </div>
          )}
        </div>

        {/* Navigation List */}
        <nav aria-label="主导航" className="min-h-0 flex-1 overflow-y-auto px-2.5">
          {groups.map((group, gIdx) => (
            <div key={group.id} className={gIdx > 0 ? 'mt-3.5' : ''}>
              {!collapsed ? (
                <div
                  className="px-2 pb-1.5 text-[10.5px] font-semibold tracking-[0.04em] uppercase"
                  style={{ color: 'var(--text-tertiary)' }}
                >
                  {group.label}
                </div>
              ) : (
                gIdx > 0 && <div className="mx-auto my-2 h-px w-6" style={{ backgroundColor: 'var(--border-hairline)' }} />
              )}
              <div className="flex flex-col gap-1">
                {group.items.map((item) => {
                  const active = selectedSection === item.id;
                  const badge = badgeFor(item.id);
                  const live = item.id === 'speedTest' && isRunningSpeedTest;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => setSelectedSection(item.id)}
                      title={`${item.title} (${item.shortcut})`}
                      aria-current={active ? 'page' : undefined}
                      className={`group relative flex h-[38px] items-center gap-2.5 rounded-[11px] text-left transition-all duration-200 active:scale-[0.98] ${
                        collapsed ? 'mx-auto w-[44px] justify-center' : 'w-full px-2.5'
                      } ${active ? '' : 'hover:bg-[var(--bg-hover)]'}`}
                      style={
                        active
                          ? {
                              background: `linear-gradient(135deg, color-mix(in srgb, ${item.tint} 20%, var(--bg-active)), color-mix(in srgb, ${item.tint} 8%, var(--bg-pill)))`,
                              boxShadow: `inset 0 1px 0 rgba(255,255,255,0.14), inset 0 0 0 0.5px color-mix(in srgb, ${item.tint} 45%, var(--border-hairline)), 0 6px 18px -8px ${item.tint}88`,
                            }
                          : undefined
                      }
                    >
                      {active && !collapsed && (
                        <span
                          aria-hidden
                          className="absolute top-1/2 left-0 h-[18px] w-[3px] -translate-y-1/2 rounded-r-full"
                          style={{
                            backgroundColor: item.tint,
                            boxShadow: `0 0 12px ${item.tint}`,
                          }}
                        />
                      )}
                      <span className="transition-transform duration-200 group-hover:scale-[1.07]">
                        <NavTile item={item} active={active} size={collapsed ? 26 : 24} />
                      </span>
                      {!collapsed && (
                        <>
                          <span
                            className="flex-1 truncate text-[13px] tracking-[-0.005em]"
                            style={{
                              color: active ? 'var(--text-primary)' : 'color-mix(in srgb, var(--text-primary) 86%, transparent)',
                              fontWeight: active ? 600 : 500,
                            }}
                          >
                            {item.title}
                          </span>
                          {live ? (
                            <SpinnerIcon size={12} color={item.tint} />
                          ) : (
                            <span className="flex items-center gap-1.5">
                              {badge != null && (
                                <span
                                  className="tabular-nums rounded-full px-[6px] py-[1px] text-[10px] font-semibold"
                                  style={{
                                    backgroundColor: active ? `${item.tint}2e` : 'var(--bg-pill)',
                                    color: active ? item.tint : 'var(--text-secondary)',
                                  }}
                                >
                                  {badge}
                                </span>
                              )}
                              <span
                                className="font-mono-code text-[10.5px] transition-opacity"
                                style={{
                                  color: active ? 'var(--text-secondary)' : 'var(--text-tertiary)',
                                  opacity: active ? 0.9 : 0.65,
                                }}
                              >
                                {item.shortcut}
                              </span>
                            </span>
                          )}
                        </>
                      )}
                      {collapsed && badge != null && (
                        <span
                          className="absolute top-[4px] right-[4px] h-[6.5px] w-[6.5px] rounded-full"
                          style={{ backgroundColor: item.tint, boxShadow: '0 0 0 2px var(--bg-canvas)' }}
                        />
                      )}
                    </button>
                  );
                })}
              </div>
            </div>
          ))}
        </nav>

        {/* Non-intrusive Update Pill above bottom bar (expanded sidebar only) */}
        {!collapsed && hasUpdateBadge && (
          <div className="px-2.5 pt-1.5">
            <button
              type="button"
              onClick={() => setUpdaterDialogOpen(true)}
              className="flex h-[32px] w-full items-center gap-2 rounded-[10px] border px-2.5 text-left text-[11.5px] font-medium transition-all hover:brightness-105 active:scale-[0.98]"
              style={{
                background:
                  updaterState.status === 'readyToInstall'
                    ? 'linear-gradient(135deg, color-mix(in srgb, var(--color-green) 18%, var(--bg-card)), color-mix(in srgb, var(--color-accent) 10%, var(--bg-card)))'
                    : 'linear-gradient(135deg, color-mix(in srgb, var(--color-accent) 18%, var(--bg-card)), color-mix(in srgb, var(--color-purple) 10%, var(--bg-card)))',
                borderColor:
                  updaterState.status === 'readyToInstall'
                    ? 'color-mix(in srgb, var(--color-green) 40%, var(--border-hairline))'
                    : 'color-mix(in srgb, var(--color-accent) 40%, var(--border-hairline))',
                color: 'var(--text-primary)',
              }}
            >
              {updaterState.status === 'downloading' ? (
                <SpinnerIcon size={12} color="var(--color-accent)" />
              ) : updaterState.status === 'readyToInstall' ? (
                <RotateCcw size={12.5} style={{ color: 'var(--color-green)' }} />
              ) : (
                <ArrowDownToLine size={12.5} style={{ color: 'var(--color-accent)' }} />
              )}
              <span className="tabular-nums min-w-0 flex-1 truncate">
                {updaterState.status === 'updateAvailable' &&
                  `发现新版本 v${updaterState.info.latestVersion}`}
                {updaterState.status === 'downloading' &&
                  (updaterState.progress.percent != null
                    ? `下载更新 ${Math.round(updaterState.progress.percent)}%`
                    : '正在下载更新…')}
                {updaterState.status === 'readyToInstall' && '重启以完成更新'}
              </span>
              <StatusDot
                tone={updaterState.status === 'readyToInstall' ? 'green' : 'blue'}
                pulsing
                size={6}
              />
            </button>
          </div>
        )}

        {/* Bottom Identity & Settings Bar (matching Liquid Glass design mockup) */}
        <div
          className={`mt-2 shrink-0 border-t px-2.5 py-2.5 ${collapsed ? 'flex flex-col items-center gap-2' : 'flex items-center gap-2'}`}
          style={{ borderColor: 'var(--border-hairline)' }}
        >
          {currentAccount ? (
            <button
              type="button"
              onClick={() => setSelectedSection('dashboard')}
              title={`当前账号：${privacyMode ? maskEmail(currentAccount.email) : currentAccount.email}`}
              className={`group flex min-w-0 items-center gap-2 rounded-[10px] p-1 transition-colors hover:bg-[var(--bg-hover)] ${
                collapsed ? 'justify-center' : 'flex-1 text-left'
              }`}
            >
              <SidebarAvatarRing
                email={currentAccount.email}
                percent={currentOverall}
                masked={privacyMode}
              />
              {!collapsed && (
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[12.5px] font-medium" style={{ color: 'var(--text-primary)' }}>
                    {displayName}
                  </div>
                  <div className="tabular-nums truncate text-[10.5px]" style={{ color: 'var(--text-tertiary)' }}>
                    {currentOverall != null ? `配额 ${Math.round(currentOverall)}%` : '当前活跃'}
                  </div>
                </div>
              )}
            </button>
          ) : !collapsed ? (
            <div className="flex-1 truncate px-1.5 text-[12px]" style={{ color: 'var(--text-tertiary)' }}>
              {displayName}
            </div>
          ) : null}

          <div className={`flex shrink-0 items-center gap-0.5 ${collapsed ? 'flex-col' : ''}`}>
            <button
              type="button"
              onClick={() => void updateConfig({ themeMode: nextTheme })}
              title={`外观：${THEME_META[themeMode].label}（点击切换为${THEME_META[nextTheme].label}）`}
              aria-label="切换外观主题"
              className="inline-flex h-7 w-7 items-center justify-center rounded-[8px] transition-all hover:bg-[var(--bg-hover)] active:scale-95"
              style={{ color: 'var(--text-secondary)' }}
            >
              <ThemeIcon size={14.5} strokeWidth={1.9} />
            </button>
            <button
              type="button"
              onClick={() => (collapsed && hasUpdateBadge ? setUpdaterDialogOpen(true) : setShowSettings(true))}
              title={collapsed && hasUpdateBadge ? '发现新版本，点击查看更新' : '设置 (⌘,)'}
              aria-label="设置"
              className="relative inline-flex h-7 w-7 items-center justify-center rounded-[8px] transition-all hover:bg-[var(--bg-hover)] active:scale-95"
              style={{ color: 'var(--text-secondary)' }}
            >
              <Settings size={14.5} strokeWidth={1.9} />
              {hasUpdateBadge && (
                <span
                  aria-hidden
                  className="absolute top-[4px] right-[4px] h-[6.5px] w-[6.5px] rounded-full"
                  style={{
                    backgroundColor:
                      updaterState.status === 'readyToInstall'
                        ? 'var(--color-green)'
                        : 'var(--color-accent)',
                    boxShadow: '0 0 0 2px var(--bg-canvas)',
                  }}
                />
              )}
            </button>
          </div>
        </div>
      </div>
    </aside>
  );
}

function SidebarAvatarRing({
  email,
  percent,
  masked,
}: {
  email: string;
  percent: number | null;
  masked: boolean;
}) {
  const size = 32;
  const strokeWidth = 2.2;
  const r = (size - strokeWidth) / 2;
  const circ = 2 * Math.PI * r;
  const clamped = percent != null && Number.isFinite(percent) ? Math.max(0, Math.min(100, percent)) : 0;
  const dashOffset = circ * (1 - clamped / 100);
  const color = getQuotaColorVar(percent);

  return (
    <span
      className="relative inline-flex shrink-0 items-center justify-center"
      style={{ width: size, height: size }}
    >
      <svg
        width={size}
        height={size}
        viewBox={`0 0 ${size} ${size}`}
        className="pointer-events-none absolute inset-0 -rotate-90"
        aria-hidden="true"
      >
        <circle
          cx={size / 2}
          cy={size / 2}
          r={r}
          fill="none"
          stroke="var(--bg-pill)"
          strokeWidth={strokeWidth}
        />
        {clamped > 0 && (
          <circle
            cx={size / 2}
            cy={size / 2}
            r={r}
            fill="none"
            stroke={color}
            strokeWidth={strokeWidth}
            strokeLinecap="round"
            strokeDasharray={circ}
            strokeDashoffset={dashOffset}
            style={{
              filter: `drop-shadow(0 0 3px ${color})`,
              transition: 'stroke-dashoffset 0.6s var(--ease-out), stroke 0.3s ease',
            }}
          />
        )}
      </svg>
      <AccountAvatar email={email} size={24} masked={masked} />
    </span>
  );
}
