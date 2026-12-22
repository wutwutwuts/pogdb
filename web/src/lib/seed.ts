import type {
  Config,
  DaemonInfo,
  ExtensionInfo,
  LanState,
  LogEntry,
  TableDef,
  Workspace,
} from './types';

const now = Date.now();
const minsAgo = (m: number) => new Date(now - m * 60_000).toISOString();
const daysAgo = (d: number) => new Date(now - d * 86_400_000).toISOString();

export const seedDaemon: DaemonInfo = {
  version: '0.0.1',
  pgliteVersion: '0.5.17',
  postgresVersion: '18.7',
  pid: 24188,
  startedAt: minsAgo(412),
  pgHost: '127.0.0.1',
  pgPort: 6767,
  uiHost: '127.0.0.1',
  uiPort: 58008,
  home: 'C:\\Users\\ttt12\\.pogdb',
  configPath: 'C:\\Users\\ttt12\\.pogdb\\config.toml',
  artifactsInstalled: true,
  artifacts: [
    {
      name: 'pglite.wasm',
      size: 9118807,
      compressedSize: 3016554,
      sha256: '2a5dccbcdf80f54ef9c6333732251e176ffbcbdba59d63c01501263611a053ea',
    },
    {
      name: 'initdb.wasm',
      size: 298788,
      compressedSize: 129226,
      sha256: '0aac6ef715908003eb53fb354f603e7a5e8aa72ab48018633565f889f42335c1',
    },
    {
      name: 'pglite.data',
      size: 6241295,
      compressedSize: 1509239,
      sha256: 'e65074d978d05ac408d5aa157930d4fd458879fdd62ba85d8a9e885b933de8fa',
    },
  ],
  wasmtimeCache: 'not compiled yet (M0.3)',
  lanListeners: false,
};

export const seedConfig: Config = {
  server: {
    pg_host: '127.0.0.1',
    pg_port: 6767,
    ui_host: '127.0.0.1',
    ui_port: 58008,
    idle_timeout: '15m',
    max_open_workspaces: 4,
  },
  workspace: {
    extensions: ['pgcrypto', 'uuid-ossp', 'pg_trgm'],
    shadow_db: true,
  },
  lan: {
    enabled: false,
    mdns: true,
    broadcast_fallback: true,
    port: 53535,
    require_tls: true,
  },
  clone: {
    method: 'auto',
  },
};

export const seedExtensions: ExtensionInfo[] = [
  { name: 'pgcrypto', version: '1.3', description: 'Cryptographic functions: gen_random_uuid, digest, hmac, pgp_sym_encrypt.', bundled: true },
  { name: 'uuid-ossp', version: '1.1', description: 'UUID generation functions (uuid_generate_v4 and friends).', bundled: true },
  { name: 'pg_trgm', version: '1.6', description: 'Trigram matching for fast LIKE/ILIKE and similarity search, with GIN/GiST indexes.', bundled: true },
  { name: 'hstore', version: '1.8', description: 'Key/value pairs stored in a single Postgres value.', bundled: true },
  { name: 'citext', version: '1.6', description: 'Case-insensitive text type.', bundled: true },
  { name: 'pgvector', version: '0.8', description: 'Vector similarity search with HNSW and IVFFlat indexes.', bundled: false, note: 'Not in the default bundle. On-demand build lands in M4.' },
  { name: 'postgis', version: '3.6', description: 'Spatial types, indexes and functions.', bundled: false, note: 'Large build. Planned for M4 on demand.' },
];

