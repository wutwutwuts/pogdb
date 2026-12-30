<img src="assets/icon.svg" width="56" height="56" alt="pogdb">

# pogdb

A single-binary PostgreSQL database for local development, demos, and tests.

It embeds PGlite 0.5.17 (PostgreSQL 18.7 WASM) inside a Rust binary via Wasmtime 52, along with a Postgres wire gateway, a built-in web UI, and optional LAN sharing. Nothing else needs to be installed to run it.

## Usage

On Windows, double-click `pogdb.exe` or run `pogdb up`. Point your app at the same URL every time:

```env
DATABASE_URL=postgresql://postgres@127.0.0.1:6767/postgres?sslmode=disable
```

- Postgres: `127.0.0.1:6767`
- Studio: `http://127.0.0.1:58008`

Double-clicking starts the database privately and shows a menu in the same
window. Local connections work immediately, even before answering the prompt.
Type a choice and press Enter.

- **1** or **Enter** keeps the database local. **S** stops sharing.
- **2** or **L** selects a workspace on its main branch and starts LAN setup.
  Choose a private IPv4 address, username and PostgreSQL TLS mode. Leave
  the password blank to generate one. **P** displays the active password.
- The next time you select that workspace, press Enter to confirm the saved
  settings, **E** to edit or **C** to cancel. Sharing never starts automatically.

The menu and Studio share per-workspace settings in `lan.json`. Remembering
a password is optional and uses Windows DPAPI for the current Windows user.
After moving the workspace to another account or machine, edit the settings
and choose a new password. Starting a new share without remembering its
password clears the saved password. Temporary databases do not save settings.
Use `pogdb up` for a non-interactive launch.

Press `Ctrl+C` to stop. If either port is already in use, `pogdb` exits with an error instead of picking another port.

### Storage and upgrades

The default workspace lives in `~/.pogdb/workspaces/default/`. Set `POGDB_HOME` to change the root. PogDB loads the database into RAM, appends changes to `changes.log` and periodically merges them into `cluster.zst`. Copying just the image can lose recent commits. Use `pogdb snapshot default` while running, or stop PogDB and copy the whole workspace.

**Before upgrading**, stop the old binary and back up the whole workspace. Opening a legacy workspace automatically upgrades its storage format. PogDB keeps the old image in `snapshots/before-upgrade/`. Older binaries cannot read the new format. To roll back, restore the backup into a separate directory and point the old binary there. The backup excludes writes made after the upgrade.

```powershell
.\pogdb.exe up --portable    # keep everything in .pogdb next to the binary
.\pogdb.exe up --ephemeral   # temporary in-memory database
```

## CLI

```powershell
pogdb status [--json]
pogdb ls
pogdb url <name> [--branch <b>]
pogdb link [name]                # writes .pogdb.toml in the current directory
pogdb run [name] -- <cmd...>     # runs <cmd> with DATABASE_URL set
pogdb create <name>              # optional --from-snapshot / --from-branch
pogdb snapshot <ws> [label]
pogdb branch <ws> <branch>
pogdb restore <ws> <label>       # saves before-restore-<timestamp> first
pogdb reset <ws> [--hard]        # saves before-reset-<timestamp> unless --hard
pogdb rm <name> [--force]
pogdb sql <ws> [query | --file]
pogdb shell <ws>
pogdb logs [--follow]
pogdb doctor [--json] [--extract]
```

## Multiple projects on one port

Start PogDB once and create each persistent workspace once. In another terminal run

```powershell
pogdb create helpdesk
pogdb create inventory
pogdb url helpdesk
pogdb url inventory
```

Connect local apps simultaneously to `postgresql://postgres@127.0.0.1:6767/helpdesk?sslmode=disable`
and `postgresql://postgres@127.0.0.1:6767/inventory?sslmode=disable`.
Each workspace has its own data, extensions, writer and transaction queue. A branch
uses `/helpdesk~feature`. Both `/postgres` and `/default` address the default workspace.
Unknown local databases return SQLSTATE `3D000`.

Direct SQL queries through the gateway report the workspace name in
`current_database()` and `current_catalog`. Both `/postgres` and `/default` return
`default`. A connection to `/helpdesk~feature` returns `helpdesk`. Temporary Prisma
shadow databases use their own names.

