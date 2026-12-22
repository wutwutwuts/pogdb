import { useMemo, useState } from 'react';
import {
  CircleX,
  Clock,
  Info,
  Play,
  ScanSearch,
  SquareTerminal,
  Table2,
} from 'lucide-react';
import { useStudio, QueryExecError } from '../lib/store';
import {
  downloadText,
  formatCell,
  formatMs,
  formatTime,
} from '../lib/format';
import type { QueryResult, Workspace } from '../lib/types';
import { CodeEditor } from '../components/CodeEditor';
import { DataTable } from '../components/DataTable';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  Callout,
  CopyButton,
  Kbd,
  PageHeader,
  Panel,
  StatusDot,
} from '../components/ui';

interface ExecError {
  message: string;
  code: string;
  sql: string;
}

function defaultSql(ws: Workspace): string {
  const table = ws.tables.find((t) => t.kind === 'table') ?? ws.tables[0];
  const header = `-- ${ws.name} / ${ws.currentBranch}\n`;
  if (!table) {
    return `${header}select version();\n`;
  }
  const previewCols = table.columns.slice(0, 3).map((c) => c.name);
  return `${header}select ${previewCols.join(', ')}\nfrom ${table.schema}.${table.name}\norder by ${table.columns[0]?.name ?? '1'} desc\nlimit 5;\n`;
}

function resultToCsv(result: QueryResult): string {
  const esc = (value: unknown) => {
    if (value === null || value === undefined) return '';
    const text = formatCell(value);
    return /[",\n\r]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text;
  };
  const head = result.columns.map((c) => esc(c.name)).join(',');
  const body = result.rows.map((row) => row.map((cell) => esc(cell)).join(','));
  return [head, ...body].join('\n') + '\n';
}

function errorHint(code: string): string {
  switch (code) {
    case '42P01':
      return 'Check the relation name under Schema. Unquoted names fold to lowercase in Postgres.';
    case '42601':
      return 'Check the statement for a typo near the reported token.';
    case '25001':
      return 'Open a client session with pogdb sql or your ORM to run multi-statement transactions.';
    case 'P0001':
      return 'Open the workspace first, or pick another one from the switcher.';
    default:
      return 'Adjust the statement and run it again.';
  }
}

export function SqlScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <SqlEditor key={currentWorkspace.name} ws={currentWorkspace} />;
}