function customersTable(): TableDef {
  return {
    schema: 'public',
    name: 'customers',
    kind: 'table',
    rowCount: 9,
    sizeBytes: 96_256,
    columns: [
      { name: 'id', type: 'uuid', nullable: false, default: 'gen_random_uuid()', primaryKey: true },
      { name: 'email', type: 'citext', nullable: false },
      { name: 'full_name', type: 'text', nullable: false },
      { name: 'country', type: 'bpchar(2)', nullable: false },
      { name: 'plan', type: 'plan_tier', nullable: false, default: "'free'" },
      { name: 'created_at', type: 'timestamptz', nullable: false, default: 'now()' },
    ],
    indexes: [
      { name: 'customers_pkey', definition: 'PRIMARY KEY (id)', unique: true },
      { name: 'customers_email_key', definition: 'UNIQUE (email)', unique: true },
      { name: 'customers_country_idx', definition: 'btree (country)' },
    ],
    constraints: [
      { name: 'customers_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' },
      { name: 'customers_email_key', kind: 'unique', definition: 'UNIQUE (email)' },
      { name: 'customers_country_check', kind: 'check', definition: 'CHECK (char_length(country) = 2)' },
    ],
    rows: [
      { id: '0f8fad5b-d9cb-469f-a165-70867728950e', email: 'tomas@lindgren.se', full_name: 'Tomas Lindgren', country: 'SE', plan: 'team', created_at: daysAgo(164) },
      { id: '7c9e6679-7425-40de-944b-e07fc1f90ae7', email: 'amara@okafor.ng', full_name: 'Amara Okafor', country: 'NG', plan: 'starter', created_at: daysAgo(131) },
      { id: '3f2a1c40-58d4-4a7e-b70c-5f0e9b2c7d11', email: 'kenji.watanabe@example.jp', full_name: 'Kenji Watanabe', country: 'JP', plan: 'enterprise', created_at: daysAgo(118) },
      { id: '9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d', email: 'lucia.ferrer@example.es', full_name: 'Lucía Ferrer', country: 'ES', plan: 'team', created_at: daysAgo(97) },
      { id: 'a4c8e2f1-6b3d-4f5a-8e7c-9d0b1a2c3d4e', email: 'noor.haddad@example.jo', full_name: 'Noor Haddad', country: 'JO', plan: 'free', created_at: daysAgo(74) },
      { id: 'b5d9f3a2-7c4e-4a6b-9f8d-0e1c2b3d4e5f', email: 'elias.brandt@example.de', full_name: 'Elias Brandt', country: 'DE', plan: 'starter', created_at: daysAgo(58) },
      { id: 'c6ea04b3-8d5f-4b7c-a09e-1f2d3c4e5f60', email: 'mei-ling.chen@example.sg', full_name: 'Mei-Ling Chen', country: 'SG', plan: 'enterprise', created_at: daysAgo(39) },
      { id: 'd7fb15c4-9e60-4c8d-b1af-203e4d5f6071', email: 'diego.salazar@example.mx', full_name: 'Diego Salazar', country: 'MX', plan: 'team', created_at: daysAgo(22) },
      { id: 'e80c26d5-af71-4d9e-c2b0-314f5e607182', email: 'freya.nilsen@example.no', full_name: 'Freya Nilsen', country: 'NO', plan: 'free', created_at: daysAgo(6) },
    ],
  };
}

