# pogdb — Architecture & Design (v0.2)

> **Postgres On the Go** — runtime เดียว (Rust standalone binary) ที่ฝัง **PGlite WASM** ไว้ในตัว
> แต่ละโปรเจกต์มี **Workspace** ของตัวเอง, ต่อได้ด้วย Postgres wire protocol จาก Prisma/ORM,
> มี **WebUI** และ **LAN discovery** ในตัว — ไม่ต้อง Docker, ไม่ต้องNode, ไม่ต้อง spin up Postgres ทุกครั้ง

| | |
|---|---|
| **สถานะเอกสาร** | Implemented v0.3 — Rust + Wasmtime 52 + PGlite 0.5.17/PG 18.7, Gateway `6767`, Studio `58008`, LAN mDNS + UDP beacon (cross-platform release pipeline ยังรอทำ) |
| **เปลี่ยนจาก v0.1** | ดู §1.2 |
| **เอนจิน** | PGlite (PostgreSQL compiled to WASM) — ปรับประสิทธิภาพที่ชั้น host/VFS/ scheduler ภายนอก ไม่แก้ source Postgres |
| **ของเดิม** | Node/TS + PGlite + `@electric-sql/pglite-socket` |
| **ของใหม่** | Rust standalone binary (single executable), WebUI + LAN broadcast ในตัว |

---

## 1. TL;DR

### 1.1 ข้อกำหนดที่ล็อกแล้ว (จากผู้ใช้)

1. **Engine = PGlite WASM** — เราไม่โหลด source Postgres มาเขียนใหม่; สิ่งที่เรา "ปรับแต่งเพิ่มประสิทธิภาพ" อยู่ **ข้างนอก** (WASM host, VFS, protocol multiplexer, persistence, snapshot)
2. **Workspace แยกต่อโปรเจกต์** — แต่ละโปรเจกต์มี workspace ของตัวเอง (ไม่ใช่ shared cluster + database-per-project แบบ v0.1)
3. **CI ไม่จำเป็นใน v1**
4. **ORM compatibility 95–100%** — Prisma และ ORM อื่น ๆ ต้องใช้ได้จริง ไม่ใช่แค่ "ผ่านบางเคส"
5. **มี WebUI ในตัว**
6. **มี local network broadcast ในตัว**
7. **Rust standalone binary**

### 1.2 การตัดสินใจหลัก (ADR summary)

| # | หัวข้อ | ข้อสรุป | เอกสาร |
|---|---|---|---|
| 001 | WASM host | **Wasmtime + Rust host layer เอง** (อ้างอิงแนวทาง `pglite-oxide` / `pglite-go`), ต่อ PGlite ผ่าน protocol hook + Rust VFS — ไม่มี JS runtime | §4 |
| 002 | Workspace | **1 โปรเจกต์ = 1 workspace directory** (PGlite cluster ของตัวเอง) + virtual DB (เช่น shadow DB) ภายใต้ workspace | §5 |
| 003 | Multi-connection | **Session Scheduler ของเราเอง** (ไม่ใช้ `pglite-socket`): batch atomicity, statement/portal name virtualization, session-state reset ระหว่างสลับ client, pin เฉพาะ session ที่ใช้ temp table/LISTEN | §6 |
| 004 | ORM compat | **Virtual databases + shadow workspace + prepared-statement namespacing** ทำให้ Prisma `migrate dev`/`db push`/CRUD/transactions ใช้งานได้; มี compat harness วัดผล 95–100% | §7 |
| 005 | Performance layer | Direct protocol bridge (ไม่ผ่าน JS), Rust VFS + write-behind + CoW snapshot, AOT cache (`.cwasm`), template cluster clone, zero-copy buffers, idle unload | §8 |
| 006 | Snapshots/branches | In-memory CoW page snapshot (ms) + disk snapshot/clone; branch = workspace clone | §9 |
| 007 | WebUI | Embedded HTTP server (axum) + static assets (`rust-embed`) + WS; query editor, schema browser, workspace/snapshot/LAN management; pairing token | §10 |
| 008 | LAN | **mDNS (`_pogdb._tcp.local`) + UDP broadcast fallback**, pairing code + device token, Postgres wire บน LAN ต้อง **SCRAM-SHA-256 + TLS** และเฉพาะ workspace ที่ตั้ง `shared = true` | §11 |

> ⚠️ Decision สำคัญที่ยังรอ confirm: WebUI scope, LAN default state, การเลือก build บน `pglite-oxide`/`libpglite` หรือเขียน host layer เอง — ดู §19

---

## 2. ปัญหา, เป้าหมาย, ไม่ใช่เป้าหมาย

### ปัญหา

