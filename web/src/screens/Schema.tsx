import { useMemo, useState } from 'react';
import {
  Braces,
  Key,
  Link,
  Search,
  SquareTerminal,
  Table2,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx, formatBytes, formatNumber } from '../lib/format';
import { tableDdl } from '../lib/ddl';
import type { TableDef, Workspace } from '../lib/types';
import { CodeEditor } from '../components/CodeEditor';
import { DataTable } from '../components/DataTable';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  CopyButton,
  EmptyState,
  PageHeader,
  Panel,
  Tabs,
} from '../components/ui';

const tableKey = (table: TableDef) => `${table.schema}.${table.name}`;

export function SchemaScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <SchemaBrowser key={currentWorkspace.name} ws={currentWorkspace} />;
}

function SchemaBrowser({ ws }: { ws: Workspace }) {
  const { navigate } = useStudio();
  const [filter, setFilter] = useState('');
  const [selectedKey, setSelectedKey] = useState(() => {
    const first = ws.tables[0];
    return first ? tableKey(first) : '';
  });
  const [tab, setTab] = useState('columns');

  const tables = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return ws.tables;
    return ws.tables.filter(
      (t) =>
        t.name.toLowerCase().includes(q) ||
        t.schema.toLowerCase().includes(q) ||
        t.columns.some((c) => c.name.toLowerCase().includes(q)),
    );
  }, [filter, ws.tables]);

  const selected =
    ws.tables.find((t) => tableKey(t) === selectedKey) ?? ws.tables[0] ?? null;

  const columnRows = selected
    ? selected.columns.map((col, index) => ({ col, index }))
    : [];

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="Schema"
        description={`Tables, views, columns, indexes and constraints in ${ws.name}, read from pg_catalog and information_schema on the active branch.`}
        actions={
          <Button icon={<SquareTerminal aria-hidden />} onClick={() => navigate('sql')}>
            Open SQL editor
          </Button>
        }
      />

      {ws.tables.length === 0 ? (
        <EmptyState
          icon={<Braces aria-hidden />}
          title="This workspace has no relations yet"
          body="Run a CREATE TABLE statement in the SQL editor, apply a Prisma migration, or load a dump. The schema browser reads tables, views, enums and functions from the live database."
          action={
            <Button variant="primary" icon={<SquareTerminal aria-hidden />} onClick={() => navigate('sql')}>
              Open SQL editor
            </Button>
          }
        />
      ) : (
        <div className="grid gap-5 lg:grid-cols-[260px_minmax(0,1fr)]">
          <aside className="min-w-0">
            <section className="overflow-hidden rounded-panel border border-line bg-surface">
              <div className="border-b border-line p-2.5">
                <div className="relative">
                  <Search
                    className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-ink-3"
                    aria-hidden
                  />
                  <input
                    value={filter}
                    onChange={(event) => setFilter(event.target.value)}
                    placeholder="Filter tables and columns"
                    aria-label="Filter tables and columns"
                    className="h-9 w-full rounded-ctl border border-line bg-paper pr-2.5 pl-8 text-base text-ink placeholder:text-ink-3 md:text-xs"
                  />
                </div>
              </div>
              <div className="flex items-center justify-between px-3 pt-2.5 pb-1.5">
                <span className="mono-label">public schema</span>
                <span className="mono-label">{ws.tables.length}</span>
              </div>
              <ul className="flex max-h-[540px] flex-col gap-0.5 overflow-y-auto p-1.5 pt-0">
                {tables.map((table) => {
                  const key = tableKey(table);
                  const active = selected ? key === tableKey(selected) : false;
                  return (
                    <li key={key}>
                      <button
                        type="button"
                        aria-current={active ? 'true' : undefined}
                        onClick={() => setSelectedKey(key)}
                        className={cx(
                          'flex w-full items-center gap-2 rounded-ctl px-2.5 py-2 text-left transition-colors duration-150 ease-out-soft',
                          active ? 'bg-accent-soft' : 'hover:bg-sunk',
                        )}
                      >
                        {table.kind === 'view' ? (
                          <Braces
                            className={cx('size-3.5 shrink-0', active ? 'text-accent-strong' : 'text-ink-3')}
                            aria-hidden
                          />
                        ) : (
                          <Table2
                            className={cx('size-3.5 shrink-0', active ? 'text-accent-strong' : 'text-ink-3')}
                            aria-hidden
                          />
                        )}
                        <span
                          className={cx(
                            'min-w-0 flex-1 truncate font-mono text-xs',
                            active ? 'font-medium text-accent-strong' : 'text-ink',
                          )}
                        >
                          {table.name}
                        </span>
                        <span className="font-mono text-2xs text-ink-3 tabular-nums">
                          {formatNumber(table.rowCount)}
                        </span>
                      </button>
                    </li>
                  );
                })}
                {tables.length === 0 ? (
                  <li className="px-2.5 py-4 text-sm text-ink-2 text-pretty">
                    No relation matches "{filter.trim()}". Try a table or column name.
                  </li>
                ) : null}
              </ul>
            </section>
          </aside>

          <div className="flex min-w-0 flex-col gap-5">
            {selected ? (
              <section className="min-w-0 overflow-hidden rounded-panel border border-line bg-surface">
                <header className="flex flex-col gap-3 border-b border-line px-4 py-3.5 md:flex-row md:items-start md:justify-between">
                  <div className="min-w-0">
                    <h2 className="font-mono text-md font-semibold tracking-[-0.01em] break-all text-ink">
                      {selected.schema}.{selected.name}
                    </h2>
                    <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-ink-3">
                      <Badge tone="neutral">{selected.kind === 'view' ? 'View' : 'Table'}</Badge>
                      <span>{formatNumber(selected.rowCount)} rows</span>
                      <span>{formatBytes(selected.sizeBytes)}</span>
                      <span>{selected.columns.length} columns</span>
                      <span>{selected.indexes.length} indexes</span>
                    </div>
                  </div>
                  <div className="flex shrink-0 flex-wrap items-center gap-2">
                    <CopyButton
                      text={tableDdl(selected)}
                      label="Copy CREATE statement"
                      showLabel
                      onCopied={() => undefined}
                    />
                    <Button
                      size="sm"
                      variant="secondary"
                      icon={<Table2 aria-hidden />}
                      onClick={() => navigate('data', { schema: selected.schema, table: selected.name })}
                    >
                      Browse rows
                    </Button>
                  </div>
                </header>

                <div className="px-4 pt-2">
                  <Tabs
                    active={tab}
                    onChange={setTab}
                    className="border-b-0"
                    tabs={[
                      { key: 'columns', label: 'Columns', count: selected.columns.length },
                      { key: 'indexes', label: 'Indexes', count: selected.indexes.length },
                      { key: 'constraints', label: 'Constraints', count: selected.constraints.length },
                      { key: 'ddl', label: 'DDL' },
                    ]}
                  />
                </div>

                <div className="border-t border-line p-4">
                  {tab === 'columns' ? (
                    <DataTable
                      columns={[
                        {
                          key: 'name',
                          header: 'Column',
                          render: ({ col, index }) => (
                            <span className="flex items-center gap-1.5">
                              <span className="font-mono text-2xs text-ink-3 tabular-nums">
                                {String(index + 1).padStart(2, '0')}
                              </span>
                              <span className="font-mono text-xs font-medium text-ink">{col.name}</span>
                              {col.primaryKey ? (
                                <Key className="size-3.5 text-accent-strong" aria-label="Primary key" />
                              ) : null}
                              {col.references ? (
                                <Link className="size-3.5 text-ink-3" aria-label="Foreign key" />
                              ) : null}
                            </span>
                          ),
                        },
                        {
                          key: 'type',
                          header: 'Type',
                          render: ({ col }) => (
                            <span className="font-mono text-xs text-ink-2">{col.type}</span>
                          ),
                        },
                        {
                          key: 'nullable',
                          header: 'Null',
                          render: ({ col }) =>
                            col.nullable ? (
                              <Badge tone="neutral">NULL</Badge>
                            ) : (
                              <Badge tone="warn">NOT NULL</Badge>
                            ),
                        },
                        {
                          key: 'default',
                          header: 'Default',
                          render: ({ col }) =>
                            col.default ? (
                              <code className="font-mono text-xs text-ink">{col.default}</code>
                            ) : (
                              <span className="text-xs text-ink-3">none</span>
                            ),
                        },
                        {
                          key: 'ref',
                          header: 'References',
                          render: ({ col }) =>
                            col.references ? (
                              <span className="font-mono text-xs text-ink-2">{col.references}</span>
                            ) : (
                              <span className="text-xs text-ink-3">-</span>
                            ),
                        },
                      ]}
                      rows={columnRows}
                      getRowKey={({ col }) => col.name}
                      minWidth="min-w-[720px]"
                    />
                  ) : null}

                  {tab === 'indexes' ? (
                    selected.indexes.length === 0 ? (
                      <p className="text-sm text-ink-2">No indexes on this relation.</p>
                    ) : (
                      <ul className="divide-y divide-line rounded-panel border border-line">
                        {selected.indexes.map((index) => (
                          <li key={index.name} className="flex flex-col gap-1 px-3.5 py-2.5">
                            <span className="flex flex-wrap items-center gap-2">
                              <span className="font-mono text-xs font-medium text-ink">{index.name}</span>
                              {index.unique ? <Badge tone="accent">Unique</Badge> : null}
                            </span>
                            <code className="font-mono text-xs text-ink-2 break-words">
                              {index.definition}
                            </code>
                          </li>
                        ))}
                      </ul>
                    )
                  ) : null}

                  {tab === 'constraints' ? (
                    selected.constraints.length === 0 ? (
                      <p className="text-sm text-ink-2">No constraints on this relation.</p>
                    ) : (
                      <ul className="divide-y divide-line rounded-panel border border-line">
                        {selected.constraints.map((constraint) => (
                          <li
                            key={`${constraint.kind}-${constraint.name}`}
                            className="flex flex-col gap-1 px-3.5 py-2.5"
                          >
                            <span className="flex flex-wrap items-center gap-2">
                              <Badge tone="neutral" className="font-mono uppercase">
                                {constraint.kind}
                              </Badge>
                              <span className="font-mono text-xs font-medium text-ink">
                                {constraint.name}
                              </span>
                            </span>
                            <code className="font-mono text-xs text-ink-2 break-words">
                              {constraint.definition}
                            </code>
                          </li>
                        ))}
                      </ul>
                    )
                  ) : null}

                  {tab === 'ddl' ? (
                    <CodeEditor
                      value={tableDdl(selected)}
                      readOnly
                      height="340px"
                      ariaLabel={`CREATE statement for ${selected.name}`}
                    />
                  ) : null}
                </div>
              </section>
            ) : null}

            <div className="grid gap-4 md:grid-cols-2">
              <Panel
                title="Enums"
                description="User-defined types on this workspace"
                actions={<span className="mono-label">{ws.enums.length}</span>}
              >
                {ws.enums.length === 0 ? (
                  <p className="text-sm text-ink-2">No enums defined for this workspace.</p>
                ) : (
                  <ul className="flex flex-col gap-3">
                    {ws.enums.map((item) => (
                      <li key={item.name}>
                        <code className="font-mono text-xs font-medium text-ink">{item.name}</code>
                        <div className="mt-1.5 flex flex-wrap gap-1">
                          {item.values.map((value) => (
                            <Badge key={value} tone="neutral" className="font-mono">
                              {value}
                            </Badge>
                          ))}
                        </div>
                      </li>
                    ))}
                  </ul>
                )}
              </Panel>

              <Panel
                title="Functions"
                description="Routines callable from SQL"
                actions={<span className="mono-label">{ws.functions.length}</span>}
              >
                {ws.functions.length === 0 ? (
                  <p className="text-sm text-ink-2 text-pretty">
                    No user-defined functions. Built-ins from the bundled extensions are still
                    available.
                  </p>
                ) : (
                  <ul className="divide-y divide-line">
                    {ws.functions.map((fn) => (
                      <li key={fn.name} className="flex flex-col gap-0.5 py-2 first:pt-0 last:pb-0">
                        <code className="font-mono text-xs font-medium text-ink">{fn.name}</code>
                        <code className="font-mono text-2xs text-ink-3 break-words">{fn.signature}</code>
                      </li>
                    ))}
                  </ul>
                )}
              </Panel>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
