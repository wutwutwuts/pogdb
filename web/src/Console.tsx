import { useEffect, useState } from 'react';
import {
  Activity,
  Database,
  Radio,
  SquareTerminal,
  RefreshCw,
  Search,
  Play,
  Cable,
  Pause,
  Clock3,
  Monitor,
} from 'lucide-react';
import { CopyButton } from './components/ui';
import { Query } from './Query';
import { LanScreen } from './screens/Lan';
import { Tools, manage, catalog, id, run, pages, type Status, type Connection } from './Tools';
import { X, Table2 } from 'lucide-react';
import './console.css';
import './workspace.css';
import { Commands, QuickActions } from './Workspace';
import { LanProfiles } from './LanProfiles';
import { PanelLeft, Maximize } from 'lucide-react';
import './studio.css';

type Client = {
  id: number;
  database: string;
  address: string;
  app: string;
  state: string;
  seconds: number;
  queries: number;
};
type Data = {
  seconds: number;
  clients: Client[];
  pg_port: number;
  pid: number;
  version: string;
  postgres_version: string;
  pglite_version: string;
  home: string;
};
function duration(s: number) {
  return [Math.floor(s / 3600), Math.floor(s / 60) % 60, s % 60]
    .map((n) => String(n).padStart(2, '0'))
    .join(':');
}
async function get(path: string) {
  const r = await fetch('/api/' + path, { cache: 'no-store', signal: AbortSignal.timeout(3500) });
  if (!r.ok) throw Error('Unavailable');
  return r.json();
}
export function Console({ remote = false }: { remote?: boolean }) {
  const [commands, showCommands] = useState(false);
  const [collapsed, collapse] = useState(false);
  const [width, resize] = useState(236);
  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (
        (e.ctrlKey || e.metaKey) &&
        e.key.toLowerCase() === 'k' &&
        !document.querySelector('dialog[open]')
      ) {
        e.preventDefault();
        showCommands(true);
      }
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, []);
  const [route, setRoute] = useState(location.hash.slice(2) || 'overview');
  const [tabs, setTabs] = useState<string[]>(['overview']);
  const [status, setStatus] = useState<Status>();
  const [lan, setLan] = useState<{ mdnsName: string; enabled: boolean; share?: Connection }>({
    mdnsName: '',
    enabled: false,
  });
  const [endpoint, chooseEndpoint] = useState(remote ? 'auto' : 'local');
  const [copyFailed, setCopyFailed] = useState(false);
  const [tables, setTables] = useState<string[][]>([]);
  const [needle, search] = useState('');
  const [problem, warn] = useState('');
  const [treeCycle, refreshTree] = useState(0);
  const [screen, encoded] = route.split('?');
  const relation = encoded ? (new URLSearchParams(encoded).get('table') ?? '') : '';
  const allItems = [
    ['overview', 'Overview', Activity],
    ['sql', 'SQL editor', SquareTerminal],
    ...pages,
    ['lan', 'LAN sharing', Radio],
  ] as const;
  const items = allItems.filter(
    ([key]) =>
      !remote ||
      ['overview', 'sql', 'schema', 'diagram', 'data', 'extensions', 'transfer', 'migrations'].includes(
        key,
      ),
  );
  const page = items.some((p) => p[0] === screen) ? screen : 'overview';
  function title(key: string) {
    const [k, params] = key.split('?');
    return (
      new URLSearchParams(params).get('table')?.replaceAll('"', '') ||
      items.find((p) => p[0] === k)?.[1] ||
      'Activity'
    );
  }
  useEffect(() => {
    function sync() {
      const key = location.hash.slice(2) || 'overview';
      setRoute(key);
      setTabs((t) => (t.includes(key) ? t : [...t, key]));
      setDetails(false);
    }
    sync();
    window.addEventListener('hashchange', sync);
    return () => window.removeEventListener('hashchange', sync);
  }, []);
  useEffect(() => {
    let live = true;
    manage()
      .then((s) => {
        if (live) setStatus(s);
      })
      .catch((e) => warn(String(e)));
    if (remote)
      return () => {
        live = false;
      };
    function refresh() {
      void get('lan')
        .then((r) => {
          if (live)
            setLan({
              enabled: r.enabled,
              mdnsName: r.host.slice(0, -6),
              share: r.enabled ? r : undefined,
            });
        })
        .catch(() => {});
    }
    refresh();
    const timer = setInterval(refresh, 4000);
    window.addEventListener('lanchange', refresh);
    return () => {
      live = false;
      clearInterval(timer);
      window.removeEventListener('lanchange', refresh);
    };
  }, []);
  const scope = status?.workspace + '/' + status?.branch;
  useEffect(() => {
    if (!status) return;
    let live = true;
    warn('');
    run(catalog)
      .then((r) => {
        if (live) setTables(r.rows as string[][]);
      })
      .catch((e) => {
        if (live) warn(String(e));
      });
    return () => {
      live = false;
    };
  }, [scope, treeCycle, status?.revision]);
  useEffect(() => {
    document
      .querySelector('.console nav .chosen')
      ?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    document.querySelector('.console main')?.scrollTo(0, 0);
  }, [route, tabs]);
  function update(next: Status) {
    setStatus(next);
    if (scope !== next.workspace + '/' + next.branch) {
      setTables([]);
      setTabs([...new Set(['overview', route])]);
    }
    refreshTree((c) => c + 1);
  }
  function close(key: string) {
    const rest = tabs.filter((t) => t !== key);
    setTabs(rest);
    if (route === key) location.hash = '/' + rest.at(-1);
  }
  const shown = tables.filter((t) => t.join('.').toLowerCase().includes(needle.toLowerCase()));

  const [data, setData] = useState<Data>();
  const [offline, setOffline] = useState(false);
  const [details, setDetails] = useState(false);
  const [paused, setPaused] = useState(false);
  const [cycle, setCycle] = useState(0);
  const [filter, setFilter] = useState('');
  const [state, setState] = useState('All states');
  const [stamp, setStamp] = useState('');
  useEffect(() => {
    let live = true,
      timer: number;
    let cachedHealth: Data | undefined,
      checked = 0;
    async function refresh() {
      try {
        if (Date.now() - checked > 60000) cachedHealth = undefined;
        const [health, activity] = await Promise.all([cachedHealth ?? get('health'), get('activity')]);
        if (!cachedHealth) checked = Date.now();
        cachedHealth = health;
        if (live) {
          setData({ ...health, ...activity });
          setOffline(false);
          setStamp(new Date().toLocaleTimeString());
        }
      } catch {
        cachedHealth = undefined;
        if (live) setOffline(true);
      }
      if (live && !paused) timer = window.setTimeout(refresh, 2000);
    }
    void refresh();
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [paused, cycle]);
  const rows = data?.clients ?? [];
  const visible = rows.filter(
    (c) =>
      (state === 'All states' || state === c.state) &&
      [c.database, c.app, c.address, c.id].join(' ').toLowerCase().includes(filter.toLowerCase()),
  );
  const database = status
    ? status.workspace + (status.branch === 'main' ? '' : '~' + status.branch)
    : 'postgres';
  const share = remote ? status?.connection : lan.share;
  const mode =
    remote && endpoint === 'auto'
      ? location.hostname === share?.ip
        ? 'ip'
        : 'host'
      : !share
        ? 'local'
        : endpoint;
  const network = mode === 'local' ? undefined : share;
  const host = network ? (mode === 'ip' ? network.ip : network.host) : '127.0.0.1';
  const url =
    data && status && (!remote || network)
      ? 'postgresql://' +
        encodeURIComponent(network?.user ?? 'postgres') +
        '@' +
        host +
        ':' +
        data.pg_port +
        '/' +
        encodeURIComponent(database) +
        '?sslmode=' +
        (network?.tls ? 'verify-full' : 'disable')
      : '';

  return (
    <div
      className={'console studio' + (collapsed ? ' collapsed' : '')}
      style={{ '--explorer': width + 'px' } as React.CSSProperties}
    >
      {commands && <Commands items={items} tables={tables} close={() => showCommands(false)} />}
      <header className="bar">
        <div className="brand">
          <img src="/favicon.svg" alt="" width="24" />
          pogdb <span>Studio</span>
        </div>
        <button className="details" aria-expanded={details} onClick={() => setDetails(!details)}>
          Browse
        </button>
        <button
          className="desktop-toggle"
          aria-label="Toggle explorer"
          aria-expanded={!collapsed}
          onClick={() => collapse(!collapsed)}
        >
          <PanelLeft />
        </button>
        <nav>
          {tabs.map((t) => (
            <div key={t} className={route === t ? 'chosen' : ''}>
              <a href={'#/' + t} aria-current={route === t ? 'page' : undefined}>
                {title(t)}
              </a>
              {t !== 'overview' && (
                <button aria-label={'Close ' + title(t)} onClick={() => close(t)}>
                  <X />
                </button>
              )}
            </div>
          ))}
        </nav>
        <div className="push">
          <button
            className="finder"
            aria-label="Search pages and tables"
            onClick={() => showCommands(true)}
          >
            <Search />
            <kbd>Ctrl K</kbd>
          </button>
          {url && <CopyButton showLabel text={url} label="Copy URL" />}
          {document.fullscreenEnabled && (
            <button
              className="desktop-toggle"
              aria-label="Toggle fullscreen"
              onClick={() =>
                void (
                  document.fullscreenElement
                    ? document.exitFullscreen()
                    : document.documentElement.requestFullscreen()
                ).catch((e) => warn(String(e)))
              }
            >
              <Maximize />
            </button>
          )}
        </div>
      </header>
      <div className="body">
        <aside className={details ? 'expanded' : ''}>
          <div className="machine">
            <Monitor />
            <strong>
              {remote ? location.hostname : lan.mdnsName ? lan.mdnsName + '.local' : 'Local machine'}
            </strong>
          </div>
          <div className="health">
            <span className={'dot ' + (offline ? 'down' : '')} />
            {offline ? 'Disconnected' : !data ? 'Connecting…' : paused ? 'Polling paused' : 'Running'}
          </div>
          <div className="tree">
            {items
              .filter(([key]) => ['overview', 'sql', 'branches'].includes(key))
              .map(([key, label, Icon]) => (
                <a key={key} href={'#/' + key} className={page === key ? 'selected' : ''}>
                  <Icon />
                  {label}
                </a>
              ))}
            <div className="treehead">
              <strong>Database</strong>
              <button aria-label="Reload tables" onClick={() => refreshTree((n) => n + 1)}>
                <RefreshCw />
              </button>
            </div>
            <label>
              <Search />
              <input
                placeholder="Search tables"
                value={needle}
                onChange={(e) => search(e.target.value)}
              />
            </label>
            {status && (
              <details open>
                <summary>
                  <Database />
                  {status.ephemeral ? 'Ephemeral' : scope}
                </summary>
                {[...new Set(shown.map((t) => t[0]))].map((schema) => (
                  <details open key={schema}>
                    <summary>{schema}</summary>
                    {shown
                      .filter((t) => t[0] === schema)
                      .map((t) => {
                        const name = t.map(id).join('.');
                        const link = 'data?table=' + encodeURIComponent(name);
                        return (
                          <a key={link} className={route === link ? 'selected' : ''} href={'#/' + link}>
                            <Table2 />
                            {t[1]}
                          </a>
                        );
                      })}
                  </details>
                ))}
                {!shown.length && <small>{needle ? 'No matches' : 'No user tables'}</small>}
              </details>
            )}
            {items
              .slice(2)
              .filter(([key]) => key !== 'branches')
              .map(([key, label, Icon]) => (
                <a key={key} href={'#/' + key} className={page === key && !relation ? 'selected' : ''}>
                  <Icon />
                  {label}
                </a>
              ))}
          </div>
        </aside>
        <div
          className="splitter"
          role="separator"
          aria-label="Explorer width"
          aria-orientation="vertical"
          tabIndex={0}
          aria-valuemin={190}
          aria-valuemax={420}
          aria-valuenow={width}
          onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
          onPointerMove={(e) => {
            if (e.currentTarget.hasPointerCapture(e.pointerId))
              resize(Math.max(190, Math.min(420, e.clientX)));
          }}
          onDoubleClick={() => resize(236)}
          onKeyDown={(e) => {
            if (e.key === 'ArrowRight' || e.key === 'ArrowLeft')
              resize(Math.min(420, Math.max(190, width + (e.key === 'ArrowRight' ? 12 : -12))));
          }}
        />
        <main className={'page-' + page}>
          {problem && <p role="alert">{problem}</p>}
          {page === 'overview' && (
            <div className="welcome">
              <div>
                <small>
                  {status?.workspace} / {status?.branch}
                </small>
                <h1>Overview</h1>
              </div>
              <a href="#/data">
                <Table2 />
                Open table
              </a>
              <a className="primary" href="#/sql">
                <SquareTerminal />
                SQL editor
              </a>
            </div>
          )}
          {page === 'overview' && data && (
            <div className="machineinfo">
              <strong>{scope}</strong>
              <span>
                <i className="dot" />
                PostgreSQL {data.postgres_version}
              </span>
              <span>
                {host}:{data.pg_port}
              </span>
              <span>PID {data.pid}</span>
              <span>Uptime {duration(data.seconds)}</span>
              {!remote && <a href="#/lan">LAN {lan.enabled ? 'on' : 'off'}</a>}
            </div>
          )}
          {page === 'overview' && url && (
            <section className="connect-bar" aria-label="Connection string">
              <div>
                <strong>Connection string</strong>
                {share && (
                  <select
                    aria-label="Connection address"
                    value={mode}
                    onChange={(e) => chooseEndpoint(e.target.value)}
                  >
                    {!remote && <option value="local">This machine</option>}
                    <option value="host">{share.host}</option>
                    <option value="ip">{share.ip} (IPv4)</option>
                  </select>
                )}
              </div>
              <div>
                <code>{url}</code>
                <CopyButton
                  key={url}
                  text={url}
                  showLabel
                  label="Copy connection string"
                  onCopied={(ok) => setCopyFailed(!ok)}
                />
              </div>
              {copyFailed && <p role="alert">Select the connection string and copy it manually.</p>}
              {network && (
                <p>
                  Enter the LAN password separately.{' '}
                  {network.tls ? (
                    <a
                      download={network.host + '.crt'}
                      href={
                        'data:application/x-pem-file;charset=utf-8,' +
                        encodeURIComponent(network.certificate)
                      }
                    >
                      Download TLS certificate
                    </a>
                  ) : (
                    'PostgreSQL TLS is off.'
                  )}
                </p>
              )}
            </section>
          )}
          {status && !remote && !status.ephemeral && page === 'overview' && (
            <LanProfiles
              status={status}
              update={update}
              enabled={lan.enabled}
              onShare={(active) => {
                chooseEndpoint(active ? 'host' : 'local');
                window.dispatchEvent(new Event('lanchange'));
              }}
            />
          )}
          {status && page === 'overview' && (
            <QuickActions key={scope} status={status} update={update} remote={remote} tables={tables} />
          )}
          {status && pages.some((p) => p[0] === page) && (
            <Tools
              key={route + status.revision}
              relation={relation}
              page={page}
              status={status}
              update={update}
            />
          )}

          {offline && (
            <p role="alert">
              Cannot reach PogDB. Check that pogdb is running. Displayed data may be stale.
            </p>
          )}
          {page === 'overview' && (
            <section className="activity">
              <div className="tools">
                <h1>
                  Connections <span>{rows.length}</span>
                </h1>
                <button className="push" onClick={() => setPaused(!paused)}>
                  {paused ? <Play /> : <Pause />}
                  {paused ? 'Resume' : 'Pause'}
                </button>
                <button aria-label="Refresh" title="Refresh now" onClick={() => setCycle((c) => c + 1)}>
                  <RefreshCw />
                </button>
              </div>
              <div className="tools filters">
                <label>
                  <Search />
                  <input
                    aria-label="Filter connections"
                    placeholder="Filter connections"
                    value={filter}
                    onChange={(e) => setFilter(e.target.value)}
                  />
                </label>
                <select
                  aria-label="Connection state"
                  value={state}
                  onChange={(e) => setState(e.target.value)}
                >
                  {[
                    'All states',
                    'Running',
                    'Idle',
                    'In transaction',
                    'Failed transaction',
                    'Queued',
                    'Extended query',
                  ].map((v) => (
                    <option key={v}>{v}</option>
                  ))}
                </select>
              </div>
              <div className="gridscroll">
                <table>
                  <thead>
                    <tr>
                      {[
                        'ID',
                        'Database',
                        'Application',
                        'Client address',
                        'State',
                        'Batches',
                        'Connected for',
                      ].map((v) => (
                        <th key={v}>{v}</th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {visible.map((c) => (
                      <tr key={c.id}>
                        <td>{c.id}</td>
                        <td>{c.database}</td>
                        <td>{c.app || 'Unnamed client'}</td>
                        <td>{c.address}</td>
                        <td>
                          <span className="dot" data-state={c.state} />
                          {c.state}
                        </td>
                        <td>{c.queries}</td>
                        <td>{duration(c.seconds)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                {!visible.length && (
                  <div className="empty">
                    <Cable />
                    <strong>
                      {!data
                        ? 'Waiting for pogdb'
                        : rows.length
                          ? 'No matching connections'
                          : 'No clients connected'}
                    </strong>
                    {data && !remote && !network && !rows.length && (
                      <>
                        <p>Connect your app or open a session in psql.</p>
                        <div>
                          <code>
                            psql -h 127.0.0.1 -p {data.pg_port} -U postgres -d {database}
                          </code>
                          <CopyButton
                            text={'psql -h 127.0.0.1 -p ' + data.pg_port + ' -U postgres -d ' + database}
                          />
                        </div>
                      </>
                    )}
                    {rows.length > 0 && (
                      <button
                        onClick={() => {
                          setState('All states');
                          setFilter('');
                        }}
                      >
                        Clear filters
                      </button>
                    )}
                  </div>
                )}
              </div>
              <footer>
                <Clock3 />
                {paused ? 'Paused' : 'Updated'} {stamp}
                <span className="push">{rows.filter((c) => c.state === 'Queued').length} queued</span>
              </footer>
            </section>
          )}
          <div className="sql-host" hidden={page !== 'sql'}>
            {status && (
              <Query
                scope={scope!}
                tables={tables}
                key={status.revision}
                revision={status.revision}
                refresh={() => refreshTree((n) => n + 1)}
              />
            )}
          </div>
          {page === 'lan' && (
            <div className="sharing">
              <div className="line-scope">
                <Database />
                {scope}
              </div>
              <LanScreen database={database} />
            </div>
          )}
        </main>
      </div>
    </div>
  );
}
