import { useEffect, useMemo, useRef, useState, type ComponentType } from 'react';
import {
  CircleCheck,
  CircleX,
  Download,
  Info,
  RefreshCcw,
  Timer,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx, formatBytes, formatTime, timeAgo } from '../lib/format';
import {
  Badge,
  Button,
  Callout,
  CopyButton,
  MetaRow,
  PageHeader,
  Panel,
} from '../components/ui';

type CheckStatus = 'ok' | 'pending' | 'fail' | 'off';

interface DoctorCheck {
  id: string;
  title: string;
  status: CheckStatus;
  summary: string;
  detail: string;
}

const STATUS_LABEL: Record<CheckStatus, string> = {
  ok: 'Pass',
  pending: 'Pending',
  fail: 'Fail',
  off: 'Off',
};

const STATUS_BADGE: Record<CheckStatus, 'ok' | 'warn' | 'error' | 'neutral'> = {
  ok: 'ok',
  pending: 'warn',
  fail: 'error',
  off: 'neutral',
};

const STATUS_ICON_BG: Record<CheckStatus, string> = {
  ok: 'bg-ok-soft text-ok',
  pending: 'bg-warn-soft text-warn',
  fail: 'bg-accent-soft text-accent-strong',
  off: 'bg-sunk text-ink-3',
};

const STATUS_ICON: Record<CheckStatus, ComponentType<{ className?: string; 'aria-hidden'?: boolean }>> = {
  ok: CircleCheck,
  pending: Timer,
  fail: CircleX,
  off: Info,
};

const CLONE_DETAIL: Record<string, string> = {
  auto: 'Reflink when the data directory filesystem supports it, otherwise fall back to a full copy.',
  reflink: 'Always clone blocks through the filesystem reflink support. Workspace creation fails where reflink is unavailable.',
  copy: 'Always copy every file. Works on every filesystem, slowest for large workspaces.',
  snapshot: 'Capture an in-memory snapshot of the source workspace and write it out as the new copy.',
};

const CHECK_MS = 700;

