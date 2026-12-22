import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type ReactNode,
} from 'react';
import {
  ArrowDownUp,
  Braces,
  Check,
  ChevronDown,
  ChevronRight,
  CircleCheck,
  CircleX,
  Command,
  CornerDownLeft,
  GitFork,
  Info,
  LayoutDashboard,
  Layers,
  ListTree,
  Menu,
  Plus,
  Puzzle,
  Radio,
  ScrollText,
  Search,
  Settings,
  SquareTerminal,
  Stethoscope,
  Table2,
  X,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx, formatBytes, formatTime, randomId } from '../lib/format';
import type { ScreenKey, Workspace, WorkspaceState } from '../lib/types';
import { Button, CopyButton, IconButton, Kbd, StatusDot } from './ui';
import { CreateWorkspaceDialog, ConfirmDialog } from './Dialogs';

type IconType = ComponentType<{ className?: string }>;

/* ----------------------------- Navigation ----------------------------- */

interface NavItem {
  key: ScreenKey;
  label: string;
  icon: IconType;
  scoped: boolean;
  keywords: string;
}

const NAV_GROUPS: { label: string; items: NavItem[] }[] = [
  {
    label: 'Workspace',
    items: [
      { key: 'overview', label: 'Overview', icon: LayoutDashboard, scoped: false, keywords: 'home status health workspace connection' },
      { key: 'sql', label: 'SQL editor', icon: SquareTerminal, scoped: true, keywords: 'query console run execute explain history' },
      { key: 'schema', label: 'Schema', icon: Braces, scoped: true, keywords: 'tables columns indexes constraints enums functions ddl' },
      { key: 'data', label: 'Data', icon: Table2, scoped: true, keywords: 'rows browse edit insert update delete filter' },
      { key: 'snapshots', label: 'Snapshots', icon: Layers, scoped: true, keywords: 'backup restore checkpoint capture' },
      { key: 'branches', label: 'Branches', icon: GitFork, scoped: true, keywords: 'branch fork switch create delete' },
      { key: 'migrations', label: 'Migrations', icon: ScrollText, scoped: true, keywords: 'prisma migrate apply sql studio' },
    ],
  },
  {
    label: 'Daemon',
    items: [
      { key: 'logs', label: 'Logs', icon: ListTree, scoped: false, keywords: 'tail events proxy runtime debug console' },
      { key: 'lan', label: 'LAN sharing', icon: Radio, scoped: false, keywords: 'network mdns pairing devices broadcast nearby share qr' },
      { key: 'extensions', label: 'Extensions', icon: Puzzle, scoped: true, keywords: 'pgcrypto uuid pg_trgm citext hstore pgvector postgis' },
      { key: 'transfer', label: 'Import and export', icon: ArrowDownUp, scoped: true, keywords: 'dump load sql restore backup file' },
      { key: 'doctor', label: 'Doctor', icon: Stethoscope, scoped: false, keywords: 'diagnose health artifacts extract wasm pglite cache' },
      { key: 'settings', label: 'Settings', icon: Settings, scoped: false, keywords: 'config toml ports idle timeout workspace clone lan tls' },
    ],
  },
];

const SCREEN_TITLES: Record<ScreenKey, string> = Object.fromEntries(
  NAV_GROUPS.flatMap((group) => group.items.map((item) => [item.key, item.label])),
) as Record<ScreenKey, string>;

const STATE_LABEL: Record<WorkspaceState, string> = {
  ready: 'Ready',
  pinned: 'Pinned',
  loading: 'Opening',
  unloaded: 'Unloaded',
};

const STATE_TONE: Record<WorkspaceState, 'ok' | 'accent' | 'warn' | 'neutral'> = {
  ready: 'ok',
  pinned: 'accent',
  loading: 'warn',
  unloaded: 'neutral',
};

/* --------------------------- Workspace switcher ----------------------- */

