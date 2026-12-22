import { useMemo, useState, type FormEvent } from 'react';
import { CircleX, Info, Plus, ScrollText } from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx, formatDateTime, formatMs, timeAgo } from '../lib/format';
import { countStatements } from '../lib/ddl';
import type { Migration, Workspace } from '../lib/types';
import { CodeEditor } from '../components/CodeEditor';
import { DataTable } from '../components/DataTable';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  Callout,
  CopyButton,
  EmptyState,
  Field,
  Input,
  Modal,
  PageHeader,
  Panel,
  Tabs,
  Textarea,
} from '../components/ui';

const MIGRATION_NAME = /^[a-z][a-z0-9_-]{2,47}$/;

const STATUS_TONE: Record<Migration['status'], 'ok' | 'error' | 'warn'> = {
  applied: 'ok',
  failed: 'error',
  pending: 'warn',
};

function delay(ms: number) {
  return new Promise<void>((resolve) => setTimeout(resolve, ms));
}

export function MigrationsScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <MigrationsView key={currentWorkspace.name} ws={currentWorkspace} />;
}

function MigrationsView({ ws }: { ws: Workspace }) {
  const { addStudioMigration, connectionUrl, toast, navigate } = useStudio();
  const [tab, setTab] = useState('all');
  const [selectedId, setSelectedId] = useState<string | null>(ws.migrations[0]?.id ?? null);
  const [open, setOpen] = useState(false);
  const [name, setName] = useState('');
  const [sql, setSql] = useState('');
  const [touched, setTouched] = useState(false);
  const [busy, setBusy] = useState(false);

  const counts = useMemo(
    () => ({
      all: ws.migrations.length,
      prisma: ws.migrations.filter((m) => m.engine === 'prisma').length,
      studio: ws.migrations.filter((m) => m.engine === 'studio').length,
      failed: ws.migrations.filter((m) => m.status === 'failed').length,
    }),
    [ws.migrations],
  );

  const filtered = useMemo(() => {
    switch (tab) {
      case 'prisma':
        return ws.migrations.filter((m) => m.engine === 'prisma');
      case 'studio':
        return ws.migrations.filter((m) => m.engine === 'studio');
      case 'failed':
        return ws.migrations.filter((m) => m.status === 'failed');
      default:
        return ws.migrations;
    }
  }, [tab, ws.migrations]);

  const selected = ws.migrations.find((m) => m.id === selectedId) ?? null;

  const schema = useMemo(() => {
    const map: Record<string, string[]> = {};
    for (const table of ws.tables) {
      map[table.schema] = [...(map[table.schema] ?? []), table.name];
    }
    return map;
  }, [ws.tables]);

  const nameError = !name.trim()
    ? 'Enter a migration name.'
    : !MIGRATION_NAME.test(name.trim())
      ? 'Use 3 to 48 lowercase letters, digits, underscores or hyphens, starting with a letter.'
      : '';

  const sqlError = !sql.trim()
    ? 'Write at least one SQL statement.'
    : countStatements(sql) === 0
      ? 'No SQL statement found. End each statement with a semicolon.'
      : '';

  const openModal = () => {
    setName('');
    setSql('');
    setTouched(false);
    setOpen(true);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setTouched(true);
    if (nameError || sqlError || busy) return;
    setBusy(true);
    await delay(420);
    addStudioMigration(ws.name, name.trim(), sql.trim());
    setBusy(false);
    setOpen(false);
    setTab('all');
  };

  const databaseUrl = connectionUrl(ws.name, { branch: ws.currentBranch });
  const shadowUrl = connectionUrl(ws.name, { shadow: true });

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="Migrations"
        description={`Migration history for ${ws.name}: Prisma Migrate's _prisma_migrations table plus SQL migrations applied from the Studio. Failed entries stay on record with the statement that broke.`}
        actions={
          <>
            <Button icon={<ScrollText aria-hidden />} onClick={() => navigate('sql')}>
              Open SQL editor
            </Button>
            <Button variant="primary" icon={<Plus aria-hidden />} onClick={openModal}>
              New studio migration
            </Button>
          </>
        }
      />

      <Tabs
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'all', label: 'All', count: counts.all },
          { key: 'prisma', label: 'Prisma', count: counts.prisma },
          { key: 'studio', label: 'Studio', count: counts.studio },
          { key: 'failed', label: 'Failed', count: counts.failed },
        ]}
      />

      {filtered.length === 0 ? (
        <EmptyState
          icon={<ScrollText aria-hidden />}
          title={tab === 'failed' ? 'No failed migrations' : 'No migrations recorded yet'}
          body={
            tab === 'failed'
              ? 'Every migration in this workspace applied cleanly. Failed attempts would be listed here with their error and SQL.'
              : 'Run npx prisma migrate dev from your project, or write a SQL migration here in the Studio. Applied and failed migrations are recorded on this workspace.'
          }
          action={
            tab === 'failed' ? undefined : (
              <Button variant="primary" icon={<Plus aria-hidden />} onClick={openModal}>
                New studio migration
              </Button>
            )
          }
        />
      ) : (
        <DataTable
          rows={filtered}
          getRowKey={(m) => m.id}
          activeKey={selectedId ?? undefined}
          onRowClick={(m) => setSelectedId(m.id)}
          minWidth="min-w-[760px]"
          columns={[
            {
              key: 'name',
              header: 'Migration',
              render: (m) => (
                <div className="min-w-0">
                  <span className="block font-mono text-2xs text-ink-3">{m.id}</span>
                  <span className="block truncate text-sm font-medium text-ink">{m.name}</span>
                </div>
              ),
            },
            {
              key: 'engine',
              header: 'Engine',
              render: (m) => (
                <Badge tone={m.engine === 'prisma' ? 'neutral' : 'accent'}>
                  {m.engine === 'prisma' ? 'Prisma' : 'Studio'}
                </Badge>
              ),
            },
            {
              key: 'status',
              header: 'Status',
              render: (m) => (
                <Badge tone={STATUS_TONE[m.status]}>
                  {m.status === 'applied' ? 'Applied' : m.status === 'failed' ? 'Failed' : 'Pending'}
                </Badge>
              ),
            },
            {
              key: 'applied',
              header: 'Applied',
              render: (m) =>
                m.appliedAt ? (
                  <div>
                    <span className="block text-xs text-ink">{formatDateTime(m.appliedAt)}</span>
                    <span className="block text-2xs text-ink-3">{timeAgo(m.appliedAt)}</span>
                  </div>
                ) : (
                  <span className="text-xs text-ink-3">not applied</span>
                ),
            },
            {
              key: 'duration',
              header: 'Duration',
              align: 'right',
              render: (m) =>
                m.durationMs !== undefined ? (
                  <span className="font-mono text-xs text-ink-2">{formatMs(m.durationMs)}</span>
                ) : (
                  <span className="text-xs text-ink-3">-</span>
                ),
            },
          ]}
          footer={
            <>
              <span>Select a row to inspect its SQL</span>
              <span className="font-mono text-2xs">
                {counts.failed} failed / {counts.all} total
              </span>
            </>
          }
        />
      )}

      {selected ? (
        <section className="overflow-hidden rounded-panel border border-line bg-surface">
          <header className="flex flex-col gap-2 border-b border-line px-4 py-3.5 md:flex-row md:items-start md:justify-between">
            <div className="min-w-0">
              <p className="mono-label">Migration detail</p>
              <h2 className="mt-1 text-md font-semibold tracking-[-0.01em] break-all text-ink">
                {selected.name}
              </h2>
              <p className="mt-0.5 font-mono text-2xs text-ink-3">{selected.id}</p>
            </div>
            <div className="flex shrink-0 flex-wrap items-center gap-2">
              <Badge tone={selected.engine === 'prisma' ? 'neutral' : 'accent'}>
                {selected.engine === 'prisma' ? 'Prisma' : 'Studio'}
              </Badge>
              <Badge tone={STATUS_TONE[selected.status]}>
                {selected.status === 'applied' ? 'Applied' : selected.status === 'failed' ? 'Failed' : 'Pending'}
              </Badge>
              {selected.appliedAt ? (
                <span className="text-xs text-ink-3">
                  {formatDateTime(selected.appliedAt)}
                  {selected.durationMs !== undefined ? ` / ${formatMs(selected.durationMs)}` : ''}
                </span>
              ) : null}
              {selected.sql ? (
                <CopyButton
                  text={selected.sql}
                  label="Copy migration SQL"
                  showLabel
                  onCopied={(ok) =>
                    toast(ok ? 'Migration SQL copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                  }
                />
              ) : null}
            </div>
          </header>
          <div className="flex flex-col gap-3 p-4">
            {selected.status === 'failed' ? (
              <Callout tone="error" icon={<CircleX aria-hidden />}>
                <span className="font-medium">Migration failed.</span>{' '}
                <span className="font-mono text-xs break-words">{selected.error}</span>
                <span className="mt-1 block text-xs text-pretty">
                  Prisma marks a failed migration in _prisma_migrations and blocks the next migrate
                  dev until it is resolved. Fix the statement, then mark it rolled back or resolve
                  it with Prisma Migrate, or create a new studio migration with the corrected SQL.
                </span>
              </Callout>
            ) : null}
            {selected.status === 'failed' && selected.engine === 'prisma' ? (
              <div className="flex flex-wrap items-center gap-1.5 rounded-ctl bg-paper px-3 py-2 text-xs text-ink-2">
                <Info className="size-3.5 shrink-0 text-ink-3" aria-hidden />
                <span className="mr-1">Resolve from your project with</span>
                <code className="font-mono text-2xs text-ink">
                  npx prisma migrate resolve --rolled-back {selected.id}
                </code>
                <CopyButton
                  text={`npx prisma migrate resolve --rolled-back ${selected.id}`}
                  label="Copy migrate resolve command"
                  onCopied={(ok) =>
                    toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                  }
                />
              </div>
            ) : null}
            {selected.sql ? (
              <CodeEditor
                value={selected.sql}
                readOnly
                height="260px"
                ariaLabel={`SQL for migration ${selected.name}`}
              />
            ) : (
              <p className="text-sm text-ink-2">No SQL text was recorded for this migration.</p>
            )}
          </div>
        </section>
      ) : null}

      <Panel
        title="Use with Prisma"
        description="Prisma Migrate creates a temporary shadow database on every migrate dev. pogdb serves it as a virtual database inside this workspace, so no second project is needed."
      >
        <div className="grid gap-5 lg:grid-cols-2">
          <div className="flex flex-col gap-3">
            <div>
              <p className="mb-1.5 text-xs font-medium text-ink-2">.env for this workspace</p>
              <div className="flex flex-col gap-1.5 rounded-ctl bg-paper p-2.5">
                <EnvLine name="DATABASE_URL" value={databaseUrl} onCopied={(ok) => toast(ok ? 'DATABASE_URL copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')} />
                <EnvLine
                  name="SHADOW_DATABASE_URL"
                  value={ws.shadowDb ? shadowUrl : `${shadowUrl} (shadow db disabled in config)`}
                  onCopied={(ok) => toast(ok ? 'SHADOW_DATABASE_URL copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')}
                />
              </div>
            </div>
            <p className="text-xs text-ink-3 text-pretty">
              Run commands from the project folder, or let pogdb set both variables:{' '}
              <code className="font-mono text-2xs text-ink-2">pogdb run {ws.name} -- npx prisma migrate dev</code>.
            </p>
          </div>
          <div className="flex flex-col gap-1.5">
            <p className="mb-0 text-xs font-medium text-ink-2">Common commands</p>
            {[
              'npx prisma migrate dev --name add_refunds',
              'npx prisma migrate deploy',
              'npx prisma db push',
              'npx prisma migrate status',
            ].map((command) => (
              <div
                key={command}
                className="flex items-center gap-1 rounded-ctl bg-paper py-1 pr-1 pl-2.5"
              >
                <code className="min-w-0 flex-1 truncate py-1.5 font-mono text-2xs text-ink" title={command}>
                  {command}
                </code>
                <CopyButton
                  text={command}
                  label={`Copy command: ${command}`}
                  onCopied={(ok) =>
                    toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                  }
                />
              </div>
            ))}
          </div>
        </div>
      </Panel>

      <Modal
        open={open}
        onClose={() => !busy && setOpen(false)}
        title="New studio migration"
        description={`Creates a timestamped SQL migration for ${ws.name} on branch ${ws.currentBranch}, runs it, and records the result here.`}
        width="sm:max-w-2xl"
        footer={
          <>
            <Button variant="ghost" onClick={() => setOpen(false)} disabled={busy}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" form="studio-migration-form" loading={busy}>
              {busy ? 'Applying migration' : 'Apply migration'}
            </Button>
          </>
        }
      >
        <form id="studio-migration-form" className="flex flex-col gap-4" onSubmit={submit} noValidate>
          <Field
            label="Migration name"
            htmlFor="migration-name"
            error={touched && nameError ? nameError : undefined}
            hint="Stored as studio-<timestamp>_<name> in the migration list."
          >
            <Input
              id="migration-name"
              value={name}
              autoFocus
              autoComplete="off"
              spellCheck={false}
              placeholder="add_refund_queue_view"
              aria-invalid={touched && Boolean(nameError)}
              onChange={(event) => setName(event.target.value)}
              onBlur={() => setTouched(true)}
            />
          </Field>
          <Field
            label="SQL"
            error={touched && sqlError ? sqlError : undefined}
            hint="Runs as one batch. Wrap statements in BEGIN and COMMIT if they must succeed or fail together."
          >
            <CodeEditor
              value={sql}
              onChange={setSql}
              schema={schema}
              height="220px"
              ariaLabel="Migration SQL"
              placeholder="create index orders_status_created_idx on orders (status, created_at desc);"
            />
          </Field>
          <details className="rounded-ctl bg-paper px-3 py-2.5 text-xs text-ink-2">
            <summary className="cursor-pointer font-medium text-ink-2 select-none">Paste SQL instead</summary>
            <Textarea
              value={sql}
              onChange={(event) => setSql(event.target.value)}
              className="mt-2 font-mono text-xs"
              spellCheck={false}
              aria-label="Migration SQL as plain text"
            />
          </details>
        </form>
      </Modal>
    </>
  );
}

function EnvLine({
  name,
  value,
  onCopied,
}: {
  name: string;
  value: string;
  onCopied: (ok: boolean) => void;
}) {
  return (
    <div className="flex items-center gap-1">
      <code className={cx('min-w-0 flex-1 truncate py-1.5 font-mono text-2xs text-ink-2')} title={`${name}=${value}`}>
        <span className="text-ink">{name}</span>=<span>{value}</span>
      </code>
      <CopyButton text={`${name}="${value}"`} label={`Copy ${name}`} onCopied={onCopied} />
    </div>
  );
}