function subscriptionsTable(): TableDef {
  return {
    schema: 'public',
    name: 'subscriptions',
    kind: 'table',
    rowCount: 6,
    sizeBytes: 49_152,
    columns: [
      { name: 'id', type: 'uuid', nullable: false, default: 'gen_random_uuid()', primaryKey: true },
      { name: 'customer_id', type: 'uuid', nullable: false, references: 'customers(id)' },
      { name: 'plan', type: 'plan_tier', nullable: false },
      { name: 'status', type: 'text', nullable: false },
      { name: 'price_cents', type: 'int4', nullable: false },
      { name: 'current_period_end', type: 'timestamptz', nullable: false },
      { name: 'cancel_at_period_end', type: 'bool', nullable: false, default: 'false' },
    ],
    indexes: [
      { name: 'subscriptions_pkey', definition: 'PRIMARY KEY (id)', unique: true },
      { name: 'subscriptions_customer_idx', definition: 'btree (customer_id)' },
      { name: 'subscriptions_active_idx', definition: "btree (status) WHERE status = ANY (ARRAY['active', 'trialing'])" },
    ],
    constraints: [
      { name: 'subscriptions_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' },
      { name: 'subscriptions_customer_fkey', kind: 'fk', definition: 'FOREIGN KEY (customer_id) REFERENCES customers(id) ON DELETE CASCADE' },
      { name: 'subscriptions_price_check', kind: 'check', definition: 'CHECK (price_cents >= 0)' },
    ],
    rows: [
      { id: '1a2b3c4d-1111-4a1b-8c2d-000000000001', customer_id: '0f8fad5b-d9cb-469f-a165-70867728950e', plan: 'team', status: 'active', price_cents: 4900, current_period_end: daysAgo(-12), cancel_at_period_end: false },
      { id: '1a2b3c4d-2222-4a1b-8c2d-000000000002', customer_id: '7c9e6679-7425-40de-944b-e07fc1f90ae7', plan: 'starter', status: 'active', price_cents: 1900, current_period_end: daysAgo(-4), cancel_at_period_end: false },
      { id: '1a2b3c4d-3333-4a1b-8c2d-000000000003', customer_id: '3f2a1c40-58d4-4a7e-b70c-5f0e9b2c7d11', plan: 'enterprise', status: 'active', price_cents: 24900, current_period_end: daysAgo(-27), cancel_at_period_end: false },
      { id: '1a2b3c4d-4444-4a1b-8c2d-000000000004', customer_id: '9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d', plan: 'team', status: 'past_due', price_cents: 4900, current_period_end: daysAgo(3), cancel_at_period_end: false },
      { id: '1a2b3c4d-5555-4a1b-8c2d-000000000005', customer_id: 'b5d9f3a2-7c4e-4a6b-9f8d-0e1c2b3d4e5f', plan: 'starter', status: 'trialing', price_cents: 1900, current_period_end: daysAgo(-9), cancel_at_period_end: true },
      { id: '1a2b3c4d-6666-4a1b-8c2d-000000000006', customer_id: 'c6ea04b3-8d5f-4b7c-a09e-1f2d3c4e5f60', plan: 'enterprise', status: 'canceled', price_cents: 24900, current_period_end: daysAgo(18), cancel_at_period_end: false },
    ],
  };
}

