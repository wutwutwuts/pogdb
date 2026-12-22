import { useMemo, type ReactNode } from 'react';
import {
  ArrowUpRight,
  Camera,
  Info,
  Layers,
  Play,
  Plus,
  Radio,
  RotateCcw,
  SquareTerminal,
  Trash,
  Wifi,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx, formatBytes, formatDateTime, formatNumber, timeAgo } from '../lib/format';
import type { Workspace, WorkspaceState } from '../lib/types';
import {
  Badge,
  Button,
  Callout,
  CopyButton,
  EmptyState,
  IconButton,
  PageHeader,
  Panel,
  StatusDot,
} from '../components/ui';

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

function formatUptime(startedAt: string): string {
  const ms = Math.max(0, Date.now() - new Date(startedAt).getTime());
  const minutes = Math.floor(ms / 60_000);
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days > 0) return `${days}d ${hours % 24}h`;
  if (hours > 0) return `${hours}h ${minutes % 60}m`;
  return `${minutes}m`;
}

function totalRows(ws: Workspace): number {
  return ws.tables.reduce((sum, table) => sum + table.rows.length, 0);
}

function Endpoint({
  label,
  value,
  copyText,
  hint,
}: {
  label: string;
  value: string;
  copyText?: string;
  hint?: string;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-1 px-4 py-3.5">
      <span className="mono-label">{label}</span>
      <span className="flex items-center gap-1.5">
        <span className="min-w-0 truncate font-mono text-sm text-ink" title={value}>
          {value}
        </span>
        {copyText ? <CopyButton text={copyText} label={`Copy ${label}`} /> : null}
      </span>
      {hint ? <span className="text-xs text-ink-3 text-pretty">{hint}</span> : null}
    </div>
  );
}

