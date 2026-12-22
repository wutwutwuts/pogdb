# PLAN — แผนงานก่อน/หลังติดตั้ง Rust

> เอกสารคู่กับ [DESIGN.md](DESIGN.md) (§17 Roadmap, §19 Open Questions)
> อัปเดตล่าสุด: 22 ธ.ค. 2026 — Rust runtime, Wire Gateway (`6767`), embedded Studio (`58008`), LAN mDNS + UDP beacon, และ `pogdb-workspace` พร้อมใช้งานแล้ว (cross-platform CI/installer ยังรอทำ)

## 1. สถานะเครื่องตอนนี้ (ตรวจแล้ว)

| รายการ | สถานะ |
|---|---|
| OS | Windows 11 (10.0.26200), x64 |
| Shell | PowerShell 7.7.1 |
| Rust (`rustc` / `cargo` / `rustup`) | ❌ ยังไม่มี |
| MSVC Build Tools (`cl.exe` / `link.exe` / `vswhere`) | ❌ ยังไม่มี — ต้องมีก่อน `cargo build` บน Windows |
| Node.js | ✅ v26.12.1 |
| npm | ✅ 11.20.0 |
| pnpm / corepack | ❌ ยังไม่มี (ใช้ npm หรือ `corepack enable` ทีหลังได้) |
| Docker | ❌ ไม่มี (ไม่ต้องใช้) |
| winget | ✅ มี |
| git | ✅ มี |

> ผมจะ **ไม่ติดตั้ง / ไม่รัน cargo** บนเครื่องนี้ — คำสั่งติดตั้งทั้งหมดด้านล่างเป็นให้คุณรันเองในวันติดตั้ง (install day)

## 2. สิ่งที่ต้องติดตั้ง (install day)

ต้องมี 2 อย่างหลัก (Rust + MSVC linker) และของเสริม:

| # | สิ่งที่ต้องมี | ทำไม | คำสั่ง (รันเอง) |
|---|---|---|---|
| 1 | **Rustup + stable MSVC toolchain** | ตัว compiler/cargo | `winget install --id Rustlang.Rustup` แล้ว `rustup default stable-x86_64-pc-windows-msvc` |
| 2 | **VS 2022 Build Tools + "Desktop development with C++"** | Rust บน Windows ต้องใช้ `link.exe`/Windows SDK ตอน link | `winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"` |
| 3 | rustfmt + clippy | format/lint (quality gate ของ repo) | `rustup component add rustfmt clippy` |
| 4 | (ไม่บังคับ) `cargo-deny` | ตรวจ license/ช่องโหว่ dependency | `cargo install cargo-deny --locked` (ค่อยทำตอน M1+) |
| 5 | (ไม่บังคับ) pnpm | build WebUI frontend / compat harness | `corepack enable` หรือใช้ `npm` ไปก่อน |
| — | Node.js | มีแล้ว v26 — ต้องใช้ตอนทำ compat harness (Prisma/Drizzle/…) | — |
| — | Docker | **ไม่ต้องใช้** | — |

### คำสั่งตรวจรับหลังติดตั้ง (วันติดตั้ง)

```powershell
rustc --version      # ต้องเป็น stable ...-pc-windows-msvc
cargo --version
cargo fmt --version
cargo clippy --version
# ทดสอบ link จริง 1 ครั้ง:
cargo new C:\Users\ttt12\AppData\Local\Temp\hello-pogdb; cd C:\Users\ttt12\AppData\Local\Temp\hello-pogdb; cargo run
```

> หมายเหตุ: ถ้าไม่ติดตั้ง Build Tools จะเจอ error `linker 'link.exe' not found` ตอน build — เป็นปัญหาที่พบบ่อยที่สุดบน Windows
> ทางเลือกที่ไม่แนะนำ: GNU toolchain (`stable-x86_64-pc-gnu`) — Wasmtime/rustls/ring บน Windows ใช้ MSVC เสถียรที่สุด

## 3. งานที่ทำได้เลยตอนนี้ (ยังไม่ต้องมี Rust)

เร่งงานส่วนที่ไม่ต้อง compile เพื่อให้วันติดตั้งเริ่ม M0 ได้ทันที:

