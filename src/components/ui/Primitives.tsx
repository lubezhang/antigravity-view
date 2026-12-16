import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import {
  AlertCircle,
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  Info,
  RefreshCw,
  X,
} from 'lucide-react';

// ---------------------------------------------------------------------------
// KeyCap
// ---------------------------------------------------------------------------

export interface KeyCapProps {
  children: ReactNode;
  className?: string;
}

/**
 * macOS rounded keyboard shortcut cap matching Swift `KeyCap`.
 */
export function KeyCap({ children, className = '' }: KeyCapProps) {
  return (
    <kbd
      className={`font-rounded inline-flex items-center justify-center rounded-[4px] border px-[5px] py-[1.5px] text-[10.5px] leading-none font-medium select-none ${className}`.trim()}
      style={{
        color: 'var(--text-secondary)',
        backgroundColor: 'var(--bg-pill)',
        borderColor: 'var(--border-hairline)',
      }}
    >
      {children}
    </kbd>
  );
}

// ---------------------------------------------------------------------------
// StatusDot
// ---------------------------------------------------------------------------

export type StatusDotTone = 'green' | 'orange' | 'red' | 'blue' | 'purple' | 'teal' | 'gray';

const STATUS_DOT_COLORS: Record<StatusDotTone, string> = {
  green: 'var(--color-green)',
  orange: 'var(--color-orange)',
  red: 'var(--color-red)',
  blue: 'var(--color-accent)',
  purple: 'var(--color-purple)',
  teal: 'var(--color-teal)',
  gray: 'var(--text-tertiary)',
};

export interface StatusDotProps {
  tone?: StatusDotTone;
  /** Explicit CSS color override (takes precedence over `tone`) */
  color?: string;
  pulsing?: boolean;
  size?: number;
  className?: string;
  title?: string;
}

/**
 * Status indicator dot with optional expanding pulse ring matching Swift `StatusDot`.
 */
export function StatusDot({
  tone = 'green',
  color,
  pulsing = false,
  size = 7.5,
  className = '',
  title,
}: StatusDotProps) {
  const dotColor = color ?? STATUS_DOT_COLORS[tone];

  return (
    <span
      title={title}
      aria-hidden={title ? undefined : true}
      className={`relative inline-flex shrink-0 items-center justify-center ${className}`.trim()}
      style={{ width: size, height: size }}
    >
      {pulsing && (
        <span
          className="absolute inset-0 animate-ping rounded-full opacity-50"
          style={{
            backgroundColor: dotColor,
            animationDuration: '1.5s',
          }}
        />
      )}
      <span
        className="relative inline-block rounded-full"
        style={{
          width: size,
          height: size,
          backgroundColor: dotColor,
        }}
      />
    </span>
  );
}

// ---------------------------------------------------------------------------
// SegmentedControl
// ---------------------------------------------------------------------------

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  icon?: ReactNode;
  badge?: string | number;
  disabled?: boolean;
}

export interface SegmentedControlProps<T extends string> {
  options: readonly SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
  size?: 'sm' | 'md';
  fullWidth?: boolean;
  ariaLabel?: string;
  className?: string;
}

/**
 * macOS Sequoia segmented control with elevated active thumb and arrow-key navigation.
 */
