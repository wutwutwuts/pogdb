import { Designer, Diagram, Sheet, relationships } from './DatabaseTools';
import { BranchMap } from './Workspace';
import { GridEditor } from './GridEditor';
import { Network, RefreshCw, Plus } from 'lucide-react';
import { CopyButton } from './components/ui';
import { parse, stringify, isLosslessNumber } from 'lossless-json';
import { Search, Check, Download } from 'lucide-react';
import { useState, useEffect } from 'react';
import { CodeEditor } from './components/CodeEditor';
import { formatBytes } from './lib/format';
import {
  Boxes,
  Table2,
  GitBranch,
  History,
  Folder,
  ScrollText,
  FileUp,
  Settings,
  Stethoscope,
  Puzzle,
  Database,
} from 'lucide-react';

export const pages = [
  ['schema', 'Schema', Boxes],
  ['diagram', 'ER diagram', Network],
  ['data', 'Table data', Table2],
  ['workspaces', 'Workspaces', Folder],
  ['snapshots', 'Snapshots', History],
  ['branches', 'Branches', GitBranch],
  ['migrations', 'Migrations', Database],
  ['extensions', 'Extensions', Puzzle],
  ['transfer', 'Import & export', FileUp],
  ['logs', 'Logs', ScrollText],
  ['doctor', 'Doctor', Stethoscope],
  ['settings', 'Settings', Settings],
] as const;
export type Connection = { host: string; ip: string; user: string; tls: boolean; certificate: string };
export type Status = {
  connection?: Connection;
  revision: number;
  workspace: string;
  branch: string;
  ephemeral: boolean;
  workspaces: string[];
  branches: string[];
  snapshots: string[];
  history?: Record<
    string,
    { origin: { branch: string; snapshot: string | null } | null; snapshots: string[]; bytes: number }
  >;
  bytes: number;
  ui: number;
  pg: number;
};
type Grid = { columns: string[]; rows: (string | null)[][]; commands?: string[] };
type Event = { time: number; client: number; event: string };
async function post<T>(path: string, data: object): Promise<T> {
  const r = await fetch('/api/' + path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Pogdb-Local': '1' },
    body: JSON.stringify(data),
  });
  if (!r.ok) throw Error((await r.text()) || r.statusText);
  return r.json();
}
export const manage = (action = 'status', fields = {}) => post<Status>('manage', { action, ...fields });
export const run = (sql: string, revision?: number) => post<Grid>('query', { sql, revision });
export const id = (s: string) => '"' + s.replaceAll('"', '""') + '"';
export const val = (s: string) => "E'" + s.replaceAll('\\', '\\\\').replaceAll("'", "''") + "'";
export const catalog =
  "select schemaname,tablename from pg_catalog.pg_tables where schemaname not in ('pg_catalog','information_schema') and schemaname not like 'pg_%' order by 1,2";
