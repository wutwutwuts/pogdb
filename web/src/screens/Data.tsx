import { useEffect, useMemo, useState, type FormEvent } from 'react';
import {
  Download,
  Info,
  Key,
  Plus,
  Search,
  Table2,
  Trash,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import {
  cx,
  downloadText,
  formatBytes,
  formatCell,
  formatNumber,
  randomId,
} from '../lib/format';
import { tableCsv } from '../lib/ddl';
import type { ColumnDef, TableDef, Workspace } from '../lib/types';
import { DataTable } from '../components/DataTable';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  Field,
  IconButton,
  Input,
  Modal,
  PageHeader,
  StatusDot,
} from '../components/ui';

type Row = Record<string, unknown>;

const tableKey = (table: TableDef) => `${table.schema}.${table.name}`;

function isTextType(type: string): boolean {
  return /text|char|citext|name/i.test(type);
}

function isNumericType(type: string): boolean {
  return /^(int|int2|int4|int8|smallint|integer|bigint|serial|bigserial)$/i.test(type);
}

function isFloatType(type: string): boolean {
  return /^(numeric|decimal|float|float4|float8|real|double)/i.test(type);
}

function isBoolType(type: string): boolean {
  return /^(bool|boolean)$/i.test(type);
}

function isJsonType(type: string): boolean {
  return /^(json|jsonb)$/i.test(type);
}

/** Parse a text field into the value stored for a column type. */
function parseCell(col: ColumnDef, raw: string, allowBlankUuid: boolean): { value?: unknown; error?: string } {
  const trimmed = raw.trim();
  const type = col.type.toLowerCase();

  if (trimmed.toUpperCase() === 'NULL') {
    return col.nullable ? { value: null } : { error: `${col.name} is NOT NULL. Enter a value.` };
  }
  if (trimmed === '' && allowBlankUuid && /uuid/i.test(type)) {
    return { value: randomId() };
  }
  if (trimmed === '' && !isTextType(type)) {
    return col.nullable ? { value: null } : { error: `${col.name} is NOT NULL. Enter a value.` };
  }
  if (isNumericType(type)) {
    if (!/^-?\d+$/.test(trimmed)) return { error: `Enter a whole number for ${col.type}.` };
    const num = Number(trimmed);
    if (!Number.isSafeInteger(num)) return { error: 'The number is outside the safe range.' };
    return { value: num };
  }
  if (isFloatType(type)) {
    const num = Number(trimmed);
    return Number.isFinite(num) ? { value: num } : { error: `Enter a number for ${col.type}.` };
  }
  if (isBoolType(type)) {
    const lowered = trimmed.toLowerCase();
    if (['true', 't', '1', 'yes'].includes(lowered)) return { value: true };
    if (['false', 'f', '0', 'no'].includes(lowered)) return { value: false };
    return { error: 'Enter true or false.' };
  }
  if (isJsonType(type)) {
    try {
      return { value: JSON.parse(raw) };
    } catch {
      return { error: 'Enter valid JSON, for example {"amount": 4900}.' };
    }
  }
  if (/uuid/i.test(type)) {
    if (!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(trimmed)) {
      return { error: 'Enter a UUID like 0f8fad5b-d9cb-469f-a165-70867728950e.' };
    }
    return { value: trimmed.toLowerCase() };
  }
  if (/timestamp|date/i.test(type)) {
    if (Number.isNaN(new Date(trimmed).getTime())) {
      return { error: 'Enter an ISO date such as 2026-12-21 or 2026-12-21T09:30:00Z.' };
    }
    return { value: trimmed };
  }
  return { value: raw };
}

function displayInput(value: unknown): string {
  if (value === null || value === undefined) return '';
  if (typeof value === 'object') return JSON.stringify(value, null, 2);
  return String(value);
}