export function SegmentedControl<T extends string>({
  options,
  value,
  onChange,
  size = 'md',
  fullWidth = false,
  ariaLabel,
  className = '',
}: SegmentedControlProps<T>) {
  const groupRef = useRef<HTMLDivElement>(null);

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
    e.preventDefault();
    const dir = e.key === 'ArrowRight' ? 1 : -1;
    const len = options.length;
    for (let step = 1; step <= len; step += 1) {
      const nextIdx = (idx + dir * step + len) % len;
      const opt = options[nextIdx];
      if (opt && !opt.disabled) {
        onChange(opt.value);
        const btns = groupRef.current?.querySelectorAll<HTMLButtonElement>('[role="radio"]');
        btns?.[nextIdx]?.focus();
        break;
      }
    }
  };

  const buttonPadding = size === 'sm' ? 'px-2.5 py-1 text-[11.5px]' : 'px-3 py-[5px] text-[12.5px]';

  return (
    <div
      ref={groupRef}
      role="radiogroup"
      aria-label={ariaLabel}
      className={`inline-flex items-center gap-[2px] rounded-[9px] border p-[2px] select-none ${
        fullWidth ? 'flex w-full' : ''
      } ${className}`.trim()}
      style={{
        backgroundColor: 'var(--bg-pill)',
        borderColor: 'var(--border-hairline)',
      }}
    >
      {options.map((opt, idx) => {
        const active = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            role="radio"
            aria-checked={active}
            disabled={opt.disabled}
            tabIndex={active ? 0 : -1}
            onClick={() => !opt.disabled && onChange(opt.value)}
            onKeyDown={(e) => handleKeyDown(e, idx)}
            className={`inline-flex items-center justify-center gap-1.5 rounded-[7px] font-medium whitespace-nowrap transition-all duration-150 focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--color-accent)] disabled:cursor-not-allowed disabled:opacity-40 ${buttonPadding} ${
              fullWidth ? 'flex-1' : ''
            }`.trim()}
            style={
              active
                ? {
                    backgroundColor: 'var(--bg-card)',
                    color: 'var(--text-primary)',
                    boxShadow: '0 1px 2px rgba(0, 0, 0, 0.08), 0 0 0 0.5px var(--border-hairline)',
                  }
                : {
                    color: 'var(--text-secondary)',
                  }
            }
          >
            {opt.icon && <span className="inline-flex shrink-0 items-center">{opt.icon}</span>}
            <span>{opt.label}</span>
            {opt.badge !== undefined && (
              <span
                className="tabular-nums rounded-full px-1.5 py-[0.5px] text-[10px] font-semibold"
                style={{
                  backgroundColor: active
                    ? 'color-mix(in srgb, var(--color-accent) 14%, transparent)'
                    : 'var(--bg-hover)',
                  color: active ? 'var(--color-accent)' : 'var(--text-secondary)',
                }}
              >
                {opt.badge}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Modal (macOS Sheet Dialog with Esc, Backdrop, Focus Trap & Scroll Lock)
// ---------------------------------------------------------------------------

export interface ModalProps {
  open: boolean;
  onClose: () => void;
  title?: ReactNode;
  subtitle?: ReactNode;
  headerExtra?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
  size?: 'sm' | 'md' | 'lg' | 'xl';
  closeOnBackdrop?: boolean;
  closeOnEsc?: boolean;
  showCloseButton?: boolean;
  bodyClassName?: string;
  className?: string;
}

const MODAL_SIZE_CLASS: Record<NonNullable<ModalProps['size']>, string> = {
  sm: 'max-w-[420px]',
  md: 'max-w-[560px]',
  lg: 'max-w-[720px]',
  xl: 'max-w-[880px]',
};

const FOCUSABLE_SELECTOR = [
  'a[href]',
  'area[href]',
  'button:not([disabled])',
  'input:not([disabled]):not([type="hidden"])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[tabindex]:not([tabindex="-1"])',
].join(', ');

let openModalCount = 0;
let savedBodyOverflow = '';

function lockBodyScroll() {
  if (typeof document === 'undefined') return;
  if (openModalCount === 0) {
    savedBodyOverflow = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
  }
  openModalCount += 1;
}

function unlockBodyScroll() {
  if (typeof document === 'undefined') return;
  openModalCount = Math.max(0, openModalCount - 1);
  if (openModalCount === 0) {
    document.body.style.overflow = savedBodyOverflow;
  }
}

/**
 * macOS Sequoia sheet modal with smooth scale/opacity transitions, Esc close,
 * backdrop click close, keyboard focus trapping, and body scroll lock.
 */
export function Modal({
  open,
  onClose,
  title,
  subtitle,
  headerExtra,
  footer,
  children,
  size = 'md',
  closeOnBackdrop = true,
  closeOnEsc = true,
  showCloseButton = true,
  bodyClassName = '',
  className = '',
}: ModalProps) {
  const [rendered, setRendered] = useState(open);
  const [visible, setVisible] = useState(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  const previouslyFocusedRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  const titleId = useId();
  const subtitleId = useId();

  onCloseRef.current = onClose;

  // Manage enter/exit animation mount lifecycle
  useEffect(() => {
    if (open) {
      setRendered(true);
      const raf1 = requestAnimationFrame(() => {
        requestAnimationFrame(() => {
          setVisible(true);
        });
      });
      return () => cancelAnimationFrame(raf1);
    }

    setVisible(false);
    const timer = window.setTimeout(() => {
      setRendered(false);
    }, 180);
    return () => window.clearTimeout(timer);
  }, [open]);

  // Body scroll containment + focus save/restore
  useEffect(() => {
    if (!open) return;

    previouslyFocusedRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    lockBodyScroll();

    const raf = requestAnimationFrame(() => {
      const container = dialogRef.current;
      if (!container) return;
      const focusables = container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR);
      const firstTarget = focusables[0] ?? container;
      firstTarget.focus({ preventScroll: true });
    });

    return () => {
      cancelAnimationFrame(raf);
      unlockBodyScroll();
      const prev = previouslyFocusedRef.current;
      if (prev && prev.isConnected) {
        prev.focus({ preventScroll: true });
      }
    };
  }, [open]);

  // Esc key & focus trap listener
  useEffect(() => {
    if (!open) return;

    const handleGlobalKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape' && closeOnEsc) {
        e.stopPropagation();
        onCloseRef.current();
        return;
      }

      if (e.key === 'Tab') {
        const container = dialogRef.current;
        if (!container) return;
        const focusables = Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
          (el) => el.offsetParent !== null || el === document.activeElement
        );
        if (focusables.length === 0) {
          e.preventDefault();
          container.focus();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        const active = document.activeElement;

        if (e.shiftKey) {
          if (active === first || !container.contains(active)) {
            e.preventDefault();
            last.focus();
          }
        } else if (active === last || !container.contains(active)) {
          e.preventDefault();
          first.focus();
        }
      }
    };

    document.addEventListener('keydown', handleGlobalKeyDown);
    return () => document.removeEventListener('keydown', handleGlobalKeyDown);
  }, [open, closeOnEsc]);

  const handleBackdropMouseDown = (e: MouseEvent<HTMLDivElement>) => {
    if (closeOnBackdrop && e.target === e.currentTarget) {
      onClose();
    }
  };

  if (!rendered || typeof document === 'undefined') return null;

  const hasHeader = Boolean(title || subtitle || headerExtra || showCloseButton);

  return createPortal(
    <div
      onMouseDown={handleBackdropMouseDown}
      className={`fixed inset-0 z-50 flex items-center justify-center p-4 transition-opacity duration-180 ease-out ${
        visible ? 'opacity-100' : 'pointer-events-none opacity-0'
      }`}
      style={{
        backgroundColor: 'rgba(0, 0, 0, 0.34)',
        backdropFilter: 'blur(4px)',
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={title ? titleId : undefined}
        aria-describedby={subtitle ? subtitleId : undefined}
        tabIndex={-1}
        className={`flex max-h-[86vh] w-full flex-col overflow-hidden rounded-[var(--radius-card)] border outline-none transition-[transform,opacity] duration-180 ease-out ${
          MODAL_SIZE_CLASS[size]
        } ${visible ? 'scale-100 opacity-100' : 'scale-[0.96] opacity-0'} ${className}`.trim()}
        style={{
          backgroundColor: 'var(--bg-card)',
          borderColor: 'var(--border-hairline)',
          boxShadow: '0 22px 60px rgba(0, 0, 0, 0.24), 0 4px 16px rgba(0, 0, 0, 0.12)',
        }}
      >
        {hasHeader && (
          <div
            className="flex shrink-0 items-start justify-between gap-3 border-b px-5 py-4"
            style={{ borderColor: 'var(--border-hairline)' }}
          >
            <div className="min-w-0 flex-1">
              {title && (
                <h2
                  id={titleId}
                  className="font-rounded truncate text-[16px] leading-snug font-bold"
                  style={{ color: 'var(--text-primary)' }}
                >
                  {title}
                </h2>
              )}
              {subtitle && (
                <p
                  id={subtitleId}
                  className="mt-0.5 text-[12.5px] leading-normal"
                  style={{ color: 'var(--text-secondary)' }}
                >
                  {subtitle}
                </p>
              )}
            </div>

            <div className="flex shrink-0 items-center gap-2">
              {headerExtra}
              {showCloseButton && (
                <button
                  type="button"
                  onClick={onClose}
                  aria-label="关闭窗口"
                  className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] transition-colors duration-150 hover:bg-[var(--bg-hover)] focus-visible:outline-2 focus-visible:outline-[var(--color-accent)]"
                  style={{ color: 'var(--text-secondary)' }}
                >
                  <X size={15} strokeWidth={2} />
                </button>
              )}
            </div>
          </div>
        )}

        <div className={`min-h-0 flex-1 overflow-y-auto overscroll-contain px-5 py-4 ${bodyClassName}`.trim()}>
          {children}
        </div>

        {footer && (
          <div
            className="flex shrink-0 items-center justify-end gap-2.5 border-t px-5 py-3.5"
            style={{
              borderColor: 'var(--border-hairline)',
              backgroundColor: 'color-mix(in srgb, var(--bg-well) 60%, var(--bg-card))',
            }}
          >
            {footer}
          </div>
        )}
      </div>
    </div>,
    document.body
  );
}

// ---------------------------------------------------------------------------
// Toast
// ---------------------------------------------------------------------------

export type ToastTone = 'success' | 'error' | 'warning' | 'info';

export interface ToastProps {
  message: string;
  tone?: ToastTone;
  visible?: boolean;
  onDismiss?: () => void;
  className?: string;
}

/**
 * Floating frosted macOS capsule toast matching Swift `ToastView`.
 */
export function Toast({
  message,
  tone = 'success',
  visible = true,
  onDismiss,
  className = '',
}: ToastProps) {
  if (!visible || !message) return null;

  const icon = (() => {
    switch (tone) {
      case 'success':
        return <CheckCircle2 size={15} style={{ color: 'var(--color-green)' }} />;
      case 'error':
        return <AlertCircle size={15} style={{ color: 'var(--color-red)' }} />;
      case 'warning':
        return <AlertTriangle size={15} style={{ color: 'var(--color-orange)' }} />;
      case 'info':
        return <Info size={15} style={{ color: 'var(--color-accent)' }} />;
    }
  })();

  return (
    <div
      role="status"
      aria-live="polite"
      className={`inline-flex items-center gap-2 rounded-full border px-4 py-2.5 text-[13px] font-medium backdrop-blur-md transition-all duration-200 select-none ${className}`.trim()}
      style={{
        backgroundColor: 'color-mix(in srgb, var(--bg-card) 88%, transparent)',
        borderColor: 'var(--border-hairline)',
        color: 'var(--text-primary)',
        boxShadow: '0 8px 24px rgba(0, 0, 0, 0.16)',
      }}
    >
      <span className="inline-flex shrink-0 items-center">{icon}</span>
      <span className="max-w-[420px] truncate">{message}</span>
      {onDismiss && (
        <button
          type="button"
          onClick={onDismiss}
          aria-label="关闭提示"
          className="ml-0.5 inline-flex h-4 w-4 items-center justify-center rounded-full transition-colors hover:bg-[var(--bg-hover)]"
          style={{ color: 'var(--text-tertiary)' }}
        >
          <X size={12} />
        </button>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// SpinnerIcon
// ---------------------------------------------------------------------------

export interface SpinnerIconProps {
  size?: number;
  color?: string;
  /** `"ring"` renders a crisp circular arc spinner; `"refresh"` renders a continuous rotating RefreshCw */
  variant?: 'ring' | 'refresh';
  className?: string;
  style?: CSSProperties;
}

/**
 * Continuous smooth 360-degree spinner matching Swift `ContinuousSpinningIcon`.
 */
export function SpinnerIcon({
  size = 14,
  color = 'currentColor',
  variant = 'ring',
  className = '',
  style,
}: SpinnerIconProps) {
  if (variant === 'refresh') {
    return (
      <RefreshCw
        size={size}
        strokeWidth={2.2}
        aria-hidden="true"
        className={`animate-spin-smooth shrink-0 ${className}`.trim()}
        style={{ color, ...style }}
      />
    );
  }

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      aria-hidden="true"
      className={`animate-spin-smooth shrink-0 ${className}`.trim()}
      style={{ color, ...style }}
    >
      <circle
        cx="8"
        cy="8"
        r="6"
        stroke="currentColor"
        strokeOpacity="0.22"
        strokeWidth="2"
      />
      <path
        d="M 14 8 A 6 6 0 0 0 8 2"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
      />
    </svg>
  );
}

// ---------------------------------------------------------------------------
// CopyButton
// ---------------------------------------------------------------------------

export interface CopyButtonProps {
  /** Text written to the clipboard when clicked */
  text: string;
  /** Optional custom copy callback (e.g. Tauri clipboard plugin or toast trigger) */
  onCopied?: (text: string) => void;
  /** Optional custom async copy writer overriding navigator.clipboard */
  copyWriter?: (text: string) => Promise<void> | void;
  variant?: 'icon' | 'pill';
  size?: 'xs' | 'sm' | 'md';
  label?: string;
  copiedLabel?: string;
  title?: string;
  disabled?: boolean;
  className?: string;
}

async function defaultCopyToClipboard(value: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(value);
      return true;
    } catch {
      // Fallback below
    }
  }
  if (typeof document === 'undefined') return false;
  try {
    const textarea = document.createElement('textarea');
    textarea.value = value;
    textarea.setAttribute('readonly', '');
    textarea.style.position = 'fixed';
    textarea.style.opacity = '0';
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(textarea);
    return ok;
  } catch {
    return false;
  }
}

/**
 * One-click clipboard button with 1.4s green checkmark confirmation matching Swift `AccountActionDock`.
 */
export function CopyButton({
  text,
  onCopied,
  copyWriter,
  variant = 'icon',
  size = 'sm',
  label = '复制',
  copiedLabel = '已复制',
  title = '复制',
  disabled = false,
  className = '',
}: CopyButtonProps) {
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const handleClick = useCallback(
    async (e: MouseEvent<HTMLButtonElement>) => {
      e.stopPropagation();
      if (disabled || !text) return;

      let ok = true;
      if (copyWriter) {
        try {
          await copyWriter(text);
        } catch {
          ok = false;
        }
      } else {
        ok = await defaultCopyToClipboard(text);
      }

      if (!ok) return;

      setCopied(true);
      onCopied?.(text);
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
      timerRef.current = window.setTimeout(() => {
        setCopied(false);
        timerRef.current = null;
      }, 1400);
    },
    [copyWriter, disabled, onCopied, text]
  );

  const iconSize = size === 'xs' ? 11 : size === 'md' ? 14 : 12.5;
  const iconNode = copied ? <Check size={iconSize} strokeWidth={2.4} /> : <Copy size={iconSize} strokeWidth={2} />;

  if (variant === 'pill') {
    const padClass =
      size === 'xs'
        ? 'px-2 py-[3px] text-[11px] gap-1'
        : size === 'md'
          ? 'px-3 py-1.5 text-[12.5px] gap-1.5'
          : 'px-2.5 py-1 text-[11.5px] gap-1';

    return (
      <button
        type="button"
        disabled={disabled || !text}
        onClick={handleClick}
        title={copied ? copiedLabel : title}
        className={`inline-flex shrink-0 items-center rounded-[7px] border font-medium transition-all duration-150 active:scale-[0.96] disabled:cursor-not-allowed disabled:opacity-45 ${padClass} ${className}`.trim()}
        style={
          copied
            ? {
                color: 'var(--color-green)',
                backgroundColor: 'color-mix(in srgb, var(--color-green) 14%, transparent)',
                borderColor: 'color-mix(in srgb, var(--color-green) 32%, transparent)',
              }
            : {
                color: 'var(--text-primary)',
                backgroundColor: 'var(--bg-card)',
                borderColor: 'var(--border-hairline)',
              }
        }
      >
        {iconNode}
        <span>{copied ? copiedLabel : label}</span>
      </button>
    );
  }

  const boxSize = size === 'xs' ? 22 : size === 'md' ? 30 : 27;

  return (
    <button
      type="button"
      disabled={disabled || !text}
      onClick={handleClick}
      title={copied ? copiedLabel : title}
      aria-label={copied ? copiedLabel : title}
      className={`inline-flex shrink-0 items-center justify-center rounded-[7px] border transition-all duration-150 active:scale-[0.92] disabled:cursor-not-allowed disabled:opacity-45 ${className}`.trim()}
      style={{
        width: boxSize,
        height: boxSize,
        color: copied ? 'var(--color-green)' : 'var(--text-secondary)',
        backgroundColor: copied
          ? 'color-mix(in srgb, var(--color-green) 14%, transparent)'
          : 'var(--bg-hover)',
        borderColor: copied
          ? 'color-mix(in srgb, var(--color-green) 32%, transparent)'
          : 'var(--border-hairline)',
      }}
    >
      {iconNode}
    </button>
  );
}