function WorkspaceSwitcher({ onPick }: { onPick?: () => void }) {
  const {
    workspaces,
    currentWorkspace,
    currentWorkspaceName,
    selectWorkspace,
    openWorkspace,
    navigate,
    setCreateOpen,
  } = useStudio();
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (event: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false);
    };
    document.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey);
    };
  }, [open]);

  const pick = (ws: Workspace) => {
    setOpen(false);
    if (ws.state === 'unloaded') openWorkspace(ws.name);
    else selectWorkspace(ws.name);
    onPick?.();
  };

  return (
    <div ref={rootRef} className="relative">
      <button
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
        className={cx(
          'flex w-full items-center gap-2.5 rounded-ctl border border-line bg-surface px-2.5 py-2 text-left transition-[background-color,transform] duration-200 ease-out-soft hover:bg-sunk active:scale-[0.99]',
        )}
      >
        <span className="flex size-7 shrink-0 items-center justify-center rounded-ctl bg-accent-soft font-mono text-xs font-semibold text-accent-strong">
          {currentWorkspace ? currentWorkspace.name.slice(0, 2) : 'pg'}
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm font-medium text-ink">
            {currentWorkspaceName ?? 'No workspace'}
          </span>
          <span className="flex items-center gap-1.5 text-xs text-ink-3">
            {currentWorkspace ? (
              <>
                <StatusDot tone={STATE_TONE[currentWorkspace.state]} />
                {STATE_LABEL[currentWorkspace.state]}
                <span className="text-ink-3">/</span>
                <span className="truncate font-mono text-2xs">{currentWorkspace.currentBranch}</span>
              </>
            ) : (
              'Create one to start'
            )}
          </span>
        </span>
        <ChevronDown
          aria-hidden
          className={cx('size-4 shrink-0 text-ink-3 transition-transform duration-200 ease-out-soft', open && 'rotate-180')}
        />
      </button>

      {open ? (
        <div
          role="listbox"
          aria-label="Workspaces"
          className="animate-in absolute top-full right-0 left-0 z-40 mt-1.5 rounded-panel border border-line bg-surface p-1 shadow-[0_16px_40px_-16px_rgba(27,21,24,0.32)]"
        >
          <div className="max-h-64 overflow-y-auto">
            {workspaces.map((ws) => {
              const active = ws.name === currentWorkspaceName;
              return (
                <button
                  key={ws.name}
                  type="button"
                  role="option"
                  aria-selected={active}
                  onClick={() => pick(ws)}
                  className={cx(
                    'flex w-full items-center gap-2.5 rounded-ctl px-2 py-2 text-left transition-colors duration-150 ease-out-soft',
                    active ? 'bg-accent-soft' : 'hover:bg-sunk',
                  )}
                >
                  <StatusDot tone={STATE_TONE[ws.state]} />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm font-medium text-ink">{ws.name}</span>
                    <span className="block text-xs text-ink-3">
                      {STATE_LABEL[ws.state]}
                      {ws.state !== 'unloaded' ? ` / ${formatBytes(ws.sizeBytes)}` : ' / opens on demand'}
                    </span>
                  </span>
                  {active ? <Check className="size-4 shrink-0 text-accent-strong" aria-hidden /> : null}
                </button>
              );
            })}
          </div>
          <div className="mt-1 border-t border-line pt-1">
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                setCreateOpen(true);
              }}
              className="flex w-full items-center gap-2 rounded-ctl px-2 py-2 text-sm font-medium text-ink transition-colors duration-150 ease-out-soft hover:bg-sunk"
            >
              <Plus className="size-4 text-accent-strong" aria-hidden />
              New workspace
            </button>
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                navigate('overview');
                onPick?.();
              }}
              className="flex w-full items-center gap-2 rounded-ctl px-2 py-2 text-sm text-ink-2 transition-colors duration-150 ease-out-soft hover:bg-sunk hover:text-ink"
            >
              <LayoutDashboard className="size-4" aria-hidden />
              All workspaces
            </button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

/* ------------------------------- Sidebar ------------------------------ */

