// Shared types for the Studio. They mirror the daemon HTTP/WS contract in
// docs/webui-api.md; the mock store in lib/store.tsx stands in for the daemon
// until pogdb-web is wired to it.

export type WorkspaceState = 'ready' | 'loading' | 'unloaded' | 'pinned';

export interface ColumnDef {
  name: string;
  type: string;
  nullable: boolean;
  default?: string;
  primaryKey?: boolean;
  references?: string;
}

export interface IndexDef {
  name: string;
  definition: string;
  unique?: boolean;
}

export interface ConstraintDef {
  name: string;
  kind: 'pk' | 'fk' | 'unique' | 'check';
  definition: string;
}

export interface TableDef {
  schema: string;
  name: string;
  kind: 'table' | 'view';
  columns: ColumnDef[];
  indexes: IndexDef[];
  constraints: ConstraintDef[];
  rowCount: number;
  sizeBytes: number;
  rows: Record<string, unknown>[];
}

export interface Branch {
  name: string;
  from: string;
  createdAt: string;
  sizeBytes: number;
}

export interface Snapshot {
  label: string;
  branch: string;
  createdAt: string;
  sizeBytes: number;
  note?: string;
}

export interface Migration {
  id: string;
  name: string;
  engine: 'prisma' | 'studio';
  status: 'applied' | 'failed' | 'pending';
  appliedAt?: string;
  durationMs?: number;
  sql?: string;
  error?: string;
}

export interface LogEntry {
  id: number;
  ts: string;
  level: 'debug' | 'info' | 'warn' | 'error';
  source: 'daemon' | 'proxy' | 'runtime' | 'lan' | 'web' | 'workspace';
  workspace?: string;
  message: string;
}

export interface QueryColumn {
  name: string;
  type: string;
}

export interface QueryResult {
  columns: QueryColumn[];
  rows: (string | number | boolean | null)[][];
  command: string;
  durationMs: number;
  notices: string[];
}

export interface QueryHistoryItem {
  id: string;
  sql: string;
  workspace: string;
  db: string;
  at: string;
  durationMs: number;
  rowCount: number;
  ok: boolean;
  error?: string;
}

export interface Workspace {
  name: string;
  state: WorkspaceState;
  createdAt: string;
  lastUsedAt: string;
  sizeBytes: number;
  shared: boolean;
  shadowDb: boolean;
  extensions: string[];
  currentBranch: string;
  branches: Branch[];
  snapshots: Snapshot[];
  tables: TableDef[];
  migrations: Migration[];
  connections: number;
  datadir: string;
  enums: { name: string; values: string[] }[];
  functions: { name: string; signature: string }[];
}

export interface DaemonInfo {
  version: string;
  pgliteVersion: string;
  postgresVersion: string;
  pid: number;
  startedAt: string;
  pgHost: string;
  pgPort: number;
  uiHost: string;
  uiPort: number;
  home: string;
  configPath: string;
  artifactsInstalled: boolean;
  artifacts: { name: string; size: number; compressedSize: number; sha256: string }[];
  wasmtimeCache: string;
  lanListeners: boolean;
}

export interface Config {
  server: {
    pg_host: string;
    pg_port: number;
    ui_host: string;
    ui_port: number;
    idle_timeout: string;
    max_open_workspaces: number;
  };
  workspace: {
    extensions: string[];
    shadow_db: boolean;
  };
  lan: {
    enabled: boolean;
    mdns: boolean;
    broadcast_fallback: boolean;
    port: number;
    require_tls: boolean;
  };
  clone: {
    method: string;
  };
}

export interface Device {
  id: string;
  name: string;
  permission: 'read-only' | 'read-write';
  pairedAt: string;
  lastSeenAt: string;
}

export interface NearbyInstance {
  name: string;
  host: string;
  address: string;
  version: string;
  pgPort: number;
  uiPort: number;
  tls: boolean;
  sharedWorkspaces: string[];
}

export interface PairingCode {
  code: string;
  url: string;
  expiresAt: string;
}

export interface LanState {
  enabled: boolean;
  mdnsName: string;
  lanAddress: string;
  fingerprint: string;
  devices: Device[];
  nearby: NearbyInstance[];
  pairing: PairingCode | null;
}

export interface ExtensionInfo {
  name: string;
  version: string;
  description: string;
  bundled: boolean;
  note?: string;
}

export type ScreenKey =
  | 'overview'
  | 'sql'
  | 'schema'
  | 'data'
  | 'snapshots'
  | 'branches'
  | 'migrations'
  | 'logs'
  | 'lan'
  | 'extensions'
  | 'transfer'
  | 'doctor'
  | 'settings';

export interface ConfirmRequest {
  title: string;
  body: string;
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void;
}

export interface Toast {
  id: number;
  message: string;
  tone: 'ok' | 'info' | 'error';
}