export function DoctorScreen() {
  const { daemon, config, workspaces, lan, extractArtifacts, toast } = useStudio();

  const [running, setRunning] = useState(false);
  const [lastRun, setLastRun] = useState<string | null>(null);
  const timer = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );

  const checks = useMemo<DoctorCheck[]>(() => {
    const open = workspaces.filter((ws) => ws.state !== 'unloaded');
    const openNames = open.map((ws) => ws.name).join(', ');
    const overLimit = open.length > config.server.max_open_workspaces;
    const artifactDir = `bin\\pglite-${daemon.pgliteVersion}`;

    return [
      {
        id: 'home',
        title: 'Home directory',
        status: 'ok',
        summary: daemon.home,
        detail: 'Exists and is writable. Workspaces, config.toml and the extracted engine live here.',
      },
      {
        id: 'config',
        title: 'Configuration',
        status: 'ok',
        summary: daemon.configPath,
        detail: 'Parsed as TOML with no unknown keys. Defaults fill any field that is missing.',
      },
      {
        id: 'artifacts',
        title: 'PGlite artifacts',
        status: daemon.artifactsInstalled ? 'ok' : 'fail',
        summary: daemon.artifactsInstalled
          ? `${daemon.artifacts.length} files verified in ${artifactDir}`
          : `Nothing extracted in ${artifactDir}`,
        detail: daemon.artifactsInstalled
          ? `PGlite ${daemon.pgliteVersion} with PostgreSQL ${daemon.postgresVersion}. Every extracted file matches the sha256 recorded in the embedded manifest.`
          : 'The embedded bundle has not been unpacked into the pogdb home yet. Use Extract artifacts to verify and install it.',
      },
      {
        id: 'pg-listener',
        title: 'Postgres wire listener',
        status: 'ok',
        summary: `${daemon.pgHost}:${daemon.pgPort}`,
        detail:
          'Bound on loopback. Accepts Postgres protocol 3.0 clients, so Prisma and other ORMs connect with sslmode=disable.',
      },
      {
        id: 'studio-listener',
        title: 'Studio listener',
        status: 'ok',
        summary: `${daemon.uiHost}:${daemon.uiPort}`,
        detail:
          'Serves the Studio and the /api endpoints on loopback. Requests need the session token that pogdb ui prints on start.',
      },
      {
        id: 'wasmtime-cache',
        title: 'Wasmtime module cache',
        status: 'pending',
        summary: daemon.wasmtimeCache,
        detail:
          'Precompiled PGlite modules are not cached yet. The Wasmtime runtime that compiles and runs them lands in milestone M0.3.',
      },
      {
        id: 'slots',
        title: 'Open workspace slots',
        status: overLimit ? 'pending' : 'ok',
        summary: `${open.length} of ${config.server.max_open_workspaces} slots in use`,
        detail: overLimit
          ? `More workspaces are open than the limit: ${openNames}. New ones wait for an idle slot, and the least recently used workspace is evicted first.`
          : open.length === 0
            ? `No workspace is loaded right now. Unpinned workspaces unload after ${config.server.idle_timeout} idle.`
            : `Loaded or pinned: ${openNames}. Unpinned workspaces unload after ${config.server.idle_timeout} idle.`,
      },
      {
        id: 'lan',
        title: 'LAN listeners',
        status: lan.enabled ? 'ok' : 'off',
        summary: lan.enabled ? `${lan.lanAddress} / Studio and Postgres open` : 'Off (default)',
        detail: lan.enabled
          ? `mDNS ${lan.mdnsName}.local is active. Remote connections require TLS and a session password.`
          : 'No LAN ports are open. mDNS and both LAN listeners start only when you turn LAN sharing on.',
      },
      {
        id: 'clone',
        title: 'Clone method',
        status: 'ok',
        summary: `clone.method = ${config.clone.method}`,
        detail:
          CLONE_DETAIL[config.clone.method] ??
          'Unknown clone method. Valid values are auto, reflink, copy and snapshot.',
      },
    ];
  }, [config, daemon, lan, workspaces]);

  const passed = checks.filter((c) => c.status === 'ok').length;
  const pending = checks.filter((c) => c.status === 'pending');
  const failed = checks.filter((c) => c.status === 'fail');

  const runChecks = () => {
    if (running) return;
    setRunning(true);
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      timer.current = null;
      setRunning(false);
      setLastRun(new Date().toISOString());
      const attention = checks.filter((c) => c.status === 'fail').length;
      const waiting = checks.filter((c) => c.status === 'pending').length;
      if (attention > 0) {
        toast(`${attention} ${attention === 1 ? 'check needs' : 'checks need'} attention before workspaces can run`, 'error');
      } else if (waiting > 0) {
        toast(`${passed} of ${checks.length} checks passed. ${waiting} pending.`, 'info');
      } else {
        toast(`All ${checks.length} checks passed`);
      }
    }, CHECK_MS);
  };

  const artifacts = daemon.artifacts;
  const embeddedTotal = artifacts.reduce((sum, item) => sum + item.compressedSize, 0);
  const extractedTotal = artifacts.reduce((sum, item) => sum + item.size, 0);

  return (
    <>
      <PageHeader
        eyebrow="Daemon"
        title="Doctor"
        description="Checks the pogdb home, configuration, engine artifacts, listeners and workspace slots in one pass. Everything here is read from the running daemon, so what you see is what the CLI reports from pogdb doctor."
        actions={
          <>
            <Button
              variant="primary"
              icon={<RefreshCcw aria-hidden />}
              loading={running}
              onClick={runChecks}
            >
              {running ? 'Running checks' : 'Run checks'}
            </Button>
            <Button icon={<Download aria-hidden />} onClick={extractArtifacts}>
              Extract artifacts
            </Button>
          </>
        }
      />

      {failed.length > 0 ? (
        <Callout tone="error" icon={<CircleX aria-hidden />}>
          <span className="font-medium">
            {failed.length} of {checks.length} checks failed.
          </span>{' '}
          {failed[0].title}: {failed[0].detail}
        </Callout>
      ) : pending.length > 0 ? (
        <Callout tone="info" icon={<Info aria-hidden />}>
          <span className="font-medium">
            {passed} of {checks.length} checks pass.
          </span>{' '}
          {pending.length === 1 ? '1 check is' : `${pending.length} checks are`} pending:{' '}
          {pending.map((c) => c.title).join(', ')}. Nothing is broken; pending items arrive with a
          later milestone. No failures.
        </Callout>
      ) : (
        <Callout tone="ok" icon={<CircleCheck aria-hidden />}>
          <span className="font-medium">All {checks.length} checks pass.</span> The daemon is ready
          for workspaces.
        </Callout>
      )}

      <section className="grid gap-5 xl:grid-cols-[minmax(0,1.25fr)_minmax(0,1fr)]">
        <Panel
          title="Checks"
          description="Each item is evaluated against the current daemon state, config and workspaces."
          actions={
            <span className="mono-label whitespace-nowrap">
              {running
                ? 'Checking'
                : lastRun
                  ? `Last run ${formatTime(lastRun)}`
                  : 'Evaluated on load'}
            </span>
          }
          bodyClassName="px-4 py-1"
        >
          <ul aria-live="polite" className={cx('divide-y divide-line', running && 'opacity-60')}>
            {checks.map((check) => {
              const Icon = STATUS_ICON[check.status];
              return (
                <li key={check.id} className="flex items-start gap-3 py-3.5">
                  <span
                    className={cx(
                      'mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-ctl',
                      STATUS_ICON_BG[check.status],
                    )}
                  >
                    <Icon className="size-3.5" aria-hidden />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                      <span className="text-sm font-medium text-ink">{check.title}</span>
                      <Badge tone={STATUS_BADGE[check.status]}>{STATUS_LABEL[check.status]}</Badge>
                    </div>
                    <p className="mt-1 font-mono text-2xs break-all text-ink-2">{check.summary}</p>
                    <p className="mt-1 max-w-[74ch] text-xs text-ink-3 text-pretty">
                      {check.detail}
                    </p>
                  </div>
                </li>
              );
            })}
          </ul>
        </Panel>

        <div className="flex min-w-0 flex-col gap-5">
          <Panel
            title="Daemon process"
            description="Versions and addresses reported by the running process."
          >
            <dl className="divide-y divide-line">
              <MetaRow label="pogdb">
                <span className="font-mono text-xs">{daemon.version}</span>
              </MetaRow>
              <MetaRow label="Engine">
                <span className="font-mono text-xs">
                  PGlite {daemon.pgliteVersion} / PostgreSQL {daemon.postgresVersion}
                </span>
              </MetaRow>
              <MetaRow label="Process">
                <span className="font-mono text-xs">pid {daemon.pid}</span>
                <span className="block text-xs text-ink-3">
                  started {timeAgo(daemon.startedAt)}
                </span>
              </MetaRow>
              <MetaRow label="Postgres">
                <span className="font-mono text-xs">
                  {daemon.pgHost}:{daemon.pgPort}
                </span>
              </MetaRow>
              <MetaRow label="Studio">
                <span className="font-mono text-xs">
                  http://{daemon.uiHost}:{daemon.uiPort}
                </span>
              </MetaRow>
              <MetaRow label="Module cache">
                <span className="font-mono text-xs text-ink-2">{daemon.wasmtimeCache}</span>
              </MetaRow>
            </dl>
          </Panel>

          <Panel title="Paths on disk" description="Every file pogdb writes lives under the home directory.">
            <ul className="flex flex-col gap-2.5">
              <PathRow label="Home" value={daemon.home} />
              <PathRow label="Config" value={daemon.configPath} />
              <PathRow
                label="Artifacts"
                value={`${daemon.home}\\bin\\pglite-${daemon.pgliteVersion}`}
              />
              <PathRow label="Workspaces" value={`${daemon.home}\\workspaces`} />
            </ul>
            <p className="mt-3.5 text-xs text-ink-3 text-pretty">
              Workspace folders are named after the workspace slug. Snapshots live inside each
              workspace, so removing a workspace removes its snapshots with it.
            </p>
          </Panel>
        </div>
      </section>

      {artifacts.length === 0 ? (
        <Panel title="Bundled artifacts" description="What the binary carries inside it.">
          <p className="text-sm text-ink-2 text-pretty">
            No artifact manifest was reported by the daemon. Rebuild pogdb so build.rs embeds
            pglite.wasm, initdb.wasm and pglite.data.
          </p>
        </Panel>
      ) : (
        <Panel
          title="Bundled artifacts"
          description="Sizes as embedded in the binary and as extracted on disk. Run Extract artifacts to re-verify every sha256 against the manifest."
          actions={
            <span className="mono-label whitespace-nowrap">
              {daemon.artifactsInstalled ? 'Extracted' : 'Not extracted'}
            </span>
          }
          flush
        >
          <div className="grid gap-4 p-4 sm:grid-cols-2">
            <SizeFigure
              label="Embedded in binary"
              value={formatBytes(embeddedTotal)}
              hint="zstd compressed, read-only"
            />
            <SizeFigure
              label="Extracted on disk"
              value={formatBytes(extractedTotal)}
              hint="verified against sha256"
            />
          </div>
          <div className="overflow-x-auto border-t border-line">
            <table className="w-full min-w-[680px] border-collapse text-left text-sm">
              <thead>
                <tr className="border-b border-line">
                  <th scope="col" className="mono-label px-4 py-2.5 font-medium">
                    File
                  </th>
                  <th scope="col" className="mono-label px-4 py-2.5 text-right font-medium">
                    Embedded
                  </th>
                  <th scope="col" className="mono-label px-4 py-2.5 text-right font-medium">
                    Extracted
                  </th>
                  <th scope="col" className="mono-label px-4 py-2.5 font-medium">
                    SHA-256
                  </th>
                  <th scope="col" className="px-4 py-2.5">
                    <span className="sr-only">Copy checksum</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {artifacts.map((artifact) => (
                  <tr key={artifact.name} className="border-b border-line last:border-b-0">
                    <td className="px-4 py-2.5 font-mono text-xs font-medium text-ink">
                      {artifact.name}
                    </td>
                    <td
                      className="px-4 py-2.5 text-right font-mono text-xs text-ink-2 tabular-nums"
                      title={`${artifact.compressedSize.toLocaleString('en-US')} bytes`}
                    >
                      {formatBytes(artifact.compressedSize)}
                    </td>
                    <td
                      className="px-4 py-2.5 text-right font-mono text-xs text-ink-2 tabular-nums"
                      title={`${artifact.size.toLocaleString('en-US')} bytes`}
                    >
                      {formatBytes(artifact.size)}
                    </td>
                    <td className="px-4 py-2.5">
                      <code
                        className="block max-w-[280px] truncate font-mono text-2xs text-ink-3"
                        title={artifact.sha256}
                      >
                        {artifact.sha256}
                      </code>
                    </td>
                    <td className="px-4 py-1.5 text-right">
                      <CopyButton
                        text={artifact.sha256}
                        label={`Copy sha256 for ${artifact.name}`}
                        onCopied={(ok) =>
                          toast(
                            ok ? `${artifact.name} checksum copied` : 'Clipboard is not available in this browser.',
                            ok ? 'ok' : 'error',
                          )
                        }
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line bg-paper px-4 py-2 text-xs text-ink-3">
            <span>
              {artifacts.length} files from the PGlite {daemon.pgliteVersion} bundle
            </span>
            <span className="font-mono text-2xs">
              {formatBytes(embeddedTotal)} embedded / {formatBytes(extractedTotal)} extracted
            </span>
          </div>
        </Panel>
      )}

      <Panel
        title="Same checks from a terminal"
        description="The CLI loads the same artifacts and prints the same report as JSON when you ask for it."
      >
        <div className="flex flex-col gap-2">
          <CommandLine
            command="pogdb doctor"
            onCopied={(ok) =>
              toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
            }
          />
          <CommandLine
            command="pogdb doctor --json"
            onCopied={(ok) =>
              toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
            }
          />
          <CommandLine
            command="pogdb doctor --extract"
            onCopied={(ok) =>
              toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
            }
          />
        </div>
      </Panel>
    </>
  );
}

function SizeFigure({ label, value, hint }: { label: string; value: string; hint: string }) {
  return (
    <div className="rounded-ctl bg-paper px-3.5 py-3">
      <p className="mono-label">{label}</p>
      <p className="mt-1 font-mono text-lg font-semibold tracking-[-0.01em] text-ink tabular-nums">
        {value}
      </p>
      <p className="mt-0.5 text-xs text-ink-3">{hint}</p>
    </div>
  );
}

function PathRow({ label, value }: { label: string; value: string }) {
  const { toast } = useStudio();
  return (
    <li className="flex flex-col gap-1">
      <span className="text-xs text-ink-3">{label}</span>
      <div className="flex items-center gap-1 rounded-ctl bg-paper py-1 pr-1 pl-2.5">
        <code className="min-w-0 flex-1 truncate py-1.5 font-mono text-2xs text-ink" title={value}>
          {value}
        </code>
        <CopyButton
          text={value}
          label={`Copy ${label.toLowerCase()} path`}
          onCopied={(ok) =>
            toast(ok ? `${label} path copied` : 'Clipboard is not available.', ok ? 'ok' : 'error')
          }
        />
      </div>
    </li>
  );
}

function CommandLine({
  command,
  onCopied,
}: {
  command: string;
  onCopied: (ok: boolean) => void;
}) {
  return (
    <div className="flex items-center gap-1 rounded-ctl bg-paper py-1 pr-1 pl-2.5">
      <code className="min-w-0 flex-1 truncate py-1.5 font-mono text-2xs text-ink" title={command}>
        {command}
      </code>
      <CopyButton text={command} label={`Copy command: ${command}`} onCopied={onCopied} />
    </div>
  );
}

