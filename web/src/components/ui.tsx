import {
  useEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type ReactNode,
  type SelectHTMLAttributes,
  type TextareaHTMLAttributes,
} from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown, Copy, LoaderCircle, X } from 'lucide-react';
import { cx } from '../lib/format';

/* Motion vocabulary: fill, text and transform only, never borders. */
const MOTION =
  'transition-[background-color,color,box-shadow,transform,opacity] duration-200 ease-out-soft';

/* ------------------------------- Button ------------------------------- */

type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger';
type ButtonSize = 'sm' | 'md';

const BUTTON_VARIANT: Record<ButtonVariant, string> = {
  primary: 'bg-accent text-white hover:bg-accent-strong active:bg-accent-strong',
  secondary: 'border border-line bg-surface text-ink hover:bg-sunk active:bg-line',
  ghost: 'text-ink-2 hover:bg-sunk hover:text-ink active:bg-line',
  danger: 'border border-line bg-surface text-accent-strong hover:bg-accent-soft active:bg-accent-soft',
};

const BUTTON_SIZE: Record<ButtonSize, string> = {
  sm: 'h-8 gap-1.5 px-3 text-xs [&_svg]:size-3.5',
  md: 'h-9 gap-2 px-3.5 text-sm [&_svg]:size-4',
};

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  icon?: ReactNode;
  iconRight?: ReactNode;
  loading?: boolean;
}

export function Button({
  variant = 'secondary',
  size = 'md',
  icon,
  iconRight,
  loading = false,
  className,
  children,
  disabled,
  type = 'button',
  ...rest
}: ButtonProps) {
  return (
    <button
      type={type}
      disabled={disabled || loading}
      className={cx(
        'inline-flex shrink-0 items-center justify-center rounded-ctl font-medium whitespace-nowrap select-none',
        'active:scale-[0.97] disabled:pointer-events-none disabled:opacity-50',
        MOTION,
        BUTTON_VARIANT[variant],
        BUTTON_SIZE[size],
        className,
      )}
      {...rest}
    >
      {loading ? <LoaderCircle className="animate-spin" aria-hidden /> : icon}
      {children}
      {iconRight}
    </button>
  );
}

export interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  label: string;
  size?: 'sm' | 'md';
  tone?: 'default' | 'danger';
  active?: boolean;
}

export function IconButton({
  label,
  size = 'sm',
  tone = 'default',
  active = false,
  className,
  children,
  type = 'button',
  ...rest
}: IconButtonProps) {
  return (
    <button
      type={type}
      aria-label={label}
      title={label}
      aria-pressed={active || undefined}
      className={cx(
        'inline-flex shrink-0 items-center justify-center rounded-ctl active:scale-[0.96] disabled:pointer-events-none disabled:opacity-40',
        size === 'sm' ? 'size-8 [&_svg]:size-4' : 'size-9 [&_svg]:size-4',
        tone === 'danger'
          ? 'text-ink-3 hover:bg-accent-soft hover:text-accent-strong'
          : active
            ? 'bg-sunk text-ink'
            : 'text-ink-2 hover:bg-sunk hover:text-ink',
        MOTION,
        className,
      )}
      {...rest}
    >
      {children}
    </button>
  );
}

/* ------------------------------- Badge -------------------------------- */

type BadgeTone = 'neutral' | 'ok' | 'warn' | 'error' | 'accent';

const BADGE_TONE: Record<BadgeTone, string> = {
  neutral: 'bg-sunk text-ink-2',
  ok: 'bg-ok-soft text-ok',
  warn: 'bg-warn-soft text-warn',
  error: 'bg-accent-soft text-accent-strong',
  accent: 'bg-accent-soft text-accent-strong',
};