function ordersTable(): TableDef {
  return {
    schema: 'public',
    name: 'orders',
    kind: 'table',
    rowCount: 14,
    sizeBytes: 147_456,
    columns: [
      { name: 'id', type: 'uuid', nullable: false, default: 'gen_random_uuid()', primaryKey: true },
      { name: 'customer_id', type: 'uuid', nullable: false, references: 'customers(id)' },
      { name: 'status', type: 'order_status', nullable: false, default: "'pending'" },
      { name: 'amount_cents', type: 'int4', nullable: false },
      { name: 'currency', type: 'bpchar(3)', nullable: false, default: "'USD'" },
      { name: 'note', type: 'text', nullable: true },
      { name: 'created_at', type: 'timestamptz', nullable: false, default: 'now()' },
    ],
    indexes: [
      { name: 'orders_pkey', definition: 'PRIMARY KEY (id)', unique: true },
      { name: 'orders_customer_id_created_at_idx', definition: 'btree (customer_id, created_at DESC)' },
      { name: 'orders_status_idx', definition: 'btree (status)' },
    ],
    constraints: [
      { name: 'orders_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' },
      { name: 'orders_customer_fkey', kind: 'fk', definition: 'FOREIGN KEY (customer_id) REFERENCES customers(id)' },
      { name: 'orders_amount_check', kind: 'check', definition: 'CHECK (amount_cents > 0)' },
    ],
    rows: [
      { id: 'aa000001-0000-4000-8000-000000000001', customer_id: '0f8fad5b-d9cb-469f-a165-70867728950e', status: 'paid', amount_cents: 4900, currency: 'USD', note: null, created_at: daysAgo(14) },
      { id: 'aa000001-0000-4000-8000-000000000002', customer_id: '7c9e6679-7425-40de-944b-e07fc1f90ae7', status: 'paid', amount_cents: 1900, currency: 'USD', note: null, created_at: daysAgo(13) },
      { id: 'aa000001-0000-4000-8000-000000000003', customer_id: '3f2a1c40-58d4-4a7e-b70c-5f0e9b2c7d11', status: 'paid', amount_cents: 24900, currency: 'USD', note: 'Annual seat block', created_at: daysAgo(12) },
      { id: 'aa000001-0000-4000-8000-000000000004', customer_id: '9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d', status: 'failed', amount_cents: 4900, currency: 'EUR', note: 'Card declined (insufficient funds)', created_at: daysAgo(9) },
      { id: 'aa000001-0000-4000-8000-000000000005', customer_id: 'a4c8e2f1-6b3d-4f5a-8e7c-9d0b1a2c3d4e', status: 'paid', amount_cents: 1900, currency: 'USD', note: null, created_at: daysAgo(8) },
      { id: 'aa000001-0000-4000-8000-000000000006', customer_id: 'b5d9f3a2-7c4e-4a6b-9f8d-0e1c2b3d4e5f', status: 'pending', amount_cents: 1900, currency: 'EUR', note: null, created_at: daysAgo(6) },
      { id: 'aa000001-0000-4000-8000-000000000007', customer_id: 'c6ea04b3-8d5f-4b7c-a09e-1f2d3c4e5f60', status: 'refunded', amount_cents: 24900, currency: 'SGD', note: 'Canceled within 14 days', created_at: daysAgo(21) },
      { id: 'aa000001-0000-4000-8000-000000000008', customer_id: 'd7fb15c4-9e60-4c8d-b1af-203e4d5f6071', status: 'paid', amount_cents: 4900, currency: 'USD', note: null, created_at: daysAgo(5) },
      { id: 'aa000001-0000-4000-8000-000000000009', customer_id: 'e80c26d5-af71-4d9e-c2b0-314f5e607182', status: 'pending', amount_cents: 1900, currency: 'USD', note: 'First invoice', created_at: daysAgo(2) },
      { id: 'aa000001-0000-4000-8000-000000000010', customer_id: '0f8fad5b-d9cb-469f-a165-70867728950e', status: 'paid', amount_cents: 4900, currency: 'USD', note: null, created_at: daysAgo(1) },
      { id: 'aa000001-0000-4000-8000-000000000011', customer_id: '3f2a1c40-58d4-4a7e-b70c-5f0e9b2c7d11', status: 'paid', amount_cents: 12000, currency: 'USD', note: 'Usage overage November', created_at: new Date(now - 9 * 3_600_000).toISOString() },
      { id: 'aa000001-0000-4000-8000-000000000012', customer_id: '9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d', status: 'disputed', amount_cents: 4900, currency: 'EUR', note: 'Chargeback opened', created_at: new Date(now - 5 * 3_600_000).toISOString() },
      { id: 'aa000001-0000-4000-8000-000000000013', customer_id: '7c9e6679-7425-40de-944b-e07fc1f90ae7', status: 'paid', amount_cents: 1900, currency: 'USD', note: null, created_at: new Date(now - 2 * 3_600_000).toISOString() },
      { id: 'aa000001-0000-4000-8000-000000000014', customer_id: 'd7fb15c4-9e60-4c8d-b1af-203e4d5f6071', status: 'pending', amount_cents: 4900, currency: 'USD', note: null, created_at: new Date(now - 35 * 60_000).toISOString() },
    ],
  };
}

