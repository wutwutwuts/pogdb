import { useMemo, useRef, useState, type DragEvent } from 'react';
import {
  CircleX,
  Download,
  FileCode,
  Info,
  SquareTerminal,
  Upload,
  X,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx, downloadText, formatBytes, formatNumber } from '../lib/format';
import { countStatements, dumpWorkspaceSql, workspaceTotals } from '../lib/ddl';
import type { Workspace } from '../lib/types';
import { CodeEditor } from '../components/CodeEditor';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  Callout,
  CopyButton,
  IconButton,
  PageHeader,
  Panel,
  Select,
} from '../components/ui';

const MAX_IMPORT_BYTES = 32 * 1024 * 1024;

interface PickedFile {
  name: string;
  size: number;
  text: string;
  statements: number;
}

function delay(ms: number) {
  return new Promise<void>((resolve) => setTimeout(resolve, ms));
}

export function TransferScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <TransferView key={currentWorkspace.name} ws={currentWorkspace} />;
}

function TransferView({ ws }: { ws: Workspace }) {
  const { toast } = useStudio();
  const [includeSchema, setIncludeSchema] = useState(true);
  const [includeData, setIncludeData] = useState(true);
  const [dropFirst, setDropFirst] = useState(false);

  const [importMode, setImportMode] = useState('transaction');
  const [picked, setPicked] = useState<PickedFile | null>(null);
  const [importError, setImportError] = useState('');
  const [dragging, setDragging] = useState(false);
  const [busy, setBusy] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  const totals = useMemo(() => workspaceTotals(ws), [ws]);
  const nothingSelected = !includeSchema && !includeData;
  const dump = useMemo(
    () =>
      nothingSelected
        ? `-- pogdb dump of ${ws.name}\n-- Nothing selected. Turn on schema, row data or both.\n`
        : dumpWorkspaceSql(ws, {
            includeSchema,
            includeData,
            dropFirst,
            branch: ws.currentBranch,
          }),
    [dropFirst, includeData, includeSchema, nothingSelected, ws],
  );

  const downloadDump = () => {
    downloadText(`${ws.name}.sql`, dump, 'application/sql');
    toast(`Exported ${ws.name}.sql (${formatBytes(new Blob([dump]).size)})`);
  };

  const readFile = async (file: File) => {
    setImportError('');
    if (file.size > MAX_IMPORT_BYTES) {
      setPicked(null);
      setImportError(
        `${file.name} is ${formatBytes(file.size)}. Imports are limited to 32 MB per file. Split the dump and load it in parts.`,
      );
      return;
    }
    if (!/\.(sql|txt)$/i.test(file.name)) {
      setPicked(null);
      setImportError(`${file.name} is not a .sql file. Pick a plain SQL dump or a .sql.gz that you unpack first.`);
      return;
    }
    let text: string;
    try {
      text = await file.text();
    } catch {
      setPicked(null);
      setImportError(`The browser could not read ${file.name}. Check the file permissions and try again.`);
      return;
    }
    if (!text.trim()) {
      setPicked(null);
      setImportError(`${file.name} is empty. Pick a dump that contains SQL statements.`);
      return;
    }
    const statements = countStatements(text);
    if (statements === 0) {
      setPicked(null);
      setImportError(`No SQL statement was found in ${file.name}. Each statement needs to end with a semicolon.`);
      return;
    }
    setPicked({ name: file.name, size: file.size, text, statements });
  };

  const onDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragging(false);
    const file = event.dataTransfer.files?.[0];
    if (file) void readFile(file);
  };

  const runImport = async () => {
    if (!picked || busy) return;
    setBusy(true);
    setImportError('');
    await delay(650);
    setBusy(false);
    toast(
      `Parsed ${formatNumber(picked.statements)} statements in ${picked.name} for ${ws.name}. Preview mode does not execute them.`,
      'info',
    );
  };

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="Import and export"
        description={`Move data in and out of ${ws.name} as plain SQL. Dumps come out in the same shape pogdb load reads, and imports run on the active branch, ${ws.currentBranch}.`}
      />

      <div className="grid gap-5 xl:grid-cols-2">
        <Panel
          title={`Export ${ws.name}`}
          description="One transaction, tables in schema order, batched INSERT statements. Restore it with pogdb load or the import panel."
          actions={
            <>
              <CopyButton
                text={dump}
                label="Copy dump SQL"
                showLabel
                onCopied={(ok) =>
                  toast(ok ? 'Dump SQL copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                }
              />
              <Button
                variant="primary"
                size="sm"
                icon={<Download aria-hidden />}
                disabled={nothingSelected}
                onClick={downloadDump}
              >
                Download .sql
              </Button>
            </>
          }
        >
          <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-ink-3">
              <Badge tone="neutral">{totals.tables} tables</Badge>
              <span>{formatNumber(totals.rows)} rows on the active branch</span>
              <span>branch {ws.currentBranch}</span>
              <span>PGlite bundle {ws.tables.length > 0 ? 'ready' : 'empty workspace'}</span>
            </div>

            <fieldset className="flex flex-col gap-2">
              <legend className="mb-1.5 text-xs font-medium text-ink-2">Include in the dump</legend>
              <CheckRow
                checked={includeSchema}
                onChange={setIncludeSchema}
                label="Schema"
                hint="CREATE TABLE, constraints and indexes, with DROP TABLE IF EXISTS when that option is on."
              />
              <CheckRow
                checked={includeData}
                onChange={setIncludeData}
                label="Row data"
                hint="One INSERT per row, values quoted as Postgres literals."
              />
              <CheckRow
                checked={dropFirst}
                onChange={setDropFirst}
                label="Drop existing tables first"
                hint="Adds DROP TABLE IF EXISTS ... CASCADE before the schema, in reverse dependency order."
              />
            </fieldset>

            {nothingSelected ? (
              <Callout tone="warn" icon={<Info aria-hidden />}>
                Nothing is selected, so the dump would contain no statements. Turn on schema, row data
                or both to export.
              </Callout>
            ) : (
              <CodeEditor
                value={dump}
                readOnly
                height="220px"
                ariaLabel={`SQL dump preview for ${ws.name}`}
              />
            )}
            <p className="text-xs text-ink-3 text-pretty">
              Large tables are batched to keep each INSERT well under the wire message limit. The dump
              carries a header with workspace name, branch and capture time.
            </p>
          </div>
        </Panel>

        <Panel
          title={`Import into ${ws.name}`}
          description="Load a .sql dump exported from another pogdb workspace or produced by pg_dump --inserts. Files up to 32 MB."
        >
          <div className="flex flex-col gap-4">
            <div
              onDragOver={(event) => {
                event.preventDefault();
                setDragging(true);
              }}
              onDragLeave={() => setDragging(false)}
              onDrop={onDrop}
              className={cx(
                'flex flex-col items-center justify-center gap-2 rounded-panel border-2 border-dashed px-4 py-7 text-center transition-colors duration-200 ease-out-soft',
                dragging ? 'border-accent bg-accent-soft' : 'border-line bg-paper',
              )}
            >
              <span className="flex size-10 items-center justify-center rounded-ctl bg-surface text-ink-2">
                <Upload className="size-5" aria-hidden />
              </span>
              <p className="text-sm font-medium text-ink">Drop a .sql file here</p>
              <p className="max-w-[42ch] text-xs text-ink-3 text-pretty">
                Or choose one from disk. Nothing is sent anywhere until you press Run import.
              </p>
              <input
                ref={inputRef}
                type="file"
                accept=".sql,.txt,text/plain"
                className="sr-only"
                onChange={(event) => {
                  const file = event.target.files?.[0];
                  if (file) void readFile(file);
                  event.target.value = '';
                }}
              />
              <Button
                size="sm"
                icon={<FileCode aria-hidden />}
                onClick={() => inputRef.current?.click()}
              >
                Choose .sql file
              </Button>
            </div>

            {importError ? (
              <div
                role="alert"
                className="flex items-start gap-2.5 rounded-ctl bg-accent-soft px-3.5 py-2.5 text-sm text-accent-strong"
              >
                <CircleX className="mt-0.5 size-4 shrink-0" aria-hidden />
                <span className="min-w-0 text-pretty">{importError}</span>
              </div>
            ) : null}

            {picked ? (
              <div className="flex items-start justify-between gap-3 rounded-ctl border border-line bg-surface px-3.5 py-3">
                <div className="flex min-w-0 items-start gap-2.5">
                  <FileCode className="mt-0.5 size-4 shrink-0 text-accent-strong" aria-hidden />
                  <div className="min-w-0">
                    <p className="truncate font-mono text-xs font-medium text-ink">{picked.name}</p>
                    <p className="mt-0.5 text-xs text-ink-3">
                      {formatBytes(picked.size)} / {formatNumber(picked.statements)} statements /{' '}
                      {formatNumber(picked.text.split('\n').length)} lines
                    </p>
                  </div>
                </div>
                <IconButton
                  label="Remove picked file"
                  onClick={() => {
                    setPicked(null);
                    setImportError('');
                  }}
                >
                  <X />
                </IconButton>
              </div>
            ) : null}

            <div className="flex flex-col gap-1.5">
              <label htmlFor="import-mode" className="text-xs font-medium text-ink-2">
                How to run the statements
              </label>
              <Select
                id="import-mode"
                value={importMode}
                onChange={(event) => setImportMode(event.target.value)}
              >
                <option value="transaction">Single transaction (rolls back on the first error)</option>
                <option value="as-is">As written, one batch per statement</option>
              </Select>
              <p className="text-xs text-ink-3 text-pretty">
                {importMode === 'transaction'
                  ? 'The import is wrapped in BEGIN and COMMIT unless the file already opens a transaction. A failure leaves the workspace unchanged.'
                  : 'Each statement commits on its own. A failure part-way leaves earlier statements applied, so export a snapshot first.'}
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="primary"
                icon={<Upload aria-hidden />}
                loading={busy}
                disabled={!picked}
                onClick={() => void runImport()}
              >
                {busy ? 'Parsing import' : 'Run import'}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setPicked(null);
                  setImportError('');
                  setImportMode('transaction');
                }}
                disabled={!picked && !importError}
              >
                Clear selection
              </Button>
            </div>
          </div>
        </Panel>
      </div>

      <Panel
        title="Same operation from a terminal"
        description="pogdb dump and pogdb load use the internal client, so they work even when the wire ports are busy."
      >
        <div className="grid gap-2.5 md:grid-cols-2">
          <CommandLine
            command={`pogdb dump ${ws.name} ${ws.name}.sql`}
            onCopied={(ok) =>
              toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
            }
          />
          <CommandLine
            command={`pogdb load ${ws.name} ${ws.name}.sql`}
            onCopied={(ok) =>
              toast(ok ? 'Command copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
            }
          />
        </div>
        <p className="mt-3 flex items-start gap-2 text-xs text-ink-3 text-pretty">
          <SquareTerminal className="mt-0.5 size-3.5 shrink-0" aria-hidden />
          Snapshots pair well with imports: capture one before loading a large file, then restore it
          from the Snapshots screen if the result is not what you expected.
        </p>
      </Panel>
    </>
  );
}

function CheckRow({
  checked,
  onChange,
  label,
  hint,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  hint: string;
}) {
  return (
    <label className="flex cursor-pointer items-start gap-2.5 rounded-ctl border border-line px-3 py-2.5 transition-colors duration-150 ease-out-soft hover:bg-sunk/50">
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
        className="mt-0.5 size-4 shrink-0 accent-accent"
      />
      <span className="min-w-0">
        <span className="block text-sm font-medium text-ink">{label}</span>
        <span className="block text-xs text-ink-3 text-pretty">{hint}</span>
      </span>
    </label>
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