Direct queries also report the connection identity for `current_user`,
`session_user`, `current_role` and `user`. LAN clients and remote Studio use
the authenticated sharing username. Loopback clients supply a startup user
without authentication. Local Studio and CLI use `postgres`. These names
are for display and query compatibility only. They do not create PostgreSQL
roles, enforce permissions, track role changes or provide row-level security.

For discovery, simple and extended queries using `FROM pg_database` or
`JOIN pg_catalog.pg_database` see persistent workspaces at parse time. LAN
clients see only the shared workspace. Other rows use synthetic OIDs and
inherit metadata from the local engine. Reprepare catalog queries after
creating or removing a workspace. Stored routines, views and engine-internal
queries can still report the physical name `postgres`. Doctor reports PGlite.

Open a workspace in Studio to browse it or copy its URL. This leaves local
connections on their original databases. LAN sharing exposes only the selected
workspace. Stop sharing before changing that selection. Disconnect clients of
the affected database before restore or reset.

## Extensions

Studio lists 25 installable extensions and the built-in PL/pgSQL language. Search by name or description and filter by installation status. Installations apply to the active database. Installing `earthdistance` from Studio also installs its `cube` dependency.

- Indexing and storage inspection — `bloom`, `btree_gin`, `btree_gist`, `pg_freespacemap`, `pg_visibility`
- Text search — `citext`, `dict_int`, `dict_xsyn`, `fuzzystrmatch`, `pg_trgm`, `unaccent`
- Data types and functions — `hstore`, `intarray`, `isn`, `lo`, `ltree`, `pgcrypto`, `seg`, `tablefunc`, `uuid-ossp`
- Spatial queries and sampling — `cube`, `earthdistance`, `postgis`, `tsm_system_rows`, `tsm_system_time`

### PostGIS

Install the core extension separately in each workspace through Studio's
Extensions tab or run the following in the selected project's SQL editor.

```sql
CREATE EXTENSION IF NOT EXISTS postgis;
SELECT PostGIS_Version(), ST_AsText(ST_Transform(ST_SetSRID(ST_Point(1, 2), 4326), 3857));
```

First use compiles a large WebAssembly module and can temporarily increase
memory use and latency. The binary embeds the PostGIS 3.6.2 core module and
PROJ database from `@electric-sql/pglite-postgis@0.2.17`. Raster, topology,
and TIGER geocoder are excluded. See the [upstream license](third-party/pglite-postgis-LICENSE.txt).

## Studio & LAN sharing

Open `http://127.0.0.1:58008` to see active connections, browse tables and schema, run SQL (`Ctrl+Enter`), manage snapshots/branches, and toggle LAN sharing. The frontend is built from `web/` and embedded into the binary.

Select SQL and press Ctrl+Enter (Cmd+Enter on macOS) to run just the selection. With no selection the entire script runs in a new session. Include transaction boundaries in that run. Use Stop to request cancellation. History holds the last 20 distinct runs in memory while the editor stays mounted.

Choose a statement in Results. Studio loads up to 10,000 rows per statement and displays 100 per page. The limit controls the displayed response, not the engine's work. Use SQL `LIMIT` for large tables. Filtering, text sorting, copying and CSV export apply across all loaded pages of the chosen result. Use SQL `ORDER BY` for database type and collation rules. Click a cell to inspect or copy its full value.

Schema can create a table in `public` with an identity primary key or add a column to a selected table. Review the generated SQL before applying it. ER diagram shows foreign key pairs and primary keys from the first 500 catalog entries. Use Tables to inspect unrelated tables. Table data lets you insert rows with database defaults and edit a value or set it to SQL NULL.

Migrations records scripts in `public.pogdb_migrations`. Leave transaction control to Studio. Try changes on a branch first. Snapshots belong to the active branch and restoring creates a safety snapshot.

LAN sharing is off by default. Turn it on in Studio or via CLI:

```powershell
pogdb lan status
pogdb lan rename my-laptop
pogdb lan on [--ip 192.168.1.10]
pogdb lan pair
pogdb discover
pogdb lan off
```

- Announces `<hostname>-pogdb.local` over mDNS (`_pogdb._tcp.local.`) with a UDP broadcast beacon fallback on port `53535`.
- Shared Studio uses HTTPS on port 58008 even when PostgreSQL TLS is off.
  HTTP links redirect to HTTPS. Use the IPv4 link if the machine name does
  not resolve. A new self-signed certificate is created for each sharing
  session. Compare its SHA-256 fingerprint with the host before signing in.
  The local Studio stays at `http://127.0.0.1:58008`.