function paymentEventsTable(): TableDef {
  return {
    schema: 'public',
    name: 'payment_events',
    kind: 'table',
    rowCount: 18,
    sizeBytes: 32_768,
    columns: [
      { name: 'id', type: 'int8', nullable: false, default: "nextval('payment_events_id_seq')", primaryKey: true },
      { name: 'order_id', type: 'uuid', nullable: false, references: 'orders(id)' },
      { name: 'kind', type: 'text', nullable: false },
      { name: 'payload', type: 'jsonb', nullable: false, default: "'{}'::jsonb" },
      { name: 'received_at', type: 'timestamptz', nullable: false, default: 'now()' },
    ],
    indexes: [
      { name: 'payment_events_pkey', definition: 'PRIMARY KEY (id)', unique: true },
      { name: 'payment_events_order_id_idx', definition: 'btree (order_id)' },
    ],
    constraints: [{ name: 'payment_events_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' }],
    rows: [
      { id: 1041, order_id: 'aa000001-0000-4000-8000-000000000014', kind: 'payment_intent.created', payload: { amount: 4900, currency: 'usd' }, received_at: new Date(now - 35 * 60_000).toISOString() },
      { id: 1042, order_id: 'aa000001-0000-4000-8000-000000000013', kind: 'charge.succeeded', payload: { amount: 1900, currency: 'usd', attempt: 1 }, received_at: new Date(now - 2 * 3_600_000).toISOString() },
      { id: 1043, order_id: 'aa000001-0000-4000-8000-000000000012', kind: 'charge.dispute.created', payload: { reason: 'fraudulent', amount: 4900 }, received_at: new Date(now - 5 * 3_600_000).toISOString() },
      { id: 1044, order_id: 'aa000001-0000-4000-8000-000000000004', kind: 'charge.failed', payload: { code: 'insufficient_funds', attempt: 2 }, received_at: daysAgo(9) },
      { id: 1045, order_id: 'aa000001-0000-4000-8000-000000000007', kind: 'charge.refunded', payload: { amount: 24900, reason: 'requested_by_customer' }, received_at: daysAgo(19) },
      { id: 1046, order_id: 'aa000001-0000-4000-8000-000000000011', kind: 'invoice.paid', payload: { amount: 12000, lines: 3 }, received_at: new Date(now - 9 * 3_600_000).toISOString() },
    ],
  };
}

function analyticsTables(): TableDef[] {
  return [
    {
      schema: 'public',
      name: 'events',
      kind: 'table',
      rowCount: 240,
      sizeBytes: 180_224,
      columns: [
        { name: 'id', type: 'bigserial', nullable: false, primaryKey: true },
        { name: 'name', type: 'text', nullable: false },
        { name: 'workspace', type: 'text', nullable: false },
        { name: 'props', type: 'jsonb', nullable: false, default: "'{}'::jsonb" },
        { name: 'occurred_at', type: 'timestamptz', nullable: false, default: 'now()' },
      ],
      indexes: [{ name: 'events_pkey', definition: 'PRIMARY KEY (id)', unique: true }],
      constraints: [{ name: 'events_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' }],
      rows: [
        { id: 1, name: 'workspace.created', workspace: 'payments-api', props: { source: 'cli' }, occurred_at: daysAgo(14) },
        { id: 2, name: 'query.executed', workspace: 'payments-api', props: { ms: 3.2, rows: 14 }, occurred_at: daysAgo(1) },
        { id: 3, name: 'snapshot.created', workspace: 'payments-api', props: { label: 'pre-stripe-webhook' }, occurred_at: daysAgo(2) },
        { id: 4, name: 'workspace.unloaded', workspace: 'storefront', props: { reason: 'idle' }, occurred_at: daysAgo(0) },
      ],
    },
    {
      schema: 'public',
      name: 'saved_queries',
      kind: 'table',
      rowCount: 3,
      sizeBytes: 16_384,
      columns: [
        { name: 'id', type: 'serial', nullable: false, primaryKey: true },
        { name: 'title', type: 'text', nullable: false },
        { name: 'sql', type: 'text', nullable: false },
      ],
      indexes: [{ name: 'saved_queries_pkey', definition: 'PRIMARY KEY (id)', unique: true }],
      constraints: [{ name: 'saved_queries_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' }],
      rows: [
        { id: 1, title: 'MRR by plan', sql: "select plan, count(*) * 19 as mrr_usd from subscriptions where status = 'active' group by plan;" },
        { id: 2, title: 'Failed charges this week', sql: "select id, amount_cents from orders where status = 'failed' and created_at > now() - interval '7 days';" },
      ],
    },
  ];
}