function SqlEditor({ ws }: { ws: Workspace }) {
  const {
    daemon,
    runQuery,
    connectionUrl,
    history,
    toast,
    selectWorkspace,
  } = useStudio();

  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [db, setDb] = useState<'main' | 'shadow'>('main');
  const [running, setRunning] = useState<'run' | 'explain' | null>(null);
  const [result, setResult] = useState<(QueryResult & { sql: string }) | null>(null);
  const [error, setError] = useState<ExecError | null>(null);

  const sql = drafts[ws.name] ?? defaultSql(ws);
  const setSql = (value: string) => setDrafts((prev) => ({ ...prev, [ws.name]: value }));

  const schema = useMemo(() => {
    const map: Record<string, string[]> = {};
    for (const table of ws.tables) {
      const list = map[table.schema] ?? [];
      list.push(table.name);
      map[table.schema] = list;
    }
    return map;
  }, [ws.tables]);

  const wsHistory = useMemo(
    () => history.filter((item) => item.workspace === ws.name).slice(0, 24),
    [history, ws.name],
  );

  const runningLocked = running !== null || ws.state === 'unloaded' || ws.state === 'loading';

  const execute = async (mode: 'run' | 'explain') => {
    const trimmed = sql.trim();
    setRunning(mode);
    setError(null);
    setResult(null);
    try {
      const statement =
        mode === 'explain' ? `explain ${trimmed.replace(/;+\s*$/, '')}` : trimmed;
      const next = await runQuery(statement, { db });
      setResult({ ...next, sql: statement });
    } catch (err) {
      if (err instanceof QueryExecError) {
        setError({ message: err.message, code: err.code, sql: trimmed });
      } else {
        setError({ message: String(err), code: 'XX000', sql: trimmed });
      }
    } finally {
      setRunning(null);
    }
  };

  const exportResult = (kind: 'csv' | 'json') => {
    if (!result) return;
    if (kind === 'csv') {
      downloadText(`${ws.name}-result.csv`, resultToCsv(result), 'text/csv');
      toast(`Exported ${result.rows.length} rows to ${ws.name}-result.csv`);
    } else {
      const objects = result.rows.map((row) =>
        Object.fromEntries(result.columns.map((col, i) => [col.name, row[i]])),
      );
      downloadText(`${ws.name}-result.json`, JSON.stringify(objects, null, 2), 'application/json');
      toast(`Exported ${result.rows.length} rows to ${ws.name}-result.json`);
    }
  };

  const samples = useMemo(() => {
    const list = ['select version();', 'select current_database();'];
    const first = ws.tables.find((t) => t.kind === 'table');
    if (first) {
      list.push(`select count(*) from ${first.schema}.${first.name};`);
      list.push(`select * from ${first.schema}.${first.name} limit 10;`);
    }
    return list;
  }, [ws.tables]);

  const resultColumns = result
    ? result.columns.map((col, i) => ({
        key: `${col.name}-${i}`,
        header: (
          <span className="inline-flex items-baseline gap-1.5">
            <span className="normal-case tracking-normal font-mono text-xs text-ink">
              {col.name}
            </span>
            <span className="font-mono text-2xs tracking-normal text-ink-3">{col.type}</span>
          </span>
        ),
        render: (row: (string | number | boolean | null)[]) => {
          const value = row[i];
          if (value === null || value === undefined) {
            return <span className="font-mono text-2xs text-ink-3">NULL</span>;
          }
          if (typeof value === 'boolean') {
            return <Badge tone="neutral">{value ? 'true' : 'false'}</Badge>;
          }
          return (
            <span className="font-mono text-xs break-all text-ink" title={formatCell(value)}>
              {formatCell(value)}
            </span>
          );
        },
      }))
    : [];

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="SQL editor"
        description={`Run statements against ${ws.name} on the same PGlite instance the Postgres wire uses. Each run takes a fresh session, so multi-statement transactions belong in pogdb sql or an ORM client.`}
        actions={
          <Button
            icon={<SquareTerminal aria-hidden />}
            onClick={() => {
              selectWorkspace(ws.name);
              setSql(defaultSql(ws));
              setResult(null);
              setError(null);
            }}
          >
            Reset draft
          </Button>
        }
      />

      <div className="grid gap-5 xl:grid-cols-[minmax(0,1fr)_300px]">
        <div className="flex min-w-0 flex-col gap-4">
          <section className="overflow-hidden rounded-panel border border-line bg-surface">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-4 py-2.5">
              <div className="flex items-center gap-2 text-sm">
                <StatusDot tone={ws.state === 'unloaded' ? 'neutral' : 'ok'} />
                <span className="font-medium text-ink">Query</span>
                <span className="font-mono text-2xs text-ink-3">{ws.name}</span>
              </div>
              <div className="flex items-center gap-2 text-xs text-ink-3">
                <span className="font-mono">db: {db}</span>
                <span className="font-mono">branch: {ws.currentBranch}</span>
              </div>
            </div>
            <div className="p-3">
              <CodeEditor
                value={sql}
                onChange={setSql}
                schema={schema}
                height="300px"
                ariaLabel={`SQL editor for ${ws.name}`}
                onRun={() => {
                  if (!runningLocked) void execute('run');
                }}
              />
            </div>
            <div className="flex flex-wrap items-center gap-2 border-t border-line bg-paper px-3 py-3">
              <Button
                variant="primary"
                icon={<Play aria-hidden />}
                loading={running === 'run'}
                disabled={runningLocked}
                onClick={() => void execute('run')}
              >
                {running === 'run' ? 'Running' : 'Run statement'}
              </Button>
              <Button
                icon={<ScanSearch aria-hidden />}
                loading={running === 'explain'}
                disabled={runningLocked}
                onClick={() => void execute('explain')}
              >
                Explain
              </Button>
              <span className="hidden items-center gap-1.5 pl-1 text-xs text-ink-3 sm:flex">
                <Kbd>Ctrl</Kbd>
                <Kbd>Enter</Kbd>
                to run
              </span>
              <div className="flex-1" />
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setSql('');
                  setResult(null);
                  setError(null);
                }}
              >
                Clear
              </Button>
            </div>
          </section>

          {error ? (
            <section className="rounded-panel border border-line bg-surface">
              <header className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2.5">
                <CircleX className="size-4 text-accent-strong" aria-hidden />
                <h2 className="text-sm font-medium text-ink">Statement failed</h2>
                <Badge tone="error" className="font-mono">
                  SQLSTATE {error.code}
                </Badge>
              </header>
              <div className="flex flex-col gap-3 p-4">
                <pre className="overflow-x-auto rounded-ctl bg-accent-soft px-3.5 py-3 font-mono text-xs leading-relaxed whitespace-pre-wrap text-accent-strong">
                  {error.message}
                </pre>
                <p className="text-sm text-ink-2 text-pretty">{errorHint(error.code)}</p>
                {error.sql ? (
                  <pre className="overflow-x-auto rounded-ctl bg-paper px-3.5 py-2.5 font-mono text-2xs whitespace-pre-wrap text-ink-3">
                    {error.sql}
                  </pre>
                ) : null}
              </div>
            </section>
          ) : null}

          {result ? (
            <section className="flex min-w-0 flex-col gap-3">
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                <Badge tone="ok">{result.command}</Badge>
                <span className="text-sm text-ink-2">
                  {result.rows.length} {result.rows.length === 1 ? 'row' : 'rows'}
                </span>
                <span className="font-mono text-xs text-ink-3">{formatMs(result.durationMs)}</span>
                <span className="font-mono text-2xs text-ink-3">
                  {ws.name} / {db}
                </span>
                <div className="flex-1" />
                {result.rows.length > 0 ? (
                  <>
                    <Button size="sm" variant="ghost" onClick={() => exportResult('csv')}>
                      Export CSV
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => exportResult('json')}>
                      Export JSON
                    </Button>
                  </>
                ) : null}
              </div>
              {result.notices.map((notice) => (
                <Callout key={notice} tone="info" icon={<Info aria-hidden />}>
                  {notice}
                </Callout>
              ))}
              {result.rows.length > 0 ? (
                <DataTable
                  columns={resultColumns}
                  rows={result.rows}
                  getRowKey={(_, index) => String(index)}
                  minWidth="min-w-[560px]"
                  maxHeight="440px"
                  footer={
                    <>
                      <span>
                        {result.rows.length} {result.rows.length === 1 ? 'row' : 'rows'} returned
                      </span>
                      <span className="font-mono text-2xs">{formatMs(result.durationMs)}</span>
                    </>
                  }
                />
              ) : (
                <div className="flex items-start gap-2.5 rounded-panel border border-line bg-surface px-4 py-4 text-sm text-ink-2">
                  <Table2 className="mt-0.5 size-4 shrink-0 text-ink-3" aria-hidden />
                  <span>
                    <span className="font-medium text-ink">{result.command}</span> completed and
                    returned no rows. Statements with side effects report their command tag here.
                  </span>
                </div>
              )}
            </section>
          ) : null}

          {!result && !error ? (
            <section className="rounded-panel border border-line bg-surface p-4">
              <h2 className="text-sm font-medium text-ink">Results</h2>
              <p className="mt-1 text-sm text-ink-2 text-pretty">
                Run a statement to see rows, command tags, notices and timing here. These samples
                work in preview mode:
              </p>
              <div className="mt-3 flex flex-wrap gap-1.5">
                {samples.map((sample) => (
                  <button
                    key={sample}
                    type="button"
                    onClick={() => setSql(sample)}
                    className="rounded-ctl bg-paper px-2.5 py-1.5 font-mono text-2xs text-ink-2 transition-[background-color,color] duration-150 ease-out-soft hover:bg-sunk hover:text-ink"
                  >
                    {sample}
                  </button>
                ))}
              </div>
              <div className="mt-4 flex items-start gap-2.5 rounded-ctl bg-paper px-3.5 py-3 text-xs text-ink-2">
                <Info className="mt-0.5 size-3.5 shrink-0 text-ink-3" aria-hidden />
                <span className="text-pretty">
                  Runs go through the internal client, so they wait for the workspace lock like any
                  other session. Cancel a long statement through the same scheduler as wire clients.
                </span>
              </div>
            </section>
          ) : null}
        </div>

        <aside className="flex min-w-0 flex-col gap-4">
          <Panel title="Session">
            <dl className="flex flex-col gap-2.5 text-sm">
              <div className="flex items-baseline justify-between gap-3">
                <dt className="text-xs text-ink-3">Workspace</dt>
                <dd className="min-w-0 truncate font-mono text-xs text-ink">{ws.name}</dd>
              </div>
              <div className="flex items-center justify-between gap-3">
                <dt className="text-xs text-ink-3">
                  <label htmlFor="sql-db">Database</label>
                </dt>
                <dd>
                  <select
                    id="sql-db"
                    value={db}
                    onChange={(event) => setDb(event.target.value as 'main' | 'shadow')}
                    className="h-8 rounded-ctl border border-line bg-surface px-2 font-mono text-xs text-ink"
                  >
                    <option value="main">{ws.name}</option>
                    <option value="shadow">{ws.name}~shadow</option>
                  </select>
                </dd>
              </div>
              <div className="flex items-baseline justify-between gap-3">
                <dt className="text-xs text-ink-3">Branch</dt>
                <dd className="font-mono text-xs text-ink">{ws.currentBranch}</dd>
              </div>
              <div className="flex items-baseline justify-between gap-3">
                <dt className="text-xs text-ink-3">Role</dt>
                <dd className="font-mono text-xs text-ink">postgres</dd>
              </div>
              <div className="flex items-baseline justify-between gap-3">
                <dt className="text-xs text-ink-3">TLS</dt>
                <dd className="text-xs text-ink-2">disable on loopback</dd>
              </div>
              <div className="border-t border-line pt-2.5">
                <dt className="mb-1 text-xs text-ink-3">Connection URL</dt>
                <dd className="flex items-start gap-1 rounded-ctl bg-paper py-1 pr-1 pl-2.5">
                  <code className="min-w-0 flex-1 py-1.5 font-mono text-2xs break-all text-ink-2">
                    {connectionUrl(ws.name, { branch: ws.currentBranch, shadow: db === 'shadow' })}
                  </code>
                  <CopyButton
                    text={connectionUrl(ws.name, { branch: ws.currentBranch, shadow: db === 'shadow' })}
                    label="Copy connection URL"
                    onCopied={(ok) =>
                      toast(ok ? 'Connection string copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                    }
                  />
                </dd>
                <p className="mt-1.5 text-xs text-ink-3 text-pretty">
                  Wire clients connect on {daemon.pgHost}:{daemon.pgPort}. The Studio uses the same
                  scheduler through an internal client.
                </p>
              </div>
            </dl>
          </Panel>

          <Panel
            title="History"
            description="Runs on this browser tab"
            actions={<span className="mono-label">{wsHistory.length}</span>}
            bodyClassName="p-1.5"
          >
            {wsHistory.length === 0 ? (
              <p className="px-2.5 py-4 text-sm text-ink-2 text-pretty">
                Nothing yet. Executed statements appear here with timing and row counts, including
                failed ones.
              </p>
            ) : (
              <ul className="flex max-h-[380px] flex-col gap-0.5 overflow-y-auto">
                {wsHistory.map((item) => (
                  <li key={item.id}>
                    <button
                      type="button"
                      onClick={() => setSql(item.sql)}
                      title="Load this statement into the editor"
                      className="flex w-full flex-col gap-1 rounded-ctl px-2.5 py-2 text-left transition-colors duration-150 ease-out-soft hover:bg-sunk"
                    >
                      <span className="flex items-center gap-2">
                        <StatusDot tone={item.ok ? 'ok' : 'error'} />
                        <span className="min-w-0 flex-1 truncate font-mono text-2xs text-ink">
                          {item.sql.replace(/\s+/g, ' ').trim()}
                        </span>
                      </span>
                      <span className="flex items-center gap-2 pl-3.5 text-2xs text-ink-3">
                        <Clock className="size-3" aria-hidden />
                        <span>{formatTime(item.at)}</span>
                        <span className="font-mono">{formatMs(item.durationMs)}</span>
                        <span>
                          {item.ok ? `${item.rowCount} rows` : 'error'}
                        </span>
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </Panel>
        </aside>
      </div>
    </>
  );
}
