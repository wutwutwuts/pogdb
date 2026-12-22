<img src="assets/icon.svg" width="64" height="64" alt="">

# pogdb

**Postgres On the Go** เป็นฐานข้อมูล PostgreSQL แบบพกพา สำหรับ local development, demo และ automated tests ใช้ PostgreSQL ผ่าน PGlite WASM ใน executable เดียว ไม่ต้องติดตั้ง PostgreSQL, Docker หรือ Node.js บนเครื่องที่รัน

## ดับเบิลคลิกเพื่อเริ่มงาน

บน Windows ดับเบิลคลิก `pogdb.exe` แล้วรอให้แสดง URL ทั้งสอง เก็บหน้าต่างนี้ไว้ระหว่างทำงาน กด Ctrl+C เพื่อหยุด ตั้งค่าแอปครั้งเดียวใน `.env`

```dotenv
DATABASE_URL=postgresql://postgres@127.0.0.1:6767/postgres?sslmode=disable
```

เข้า Studio ที่ http://127.0.0.1:58008 ได้แม้เปลี่ยน Wi-Fi เพราะทั้งสอง URL ชี้กลับมาที่เครื่องเดิม หากพอร์ตถูกใช้งาน โปรแกรมจะแจ้งข้อผิดพลาดโดยไม่เปลี่ยนพอร์ตและไม่เปิดฐานซ้ำ ค่าใน config.toml ที่ตั้งเองยังมีผล

เมื่อเปิดโดยไม่ใส่คำสั่ง โปรแกรมจะใช้ POGDB_HOME ถ้ามี จากนั้นมองหา workspace เดิมที่ `.pogdb/workspaces/default` ข้าง executable หากไม่มีจะใช้ `~/.pogdb` เช่นเดียวกับ `pogdb up` การใช้ URL เดียวกันบนคนละเครื่องไม่ได้ซิงก์ข้อมูลระหว่างเครื่อง

## ใช้แบบ portable

คัดลอก binary ไปยังโฟลเดอร์ส่วนตัวที่เขียนได้ แล้วรัน

```powershell
.\pogdb.exe up --portable
```

- PostgreSQL ที่ `postgresql://postgres@127.0.0.1:6767/postgres?sslmode=disable`
- Studio ที่ http://127.0.0.1:58008
- `pogdb up` เก็บฐานข้อมูลถาวรที่ `~/.pogdb/workspaces/default/cluster.zst` หรือใต้ `POGDB_HOME` หากกำหนดไว้ ส่วน `--portable` ใช้โฟลเดอร์ `.pogdb` ข้าง executable โดยข้าม POGDB_HOME
- ปิดด้วย Ctrl+C แล้วเปิดใหม่ด้วยคำสั่งเดิมเพื่อใช้ข้อมูลต่อ ย้ายเครื่องให้ปิดโปรแกรมก่อน คัดลอกโฟลเดอร์ `workspaces` ไปไว้ใต้ home ของปลายทางและใช้ binary รุ่นเดียวกันสำหรับระบบปลายทาง ปล่อยให้โปรแกรมสร้าง cache ใหม่
- `pogdb up --ephemeral` เปิดฐานข้อมูลชั่วคราวแยกจากข้อมูลที่บันทึกไว้ เหมาะกับ test ที่ต้องเริ่มจากศูนย์
- Engine เก็บ working set ใน RAM และบันทึก PGDATA ทั้งชุดแบบบีบอัดก่อนส่งผลกลับเมื่อมีการเขียน จึงเหมาะกับฐานข้อมูล dev ขนาดเล็ก ถ้าไฟล์เสียจะหยุดเปิด workspace ให้เก็บไฟล์ไว้และกู้จากสำเนาที่สำรองเอง
- ใช้เฉพาะเครื่องที่ไว้ใจได้ loopback ไม่มี authentication เปิดหลาย connection ได้โดยจัดคิวบน backend เดียว จำกัด request batch ที่ 16 MiB ห้ามใช้ข้อมูลจริงหรือเปิดเป็นบริการ production

## Studio และ connection pool

หน้า Activity แสดงสถานะโปรเซสและ connection จริงทุก 2 วินาที รวมถึง client ที่รอคิวและ transaction ที่ยังเปิดอยู่ ID ในตารางเป็น ID ของ gateway ไม่ใช่ PID ของ OS คอลัมน์ Batches นับชุดคำสั่งที่ส่งเข้า backend ค้นหาได้ด้วย application_name, ที่อยู่ client หรือ ID