- The PostgreSQL TLS toggle controls database connections only. Use
  `verify-full` with the downloaded certificate when enabled.
- Username defaults to `postgres` and can be changed; leaving password blank generates a random one.
- Remote clients are blocked from `/api/lan` (`403 Forbidden`).

## ORM compatibility

The isolated tests in `tests/orm.cjs` use a database named `default`. They cover Knex column discovery, Objection.js reads, MikroORM 6 schema updates, repeated Sequelize 6 foreign key sync, TypeORM synchronization, Kysely introspection, Drizzle transactions and postgres.js prepared queries. Optional Prisma 6 coverage uses the generated client for `tests/soak.prisma`. These are specific workflows, not certification of every driver or migration mode.

Tested against `target/release/pogdb.exe`:

- **Drizzle** — `generate`, `migrate`, `push --force`, CRUD, joins, upsert, transactions, concurrent `Promise.all`
- **Prisma 6** (`6.19.3`) — `generate`, `migrate dev`, `migrate status`, `db push`, CRUD, `P2002`, `upsert`, `createMany`, `aggregate`, `$queryRaw`, `$transaction`
- **Prisma 7** (`7.10.1`, `@prisma/adapter-pg`) — `generate`, `migrate dev`, `migrate status`, CRUD, `P2002`, `upsert`, `createMany`, `aggregate`, `$queryRaw`, `$transaction`

`CREATE DATABASE` / `DROP DATABASE` spin up and drop temporary in-memory PGlite instances (up to 4 at once), so `prisma migrate dev` works without setting `shadowDatabaseUrl`.

## Build & test

Requires Rust (MSVC on Windows) and Node.js (for `web/`):

```powershell
cd web
npm install
npm run typecheck
npm run build
cd ..

cargo test --workspace
cargo build --release -p pogdb-cli
```

Integration tests (using `pg` as a test client only):

```powershell
npm install --prefix target/portable-test --no-save pg@8
$env:NODE_PATH = (Resolve-Path target/portable-test/node_modules).Path
node tests/portable.cjs target/release/pogdb.exe
node tests/pool.cjs target/release/pogdb.exe
node tests/projects.cjs target/release/pogdb.exe
node tests/compat.cjs target/release/pogdb.exe
node tests/launch.cjs target/release/pogdb.exe
node tests/lan.cjs target/release/pogdb.exe
node tests/launcher.cjs target/release/pogdb.exe
node tests/studio.cjs target/release/pogdb.exe
$env:POGDB_SLOW = '1'  # include long queries and idle transactions
node tests/reliability.cjs target/release/pogdb.exe
python tests/shutdown.py target/release/pogdb.exe

# ORM and headless Chrome tests (local Chrome required)
npm install --prefix target/pro-tools --no-save pg@8 knex@3 objection@3 @mikro-orm/core@6 @mikro-orm/postgresql@6 sequelize@6 typeorm@0.3 kysely@0.28 drizzle-orm@0.45 postgres@3 playwright
$env:NODE_PATH = (Resolve-Path target/pro-tools/node_modules).Path
node tests/orm.cjs target/release/pogdb.exe
node tests/editor.cjs target/release/pogdb.exe
node tests/pages.cjs target/release/pogdb.exe
```

## Caveats

- Intended for local dev, demos, and tests — not production.
- Each workspace has one writer. An idle transaction can be disconnected after 30 seconds of inactivity when another client needs the backend. Use `SET statement_timeout = '5s'` or your driver's cancel action to interrupt a running query.
- Each engine uses 16 MB of shared buffers. Active workspaces also hold their data in RAM. Large databases can still consume substantial memory.
- Parallel workers and logical replication are unavailable. `CREATE SUBSCRIPTION` returns an SQL error. Session-level advisory locks and temporary tables across client switches have limited support.
- Built and tested on Windows x64; macOS and Linux release builds aren't set up yet.

## Docs

- [DESIGN.md](DESIGN.md)
- [PLAN.md](PLAN.md)
- [Development roadmap](docs/ROADMAP.md)

## License

[Apache License 2.0](LICENSE)