function download(name: string, text: string) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([text], { type: 'application/json' }));
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}
export function Tools({
  page,
  status,
  update,
  relation,
}: {
  relation: string;
  page: string;
  status: Status;
  update: (s: Status) => void;
}) {
  const run = (sql: string) => post<Grid>('query', { sql, revision: status.revision });
  const [section, selectSection] = useState(page === 'schema' ? 'Columns' : 'Data');
  const [fields, setFields] = useState<Record<string, string>>({});
  const [panel, open] = useState('');
  const [value, setValue] = useState('');
  const [where, setWhere] = useState('');
  const [column, setColumn] = useState('');
  const [nullable, setNullable] = useState(false);
  const [more, setMore] = useState(false);
  const [term, setTerm] = useState('');
  const [result, setResult] = useState<Grid>();
  const [tables, setTables] = useState<string[][]>([]);
  const [choice, choose] = useState(relation);
  const [view, setView] = useState('Table');
  const [filter, setFilter] = useState('');
  const [search, setSearch] = useState('');
  const [offset, setOffset] = useState(0);
  const [notice, tell] = useState('');
  const [error, fail] = useState('');
  const [busy, setBusy] = useState(false);
  const [name, setName] = useState('');
  const [generated, setGenerated] = useState<string[]>([]);
  const [snapshot, setSnapshot] = useState('');
  const [script, setScript] = useState('');
  const [pg, setPg] = useState(status.pg);
  const [ui, setUi] = useState(status.ui);
  const title = pages.find((p) => p[0] === page)?.[1];
  const storage = ['branches', 'snapshots', 'workspaces'].includes(page);
  const browse = ['data', 'schema', 'transfer'].includes(page);
  const table = tables.find((t) => t.map(id).join('.') === choice);
  const collection =
    page === 'branches'
      ? ['main', ...status.branches]
      : page === 'snapshots'
        ? status.snapshots
        : status.workspaces;
  const active = page === 'workspaces' ? status.workspace : page === 'branches' ? status.branch : '';
  async function load() {
    if (storage || page === 'settings') {
      const next = await manage();
      update(next);
      setPg(next.pg);
      setUi(next.ui);
      return;
    }
    if (page === 'diagram') setResult(await run(relationships));
    if (browse) {
      const list = (await run(catalog)).rows as string[][];
      setTables(list);
      const target = list.find((t) => t.map(id).join('.') === choice) ?? list[0];
      if (!target) {
        setResult(undefined);
        choose('');
        return;
      }
      const relation = target.map(id).join('.');
      if (!choice) {
        choose(relation);
        return;
      }
      if (choice !== relation) throw Error('Table no longer exists. Refresh the sidebar.');
      if (page === 'transfer') return;
      if (section === 'Indexes') {
        setResult(
          await run(
            'select indexname,indexdef from pg_indexes where schemaname=' +
              val(target[0]) +
              ' and tablename=' +
              val(target[1]),
          ),
        );
      } else if (section === 'Constraints') {
        setResult(
          await run(
            'select conname, pg_get_constraintdef(oid) from pg_constraint where conrelid=' +
              val(relation) +
              '::regclass',
          ),
        );
      } else if (section === 'Columns') {
        setResult(
          await run(
            'select column_name as name, data_type as type, is_nullable as nullable, column_default as default_value from information_schema.columns where table_schema=' +
              val(target[0]) +
              ' and table_name=' +
              val(target[1]) +
              ' order by ordinal_position',
          ),
        );
      } else {
        const batch = await run(
          'select t.ctid::text,t.xmin::text,row_to_json(t.*)::text,t.* from only ' +
            relation +
            ' t ' +
            (search ? 'where strpos(lower(row_to_json(t.*)::text),lower(' + val(search) + '))>0 ' : '') +
            'order by t.ctid limit 101 offset ' +
            offset,
        );
        setMore(batch.rows.length > 100);
        setResult({ ...batch, rows: batch.rows.slice(0, 100) });
      }
    }
    if (page === 'extensions')
      setResult(
        await run(
          'select name,default_version,installed_version,comment from pg_available_extensions order by name',
        ),
      );
    if (page === 'migrations') {
      const exists = (await run("select to_regclass('public.pogdb_migrations')")).rows[0][0];
      setResult(
        exists
          ? await run('select name,applied_at,sql from public.pogdb_migrations order by applied_at desc')
          : { columns: ['name', 'applied_at', 'sql'], rows: [] },
      );
    }
    if (page === 'logs') {
      const events = await post<Event[]>('manage', { action: 'logs' });
      setResult({
        columns: ['Time', 'Client ID', 'Event'],
        rows: events
          .slice()
          .reverse()
          .map((e) => [
            new Date(e.time).toLocaleTimeString(),
            e.client ? String(e.client) : '—',
            e.event,
          ]),
      });
    }
    if (page === 'doctor') {
      const h = await (await fetch('/api/health')).json();
      const db = (await run('select current_database(),current_user,version()')).rows[0];
      setResult({
        columns: ['Check', 'Result'],
        rows: [
          ['SQL connection', db[0]],
          ['User', db[1]],
          ['Engine', db[2]],
          ['Runtime files', h.artifacts_installed ? 'Installed' : 'Missing'],
          ['Studio assets', String(h.studio_assets)],
          ['Database image', status.ephemeral ? 'In memory' : formatBytes(status.bytes)],
          ['Home', h.home],
        ],
      });
    }
  }
  async function perform(action: () => Promise<unknown>, message = '') {
    setBusy(true);
    fail('');
    tell('');
    try {
      await action();
      tell(message);
    } catch (e) {
      fail(String(e));
    } finally {
      setBusy(false);
    }
  }
  useEffect(() => {
    void perform(load);
  }, [choice, offset, search, section]);
  async function change(action: string, n: string) {
    if (
      action === 'restore' &&
      !confirm('Replace this database with ' + n + '? A safety snapshot will be created first.')
    )
      return;
    const next = await manage(action, {
      name: n,
      revision: status.revision,
      snapshot: action === 'branch' && snapshot ? snapshot : undefined,
    });
    update(next);
    setSnapshot('');
    setName('');
  }
  async function execute(sql: string) {
    const r = await run(sql);
    if (r.commands?.some((c) => /^(UPDATE|DELETE) 0$/.test(c)))
      throw Error('Row changed. Refresh before editing again.');
    await load();
  }
  async function edit(index: number, column: number) {
    if (!result) return;
    const row = result.rows[index];
    const where = ' where ctid=' + val(row[0]!) + ' and xmin::text=' + val(row[1]!);
    if (column < 0) {
      if (confirm('Delete this row?')) await execute('delete from only ' + choice + where);
      return;
    }
    setWhere(where);
    setNullable(row[column] === null);
    setValue(row[column] ?? '');
    setColumn(result.columns[column]);
    open('Edit cell');
  }
  async function insert(text: string) {
    const objects = parse(text);
    const rows = Array.isArray(objects) ? objects : [objects];
    if (!rows.length) throw Error('No rows');
    const statements = rows.map((row) => {
      if (!row || typeof row !== 'object' || Array.isArray(row) || isLosslessNumber(row))
        throw Error('Expected JSON objects');
      const keys = Object.keys(row);
      if (!keys.length) return 'insert into ' + choice + ' default values';
      const fields = keys.map(id).join(',');
      return (
        'insert into ' +
        choice +
        ' (' +
        fields +
        ') select ' +
        fields +
        ' from json_populate_record(null::' +
        choice +
        ', ' +
        val(stringify(row)!) +
        ')'
      );
    });
    await execute(statements.join(';'));
  }
  async function migrate() {
    if (!name.trim() || !script.trim()) throw Error('Enter a name and SQL');
    if (!confirm('Apply migration to ' + status.workspace + ' / ' + status.branch + '?')) return;
    await execute(
      'begin;create table if not exists public.pogdb_migrations(name text primary key, applied_at timestamptz default now(), sql text);insert into public.pogdb_migrations(name,sql) values (' +
        val(name) +
        ',' +
        val(script) +
        ');' +
        script +
        '\n;commit;',
    );
    setName('');
    setScript('');
    update(await manage());
  }
  const notes: Record<string, string> = {
    workspaces:
      'Open an independent database or start a new one. Existing app connections stay on their current database.',
    branches: 'Create an isolated copy of the active branch, then open it to try changes.',
    snapshots: 'Save a restore point for the current branch. Restoring replaces its data.',
    migrations: 'Apply a named SQL script and inspect previous changes.',
    logs: 'Recent server events, newest first.',
    doctor: 'Check the live SQL connection, engine and storage.',
    settings: 'These local ports take effect after restarting PogDB.',
    diagram:
      'Primary keys and foreign key links from the active database. Select a table to inspect its schema.',
    extensions:
      'Install extensions for this database. Removing an extension can affect dependent objects.',
    transfer: 'Export table data or import a trusted file into this database.',
  };
  const visibleRows =
    result?.rows.filter((r) => !term || r.join(' ').toLowerCase().includes(term.toLowerCase())) ?? [];
  const data = (page === 'data' || page === 'schema') && section === 'Data';
  return (
    <section className="work">
      <div className="tools">
        <h1>{title}</h1>
        <code className="context">
          {status.workspace} / {status.branch}
        </code>
        <button className="push" disabled={busy} onClick={() => void perform(load)}>
          <RefreshCw />
          {busy ? 'Working…' : 'Refresh'}
        </button>
      </div>
      {!panel && error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {notes[page] && <p className="notes">{notes[page]}</p>}
      <fieldset disabled={busy}>
        {panel === 'Edit grid' && result ? (
          <GridEditor
            generated={generated}
            table={choice}
            columns={result.columns}
            rows={result.rows}
            close={() => open('')}
            save={async (sql) => {
              await run(sql);
              open('');
              void perform(load, 'Grid saved');
            }}
          />
        ) : (
          panel && (
            <Sheet
              title={panel}
              close={() => {
                if (!busy) {
                  open('');
                  fail('');
                }
              }}
            >
              {error && <p role="alert">{error}</p>}
              {panel === 'Create table' || panel === 'Add column' ? (
                <Designer
                  table={panel === 'Add column' ? choice : ''}
                  apply={(sql) =>
                    void perform(async () => {
                      await run(sql);
                      open('');
                      update(await manage());
                      await load();
                    }, 'Schema updated')
                  }
                />
              ) : (
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    void perform(async () => {
                      if (panel === 'Insert row') {
                        const keys = Object.keys(fields);
                        await execute(
                          'insert into ' +
                            choice +
                            (keys.length
                              ? ' (' +
                                keys.map(id).join(',') +
                                ') values (' +
                                keys.map((k) => val(fields[k])).join(',') +
                                ')'
                              : ' default values'),
                        );
                      } else
                        await execute(
                          'update only ' +
                            choice +
                            ' set ' +
                            id(column) +
                            '=' +
                            (nullable ? 'NULL' : val(value)) +
                            where,
                        );
                      open('');
                    }, 'Row saved');
                  }}
                >
                  {panel === 'Insert row' ? (
                    <>
                      <p>Untouched fields use database defaults. Leave generated columns untouched.</p>
                      {result?.columns.slice(3).map((c) => (
                        <label key={c}>
                          {c}
                          <input
                            value={Object.hasOwn(fields, c) ? fields[c] : ''}
                            placeholder="Default"
                            onChange={(e) => setFields({ ...fields, [c]: e.target.value })}
                          />
                          {Object.hasOwn(fields, c) && (
                            <button
                              type="button"
                              onClick={() => {
                                const next = { ...fields };
                                delete next[c];
                                setFields(next);
                              }}
                            >
                              Use default
                            </button>
                          )}
                        </label>
                      ))}
                    </>
                  ) : (
                    <label>
                      {column}
                      <textarea
                        autoFocus
                        disabled={nullable}
                        value={value}
                        onChange={(e) => setValue(e.target.value)}
                      />
                    </label>
                  )}
                  {panel === 'Edit cell' && (
                    <label>
                      <input
                        type="checkbox"
                        checked={nullable}
                        onChange={(e) => setNullable(e.target.checked)}
                      />{' '}
                      Set to NULL
                    </label>
                  )}
                  <button className="primary">Save row</button>
                </form>
              )}
            </Sheet>
          )
        )}
        {page === 'diagram' && result && <Diagram rows={result.rows} />}
        {page === 'schema' && (
          <div className="line">
            <button className="primary" onClick={() => open('Create table')}>
              <Plus />
              Create table
            </button>
            {table && <button onClick={() => open('Add column')}>Add column</button>}
          </div>
        )}

        {storage && (
          <>
            <p>
              {status.ephemeral
                ? 'Restart without --ephemeral for persistent storage.'
                : 'Active database · ' +
                  status.workspace +
                  ' / ' +
                  status.branch +
                  ' · ' +
                  formatBytes(status.bytes)}
            </p>
            {!status.ephemeral && (
              <>
                {page === 'branches' && (
                  <BranchMap
                    status={status}
                    checkout={(n) => void perform(() => change('checkout', n))}
                  />
                )}
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    void perform(() =>
                      change(
                        page === 'branches' ? 'branch' : page === 'snapshots' ? 'snapshot' : 'create',
                        name,
                      ),
                    );
                  }}
                >
                  {page === 'branches' && (
                    <select
                      aria-label="Branch source"
                      value={snapshot}
                      onChange={(e) => setSnapshot(e.target.value)}
                    >
                      <option value="">Current · {status.branch}</option>
                      {status.snapshots.map((n) => (
                        <option key={n} value={n}>
                          Snapshot · {n}
                        </option>
                      ))}
                    </select>
                  )}
                  <input
                    aria-label="Name"
                    required
                    pattern="[a-z0-9_\-]{1,48}"
                    placeholder="Name"
                    title="Use 1–48 lowercase letters, numbers, underscores or hyphens"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                  />
                  <button className="primary">
                    {page === 'branches'
                      ? snapshot
                        ? 'Branch from snapshot'
                        : 'Branch from current'
                      : page === 'snapshots'
                        ? 'Save snapshot'
                        : 'New workspace'}
                  </button>
                </form>
                {collection.map((n) => (
                  <div className="item" key={n}>
                    <code>{n}</code>
                    {active === n ? (
                      <strong>Active</strong>
                    ) : (
                      <button
                        onClick={() =>
                          void perform(() =>
                            change(
                              page === 'branches'
                                ? 'checkout'
                                : page === 'snapshots'
                                  ? 'restore'
                                  : 'open',
                              n,
                            ),
                          )
                        }
                      >
                        {page === 'snapshots' ? 'Restore' : 'Open'}
                      </button>
                    )}
                  </div>
                ))}
                {!collection.length && <p>No {title?.toLowerCase()} yet.</p>}
              </>
            )}
          </>
        )}
        {browse && page !== 'transfer' && table && (
          <div className="sections">
            {['Data', 'Columns', 'Indexes', 'Constraints'].map((s) => (
              <button
                key={s}
                aria-pressed={section === s}
                onClick={() => {
                  if (section !== s) {
                    setResult(undefined);
                    selectSection(s);
                  }
                }}
              >
                {s}
              </button>
            ))}
          </div>
        )}
        {data && table && (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              setOffset(0);
              setSearch(filter);
            }}
          >
            <input
              className="find"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder="Find text in row JSON"
            />
            <button
              type="button"
              onClick={() => {
                setSearch('');
                setFilter('');
                setOffset(0);
              }}
            >
              Reset
            </button>
            <button className="primary">Find</button>
            <select aria-label="View" value={view} onChange={(e) => setView(e.target.value)}>
              <option>Table</option>
              <option>JSON</option>
              <option>List</option>
            </select>
          </form>
        )}
        {browse && (
          <div className="line">
            <select
              aria-label="Table"
              value={choice}
              onChange={(e) => {
                if (choice !== e.target.value) {
                  choose(e.target.value);
                  setOffset(0);
                  setSearch('');
                  setFilter('');
                  setResult(undefined);
                }
              }}
            >
              {tables.map((t) => (
                <option key={t.map(id).join('.')} value={t.map(id).join('.')}>
                  {t.join('.')}
                </option>
              ))}
            </select>
            {!tables.length && !busy && <a href="#/sql">Create a table in SQL editor</a>}
            {data && table && (
              <>
                <button
                  className="primary"
                  disabled={!result}
                  onClick={() =>
                    void perform(async () => {
                      const meta = await run(
                        'select attname from pg_attribute where attrelid=' +
                          val(choice) +
                          "::regclass and attnum>0 and not attisdropped and (attidentity<>'' or attgenerated<>'' or attname in (select a.attname from pg_index i join pg_attribute a on a.attrelid=i.indrelid and a.attnum=any(i.indkey) where i.indrelid=" +
                          val(choice) +
                          '::regclass and i.indisprimary))',
                      );
                      setGenerated(meta.rows.map((r) => r[0]!));
                      open('Edit grid');
                    })
                  }
                >
                  Edit grid
                </button>
                <button
                  onClick={() => {
                    setNullable(false);
                    setFields({});
                    open('Insert row');
                  }}
                >
                  Insert row
                </button>
                <button disabled={!offset} onClick={() => setOffset(offset - 100)}>
                  Previous
                </button>
                <span>Page {offset / 100 + 1}</span>
                <button disabled={!more} onClick={() => setOffset(offset + 100)}>
                  Next
                </button>
              </>
            )}
          </div>
        )}
        {page === 'transfer' && (
          <>
            <h2>Download table</h2>
            <p>Includes every row of the selected table.</p>
            <button
              disabled={!table}
              onClick={() =>
                void perform(async () => {
                  const r = await run("select coalesce(json_agg(t.*),'[]')::text from " + choice + ' t');
                  download(table![1] + '.json', r.rows[0][0]!);
                })
              }
            >
              Export JSON
            </button>
            <h2>Import file</h2>
            <p>
              JSON appends rows to the selected table. SQL runs against the active database. The request
              limit is 2 MiB.
            </p>
            <input
              aria-label="Import file"
              type="file"
              accept=".sql,.json"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (!file) return;
                e.target.value = '';
                if (confirm('Import ' + file.name + ' into the active database?'))
                  void perform(async () => {
                    const text = await file.text();
                    if (file.name.toLowerCase().endsWith('.sql')) {
                      await run(text);
                      update(await manage());
                      await load();
                    } else {
                      if (!table) throw Error('Select a table');
                      await insert(text);
                    }
                  }, 'Import completed');
              }}
            />
          </>
        )}
        {page === 'migrations' && (
          <>
            <p>
              Use SQL without transaction control. Applied scripts are recorded in
              public.pogdb_migrations.
            </p>
            <input
              aria-label="Migration name"
              placeholder="Migration name"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
            <CodeEditor height="180px" value={script} onChange={setScript} />
            <button
              className="primary"
              disabled={!name.trim() || !script.trim()}
              onClick={() => void perform(migrate, 'Migration applied')}
            >
              Apply migration
            </button>
            <h2>Applied migrations</h2>
            {result?.rows.map(([n, date, sql]) => (
              <details className="migration" key={n}>
                <summary>
                  {n} · {date}
                </summary>
                <pre>{sql}</pre>
                <CopyButton showLabel text={sql!} label="Copy SQL" />
              </details>
            ))}
            {result && !result.rows.length && <p>No migrations applied through Studio yet.</p>}
          </>
        )}
        {page === 'settings' && (
          <form
            className="ports"
            onSubmit={(e) => {
              e.preventDefault();
              void perform(
                async () => update(await manage('settings', { pg, ui })),
                'Saved. Restart pogdb to apply the new ports.',
              );
            }}
          >
            <label>
              PostgreSQL port{' '}
              <input
                type="number"
                min="1"
                max="65535"
                value={pg}
                onChange={(e) => setPg(Number(e.target.value))}
              />
            </label>
            <label>
              Studio port{' '}
              <input
                type="number"
                min="1"
                max="65535"
                value={ui}
                onChange={(e) => setUi(Number(e.target.value))}
              />
            </label>
            {pg === ui && <p role="alert">Use different ports for PostgreSQL and Studio.</p>}
            <div className="line">
              <button disabled={pg === ui || (pg === status.pg && ui === status.ui)} className="primary">
                Save for next launch
              </button>
              <button
                type="button"
                onClick={() => {
                  setPg(status.pg);
                  setUi(status.ui);
                }}
              >
                Discard changes
              </button>
            </div>
          </form>
        )}
        {data && table && <p>Select a cell to edit it. Save the row to apply changes.</p>}
        {data && result && view !== 'Table' && (
          <div>
            {result.rows.map((r, i) => (
              <pre key={i}>
                {view === 'JSON'
                  ? stringify(parse(r[2]!), null, 2)
                  : result.columns
                      .slice(3)
                      .map((c, j) => c + '   ' + (r[j + 3] ?? 'NULL'))
                      .join('\n')}
              </pre>
            ))}
          </div>
        )}
        {page === 'extensions' && result && (
          <ExtensionList
            rows={result.rows}
            change={(name, installed) => {
              const command = installed ? 'DROP EXTENSION ' : 'CREATE EXTENSION ';
              const extra = !installed && name === 'earthdistance' ? ' CASCADE' : '';
              const sql = command + id(name) + extra;
              if (
                confirm(
                  sql +
                    ' in ' +
                    status.workspace +
                    ' / ' +
                    status.branch +
                    '?' +
                    (extra ? ' This also installs cube if needed.' : ''),
                )
              )
                void perform(() => execute(sql), name + (installed ? ' removed' : ' installed'));
            }}
          />
        )}
        {page === 'logs' && (
          <input
            type="search"
            placeholder="Filter events or client ID"
            value={term}
            onChange={(e) => setTerm(e.target.value)}
          />
        )}
        {page === 'doctor' && result && (
          <>
            <CopyButton
              showLabel
              label="Copy diagnostics"
              text={result.rows.map((r) => r.join(': ')).join('\n')}
            />
            {result.rows.map(([k, v]) => (
              <div key={k} className="diagnostic">
                <strong>{k}</strong>
                <code>{v}</code>
              </div>
            ))}
          </>
        )}
        {result &&
          !['extensions', 'diagram', 'doctor', 'migrations'].includes(page) &&
          (!data || view === 'Table') && (
            <div className="gridscroll">
              <table>
                <thead>
                  <tr>
                    {result.columns.slice(data ? 3 : 0).map((c, i) => (
                      <th key={i}>{c}</th>
                    ))}
                    {data && <th>Actions</th>}
                  </tr>
                </thead>
                <tbody>
                  {visibleRows.map((row, i) => (
                    <tr key={i}>
                      {row.slice(data ? 3 : 0).map((v, j) => (
                        <td key={j} title={v ?? undefined}>
                          {data ? (
                            <button className="cell" onClick={() => void perform(() => edit(i, j + 3))}>
                              {v ?? <i>NULL</i>}
                            </button>
                          ) : (
                            (v ?? '—')
                          )}
                        </td>
                      ))}
                      {data && (
                        <td>
                          <button onClick={() => void perform(() => edit(i, -1))}>Delete</button>
                        </td>
                      )}
                    </tr>
                  ))}
                </tbody>
              </table>
              {!visibleRows.length && (
                <p className="blank">{term || search ? 'No matching rows.' : 'No rows.'}</p>
              )}
            </div>
          )}
      </fieldset>
    </section>
  );
}

