<img src="assets/icon.svg" width="64" height="64" alt="pogdb">

# pogdb

**Postgres On the Go** — a portable, single-binary PostgreSQL runtime for local development, demos, and automated tests.

Built in Rust with **Wasmtime 52** + **PGlite 0.5.17 (PostgreSQL 18.7 WASM)**, an embedded **pogdb Studio** WebUI, a Postgres v3 wire gateway, and optional LAN sharing. No Docker, no Node.js, and no PostgreSQL installation required to run.

## Quick start

On Windows, double-click `pogdb.exe` (or run `pogdb up`) and point your app at the same fixed URL every time:

```env
DATABASE_URL=postgresql://postgres@127.0.0.1:6767/postgres?sslmode=disable
```

| Service | Default Address |
|---|---|
| PostgreSQL wire gateway | `127.0.0.1:6767` |
| pogdb Studio (WebUI) | `http://127.0.0.1:58008` |

Press `Ctrl+C` (or close the window) to stop. Data persists in `~/.pogdb/workspaces/default/cluster.zst` (or under `POGDB_HOME` if set). If either port is already taken, `pogdb` fails fast instead of switching ports silently.

### Portable & ephemeral modes

```powershell
# Keep config, cache, and workspaces in .pogdb beside the executable
.\pogdb.exe up --portable

# Start a clean temporary in-memory database without touching saved data
.\pogdb.exe up --ephemeral
```

## ORM compatibility

Tested end-to-end against `pogdb.exe`:

| Tool | Verified workflows |
|---|---|
| **Drizzle ORM** | `generate`, `migrate`, `push --force`, CRUD, joins, upsert, batch insert, transactions, concurrent `Promise.all` |
| **Prisma 6** (`6.19.3`) | `generate`, `migrate dev` (automatic ephemeral shadow DB), `migrate status`, `db push`, CRUD, `P2002`, `upsert`, `createMany`, `aggregate`, `$queryRaw`, `$transaction` |
| **Prisma 7** (`7.10.1` + `@prisma/adapter-pg`) | `generate`, `migrate dev` (automatic ephemeral shadow DB), `migrate status`, CRUD, `P2002`, `upsert`, `createMany`, `aggregate`, `$queryRaw`, `$transaction` |

`CREATE DATABASE` / `DROP DATABASE` spawn and tear down isolated, ephemeral in-memory PGlite shadow instances automatically (capped at 4 concurrent shadow DBs), so `prisma migrate dev` works without configuring `shadowDatabaseUrl`.

## CLI commands

```powershell
pogdb status [--json]            # Show daemon, active workspace, and ports
pogdb ls                         # List saved workspaces and branch counts
pogdb url <name> [--branch <b>]  # Print connection URL
pogdb link [name]                # Bind current directory via .pogdb.toml
pogdb run [name] -- <cmd...>     # Run command with DATABASE_URL injected
pogdb create <name>              # Create workspace (optional --from-snapshot / --from-branch)
pogdb snapshot <ws> [label]      # Capture an atomic snapshot
pogdb branch <ws> <branch>       # Create a branch copy
pogdb restore <ws> <label>       # Restore snapshot (auto-saves before-restore-<ts>)
pogdb reset <ws> [--hard]        # Reset active workspace (safety snapshot unless --hard)
pogdb rm <name> [--force]        # Delete a non-default workspace
pogdb sql <ws> [query | --file]  # Run SQL against the running daemon
pogdb shell <ws>                 # Interactive SQL prompt
pogdb logs [--follow]            # View recent gateway activity logs
pogdb doctor [--json] [--extract]
```

## Workspaces, snapshots, and branches

Snapshots and branches are stored as atomic copies of `cluster.zst`:

- Restoring a snapshot automatically captures `before-restore-<timestamp>` first.
- Switching branches, restoring, or resetting requires disconnecting active clients and stopping LAN sharing.

## Embedded Studio

Open `http://127.0.0.1:58008` to inspect live client activity, browse tables/schema/indexes/constraints, run SQL (`Ctrl+Enter`), manage workspaces/branches/snapshots, and configure LAN sharing. Static assets are compiled from `web/` and embedded directly into the binary with `rust-embed`.

## LAN sharing (optional, private by default)

Enable sharing from Studio (**LAN sharing → Start sharing**) or CLI:

```powershell
pogdb lan status
pogdb lan rename my-laptop
pogdb lan on [--ip 192.168.1.10]
pogdb lan pair
pogdb discover
pogdb lan off
```

- Uses `<hostname>-pogdb.local` via mDNS (`_pogdb._tcp.local.`) with a UDP broadcast beacon fallback (port `53535`).
- Supports **optional TLS** (off by default for local dev; `verify-full` + downloadable `.crt` + SHA-256 fingerprint when enabled).
- Supports **custom username and password** (default username `postgres`; random password when left blank) with a Show/Hide toggle in Studio.
- Remote clients cannot access loopback-only `/api/lan` management endpoints (`403 Forbidden`).

## Building from source

Requires Rust (MSVC toolchain on Windows) and Node.js (to build the embedded Studio frontend):

```powershell
cd web
npm install
npm run typecheck
npm run build
cd ..

cargo test --workspace
cargo build --release -p pogdb-cli
```

## Running tests

```powershell
npm install --prefix target/portable-test --no-save pg@8
$env:NODE_PATH = (Resolve-Path target/portable-test/node_modules).Path
node tests/portable.cjs target/release/pogdb.exe
node tests/pool.cjs target/release/pogdb.exe
node tests/compat.cjs target/release/pogdb.exe
node tests/launch.cjs target/release/pogdb.exe
node tests/lan.cjs target/release/pogdb.exe
```

## Limitations

- Designed for **local development, demos, and tests** — not a production database.
- PGlite runs a single backend per workspace; queries across concurrent clients are serialized FIFO at transaction boundaries (idle-in-transaction lease timeout: 30s).
- Primarily built and verified on Windows x64; cross-platform CI/release builds for macOS and Linux are not yet configured.

## Documentation

- [DESIGN.md](DESIGN.md) — Architecture, ADRs, wire protocol, and performance design
- [PLAN.md](PLAN.md) — Toolchain notes and milestone plan

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
