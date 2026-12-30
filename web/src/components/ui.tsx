import { useEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from 'react';
import { Check, Copy, LoaderCircle } from 'lucide-react';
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