function SidebarBody({ onNavigate }: { onNavigate?: () => void }) {
  const { screen, navigate, currentWorkspace, daemon, lan, liveLogs } = useStudio();

  return (
    <>
      <div className="flex items-center justify-between px-3 pt-4 pb-3">
        <button
          type="button"
          onClick={() => {
            navigate('overview');
            onNavigate?.();
          }}
          className="group flex items-center gap-2 rounded-ctl py-0.5 pr-1 transition-opacity duration-200 ease-out-soft hover:opacity-80"
          aria-label="pogdb Studio home"
        >
          <span className="flex size-7 items-center justify-center rounded-ctl bg-accent font-mono text-sm font-bold text-white">
            p
          </span>
          <span className="text-md font-semibold tracking-[-0.02em] text-ink">pogdb</span>
          <span className="mono-label mt-0.5">studio</span>
        </button>
        {onNavigate ? (
          <IconButton label="Close navigation" onClick={onNavigate}>
            <X />
          </IconButton>
        ) : null}
      </div>

      <div className="px-3 pb-3">
        <WorkspaceSwitcher onPick={onNavigate} />
      </div>

      <nav aria-label="Studio sections" className="min-h-0 flex-1 overflow-y-auto px-3 pb-3">
        {NAV_GROUPS.map((group) => (
          <div key={group.label} className="mb-4 last:mb-0">
            <p className="mono-label px-2.5 pb-1.5">{group.label}</p>
            <ul className="flex flex-col gap-0.5">
              {group.items.map((item) => {
                const Icon = item.icon;
                const active = screen === item.key;
                const dimmed = item.scoped && !currentWorkspace;
                return (
                  <li key={item.key}>
                    <button
                      type="button"
                      aria-current={active ? 'page' : undefined}
                      onClick={() => {
                        navigate(item.key);
                        onNavigate?.();
                      }}
                      className={cx(
                        'flex h-8 w-full items-center gap-2.5 rounded-ctl px-2.5 text-sm transition-colors duration-150 ease-out-soft',
                        active
                          ? 'bg-accent-soft font-medium text-accent-strong'
                          : dimmed
                            ? 'text-ink-3 hover:bg-sunk hover:text-ink-2'
                            : 'text-ink-2 hover:bg-sunk hover:text-ink',
                      )}
                    >
                      <Icon className="size-4 shrink-0" />
                      <span className="min-w-0 flex-1 truncate text-left">{item.label}</span>
                      {item.key === 'lan' && lan.enabled ? (
                        <StatusDot tone="ok" />
                      ) : null}
                      {item.key === 'logs' && liveLogs ? (
                        <StatusDot tone="accent" pulse />
                      ) : null}
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        ))}
      </nav>

      <div className="border-t border-line px-3 py-3">
        <button
          type="button"
          onClick={() => {
            navigate('doctor');
            onNavigate?.();
          }}
          className="flex w-full items-center gap-2.5 rounded-ctl px-1.5 py-1.5 text-left transition-colors duration-150 ease-out-soft hover:bg-sunk"
        >
          <span className="relative flex size-2 items-center justify-center">
            <StatusDot tone="ok" pulse />
          </span>
          <span className="min-w-0 flex-1">
            <span className="block text-xs font-medium text-ink">Daemon running</span>
            <span className="block truncate font-mono text-2xs text-ink-3">
              pg {daemon.pgHost}:{daemon.pgPort}
            </span>
          </span>
          <span className="font-mono text-2xs text-ink-3">v{daemon.version}</span>
        </button>
      </div>
    </>
  );
}

/* --------------------------- Command palette -------------------------- */

interface CommandItem {
  id: string;
  group: string;
  label: string;
  hint?: string;
  icon: IconType;
  keywords: string;
  run: () => void;
}

function CommandPalette() {
  const {
    paletteOpen,
    setPaletteOpen,
    navigate,
    workspaces,
    selectWorkspace,
    openWorkspace,
    currentWorkspace,
    setCreateOpen,
    toast,
    connectionUrl,


    lan,
  } = useStudio();
  const [query, setQuery] = useState('');
  const [index, setIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        setPaletteOpen(!paletteOpen);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [paletteOpen, setPaletteOpen]);

  useEffect(() => {
    if (paletteOpen) {
      setQuery('');
      setIndex(0);
      const timer = window.setTimeout(() => inputRef.current?.focus(), 20);
      return () => window.clearTimeout(timer);
    }
    return undefined;
  }, [paletteOpen]);

  const items = useMemo<CommandItem[]>(() => {
    const close = () => setPaletteOpen(false);
    const list: CommandItem[] = [];
    for (const group of NAV_GROUPS) {
      for (const item of group.items) {
        list.push({
          id: `nav-${item.key}`,
          group: 'Go to',
          label: item.label,
          hint: group.label,
          icon: item.icon,
          keywords: `${item.label} ${item.keywords}`,
          run: () => {
            navigate(item.key);
            close();
          },
        });
      }
    }
    for (const ws of workspaces) {
      list.push({
        id: `ws-${ws.name}`,
        group: 'Workspaces',
        label: ws.name,
        hint: `${STATE_LABEL[ws.state]} / ${formatBytes(ws.sizeBytes)}`,
        icon: Layers,
        keywords: `${ws.name} workspace switch open`,
        run: () => {
          if (ws.state === 'unloaded') openWorkspace(ws.name);
          else selectWorkspace(ws.name);
          close();
        },
      });
    }
    list.push({
      id: 'action-new-workspace',
      group: 'Actions',
      label: 'New workspace',
      hint: 'Create an empty, snapshot or branch workspace',
      icon: Plus,
      keywords: 'new create workspace add',
      run: () => {
        close();
        setCreateOpen(true);
      },
    });
    if (currentWorkspace) {
      list.push({
        id: 'action-snapshot',
        group: 'Actions',
        label: `Snapshot ${currentWorkspace.name}`,
        hint: 'Open the snapshot form',
        icon: Layers,
        keywords: 'snapshot backup capture checkpoint',
        run: () => {
          navigate('snapshots');
          close();
        },
      });
      list.push({
        id: 'action-copy-url',
        group: 'Actions',
        label: 'Copy connection string',
        hint: connectionUrl(currentWorkspace.name, { branch: currentWorkspace.currentBranch }),
        icon: SquareTerminal,
        keywords: 'copy connection url postgres dsn',
        run: () => {
          void navigator.clipboard
            ?.writeText(connectionUrl(currentWorkspace.name, { branch: currentWorkspace.currentBranch }))
            .then(() => toast('Connection string copied'))
            .catch(() => toast('Clipboard is not available in this browser.', 'error'));
          close();
        },
      });
    }
    list.push({
      id: 'action-lan',
      group: 'Actions',
      label: 'Manage LAN sharing',
      hint: 'Hostname, access and nearby machines',
      icon: Radio,
      keywords: 'lan network share pairing broadcast',
      run: () => {


        navigate('lan');
        close();
      },
    });
    return list;
  }, [
    connectionUrl,
    currentWorkspace,


    lan.enabled,
    navigate,
    openWorkspace,
    selectWorkspace,
    setCreateOpen,
    setPaletteOpen,
    toast,
    workspaces,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    return items.filter((item) => `${item.label} ${item.keywords} ${item.hint ?? ''}`.toLowerCase().includes(q));
  }, [items, query]);

  useEffect(() => {
    setIndex((value) => Math.min(value, Math.max(0, filtered.length - 1)));
  }, [filtered.length]);

  useEffect(() => {
    if (!paletteOpen) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setPaletteOpen(false);
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        setIndex((value) => (filtered.length ? (value + 1) % filtered.length : 0));
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        setIndex((value) => (filtered.length ? (value - 1 + filtered.length) % filtered.length : 0));
      }
      if (event.key === 'Enter') {
        event.preventDefault();
        filtered[index]?.run();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [filtered, index, paletteOpen, setPaletteOpen]);

  useEffect(() => {
    listRef.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [index]);

  if (!paletteOpen) return null;

  let lastGroup = '';
  return (
    <div
      className="animate-fade fixed inset-0 z-50 flex items-start justify-center bg-ink/40 px-4 pt-[12vh]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) setPaletteOpen(false);
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Command palette"
        className="animate-in flex max-h-[70dvh] w-full max-w-xl flex-col overflow-hidden rounded-panel border border-line bg-surface shadow-[0_24px_64px_-24px_rgba(27,21,24,0.45)]"
      >
        <div className="flex items-center gap-2.5 border-b border-line px-4">
          <Search className="size-4 shrink-0 text-ink-3" aria-hidden />
          <input
            ref={inputRef}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Jump to a screen, workspace or action"
            aria-label="Search commands"
            className="h-12 w-full bg-transparent text-base text-ink placeholder:text-ink-3 focus:outline-none md:text-sm"
          />
          <Kbd>esc</Kbd>
        </div>
        <div ref={listRef} className="min-h-0 flex-1 overflow-y-auto p-1.5">
          {filtered.length === 0 ? (
            <p className="px-3 py-8 text-center text-sm text-ink-2">
              Nothing matches "{query.trim()}". Try a screen name like schema or logs.
            </p>
          ) : (
            filtered.map((item, itemIndex) => {
              const Icon = item.icon;
              const active = itemIndex === index;
              const showGroup = item.group !== lastGroup;
              lastGroup = item.group;
              return (
                <div key={item.id}>
                  {showGroup ? <p className="mono-label px-2.5 pt-3 pb-1.5">{item.group}</p> : null}
                  <button
                    type="button"
                    data-active={active}
                    onMouseMove={() => setIndex(itemIndex)}
                    onClick={() => item.run()}
                    className={cx(
                      'flex w-full items-center gap-3 rounded-ctl px-2.5 py-2 text-left transition-colors duration-150 ease-out-soft',
                      active ? 'bg-accent-soft' : 'hover:bg-sunk',
                    )}
                  >
                    <Icon className={cx('size-4 shrink-0', active ? 'text-accent-strong' : 'text-ink-3')} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm font-medium text-ink">{item.label}</span>
                      {item.hint ? (
                        <span className="block truncate font-mono text-2xs text-ink-3">{item.hint}</span>
                      ) : null}
                    </span>
                    {active ? (
                      <CornerDownLeft className="size-3.5 shrink-0 text-ink-3" aria-hidden />
                    ) : null}
                  </button>
                </div>
              );
            })
          )}
        </div>
        <div className="flex items-center gap-3 border-t border-line bg-paper px-4 py-2 text-2xs text-ink-3">
          <span className="flex items-center gap-1">
            <Kbd>↑</Kbd>
            <Kbd>↓</Kbd>
            to move
          </span>
          <span className="flex items-center gap-1">
            <Kbd>↵</Kbd>
            to open
          </span>
        </div>
      </div>
    </div>
  );
}

/* -------------------------------- Topbar ------------------------------ */

function Topbar({ onMenu }: { onMenu: () => void }) {
  const {
    screen,
    navigate,
    currentWorkspace,
    currentWorkspaceName,
    setBranch,
    setPaletteOpen,
    setCreateOpen,
    connectionUrl,
    toast,
    params,
  } = useStudio();

  const screenTitle = SCREEN_TITLES[screen];
  const branch = currentWorkspace?.currentBranch ?? 'main';
  const url = currentWorkspaceName
    ? connectionUrl(currentWorkspaceName, { branch })
    : 'postgresql://postgres@127.0.0.1:6767/postgres';

  return (
    <header className="flex h-14 shrink-0 items-center gap-2 border-b border-line bg-paper px-3 md:gap-3 md:px-5">
      <IconButton label="Open navigation" onClick={onMenu} className="lg:hidden">
        <Menu />
      </IconButton>

      <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-1.5">
        <button
          type="button"
          onClick={() => navigate('overview')}
          className="hidden shrink-0 rounded-ctl px-1 py-0.5 font-mono text-xs text-ink-3 transition-colors duration-150 ease-out-soft hover:text-ink sm:block"
        >
          {currentWorkspaceName ?? 'pogdb'}
        </button>
        <ChevronRight className="hidden size-3.5 shrink-0 text-ink-3 sm:block" aria-hidden />
        <span className="truncate text-sm font-medium text-ink">{screenTitle}</span>
        {screen === 'data' && params.schema && params.table ? (
          <span className="hidden truncate font-mono text-xs text-ink-3 md:inline">
            / {params.schema}.{params.table}
          </span>
        ) : null}
      </nav>

      <div className="flex-1" />

      {currentWorkspace && currentWorkspace.branches.length > 1 ? (
        <label className="hidden h-8 items-center gap-1.5 rounded-ctl px-2 text-xs text-ink-2 transition-colors duration-150 ease-out-soft hover:bg-sunk md:flex">
          <GitFork className="size-3.5 shrink-0 text-ink-3" aria-hidden />
          <span className="sr-only">Active branch</span>
          <select
            value={branch}
            onChange={(event) => setBranch(event.target.value)}
            className="cursor-pointer appearance-none bg-transparent pr-4 font-mono text-xs text-ink focus:outline-none"
            aria-label="Active branch"
          >
            {currentWorkspace.branches.map((item) => (
              <option key={item.name} value={item.name}>
                {item.name}
              </option>
            ))}
          </select>
          <ChevronDown className="pointer-events-none -ml-4 size-3.5 text-ink-3" aria-hidden />
        </label>
      ) : null}

      {currentWorkspaceName ? (
        <div className="hidden h-8 min-w-0 items-center rounded-ctl border border-line bg-surface pr-1 pl-2.5 lg:flex">
          <span className="max-w-[240px] truncate font-mono text-2xs text-ink-2" title={url}>
            {url}
          </span>
          <CopyButton
            text={url}
            label="Copy connection string"
            onCopied={(ok) => toast(ok ? 'Connection string copied' : 'Clipboard is not available in this browser.', ok ? 'ok' : 'error')}
          />
        </div>
      ) : null}

      <button
        type="button"
        onClick={() => setPaletteOpen(true)}
        aria-label="Open command palette"
        className="hidden h-8 items-center gap-2 rounded-ctl border border-line bg-surface px-2.5 text-xs text-ink-3 transition-[background-color,color] duration-200 ease-out-soft hover:bg-sunk hover:text-ink sm:flex"
      >
        <Search className="size-3.5" aria-hidden />
        <span className="hidden xl:inline">Jump to</span>
        <span className="flex items-center gap-1">
          <Kbd>
            <Command className="size-2.5" aria-hidden />
          </Kbd>
          <Kbd>K</Kbd>
        </span>
      </button>
      <IconButton label="Open command palette" onClick={() => setPaletteOpen(true)} className="sm:hidden">
        <Search />
      </IconButton>

      <Button
        size="sm"
        variant="secondary"
        icon={<Plus aria-hidden />}
        onClick={() => setCreateOpen(true)}
        aria-label="New workspace"
        className="max-sm:w-8 max-sm:px-0"
      >
        <span className="hidden md:inline">New workspace</span>
      </Button>
    </header>
  );
}

/* -------------------------------- Toasts ------------------------------ */

function Toasts() {
  const { toastItems } = useStudio();
  return (
    <div
      aria-live="polite"
      aria-atomic="false"
      className="pointer-events-none fixed right-4 bottom-4 z-[60] flex w-[min(360px,calc(100vw-2rem))] flex-col gap-2"
    >
      {toastItems.map((item) => {
        const Icon = item.tone === 'ok' ? CircleCheck : item.tone === 'error' ? CircleX : Info;
        return (
          <div
            key={item.id}
            role="status"
            className="animate-in pointer-events-auto flex items-start gap-2.5 rounded-panel border border-line bg-surface px-3.5 py-3 text-sm text-ink shadow-[0_12px_32px_-14px_rgba(27,21,24,0.35)]"
          >
            <Icon
              className={cx(
                'mt-0.5 size-4 shrink-0',
                item.tone === 'ok' ? 'text-ok' : item.tone === 'error' ? 'text-accent-strong' : 'text-ink-2',
              )}
              aria-hidden
            />
            <span className="min-w-0 flex-1 text-pretty">{item.message}</span>
          </div>
        );
      })}
    </div>
  );
}

/* -------------------------------- Shell ------------------------------- */

export function Shell({ children }: { children: ReactNode }) {
  const [mobileNav, setMobileNav] = useState(false);
  const { screen, navigate } = useStudio();

  useEffect(() => {
    if (!mobileNav) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setMobileNav(false);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [mobileNav]);

  useEffect(() => {
    setMobileNav(false);
    window.scrollTo(0, 0);
  }, [screen, navigate]);

  return (
    <div className="flex h-dvh w-full overflow-hidden bg-paper text-ink">
      <aside className="hidden w-[236px] shrink-0 flex-col border-r border-line bg-paper lg:flex">
        <SidebarBody />
      </aside>

      {mobileNav ? (
        <div className="fixed inset-0 z-50 lg:hidden">
          <button
            type="button"
            aria-label="Close navigation"
            tabIndex={-1}
            onClick={() => setMobileNav(false)}
            className="animate-fade absolute inset-0 bg-ink/40"
          />
          <aside className="animate-in absolute inset-y-0 left-0 flex w-[280px] max-w-[86vw] flex-col border-r border-line bg-paper shadow-[0_0_48px_-12px_rgba(27,21,24,0.4)]">
            <SidebarBody onNavigate={() => setMobileNav(false)} />
          </aside>
        </div>
      ) : null}

      <div className="flex min-w-0 flex-1 flex-col">
        <Topbar onMenu={() => setMobileNav(true)} />
        <main className="min-h-0 flex-1 overflow-y-auto">
          <div
            key={screen}
            className="animate-in mx-auto flex w-full max-w-[1280px] flex-col gap-6 px-4 py-5 md:px-7 md:py-7"
          >
            {children}
          </div>
        </main>
      </div>

      <CommandPalette />
      <CreateWorkspaceDialog />
      <ConfirmDialog />
      <Toasts />
    </div>
  );
}

/* -------------------------- Shared empty state ------------------------ */

export function NoWorkspace() {
  const { setCreateOpen, navigate } = useStudio();
  return (
    <div className="flex flex-col items-center justify-center rounded-panel border border-line bg-surface px-6 py-16 text-center">
      <div className="flex size-10 items-center justify-center rounded-ctl bg-sunk text-ink-2">
        <Layers className="size-5" aria-hidden />
      </div>
      <h2 className="mt-4 text-lg font-semibold tracking-[-0.01em] text-ink text-balance">
        No workspace selected
      </h2>
      <p className="mt-1.5 max-w-[46ch] text-sm text-ink-2 text-pretty">
        Pick a workspace from the switcher, or create one to get a Postgres database with its own
        data directory and connection string.
      </p>
      <div className="mt-5 flex flex-wrap justify-center gap-2">
        <Button variant="primary" icon={<Plus aria-hidden />} onClick={() => setCreateOpen(true)}>
          New workspace
        </Button>
        <Button variant="ghost" onClick={() => navigate('overview')}>
          View daemon overview
        </Button>
      </div>
    </div>
  );
}

/* --------------------------- Shared small bits ------------------------ */

export function LogTime({ iso }: { iso: string }) {
  return (
    <time dateTime={iso} className="font-mono text-2xs text-ink-3 tabular-nums">
      {formatTime(iso)}
    </time>
  );
}

export function useStableId(prefix: string): string {
  const ref = useRef('');
  if (!ref.current) ref.current = `${prefix}-${randomId().slice(0, 8)}`;
  return ref.current;
}

export { SCREEN_TITLES };

