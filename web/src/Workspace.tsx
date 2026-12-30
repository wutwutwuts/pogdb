import { useState } from 'react';
import {
  Camera,
  GitBranch,
  Table2,
  SquareTerminal,
  ArrowRight,
  HardDrive,
  Plus,
  Search,
  Network,
  FileUp,
  Radio,
  History,
  Database,
  Check,
  Folder,
} from 'lucide-react';
import { Sheet } from './DatabaseTools';
import { manage, id, type Status } from './Tools';
import { formatBytes } from './lib/format';
import { LoadingPopup } from './LanProfiles';

type Props = { status: Status; update: (s: Status) => void };
export function QuickActions({
  status,
  update,
  remote,
  tables,
}: { remote: boolean; tables: string[][] } & Props) {
  const [action, setAction] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, error] = useState('');
  const [notice, tell] = useState('');
  const persistent = !remote && !status.ephemeral;
  async function apply(kind: string, name: string) {
    setBusy(true);
    error('');
    tell('');
    try {
      const next = await manage(kind, { name, revision: status.revision });
      update(next);
      setAction('');
      tell(
        (kind === 'checkout' ? 'Opened ' : kind === 'snapshot' ? 'Saved snapshot ' : 'Created branch ') +
          name,
      );
    } catch (e) {
      error(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="quick">
      <div className="rowtitle">
        <h2>Quick actions</h2>
        {persistent && (
          <label>
            <GitBranch />
            <select
              aria-label="Active branch"
              disabled={busy}
              value={status.branch}
              onChange={(e) => void apply('checkout', e.target.value)}
            >
              {['main', ...status.branches].map((n) => (
                <option key={n}>{n}</option>
              ))}
            </select>
          </label>
        )}
      </div>
      <div className="shortcuts">
        <a href="#/sql">
          <SquareTerminal />
          SQL editor
        </a>
        <a href="#/schema">
          <Database />
          Schema
        </a>
        <a href="#/diagram">
          <Network />
          ER diagram
        </a>
        <a href="#/transfer">
          <FileUp />
          Import & export
        </a>
        {persistent && (
          <>
            <button
              disabled={busy}
              onClick={() => {
                error('');
                setAction('branch');
              }}
            >
              <GitBranch />
              New branch
            </button>
            <button
              disabled={busy}
              onClick={() => {
                error('');
                setAction('snapshot');
              }}
            >
              <Camera />
              Take snapshot
            </button>
            <a href="#/snapshots">
              <History />
              Restore snapshot
            </a>
          </>
        )}
        {!remote && (
          <a href="#/lan">
            <Radio />
            LAN sharing
          </a>
        )}
      </div>
      {action && (
        <Sheet
          title={action === 'snapshot' ? 'Take snapshot' : 'New branch'}
          close={() => {
            if (!busy) {
              setAction('');
              error('');
            }
          }}
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void apply(action, String(new FormData(e.currentTarget).get('name')));
            }}
          >
            <p>
              Source · {status.workspace} / {status.branch}
            </p>
            <label>
              Name
              <input
                autoFocus
                required
                name="name"
                maxLength={48}
                pattern="[a-z0-9_\-]{1,48}"
                placeholder="lowercase-name"
              />
            </label>
            {problem && <p role="alert">{problem}</p>}
            <button disabled={busy} className="primary">
              <Plus />
              {action === 'snapshot' ? 'Save snapshot' : 'Create branch'}
            </button>
          </form>
        </Sheet>
      )}
      {busy && (
        <LoadingPopup
          message={
            action === 'branch'
              ? 'Creating branch'
              : action === 'snapshot'
                ? 'Taking snapshot'
                : 'Switching branches'
          }
        />
      )}
      {!action && problem && <p role="alert">{problem}</p>}
      {notice && <p role="status">{notice}</p>}
      <div className="summaries">
        <div>
          <div className="rowtitle">
            <h2>Tables · {tables.length}</h2>
            <a href="#/data">
              Browse all <ArrowRight />
            </a>
          </div>
          {tables.slice(0, 5).map((t) => (
            <a
              className="entry"
              key={t.map(id).join('.')}
              href={'#/data?table=' + encodeURIComponent(t.map(id).join('.'))}
            >
              <Table2 />
              {t.join('.')}
              <ArrowRight />
            </a>
          ))}
          {!tables.length && (
            <a className="entry" href="#/schema">
              <Plus />
              Create a table
            </a>
          )}
        </div>
        {persistent && (
          <div>
            <div className="rowtitle">
              <h2>Branches · {1 + status.branches.length}</h2>
              <a href="#/branches">
                View all <ArrowRight />
              </a>
            </div>
            {[status.branch, ...['main', ...status.branches].filter((n) => n !== status.branch)]
              .slice(0, 5)
              .map((n) => (
                <a className="entry" key={n} href="#/branches">
                  <GitBranch />
                  {n}
                  {n === status.branch && <small>Active</small>}
                  <ArrowRight />
                </a>
              ))}
          </div>
        )}
      </div>
    </section>
  );
}

