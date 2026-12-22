import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import {
  seedConfig,
  seedDaemon,
  seedExtensions,
  seedLan,
  seedLogs,
  seedWorkspaces,
} from './seed';
import type {
  Config,
  ConfirmRequest,
  DaemonInfo,
  ExtensionInfo,
  LanState,
  LogEntry,
  Migration,
  QueryColumn,
  QueryHistoryItem,
  QueryResult,
  ScreenKey,
  Snapshot,
  TableDef,
  Toast,
  Workspace,
} from './types';
import { configToToml, randomId } from './format';

/* ------------------------------------------------------------------ */
/* Preview transport                                                    */
/*                                                                      */
/* Every action below maps 1:1 to an endpoint in docs/webui-api.md.     */
/* Until the daemon serves /api, the Studio runs in preview mode on     */
/* in-memory sample workspaces. Swapping in fetch() is the only change. */
/* ------------------------------------------------------------------ */

export const PREVIEW_MODE = true;

const SCREENS: ScreenKey[] = [
  'overview',
  'sql',
  'schema',
  'data',
  'snapshots',
  'branches',
  'migrations',
  'logs',
  'lan',
  'extensions',
  'transfer',
  'doctor',
  'settings',
];

export class QueryExecError extends Error {
  code: string;
  constructor(message: string, code: string) {
    super(message);
    this.code = code;
  }
}