1. ต้อง spin up Postgres ทุกครั้งที่เริ่ม dev — Docker compose/container ช้า กิน RAM หนัก และ state ต้องจัดการเอง
2. หลายโปรเจกต์ในเครื่องเดียวต้องแยก DB/instance ไม่ให้ปนกัน
3. PGlite (ของเดิม) เบาและเริ่มเร็ว แต่ **single-session**: รับได้ทีละ connection, `pglite-socket` มีบั๊กจริงเมื่อหลาย connection ใช้พร้อมกัน (interleave ของ extended-protocol batch, คิวค้างถาวรหลัง error ครั้งเดียว — ดู electric-sql/pglite #1046, #1181, #958) ทำให้ ORM ที่เปิด pool หลาย connection ใช้ไม่ได้994%
4. ไม่มีที่ดูข้อมูล/จัดการ DB ในตัว — ต้องเปิด DataGrip/TablePlus/psql แยก
5. อยากให้เครื่องอื่นในวง LAN (มือถือ, แท็บเล็ต, เครื่องเพื่อนร่วมทีม) ค้นหา/ต่อได้ง่าย แต่ไม่อยากเปิด DB โล่ง ๆ ให้ทั้งวง

### เป้าหมาย

- **G1 — Zero-setup:** `pogdb run myapp -- pnpm dev` ได้ `DATABASE_URL` ที่ Prisma/ORM ใช้ได้ทันที
- **G2 — Postgres wire compatible:** client ทุกตัวที่พูด Postgres v3 (`psql`, `pg`, `postgres.js`, Prisma, Drizzle, Kysely, TypeORM, MikroORM, knex, GUI) ใช้ได้
- **G3 — Workspace แยกต่อโปรเจกต์:** ข้อมูล, snapshot, branch, logs, config ของแต่ละโปรเจกต์อยู่ของตัวเอง ลบ/รีเซ็ตได้อิสระ
- **G4 — ORM compat 95–100%:** วัดจาก compat matrix (§7) สำหรับ Prisma เป็นหลัก + ORM ยอดนิยมอื่น
- **G5 — เบาและเร็ว:** daemon ว่าง RAM น้อย; workspace idle ถูก unload; warm start < 0.5s; query latency ~ sub-ms
- **G6 — WebUI + LAN ในตัว:** เปิด browser ดู/แก้ข้อมูลได้; LAN discovery + pairing เปิดปิดได้
- **G7 — Standalone binary:** Rust, ไม่ต้องมี Node/Docker/Postgres ติดเครื่อง

### ไม่ใช่เป้าหมาย (v1)

- ❌ Production database / HA / replication / multi-node
- ❌ Multi-user roles & permissions เต็มรูปแบบ (PGlite เป็น single-user; proxy map ทุก user → `postgres`)
- ❌ Distributed concurrency: PGlite single-session → query ของคนละ session ถูก serialize (ดู §6.5)
- ❌ CI/CD integration โดยเฉพาะ (ทำได้ในอนาคต แต่ไม่รับประกัน v1)
- ❌ แก้ source Postgres / fork PGlite เพื่อเพิ่ม concurrent backends (ติดตาม upstream; เราไม่ทำ)
- ❌ Remote access ข้ามอินเทอร์เน็ต / relay server (LAN เท่านั้น)

---

## 3. ภาพรวมสถาปัตยกรรม

**ทุกอย่างอยู่ใน process เดียว** (ต่างจาก v0.1 ที่มี postmaster เป็น child process) — PGlite รันใน Wasmtime ภายใน daemon:

```
        ┌───────────────────────────────── Clients ─────────────────────────────────┐
        │  psql · pg · postgres.js · Prisma CLI/Client · Drizzle · Kysely · GUI     │
        │                                                                           │
        │  loopback: trust (ไม่ต้อง password)        LAN: SCRAM-SHA-256 + TLS        │
        │  (เฉพาะ workspace ที่ shared = true, ผ่าน pairing)                         │
        └───────────────┬───────────────────────────────────────────┬───────────────┘
                        │ Postgres wire v3                          │ HTTP / WS
                        │ 127.0.0.1:6767                            │ 127.0.0.1:58008 (+LAN เมื่อเปิด)
        ┌───────────────▼───────────────────────────┐  ┌────────────▼──────────────────┐
        │  Wire Gateway (pogdb-proxy)               │  │  WebUI Server (pogdb-web)     │
        │  ┌─────────────────────────────────────┐  │  │  embedded SPA (rust-embed)    │  │
        │  │ Connection Frontend                  │  │  │  REST /api + WS /api/ws      │  │
        │  │  startup synthesis · auth (SCRAM)    │  │  └────────────┬──────────────────┘
        │  │  TLS termination (rustls)            │  │               │
        │  │  virtual DB (CREATE/DROP DATABASE)   │  │               │
        │  └──────────────┬──────────────────────┘  │               │
        │  ┌──────────────▼──────────────────────┐  │               │
        │  │ Session Scheduler                    │  │               │
        │  │  batch affinity · name virtualization│◀─┼───────────────┤ internal client
        │  │  state reset · pinning · cancel      │  │  (same scheduler — ไม่ bypass lock)
        │  └──────────────┬──────────────────────┘  │               │
        └─────────────────┼─────────────────────────┘               │
                          ▼                                         │
        ┌─────────────────────────────────────────────────────────┐ │
        │  Workspace Manager                                      │ │
        │  registry · lifecycle (open/suspend) · snapshots ·      │◀┘
        │  branches · virtual DBs · templates                     │
        └─────────────────┬───────────────────────────────────────┘
                          ▼
        ┌─────────────────────────────────────────────────────────┐    ┌──────────────────┐
        │  PGlite Runtime Host  (1 Wasmtime instance / workspace) │    │  LAN Presence    │
        │  wasmtime (AOT/cwasm cache) · PGlite WASI module        │    │  mDNS + UDP      │
        │  protocol bridge (pgl_set_rw_cbs / MainLoopOnce)        │    │  pairing · QR    │
        │  Rust VFS (in-memory pages + write-behind persistence)  │    └──────────────────┘
        └─────────────────┬───────────────────────────────────────┘
                          ▼
        ~/.pogdb/workspaces/<name>/   (PGlite data dir · snapshots · branches · logs)
```

### หลักการออกแบบ

1. **PGlite เป็น engine เชิงความเข้ากันได้, เราเป็น "เปลือกประสิทธิภาพ + orchestration"** — ไม่แตะ source Postgres; ทุก optimization อยู่ที่ host, VFS, scheduler
2. **Wire protocol เป็นสัญญาเดียว** — ORM ทุกตัวคุยผ่าน Postgres v3 ไม่มี SDK เฉพาะ; WebUI ใช้ internal client ตัวเดียวกัน
3. **Serialize อย่างมีระเบียบ ไม่ใช่ปล่อยให้พัง** — ทุก client ดูเหมือนมี session ของตัวเอง (statement, GUC, transaction) แม้ backend มี session เดียว
4. **Workspace = หน่วยชีวิต** — เปิดเมื่อต้องใช้, unload เมื่อ idle, snapshot/clone ได้
5. **LAN ปิดไว้จนสั่งเปิด; เปิดแล้วต้องมี auth** — discovery ไม่เท่ากับ trust

---

## 4. ADR-001: เอนจิน PGlite WASM และชั้น Host

### 4.1 ข้อเท็จจริงเกี่ยวกับ PGlite ที่ต้องออกแบบรอบมัน (ณ ธ.ค. 2026)

| เรื่อง | สถานะจริง |
|---|---|
| สถาปัตยกรรม | PostgreSQL (17/18) compile เป็น WASM; รันใน **single-user mode** → **1 backend session ต่อ 1 instance**; ไม่มี `fork()` |
| v0.4 (มี.ค. 2026) | แยก `initdb` เป็น WASM process ต่างหาก; เพิ่ม PostGIS; มี community PR ทำ **connection multiplexing** (แต่ยังมีบั๊กด้านล่าง); ประกาศแผน `libpglite`, multi-instance, replication |
| Build ที่มี | Emscripten build (`pglite.wasm` + `pglite.data` + JS glue) และ **WASI build** (`REL_17_5_WASM-pglite` / wasi-sdk 33 + wasm EH) |
| Multiplexer ที่มีใน ecosystem | `pglite-socket` (JS) — **ยังมีบั๊กจริง**: #1046 extended-protocol ของ 2 connection interleave กัน + คิวค้างถาวรหลัง internal throw ครั้งเดียว; #958 extra ReadyForQuery; #1181 copy buffer แบบ quadratic |
| ข้อจำกัดเชิงฟีเจอร์ | ไม่มี `CREATE DATABASE`/roles/SSL ในตัว (single DB ต่อ instance); `list`/`notify` มีใน core API แต่ wire-level ยังไม่ครบในทุก embedding; COPY ต้องดูราย implementation |
| ฝังในภาษาอื่นแล้ว | Go: `pglite-go` (wasmtime/wazero, hand-written Emscripten host layer, ~150µs/query, warm start ~0.2s, first run ~2.7s) · Rust: `pglite-oxide` (Wasmtime 44, PGlite WASI, `Pglite` API + `PgliteServer`, template cluster clone) · `libpglite` (facade + plugin ABI) · Go/hoop (WASI build บน wazero) |
| มีคู่แข่งในตลาดแล้ว | **Prisma bundling PGlite ใน CLI (`npx prisma dev`)** ผ่าน `@prisma/dev` (PGlite + pglite-socket 1 session) — พิสูจน์ว่าตลาดนี้จริง (§16) |

### 4.2 Decision

> **ฝัง PGlite WASM ใน Wasmtime ผ่าน Rust host layer ของเราเอง** แล้วใส่ "performance layer" (VFS, protocol bridge, scheduler, snapshot) ครอบไว้ทั้งหมด — **ไม่ใช้ JavaScript runtime (Node/deno_core) เลย**

เหตุผล:

- **ไม่ใช้ JS:** Node runtime ทำให้ binary ใหญ่ + ต้อง ship JS glue + ช้ากว่า (ทุกครั้งที่เรียก `db.query()` ผ่าน JS จะมี protocol crossing หลายครั้ง — `prisma-pglite-bridge` วัดได้ ~6 crossings/query เทียบกับ 1 buffered write; ช่วยให้ query builders เร็วขึ้น 2.2–3.9×)
- **คุม performance layer ได้เอง:** VFS, persistence, snapshot, batch scheduling ต้องอยู่ระดับ Rust ถึงจะทำ write-behind/CoW/zero-copy ได้
- **มี precedent ให้เดินตาม:** `pglite-oxide` พิสูจน์ว่า Wasmtime + PGlite WASI ทำงานใน Rust ได้ (มี `Pglite`, `PgliteServer`, template clone, AOT cache); `pglite-go` พิสูจน์ว่า hand-written Emscripten/WASI host + in-memory VFS + direct wire bridge ทำงานได้เร็วระดับ ~150µs
- **ไม่ rewrite Postgres:** เราใช้ artifact ของ PGlite ตามเวอร์ชันที่ pin; การปรับแต่งทั้งหมดอยู่ที่ host (§8)

### 4.3 ทางเลือกอื่นที่พิจารณา

| ทางเลือก | ทำไมไม่เลือก |
|---|---|
| Node/TS + `@electric-sql/pglite` + `pglite-socket` (ของเดิม) | ต้องมี Node, multiplexer มีบั๊ก, แก้ Performance ที่ชั้นลึกไม่ได้, ไม่ standalone |
| `deno_core` + PGlite Emscripten build | ยังต้องมี JS runtime + JS glue; binary โต; ไม่มีข้อดีเหนือ Wasmtime |
| `pglite-oxide` ตรง ๆ เป็น engine | ใช้เป็น **แนวทาง/จุดเริ่มต้น** ได้; แต่เราต้องการ VFS/persistence/scheduler/การ intercept protocol ของเราเอง → ต้อง fork/vendor host layer มาแก้ หรือเขียนใหม่ (ดู §19 ข้อ 4) |
| `libpglite` (native plugin) | เป็น facade ที่ยังอยู่ระหว่างพัฒนา/เปลี่ยน API; ผูกกับ plugin ABI ที่ไม่ใช่ของเรา — เก็บเป็นอนาคต (ถ้า upstream เปลี่ยนไป native) |
| เขียน engine เอง / Postgres native | ขัดข้อกำหนดผู้ใช้ (PGlite) และเกินขอบเขต |

### 4.4 รูปแบบ artifact ที่ bundle

- **PGlite WASI build** (`pglite.wasm`, `initdb.wasm`, `pglite.data`) — เลือก WASI เพราะ Wasmtime รองรับตรง และมี precedent (`pglite-oxide`); ถ้า upstream ยังไม่ครบ feature บางตัวเทียบ Emscripten build ให้ทำ adapter (`Engine` trait) รองรับทั้งสองแบบ
- **Pin เวอร์ชันตายตัว** ต่อ release ของ pogdb (เช่น PGlite 0.5.x / PG 17.5) + เก็บ sha256/manifest; upgrade เป็นงาน explicit (`pogdb upgrade`)
- **Bundled extensions** (ตรวจจาก catalog): `pgvector`, `pgcrypto`, `uuid-ossp`, `pg_trgm`, `citext`, `postgis` (ถ้าขนาดยอมรับ) — extensions อื่นเพิ่มได้แบบ on-demand (ดาวน์โหลด WASM extension module แยก) ใน M4
- **ขนาด:** wasm ~16MB + data; รวมใน binary ผ่าน zstd `include_bytes!`; มี `slim` build ที่ดาวน์โหลดครั้งแรก

---

## 5. ADR-002: Workspace Model

### 5.1 แนวคิด

**Workspace = 1 โปรเจกต์ = 1 PGlite cluster ของตัวเอง** (people say "แต่ละโปรเจคมี Workspace แยกเป็นของตัวเอง"):

- ข้อมูลไม่ออกจาก workspace: `~/.pogdb/workspaces/<slug>/`
- เปิดได้ทีละหลาย workspace พร้อมกัน (แต่ละตัว = Wasmtime instance แยก) แต่ **unload ได้เมื่อ idle**
- **Virtual database ภายใน workspace:** PGlite มี DB เดียว (`postgres`); SQL อย่าง `CREATE DATABASE` จะถูก **proxy intercept** (ไม่ส่งถึง PGlite) แล้วสร้าง virtual DB (sub-directory + instance) ภายใต้ workspace — ใช้กับ shadow DB ของ Prisma และ tool ที่สร้าง DB ชั่วคราว

### 5.2 โครงสร้าง directory

```
~/.pogdb/
├── bin/
│   └── pglite-<version>/            # แตกจาก bundle: pglite.wasm, initdb.wasm, pglite.data, manifest
├── cache/
│   └── wasmtime/                    # .cwasm AOT cache (auto-managed)
├── templates/
│   └── cluster-<version>/           # template cluster หลัง initdb ครั้งแรก — clone ไปทำ workspace ใหม่
├── workspaces/
│   └── <slug>/
│       ├── workspace.json           # { name, createdAt, pgliteVersion, extensions, branches, settings, shared }
│       ├── main/                    # PGlite data dir (PGDATA)
│       │   └── pgdata...
│       ├── snapshots/               # <label>/snapshot.bin (uncompressed CoW dump) หรือ .zst
│       ├── branches/                # <branch>/ = workspace directory แบบย่อ (data dir + meta)
│       ├── dbs/                     # virtual databases: <dbname>/ (data dir)
│       └── logs/
├── registry.json                    # index ของ workspaces + lastUsedAt (CLI `ls`, daemon routing)
├── tls/                             # key + cert สำหรับ LAN (สร้างเมื่อเปิด LAN ครั้งแรก)
├── run/
│   ├── pogdb.lock                   # single daemon
│   ├── pogdb.sock                   # control socket (Unix) / \\.\pipe\pogdb-<user> (Windows)
│   ├── state.json
│   └── ui.token                     # token สำหรับ WebUI (0644→0600)
└── config.toml
```

- **ชื่อ workspace:** lowercase `[a-z0-9][a-z0-9_-]{0,62}`; URL ใช้ชื่อตรง ๆ: `postgresql://postgres@127.0.0.1:6767/<workspace>?sslmode=disable`
- **Branch:** `.../<workspace>~<branch>` (เช่น `myapp~exp-1`) → ชี้ไป `workspaces/<slug>/branches/<branch>/`
- **Virtual DB:** `.../<workspace>/<dbname>` (เช่น `myapp/shadow`) → `workspaces/<slug>/dbs/<dbname>/`
- **Branch/snapshot drain:** ต้อง drain connection บน source ก่อน clone (ดู §9.3)

### 5.3 Lifecycle ของ workspace

```
[unloaded] ──ensure_open()──▶ [loading] ──▶ [ready] ──(no client / timeout)──▶ [suspending] ──▶ [unloaded]
     ▲                            │ fail                                                              │
     │                            ▼                                                                   │
   [error] ◀── (trap / corrupt)                          snapshot saved-on-unload ◀─────────────────┘
```

- **Lazy open:** daemon ไม่โหลด workspace ตอนเริ่ม; เปิดเมื่อมี connection แรก (หรือ `pogdb up --warm`)
- **Idle unload:** เมื่อไม่มี session ค้าง `idle_timeout` (default 15m): snapshot data dir → drop Wasmtime instance → คืน RAM ทั้งหมด; ครั้งถัดไประบุ workspace ใน startup → โหลดจาก snapshot (ไม่ rerun initdb; AOT cache ช่วยให้เร็ว)
- **Crash / error ภายใน:** Wasmtime trap หรือ PGlite panic → mark workspace unhealthy → ตอบ client ด้วย error ชัดเจน → reload จาก snapshot ล่าสุด/ดิสก์ แล้ว resume (ไม่ปล่อยคิวค้างแบบ pglite-socket)
- **Single-flight:** connection หลายตัวเข้า workspace เดียวกันตอน frozen → เปิดครั้งเดียว (Notify)

### 5.4 Config (`~/.pogdb/config.toml`)

```toml
[server]
pg_host = "127.0.0.1"
pg_port = 6767
ui_host = "127.0.0.1"
ui_port = 58008
idle_timeout = "15m"          # 0 = ปิด idle unload
max_open_workspaces = 4       # เกินนี้ evict workspace ที่ idle นานสุด (LRU)

[workspace]
extensions = ["pgvector", "pgcrypto", "uuid-ossp"]   # default สำหรับ workspace ใหม่
# shadow_db = true            # auto-create `<ws>/shadow` หรือไม่ (pogdb run ทำเองถ้าเจอ Prisma)

[lan]
enabled = false               # เปิดด้วย `pogdb lan on` หรือแก้ที่นี่
bind_host = "0.0.0.0"         # wildcard เสมอเมื่อเปิด LAN — ไม่ bind IP ของ subnet เดียว
mdns_name = ""                # ชื่อ `.local` (ว่าง = `<hostname>-pogdb`)
advertise_ip = "auto"         # "auto" | IP คงที่ (override กรณีต้องการ)
network_watch = true          # เฝ้าดูการเปลี่ยน IP/interface แล้ว re-announce อัตโนมัติ
mdns = true
broadcast_fallback = true
port = 53535                  # UDP beacon
require_tls = true

[clone]
method = "auto"               # auto | reflink | copy | snapshot
```

**Project file `.pogdb.toml`** (commit ได้):

```toml
name = "myapp"
workspace_dir = ".pogdb"       # ทางเลือก: เก็บ workspace ไว้ใน repo (default: ~/.pogdb/workspaces/myapp)
extensions = ["pgvector"]
shared = false                 # อนุญาตให้เครื่องใน LAN ต่อเข้า workspace นี้ (เฉพาะเมื่อ lan.enabled)
url_var = "DATABASE_URL"
shadow_url_var = "SHADOW_DATABASE_URL"   # ตั้งให้อัตโนมัติเมื่อรัน `pogdb run` (Prisma)
```

---

## 6. ADR-003: Connection Multiplexing & Session Virtualization (หัวใจของระบบ)

### 6.1 ปัญหาที่ต้องแก้

PGlite มี backend session เดียว แต่ ORM เปิด **connection pool หลาย connection** (Prisma default `num_cpus*2+1`) และ client แต่ละตัวคาดหวัง **session isolation**: prepared statement ของ A ต้องไม่ไปชนกับ B, `BEGIN` ของ A ต้องไม่ทำให้ B ค้าง, `SET`/temp table ของ A ต้องไม่หลุดไป B

`pglite-socket` แก้ด้วยการ queue ต่อ message → เกิดบั๊ก #1046 (batch interleave + deadlock) — เราจึง **ไม่ใช้ `pglite-socket`** และสร้าง scheduler เองใน Rust

### 6.2 หลักการ: "backend เดียว, หลาย logical session"

Frontend (ต่อ client แต่ละราย) ทำงาน 3 อย่าง:

1. **Handshake synthesis** — ตอบ `StartupMessage` เองทั้งหมด (ไม่ส่งไป backend):
   - `SSLRequest` → `'N'` บน loopback (หรือทำ TLS termination ถ้าเปิดใช้ / มาจาก LAN)
   - `AuthenticationCleartextPassword`/`SASL SCRAM-SHA-256` → ตรวจกับ token (เฉพาะ LAN; loopback เป็น trust)
   - ส่ง `AuthenticationOk`, `ParameterStatus` ชุดมาตรฐาน (cache จากการ init ครั้งแรก), `BackendKeyData` (pid/secret **สังเคราะห์เอง**), `ReadyForQuery('I')`
2. **Message framing & virtual names** — parse frontend message headers (`type: u8`, `len: i32`) ทั้งหมด; สำหรับ extended-protocol จัดการชื่อ statement/portal
3. **ยกให้ Session Scheduler** — ส่ง message เป็น quantum ต่อ backend เมื่อได้ ownership

### 6.3 Session Scheduler

**สถานะของแต่ละ logical session (ต่อ client connection):**

| field | ความหมาย |
|---|---|
| `tx_state` | `'I'` idle / `'T'` in transaction / `'E'` failed transaction (อ่านจาก ReadyForQuery) |
| `in_batch` | อยู่ระหว่าง extended-protocol batch (เริ่มที่ `Parse`/`Bind`/`Describe`/`Execute`/`Close`/`Flush` แรก, จบที่ `Sync` + RFQ) |
| `in_copy` | อยู่ระหว่าง `COPY IN/OUT` |
| `pinned` | session ต้องถือ backend จนจบ (temp table / `LISTEN` / cursor ถาวร ฯลฯ) |
| `dirty` | มี session state ที่ต้อง reset ก่อนให้คนอื่นใช้ (`SET`, `LISTEN`, advisory lock ฯลฯ) |
| `statements` | ชื่อ prepared statements/portals ที่ client สร้าง (เพื่อ DEALLOCATE ตอน disconnect) |
| `cancel` | ธงยกเลิก query ที่กำลังรันอยู่ |

**กฎการให้ ownership (quantum):**

- **Acquire** backend เมื่อ backend ว่างและเป็นคิวถัดไป (FIFO ต่อ workspace; fairness: client ที่ได้ quantum ปล่อยแล้วต่อท้ายคิว)
- **ปล่อย ownership เมื่อครบ quantum** เท่านั้น:
  - Simple Query (`'Q'`): จนได้ `ReadyForQuery`
  - Extended protocol: **ทั้ง batch ตั้งแต่ message แรกจน `Sync` ทำงานจบ + `ReadyForQuery`** — ไม่มีทาง interleave ระหว่าง client (ปิด defect A ของ #1046)
  - Transaction (`tx_state != 'I'`): **ตรึง ownership ต่อจน COMMIT/ROLLBACK** — client อื่นรอ (เป็นข้อจำกัดของ single session; ดู §6.5)
  - COPY: จน `CopyDone`/`CopyFail` + RFQ
- **ทุก transition อยู่ใน `finally` semantics:** ถ้า Wasmtime trap/PGlite error ระหว่าง quantum → ตอบ error แล้วคืน `processing=false` เสมอ (ปิด defect B ของ #1046)

**Statement/portal name virtualization (สำคัญมากสำหรับ ORM):**

- Client ส่ง `Parse(stmt="s1")`, `Bind(portal="", stmt="s1")`, `Describe('S', "s1")`, `Close('S',"s1")`, `Execute(portal)`
- Proxy rewrite ชื่อเป็น **client-scoped**:
  - named → `pogdb_c<conn_id>_s1`
  - unnamed (`""`) → `pogdb_c<conn_id>__unnamed` (คง semantics เดิม: ถูกแทนที่ทุกครั้งที่ client นั้น `Parse` ใหม่)
  - portal ก็ทำแบบเดียวกัน (`pogdb_c<id>_p<portal>`)
- ผลลัพธ์: **prepared statements ของทุก client อยู่ร่วมกันใน backend ได้โดยไม่ชนกัน** — ไม่ต้อง `DEALLOCATE ALL` ตอนสลับ (Prisma ใช้ named prepared statements; นี่คือสิ่งที่ทำให้ pool หลาย connection ทำงานได้จริง)
- เมื่อ client disconnect → proxy ส่ง `Close`/`DEALLOCATE` ของ statement ชุดนั้นคืน (หรือรวบยอด)

**State reset ระหว่างสลับ client (ทำเฉพาะเมื่อ `dirty`):**

```
RESET ALL;                 -- GUC ทั้งหมดกลับ default
CLOSE ALL;                 -- ปิด cursors
UNLISTEN *;                -- ยกเลิก listen
SELECT pg_advisory_unlock_all();   -- advisory locks ระดับ session
DISCARD SEQUENCES; DISCARD PLANS;
```

> หมายเหตุ: **ไม่ใช้ `DISCARD ALL`** เพราะมัน `DEALLOCATE ALL` ซึ่งจะลบ prepared statements ของ client อื่นที่เราตั้งใจเก็บไว้ — เราใช้ชุดคำสั่งข้างบนแทน (ครอบคลุมทุกอย่างของ `DISCARD ALL` ยกเว้น `DEALLOCATE ALL` และ `DISCARD TEMP` ซึ่งจัดการแยกด้านล่าง)

**Temp table / LISTEN / cursor ที่อยู่ข้าม query — "pinning":**

- ตรวจ SQL ใน simple query / `Parse` ว่าเป็น `CREATE TEMP(ORARY) TABLE`, `LISTEN`, `DECLARE ... WITH HOLD` ฯลฯ → ตั้ง `pinned = true`
- pinned session **ถือ backend ยาวจน disconnect** (client อื่นเข้า workspace นั้นรอคิว) → ถูกต้องเชิง semantics แต่ลด concurrency
- ทางเลือกในอนาคต (M4): virtualize `pg_temp` ด้วย schema rewrite; ตอนนี้ document ชัด + WebUI แสดง "session pinned by X"
- **สำหรับ Prisma:** flow ปกติ (CRUD, migrations, `$transaction`) ไม่ใช้ temp table/LISTEN → ไม่มี pin → pool ทำงานได้เต็มที่

**Cancel (`CancelRequest`):**

- `BackendKeyData` ที่ส่งให้ client เป็นของ proxy (pid/secret สุ่มต่อ connection)
- Client เปิด connection ใหม่ส่ง `CancelRequest(pid, secret)` → proxy หา session เป้าหมาย:
  - ถ้า session นั้นกำลังรันอยู่ → ใช้ **Wasmtime interruption (epoch/fuel deadline)** interrupt execution ปัจจุบัน + reset สถานะเป็น error
  - ถ้ารอคิวอยู่ → ตอบ cancel เงียบ ๆ (เหมือน Postgres)
- ไม่ส่ง `CancelRequest` ไป backend จริง (backend เป็นแบบ trust/synthesized)

### 6.4 กายวิภาพของ proxy (data flow)

```
client ──▶ [Frontend task]
             ├─ handshake synth (auth/TLS)
             ├─ parse framed messages → classify (Q / Parse / Bind / Execute / Sync / Copy / Cancel / Terminate)
             ├─ rewrite names (statement/portal) + track session state
             └─▶ Scheduler queue
                     │ acquire (vacant backend)
                     ▼
                [Backend Driver]  ──direct call──▶  PGlite WASM (pgl_set_rw_cbs / PostgresMainLoopOnce)
                     │  write framed bytes ครั้งเดียวต่อ batch (zero-copy Bytes)
                     ▼
                response stream ──▶ parse header (RFQ / ErrorResponse / CommandComplete / RowDescription / DataRow)
                     │  อัปเดต session state (tx_state, dirty, backend pid/secret)
                     └─▶ forward ไป client (ทั้ง chunk, ไม่คัดลอกซ้ำ)
```

- **Direct protocol bridge:** ไม่มี JS/Node ระหว่างกลาง; เรียก WASM export ตาม protocol hook ของ PGlite โดยตรง (`pgl_set_rw_cbs` + `PostgresMainLoopOnce` ตามแนว pglite-go; หรือ equivalent ของ WASI build)
- **Batching:** ส่ง message ที่ client buffer ไว้ต่อ quantum ในครั้งเดียว (ทั้ง Sync batch = write เดียว) แล้ว pump response เป็น chunks — ตัด overhead ต่อ message
- **Buffer:** ใช้ `bytes::Bytes`/`BytesMut` ตลอดทาง; ไม่ `concat` buffer ทั้งก้อนทุก chunk (เลี่ยง #1181)

### 6.5 Concurrency semantics ที่ต้องสื่อกับผู้ใช้ตรง ๆ

| สถานการณ์ | พฤติกรรม |
|---|---|
| หลาย connection ยิง query สั้น ๆ สลับกัน | ทำงานได้ correct — สลับกันระดับ quantum; แต่ **ไม่ parallel** (PGlite single-thread) |
| Connection A เปิด transaction ค้างไว้นาน (รอ user) | Connection อื่นรอคิวจน A commit/rollback — เหมือน lock ระดับ session; มี `statement_timeout`/warning |
| Pool หลาย connection ของ Prisma | ใช้งานได้ตามปกติ (statement namespacing + reset) — throughput เท่ากับ 1 connection |
| Session สร้าง temp table/LISTEN | pinned — ถือ backend จนจบ; WebUI แสดงสถานะ |
| Transaction ใหญ่ / bulk insert | ทำงานได้ แต่ query อื่นรอ; perf ตาม WASM |

> **ความต่างจาก "ของแท้":** ความเข้ากันได้ของ SQL/ชนิดข้อมูล/พฤติกรรม ORM สูงมาก แต่ concurrency เป็นแบบ serialized session — นี่คือข้อจำกัดพื้นฐานของ PGlite single-user mode ที่เราชดเชยด้วย scheduler ไม่ใช่แก้ที่ root (ติดตาม upstream multi-instance)

---

## 7. ADR-004: ORM Compatibility (เป้าหมาย 95–100%)

### 7.1 Prisma — ประเด็นที่ต้องจัดการทีละข้อ

| ประเด็น Prisma | ปัญหาบน PGlite | วิธีแก้ใน pogdb |
|---|---|---|
| Connection pool (`num_cpus*2+1`) | PGlite session เดียว; `pglite-socket` interleave/deadlock | Session Scheduler (§6.3) — batch atomicity, statement namespacing, reset, pinning |
| Named prepared statements (quaint) | statement ชื่อเดิม/ต่างกันชนกันข้าม connection | Name virtualization → `pogdb_c<id>_<name>` |
| `prisma migrate dev` ต้องใช้ **shadow database** | PGlite ไม่มี `CREATE DATABASE` | (a) `pogdb run` ตั้ง `SHADOW_DATABASE_URL=.../<ws>/shadow` โดยอัตโนมัติ เป็น virtual DB แยก; (b) proxy intercept `CREATE DATABASE`/`DROP DATABASE` บน connection สร้าง virtual DB ใต้ `<ws>/dbs/` แล้วตอบ `CommandComplete` เอง |
| `migrate dev` สร้าง/ลบ DB ชั่วคราว (`prisma_migrate_shadow_db_<uuid>`) | ชื่อสุ่ม, ต้อง resolve startup database name | registry `virtual_db_name → workspace` ที่ proxy เก็บตอน intercept; startup ที่มี dbname ตรง registry จะ route ไป virtual DB นั้น |
| `bytea` / `Bytes` (มี bug P2023 รายงานใน PGlite adapter) | adapter mapping ฝั่ง JS | เราไม่ได้ใช้ adapter — ส่ง wire bytes ตรงตาม protocol (text/binary ตามที่ client ขอ) |
| `prisma db push` / `migrate deploy` / `generate` / `studio` | ใช้ SQL มาตรฐาน + introspection (`pg_catalog`, `information_schema`) | PGlite เป็น Postgres จริง → catalog ครบ; ทดสอบใน compat harness |
| Transactions: `$transaction([...])`, interactive `$transaction(async tx => ...)` | ต้อง tick ownership ข้ามหลาย query | tx ตรึง session ownership (§6.3) — ทำงานถูกต้อง |
| `SET`/GUC จาก connection string (`?options=-c search_path=...`) | ต้องไม่ leak ข้าม client | startup options ส่งต่อให้ backend ต่อ session; `dirty` reset ใช้ `RESET ALL` ตอนปล่อย ownership |
| Types: enum, array, Json/Jsonb, Decimal, DateTime, BigInt, UUID | PGlite ตรงกับ PG | ผ่าน (ยืนยันใน compat suite) |
| `prisma migrate dev` drift detection / `_prisma_migrations` | เหมือน Prisma ปกติ | ผ่าน (ยืนยันใน suite) |
| Extensions ที่ schema ใช้ (`pgvector` ฯลฯ) | ต้องมีใน workspace | workspace `extensions` list → โหลด extension WASM module + `CREATE EXTENSION` ตอนสร้าง workspace |

### 7.2 ORM / ไคลเอนต์อื่น ๆ

- **Drizzle** (`drizzle-kit push/migrate`, `drizzle-orm/node-postgres`) — ใช้ `pg` driver → ผ่าน wire protocol ปกติ
- **Kysely / knex / TypeORM / MikroORM** — ใช้ `pg`/`pg.Pool` ทั้งหมด; ข้อควรระวังเดียวคือ mikro-orm v7 ที่ inline parameters (ไม่ใช้ prepared statements) → ยังทำงานได้ แต่ไม่ได้รับประโยชน์จาก statement cache
- **`postgres.js`** — ใช้ unnamed statements (`prepare: false`) หรือ named; ทั้งคู่รองรับผ่าน name virtualization
- **`psql`, DBeaver, TablePlus, pgAdmin** — wire protocol มาตรฐาน; ข้อจำกัดที่ inherit จาก PGlite: ไม่มี `CREATE DATABASE` (intercepted), roles ไม่มีจริง, `\l` เห็น DB เดียว
- **Prisma Studio** — เป็น client ปกติต่อผ่าน `DATABASE_URL` (ไม่ใช่ shadow) → ใช้ได้

### 7.3 "95–100%" วัดอย่างไร

มี **compat harness** (`compat/`) เป็น test suite ที่รันกับ pogdb จริงใน CI ของ repo (ไม่ใช่ CI ของผู้ใช้) แบ่งตาม ORM × feature และรายงาน pass rate:

| กลุ่ม | ตัวอย่างเคส | เป้า |
|---|---|---|
| Prisma core | CRUD, relation (1-1/1-m/m-n), nested write, upsert, `findMany` filter/sort/pagination, aggregate/groupBy, `$queryRaw`/`$executeRaw` (typed + unsafe), `$transaction` array & interactive, errors (unique/FK) | 100% |
| Prisma schema/types | enum, `@db.Uuid`, `Bytes`, `Decimal`, `BigInt`, `Json`, arrays, `DateTime`, `@default(autoincrement())`, `@updatedAt`, composite unique/PK, indexes | ≥ 98% |
| Prisma migrate | `db push`, `migrate dev` (shadow), `migrate deploy`, `migrate reset`, `migrate status`, drift, `_prisma_migrations` | 100% |
| Prisma tools | `prisma generate`, `prisma validate`, `prisma studio` (basic browse) | 100% |
| Drizzle | schema push, migrate, CRUD, transactions | ≥ 95% |
| Kysely/knex/TypeORM/MikroORM | CRUD + transaction + migration ของแต่ละตัว | ≥ 95% |
| Raw drivers | `pg` Pool, `postgres.js` (prepare true/false), `psql` meta-commands, COPY | ≥ 95% |
| Concurrency | 2–16 connections ยิงพร้อมกัน 500 iterations (repro จาก #1046), cancel, pool + tx | 100% ไม่มี interleave/deadlock |

> "95–100%" = ไม่มี blocker-level failure ใน flow หลักของ ORM; เคสที่ตกจะถูก document ใน `COMPATIBILITY.md` พร้อมเหตุผล (เช่น ฟีเจอร์ที่ PGlite ไม่มีจริง) — **ห้าม silent fail**; proxy ควรตอบ error ที่อ่านรู้เรื่องแทนการค้าง

---

## 8. ADR-005: Performance Layer (ปรับแต่ง "ข้างนอก" PGlite)

> ข้อกำหนดผู้ใช้: "Engine จะเป็น PGlite WASM ที่เรามาปรับแต่งเพิ่มประสิทธิภาพเองข้างนอก ไม่ใช่การโหลด source มาเขียนใหม่"
> ทั้งหมดด้านล่างอยู่ที่ host layer — **ไม่แตะ source Postgres**

| # | เทคนิค | แก้อะไร | ผลที่คาด |
|---|---|---|---|
| P1 | **Wasmtime AOT + on-disk cache (`.cwasm`)** | compile WASM ทุกครั้งช้า (~s) | warm start ~0.2–0.4s (pglite-go วัดได้ ~0.2s) |
| P2 | **Rust VFS แทน MEMFS/NodeFS** | Emscripten MEMFS ก๊อปปี้/JS boundary; NodeFS async overhead | direct page access; เลี่ยง syscall ข้ามภาษา; ต่อยอด write-behind |
| P3 | **Page-cache + write-behind persistence** | PGlite default sync file writes | I/O รวมเป็น batch; snapshot-on-idle เร็ว; durability ตาม config (`fsync = false` default สำหรับ dev) |
| P4 | **Direct protocol bridge (ไม่ผ่าน JS)** | ~6 WASM crossings/query ใน API ปกติ | 1 buffered write/quantum; query builders เร็วขึ้น 2–4× (เทียบ pglite-go ~150µs/query) |
| P5 | **Zero-copy framing (`Bytes`)** | copy buffer ซ้ำ (ดู #1181 quadratic) | memory traffic ต่ำ, latency นิ่งขึ้นกับ message ใหญ่ |
| P6 | **Session batching + fair scheduler** | interleave/deadlock และ context switching | correctness + throughput ต่อ quantum |
| P7 | **Template cluster cache** | `initdb` ทุก workspace ใหม่ (~s) | workspace ใหม่/clone จาก template (copy-on-write) — ~ms |
| P8 | **CoW snapshot (in-memory) + idle unload** | RAM ค้างต่อ workspace | unload = snapshot + drop instance; RAM คืนทั้งหมด; resume จาก snapshot |
| P9 | **Wasmtime pooling allocator + interruption (epoch)** | instance start/stop overhead; cancel | start เร็ว; `CancelRequest`/timeout ทำงานได้จริง |
| P10 | **Optional custom PGlite build config (M4)** | ขนาด/ฟีเจอร์ | เลือก extension subset, strip debug, `-O3` ผ่าน `pglite-build` Docker builder ของ upstream (ไม่ modify source) |

### Performance targets (ตั้งต้น — วัดจริงใน M0)

| ตัวชี้วัด | เป้า |
|---|---|
| Daemon idle RSS (ไม่มี workspace โหลด) | < 20 MB |
| Workspace warm open (`.cwasm` cache + snapshot/data dir) | < 400 ms |
| Workspace cold first run (initdb + create) | < 3 s (แสดง progress) |
| Simple `SELECT 1` round-trip ผ่าน proxy | < 300 µs p50 (เครื่อง dev ทั่วไป) |
| Proxy overhead ต่อ quantum | < 100 µs p50 |
| Idle suspend (snapshot + unload) | < 300 ms (DB ≤ 200MB) |
| Resume หลัง suspend | < 500 ms |
| Query throughput เทียบ native Postgres | ~40–70% (WASM single-thread) — ยอมรับได้สำหรับ dev; วัดและรายงานตรง ๆ |
| Workspace ใหม่จาก template | < 300 ms |

> หมายเหตุความคาดหวัง: WASM + single-thread ทำให้ throughput ต่อ query ต่ำกว่า native Postgres อยู่แล้ว — จุดขายคือ zero-setup, workspace isolation, snapshot/branch, WebUI, LAN ไม่ใช่ raw benchmark

---

## 9. ADR-006: Snapshots & Branches

### 9.1 Snapshot

- **In-memory CoW snapshot** (fast path): VFS เก็บ page เป็น block map; snapshot = freeze + copy block index (pointer copy, O(#blocks)); ใช้ทั้ง reset, branch และคืนสถานะก่อน migration
- **Disk snapshot:** serialize data dir → `snapshots/<label>/` (ไม่บีบอัดถ้าเป็น CoW/reflink; บีบ zstd ถ้าต้องส่ง/ย้าย)
- คำสั่ง: `pogdb snapshot <ws> [label]`, `pogdb restore <ws> <label>`, `pogdb snapshots <ws>`, `pogdb reset <ws>` (คืน blank / template)

### 9.2 Branch

- **Branch = workspace clone:** `pogdb branch <ws> <branch>` → `workspaces/<slug>/branches/<branch>/`
- กลไก: ถ้า FS รองรับ reflink/clonefile → clone directory (O(1)); ไม่งั้นใช้ in-memory snapshot → เขียนลง branch dir; fallback สุดท้าย `cp -r`
- URL: `postgresql://postgres@127.0.0.1:6767/<ws>~<branch>`
- ใช้ทดลอง migration: `pogdb branch myapp exp-1` → `pogdb run myapp~exp-1 -- npx prisma migrate dev` → พอใจค่อย merge (เทียบ schema/data) หรือ `pogdb branch rm`

### 9.3 ข้อจำกัด

- clone ต้อง **drain** ก่อน: ถ้า branch/snapshot จาก main ขณะมี session เปิดอยู่ ต้องรอให้ idle (timeout + `--force` บอกชัด) — หรือ clone จาก snapshot ล่าสุด
- Branch เป็นคนละ instance: ต่างจาก main ทันทีที่สร้าง; ไม่มี merge อัตโนมัติ (M4: `pogdb diff` แบบ schema/data)

---

## 10. ADR-007: WebUI

- **Serve ในตัว daemon:** embedded HTTP (axum) + static assets (`rust-embed`; frontend build เป็น Vite/React หรือ Svelte — ตัดสินใจตอน implement) — ไม่ต้องมี Node runtime
- **URL:** `http://127.0.0.1:58008` (LAN: `http://<lan-ip>:58008` เมื่อเปิด + paired)
- **เปิดด้วย:** `pogdb ui [workspace]` → เปิด browser พร้อม token (`~/.pogdb/run/ui.token`)

### ฟีเจอร์ v1

| หน้า | รายละเอียด |
|---|---|
| **Overview / Workspaces** | รายการ workspace + สถานะ (unloaded/loading/ready/pinned), ขนาดดิสก์, last used, ปุ่ม open/unload/reset, connection URL copy, ปุ่ม create/delete |
| **SQL Editor** | editor (CodeMirror/Monaco), รัน query, ตารางผลลัพธ์, หลาย result set, query history (per workspace), export CSV/JSON, EXPLAIN, error แสดงชัด; query ทำงานผ่าน session scheduler (internal client) |
| **Schema Browser** | tree: tables/views/columns/types/indexes/constraints/functions/enums/extensions จาก `pg_catalog`/`information_schema`; ดู DDL |
| **Table Data** | browse แบบ paginated (ORDER BY + LIMIT/OFFSET หรือ keyset), filter, inline edit/insert/delete (แก้ผ่าน PK, มี confirmation), แสดงชนิดข้อมูล |
| **Snapshots & Branches** | list, create snapshot, restore, create/delete branch, reset |
| **Migrations** | ประวัติ `_prisma_migrations` (ถ้ามี) + SQL migrations ที่ผู้ใช้รันใน WebUI (optional) |
| **Logs** | tail daemon + workspace logs (SSE) |
| **LAN / Sharing** | สถานะ LAN, QR code + pairing code, รายการ device ที่ pair, สลับ `shared` ต่อ workspace |
| **Settings** | แก้ `config.toml` (idle_timeout, extensions default ฯลฯ), extension manager (M4) |

### API & auth

- REST: `/api/workspaces`, `/api/workspaces/:name/query`, `/api/workspaces/:name/schema`, `/api/workspaces/:name/snapshots`, `/api/ws/:name/table`, `/api/lan/...`, `/api/health`
- WebSocket: `/api/ws` — streaming ผลลัพธ์/notifications/logs
- **Loopback:** token (`ui.token` → cookie/session) — กัน browser tab อื่น/process อื่นในเครื่องยิง API; ถ้าไม่มี token → หน้า login ให้ paste token (แสดงจาก `pogdb ui`)
- **LAN:** ต้อง pair ก่อน (pairing code 6 หลัก/QR), ได้ device token (เก็บใน localStorage), session cookie; ดู §11
- **ข้อจำกัด:** WebUI query ต้องผ่าน scheduler (ไม่เรียก runtime ตรง ๆ) — กันชนกับ client pg; ถ้า workspace pinned โดย client อื่น คำสั่งจาก WebUI จะรอคิว (แสดง spinner "waiting for workspace lock")

---

## 11. ADR-008: Local Network Broadcast & Remote Access

### 11.1 Discovery (broadcast)

เปิดด้วย `pogdb lan on` (หรือ `[lan] enabled = true`) เท่านั้น — **default ปิด**:

- **mDNS/DNS-SD** (`mdns-sd` crate): register `_pogdb._tcp.local` port = UI port (หรือ pg port) พร้อม TXT:
  - `ver=<pogdb version>`, `pg=6767`, `ui=58008`, `tls=1`, `pair=1`, `ws=<n>` (จำนวน workspace ที่ shared)
  - instance name: `<hostname>-pogdb`
- **UDP broadcast fallback** (`socket2`): beacon ทุก 5 วินาที ไป `255.255.255.255:53535` + subnet broadcast ของแต่ละ interface; payload JSON เล็ก ๆ (`{name, pgPort, uiPort, tls, pairRequired, ver}`) — รองรับ network ที่ multicast ถูกบล็อก (Windows/บาง router)
- **`pogdb discover`** (CLI) และหน้า "Nearby" ใน WebUI: list daemon ที่เจอใน LAN (แสดง host, version, shared workspaces, ปุ่ม pair)

### 11.2 Access & security (เมื่อเปิด LAN)

Discovery ไม่ได้แปลว่าเปิด DB ให้ทั้งวงกลม — **ทุกอย่างต้องผ่าน pairing**:

1. **Pairing:** ใน WebUI/CLI (`pogdb lan pair`) แสดง **QR + รหัส 8 ตัว** (หมดอายุ 2 นาที; สร้างใหม่ได้); เครื่องปลายทางเปิด `http://<ip>:58008/pair` (หรือสแกน QR) → กรอกรหัส → ได้ **device token** (เก็บใน localStorage / keychain)
2. **WebUI บน LAN:** ต้องมี device token; สิทธิ์ read-only หรือ read-write ต่อ device (เลือกตอน pair); ปิดได้จากหน้า Devices (revoke)
3. **Postgres wire บน LAN:** ต้อง **SCRAM-SHA-256** (proxy เป็นคน terminate auth; password = token ที่ผูกกับ workspace เช่น `pogdb lan token myapp` แสดงรหัสผ่านชั่วคราว; ผู้ใช้/รหัสผ่านเก็บ hash ใน `workspaces/<slug>/access.json`) + **TLS** (rustls, self-signed cert ใน `~/.pogdb/tls/`, `sslmode=require`; fingerprint แสดงใน QR/CLI)
4. **Workspace allowlist:** เฉพาะ workspace ที่ `shared = true` (ตั้งผ่าน `.pogdb.toml` หรือ WebUI) เท่านั้นที่รับ connection จาก LAN; workspace อื่นปฏิเสธ
5. **Loopback ยังเป็น trust เหมือนเดิม** — ไม่กระทบ flow เดิม
6. **ปิด LAN:** `pogdb lan off` → หยุด mDNS/broadcast, ปิด listener LAN, revoke device tokens (optional)
7. **Firewall:** Windows Defender Firewall จะถามตอน bind LAN ครั้งแรก — `pogdb doctor` ตรวจ/แนะนำ; บน macOS/Linux แจ้งชัด
8. **ข้อจำกัด:** จำกัดในวง LAN เดียวกันเท่านั้น (ไม่มี relay/internet); ไม่มี E2E; ถ้าต้องการข้ามเครือข่ายใช้ Tailscale/WireGuard เอง

### 11.3 ความทนทานต่อการย้ายวงแลน & ที่อยู่คงเดิม (Subnet Mobility & Stable Address)

> **ข้อเท็จจริงทางเครือข่าย (TCP/IP):** เมื่อเครื่องย้ายจากวง LAN หนึ่ง (เช่น `192.168.1.0/24`) ไปอีกวง (เช่น `10.0.0.0/24`) DHCP server ของวงใหม่จะแจก IP ใหม่เสมอ — โปรแกรมระดับ user-space **ไม่สามารถบังคับให้ IP กายภาพของ DHCP เดิมใช้งานได้บนคนละ subnet** ได้ ดังนั้น pogdb ออกแบบให้ "ที่อยู่คงเดิม" ได้จริงผ่าน 3 ชั้น:

| ชั้น | ใช้เมื่อ | กลไก | ที่อยู่ที่เห็นคงเดิม |
|---|---|---|---|
| **1. Localhost (in-host)** | แอป/ORM รันบนเครื่องเดียวกัน | bind ที่ `127.0.0.1:6767` / `58008` เสมอ (แยกจาก NIC ภายนอก) | `127.0.0.1` — ไม่เปลี่ยนไม่ว่าจะย้าย Wi-Fi/LAN กี่ครั้ง |
| **2. Stable Identity + Dynamic Re-announce (in-daemon)** | เครื่องอื่นในวง LAN เดียวกัน | (a) เมื่อเปิด LAN จะ bind listener ที่ **`0.0.0.0` / `::`** (wildcard) ไม่ใช่ IP ของ NIC ใด NIC หนึ่ง — ไม่ต้อง restart ตอนย้ายวง; (b) ผูกตัวตนด้วย **`instance_id` (UUID v4 ถาวร)** + **TLS cert/fingerprint เดิม**ใน `~/.pogdb/tls/` ทำให้ device token และ SCRAM credential **ไม่หลุด**เมื่อ IP เปลี่ยน; (c) มี **network-change watcher** ตรวจจับ NIC up/down และ IP เปลี่ยน → ส่ง mDNS goodbye/re-announce + UDP beacon บนวงใหม่ทันที และเก็บกวาด stale sockets; (d) payload ของ beacon/TXT ใส่ `id=<instance_id>`, `fp=<sha256>`, `addrs=[...]` เพื่อให้ client จับคู่และ reconnect เองได้โดยไม่ต้อง pair ใหม่ | `<hostname>-pogdb.local` + `instance_id` (resolve เป็น IP ใหม่อัตโนมัติ) |
| **3. Pinned Overlay / Virtual IP (เมื่อบังคับต้องเป็น IP ตัวเลขเดิมเป๊ะ ๆ)** | ต้องใช้ **IP เดียวกันเป๊ะ** ข้ามทุกวง LAN/Wi-Fi/hotspot หรือใส่ใน connection string แบบ static IP | ตั้งค่า `advertise_ip = "<overlay-ip>"` (เช่น IP ของ **Tailscale / WireGuard / ZeroTier**) หรือเปิด `prefer_overlay = true` — pogdb จะใช้ IP เสมือนนี้เป็น primary URL ใน QR code, `pogdb lan status`, และ WebUI โดยไม่ผูกกับ DHCP ของวงใด | เช่น `100.x.y.z` (คงเดิมข้ามทุกเครือข่าย) |

**ลำดับการเลือกที่อยู่ (Address Resolution Order — ขอบเขตวง LAN เดียวกัน):**
1. Loopback: `127.0.0.1` / `pogdb.localhost` (สำหรับ local client เสมอ)
2. `advertise_ip` ที่ผู้ใช้ระบุไว้แบบตายตัว (ถ้าตั้งค่าและไม่ใช่ `"auto"`)
3. Stable mDNS local domain: `<mdns_name>.local` (default `<hostname>-pogdb.local`; resolve ผ่าน mDNS / UDP beacon ตาม `instance_id`)
4. Current active LAN IPv4 (fallback สำหรับเครื่องที่ไม่รองรับ `.local` เช่น Android/บาง router)
*(หมายเหตุ: ถ้าอนาคตต้องการข้ามวง LAN / คนละ subnet ให้ใช้ overlay อย่าง Tailscale/WireGuard กับ `advertise_ip`)*

**พฤติกรรมเมื่อย้ายวงแลน (zero-downtime for local, fast-recover for LAN):**
- TCP connections บน `127.0.0.1` **ไม่หลุด** และ session/transaction ยังทำงานต่อได้ปกติ
- LAN sockets ที่ผูกอยู่กับ IP เก่าจะถูกตรวจพบว่า stale (TCP keepalive / write error) และปล่อย slot ของ Session Scheduler ทันที (ไม่ค้าง lock)
- Listener บน `0.0.0.0` รับ connection จาก IP ใหม่ได้ทันทีโดยไม่ต้อง restart daemon
- Client ที่ pair ไว้แล้ว (Studio / CLI) resolve `instance_id` ใหม่ผ่าน mDNS/UDP beacon แล้ว reconnect ด้วย token เดิมได้โดยไม่ต้องกรอก pairing code ใหม่
- `pogdb doctor` ตรวจและเตือนถ้าผู้ใช้ bind `pg_host`/`ui_host` ไปที่ LAN IP เฉพาะ (เช่น `192.168.1.18`) แทน `0.0.0.0` หรือ overlay IP

---

## 12. CLI Surface (v1)

| คำสั่ง | ทำอะไร |
|---|---|
| `pogdb up [--warm]` / `pogdb down` | เริ่ม/หยุด daemon (spawn detach; single instance lock) |
| `pogdb status` / `ps` | daemon, workspaces (state, pinned, size), connections, LAN state |
| `pogdb create <name> [--from-snapshot <label>\|--from-branch <b>] [--ext <e>...]` | สร้าง workspace (template clone, init extensions) |
| `pogdb ls` | list workspaces + branches + last used + size |
| `pogdb url <name> [--branch b\|--db d]` | พิมพ์ `postgresql://postgres@127.0.0.1:6767/<name>?sslmode=disable` (และ `--shadow` สำหรับ shadow URL) |
| `pogdb run <name> [--branch b] [--] <cmd…>` | ensure daemon + workspace → ฉีด `DATABASE_URL` (และ `SHADOW_DATABASE_URL` ถ้าเจอ Prisma) → รัน command |
| `pogdb sql <name> [query] [-f file]` | query เดียว/อ่านจาก stdin/ไฟล์ (internal client; JSON/table output) |
| `pogdb shell <name>` | psql (ผ่าน connection URL) หรือ interactive REPL ถ้าไม่มี psql |
| `pogdb ui [name] [--no-open]` | เปิด WebUI + token URL |
| `pogdb snapshot <name> [label]` / `restore <name> <label>` / `snapshots <name>` | จัดการ snapshot |
| `pogdb branch <name> <branch> [--from <b>]` / `branch ls|rm` | จัดการ branch |
| `pogdb reset <name> [--hard]` | ล้างข้อมูล (คืน template/snapshot ล่าสุด; drain ก่อน) |
| `pogdb rm <name> [--force]` | ลบ workspace |
| `pogdb dump <name> [file.sql]` / `pogdb load <name> <file.sql>` | export/import ผ่าน PGlite (pg_dump-compatible SQL ถ้าเป็นไปได้) |
| `pogdb ext add <name> <ext>` / `ext ls` | จัดการ extension (M4) |
| `pogdb lan on\|off\|status\|pair\|devices\|revoke` | จัดการ LAN broadcast + pairing |
| `pogdb discover` | ค้นหา pogdb ใน LAN |
| `pogdb logs [-f] [--ws name]` | ดู log |
| `pogdb link [name]` | สร้าง `.pogdb.toml` ในโปรเจกต์ปัจจุบัน (auto-detect ชื่อจาก package.json/Cargo.toml) |
| `pogdb doctor` | ตรวจ payload, wasmtime cache, port, stale lock, LAN/firewall, extensions |
| `pogdb config get\|set` | จัดการ config |
| `pogdb upgrade` | เปลี่ยนเวอร์ชัน PGlite/engine (snapshot ก่อน, migration path ชัดเจน) |

- **`.pogdb.toml` + `link`:** หลัง link ใช้ `pogdb run -- <cmd>` โดยไม่ต้องระบุชื่อ; `pogdb run` auto-set `DATABASE_URL` (และ `SHADOW_DATABASE_URL` สำหรับ Prisma) + `PGSSLMODE=disable` (loopback)
- **Auto-create:** `pogdb run <name>` สร้าง workspace ให้ถ้ายังไม่มี (แจ้งให้เห็น); คำสั่งอื่นต้อง `create` เอง

---

## 13. Rust Workspace & Module Map

```
pogdb/
├── Cargo.toml                     # workspace
├── crates/
│   ├── pogdb-cli/                 # clap entrypoint, subcommands, output (table/json), auto-spawn daemon
│   ├── pogdb-core/                # config, paths (POGDB_HOME), registry, naming/slug, errors, project file (.pogdb.toml)
│   ├── pogdb-daemon/              # daemon main, control RPC (JSON-lines over unix sock/named pipe), state, lifecycle
│   ├── pogdb-proxy/               # wire gateway: handshake synth, auth (SCRAM), TLS, framing, name virtualization,
│   │                              #   Session Scheduler, virtual DB interception, cancel, error synthesis
│   ├── pogdb-runtime/             # Wasmtime host: module cache, instance pool, PGlite ABI bridge, epoch interrupt
│   ├── pogdb-vfs/                 # Rust VFS: page cache, write-behind, CoW snapshot, persistence (reflink/copy), template
│   ├── pogdb-workspace/           # workspace manager: open/suspend/evict, snapshots, branches, virtual DBs, extensions
│   ├── pogdb-web/                 # axum HTTP + WS API, embedded static assets (rust-embed), auth (loopback token + device)
│   ├── pogdb-lan/                 # mDNS (_pogdb._tcp), UDP beacon, pairing codes, device tokens, discovery client
│   ├── pogdb-bundle/              # build.rs: fetch/pin PGlite artifacts + extensions, zstd, include_bytes!, runtime extract + sha256
│   └── pogdb-engine/              # (แยกไว้) Engine trait + NativePg (อนาคต) — ตอนนี้มีแค่ PGlite impl
└── compat/                        # ORM compatibility harness (Prisma/Drizzle/Kysely/TypeORM/MikroORM/knex/raw) + reports
```

### Engine / Runtime trait (ร่าง)

```rust
/// หนึ่ง workspace = หนึ่ง engine instance (PGlite WASM)
pub trait Engine: Send + Sync {
    /// เปิด/โหลด workspace (จาก template, snapshot, หรือ data dir) — idempotent
    async fn open(&self, ws: &WorkspaceId) -> Result<EngineHandle>;
    async fn suspend(&self, ws: &WorkspaceId) -> Result<SnapshotInfo>;
    async fn drop_instance(&self, ws: &WorkspaceId) -> Result<()>;

    /// protocol hook: ส่ง framed bytes ต่อ quantum แล้ว pump response กลับ
    async fn exchange(&self, h: &EngineHandle, request: Bytes, cancel: CancelToken) -> Result<ResponseStream>;
}

pub trait SessionFrontend { /* handshake, auth, framing, virtualization */ }

// crate-ish ภายใน pogdb-runtime:
//   PGliteInstance { store: Store<HostState>, vfs: Arc<Vfs>, ... }
//   exports: pgl_set_rw_cbs, PostgresMainLoopOnce, initdb entry
```

### Dependencies ที่คาดว่าจะใช้

| Crate | ใช้ทำอะไร |
|---|---|
| `tokio` | async runtime, TCP/Unix listener, HTTP, timers, process (CLI spawn) |
| `wasmtime` (44+) | WASM runtime; AOT cache; epoch interruption; pooling allocator |
| `axum` + `tower-http` | WebUI HTTP/WS |
| `rust-embed` / `include_dir` | embed frontend assets |
| `mdns-sd` | mDNS/DNS-SD advertise + browse |
| `socket2` | UDP broadcast beacon, interface enumeration |
| `rustls` + `tokio-rustls` + `rcgen` | TLS สำหรับ LAN, self-signed cert |
| `clap` (derive) | CLI |
| `serde` / `serde_json` / `toml` | config, registry, RPC, project file |
| `bytes` | zero-copy buffers ใน proxy |
| `sha2`, `hmac`, `argon2` (หรือ `scram`/`pgwire` auth helpers) | SCRAM-SHA-256, token hash, checksum |
| `fd-lock` / `fs4` | daemon lock, workspace lock |
| `tracing` + `tracing-subscriber` | logs |
| `zstd` | compress/decompress bundled artifacts & snapshots |
| `reflink` (หรือ raw ioctl/clonefile/FSCTL) | FS clone สำหรับ branch/snapshot |
| `thiserror` / `anyhow` | errors |
| `directories` | platform paths |
| `uuid` | pairing codes/tokens |

> ตรวจ license ของ `pglite-oxide` / `libpglite` ก่อนตัดสินใจ reuse โค้ดบางส่วน (แนวคิด): ถ้าไม่ compatible ให้เขียน host layer เองโดยอิงเอกสาร PGlite/upstream build

---

## 14. Security

- **Loopback:** trust (ไม่ต้อง password) — เหมือน dev tool ทั่วไป; WebUI มี token กัน CSRF/tab อื่น
- **LAN:** default ปิด; เปิดแล้วต้อง pair; pg wire = SCRAM-SHA-256 + TLS; workspace ต้อง `shared = true`; device token revoke ได้; pairing code อายุ 2 นาที
- **Filesystem:** `~/.pogdb` 0700; `ui.token`, `access.json`, TLS key 0600; artifact ตรวจ sha256 ก่อนแตก; ไม่ execute อะไรจาก `.pogdb.toml` (declarative เท่านั้น)
- **Config ที่รับจาก client:** connection `options` (`-c ...`) ส่งต่อเฉพาะ session; ไม่มีทางสั่ง shell/อ่านไฟล์ host ผ่าน SQL (PGlite WASM อยู่ใน sandbox ของ VFS ของเรา — ไม่มี access ถึง filesystem จริงนอกจาก VFS ที่เรา preopens)
- **Supply chain:** pin PGlite artifact + extension hash ใน source; `THIRD_PARTY_LICENSES`; `cargo deny`
- **Threat model ที่ไม่ครอบคลุม:** ผู้ใช้เดียวกันในเครื่อง (trusted); LAN ที่ถูก MITM (TLS self-signed — ผู้ใช้ต้อง verify fingerprint; หรือใช้ `sslmode=verify-full` กับ cert ที่ export) ; network ข้ามอินเทอร์เน็ต (ไม่มี)

---

## 15. Cross-platform Notes

| หัวข้อ | Linux | macOS | Windows |
|---|---|---|---|
| Binary | x86_64 (+aarch64 ทีหลัง) | arm64 (+x86_64) | x86_64 |
| Control channel | Unix socket | Unix socket | named pipe `\\.\pipe\pogdb-<user>` |
| Listener | TCP + Unix socket (bonus) | TCP + Unix socket | TCP |
| Wasmtime | ✓ | ✓ | ✓ (มี `.cwasm` cache ใช้ร่วม) |
| FS clone | btrfs/XFS reflink (`FICLONE`) | APFS (`clonefile`) | ReFS/NTFS (Win11 `FSCTL_DUPLICATE_EXTENTS`) |
| LAN discovery | mDNS (Avahi/Multicast) + UDP beacon | Bonjour/mDNS + UDP beacon | mDNS + UDP beacon (firewall prompt) |
| Idle unload | drop instance | drop instance | drop instance |
| GUI/WebUI | browser | browser | browser |

- **Windows:** TCP only สำหรับ pg wire (named pipe สำหรับ control); firewall prompt เมื่อเปิด LAN; ระวัง SmartScreen กับ binary ใหญ่ (code-sign ในอนาคต)
- **Payload:** PGlite WASM เป็น platform-independent (ตัวเดียวใช้ได้ทุก OS!) — ต่างจาก v0.1 ที่ต้อง bundle Postgres หลาย platform: binary เล็กลง (~ wasm 16MB + runtime)

---

## 16. Prior Art & Positioning

| โปรเจกต์ | ทำอะไร | pogdb ต่างตรงไหน |
|---|---|---|
| **PGlite** (ElectricSQL) | Postgres WASM, single session, v0.4 เพิ่ม multiplexing/PostGIS | เราใช้เป็น engine; เพิ่ม workspace model, scheduler ที่แข็งแรง, VFS/perf layer, WebUI, LAN |
| **`@electric-sql/pglite-socket`** | TCP/socket server + multiplexer บน Node | มีบั๊ก #1046/#958/#1181; ต้องมี Node; ไม่มี workspace/snapshot/WebUI/LAN — **เราไม่ใช้** |
| **`npx prisma dev` / `@prisma/dev`** | Prisma CLI รัน PGlite + pglite-socket 1 session สำหรับ local dev | ผูกกับ Prisma เท่านั้น; ไม่มี workspace หลายโปรเจกต์/WebUI/LAN/branch; **แต่พิสูจน์ demand** — เราต้อง compatible กับ Prisma client/CLI |
| **`prisma-pglite-bridge`** | in-process bridge Tests/Prisma บน PGlite + `PGliteServer`, snapshot reset, query trail | เป็น library สำหรับ test (Node); ไม่มี standalone daemon, รองรับหลาย workspace, WebUI, LAN; เราได้แนวคิดไปปรับใช้ (shadow DB, statement cache, reset) |
| **`pglite-oxide`** (Rust) | PGlite WASI ใน Wasmtime, `Pglite` + `PgliteServer`, template clone | เป็น library/host เดี่ยว ไม่มี multiplexer/workspace orchestration/WebUI/LAN — ใช้เป็นแนวทาง host layer |
| **`pglite-go`** (Go) | PGlite บน wasmtime/wazero + hand-written host layer, direct wire | Go, single connection, ไม่มี ORM compat layer/workspace/WebUI/LAN |
| **`libpglite`** (Rust) | Facade + replaceable native plugin ABI | เป็น abstraction ที่ยังไม่นิ่ง — ติดตาม |
| **Docker / Supabase CLI / Neon local** | local Postgres stacks | หนัก, ต้อง Docker, ไม่มี workspace-per-project + WebUI + LAN |

---

## 17. Roadmap

| Milestone | ขอบเขต | เกณฑ์ผ่าน |
|---|---|---|
| **M0 — Spike (2 สัปดาห์)** | Wasmtime + PGlite WASI artifact (bundled); Rust VFS ขั้นต่ำ (in-memory + save/load dir); protocol bridge; 1 workspace; `pg`/`psql` ต่อได้ (1 connection); ประเมิน `pglite-oxide` เป็น base | `psql -c 'select 1'` + `pg` query + Prisma `findMany` ผ่าน `PgliteServer`-style bridge; วัด warm start / query latency / RSS ได้ |
| **M1 — Core daemon + Workspace + Scheduler** | daemonize + control socket; registry/workspace create/list/rm; Session Scheduler (batch atomicity, name virtualization, reset, tx pinning, cancel); virtual DB + shadow; `run`/`url`/`sql`/`reset`; single binary | compat harness Prisma core + migrate dev/db push ผ่าน ≥ 95%; concurrency repro (#1046) ผ่าน 500 iterations หลาย connection; ไม่มี deadlock |
| **M2 — Performance + Snapshot/Branch** | write-behind VFS, CoW snapshot, template cluster cache, idle unload/resume, `.cwasm` cache, snapshot/restore/branch commands; compat harness ครบทุก ORM ตาม §7.3 + `COMPATIBILITY.md` | เป้า perf §8 ผ่านส่วนใหญ่; Prisma/Drizzle/Kysely/TypeORM ผ่านเกณฑ์; branch/reset ทำงานกับ workspace |
| **M3 — WebUI + LAN** | axum WebUI (overview/sql/schema/table/snapshots/logs), embedded assets; mDNS + UDP beacon; pairing + device tokens; SCRAM + TLS; `lan` commands + `discover`; `shared` allowlist | เปิด WebUI ใน browser ใช้งานได้ครบ; มือถือใน LAN pair ได้และ query ผ่าน WebUI; pg client ต่างเครื่องต่อด้วย SCRAM+TLS ผ่าน; ปิด LAN แล้วไม่เหลือ listener |
| **M4 — Polish & Extend** | extension manager (pgvector/PostGIS on-demand), export/import (`dump`/`load`), `upgrade` flow, custom PGlite build options, `libpglite`/native engine ประเมิน, TUI/CLI niceties, code-sign | upgrade ข้าม PGlite version ได้โดย snapshot + migration; extensions เพิ่มได้โดยไม่ต้อง build ใหม่ |

---

## 18. Risks & Mitigations

| ความเสี่ยง | ผลกระทบ | การลดความเสี่ยง |
|---|---|---|
| PGlite single-session → concurrency แบบ serialize | ORM/แอปที่พึ่ง concurrent queries หลาย session ช้า/ค้างเมื่อมี long transaction | Scheduler + pinning ที่ deterministic; `statement_timeout`/idle-tx warning; document ชัด; WebUI แสดงคิว/ผู้ถือ lock |
| บั๊ก upstream ของ pglite multiplexer (#1046 ฯลฯ) | ถ้าเราใช้ `pglite-socket` ต่อ → deadlock/interleave | เราไม่ใช้ — เขียน scheduler เองใน Rust + test repro จาก issue เป็น regression tests |
| ความไม่นิ่งของ PGlite WASI build / ABI ภายใน (`pgl_set_rw_cbs`, `PostgresMainLoopOnce`) | upgrade PGlite แล้วพัง | pin version; adapter `Engine`; integration tests ต่อ artifact; ติดตาม upstream (v0.4 แยก initdb แล้ว, multi-instance กำลังมา) |
| `pglite-oxide`/`libpglite` license หรือ API ไม่เหมาะ | ต้องเขียน host layer เอง (เวลาเพิ่ม) | ตรวจ license ก่อน M0; host layer เป็น module แยก; ถ้า reuse ได้ใช้เป็น base แล้ว patch VFS |
| Prisma shadow DB / `CREATE DATABASE` flow ต่างจากที่คาด | `migrate dev` ล้ม | สองทาง: SHADOW_DATABASE_URL (auto) + proxy intercept; compat harness รันจริงกับ Prisma CLI ทุก CI |
| Prisma/ORM บางตัวใช้ prepared-statement name / pipeline pattern แปลก ๆ | statement virtualization พลาด | fuzz/property test บน framer; compat suite ครอบ unknown; error message ชัดเมื่อ rewrite ไม่ได้ |
| `bytea`/binary format ต่างกันตาม client (`text` vs `binary` result format) | ข้อมูลเพี้ยน (เช่น P2023) | proxy ไม่แก้ payload — ส่ง bytes ตาม protocol ตรง ๆ; เพิ่ม regression test `Bytes`/`bytea` |
| WASM ช้ากว่า native (perf) | ผู้ใช้รู้สึกช้าเมื่อ query หนัก | perf layer §8; ตั้ง expectation ตรง ๆ; วัดต่อ release; เปิดทาง `Engine` trait ให้ native ในอนาคต |
| LAN เปิดแล้วโดนเข้าถึงจากเครื่องอื่น | ข้อมูลรั่ว / DB ถูกแก้ | default ปิด; pairing + device token; SCRAM+TLS; per-workspace `shared`; revoke; firewall guidance |
| mDNS ใช้ไม่ได้ในบาง network (Windows/AP isolation) | เครื่องอื่นหาไม่เจอ | UDP broadcast fallback + แสดง URL/QR ให้กรอกเอง |
| ย้ายวง LAN แล้ว IP เปลี่ยน (DHCP) | connection string / paired device ชี้ไป IP เก่า | bind `0.0.0.0` + `instance_id`/cert ถาวร + network-change watcher re-announce (§11.3); ถ้าต้องการ IP ตัวเลขคงเดิมข้ามวงให้ใช้ overlay IP (`advertise_ip` / Tailscale / WireGuard) |
| WebUI เป็นช่องโหว่ (XSS/CSRF/SSRF ผ่าน SQL?) | ความปลอดภัย | token + same-origin; ไม่ render HTML จาก SQL; SQL editor เป็น text; sanitize table names; CSP; WebUI ใช้ scheduler เดียวกัน |
| Binary size (wasmtime + wasm) | ดาวน์โหลดใหญ่ (~40–60MB) | zstd + slim build (ดาวน์โหลด wasm ครั้งแรก); ระบุขนาดชัด |

---

## 19. Open Questions (ต้องการคำตอบก่อน/ระหว่าง M0)

1. **LAN default:** เปิดไว้เลยเมื่อรัน daemon (discoverable แต่ต้อง pair) หรือ default ปิดจนสั่ง `pogdb lan on`? (เอกสารเสนอ: ปิดเป็น default)
2. **WebUI scope v1:** เอาแค่ Overview + SQL Editor + Schema Browser พอ หรือต้องมี Table editor (inline edit) ตั้งแต่ v1?
3. **Frontend stack ของ WebUI:** React+Vite หรือ Svelte? (มีผลกับ asset size)
4. **Host layer:** ลอง reuse `pglite-oxide` (ถ้า license โอเค) แล้ว patch VFS/scheduler หรือเขียน Wasmtime host เองทั้งหมดตั้งแต่ M0?
5. **PGlite version pin:** เริ่มที่ 0.5.x (เสถียร, WASI build มี) หรือรอ 0.6.x? และจะเลือก PG 17 หรือ 18 build?
6. **Extension set เริ่มต้น:** `pgvector` + `pg_crypto` + `uuid-ossp` + `pg_trgm` พอไหม? PostGIS (ใหญ่) ต้องมีใน v1 หรือไม่?
7. **ชื่อ/รูปแบบ URL:** `<ws>~<branch>` และ `<ws>/<db>` โอเคไหม? `pogdb run <name> -- <cmd>` ต้องการ auto-create workspace ไหม?
8. **CI:** ยืนยันว่าไม่ต้องมี mode สำหรับ CI ใน v1 (แต่ compat harness ของเรา รันใน CI ของ repo)

---

## 20. Appendix — Protocol & Scheduler Reference

### 20.1 Frontend message types ที่ proxy ต้องรู้จัก

```
'Q'  Query              simple query (atomic unit จน ReadyForQuery)
'P'  Parse              (stmt name, SQL, param OIDs)     — extended batch เริ่ม
'B'  Bind               (portal, stmt, param formats, params, result formats)
'D'  Describe           ('S'|'P', name)
'E'  Execute            (portal, max rows)
'C'  Close              ('S'|'P', name)
'H'  Flush              — ต้องตอบกลับทันที (ห้าม buffer ค้าง)
'S'  Sync               — จบ extended batch + ขอ ReadyForQuery
'X'  Terminate          — ปิด session (ไม่ส่งต่อ backend)
'd'/'c'/'f'  CopyData / CopyDone / CopyFail
'F'  FunctionCall       (legacy; ตอบ ErrorResponse unsupported)
p     PasswordMessage / SASL  — ใช้ตอน handshake เท่านั้น (proxy ตอบเอง)
```

### 20.2 Message name rewriting (pseudo)

```
fn scoped(conn_id, name) -> String {
    if name.is_empty() { format!("pogdb_c{conn_id}__unnamed") }
    else               { format!("pogdb_c{conn_id}_{name}") }
}
Parse:   stmt = scoped(conn_id, stmt)
Bind:    portal = scoped(conn_id, portal); stmt = scoped(conn_id, stmt)
Describe: kind=='S' ? scoped(stmt) : scoped(portal)
Execute: portal = scoped(portal)
Close:   kind=='S' ? scoped(stmt) : scoped(portal)
```

> ต้อง rewrite length prefix ของ message หลังเปลี่ยนชื่อ (ความยาวชื่อเปลี่ยน) — ทำใน buffer เดียว ไม่แตก message
> `Flush` ต้องส่งต่อทันทีและ pump response จนถึงจุดที่ backend หยุด (ไม่รอ Sync) — ยังคงถือ ownership ระหว่าง batch

### 20.3 Quantum state machine

```
        ┌──────────┐   client msg (Q / extended / Copy)   ┌────────────┐
        │  WAITING │ ─────────────────────────────────────▶ │ OWNED      │
        └──────────┘                                        └─────┬──────┘
             ▲                                                      │ ReadyForQuery ครบ quantum
             │                                                      │ && tx_state == 'I'
             │                                                      │ && !in_batch && !in_copy
             └──────────────────────────────────────────────────────┘
                     (ถ้า tx_state != 'I' หรือ pinned → คง OWNED ต่อ)
```

### 20.4 การตอบ error ที่ proxy สร้างเอง (protocol-level)

```
ErrorResponse ('E'):
  'S' "ERROR" \0
  'V' "ERROR" \0
  'C' "<sqlstate>" \0          // เช่น 3D000 (unknown workspace), 28P01 (auth failed), 08P01 (protocol)
  'M' "<ข้อความชัดเจน + คำแนะนำ>" \0
  \0
```

- workspace ไม่มี: `3D000` — `"workspace \"x\" not found; run: pogdb create x"` (หรือ auto-create ถ้าเป็น `pogdb run`)
- auth fail: `28P01` — `"invalid password for workspace \"myapp\"; run: pogdb lan token myapp"`
- unsupported feature: `0A000` — `"CREATE DATABASE is handled by pogdb as a virtual database ; use pogdb create ..."`

### 20.5 Virtual database interception

```
statement ขึ้นต้นด้วย CREATE DATABASE <name> ... (ไม่สน case/ช่องว่าง; รองรับ TEMPLATE/OWNER แบบ ignore)
  → proxy: สร้าง workspaces/<ws>/dbs/<name>/ จาก template cluster (ไม่ใช้ข้อมูล main)
  → ตอบ CommandComplete("CREATE DATABASE")
  → ลงทะเบียน virtual_db_name <name> → workspace <ws> ใน registry (สำหรับ startup ถัดไป)

DROP DATABASE [IF EXISTS] <name>
  → ถ้า virtual DB มีอยู่: drain + ลบ directory → CommandComplete("DROP DATABASE")
  → ถ้าเป็น database หลักของ workspace: ปฏิเสธด้วย 0A000 (บอกให้ใช้ `pogdb reset`/`rm`)

startup database = "<name>" ที่ไม่อยู่ในรายการ workspace/branch:
  → ถ้าอยู่ใน virtual_db registry → route ไป workspace เจ้าของ + virtual db
  → ไม่งั้น 3D000
```

### 20.6 Startup packet (client → server)

```
Int32 length | Int32 196608 (3.0) | key\0 value\0 ... \0
keys: user, database, application_name, client_encoding, options, ...
```

- `database` = `<workspace>` | `<workspace>~<branch>` | `<workspace>/<db>` (virtual) — ตาม §5.2
- `options` = `-c key=value` — ส่งต่อให้ backend ต่อ session (ติดอยู่ใน state reset)
- loopback: ข้าม auth (แค่ตอบ AuthenticationOk)
- LAN: บังคับ SCRAM-SHA-256 (และ TLS ถ้า `require_tls`)

---

*เอกสารนี้เป็น living document — อัปเดตเมื่อมีการตัดสินใจใน §19 และทุกครั้งที่ upstream PGlite เปลี่ยน ABI/ฟีเจอร์*