function storefrontTables(): TableDef[] {
  return [
    {
      schema: 'public',
      name: 'products',
      kind: 'table',
      rowCount: 42,
      sizeBytes: 64_512,
      columns: [
        { name: 'id', type: 'uuid', nullable: false, default: 'gen_random_uuid()', primaryKey: true },
        { name: 'slug', type: 'text', nullable: false },
        { name: 'title', type: 'text', nullable: false },
        { name: 'price_cents', type: 'int4', nullable: false },
        { name: 'in_stock', type: 'bool', nullable: false, default: 'true' },
      ],
      indexes: [
        { name: 'products_pkey', definition: 'PRIMARY KEY (id)', unique: true },
        { name: 'products_slug_key', definition: 'UNIQUE (slug)', unique: true },
      ],
      constraints: [
        { name: 'products_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' },
        { name: 'products_slug_key', kind: 'unique', definition: 'UNIQUE (slug)' },
      ],
      rows: [
        { id: 'f1000000-0000-4000-8000-000000000001', slug: 'linen-apron', title: 'Linen apron, charcoal', price_cents: 3800, in_stock: true },
        { id: 'f1000000-0000-4000-8000-000000000002', slug: 'pouring-kettle', title: 'Gooseneck pouring kettle', price_cents: 6400, in_stock: true },
        { id: 'f1000000-0000-4000-8000-000000000003', slug: 'stoneware-mug', title: 'Stoneware mug, set of two', price_cents: 2900, in_stock: false },
        { id: 'f1000000-0000-4000-8000-000000000004', slug: 'scale-v2', title: 'Precision scale v2', price_cents: 8900, in_stock: true },
      ],
    },
    {
      schema: 'public',
      name: 'carts',
      kind: 'table',
      rowCount: 11,
      sizeBytes: 24_576,
      columns: [
        { name: 'id', type: 'uuid', nullable: false, default: 'gen_random_uuid()', primaryKey: true },
        { name: 'session_id', type: 'text', nullable: false },
        { name: 'items', type: 'jsonb', nullable: false, default: "'[]'::jsonb" },
        { name: 'updated_at', type: 'timestamptz', nullable: false, default: 'now()' },
      ],
      indexes: [{ name: 'carts_pkey', definition: 'PRIMARY KEY (id)', unique: true }],
      constraints: [{ name: 'carts_pkey', kind: 'pk', definition: 'PRIMARY KEY (id)' }],
      rows: [
        { id: 'f2000000-0000-4000-8000-000000000001', session_id: 'sess_7f3a91', items: [{ sku: 'linen-apron', qty: 1 }], updated_at: new Date(now - 14 * 60_000).toISOString() },
        { id: 'f2000000-0000-4000-8000-000000000002', session_id: 'sess_c02b48', items: [{ sku: 'pouring-kettle', qty: 1 }, { sku: 'scale-v2', qty: 1 }], updated_at: new Date(now - 63 * 60_000).toISOString() },
      ],
    },
  ];
}

