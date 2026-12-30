import { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertCircle,
  ArrowDown,
  ArrowUp,
  Check,
  ChevronLeft,
  ChevronRight,
  Clock3,
  Copy,
  Download,
  Play,
  Search,
  Square,
  SquareTerminal,
  X,
} from 'lucide-react';
import { CodeEditor } from './components/CodeEditor';
import { copyText } from './components/ui';
import './query.css';

type Cell = string | null;
type Result = { command: string; columns: string[]; rows: Cell[][]; total: number };
type Reply = { results: Result[]; notices: string[] };
type Problem = { message: string; detail?: string; code?: string; hint?: string; position?: string };
const request = (body: object) =>
  fetch('/api/query', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Pogdb-Local': '1' },
    body: JSON.stringify(body),
  });
const sample =
  'SELECT\n  current_database() AS database,\n  current_user AS role,\n  version() AS engine;';
function delimited(rows: Cell[][], sep: string) {
  return rows
    .map((row) => row.map((v) => (v === null ? '' : '"' + v.replaceAll('"', '""') + '"')).join(sep))
    .join('\r\n');
}
function exportCsv(rows: Cell[][]) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(
    new Blob(['\ufeff', delimited(rows, ',')], { type: 'text/csv;charset=utf-8' }),
  );
  a.download = 'query-results.csv';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}