| # | งาน | ผลลัพธ์ | ต้องมี Rust? |
|---|---|---|---|
| P1 | ตอบ Open Questions §19 ใน DESIGN.md (ข้อ 1–8) | อัปเดต DESIGN.md v0.3 | ไม่ |
| P2 | ล็อกเวอร์ชัน PGlite + ทำ **artifact manifest** (รายชื่อไฟล์, sha256, ขนาด, ที่มา) | `docs/pglite-artifacts.md` | ไม่ |
| P3 | ตรวจ license ของ `pglite-oxide` / `libpglite` + สรุปว่า reuse หรือเขียน host layer เอง | อัปเดต §19 ข้อ 4 | ไม่ |
| P4 | ออกแบบ **compat harness** (`compat/`) — test cases ของ Prisma/Drizzle/Kysely/TypeORM/MikroORM + baseline | `compat/README.md` + test list; รัน baseline กับ `npx prisma dev` หรือ PGlite ตรง ๆ ได้เพราะ Node มีแล้ว | ไม่ |
| P5 | เขียน **protocol fixtures** (hex/JSON ของ StartupMessage, SSLRequest, Parse/Bind/Execute/Sync, CancelRequest, ErrorResponse) และ unit-test vectors สำหรับ name rewrite | `docs/protocol-fixtures.md` | ไม่ |
| P6 | ออกแบบ **WebUI**: รายการหน้า, API contract (`/api/...`), auth flow | `docs/webui-api.md` (+ wireframe) | ไม่ |
| P7 | ตั้งโครงเอกสาร repo: `docs/`, `compat/`, `COMPATIBILITY.md` skeleton | ไฟล์เอกสาร | ไม่ |
| P8 | (ทางเลือก) เขียน Rust workspace scaffold เปล่า ๆ ตาม §13 | `Cargo.toml`, `crates/*` | เขียนได้ แต่ยัง build ไม่ได้จนติดตั้ง |

**ลำดับที่แนะนำ:** P1 → P2/P3 (คู่กัน) → P4 → P5/P6 → P8

## 4. แผน M0 หลังติดตั้ง Rust (Spike — ~2 สัปดาห์)

เป้าหมาย M0: พิสูจน์ว่า **PGlite WASI รันใน Wasmtime ของ Rust ได้จริง + ต่อด้วย Postgres wire protocol ได้ + Prisma คุยได้ (1 connection)** และได้ตัวเลข performance จริง

| ขั้น | งาน | เกณฑ์เสร็จ | เวลา |
|---|---|---|---|
| M0.0 | ตรวจ toolchain ตาม §2 (`cargo run` hello world ผ่าน) | compile + link ผ่าน | 0.5 วัน |
| M0.1 | Scaffold workspace ตาม DESIGN §13: `pogdb-core`, `pogdb-runtime`, `pogdb-vfs`, `pogdb-proxy`, `pogdb-cli` (เวอร์ชันเปล่า) + `cargo check` ผ่าน | `cargo check --workspace` ผ่าน | 1–2 วัน |
| M0.2 | `pogdb-bundle`: ดาวน์โหลด PGlite artifact ตามที่ pin + ตรวจ sha256 + ฝัง `include_bytes!` (zstd) + แตกครั้งแรกไป `~/.pogdb/bin/` | `pogdb` รันแล้วได้ไฟล์ครบใน `~/.pogdb/bin/` | 2–3 วัน |
| M0.3 | **Wasmtime spike:** instantiate PGlite WASI, เรียก `initdb`, เปิด backend session, ส่งข้อความ protocol ตรง ๆ; วัด cold/warm start, RSS, query latency; ตัดสินใจ base (reuse `pglite-oxide` บางส่วน หรือ own host layer) | `SELECT 1` ผ่าน protocol hook ใน Rust ได้ + ตัวเลข benchmark | 3–5 วัน |
| M0.4 | **Single-client wire bridge:** TCP `127.0.0.1:15433` → synthesize handshake → ส่ง/รับกับ PGlite; ทดสอบ `psql` และ `pg` (`select 1`, `create table`, `insert`, `select`) | `psql` + `node-postgres` ต่อได้ | 3–4 วัน |
| M0.5 | **Smoke กับ Prisma:** `prisma db push` + CRUD เบื้องต้นผ่าน proxy (1 connection) + บันทึกปัญหาที่เจอ; สรุป M0 report | CRUD พื้นฐานผ่าน; รายงานผล + go/no-go M1 | 2–3 วัน |

### Exit criteria ของ M0

- [ ] `cargo build --release` ผ่านบน Windows x64 → ได้ `pogdb.exe` ตัวเดียว
- [ ] `pogdb` แตก artifact + รัน PGlite WASI ได้โดยไม่ต้องมี Node
- [ ] `psql` / `pg` ต่อ workspace เดียวได้ (1 connection)
- [ ] Prisma CRUD พื้นฐานผ่าน (1 connection; ยังไม่ต้องมี pool/shadow)
- [ ] มีตัวเลขจริง: warm start, cold first run, query latency p50, RSS idle