function parseHash(): { screen: ScreenKey; params: Record<string, string> } {
  const raw = window.location.hash.replace(/^#\/?/, '');
  const [path, query = ''] = raw.split('?');
  const params: Record<string, string> = {};
  for (const [key, value] of new URLSearchParams(query)) params[key] = value;
  const screen = (SCREENS as string[]).includes(path) ? (path as ScreenKey) : 'overview';
  return { screen, params };
}

const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

interface CreateWorkspaceInput {
  name: string;
  source: 'empty' | 'snapshot' | 'branch';
  snapshotOf?: string;
  snapshotLabel?: string;
  branchOf?: string;
  branchName?: string;
  extensions: string[];
}

interface StudioContextValue {
  previewMode: boolean;
  daemon: DaemonInfo;
  workspaces: Workspace[];
  config: Config;
  savedConfigToml: string;
  extensions: ExtensionInfo[];
  lan: LanState;
  logs: LogEntry[];
  history: QueryHistoryItem[];
  toastItems: Toast[];
  currentWorkspaceName: string | null;
  currentWorkspace: Workspace | null;
  screen: ScreenKey;
  params: Record<string, string>;
  liveLogs: boolean;
  paletteOpen: boolean;
  createOpen: boolean;
  confirmDialog: ConfirmRequest | null;
  navigate: (screen: ScreenKey, params?: Record<string, string>) => void;
  selectWorkspace: (name: string | null) => void;
  setBranch: (branch: string) => void;
  setLiveLogs: (live: boolean) => void;
  setPaletteOpen: (open: boolean) => void;
  setCreateOpen: (open: boolean) => void;
  closeConfirm: () => void;
  confirm: (request: ConfirmRequest) => void;
  toast: (message: string, tone?: Toast['tone']) => void;
  createWorkspace: (input: CreateWorkspaceInput) => Promise<void>;
  deleteWorkspace: (name: string) => void;
  openWorkspace: (name: string) => void;
  unloadWorkspace: (name: string) => void;
  resetWorkspace: (name: string, hard: boolean) => void;
  takeSnapshot: (name: string, label: string, note: string) => void;
  restoreSnapshot: (name: string, label: string) => void;
  deleteSnapshot: (name: string, label: string) => void;
  createBranch: (name: string, branch: string, from: string) => void;
  deleteBranch: (name: string, branch: string) => void;
  runQuery: (sql: string, opts?: { db?: 'main' | 'shadow' }) => Promise<QueryResult>;
  replaceTableRows: (workspace: string, schema: string, table: string, rows: Record<string, unknown>[]) => void;
  addStudioMigration: (workspace: string, name: string, sql: string) => void;
  toggleExtension: (workspace: string, extension: string) => void;
  saveConfig: (next: Config) => void;





  extractArtifacts: () => void;
  clearLogs: () => void;
  connectionUrl: (workspace: string, opts?: { branch?: string; db?: string; shadow?: boolean }) => string;
}

const StudioContext = createContext<StudioContextValue | null>(null);

export function useStudio(): StudioContextValue {
  const ctx = useContext(StudioContext);
  if (!ctx) throw new Error('useStudio must be used inside <StudioProvider>');
  return ctx;
}



const LOG_TEMPLATES: { level: LogEntry['level']; source: LogEntry['source']; text: (ws: string) => string }[] = [
  { level: 'debug', source: 'proxy', text: () => 'extended batch flushed after Sync (4 messages, 0 rewrites needed)' },
  { level: 'info', source: 'proxy', text: () => 'prepared statement pg_statements_1 virtualized as pogdb_c7_pg_statements_1' },
  { level: 'debug', source: 'runtime', text: (ws) => `workspace ${ws} epoch tick: idle, no cancel pending` },
  { level: 'info', source: 'web', text: () => 'studio GET /api/workspaces answered in 2.1 ms' },
  { level: 'warn', source: 'proxy', text: (ws) => `session held workspace lock on ${ws} for 12.4s (idle in transaction)` },
  { level: 'info', source: 'workspace', text: (ws) => `snapshot checkpoint written for ${ws} (copy-on-write pages flushed)` },
];

export function StudioProvider({ children }: { children: ReactNode }) {
  const [daemon, setDaemon] = useState<DaemonInfo>(seedDaemon);
  const [workspaces, setWorkspaces] = useState<Workspace[]>(() => clone(seedWorkspaces));
  const [config, setConfig] = useState<Config>(() => clone(seedConfig));
  const [extensions] = useState<ExtensionInfo[]>(() => clone(seedExtensions));
  const [lan, setLan] = useState<LanState>(() => clone(seedLan));
  const [logs, setLogs] = useState<LogEntry[]>(() => clone(seedLogs));
  const [history, setHistory] = useState<QueryHistoryItem[]>([]);
  const [toastItems, setToastItems] = useState<Toast[]>([]);
  const [currentWorkspaceName, setCurrentWorkspaceName] = useState<string | null>('payments-api');
  const [route, setRoute] = useState(parseHash);
  const [liveLogs, setLiveLogs] = useState(true);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);
  const [confirmDialog, setConfirmDialog] = useState<ConfirmRequest | null>(null);

  const initialTables = useRef<Record<string, TableDef[]>>(
    Object.fromEntries(seedWorkspaces.map((ws) => [ws.name, clone(ws.tables)])),
  );
  const logId = useRef(1000);
  const toastId = useRef(1);
  const logTick = useRef(0);

  useEffect(() => {
    const onChange = () => setRoute(parseHash());
    window.addEventListener('hashchange', onChange);
    return () => window.removeEventListener('hashchange', onChange);
  }, []);

  const navigate = useCallback((screen: ScreenKey, params: Record<string, string> = {}) => {
    const query = new URLSearchParams(params).toString();
    window.location.hash = `#/${screen}${query ? `?${query}` : ''}`;
    setRoute({ screen, params });
  }, []);

  const toast = useCallback((message: string, tone: Toast['tone'] = 'ok') => {
    const id = toastId.current;
    toastId.current += 1;
    setToastItems((items) => [...items, { id, message, tone }]);
    setTimeout(() => {
      setToastItems((items) => items.filter((t) => t.id !== id));
    }, 4200);
  }, []);

  const addLog = useCallback((entry: Omit<LogEntry, 'id' | 'ts'>) => {
    logId.current += 1;
    const id = logId.current;
    setLogs((items) => [...items.slice(-249), { ...entry, id, ts: new Date().toISOString() }]);
  }, []);

  // Live tail so the Logs screen feels alive (preview transport only).
  useEffect(() => {
    if (!liveLogs) return;
    const timer = window.setInterval(() => {
      const template = LOG_TEMPLATES[logTick.current % LOG_TEMPLATES.length];
      logTick.current += 1;
      const wsName = currentWorkspaceName ?? 'payments-api';
      addLog({ level: template.level, source: template.source, message: template.text(wsName) });
    }, 5200);
    return () => window.clearInterval(timer);
  }, [liveLogs, addLog, currentWorkspaceName]);

  const currentWorkspace = useMemo(
    () => workspaces.find((ws) => ws.name === currentWorkspaceName) ?? null,
    [workspaces, currentWorkspaceName],
  );

  const savedConfigToml = useMemo(() => configToToml(config), [config]);

  const selectWorkspace = useCallback((name: string | null) => {
    setCurrentWorkspaceName(name);
  }, []);

  const setBranch = useCallback(
    (branch: string) => {
      setWorkspaces((ws) =>
        ws.map((w) =>
          w.name === currentWorkspaceName
            ? { ...w, currentBranch: branch, lastUsedAt: new Date().toISOString() }
            : w,
        ),
      );
    },
    [currentWorkspaceName],
  );

  const connectionUrl = useCallback(
    (name: string, opts: { branch?: string; db?: string; shadow?: boolean } = {}) => {
      const db = opts.shadow ? `${name}~shadow` : opts.db ?? name;
      const target = opts.branch && opts.branch !== 'main' ? `${name}~${opts.branch}/${db}` : db;
      return `postgresql://postgres@${daemon.pgHost}:${daemon.pgPort}/${target}?sslmode=disable`;
    },
    [daemon.pgHost, daemon.pgPort],
  );

  const confirm = useCallback((request: ConfirmRequest) => setConfirmDialog(request), []);
  const closeConfirm = useCallback(() => setConfirmDialog(null), []);

  /* --------------------------- workspaces --------------------------- */

  const createWorkspace = useCallback(
    async (input: CreateWorkspaceInput) => {
      const sourceWs =
        input.source !== 'empty'
          ? workspaces.find((w) => w.name === (input.source === 'snapshot' ? input.snapshotOf : input.branchOf))
          : undefined;
      const nowIso = new Date().toISOString();
      const tables =
        sourceWs && input.source !== 'empty'
          ? clone(sourceWs.tables).map((t) => ({ ...t, rows: t.rows.map((r) => ({ ...r })) }))
          : [];
      const base: Workspace = {
        name: input.name,
        state: 'loading',
        createdAt: nowIso,
        lastUsedAt: nowIso,
        sizeBytes: sourceWs ? sourceWs.sizeBytes : 6_881_280,
        shared: false,
        shadowDb: config.workspace.shadow_db,
        extensions: input.extensions,
        currentBranch: 'main',
        branches: [{ name: 'main', from: '', createdAt: nowIso, sizeBytes: sourceWs ? sourceWs.sizeBytes : 6_881_280 }],
        snapshots: [],
        tables,
        enums: sourceWs ? clone(sourceWs.enums) : [],
        functions: sourceWs ? clone(sourceWs.functions) : [],
        migrations: [],
        connections: 0,
        datadir: `workspaces\\${input.name}`,
      };
      initialTables.current[input.name] = clone(tables);
      setWorkspaces((list) => [...list, base]);
      setCurrentWorkspaceName(input.name);
      setCreateOpen(false);
      addLog({ level: 'info', source: 'workspace', workspace: input.name, message: `workspace ${input.name} created (template clone, ${input.extensions.length} extensions)` });
      await delay(900);
      setWorkspaces((list) =>
        list.map((w) => (w.name === input.name ? { ...w, state: 'ready', connections: 1 } : w)),
      );
      addLog({ level: 'info', source: 'runtime', workspace: input.name, message: `workspace ${input.name} ready (initdb from template, 0.94s)` });
    },
    [addLog, config.workspace.shadow_db, workspaces],
  );

  const openWorkspace = useCallback(
    (name: string) => {
      const target = workspaces.find((w) => w.name === name);
      if (!target) return;
      if (target.state === 'ready' || target.state === 'pinned') {
        setCurrentWorkspaceName(name);
        return;
      }
      setWorkspaces((list) => list.map((w) => (w.name === name ? { ...w, state: 'loading' } : w)));
      addLog({ level: 'info', source: 'runtime', workspace: name, message: `opening workspace ${name} from snapshot (warm start)` });
      window.setTimeout(() => {
        setWorkspaces((list) =>
          list.map((w) =>
            w.name === name
              ? { ...w, state: 'ready', lastUsedAt: new Date().toISOString() }
              : w,
          ),
        );
        addLog({ level: 'info', source: 'runtime', workspace: name, message: `workspace ${name} ready (warm start 0.82s)` });
      }, 900);
      setCurrentWorkspaceName(name);
    },
    [addLog, workspaces],
  );

  const unloadWorkspace = useCallback(
    (name: string) => {
      setWorkspaces((list) =>
        list.map((w) => (w.name === name ? { ...w, state: 'unloaded', connections: 0 } : w)),
      );
      addLog({ level: 'info', source: 'workspace', workspace: name, message: `workspace ${name} unloaded on request (instance dropped, rss returned)` });
      toast(`Unloaded ${name}`, 'info');
    },
    [addLog, toast],
  );

  const deleteWorkspace = useCallback(
    (name: string) => {
      setWorkspaces((list) => {
        const next = list.filter((w) => w.name !== name);
        if (currentWorkspaceName === name) setCurrentWorkspaceName(next[0]?.name ?? null);
        return next;
      });
      addLog({ level: 'info', source: 'workspace', message: `workspace ${name} deleted (data directory removed)` });
      toast(`Deleted ${name}`, 'info');
    },
    [addLog, currentWorkspaceName, toast],
  );

  const resetWorkspace = useCallback(
    (name: string, hard: boolean) => {
      setWorkspaces((list) =>
        list.map((w) => {
          if (w.name !== name) return w;
          const freshTables = clone(initialTables.current[name] ?? w.tables);
          return {
            ...w,
            state: 'ready',
            lastUsedAt: new Date().toISOString(),
            tables: freshTables,
            snapshots: hard ? [] : w.snapshots,
            branches: hard ? [w.branches[0]] : w.branches,
            currentBranch: 'main',
            migrations: hard ? [] : w.migrations,
            extensions: hard ? [] : w.extensions,
          };
        }),
      );
      addLog({ level: 'info', source: 'workspace', workspace: name, message: `workspace ${name} reset (${hard ? 'hard: snapshots, branches and migrations dropped' : 'restored latest snapshot'})` });
      toast(hard ? `Hard reset ${name}. Snapshots and branches were dropped.` : `Reset ${name} to the latest snapshot`, 'ok');
    },
    [addLog, toast],
  );

  /* --------------------------- snapshots ---------------------------- */

  const takeSnapshot = useCallback(
    (name: string, label: string, note: string) => {
      setWorkspaces((list) =>
        list.map((w) => {
          if (w.name !== name) return w;
          const snapshot: Snapshot = {
            label,
            branch: w.currentBranch,
            createdAt: new Date().toISOString(),
            sizeBytes: w.sizeBytes,
            note: note.trim() || undefined,
          };
          return { ...w, snapshots: [snapshot, ...w.snapshots] };
        }),
      );
      addLog({ level: 'info', source: 'workspace', workspace: name, message: `snapshot ${label} captured for ${name} (copy-on-write, 18 ms)` });
      toast(`Snapshot ${label} captured`);
    },
    [addLog, toast],
  );

  const restoreSnapshot = useCallback(
    (name: string, label: string) => {
      setWorkspaces((list) =>
        list.map((w) => (w.name === name ? { ...w, state: 'loading' } : w)),
      );
      addLog({ level: 'info', source: 'runtime', workspace: name, message: `restoring ${name} from snapshot ${label}` });
      window.setTimeout(() => {
        setWorkspaces((list) =>
          list.map((w) =>
            w.name === name
              ? {
                  ...w,
                  state: 'ready',
                  lastUsedAt: new Date().toISOString(),
                  tables: clone(initialTables.current[name] ?? w.tables),
                }
              : w,
          ),
        );
        addLog({ level: 'info', source: 'workspace', workspace: name, message: `workspace ${name} restored from ${label}` });
      }, 700);
      toast(`Restored ${name} from ${label}`);
    },
    [addLog, toast],
  );

  const deleteSnapshot = useCallback(
    (name: string, label: string) => {
      setWorkspaces((list) =>
        list.map((w) =>
          w.name === name ? { ...w, snapshots: w.snapshots.filter((s) => s.label !== label) } : w,
        ),
      );
      toast(`Deleted snapshot ${label}`, 'info');
    },
    [toast],
  );

  /* ---------------------------- branches ---------------------------- */

  const createBranch = useCallback(
    (name: string, branch: string, from: string) => {
      setWorkspaces((list) =>
        list.map((w) => {
          if (w.name !== name) return w;
          return {
            ...w,
            branches: [
              ...w.branches,
              {
                name: branch,
                from,
                createdAt: new Date().toISOString(),
                sizeBytes: w.sizeBytes + 131_072,
              },
            ],
          };
        }),
      );
      addLog({ level: 'info', source: 'workspace', workspace: name, message: `branch ${branch} created from ${from}` });
      toast(`Branch ${branch} created from ${from}`);
    },
    [addLog, toast],
  );

  const deleteBranch = useCallback(
    (name: string, branch: string) => {
      setWorkspaces((list) =>
        list.map((w) => {
          if (w.name !== name) return w;
          return {
            ...w,
            currentBranch: w.currentBranch === branch ? 'main' : w.currentBranch,
            branches: w.branches.filter((b) => b.name !== branch),
          };
        }),
      );
      toast(`Deleted branch ${branch}`, 'info');
    },
    [toast],
  );

  /* ----------------------------- queries ---------------------------- */

  const runQuery = useCallback(
    async (sql: string, opts: { db?: 'main' | 'shadow' } = {}): Promise<QueryResult> => {
      const started = performance.now();
      const ws = workspaces.find((w) => w.name === currentWorkspaceName);
      const pushHistory = (item: Omit<QueryHistoryItem, 'id' | 'sql' | 'workspace' | 'db' | 'at'>) => {
        const entry: QueryHistoryItem = {
          id: randomId(),
          sql,
          workspace: currentWorkspaceName ?? '',
          db: opts.db ?? 'main',
          at: new Date().toISOString(),
          ...item,
        };
        setHistory((items) => [entry, ...items].slice(0, 80));
      };

      await delay(140 + Math.random() * 220);

      try {
        if (!ws) throw new QueryExecError('No workspace is selected.', 'P0001');
        if (ws.state === 'unloaded' || ws.state === 'loading') {
          throw new QueryExecError(
            `Workspace ${ws.name} is ${ws.state}. Open it before running queries.`,
            'P0001',
          );
        }
        const text = sql.trim().replace(/;+\s*$/, '');
        if (!text) throw new QueryExecError('Empty query.', '42601');
        const lower = text.toLowerCase();
        const durationMs = Math.max(0.4, performance.now() - started);
        const finish = (result: QueryResult): QueryResult => {
          pushHistory({ durationMs: result.durationMs, rowCount: result.rows.length, ok: true });
          return result;
        };

        if (/^select\s+1(\s+as\s+\w+)?$/.test(lower)) {
          return finish({
            columns: [{ name: '?column?', type: 'int4' }],
            rows: [[1]],
            command: 'SELECT',
            durationMs: Math.min(durationMs, 1.2),
            notices: [],
          });
        }
        if (/^select\s+version\(\)$/.test(lower)) {
          return finish({
            columns: [{ name: 'version', type: 'text' }],
            rows: [[`PostgreSQL ${daemon.postgresVersion} on x86_64-pc-windows-msvc, compiled by clang 19.1.0, 64-bit (PGlite ${daemon.pgliteVersion})`]],
            command: 'SELECT',
            durationMs,
            notices: [],
          });
        }
        if (/^select\s+current_database\(\)$/.test(lower)) {
          return finish({
            columns: [{ name: 'current_database', type: 'name' }],
            rows: [[ws.name]],
            command: 'SELECT',
            durationMs,
            notices: [],
          });
        }
        if (/^show\s+(server_version|search_path)$/.test(lower)) {
          const key = lower.endsWith('search_path') ? 'search_path' : 'server_version';
          return finish({
            columns: [{ name: key, type: 'text' }],
            rows: [[key === 'search_path' ? '"$user", public' : `18.7 (PGlite ${daemon.pgliteVersion})`]],
            command: 'SHOW',
            durationMs,
            notices: [],
          });
        }
        if (/^(begin|commit|rollback|start\s+transaction)\b/.test(lower)) {
          if (/^begin/.test(lower)) {
            throw new QueryExecError(
              'Transactions must stay on one client session. Use `pogdb sql` or an ORM client for multi-statement transactions.',
              '25001',
            );
          }
          return finish({ columns: [], rows: [], command: lower.split(/\s+/)[0].toUpperCase(), durationMs, notices: [] });
        }
        if (/^explain\b/.test(lower)) {
          return finish({
            columns: [{ name: 'QUERY PLAN', type: 'text' }],
            rows: [
              ['Limit  (cost=0.00..1.24 rows=14 width=96)'],
              ['  ->  Seq Scan on orders  (cost=0.00..1.14 rows=14 width=96)'],
            ],
            command: 'EXPLAIN',
            durationMs,
            notices: [],
          });
        }
        const fromMatch = text.match(/\bfrom\s+(?:(?:"?(\w+)"?)\.)?(?:"?(\w+)"?)/i);
        if (/^select\b/.test(lower)) {
          if (!fromMatch) {
            throw new QueryExecError('Only literal SELECTs (select 1, select version(), select current_database()) are answered in preview mode.', '42601');
          }
          const schema = fromMatch[1];
          const tableName = fromMatch[2];
          const table = ws.tables.find(
            (t) => t.name.toLowerCase() === tableName.toLowerCase() && (!schema || t.schema === schema),
          );
          if (!table) {
            throw new QueryExecError(`relation "${schema ? `${schema}.` : ''}${tableName}" does not exist`, '42P01');
          }
          const selectPart = text.slice(6, fromMatch.index !== undefined ? fromMatch.index : text.length).trim();
          const isCount = /count\s*\(\s*\*\s*\)/i.test(selectPart);
          if (isCount) {
            return finish({
              columns: [{ name: 'count', type: 'int8' }],
              rows: [[table.rows.length]],
              command: 'SELECT',
              durationMs,
              notices: [],
            });
          }
          let columns: QueryColumn[];
          if (!selectPart || selectPart === '*' || /\b\w+\.\*/.test(selectPart)) {
            columns = table.columns.map((c) => ({ name: c.name, type: c.type }));
          } else {
            const parts = selectPart.split(',').map((p) => p.trim());
            const picked: QueryColumn[] = [];
            for (const part of parts) {
              const aliasMatch = part.match(/\bas\s+"?(\w+)"?$/i);
              const expr = aliasMatch ? part.slice(0, aliasMatch.index).trim() : part;
              const colName = expr.split('.').pop()?.replaceAll('"', '') ?? '';
              const def = table.columns.find((c) => c.name === colName);
              if (def) picked.push({ name: aliasMatch ? aliasMatch[1] : def.name, type: def.type });
            }
            columns = picked.length > 0 ? picked : table.columns.map((c) => ({ name: c.name, type: c.type }));
          }
          const sourceCols = columns.map((c) => table.columns.find((d) => d.name === c.name)?.name ?? c.name);
          const rows = table.rows.slice(0, 100).map((row) => sourceCols.map((col) => (row[col] ?? null) as string | number | boolean | null));
          return finish({
            columns,
            rows,
            command: 'SELECT',
            durationMs,
            notices: [],
          });
        }
        const writeMatch = /^(insert|update|delete|create|alter|drop|truncate|comment|grant|revoke|vacuum|analyze)\b/i.exec(text);
        if (writeMatch) {
          const verb = writeMatch[1].toLowerCase();
          const command =
            verb === 'insert'
              ? 'INSERT 0 1'
              : verb === 'update' || verb === 'delete'
                ? `${verb.toUpperCase()} 1`
                : verb.toUpperCase();
          return finish({
            columns: [],
            rows: [],
            command,
            durationMs,
            notices: ['Preview mode: statement acknowledged. It is not executed against PGlite until the daemon is connected.'],
          });
        }
        throw new QueryExecError(`syntax error at or near "${text.split(/\s+/)[0]}"`, '42601');
      } catch (err) {
        const execErr =
          err instanceof QueryExecError ? err : new QueryExecError(String(err), 'XX000');
        pushHistory({ durationMs: Math.max(0.4, performance.now() - started), rowCount: 0, ok: false, error: `${execErr.message} (${execErr.code})` });
        throw execErr;
      }
    },
    [currentWorkspaceName, daemon.pgliteVersion, daemon.postgresVersion, workspaces],
  );

  /* ------------------------- data & migrations ---------------------- */

  const replaceTableRows = useCallback(
    (workspace: string, schema: string, table: string, rows: Record<string, unknown>[]) => {
      setWorkspaces((list) =>
        list.map((w) => {
          if (w.name !== workspace) return w;
          return {
            ...w,
            lastUsedAt: new Date().toISOString(),
            tables: w.tables.map((t) =>
              t.schema === schema && t.name === table
                ? { ...t, rows, rowCount: rows.length, sizeBytes: t.sizeBytes + 8192 }
                : t,
            ),
          };
        }),
      );
      addLog({ level: 'info', source: 'proxy', workspace, message: `studio saved row changes in ${schema}.${table} (${rows.length} rows on page)` });
    },
    [addLog],
  );

  const addStudioMigration = useCallback(
    (workspace: string, name: string, sql: string) => {
      const id = `studio-${String(Math.floor(Math.random() * 9000) + 1000)}`;
      const migration: Migration = {
        id,
        name,
        engine: 'studio',
        status: 'applied',
        appliedAt: new Date().toISOString(),
        durationMs: 12 + Math.floor(Math.random() * 40),
        sql,
      };
      setWorkspaces((list) =>
        list.map((w) => (w.name === workspace ? { ...w, migrations: [migration, ...w.migrations] } : w)),
      );
      addLog({ level: 'info', source: 'workspace', workspace, message: `studio migration ${name} applied` });
      toast(`Applied migration ${name}`);
    },
    [addLog, toast],
  );

  /* --------------------------- extensions --------------------------- */

  const toggleExtension = useCallback(
    (workspace: string, extension: string) => {
      const info = extensions.find((e) => e.name === extension);
      const target = workspaces.find((w) => w.name === workspace);
      if (!target) return;
      const has = target.extensions.includes(extension);
      if (!has && info && !info.bundled) {
        toast(`${extension} is not in the default bundle yet (planned for M4).`, 'error');
        return;
      }
      setWorkspaces((list) =>
        list.map((w) => {
          if (w.name !== workspace) return w;
          return {
            ...w,
            extensions: has ? w.extensions.filter((e) => e !== extension) : [...w.extensions, extension],
          };
        }),
      );
      addLog({
        level: 'info',
        source: 'workspace',
        workspace,
        message: has
          ? `DROP EXTENSION ${extension} executed on ${workspace}`
          : `CREATE EXTENSION ${extension} executed on ${workspace}`,
      });
      toast(has ? `Removed ${extension} from ${workspace}` : `Installed ${extension} in ${workspace}`);
    },
    [addLog, extensions, toast, workspaces],
  );

  /* ------------------------------ config ---------------------------- */

  const saveConfig = useCallback(
    (next: Config) => {
      setConfig(next);
      addLog({ level: 'info', source: 'web', message: 'config.toml saved from studio (atomic write + reload)' });
      toast('Saved config.toml');
    },
    [addLog, toast],
  );

  /* ------------------------------- LAN ------------------------------ */

  useEffect(() => {
    let live = true;
    const refresh = async () => {
      try {
        const res = await fetch("/api/lan", { cache: "no-store" });
        if (!res.ok) return;
        const data = await res.json();
        if (live) {
          setLan(prev => ({...prev, enabled: data.enabled, mdnsName: data.host.slice(0,-6), lanAddress: data.host}));
          setDaemon(prev => ({...prev, lanListeners: data.enabled}));
        }
      } catch { /* offline */ }
    };
    void refresh();
    const timer = window.setInterval(refresh, 5000);
    window.addEventListener("lanchange", refresh);
    return () => { live=false; window.clearInterval(timer); window.removeEventListener("lanchange", refresh); };
  }, []);

  /* ---------------------------- doctor etc -------------------------- */

  const extractArtifacts = useCallback(() => {
    setDaemon((d) => ({ ...d, artifactsInstalled: true }));
    addLog({ level: 'info', source: 'daemon', message: 'bundled PGlite artifacts verified (pglite.wasm, initdb.wasm, pglite.data)' });
    toast('3 bundled artifacts verified and extracted');
  }, [addLog, toast]);

  const clearLogs = useCallback(() => setLogs([]), []);

  const value = useMemo<StudioContextValue>(
    () => ({
      previewMode: PREVIEW_MODE,
      daemon,
      workspaces,
      config,
      savedConfigToml,
      extensions,
      lan,
      logs,
      history,
      toastItems,
      currentWorkspaceName,
      currentWorkspace,
      screen: route.screen,
      params: route.params,
      liveLogs,
      paletteOpen,
      createOpen,
      confirmDialog,
      navigate,
      selectWorkspace,
      setBranch,
      setLiveLogs,
      setPaletteOpen,
      setCreateOpen,
      closeConfirm,
      confirm,
      toast,
      createWorkspace,
      deleteWorkspace,
      openWorkspace,
      unloadWorkspace,
      resetWorkspace,
      takeSnapshot,
      restoreSnapshot,
      deleteSnapshot,
      createBranch,
      deleteBranch,
      runQuery,
      replaceTableRows,
      addStudioMigration,
      toggleExtension,
      saveConfig,





      extractArtifacts,
      clearLogs,
      connectionUrl,
    }),
    [
      addStudioMigration,
      clearLogs,
      closeConfirm,
      config,
      confirm,
      connectionUrl,
      createBranch,
      createWorkspace,
      currentWorkspace,
      currentWorkspaceName,
      daemon,
      deleteBranch,
      deleteSnapshot,
      deleteWorkspace,


      extractArtifacts,
      extensions,
      history,
      lan,
      liveLogs,
      logs,
      navigate,

      openWorkspace,
      paletteOpen,
      replaceTableRows,
      resetWorkspace,
      restoreSnapshot,

      route.params,
      route.screen,
      runQuery,
      savedConfigToml,
      saveConfig,
      selectWorkspace,
      setBranch,
      takeSnapshot,
      toast,
      toastItems,
      toggleExtension,

      unloadWorkspace,
      workspaces,
    ],
  );

  return <StudioContext.Provider value={value}>{children}</StudioContext.Provider>;
}