- เปิด SQL editor เพื่อส่ง SQL ไปฐานข้อมูลจริงด้วย Ctrl+Enter แต่ละรอบใช้ connection ใหม่ ถ้าจะใช้ transaction ให้ส่ง BEGIN ถึง COMMIT ในรอบเดียว ผลลัพธ์แสดงไม่เกิน 500 แถวแรกของชุดสุดท้าย ควรใช้ LIMIT กับตารางใหญ่เพราะ engine ยังสร้างผลลัพธ์ทั้งหมดในหน่วยความจำ
- หน้าจอเดิมที่ใช้ข้อมูลตัวอย่างแยกไว้ที่ `/?preview=1` อย่าใช้ข้อมูลตัวอย่างตรวจสอบฐานจริง
- Gateway จัดคิว FIFO ที่ระดับ transaction บน PGlite backend เดียว เมื่อ client เปิด transaction หรือส่ง Flush ก่อน Sync จะถือ backend จนจบงาน รวมถึงกรณี transaction ล้มเหลวที่ต้อง ROLLBACK หาก client หลุด ระบบล้าง transaction ที่ค้างก่อนส่งงานให้รายต่อไป
- ห้ามรอผลจาก connection B ก่อนปิด transaction ของ A เพราะ B ยังอยู่ในคิว ไม่มี execution ขนานแบบ PostgreSQL server และยังไม่รองรับ CancelRequest
- เมื่อเปลี่ยน client ระบบใช้ DISCARD ALL แล้วคืน prepared statements จาก wire Parse ที่มีชื่อ และการตั้งค่าบางรายการ เช่น search_path, TimeZone, DateStyle, application_name, statement_timeout และ lock_timeout หลัง SET/RESET อย่าพึ่งพา temporary tables, SQL PREPARE, LISTEN หรือ session state อื่นข้ามการสลับ client
- ถ้าต้องการตรวจ concurrency, row lock หรือ deadlock เหมือนระบบ production ให้ทดสอบกับ PostgreSQL server แยกต่างหาก

## แชร์ผ่าน LAN

เริ่มต้นเป็น Private เสมอ เปิด Studio ในเครื่อง → LAN sharing เลือก IPv4 ของเครือข่ายที่เชื่อถือได้ แล้วกด Start sharing ชื่อเริ่มต้นใช้ชื่อเครื่อง เช่น `a14-pogdb.local` เปลี่ยนด้วย Save หรือคืนค่าเดิมด้วย Reset ตอนปิดแชร์ ชื่อที่ตั้งจะเก็บใน `[lan].mdns_name` ของ config.toml

- เครื่องอื่นใช้ Scan network หรือ `pogdb discover` ค้นหา `_pogdb._tcp.local.` ผ่าน mDNS หากระบบไม่รองรับ .local ให้ใช้ IPv4 ที่แสดงแทน ต้องอยู่บนเครือข่ายที่สื่อสารกันได้และอนุญาต multicast UDP 5353 สำหรับ discovery โปรแกรมไม่แก้ hosts หรือ firewall
- ในเครื่องเจ้าของเลือก Download certificate และ Show password ส่งให้ผู้รับผ่านช่องทางที่เชื่อถือได้ รหัสและใบรับรองจะเปลี่ยนทุกครั้งที่เปิดแชร์ ผู้รับใช้ username `postgres` และตรวจใบรับรองก่อนส่งรหัสผ่าน
- ตัวอย่าง PostgreSQL client เมื่อเก็บใบรับรองไว้ในโฟลเดอร์ปัจจุบัน

```powershell
psql "host=a14-pogdb.local port=6767 dbname=postgres user=postgres sslmode=verify-full sslrootcert=a14-pogdb.local.crt" -W
```

- Remote Studio ที่ `https://a14-pogdb.local:58008` แสดงข้อมูลเชื่อมต่อเท่านั้น ใบรับรองเป็น self-signed ตรวจ SHA-256 กับหน้าจอเจ้าของก่อนเข้าระบบ การเปิดปิดและดูรหัสทำได้จากเครื่องเจ้าของเท่านั้น
- ทุกคนที่ได้รหัสมีสิทธิ์เต็มบนฐาน default และใช้คิวเดียวกับเครื่องเจ้าของ ปิดแชร์ด้วย Stop sharing เพื่อยกเลิกทุก connection จาก LAN หาก IPv4 ที่เลือกหายไป ระบบหยุดแชร์และต้องเลือกใหม่
- ใช้ CLI แทน Studio ได้เมื่อ daemon เปิดอยู่ โดยระบุ `--portable` หากใช้ config แบบพกพาที่เปลี่ยนพอร์ต

```powershell
pogdb lan status
pogdb lan rename my-laptop
pogdb lan on
pogdb lan pair
pogdb discover
pogdb lan off
```

หากมีหลาย IP ให้ระบุ `pogdb lan on --ip 192.168.1.10` ตาม IP จริง คำสั่ง pair แสดงรหัสลับของรอบนี้ อย่าส่งผลลัพธ์ไปยัง log สาธารณะ

## ทดสอบ binary

สำหรับผู้พัฒนาโปรเจกต์ ใช้ Node.js 18+ กับแพ็กเกจ pg เฉพาะฝั่ง test client

```powershell
npm install --prefix target/portable-test --no-save pg@8
$env:NODE_PATH = (Resolve-Path target/portable-test/node_modules).Path
node tests/portable.cjs target/release/pogdb.exe
node tests/pool.cjs target/release/pogdb.exe
# Requires ports 6767 and 58008 to be free
node tests/launch.cjs target/release/pogdb.exe
# Temporarily shares an isolated test database on a private IPv4 network
node tests/lan.cjs target/release/pogdb.exe
```

