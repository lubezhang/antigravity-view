import { useEffect } from 'react';
import { useAppStore, type NavSection } from '@/stores/appStore';
import { UnifiedToolbar } from '@/components/layout/UnifiedToolbar';
import { CommandPalette } from '@/components/layout/CommandPalette';
import { SwitchConfirmDialog } from '@/components/layout/SwitchConfirmDialog';
import { SpinnerIcon, Toast } from '@/components/ui/Primitives';
import { AccountsPage } from '@/features/accounts/AccountsPage';
import { TokenUsagePage } from '@/features/token-usage/TokenUsagePage';
import { SpeedTestPage } from '@/features/speed-test/SpeedTestPage';
import { MfaVaultPage } from '@/features/mfa-vault/MfaVaultPage';
import { SettingsDialog } from '@/features/settings/SettingsDialog';

const SECTION_BY_DIGIT: Record<string, NavSection> = {
  '1': 'accounts',
  '2': 'tokenUsage',
  '3': 'speedTest',
  '4': 'mfaVault',
};

export function App() {
  const init = useAppStore((s) => s.init);
  const bootstrapped = useAppStore((s) => s.bootstrapped);
  const bootstrapError = useAppStore((s) => s.bootstrapError);
  const selectedSection = useAppStore((s) => s.selectedSection);
  const setSelectedSection = useAppStore((s) => s.setSelectedSection);
  const showCommandPalette = useAppStore((s) => s.showCommandPalette);
  const setShowCommandPalette = useAppStore((s) => s.setShowCommandPalette);
  const showSettings = useAppStore((s) => s.showSettings);
  const setShowSettings = useAppStore((s) => s.setShowSettings);
  const openAddAccountModal = useAppStore((s) => s.openAddAccountModal);
  const refreshAllQuotas = useAppStore((s) => s.refreshAllQuotas);
  const switchToRecommended = useAppStore((s) => s.switchToRecommended);
  const toast = useAppStore((s) => s.toast);
  const dismissToast = useAppStore((s) => s.dismissToast);

  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let disposed = false;
    void init().then((fn) => {
      if (disposed) {
        fn();
      } else {
        cleanup = fn;
      }
    });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [init]);

  // Global macOS Keyboard Shortcuts (⌘K, ⌘R, ⌘N, ⇧⌘S, ⌘,, ⌘1..⌘4)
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
  ]);

  return (
    <div
      className="relative flex h-screen w-screen flex-col overflow-hidden"
      style={{ backgroundColor: 'var(--bg-canvas)', color: 'var(--text-primary)' }}
    >
      <UnifiedToolbar />

      <main className="relative min-h-0 flex-1 overflow-hidden">
        {!bootstrapped ? (
          <div className="flex h-full w-full flex-col items-center justify-center gap-3">
            <SpinnerIcon size={22} color="var(--color-accent)" />
            <span className="text-[13px]" style={{ color: 'var(--text-secondary)' }}>
              正在初始化 Antigravity View…
            </span>
          </div>
        ) : bootstrapError ? (
          <div className="flex h-full w-full flex-col items-center justify-center gap-3 p-6 text-center">
            <div className="text-[14px] font-semibold" style={{ color: 'var(--color-red)' }}>
              后端初始化失败
            </div>
            <p className="max-w-[460px] text-[12.5px]" style={{ color: 'var(--text-secondary)' }}>
              {bootstrapError}
            </p>
            <button
              type="button"
              onClick={() => void init()}
              className="rounded-[8px] px-4 py-1.5 text-[12.5px] font-medium text-white"
              style={{ backgroundColor: 'var(--color-accent)' }}
            >
              重试
            </button>
          </div>
        ) : (
          <>
            {selectedSection === 'accounts' && <AccountsPage />}
            {selectedSection === 'tokenUsage' && <TokenUsagePage />}
            {selectedSection === 'speedTest' && <SpeedTestPage />}
            {selectedSection === 'mfaVault' && <MfaVaultPage />}
          </>
        )}
      </main>

      {/* Global Overlays */}
      <CommandPalette />
      <SettingsDialog />
      <SwitchConfirmDialog />

      {toast && (
        <div className="pointer-events-none fixed inset-x-0 bottom-5 z-50 flex justify-center px-4">
          <div className="pointer-events-auto">
            <Toast message={toast.message} tone={toast.kind} onDismiss={dismissToast} />
          </div>
        </div>
      )}
    </div>
  );
}
