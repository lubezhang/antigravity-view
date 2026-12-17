import { useEffect, useRef, useState, type UIEvent } from 'react';
import { useAppStore } from '@/stores/appStore';
import { Sidebar } from '@/components/layout/Sidebar';
import { ContentTopBar } from '@/components/layout/ContentTopBar';
import { AuroraBackdrop, IslandToast } from '@/components/layout/Ambient';
import { NAV_BY_ID, NAV_ITEMS, SECTION_BY_DIGIT } from '@/components/layout/navConfig';
import { CommandPalette } from '@/components/layout/CommandPalette';
import { SwitchConfirmDialog } from '@/components/layout/SwitchConfirmDialog';
import { AppBrandIcon } from '@/components/icons/BrandIcons';
import { DashboardPage } from '@/features/dashboard/DashboardPage';
import { AccountsPage } from '@/features/accounts/AccountsPage';
import { TokenUsagePage } from '@/features/token-usage/TokenUsagePage';
import { SpeedTestPage } from '@/features/speed-test/SpeedTestPage';
import { MfaVaultPage } from '@/features/mfa-vault/MfaVaultPage';
import { SettingsDialog } from '@/features/settings/SettingsDialog';
import { UpdateDialog } from '@/features/updater/UpdateDialog';
import { useUpdaterStore } from '@/stores/updaterStore';
import { installPointerSpotlight, useWindowWidth } from '@/lib/hooks';
import type { NavSection } from '@/stores/appStore';

/** Below this window width the sidebar auto-collapses into an icon rail. */
const AUTO_COLLAPSE_WIDTH = 1120;