function ExtensionList({
  rows,
  change,
}: {
  rows: Grid['rows'];
  change: (name: string, installed: boolean) => void;
}) {
  const [term, filter] = useState('');
  const [tab, select] = useState('All');
  const shown = rows.filter(
    (row) =>
      row.join(' ').toLowerCase().includes(term.toLowerCase()) &&
      (tab === 'All' || (tab === 'Installed') === Boolean(row[2])),
  );
  const count = rows.filter((row) => row[2]).length;
  return (
    <div className="ext-list">
      <div className="ext-filter">
        <div className="sections">
          {['All', 'Installed', 'Available'].map((label, i) => (
            <button key={label} aria-pressed={tab === label} onClick={() => select(label)}>
              {label} {[rows.length, count, rows.length - count][i]}
            </button>
          ))}
        </div>
        <label>
          <Search />
          <input
            type="search"
            placeholder="Search extensions"
            aria-label="Search extensions"
            value={term}
            onChange={(e) => filter(e.target.value)}
          />
        </label>
      </div>
      {shown.map(([name, version, installed, description]) => (
        <div className="ext-entry" key={name}>
          <div>
            <strong>{name}</strong> <small>v{installed || version}</small>
            {installed && (
              <span>
                <Check />
                Installed
              </span>
            )}
            <p>{description}</p>
          </div>
          {name === 'plpgsql' ? (
            <small>Built in</small>
          ) : (
            <button
              onClick={() => change(name!, !!installed)}
              aria-label={(installed ? 'Remove ' : 'Install ') + name}
            >
              {!installed && <Download />}
              {installed ? 'Remove' : 'Install'}
            </button>
          )}
        </div>
      ))}
      {!shown.length && <p>No matching extensions. Try another name or filter.</p>}
    </div>
  );
}
