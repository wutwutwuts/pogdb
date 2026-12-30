import { useState } from 'react';
import { Check, Copy, Plus, Trash2, Undo2 } from 'lucide-react';
import { Sheet } from './DatabaseTools';
import { id, val } from './Tools';

type Cell = string | null;
type Row = { original?: Cell[]; values: Cell[]; deleted?: boolean };
type Props = {
  generated: string[];
  table: string;
  columns: string[];
  rows: Cell[][];
  close: () => void;
  save: (sql: string) => Promise<void>;
};
const literal = (s: Cell) => (s === null ? 'NULL' : val(s));
const display = (s: Cell) => (s === null ? 'NULL' : s === '' ? '""' : s);

export function GridEditor({ generated, table, columns, rows, close, save }: Props) {
  const names = columns.slice(3);
  const [draft, set] = useState<Row[]>(() =>
    rows.map((original) => ({ original, values: original.slice(3) })),
  );
  const [past, history] = useState<Row[][]>([]);
  const [selected, select] = useState(0);
  const [review, show] = useState(false);
  const [busy, lock] = useState(false);
  const [error, fail] = useState('');
  const focused = draft[selected];
  const changes = draft.flatMap((row, i) => {
    const fields = names.flatMap((_, j) =>
      row.original
        ? row.original[j + 3] === row.values[j]
          ? []
          : [j]
        : row.values[j] === null
          ? []
          : [j],
    );
    if (row.original && !row.deleted && !fields.length) return [];
    const condition = row.original
      ? ' WHERE ctid=' + val(row.original[0]!) + ' AND xmin::text=' + val(row.original[1]!)
      : '';
    const sql = row.deleted
      ? 'DELETE FROM ONLY ' + table + condition
      : row.original
        ? 'UPDATE ONLY ' +
          table +
          ' SET ' +
          fields.map((j) => id(names[j]) + '=' + literal(row.values[j])).join(',') +
          condition
        : 'INSERT INTO ' +
          table +
          (fields.length
            ? ' (' +
              fields.map((j) => id(names[j])).join(',') +
              ') VALUES (' +
              fields.map((j) => literal(row.values[j])).join(',') +
              ')'
            : ' DEFAULT VALUES');
    return [{ row, i, fields, sql }];
  });
  function change(next: Row[]) {
    history((p) => [...p.slice(-49), draft]);
    set(next);
    fail('');
  }
  function patch(i: number, j: number, values: Cell[][]) {
    if (values.some((v, k) => j + v.length > names.length || !draft[i + k] || draft[i + k].deleted)) {
      fail('Paste inside editable rows and columns.');
      return;
    }
    change(
      draft.map((r, k) => {
        const block = values[k - i];
        if (!block) return r;
        const cells = r.values.slice();
        cells.splice(j, block.length, ...block);
        return { ...r, values: cells };
      }),
    );
  }
  function undo() {
    if (!past.length) return;
    const last = past[past.length - 1];
    set(last);
    history(past.slice(0, -1));
    select(Math.max(0, Math.min(selected, last.length - 1)));
    fail('');
  }
  function exit() {
    if (!busy && (!changes.length || confirm('Discard all pending edits?'))) close();
  }
  async function commit() {
    // Abort the entire batch if any row was changed concurrently or skipped by a trigger.
    const body =
      'DECLARE affected bigint; BEGIN ' +
      changes
        .map(
          (c) =>
            'EXECUTE ' +
            val(c.sql) +
            '; GET DIAGNOSTICS affected = ROW_COUNT; IF affected <> 1 THEN RAISE EXCEPTION ' +
            val('Row ' + (c.i + 1) + ' changed or was skipped. Reload the table.') +
            '; END IF;',
        )
        .join(' ') +
      ' END;';
    lock(true);
    fail('');
    try {
      await save('DO ' + val(body));
    } catch (e) {
      fail(String(e));
    } finally {
      lock(false);
    }
  }
  return (
    <Sheet title={'Edit grid · ' + table} close={exit}>
      <fieldset
        className="batch"
        disabled={busy}
        onKeyDown={(e) => {
          if (e.ctrlKey && e.key === 's') {
            e.preventDefault();
            if (changes.length) show(true);
          }
          if (!review && e.ctrlKey && e.key === 'z') {
            e.preventDefault();
            undo();
          }
        }}
      >
        {error && <p role="alert">{error}</p>}
        {review ? (
          <>
            <div className="line">
              <button onClick={() => show(false)}>Back to grid</button>
              <button className="primary" onClick={() => void commit()}>
                <Check />
                Save {changes.length} rows
              </button>
            </div>
            <div className="diff">
              {changes.map(({ row, i, fields }) => (
                <div key={i}>
                  <h2>
                    {row.deleted ? 'Delete' : row.original ? 'Update' : 'Insert'} · row {i + 1}
                  </h2>
                  {row.deleted ? (
                    <pre>{row.original?.[2]}</pre>
                  ) : fields.length ? (
                    fields.map((j) => (
                      <p key={j}>
                        <b>{names[j]}</b>{' '}
                        {row.original && (
                          <>
                            <del>{display(row.original[j + 3])}</del> →{' '}
                          </>
                        )}
                        <ins>{display(row.values[j])}</ins>
                      </p>
                    ))
                  ) : (
                    <p>Use column defaults</p>
                  )}
                </div>
              ))}
            </div>
          </>
        ) : (
          <>
            <div className="line">
              <button
                onClick={() => {
                  change([...draft, { values: names.map(() => null) }]);
                  select(draft.length);
                }}
              >
                <Plus />
                Add
              </button>
              <button
                disabled={!focused || focused.deleted}
                onClick={() => {
                  change([
                    ...draft,
                    { values: focused.values.map((v, j) => (generated.includes(names[j]) ? null : v)) },
                  ]);
                  select(draft.length);
                }}
              >
                <Copy />
                Duplicate
              </button>
              <button
                disabled={!focused || focused.deleted}
                onClick={() => {
                  if (!focused.original) {
                    change(draft.filter((_, i) => i !== selected));
                    select(Math.max(0, selected - 1));
                  } else change(draft.map((r, i) => (i === selected ? { ...r, deleted: true } : r)));
                }}
              >
                <Trash2 />
                Delete
              </button>
              <button disabled={!past.length} onClick={undo}>
                <Undo2 />
                Undo
              </button>
              <button className="primary" disabled={!changes.length} onClick={() => show(true)}>
                Review ({changes.length})
              </button>
            </div>
            <p>Paste tab-separated values into a cell. Use the inspector for NULL or column defaults.</p>
            <div className="batchbody">
              <div className="batchgrid">
                <table>
                  <thead>
                    <tr>
                      <th>#</th>
                      {names.map((name) => (
                        <th key={name}>{name}</th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {draft.map((row, i) => (
                      <tr key={i} className={row.deleted ? 'removed' : selected === i ? 'focused' : ''}>
                        <td>
                          <button onClick={() => select(i)}>{i + 1}</button>
                        </td>
                        {row.values.map((v, j) => (
                          <td
                            key={j}
                            className={!row.original || v !== row.original[j + 3] ? 'touched' : ''}
                          >
                            <input
                              aria-label={names[j] + ' row ' + (i + 1)}
                              disabled={row.deleted}
                              value={v ?? ''}
                              placeholder={v === null ? (row.original ? 'NULL' : 'DEFAULT') : ''}
                              onFocus={() => select(i)}
                              onChange={(e) => patch(i, j, [[e.target.value]])}
                              onPaste={(e) => {
                                const s = e.clipboardData.getData('text/plain');
                                if (/[\t\n]/.test(s)) {
                                  e.preventDefault();
                                  patch(
                                    i,
                                    j,
                                    s
                                      .replaceAll('\r', '')
                                      .replace(/\n$/, '')
                                      .split('\n')
                                      .map((line) => line.split('\t')),
                                  );
                                }
                              }}
                            />
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              {focused && (
                <div className="inspector">
                  <h2>Row inspector · {selected + 1}</h2>
                  {names.map((n, j) => (
                    <div key={n}>
                      <label>
                        {n}
                        <textarea
                          rows={2}
                          disabled={focused.deleted}
                          value={focused.values[j] ?? ''}
                          onChange={(e) => patch(selected, j, [[e.target.value]])}
                        />
                      </label>
                      <button
                        disabled={focused.deleted}
                        onClick={() => patch(selected, j, [[focused.values[j] === null ? '' : null]])}
                      >
                        {focused.values[j] === null
                          ? 'Use empty string'
                          : focused.original
                            ? 'Set NULL'
                            : 'Use default'}
                      </button>
                    </div>
                  ))}
                  <details>
                    <summary>Row JSON · text values</summary>
                    <pre>
                      {JSON.stringify(
                        Object.fromEntries(names.map((n, j) => [n, focused.values[j]])),
                        null,
                        2,
                      )}
                    </pre>
                  </details>
                </div>
              )}
            </div>
          </>
        )}
      </fieldset>
    </Sheet>
  );
}