## แผนพัฒนา

รายละเอียดด้านล่างเป็นเป้าหมาย ฟีเจอร์หลาย workspace และ scheduler ยังไม่พร้อมใช้งาน ดู [DESIGN.md](DESIGN.md) และ [PLAN.md](PLAN.md)
## ปัญหา

- ทุกครั้งที่เริ่ม dev ต้อง spin up Postgres ใหม่ (Docker compose/container) — ช้า กิน RAM จัดการ state เอง
- PGlite เดิมเบาและเริ่มเร็ว แต่ **single-session** — พอ ORM เปิด connection pool หลาย connection ก็ชนกัน/ค้าง (บั๊ก multiplexer ของ `pglite-socket`)
- หลายโปรเจกต์ในเครื่องเดียวต้องแยกข้อมูลไม่ให้ปนกัน
- อยากดู/แก้ข้อมูลใน browser ได้ และให้เครื่องอื่นในวง LAN ค้นหา/ต่อได้ง่าย

## แนวทางของ pogdb

```
Prisma / Drizzle / psql / GUI ──Postgres wire :6767──▶ ┌─────────────────────────┐
                                                        │  pogdb daemon (Rust)    │
browser ──HTTP/WS :58008──▶ WebUI อ่าน/แก้/ดู schema ──▶ │  Session Scheduler      │
                                                        │  Workspace Manager      │
เครื่องอื่นใน LAN ◀──mDNS + UDP broadcast── pairing ──▶ │  Wasmtime + PGlite WASM │
                                                        └───────────┬─────────────┘
                                                                    ▼
                                                 ~/.pogdb/workspaces/<project>/  (แยกต่อโปรเจกต์)
```

- **Standalone binary** — Wasmtime + PGlite WASI artifact ฝังใน binary เดียว ไม่ต้องมี Node/Docker/Postgres
- **Workspace แยกต่อโปรเจกต์** — ข้อมูล, snapshot, branch, extension ของแต่ละโปรเจกต์แยกกัน; idle แล้ว unload คืน RAM
- **ORM compatible 95–100%** — Session Scheduler ทำ batch atomicity, prepared-statement namespacing, session reset, shadow/virtual database ให้ Prisma (`migrate dev`, `db push`, CRUD, transactions) และ ORM อื่นทำงานได้จริง
- **Performance layer ของเราเอง** — Rust VFS + write-behind, direct protocol bridge (ไม่ผ่าน JS), CoW snapshot, template cluster cache, Wasmtime AOT cache
- **WebUI ในตัว** — Overview, SQL editor, schema browser, table data, snapshots/branches, logs, LAN pairing
- **LAN broadcast ในตัว (default ปิด)** — mDNS `_pogdb._tcp.local` + UDP beacon; เปิดแล้วต้อง pair; Postgres บน LAN ต้อง SCRAM-SHA-256 + TLS และเฉพาะ workspace ที่ `shared = true`

## เป้าหมาย CLI (v1)

```bash
pogdb run myapp -- pnpm dev      # สร้าง/เปิด workspace + ฉีด DATABASE_URL (+ SHADOW_DATABASE_URL)
pogdb create myapp               # สร้าง workspace ใหม่ (clone จาก template)
pogdb url myapp                  # postgresql://postgres@127.0.0.1:6767/myapp?sslmode=disable
pogdb sql myapp "select 1"
pogdb ui myapp                   # เปิด WebUI
pogdb snapshot myapp pre-mig     # snapshot / restore / branch / reset
pogdb branch myapp exp-1
pogdb lan on                     # เปิด mDNS + UDP broadcast + pairing
pogdb discover                   # หา pogdb ในวง LAN
```

## แผนงานตอนนี้

1. **ตอนนี้ทำได้โดยไม่ต้องมี Rust:** ตอบ Open Questions (DESIGN §19 / PLAN §6), ทำ artifact manifest, compat harness spec, protocol fixtures, WebUI API design (PLAN §3)
2. **วันติดตั้ง Rust:** ติดตั้ง rustup + MSVC Build Tools ตาม [PLAN.md §2](PLAN.md) (คำสั่งรันเองทั้งหมด)
3. **หลังติดตั้ง:** เริ่ม M0 spike — PGlite WASI บน Wasmtime, wire bridge, Prisma smoke (PLAN §4)

## เอกสาร

- [DESIGN.md](DESIGN.md) — สถาปัตยกรรม v0.2, ADR 001–008, ORM compat, performance layer, WebUI, LAN, roadmap, risks, open questions
- [PLAN.md](PLAN.md) — สถานะเครื่อง, สิ่งที่ต้องติดตั้ง, งานก่อนติดตั้ง, แผน M0 แบบละเอียด
- Prior art: PGlite (ElectricSQL), `pglite-oxide`, `pglite-go`, `libpglite`, `prisma-pglite-bridge`, `@prisma/dev`

## ไม่ใช่เป้าหมาย

ไม่ใช่ production database — ไม่มี HA/replication/multi-node; PGlite single-session → query ระหว่าง session ถูก serialize (รายละเอียด DESIGN §6.5)