export const seedWorkspaces: Workspace[] = [
  {
    name: 'payments-api',
    state: 'ready',
    createdAt: daysAgo(21),
    lastUsedAt: minsAgo(4),
    sizeBytes: 36_962_304,
    shared: false,
    shadowDb: true,
    extensions: ['pgcrypto', 'uuid-ossp', 'pg_trgm', 'citext'],
    currentBranch: 'main',
    branches: [
      { name: 'main', from: '', createdAt: daysAgo(21), sizeBytes: 36_962_304 },
      { name: 'exp-1', from: 'main', createdAt: daysAgo(3), sizeBytes: 37_089_280 },
      { name: 'nightly', from: 'main', createdAt: daysAgo(6), sizeBytes: 36_812_800 },
    ],
    snapshots: [
      { label: 'pre-stripe-webhook', branch: 'main', createdAt: daysAgo(2), sizeBytes: 36_880_384, note: 'Before wiring the webhook handler' },
      { label: 'green-baseline', branch: 'main', createdAt: daysAgo(9), sizeBytes: 35_921_920 },
      { label: 'exp-1-before-index', branch: 'exp-1', createdAt: daysAgo(1), sizeBytes: 37_011_456, note: 'Before partial index on orders' },
    ],
    tables: [customersTable(), subscriptionsTable(), ordersTable(), paymentEventsTable()],
    enums: [
      { name: 'order_status', values: ['pending', 'paid', 'refunded', 'failed', 'disputed'] },
      { name: 'plan_tier', values: ['free', 'starter', 'team', 'enterprise'] },
    ],
    functions: [
      { name: 'set_updated_at', signature: 'trigger function, returns trigger' },
      { name: 'customer_lifetime_value', signature: '(customer uuid) returns bigint' },
    ],
    migrations: [
      { id: '20261201093000_init', name: 'init', engine: 'prisma', status: 'applied', appliedAt: daysAgo(21), durationMs: 412, sql: 'CREATE TABLE "customers" (\n  "id" UUID NOT NULL DEFAULT gen_random_uuid(),\n  "email" CITEXT NOT NULL,\n  "full_name" TEXT NOT NULL,\n  "country" CHAR(2) NOT NULL,\n  "plan" "plan_tier" NOT NULL DEFAULT \'free\',\n  "created_at" TIMESTAMPTZ NOT NULL DEFAULT now(),\n  CONSTRAINT "customers_pkey" PRIMARY KEY ("id"),\n  CONSTRAINT "customers_email_key" UNIQUE ("email")\n);' },
      { id: '20261205141500_add_subscriptions', name: 'add_subscriptions', engine: 'prisma', status: 'applied', appliedAt: daysAgo(16), durationMs: 188, sql: 'CREATE TABLE "subscriptions" (\n  "id" UUID NOT NULL DEFAULT gen_random_uuid(),\n  "customer_id" UUID NOT NULL,\n  "plan" "plan_tier" NOT NULL,\n  "status" TEXT NOT NULL,\n  "price_cents" INTEGER NOT NULL,\n  "current_period_end" TIMESTAMPTZ NOT NULL,\n  "cancel_at_period_end" BOOLEAN NOT NULL DEFAULT false,\n  CONSTRAINT "subscriptions_pkey" PRIMARY KEY ("id"),\n  CONSTRAINT "subscriptions_customer_fkey" FOREIGN KEY ("customer_id") REFERENCES "customers"("id") ON DELETE CASCADE\n);\nCREATE INDEX "subscriptions_customer_idx" ON "subscriptions"("customer_id");' },
      { id: '20261214221000_orders_note_nullable', name: 'orders_note_nullable', engine: 'prisma', status: 'applied', appliedAt: daysAgo(7), durationMs: 96, sql: 'ALTER TABLE "orders" ALTER COLUMN "note" DROP NOT NULL;' },
      { id: '20261219084500_payment_events_order_idx', name: 'payment_events_order_idx', engine: 'prisma', status: 'failed', appliedAt: daysAgo(2), durationMs: 41, error: 'ERROR: relation "payment_evenst" does not exist (42P01)', sql: 'CREATE INDEX "payment_events_order_id_idx"\n  ON "payment_evenst"("order_id");' },
      { id: 'studio-0001', name: 'add refund_queue view', engine: 'studio', status: 'applied', appliedAt: daysAgo(1), durationMs: 23, sql: 'CREATE VIEW refund_queue AS\nSELECT id, customer_id, amount_cents, currency, created_at\nFROM orders\nWHERE status = \'refunded\'\nORDER BY created_at DESC;' },
    ],
    connections: 2,
    datadir: 'workspaces\\payments-api',
  },
  {
    name: 'storefront',
    state: 'unloaded',
    createdAt: daysAgo(34),
    lastUsedAt: daysAgo(2),
    sizeBytes: 14_745_600,
    shared: true,
    shadowDb: false,
    extensions: ['pgcrypto', 'uuid-ossp'],
    currentBranch: 'main',
    branches: [{ name: 'main', from: '', createdAt: daysAgo(34), sizeBytes: 14_745_600 }],
    snapshots: [{ label: 'catalog-imported', branch: 'main', createdAt: daysAgo(30), sizeBytes: 14_680_064 }],
    tables: storefrontTables(),
    enums: [],
    functions: [],
    migrations: [
      { id: '20261117090000_init', name: 'init', engine: 'prisma', status: 'applied', appliedAt: daysAgo(34), durationMs: 274, sql: 'CREATE TABLE "products" (\n  "id" UUID NOT NULL DEFAULT gen_random_uuid(),\n  "slug" TEXT NOT NULL,\n  "title" TEXT NOT NULL,\n  "price_cents" INTEGER NOT NULL,\n  "in_stock" BOOLEAN NOT NULL DEFAULT true,\n  CONSTRAINT "products_pkey" PRIMARY KEY ("id"),\n  CONSTRAINT "products_slug_key" UNIQUE ("slug")\n);' },
    ],
    connections: 0,
    datadir: 'workspaces\\storefront',
  },
  {
    name: 'analytics-scratch',
    state: 'pinned',
    createdAt: daysAgo(4),
    lastUsedAt: minsAgo(1),
    sizeBytes: 21_299_200,
    shared: false,
    shadowDb: false,
    extensions: ['pgcrypto', 'uuid-ossp', 'pg_trgm'],
    currentBranch: 'main',
    branches: [{ name: 'main', from: '', createdAt: daysAgo(4), sizeBytes: 21_299_200 }],
    snapshots: [],
    tables: analyticsTables(),
    enums: [],
    functions: [{ name: 'rollup_daily_events', signature: '() returns table(day date, total bigint)' }],
    migrations: [],
    connections: 1,
    datadir: 'workspaces\\analytics-scratch',
  },
];

