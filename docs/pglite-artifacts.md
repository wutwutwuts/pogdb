# PGlite artifact manifest (P2)

> ที่มา: [crates/pogdb-bundle/pglite.toml](../crates/pogdb-bundle/pglite.toml) — เป็น single source of truth
> อัปเดตล่าสุด: 20 ธ.ค. 2026

## เวอร์ชันที่ pin

| รายการ | ค่า |
|---|---|
| PGlite | **0.5.17** |
| PostgreSQL (ในตัว WASM) | **18.7** |
| License | Apache-2.0 (`@electric-sql/pglite`) |
| Source | `https://registry.npmjs.org/@electric-sql/pglite/-/pglite-0.5.17.tgz` |
| Tarball SHA-256 | `132272b9aab15c88a6643af74a0e6e739f2fe85fe11dcb8610d7560692199259` |
| Tarball size | 9,321,695 bytes |

**ทำไม 0.5.17 ไม่ใช่ 0.6.3 (latest บน npm ตอนนี้):** 0.6.3 ย้ายไป PostgreSQL 19.0 ซึ่งยังใหม่เกินไปสำหรับ ORM
(Prisma/Rails Sequel/ฯลฯ) — 0.5.17 ใช้ PG 18.7 และเป็น WASI build (`wasi_snapshot_preview1`) เหมือนกัน
การอัปเกรดเป็น 0.6.x วางแผนไว้ที่ M4 (`pogdb upgrade`)

## ไฟล์ที่ฝังใน binary

| name | archive path | size (raw) | sha256 | zstd ใน binary |
|---|---|---|---:|---:|
| `pglite.wasm` | `package/dist/pglite.wasm` | 9,118,807 | `2a5dccbcdf80f54ef9c6333732251e176ffbcbdba59d63c01501263611a053ea` | ~3.02 MB |
| `initdb.wasm` | `package/dist/initdb.wasm` | 298,788 | `0aac6ef715908003eb53fb354f603e7a5e8aa72ab48018633565f889f42335c1` | ~129 KB |
| `pglite.data` | `package/dist/pglite.data` | 6,241,295 | `e65074d978d05ac408d5aa157930d4fd458879fdd62ba85d8a9e885b933de8fa` | ~1.51 MB |

รวม payload ที่ฝังใน binary ≈ **4.44 MB** (zstd level 12) → แตกเป็น ~15.6 MB ที่ runtime

หมายเหตุจาก inspect binary: `pglite.wasm` import `wasi_snapshot_preview1`, export `memory`, `_initialize`,
และมี symbol `pgl_set_rw_cbs` (protocol hook ของ PGlite) — ยืนยันว่าใช้กับ Wasmtime/WASI host ได้

## ยังไม่ฝังใน M0.2

Tarball มี extension archive แยก (`pgcrypto.tar.gz`, `pg_trgm.tar.gz`, `uuid-ossp.tar.gz`, ...)
แต่ **pgvector ไม่อยู่ใน `@electric-sql/pglite`** (เป็น package/ build แยก) — จะจัดการตอน extension manager (M4)
ส่วน M0.3 ใช้แค่ 3 ไฟล์หลักพอ

## How it works

1. `crates/pogdb-bundle/pglite.toml` เก็บ pin (version, URL, sha256, ขนาด, รายชื่อไฟล์)
2. `build.rs`:
   - ตรวจ cache ที่ `target/pogdb-artifacts/` (override ด้วย `POGDB_ARTIFACT_CACHE`)
   - ถ้ายังไม่มี/ไม่ตรง sha256 → ดาวน์โหลด tarball, ตรวจ sha256/size, แตกเฉพาะไฟล์ใน manifest, ตรวจ sha256 แต่ละไฟล์
   - บีบอัดด้วย zstd แล้ว emit `$OUT_DIR/embedded.rs` ที่มี `include_bytes!`
   - `POGDB_OFFLINE=1` = ห้ามดาวน์โหลด (cache ต้องพร้อม)
3. Runtime (`pogdb_bundle::ensure_installed`):
   - แตกไฟล์ที่ขาด/เสียลง `~/.pogdb/bin/pglite-<version>/` (temp file + rename, ตรวจ sha256 ก่อน)
   - ไฟล์ที่ถูกต้องอยู่แล้วจะ skip (idempotent)
4. `pogdb doctor` โชว์สถานะ; `pogdb doctor --extract` สั่งแตกไฟล์ตอนนี้

## Verification

```powershell
cargo test -p pogdb-bundle        # manifest, extract, idempotent, repair corrupt file
cargo run -p pogdb-cli -- doctor --extract
```