export function BranchMap({ status, checkout }: { status: Status; checkout: (n: string) => void }) {
  const names = ['main', ...status.branches];
  return (
    <section className="lineage" aria-label="Branch history">
      <div className="rowtitle">
        <h2>Branch history</h2>
        <a href="#/snapshots">
          <Camera />
          Manage snapshots
        </a>
      </div>
      <div className="lanes">
        {names.map((n) => {
          const info = status.history?.[n],
            origin = info?.origin,
            active = n === status.branch;
          return (
            <div key={n} className={'lane ' + (active ? 'live' : '')}>
              <div className="source">
                {n === 'main' ? (
                  <>
                    <Folder />
                    Workspace root
                  </>
                ) : origin ? (
                  <>
                    <GitBranch />
                    {origin.branch}
                    {origin.snapshot && ' / ' + origin.snapshot}
                  </>
                ) : (
                  'Origin unavailable'
                )}
              </div>
              <div className="forkline">
                <ArrowRight />
              </div>
              <button
                className="node"
                disabled={active}
                onClick={() => checkout(n)}
                title={active ? 'Active branch' : 'Open ' + n}
              >
                <GitBranch />
                {n}
              </button>
              <div className="points">
                {(info?.snapshots ?? (active ? status.snapshots : [])).map((s) => (
                  <span key={s}>
                    <Camera />
                    {s}
                  </span>
                ))}
              </div>
              {active && (
                <strong>
                  <Check />
                  Active
                </strong>
              )}
              {info && (
                <small>
                  <HardDrive />
                  {formatBytes(info.bytes)}
                </small>
              )}
            </div>
          );
        })}
      </div>
    </section>
  );
}

export function Commands({
  items,
  tables,
  close,
}: {
  items: readonly (readonly [string, string, typeof Search])[];
  tables: string[][];
  close: () => void;
}) {
  const [term, filter] = useState('');
  const results = [
    ...items,
    ...tables.map(
      (t) => ['data?table=' + encodeURIComponent(t.map(id).join('.')), t.join('.'), Table2] as const,
    ),
  ]
    .filter(([, label]) => label.toLowerCase().includes(term.toLowerCase()))
    .slice(0, 50);
  return (
    <Sheet title="Go to" close={close}>
      <div className="commands">
        <input
          autoFocus
          aria-label="Search pages and tables"
          placeholder="Search pages and tables"
          value={term}
          onChange={(e) => filter(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && results.length) {
              location.hash = '/' + results[0][0];
              close();
            }
          }}
        />
        {results.map(([key, label, Icon]) => (
          <a key={key} href={'#/' + key} onClick={close}>
            <Icon />
            {label}
          </a>
        ))}
        {!results.length && <p>No matching pages or tables</p>}
      </div>
    </Sheet>
  );
}