export const seedLan: LanState = {
  enabled: false,
  mdnsName: '',
  lanAddress: '',
  fingerprint: 'A7:3C:91:0E:4B:D2:66:F0',
  devices: [],
  pairing: null,
  nearby: [
    {
      name: 'loft-mac-pogdb',
      host: 'loft-mac.local',
      address: '192.168.1.31',
      version: '0.0.1',
      pgPort: 6767,
      uiPort: 58008,
      tls: true,
      sharedWorkspaces: ['storefront'],
    },
    {
      name: 'workshop-pc-pogdb',
      host: 'workshop-pc.local',
      address: '192.168.1.24',
      version: '0.0.1',
      pgPort: 6767,
      uiPort: 58008,
      tls: true,
      sharedWorkspaces: [],
    },
  ],
};

export const seedLogs: LogEntry[] = [
  { id: 1, ts: minsAgo(412), level: 'info', source: 'daemon', message: 'pogdb 0.0.1 started (pid 24188), home C:\\Users\\ttt12\\.pogdb' },
  { id: 2, ts: minsAgo(412), level: 'info', source: 'daemon', message: 'PGlite 0.5.17 (PostgreSQL 18.7) artifacts verified in bin\\pglite-0.5.17' },
  { id: 3, ts: minsAgo(411), level: 'info', source: 'proxy', message: 'listening on postgres wire 127.0.0.1:6767' },
  { id: 4, ts: minsAgo(411), level: 'info', source: 'web', message: 'studio listening on http://127.0.0.1:58008' },
  { id: 5, ts: minsAgo(215), level: 'info', source: 'workspace', message: 'workspace storefront unloaded after 15m idle (rss returned)' },
  { id: 6, ts: minsAgo(96), level: 'debug', source: 'proxy', message: 'session 41a2 claimed workspace analytics-scratch (pinned: temp table pg_temp.rollup)' },
  { id: 7, ts: minsAgo(42), level: 'info', source: 'proxy', message: 'session 41a2 released analytics-scratch after client disconnect' },
  { id: 8, ts: minsAgo(18), level: 'info', source: 'runtime', message: 'workspace payments-api opened from snapshot green-baseline (warm start 1.42s)' },
  { id: 9, ts: minsAgo(12), level: 'warn', source: 'proxy', message: 'session 8b31 waited 1.8s for workspace lock held by payments-api (idle in transaction)' },
  { id: 10, ts: minsAgo(9), level: 'info', source: 'proxy', message: 'session 8b31 acquired payments-api, 3 statements batched' },
  { id: 11, ts: minsAgo(6), level: 'error', source: 'workspace', message: 'migration 20261219084500_payment_events_order_idx failed: relation "payment_evenst" does not exist (42P01)' },
  { id: 12, ts: minsAgo(4), level: 'info', source: 'web', message: 'studio session opened from 127.0.0.1 (payments-api)' },
];

// Placeholders kept out of types: source 'workspace' is normalised by the Logs UI.