### จุดเสี่ยงที่ต้องเฝ้าตอน M0

| เสี่ยง | สัญญาณ | ทางออก |
|---|---|---|
| PGlite WASI build ต้องใช้ wasm EH (exception handling) / `setjmp`-`longjmp` | instantiate/trap ตอน initdb | เปิด feature ที่ถูกใน Wasmtime; ดู patch จาก issue #1071 / `pglite-go` / `pglite-oxide` |
| ABI/protocol hook ไม่ตรงกับที่เอกสาร | export ไม่ครบ, signature ไม่ตรง | ตรวจ source `pglite-oxide` / `pglite-go` เป็นแนวทาง; ถ้าไม่ไหวใช้ Emscripten artifacts + host function layer |
| VFS preopens/ paths (`/tmp/pglite/base`, `/dev/urandom` ฯลฯ) | Postgres start ไม่ขึ้น | ทำ VFS preopen ตาม `pglite-oxide` runtime notes |
| compile Wasmtime ครั้งแรกช้า / binary ใหญ่ | build นาน | ใช้ prebuilt feature ตาม default; วัดขนาดจริง |
| License ของ host layer ตัวอย่างไม่เหมาะ | ใช้โค้ดไม่ได้ | เขียน host layer เองโดยอิง public docs/ABI (ตรวจ P3 ก่อน) |

## 5. หลัง M0 (สรุปจาก DESIGN §17)

| Milestone | เนื้อหา | เกณฑ์ผ่าน |
|---|---|---|
| M1 | daemon + workspace manager + Session Scheduler (batch atomicity, name virtualization, reset, pinning, cancel) + virtual DB/shadow + `pogdb run/url/sql/reset` | Prisma compat ≥95% (core + migrate); concurrency repro #1046 ผ่าน |
| M2 | VFS write-behind, CoW snapshot, template cache, idle unload, `.cwasm`, snapshot/branch commands + compat harness ครบทุก ORM | perf targets §8 + `COMPATIBILITY.md` |
| M3 | WebUI (axum + embedded assets) + LAN (mDNS + UDP beacon + pairing + SCRAM/TLS) | ใช้ WebUI ครบ + เครื่องอื่นใน LAN pair/query ได้ |
| M4 | extension manager, dump/load, upgrade flow, custom PGlite build options, polish | อัปเกรด PGlite ได้โดยไม่ข้อมูลหาย; เพิ่ม extension ได้ |

## 6. สิ่งที่ต้องตัดสินใจก่อนลงมือ (Open Questions — DESIGN §19)

ถ้าไม่ระบุ จะใช้ **ค่าแนะนำ** ด้านล่างนี้:

| # | คำถาม | ค่าแนะนำ |
|---|---|---|
| 1 | LAN default | **ปิด** — เปิดด้วย `pogdb lan on` |
| 2 | WebUI v1 scope | Overview + SQL Editor + Schema Browser + Table browse/edit + Snapshots/Branches + LAN page |
| 3 | Frontend stack | **Svelte + Vite** (เล็ก) หรือ React + Vite — เลือกตอน P6 |
| 4 | Host layer | ตรวจ license `pglite-oxide` ก่อน (P3); ถ้าใช้ได้ → reuse host layer เป็นฐานแล้ว patch VFS/scheduler; ถ้าไม่ได้ → own layer ตามแนว pglite-go |
| 5 | PGlite version | **0.5.x** (เสถียร, WASI build มี) — PG 17 build ก่อน; ดู 18 ตอน upgrade |
| 6 | Extensions เริ่มต้น | `pgvector`, `pgcrypto`, `uuid-ossp`, `pg_trgm`; PostGIS เลื่อนไป M4 |
| 7 | URL / auto-create | `<ws>~<branch>`, `<ws>/<db>`; `pogdb run` auto-create ได้ |
| 8 | CI | ไม่ทำ mode CI ใน v1 (compat harness รันใน CI ของ repo เท่านั้น) |

> ตอบเฉพาะข้อที่อยากเปลี่ยน ที่เหลือใช้ค่าแนะนำได้เลย

## 7. ขั้นถัดไปทันที

1. คุณตอบ Open Questions (§6) — หรือบอก "ใช้ค่าแนะนำทั้งหมด"
2. ผมเริ่มงาน P2–P6 ที่ไม่ต้องมี Rust ได้เลย (artifact manifest, compat harness spec/tests, protocol fixtures, WebUI API)
3. เมื่อคุณติดตั้ง Rust ตาม §2 เสร็จ → บอกผม → เริ่ม M0.0 ตาม §4