function defaultDraftValue(col: ColumnDef, table: TableDef): string {
  const type = col.type.toLowerCase();
  const def = col.default?.trim();
  if (def) {
    if (/nextval\(/i.test(def)) {
      const nums = table.rows
        .map((row) => row[col.name])
        .filter((value): value is number => typeof value === 'number');
      return String((nums.length > 0 ? Math.max(...nums) : 1000) + 1);
    }
    if (/gen_random_uuid|uuid_generate/i.test(def)) return randomId();
    if (/now\(\)|current_timestamp/i.test(def)) return new Date().toISOString();
    const uncast = def.replace(/::[a-z0-9_ ]+$/i, '').trim();
    if (/^'.*'$/.test(uncast)) {
      const inner = uncast.slice(1, -1).replaceAll("''", "'");
      if (isJsonType(type) || inner === '{}' || inner === '[]') return inner;
      return inner;
    }
    if (uncast === 'true' || uncast === 'false') return uncast;
  }
  if (/uuid/i.test(type)) return randomId();
  if (isBoolType(type)) return 'false';
  if (/timestamp/i.test(type)) return new Date().toISOString();
  return '';
}

export function DataScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <DataBrowser key={currentWorkspace.name} ws={currentWorkspace} />;
}

function DataBrowser({ ws }: { ws: Workspace }) {
  const { params, navigate } = useStudio();
  const [listFilter, setListFilter] = useState('');

  const selected =
    ws.tables.find((t) => t.schema === params.schema && t.name === params.table) ??
    ws.tables[0] ??
    null;

  const tables = useMemo(() => {
    const q = listFilter.trim().toLowerCase();
    if (!q) return ws.tables;
    return ws.tables.filter((t) => t.name.toLowerCase().includes(q));
  }, [listFilter, ws.tables]);

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="Data"
        description={`Browse and edit rows in ${ws.name}. Edits stay in a local draft until you save, so a mistyped value never reaches the table by accident.`}
      />

      {ws.tables.length === 0 ? (
        <div className="flex flex-col items-center justify-center rounded-panel border border-line bg-surface px-6 py-12 text-center">
          <div className="flex size-10 items-center justify-center rounded-ctl bg-sunk text-ink-2">
            <Table2 className="size-5" aria-hidden />
          </div>
          <h2 className="mt-4 text-md font-semibold text-ink text-balance">No tables to browse</h2>
          <p className="mt-1.5 max-w-[46ch] text-sm text-ink-2 text-pretty">
            Create a table in the SQL editor or apply a migration, then come back here to add and
            edit rows.
          </p>
          <Button
            className="mt-5"
            variant="primary"
            onClick={() => navigate('sql')}
            icon={<Table2 aria-hidden />}
          >
            Open SQL editor
          </Button>
        </div>
      ) : (
        <div className="grid gap-5 lg:grid-cols-[240px_minmax(0,1fr)]">
          <aside className="min-w-0">
            <section className="overflow-hidden rounded-panel border border-line bg-surface">
              <div className="border-b border-line p-2.5">
                <div className="relative">
                  <Search
                    className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-ink-3"
                    aria-hidden
                  />
                  <input
                    value={listFilter}
                    onChange={(event) => setListFilter(event.target.value)}
                    placeholder="Filter tables"
                    aria-label="Filter tables"
                    className="h-9 w-full rounded-ctl border border-line bg-paper pr-2.5 pl-8 text-base text-ink placeholder:text-ink-3 md:text-xs"
                  />
                </div>
              </div>
              <ul className="flex max-h-[540px] flex-col gap-0.5 overflow-y-auto p-1.5">
                {tables.map((table) => {
                  const active = selected ? tableKey(table) === tableKey(selected) : false;
                  return (
                    <li key={tableKey(table)}>
                      <button
                        type="button"
                        aria-current={active ? 'true' : undefined}
                        onClick={() => navigate('data', { schema: table.schema, table: table.name })}
                        className={cx(
                          'flex w-full items-center gap-2 rounded-ctl px-2.5 py-2 text-left transition-colors duration-150 ease-out-soft',
                          active ? 'bg-accent-soft' : 'hover:bg-sunk',
                        )}
                      >
                        <Table2
                          className={cx('size-3.5 shrink-0', active ? 'text-accent-strong' : 'text-ink-3')}
                          aria-hidden
                        />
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
                  <li className="px-2.5 py-4 text-sm text-ink-2">No table matches "{listFilter.trim()}".</li>
                ) : null}
              </ul>
            </section>
          </aside>

          <div className="min-w-0">
            {selected ? <DataGrid key={tableKey(selected)} ws={ws} table={selected} /> : null}
          </div>
        </div>
      )}
    </>
  );
}

interface EditingCell {
  row: number;
  col: string;
  draft: string;
  wasNull: boolean;
  error?: string;
}

function DataGrid({ ws, table }: { ws: Workspace; table: TableDef }) {
  const { replaceTableRows, confirm, toast, navigate } = useStudio();
  const [draft, setDraft] = useState<Row[] | null>(null);
  const [filter, setFilter] = useState('');
  const [editing, setEditing] = useState<EditingCell | null>(null);
  const [addOpen, setAddOpen] = useState(false);
  const [addValues, setAddValues] = useState<Record<string, string>>({});
  const [addErrors, setAddErrors] = useState<Record<string, string>>({});

  const rows = draft ?? table.rows;
  const dirty = draft !== null;

  const visible = useMemo(() => {
    const q = filter.trim().toLowerCase();
    const indexed = rows.map((row, i) => ({ row, i }));
    if (!q) return indexed;
    return indexed.filter(({ row }) =>
      table.columns.some((col) => formatCell(row[col.name]).toLowerCase().includes(q)),
    );
  }, [filter, rows, table.columns]);

  useEffect(() => {
    if (!editing) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setEditing(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [editing]);

  const setRows = (next: Row[]) => setDraft(next);

  const startEdit = (rowIndex: number, col: ColumnDef) => {
    const value = rows[rowIndex]?.[col.name];
    setEditing({
      row: rowIndex,
      col: col.name,
      draft: value === null || value === undefined ? '' : displayInput(value),
      wasNull: value === null || value === undefined,
    });
  };

  const commitEdit = () => {
    if (!editing) return;
    const col = table.columns.find((c) => c.name === editing.col);
    if (!col) {
      setEditing(null);
      return;
    }
    const raw = editing.draft === '' && editing.wasNull ? 'NULL' : editing.draft;
    const parsed = parseCell(col, raw, false);
    if (parsed.error) {
      setEditing({ ...editing, error: parsed.error });
      return;
    }
    const current = rows[editing.row];
    if (!current) {
      setEditing(null);
      return;
    }
    const unchanged =
      formatCell(current[col.name]) === formatCell(parsed.value) &&
      (current[col.name] === null) === (parsed.value === null);
    if (!unchanged) {
      setRows(rows.map((row, i) => (i === editing.row ? { ...row, [col.name]: parsed.value } : row)));
    }
    setEditing(null);
  };

  const deleteRow = (rowIndex: number) => {
    setEditing(null);
    const next = rows.filter((_, i) => i !== rowIndex);
    setRows(next);
  };

  const discard = () => {
    confirm({
      title: 'Discard unsaved changes?',
      body: `The ${draft?.length ?? 0} rows in the draft are thrown away and the table reloads from its stored state.`,
      confirmLabel: 'Discard changes',
      onConfirm: () => {
        setDraft(null);
        setEditing(null);
      },
    });
  };

  const save = () => {
    if (!draft) return;
    replaceTableRows(ws.name, table.schema, table.name, draft);
    setDraft(null);
    setEditing(null);
    toast(`Saved ${draft.length} ${draft.length === 1 ? 'row' : 'rows'} to ${table.schema}.${table.name}`);
  };

  const exportCsv = () => {
    downloadText(`${table.name}.csv`, tableCsv({ ...table, rows }), 'text/csv');
    toast(`Exported ${table.name}.csv with ${rows.length} rows`);
  };

  const openAdd = () => {
    const initial: Record<string, string> = {};
    for (const col of table.columns) initial[col.name] = defaultDraftValue(col, table);
    setAddValues(initial);
    setAddErrors({});
    setAddOpen(true);
  };

  const submitAdd = (event: FormEvent) => {
    event.preventDefault();
    const errors: Record<string, string> = {};
    const next: Row = {};
    for (const col of table.columns) {
      const parsed = parseCell(col, addValues[col.name] ?? '', true);
      if (parsed.error) errors[col.name] = parsed.error;
      else next[col.name] = parsed.value;
    }
    if (Object.keys(errors).length > 0) {
      setAddErrors(errors);
      return;
    }
    setRows([...rows, next]);
    setAddOpen(false);
    setEditing(null);
    toast('Row added to the draft. Save changes to write it.', 'info');
  };

  const columns = [
    ...table.columns.map((col) => ({
      key: col.name,
      header: (
        <span className="flex flex-col gap-0.5">
          <span className="flex items-center gap-1 font-mono text-xs font-medium tracking-normal text-ink normal-case">
            {col.primaryKey ? <Key className="size-3 text-accent-strong" aria-hidden /> : null}
            {col.name}
          </span>
          <span className="font-mono text-2xs font-normal tracking-normal text-ink-3 normal-case">
            {col.type}
            {col.nullable ? '' : ' / not null'}
          </span>
        </span>
      ),
      render: (item: { row: Row; i: number }) => {
        const isEditing = editing && editing.row === item.i && editing.col === col.name;
        if (isEditing && editing) {
          return (
            <span className="flex min-w-[140px] flex-col gap-1">
              <input
                autoFocus
                value={editing.draft}
                aria-label={`Edit ${col.name}`}
                aria-invalid={Boolean(editing.error)}
                spellCheck={false}
                placeholder={editing.wasNull ? 'NULL' : ''}
                onChange={(event) =>
                  setEditing({ ...editing, draft: event.target.value, error: undefined })
                }
                onKeyDown={(event) => {
                  if (event.key === 'Enter') {
                    event.preventDefault();
                    commitEdit();
                  }
                }}
                onBlur={() => commitEdit()}
                className={cx(
                  'h-8 w-full min-w-[120px] rounded-ctl border bg-surface px-1.5 font-mono text-xs text-ink',
                  editing.error ? 'border-accent' : 'border-line',
                )}
              />
              {editing.error ? (
                <span role="alert" className="text-2xs text-accent-strong">
                  {editing.error}
                </span>
              ) : (
                <span className="text-2xs text-ink-3">Enter to apply / NULL for null</span>
              )}
            </span>
          );
        }
        const value = item.row[col.name];
        return (
          <button
            type="button"
            onClick={() => startEdit(item.i, col)}
            title="Click to edit this cell"
            className="-mx-1.5 flex h-8 w-full min-w-[80px] max-w-[280px] items-center rounded-ctl px-1.5 text-left transition-colors duration-150 ease-out-soft hover:bg-sunk"
          >
            {value === null || value === undefined ? (
              <span className="font-mono text-2xs text-ink-3">NULL</span>
            ) : typeof value === 'boolean' ? (
              <Badge tone="neutral" className="font-mono">
                {value ? 'true' : 'false'}
              </Badge>
            ) : (
              <span className="block truncate font-mono text-xs text-ink" title={formatCell(value)}>
                {formatCell(value)}
              </span>
            )}
          </button>
        );
      },
    })),
    {
      key: '__actions',
      header: <span className="sr-only">Row actions</span>,
      align: 'right' as const,
      headClassName: 'w-12',
      render: (item: { row: Row; i: number }) => (
        <IconButton
          label={`Delete row ${item.i + 1} from the draft`}
          tone="danger"
          onClick={() => deleteRow(item.i)}
        >
          <Trash />
        </IconButton>
      ),
    },
  ];

  return (
    <div className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-col gap-3 xl:flex-row xl:items-end xl:justify-between">
        <div className="min-w-0">
          <h2 className="font-mono text-md font-semibold tracking-[-0.01em] break-all text-ink">
            {table.schema}.{table.name}
          </h2>
          <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-ink-3">
            <Badge tone="neutral">{table.kind === 'view' ? 'View' : 'Table'}</Badge>
            <span>{table.columns.length} columns</span>
            <span>
              {dirty ? `${formatNumber(rows.length)} rows in draft` : `${formatNumber(table.rowCount)} rows`}
            </span>
            <span>{formatBytes(table.sizeBytes)}</span>
            <button
              type="button"
              onClick={() => navigate('schema')}
              className="rounded-ctl text-ink-2 underline decoration-line-2 underline-offset-2 transition-colors duration-150 ease-out-soft hover:text-ink hover:decoration-ink-3"
            >
              View schema
            </button>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative w-full sm:w-52">
            <Search
              className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-ink-3"
              aria-hidden
            />
            <input
              value={filter}
              onChange={(event) => setFilter(event.target.value)}
              placeholder="Filter rows on this page"
              aria-label="Filter rows on this page"
              className="h-9 w-full rounded-ctl border border-line bg-surface pr-2.5 pl-8 text-base text-ink placeholder:text-ink-3 md:text-xs"
            />
          </div>
          <Button icon={<Download aria-hidden />} onClick={exportCsv} disabled={rows.length === 0}>
            Export CSV
          </Button>
          <Button
            variant={dirty ? 'secondary' : 'primary'}
            icon={<Plus aria-hidden />}
            onClick={openAdd}
          >
            Add row
          </Button>
        </div>
      </div>

      {dirty ? (
        <div className="flex flex-wrap items-center gap-2 rounded-ctl bg-warn-soft px-3.5 py-2.5 text-sm text-warn">
          <Info className="size-4 shrink-0" aria-hidden />
          <span className="min-w-0 flex-1 text-pretty">
            Unsaved draft. The table still holds its stored rows until you save.
          </span>
          <Button size="sm" variant="ghost" onClick={discard} className="text-warn hover:bg-warn-soft hover:text-warn">
            Discard
          </Button>
          <Button size="sm" variant="primary" onClick={save}>
            Save changes
          </Button>
        </div>
      ) : null}

      <p className="text-xs text-ink-3 text-pretty">
        Click a cell to edit it. Enter applies the value, Escape cancels. Type NULL to store a null
        value in a nullable column.
      </p>

      <DataTable
        columns={columns}
        rows={visible}
        getRowKey={(item) => String(item.i)}
        minWidth="min-w-[760px]"
        maxHeight="calc(100dvh - 350px)"
        footer={
          <>
            <span>
              Showing {formatNumber(visible.length)} of {formatNumber(rows.length)} draft rows
              {filter.trim() ? ' (filtered)' : ''}
            </span>
            <span className="flex items-center gap-1.5">
              <StatusDot tone={dirty ? 'warn' : 'ok'} />
              {dirty ? 'Draft not saved' : 'In sync with the table'}
            </span>
          </>
        }
      />

      {visible.length === 0 ? (
        <p className="rounded-panel border border-line bg-surface px-4 py-6 text-center text-sm text-ink-2">
          No row on this page contains "{filter.trim()}". Clear the filter to see all {rows.length}{' '}
          rows.
        </p>
      ) : null}

      <Modal
        open={addOpen}
        onClose={() => setAddOpen(false)}
        title={`Add a row to ${table.schema}.${table.name}`}
        description="The row joins the draft first. It is written to the table when you save changes."
        width="sm:max-w-2xl"
        footer={
          <>
            <Button variant="ghost" onClick={() => setAddOpen(false)}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" form="add-row-form">
              Add row to draft
            </Button>
          </>
        }
      >
        <form id="add-row-form" className="grid gap-4 sm:grid-cols-2" onSubmit={submitAdd} noValidate>
          {table.columns.map((col) => (
            <Field
              key={col.name}
              label={col.name}
              htmlFor={`add-${col.name}`}
              error={addErrors[col.name]}
              hint={`${col.type}${col.nullable ? ' / nullable' : ' / not null'}${
                col.default ? ` / default ${col.default}` : ''
              }`}
            >
              <Input
                id={`add-${col.name}`}
                value={addValues[col.name] ?? ''}
                spellCheck={false}
                placeholder={col.nullable && !col.default ? 'NULL' : ''}
                aria-invalid={Boolean(addErrors[col.name])}
                className="font-mono text-xs"
                onChange={(event) =>
                  setAddValues((prev) => ({ ...prev, [col.name]: event.target.value }))
                }
              />
            </Field>
          ))}
        </form>
      </Modal>
    </div>
  );
}