export function Badge({
  tone = 'neutral',
  children,
  className,
}: {
  tone?: BadgeTone;
  children: ReactNode;
  className?: string;
}) {
  return (
    <span
      className={cx(
        'inline-flex h-5 shrink-0 items-center gap-1.5 rounded-ctl px-1.5 text-2xs font-medium whitespace-nowrap',
        BADGE_TONE[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}

export function StatusDot({
  tone = 'neutral',
  pulse = false,
}: {
  tone?: 'ok' | 'warn' | 'error' | 'neutral' | 'accent';
  pulse?: boolean;
}) {
  const fill =
    tone === 'ok'
      ? 'bg-ok'
      : tone === 'warn'
        ? 'bg-warn'
        : tone === 'error'
          ? 'bg-accent'
          : tone === 'accent'
            ? 'bg-accent'
            : 'bg-ink-3';
  return <span aria-hidden className={cx('inline-block size-1.5 shrink-0 rounded-full', fill, pulse && 'animate-pulse-dot')} />;
}

/* ------------------------------- Inputs ------------------------------- */

const FIELD_BASE =
  'w-full rounded-ctl border border-line bg-surface px-3 text-base text-ink placeholder:text-ink-3 disabled:cursor-not-allowed disabled:bg-sunk disabled:text-ink-3 md:text-sm';

export function Input({ className, ...rest }: InputHTMLAttributes<HTMLInputElement>) {
  return <input className={cx(FIELD_BASE, 'h-10', className)} {...rest} />;
}

export function Textarea({ className, ...rest }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return <textarea className={cx(FIELD_BASE, 'min-h-24 py-2.5 leading-relaxed', className)} {...rest} />;
}

export function Select({
  className,
  children,
  ...rest
}: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <div className="relative">
      <select
        className={cx(FIELD_BASE, 'h-10 appearance-none pr-9', className)}
        {...rest}
      >
        {children}
      </select>
      <ChevronDown
        aria-hidden
        className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-ink-3"
      />
    </div>
  );
}

export function Field({
  label,
  hint,
  error,
  htmlFor,
  children,
  className,
}: {
  label: string;
  hint?: string;
  error?: string;
  htmlFor?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx('flex min-w-0 flex-col gap-1.5', className)}>
      {htmlFor ? (
        <label htmlFor={htmlFor} className="text-xs font-medium text-ink-2">
          {label}
        </label>
      ) : (
        <span className="text-xs font-medium text-ink-2">{label}</span>
      )}
      {children}
      {error ? (
        <p role="alert" className="text-xs text-accent-strong text-pretty">
          {error}
        </p>
      ) : hint ? (
        <p className="text-xs text-ink-3 text-pretty">{hint}</p>
      ) : null}
    </div>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  disabled = false,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cx(
        'relative inline-flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 transition-colors duration-200 ease-out-soft disabled:cursor-not-allowed disabled:opacity-50',
        checked ? 'bg-accent' : 'bg-line-2',
      )}
    >
      <span
        aria-hidden
        className={cx(
          'size-4 rounded-full bg-surface transition-transform duration-200 ease-out-soft',
          checked ? 'translate-x-4' : 'translate-x-0',
        )}
      />
    </button>
  );
}

/* -------------------------------- Tabs -------------------------------- */

export interface TabItem {
  key: string;
  label: string;
  count?: number;
}

export function Tabs({
  tabs,
  active,
  onChange,
  className,
}: {
  tabs: TabItem[];
  active: string;
  onChange: (key: string) => void;
  className?: string;
}) {
  return (
    <div role="tablist" className={cx('flex items-center gap-5 overflow-x-auto border-b border-line', className)}>
      {tabs.map((tab) => {
        const selected = tab.key === active;
        return (
          <button
            key={tab.key}
            type="button"
            role="tab"
            aria-selected={selected}
            onClick={() => onChange(tab.key)}
            className={cx(
              '-mb-px inline-flex shrink-0 items-center gap-1.5 border-b-2 pt-1 pb-2.5 text-sm whitespace-nowrap transition-colors duration-150 ease-out-soft',
              selected
                ? 'border-accent font-medium text-ink'
                : 'border-transparent text-ink-3 hover:text-ink',
            )}
          >
            {tab.label}
            {tab.count !== undefined ? (
              <span className="text-2xs text-ink-3 tabular-nums">{tab.count}</span>
            ) : null}
          </button>
        );
      })}
    </div>
  );
}

/* ------------------------------- Modal -------------------------------- */

export function Modal({
  open,
  onClose,
  title,
  description,
  children,
  footer,
  width = 'sm:max-w-lg',
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  description?: string;
  children: ReactNode;
  footer?: ReactNode;
  width?: string;
}) {
  const panelRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    panelRef.current?.focus();
    return () => {
      window.removeEventListener('keydown', onKey);
      previous?.focus?.();
    };
  }, [open, onClose]);

  if (!open) return null;

  return createPortal(
    <div
      className="animate-fade fixed inset-0 z-50 flex items-end justify-center bg-ink/40 sm:items-center sm:p-6"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        ref={panelRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className={cx(
          'animate-in flex max-h-[92dvh] w-full flex-col overflow-hidden rounded-t-panel border border-line bg-surface shadow-[0_24px_64px_-24px_rgba(27,21,24,0.45)] focus:outline-none sm:rounded-panel',
          width,
        )}
      >
        <header className="flex items-start justify-between gap-4 border-b border-line px-5 py-4">
          <div className="min-w-0">
            <h2 className="text-md font-semibold tracking-[-0.01em] text-ink text-balance">{title}</h2>
            {description ? (
              <p className="mt-1 text-sm text-ink-2 text-pretty">{description}</p>
            ) : null}
          </div>
          <IconButton label="Close dialog" onClick={onClose}>
            <X />
          </IconButton>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">{children}</div>
        {footer ? (
          <footer className="flex flex-wrap items-center justify-end gap-2 border-t border-line bg-paper px-5 py-3">
            {footer}
          </footer>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}

/* ------------------------------ Clipboard ----------------------------- */

export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fall through to the selection fallback
  }
  try {
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand('copy');
    area.remove();
    return ok;
  } catch {
    return false;
  }
}

export function CopyButton({
  text,
  label = 'Copy',
  showLabel = false,
  className,
  onCopied,
}: {
  text: string;
  label?: string;
  showLabel?: boolean;
  className?: string;
  onCopied?: (ok: boolean) => void;
}) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );

  const onCopy = async () => {
    const ok = await copyText(text);
    if (ok) {
      setCopied(true);
      if (timer.current !== null) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setCopied(false), 1500);
    }
    onCopied?.(ok);
  };

  if (showLabel) {
    return (
      <Button
        size="sm"
        variant="secondary"
        className={className}
        onClick={onCopy}
        icon={copied ? <Check className="text-ok" aria-hidden /> : <Copy aria-hidden />}
        aria-label={copied ? 'Copied' : label}
      >
        {copied ? 'Copied' : label}
      </Button>
    );
  }

  return (
    <IconButton
      label={copied ? 'Copied' : label}
      onClick={onCopy}
      className={cx(className, copied && 'text-ok')}
    >
      {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
    </IconButton>
  );
}