export function App() {
  const init = useAppStore((s) => s.init);
  const initUpdater = useUpdaterStore((s) => s.init);
  const bootstrapped = useAppStore((s) => s.bootstrapped);
  const bootstrapError = useAppStore((s) => s.bootstrapError);
  const selectedSection = useAppStore((s) => s.selectedSection);
  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const sidebarCollapsed = useAppStore((s) => s.sidebarCollapsed);
  const toggleSidebar = useAppStore((s) => s.toggleSidebar);
  const showCommandPalette = useAppStore((s) => s.showCommandPalette);
  const setShowCommandPalette = useAppStore((s) => s.setShowCommandPalette);
  const showSettings = useAppStore((s) => s.showSettings);
  const setShowSettings = useAppStore((s) => s.setShowSettings);
  const openAddAccountModal = useAppStore((s) => s.openAddAccountModal);
  const refreshAllQuotas = useAppStore((s) => s.refreshAllQuotas);
  const switchToRecommended = useAppStore((s) => s.switchToRecommended);
  const toast = useAppStore((s) => s.toast);
  const dismissToast = useAppStore((s) => s.dismissToast);

  const windowWidth = useWindowWidth();
  const collapsed = sidebarCollapsed || windowWidth < AUTO_COLLAPSE_WIDTH;
  const [scrolled, setScrolled] = useState(false);
  const scrolledRef = useRef(false);

  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let cleanupUpdater: (() => void) | undefined;
    let disposed = false;
    void init().then((fn) => {
      if (disposed) {
        fn();
      } else {
        cleanup = fn;
      }
    });
    void initUpdater().then((fn) => {
      if (disposed) {
        fn();
      } else {
        cleanupUpdater = fn;
      }
    });
    return () => {
      disposed = true;
      cleanup?.();
      cleanupUpdater?.();
    };
  }, [init, initUpdater]);

  useEffect(() => installPointerSpotlight(), []);

  // Dev-only deep link for visual QA: ?section=tokenUsage
  useEffect(() => {
    if (!import.meta.env.DEV) return;
    const sec = new URLSearchParams(window.location.search).get('section');
    if (sec && NAV_ITEMS.some((n) => n.id === sec)) setSelectedSection(sec as NavSection);
  }, [setSelectedSection]);

  // Reset large-title collapse when switching pages
  useEffect(() => {
    scrolledRef.current = false;
    setScrolled(false);
  }, [selectedSection]);

  const handleScrollCapture = (e: UIEvent<HTMLElement>) => {
    const el = e.target as HTMLElement;
    if (!el || typeof el.scrollTop !== 'number') return;
    // Only react to the page's primary vertical scroller
    if (el.clientHeight < (e.currentTarget.clientHeight ?? 0) * 0.6) return;
    const next = el.scrollTop > 12;
    if (next !== scrolledRef.current) {
      scrolledRef.current = next;
      setScrolled(next);
    }
  };

  // Global macOS Keyboard Shortcuts (⌘K, ⌘R, ⌘N, ⇧⌘S, ⌘,, ⌘\, ⌘1..⌘5)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (!mod) return;
      const key = e.key.toLowerCase();

      if (key === 'k' && !e.shiftKey) {
        e.preventDefault();
        setShowCommandPalette(!showCommandPalette);
        return;
      }
      if (key === 'r' && !e.shiftKey) {
        e.preventDefault();
        void refreshAllQuotas();
        return;
      }
      if (key === 'n' && !e.shiftKey) {
        e.preventDefault();
        setSelectedSection('accounts');
        openAddAccountModal();
        return;
      }
      if (key === 's' && e.shiftKey) {
        e.preventDefault();
        void switchToRecommended();
        return;
      }
      if (key === ',' && !e.shiftKey) {
        e.preventDefault();
        setShowSettings(!showSettings);
        return;
      }
      if (key === '\\' && !e.shiftKey) {
        e.preventDefault();
        toggleSidebar();
        return;
      }
      if (!e.shiftKey && SECTION_BY_DIGIT[key]) {
        e.preventDefault();
        setSelectedSection(SECTION_BY_DIGIT[key]);
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    showCommandPalette,
    showSettings,
    setShowCommandPalette,
    setShowSettings,
    setSelectedSection,
    openAddAccountModal,
    refreshAllQuotas,
    switchToRecommended,
    toggleSidebar,
  ]);

  const tint = NAV_BY_ID[selectedSection]?.tint ?? '#4F7CFF';

  return (
    <div className="relative flex h-screen w-screen overflow-hidden" style={{ color: 'var(--text-primary)' }}>
      <Sidebar collapsed={collapsed} />

      <div
        className="content-sheet relative my-2 mr-2 ml-2 flex min-w-0 flex-1 flex-col overflow-hidden"
        style={{
          borderRadius: 'var(--radius-sheet)',
          backgroundColor: 'var(--bg-canvas)',
          boxShadow: 'var(--shadow-sheet)',
        }}
      >
        <AuroraBackdrop tint={tint} />
        <ContentTopBar scrolled={scrolled} />

        <main className="relative min-h-0 flex-1 overflow-hidden" onScrollCapture={handleScrollCapture}>
          {!bootstrapped ? (
            <BootSplash />
          ) : bootstrapError ? (
            <div className="flex h-full w-full flex-col items-center justify-center gap-3 p-6 text-center">
              <div className="text-[15px] font-semibold" style={{ color: 'var(--color-red)' }}>
                后端初始化失败
              </div>
              <p className="max-w-[460px] text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
                {bootstrapError}
              </p>
              <button
                type="button"
                onClick={() => void init()}
                className="btn-primary rounded-[8px] px-4 py-1.5 text-[12.5px] font-medium"
              >
                重试
              </button>
            </div>
          ) : (
            <div key={selectedSection} className="animate-page-enter h-full w-full">
              {selectedSection === 'dashboard' && <DashboardPage />}
              {selectedSection === 'accounts' && <AccountsPage />}
              {selectedSection === 'tokenUsage' && <TokenUsagePage />}
              {selectedSection === 'speedTest' && <SpeedTestPage />}
              {selectedSection === 'mfaVault' && <MfaVaultPage />}
            </div>
          )}
        </main>

        <IslandToast toast={toast} onDismiss={dismissToast} />
      </div>

      {/* Global Overlays */}
      <CommandPalette />
      <SettingsDialog />
      <UpdateDialog />
      <SwitchConfirmDialog />
    </div>
  );
}

function BootSplash() {
  return (
    <div className="flex h-full w-full flex-col items-center justify-center gap-5">
      <div className="relative">
        <div
          aria-hidden
          className="animate-glow-pulse absolute -inset-6 rounded-full blur-2xl"
          style={{ backgroundImage: 'var(--grad-brand)', opacity: 0.45 }}
        />
        <AppBrandIcon size={64} className="animate-float-y relative" />
      </div>
      <div className="flex flex-col items-center gap-2">
        <span className="font-display text-[15px] font-semibold tracking-[-0.01em]">Antigravity View</span>
        <div className="h-[3px] w-[140px] overflow-hidden rounded-full" style={{ backgroundColor: 'var(--bg-pill)' }}>
          <div
            className="animate-gradient-pan h-full w-full rounded-full"
            style={{ backgroundImage: 'linear-gradient(90deg, transparent, #6E8BFF, #A855F7, transparent)' }}
          />
        </div>
        <span className="text-[12px]" style={{ color: 'var(--text-tertiary)' }}>
          正在唤醒引擎…
        </span>
      </div>
    </div>
  );
}
