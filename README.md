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

Press `Ctrl+C` (or close the window) to stop. Data is saved under `~/.pogdb/workspaces/default/cluster.zst` (or `POGDB_HOME` if set). If either port is already in use, `pogdb` exits with an error instead of picking another port.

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
pogdb create hrcore
pogdb create inventory
pogdb url hrcore
pogdb url inventory
```

Connect local apps simultaneously to `postgresql://postgres@127.0.0.1:6767/hrcore?sslmode=disable`
and `postgresql://postgres@127.0.0.1:6767/inventory?sslmode=disable`.
Each workspace has its own data, extensions, writer and transaction queue. A branch
uses `/hrcore~feature`. Both `/postgres` and `/default` address the default workspace.
Unknown local databases return SQLSTATE `3D000`.

Direct SQL queries through the gateway report the workspace name in
`current_database()` and `current_catalog`. Both `/postgres` and `/default` return
`default`. A connection to `/hrcore~feature` returns `hrcore`. Temporary Prisma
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

## PostGIS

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
```

## Caveats

- Intended for local dev, demos, and tests — not production.
- PGlite runs a single backend per workspace, so concurrent clients are serialized at transaction boundaries (idle-in-transaction timeout: 30s).
- Built and tested on Windows x64; macOS and Linux release builds aren't set up yet.

## Docs

- [DESIGN.md](DESIGN.md)
- [PLAN.md](PLAN.md)

## License

[Apache License 2.0](LICENSE)