/* -------------------------- Layout primitives ------------------------- */

export function PageHeader({
  title,
  description,
  eyebrow,
  actions,
}: {
  title: string;
  description?: string;
  eyebrow?: string;
  actions?: ReactNode;
}) {
  return (
    <header className="flex flex-col gap-4 md:flex-row md:items-end md:justify-between">
      <div className="min-w-0">
        {eyebrow ? <p className="mono-label mb-1.5">{eyebrow}</p> : null}
        <h1 className="text-xl font-semibold tracking-[-0.02em] text-ink text-balance md:text-2xl">
          {title}
        </h1>
        {description ? (
          <p className="mt-1.5 max-w-[68ch] text-sm text-ink-2 text-pretty">{description}</p>
        ) : null}
      </div>
      {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
    </header>
  );
}

export function Panel({
  title,
  description,
  actions,
  children,
  className,
  bodyClassName,
  flush = false,
}: {
  title?: string;
  description?: string;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  bodyClassName?: string;
  flush?: boolean;
}) {
  const hasHead = Boolean(title || actions);
  return (
    <section className={cx('min-w-0 rounded-panel border border-line bg-surface', className)}>
      {hasHead ? (
        <header className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-b border-line px-4 py-3">
          <div className="min-w-0">
            {title ? <h2 className="text-sm font-medium text-ink">{title}</h2> : null}
            {description ? <p className="mt-0.5 text-xs text-ink-3 text-pretty">{description}</p> : null}
          </div>
          {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
        </header>
      ) : null}
      <div className={cx(flush ? '' : 'p-4', bodyClassName)}>{children}</div>
    </section>
  );
}

export function EmptyState({
  icon,
  title,
  body,
  action,
  className,
}: {
  icon: ReactNode;
  title: string;
  body: string;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        'flex flex-col items-center justify-center rounded-panel border border-line bg-surface px-6 py-12 text-center',
        className,
      )}
    >
      <div className="flex size-10 items-center justify-center rounded-ctl bg-sunk text-ink-2 [&_svg]:size-5">
        {icon}
      </div>
      <h3 className="mt-4 text-md font-semibold tracking-[-0.01em] text-ink text-balance">{title}</h3>
      <p className="mt-1.5 max-w-[46ch] text-sm text-ink-2 text-pretty">{body}</p>
      {action ? <div className="mt-5">{action}</div> : null}
    </div>
  );
}

type CalloutTone = 'info' | 'ok' | 'warn' | 'error';

const CALLOUT_TONE: Record<CalloutTone, string> = {
  info: 'bg-sunk text-ink-2',
  ok: 'bg-ok-soft text-ok',
  warn: 'bg-warn-soft text-warn',
  error: 'bg-accent-soft text-accent-strong',
};

export function Callout({
  tone = 'info',
  icon,
  children,
  className,
}: {
  tone?: CalloutTone;
  icon?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        'flex items-start gap-2.5 rounded-ctl px-3.5 py-2.5 text-sm text-pretty [&_svg]:mt-0.5 [&_svg]:size-4 [&_svg]:shrink-0',
        CALLOUT_TONE[tone],
        className,
      )}
    >
      {icon}
      <div className="min-w-0">{children}</div>
    </div>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded-ctl border border-line bg-surface px-1.5 font-mono text-2xs text-ink-2">
      {children}
    </kbd>
  );
}

/** Small definition row used in inspectors and detail columns. */
export function MetaRow({
  label,
  children,
  mono = false,
}: {
  label: string;
  children: ReactNode;
  mono?: boolean;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5 py-2 sm:flex-row sm:items-baseline sm:gap-4">
      <dt className="w-36 shrink-0 text-xs text-ink-3">{label}</dt>
      <dd className={cx('min-w-0 flex-1 text-sm text-ink break-words', mono && 'font-mono text-xs')}>
        {children}
      </dd>
    </div>
  );
}

/** Inline loading line that never hides the layout. */
export function LoadingLine({ label = 'Loading' }: { label?: string }) {
  return (
    <div className="flex items-center gap-2 px-4 py-6 text-sm text-ink-3">
      <LoaderCircle className="size-4 animate-spin" aria-hidden />
      <span>{label}</span>
    </div>
  );
}