export function OverviewScreen() {
  const {
    previewMode,
    daemon,
    config,
    workspaces,
    currentWorkspace,
    currentWorkspaceName,
    lan,
    selectWorkspace,
    openWorkspace,
    unloadWorkspace,
    deleteWorkspace,
    resetWorkspace,
    confirm,
    setCreateOpen,
    navigate,
    connectionUrl,
    toast,
    setBranch,
  } = useStudio();

  const totalSize = useMemo(
    () => workspaces.reduce((sum, ws) => sum + ws.sizeBytes, 0),
    [workspaces],
  );
  const openCount = workspaces.filter((ws) => ws.state === 'ready' || ws.state === 'pinned').length;

  const askDelete = (ws: Workspace) => {
    confirm({
      title: `Delete ${ws.name}?`,
      body: `This removes the data directory at ~/.pogdb/${ws.datadir} together with its snapshots and branches. It cannot be undone.`,
      confirmLabel: 'Delete workspace',
      onConfirm: () => deleteWorkspace(ws.name),
    });
  };

  const askSoftReset = (ws: Workspace) => {
    confirm({
      title: `Reset ${ws.name}?`,
      body: `Tables and rows return to the state of the latest snapshot${ws.snapshots.length === 0 ? ' (none exist, so the workspace falls back to its initial state)' : ''}. Open connections are drained first.`,
      confirmLabel: 'Reset workspace',
      onConfirm: () => resetWorkspace(ws.name, false),
    });
  };

  const askHardReset = (ws: Workspace) => {
    confirm({
      title: `Hard reset ${ws.name}?`,
      body: 'Every table is rebuilt from scratch and all snapshots, branches, migrations and installed extensions are dropped. This cannot be undone.',
      confirmLabel: 'Hard reset workspace',
      onConfirm: () => resetWorkspace(ws.name, true),
    });
  };

  return (
    <>
      <PageHeader
        eyebrow="Daemon"
        title="Overview"
        description="One binary serves the Postgres wire port and this Studio. Each workspace keeps its own data directory on disk and opens only when a client or a screen asks for it."
        actions={
          <>
            <Button
              icon={<SquareTerminal aria-hidden />}
              onClick={() => navigate('sql')}
              disabled={!currentWorkspace}
            >
              Open SQL editor
            </Button>
            <Button variant="primary" icon={<Plus aria-hidden />} onClick={() => setCreateOpen(true)}>
              New workspace
            </Button>
          </>
        }
      />

      {previewMode ? (
        <Callout tone="info" icon={<Info aria-hidden />}>
          <span className="font-medium text-ink">Preview data.</span> The Studio is running on
          sample workspaces until the daemon serves <span className="font-mono text-xs">/api</span>.
          Controls map one to one to the endpoints in{' '}
          <span className="font-mono text-xs">docs/webui-api.md</span>.
        </Callout>
      ) : null}

      <section aria-label="Endpoints" className="rounded-panel border border-line bg-surface">
        <div className="grid grid-cols-1 divide-y divide-line sm:grid-cols-2 sm:divide-y-0 lg:grid-cols-4 lg:divide-x">
          <Endpoint
            label="Postgres wire"
            value={`${daemon.pgHost}:${daemon.pgPort}`}
            copyText={`${daemon.pgHost}:${daemon.pgPort}`}
            hint="SCRAM-SHA-256 on loopback, TLS required on LAN"
          />
          <Endpoint
            label="Studio"
            value={`http://${daemon.uiHost}:${daemon.uiPort}`}
            copyText={`http://${daemon.uiHost}:${daemon.uiPort}`}
            hint="Token session, same origin as /api"
          />
          <Endpoint
            label="Engine"
            value={`PGlite ${daemon.pgliteVersion}`}
            hint={`PostgreSQL ${daemon.postgresVersion} in WebAssembly via Wasmtime`}
          />
          <div className="flex min-w-0 flex-col gap-1 px-4 py-3.5">
            <span className="mono-label">Daemon</span>
            <span className="flex items-center gap-2 font-mono text-sm text-ink">
              <StatusDot tone="ok" pulse />
              pid {daemon.pid}
            </span>
            <span className="text-xs text-ink-3">
              up {formatUptime(daemon.startedAt)} / started {formatDateTime(daemon.startedAt)}
            </span>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-x-5 gap-y-1.5 border-t border-line px-4 py-2.5 text-xs text-ink-3">
          <span>
            <span className="text-ink-2">{openCount}</span> of {config.server.max_open_workspaces}{' '}
            open workspace slots used
          </span>
          <span>
            LAN{' '}
            <span className={cx('font-medium', lan.enabled ? 'text-ok' : 'text-ink-2')}>
              {lan.enabled ? `on at ${lan.lanAddress}` : 'off'}
            </span>
          </span>
          <span className="font-mono">{formatBytes(totalSize)} on disk</span>
        </div>
      </section>

      <section aria-labelledby="workspaces-title" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-end justify-between gap-2">
          <div>
            <h2 id="workspaces-title" className="text-md font-semibold tracking-[-0.01em] text-ink">
              Workspaces
            </h2>
            <p className="mt-0.5 text-sm text-ink-2 text-pretty">
              Select one to make it current. Unloaded workspaces stay closed until a client connects.
            </p>
          </div>
          <span className="mono-label">{workspaces.length} total</span>
        </div>

        {workspaces.length === 0 ? (
          <EmptyState
            icon={<Layers aria-hidden />}
            title="No workspaces yet"
            body="Create a workspace to get an isolated Postgres data directory and a connection string you can paste into Prisma or any Postgres client."
            action={
              <Button variant="primary" icon={<Plus aria-hidden />} onClick={() => setCreateOpen(true)}>
                New workspace
              </Button>
            }
          />
        ) : (
          <ul className="overflow-hidden rounded-panel border border-line bg-surface">
            {workspaces.map((ws) => {
              const active = ws.name === currentWorkspaceName;
              const loaded = ws.state === 'ready' || ws.state === 'pinned';
              return (
                <li
                  key={ws.name}
                  className={cx(
                    'flex flex-col gap-3 border-b border-line px-4 py-3.5 transition-colors duration-150 ease-out-soft last:border-b-0 md:flex-row md:items-center md:gap-4',
                    active ? 'bg-accent-soft/45' : 'hover:bg-sunk/40',
                  )}
                >
                  <div className="flex min-w-0 flex-1 items-start gap-3">
                    <span className="mt-1.5">
                      <StatusDot tone={STATE_TONE[ws.state]} pulse={ws.state === 'loading'} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                        <button
                          type="button"
                          onClick={() => selectWorkspace(ws.name)}
                          className="rounded-ctl text-sm font-medium text-ink transition-colors duration-150 ease-out-soft hover:text-accent-strong"
                        >
                          {ws.name}
                        </button>
                        <Badge tone={STATE_TONE[ws.state]}>{STATE_LABEL[ws.state]}</Badge>
                        {ws.shared ? (
                          <Badge tone="accent">
                            <Radio className="size-3" aria-hidden />
                            Shared on LAN
                          </Badge>
                        ) : null}
                        {ws.shadowDb ? <Badge tone="neutral">Shadow DB</Badge> : null}
                        {active ? <Badge tone="neutral">Current</Badge> : null}
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-ink-3">
                        <span className="font-mono">branch {ws.currentBranch}</span>
                        <span>{formatBytes(ws.sizeBytes)}</span>
                        <span>
                          {ws.tables.length} {ws.tables.length === 1 ? 'relation' : 'relations'}
                        </span>
                        <span>used {timeAgo(ws.lastUsedAt)}</span>
                        <span>
                          {ws.connections === 0
                            ? 'no connections'
                            : `${ws.connections} ${ws.connections === 1 ? 'connection' : 'connections'}`}
                        </span>
                      </div>
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5 md:justify-end">
                    {active ? (
                      <>
                        {loaded ? (
                          <Button
                            size="sm"
                            variant="secondary"
                            icon={<SquareTerminal aria-hidden />}
                            onClick={() => navigate('sql')}
                          >
                            SQL editor
                          </Button>
                        ) : (
                          <Button
                            size="sm"
                            variant="secondary"
                            icon={<Play aria-hidden />}
                            onClick={() => openWorkspace(ws.name)}
                          >
                            Open workspace
                          </Button>
                        )}
                        <IconButton
                          label={`Take ${ws.name} to snapshots`}
                          onClick={() => {
                            selectWorkspace(ws.name);
                            navigate('snapshots');
                          }}
                        >
                          <Camera />
                        </IconButton>
                        {loaded ? (
                          <IconButton
                            label={`Unload ${ws.name}`}
                            onClick={() => unloadWorkspace(ws.name)}
                          >
                            <RotateCcw />
                          </IconButton>
                        ) : null}
                        <IconButton
                          label={`Delete ${ws.name}`}
                          tone="danger"
                          onClick={() => askDelete(ws)}
                        >
                          <Trash />
                        </IconButton>
                      </>
                    ) : (
                      <>
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => selectWorkspace(ws.name)}
                          iconRight={<ArrowUpRight aria-hidden />}
                        >
                          Select
                        </Button>
                        {!loaded ? (
                          <Button
                            size="sm"
                            variant="secondary"
                            icon={<Play aria-hidden />}
                            onClick={() => openWorkspace(ws.name)}
                          >
                            Open
                          </Button>
                        ) : null}
                        <IconButton
                          label={`Delete ${ws.name}`}
                          tone="danger"
                          onClick={() => askDelete(ws)}
                        >
                          <Trash />
                        </IconButton>
                      </>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {currentWorkspace ? (
        <Panel
          title={`Manage ${currentWorkspace.name}`}
          description="Workspace actions apply to this data directory only. Other workspaces are untouched."
          actions={
            <>
              <Button
                size="sm"
                icon={<SquareTerminal aria-hidden />}
                onClick={() => navigate('sql')}
              >
                SQL editor
              </Button>
              <Button size="sm" icon={<Camera aria-hidden />} onClick={() => navigate('snapshots')}>
                Snapshots
              </Button>
              <Button size="sm" icon={<Layers aria-hidden />} onClick={() => navigate('branches')}>
                Branches
              </Button>
            </>
          }
        >
          <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
            <dl className="divide-y divide-line">
              <InfoRow label="Connection URL">
                <span className="flex items-center gap-1.5">
                  <code className="min-w-0 truncate font-mono text-xs text-ink">
                    {connectionUrl(currentWorkspace.name, {
                      branch: currentWorkspace.currentBranch,
                    })}
                  </code>
                  <CopyButton
                    text={connectionUrl(currentWorkspace.name, {
                      branch: currentWorkspace.currentBranch,
                    })}
                    label="Copy connection URL"
                    onCopied={(ok) =>
                      toast(ok ? 'Connection string copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                    }
                  />
                </span>
              </InfoRow>
              <InfoRow label="Data directory">
                <code className="font-mono text-xs text-ink">~/.pogdb/{currentWorkspace.datadir}</code>
              </InfoRow>
              <InfoRow label="Active branch">
                {currentWorkspace.branches.length > 1 ? (
                  <span className="flex flex-wrap items-center gap-2">
                    <select
                      aria-label="Active branch"
                      value={currentWorkspace.currentBranch}
                      onChange={(event) => setBranch(event.target.value)}
                      className="h-8 rounded-ctl border border-line bg-surface px-2 font-mono text-xs text-ink"
                    >
                      {currentWorkspace.branches.map((branch) => (
                        <option key={branch.name} value={branch.name}>
                          {branch.name}
                        </option>
                      ))}
                    </select>
                    <span className="text-xs text-ink-3">SQL and snapshots use the active branch</span>
                  </span>
                ) : (
                  <span className="font-mono text-xs text-ink">{currentWorkspace.currentBranch}</span>
                )}
              </InfoRow>
              <InfoRow label="Extensions">
                {currentWorkspace.extensions.length === 0 ? (
                  <span className="text-ink-3">None installed</span>
                ) : (
                  <span className="flex flex-wrap gap-1.5">
                    {currentWorkspace.extensions.map((ext) => (
                      <Badge key={ext} tone="neutral" className="font-mono">
                        {ext}
                      </Badge>
                    ))}
                  </span>
                )}
              </InfoRow>
              <InfoRow label="Contents">
                {formatNumber(totalRows(currentWorkspace))} rows in {currentWorkspace.tables.length}{' '}
                relations, {currentWorkspace.snapshots.length} snapshots,{' '}
                {currentWorkspace.branches.length} branches
              </InfoRow>
            </dl>

            <div className="flex flex-col gap-3 rounded-ctl border border-line bg-paper p-4">
              <div className="flex items-start gap-2.5">
                <Info className="mt-0.5 size-4 shrink-0 text-warn" aria-hidden />
                <div>
                  <p className="text-sm font-medium text-ink">Resets drain open sessions</p>
                  <p className="mt-0.5 text-xs text-ink-2 text-pretty">
                    Before a reset, reload or delete, the daemon stops accepting new sessions for
                    this workspace and waits up to 5 seconds for transactions to finish.
                  </p>
                </div>
              </div>
              <div className="flex flex-wrap gap-2">
                <Button
                  size="sm"
                  icon={<Play aria-hidden />}
                  onClick={() => {
                    if (currentWorkspace.state === 'unloaded') openWorkspace(currentWorkspace.name);
                    else {
                      unloadWorkspace(currentWorkspace.name);
                    }
                  }}
                >
                  {currentWorkspace.state === 'unloaded' ? 'Open now' : 'Unload now'}
                </Button>
                <Button
                  size="sm"
                  icon={<RotateCcw aria-hidden />}
                  onClick={() => askSoftReset(currentWorkspace)}
                >
                  Reset to latest snapshot
                </Button>
                <Button size="sm" variant="danger" onClick={() => askHardReset(currentWorkspace)}>
                  Hard reset
                </Button>
                <Button
                  size="sm"
                  variant="danger"
                  icon={<Trash aria-hidden />}
                  onClick={() => askDelete(currentWorkspace)}
                >
                  Delete workspace
                </Button>
              </div>
              <div className="mt-auto flex items-center gap-2 border-t border-line pt-3 text-xs text-ink-3">
                <Wifi className="size-3.5 shrink-0" aria-hidden />
                {currentWorkspace.shared
                  ? 'Shared on the LAN for paired devices.'
                  : 'Private to this machine. Enable sharing from LAN sharing.'}
              </div>
            </div>
          </div>
        </Panel>
      ) : null}

      <section className="grid gap-4 md:grid-cols-3">
        <ShortcutCard
          title="Run it from a terminal"
          body="Wrap any dev command so DATABASE_URL and SHADOW_DATABASE_URL point at this workspace."
          code={`pogdb run ${currentWorkspace?.name ?? 'payments-api'} -- pnpm dev`}
          onCopied={(ok) => toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')}
        />
        <ShortcutCard
          title="Query without the Studio"
          body="The internal client opens one session, prints a table or JSON, and exits."
          code={`pogdb sql ${currentWorkspace?.name ?? 'payments-api'} "select now()"`}
          onCopied={(ok) => toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')}
        />
        <ShortcutCard
          title="Pair a phone or laptop"
          body="Turn on LAN sharing, share one workspace, then claim it with the pairing code."
          code="pogdb lan on"
          onCopied={(ok) => toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')}
        />
      </section>
    </>
  );
}

function InfoRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1 py-2.5 first:pt-0 last:pb-0 sm:flex-row sm:items-baseline sm:gap-4">
      <dt className="w-32 shrink-0 text-xs text-ink-3">{label}</dt>
      <dd className="min-w-0 flex-1 text-sm text-ink">{children}</dd>
    </div>
  );
}

function ShortcutCard({
  title,
  body,
  code,
  onCopied,
}: {
  title: string;
  body: string;
  code: string;
  onCopied: (ok: boolean) => void;
}) {
  return (
    <div className="flex flex-col gap-2 rounded-panel border border-line bg-surface p-4">
      <h3 className="text-sm font-medium text-ink">{title}</h3>
      <p className="text-xs text-ink-2 text-pretty">{body}</p>
      <div className="mt-auto flex items-center gap-1 rounded-ctl bg-paper pr-1 pl-2.5">
        <code className="min-w-0 flex-1 truncate py-2 font-mono text-2xs text-ink" title={code}>
          {code}
        </code>
        <CopyButton text={code} label={`Copy command: ${code}`} onCopied={onCopied} />
      </div>
    </div>
  );
}