function Grid({ result }: { result: Result }) {
  const { columns, rows, total, command } = result;
  const [term, filter] = useState('');
  const [sort, order] = useState<{ col: number; dir: number }>();
  const [cell, inspect] = useState<{ name: string; value: Cell }>();
  const [copied, setCopied] = useState('');
  const dialog = useRef<HTMLDialogElement>(null);
  const [page, go] = useState(0);
  const size = 100;
  const displayed = useMemo(() => {
    const collator = new Intl.Collator(undefined, { numeric: true });
    const matches = rows.filter((row) =>
      row.some((v) => (v ?? 'NULL').toLowerCase().includes(term.toLowerCase())),
    );
    if (sort) matches.sort((a, b) => sort.dir * collator.compare(a[sort.col] ?? '', b[sort.col] ?? ''));
    return matches;
  }, [rows, term, sort]);
  const visible = [columns, ...displayed];
  const start = page * size;
  const end = Math.min(start + size, displayed.length);
  async function copy(text: string) {
    setCopied((await copyText(text)) ? 'Copied' : 'Copy failed');
  }
  if (!columns.length)
    return (
      <div className="sql-status">
        <Check /> {command} completed
      </div>
    );
  return (
    <>
      <div className="result-options">
        <label>
          <Search />
          <input
            type="search"
            value={term}
            onChange={(e) => {
              go(0);
              filter(e.target.value);
              setCopied('');
            }}
            aria-label="Filter loaded rows"
            placeholder="Filter loaded rows"
          />
        </label>
        <span aria-live="polite">
          {displayed.length.toLocaleString()}
          {displayed.length !== total ? ' of ' + total.toLocaleString() : ''}{' '}
          {total === 1 ? 'row' : 'rows'}
        </span>
        <button disabled={!displayed.length} onClick={() => void copy(delimited(visible, '\t'))}>
          <Copy />
          {copied || 'Copy rows'}
        </button>
        <button
          disabled={!displayed.length}
          onClick={() => exportCsv(visible)}
          title="Download filtered rows across all loaded pages as CSV"
        >
          <Download />
          CSV
        </button>
      </div>
      {total > rows.length && (
        <div className="sql-limit">
          Showing the first {rows.length.toLocaleString()} rows. Filtering, sorting and export apply to
          these rows. Use LIMIT and OFFSET to load another page.
        </div>
      )}
      <div key={page} className="gridscroll" tabIndex={0} aria-label="Query result">
        <table>
          <thead>
            <tr>
              <th scope="col">#</th>
              {columns.map((c, j) => (
                <th
                  key={j}
                  scope="col"
                  aria-sort={sort?.col === j ? (sort.dir === 1 ? 'ascending' : 'descending') : 'none'}
                >
                  <button
                    title="Sort loaded values as text"
                    onClick={() => {
                      go(0);
                      order({ col: j, dir: sort?.col === j ? -sort.dir : 1 });
                      setCopied('');
                    }}
                  >
                    {c}
                    {sort?.col === j && (sort.dir === 1 ? <ArrowUp /> : <ArrowDown />)}
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {displayed.slice(start, end).map((row, i) => (
              <tr key={i}>
                <th scope="row">{start + i + 1}</th>
                {row.map((v, j) => (
                  <td key={j}>
                    <button
                      title="Inspect cell"
                      onClick={() => {
                        inspect({ name: columns[j], value: v });
                        setCopied('');
                        dialog.current?.showModal();
                      }}
                    >
                      {v === null ? <i>NULL</i> : v === '' ? <i>Empty string</i> : v}
                    </button>
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
        {!displayed.length && (
          <div className="sql-status">
            {rows.length ? 'No matching rows' : 'Query returned no rows'}
            {term && <button onClick={() => filter('')}>Clear filter</button>}
          </div>
        )}
      </div>
      {displayed.length > size && (
        <footer className="pager">
          <span>
            {start + 1}–{end} of {displayed.length.toLocaleString()}
          </span>
          <button className="push" disabled={page === 0} onClick={() => go(page - 1)}>
            <ChevronLeft />
            Previous
          </button>
          <button disabled={end === displayed.length} onClick={() => go(page + 1)}>
            Next
            <ChevronRight />
          </button>
        </footer>
      )}
      <dialog
        ref={dialog}
        aria-label="Cell value"
        onClose={() => {
          inspect(undefined);
          setCopied('');
        }}
      >
        <div>
          <strong>{cell?.name}</strong>
          <button aria-label="Close cell" onClick={() => dialog.current?.close()}>
            <X />
          </button>
        </div>
        <pre>{cell?.value ?? 'NULL'}</pre>
        <button disabled={cell?.value === null} onClick={() => void copy(cell?.value ?? '')}>
          <Copy />
          {copied || 'Copy value'}
        </button>
      </dialog>
    </>
  );
}
export function Query({
  revision,
  scope,
  tables,
  refresh,
}: {
  revision: number;
  scope: string;
  tables: string[][];
  refresh: () => void;
}) {
  const [sql, setSql] = useState(sample);
  const [previous, submitted] = useState('');
  const [selection, select] = useState('');
  const [reply, setReply] = useState<Reply>();
  const [problem, fail] = useState<Problem>();
  const [index, choose] = useState(0);
  const [elapsed, time] = useState(0);
  const [running, setRun] = useState('');
  const [stopping, stop] = useState(false);
  const [showHistory, toggle] = useState(false);
  const [history, remember] = useState<string[]>([]);
  const active = useRef('');
  const text = selection.trim() ? selection : sql;
  const schema = useMemo(() => {
    const names: Record<string, string[]> = Object.create(null);
    for (const [ns, name] of tables) (names[ns] ??= []).push(name);
    return names;
  }, [tables]);
  useEffect(() => {
    if (!running) return;
    const start = performance.now();
    const timer = setInterval(() => time(Math.round(performance.now() - start)), 200);
    return () => clearInterval(timer);
  }, [running]);
  async function execute() {
    if (active.current || !text.trim()) return;
    const runId = crypto.randomUUID();
    active.current = runId;
    submitted(sql);
    setRun(runId);
    stop(false);
    time(0);
    fail(undefined);
    setReply(undefined);
    toggle(false);
    remember((prev) => [text, ...prev.filter((v) => v !== text)].slice(0, 20));
    const start = performance.now();
    try {
      const res = await request({ sql: text, revision, runId, multiple: true, rowLimit: 10000 });
      if (!res.ok) {
        const msg = await res.text();
        fail(
          res.headers.get('content-type')?.includes('application/json')
            ? JSON.parse(msg)
            : { message: msg || res.statusText },
        );
        return;
      }
      const data: Reply = await res.json();
      choose(Math.max(0, data.results.length - 1));
      setReply(data);
      refresh();
    } catch (e) {
      fail({ message: String(e) });
    } finally {
      active.current = '';
      setRun('');
      time(Math.round(performance.now() - start));
    }
  }
  async function cancel() {
    stop(true);
    try {
      const res = await request({ runId: running, cancel: true });
      if (!res.ok && active.current === running) stop(false);
    } catch {
      if (active.current === running) stop(false);
    }
  }
  const result = reply?.results[index];
  return (
    <section className="query">
      <div className="tools">
        <h1>SQL editor</h1>
        <code className="sql-scope" title={scope}>
          {scope}
        </code>
        <button className="push" aria-expanded={showHistory} onClick={() => toggle(!showHistory)}>
          <Clock3 />
          History
        </button>
        {running ? (
          <button className="stop" onClick={cancel} disabled={stopping}>
            <Square />
            {stopping ? 'Stopping…' : 'Stop'}
          </button>
        ) : (
          <button className="run" disabled={!text.trim()} onClick={execute}>
            <Play />
            {selection.trim() ? 'Run selection' : 'Run SQL'}
            <kbd>{navigator.platform.includes('Mac') ? '⌘' : 'Ctrl'} ↵</kbd>
          </button>
        )}
      </div>
      {showHistory && (
        <section className="sql-history" aria-label="Recent SQL">
          <div>
            Recent runs in this tab
            <button aria-label="Close history" onClick={() => toggle(false)}>
              <X />
            </button>
          </div>
          {!history.length && <p>No queries run yet.</p>}
          {history.map((v, i) => (
            <button
              key={i}
              title="Load into editor"
              onClick={() => {
                setSql(v);
                select('');
                toggle(false);
              }}
            >
              {v}
            </button>
          ))}
        </section>
      )}
      <CodeEditor
        ariaLabel="SQL statement"
        height="100%"
        value={sql}
        wrap
        onChange={setSql}
        onSelection={select}
        onRun={execute}
        schema={schema}
      />
      <div className="result-bar">
        <strong>Results</strong>
        {reply && reply.results.length > 1 && (
          <select
            aria-label="Statement result"
            value={index}
            onChange={(e) => choose(Number(e.target.value))}
          >
            {reply.results.map((r, i) => (
              <option key={i} value={i}>
                {i + 1} · {r.command}
              </option>
            ))}
          </select>
        )}
        <span role="status">
          {running
            ? 'Running'
            : problem
              ? 'Failed'
              : reply && sql !== previous
                ? 'Previous run'
                : reply && reply.results.length > 1
                  ? 'Completed'
                  : result?.command}{' '}
          {running || reply || problem ? ' · ' + elapsed.toLocaleString() + ' ms' : ''}
        </span>
        <span className="push">New session per run</span>
      </div>
      {problem && (
        <div role="alert">
          <strong>
            {problem.code} {problem.message}
          </strong>
          {problem.position && <p>Character {problem.position} in submitted SQL</p>}
          {problem.detail && <p>{problem.detail}</p>}
          {problem.hint && <p>{problem.hint}</p>}
        </div>
      )}
      {reply?.notices.map((n, i) => (
        <p className="sql-limit" key={i}>
          <AlertCircle />
          {n}
        </p>
      ))}
      {result ? (
        <Grid key={index} result={result} />
      ) : (
        !problem && (
          <div className="sql-start">
            <SquareTerminal />
            <strong>
              {running ? 'Running query…' : reply ? 'No statements executed' : 'Run SQL to see results'}
            </strong>
            <p>
              {running
                ? 'You can stop the running statement.'
                : 'Select part of the script to run only that selection.'}
            </p>
          </div>
        )
      )}
    </section>
  );
}
