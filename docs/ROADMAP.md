# PogDB สำหรับงานพัฒนา PostgreSQL ในเครื่อง

## เป้าหมายและสถานะรุ่นปัจจุบัน

ใช้ PGlite เป็น engine เดียว เปิดจากไฟล์เดียวและเริ่มใช้งานได้ทันที เป้าหมาย 98% หมายถึงสัดส่วนงานพัฒนาที่ทำสำเร็จ ยังไม่มีผลวัดที่ยืนยันตัวเลขนี้

### สิ่งที่ทดสอบแล้วบน Windows x64

- ตาราง 300,000 แถวสแกนและสร้าง index ได้เมื่อปิด parallel workers ลด `shared_buffers` เหลือ 16 MB ต่อ engine ข้อมูลของฐานที่ใช้งานยังอยู่ใน RAM
- ยกเลิกคำสั่งด้วย CancelRequest หรือ `statement_timeout` แล้วใช้ session ต่อได้ คำสั่ง 35 วินาทีทำงานจบได้เมื่อไม่ได้ตั้ง timeout
- ทดสอบ rollback ผ่าน function และ view, snapshot ของ REPEATABLE READ, การสลับ client ที่ใช้ SET ROLE และค่าของ session รวมถึง prepared statement หลังเปลี่ยนชื่อตาราง
- รับส่งข้อความไทยผ่าน WIN874 ได้ ส่วน `CREATE SUBSCRIPTION` คืน SQLSTATE `58P01` และใช้ connection ต่อได้ ยังไม่มี logical replication
- บันทึกส่วนที่เปลี่ยนลง `changes.log` และรวมกลับเข้า `cluster.zst` เป็นระยะ ทดสอบหยุดโปรเซสระหว่างเขียน 6 ครั้ง พบครบทุก commit ที่ตอบรับแล้ว 2,081 รายการ ยังไม่ได้ทดสอบไฟดับจริง
- ทดสอบอัปเกรดฐานจากรุ่นก่อน เปิดซ้ำด้วยรุ่นใหม่ และเปิดสำเนา `snapshots/before-upgrade` ด้วยรุ่นเก่าได้ ควรสำรองทั้ง workspace ก่อนอัปเกรด
- ทดสอบ reset พร้อม snapshot, สร้าง branch ขณะเขียน และแจ้งข้อผิดพลาดเมื่อไฟล์ฐานหาย ดูชุดทดสอบใน [reliability.cjs](../tests/reliability.cjs)

### Studio และ ORM

- SQL Editor รันเฉพาะส่วนที่เลือกได้ หยุด query ได้ และแยกผลตามคำสั่ง แสดงครั้งละ 100 แถว สูงสุด 10,000 แถวต่อคำสั่ง ผลเกินเพดานจะแสดงคำเตือน ประวัติอยู่ในหน่วยความจำของแท็บ
- ตรวจผ่าน Chrome ด้วย [editor.cjs](../tests/editor.cjs) รวมถึง JSON ที่มีคอลัมน์ชื่อ `t` เลขทศนิยมยาวและข้อมูลซ้อนกัน
- ติดตั้ง extension ได้ 25 ตัวในฐานทดลอง แยกจาก PL/pgSQL ที่ติดตั้งไว้แล้ว
- [orm.cjs](../tests/orm.cjs) ตรวจงานบางส่วนของ Prisma 6, Knex, Objection.js, MikroORM 6, Sequelize 6, TypeORM, Kysely, Drizzle และ postgres.js ปรับชื่อฐานใน 17 views ของ information_schema สำหรับรูปแบบ FROM และ JOIN ที่รองรับ คำสั่งที่สร้างเองบางแบบยังอาจเห็นชื่อฐานจริง

### ลำดับงานถัดไป

1. ทดสอบ migration ที่ใช้ advisory lock, temp table และ RLS หลาย tenant รวมถึงการเขียนพร้อมกันผ่าน connection pool
2. เพิ่มกรณี JSON ที่มี generated columns และตรวจการย้ายข้อมูลด้วย `pg_dump` และ `psql`
3. วัด RAM เมื่อเปิดหลาย workspace และทดสอบการคืนหน่วยความจำเมื่อไม่มีผู้ใช้
4. สร้างชุดงานตัวแทนจากโปรเจกต์จริง เทียบผลกับ PostgreSQL 18 ภายใต้ข้อมูลเริ่มต้นเดียวกัน กำหนดรายการและน้ำหนักก่อนวัด นับงานที่ค้าง ให้ผลผิด หรือยังไม่รองรับว่าไม่ผ่าน รายงานผลแยกตาม driver และ ORM

## บันทึกผลตรวจรุ่นก่อนแก้ไข

**ทุกตารางและสถานะด้านล่างอ้างอิงรุ่น 24 ธ.ค.** เก็บไว้เทียบผลและติดตามเลขข้อ ดูสถานะล่าสุดด้านบน

ตรวจเมื่อ 25 ธ.ค. 2026 กับ `target/release/pogdb.exe` (build 24 ธ.ค.) บน Windows x64 โดยใช้ฐานชั่วคราวทั้งหมด

### สรุปผลเดิม

1. **โครงดีแล้ว แต่ยังมีบั๊กที่ให้ผลลัพธ์ผิดเงียบๆ** ต้องแก้หมวด A ก่อนเพิ่มฟีเจอร์ใดๆ
2. **จุดแข็งที่ยืนยันแล้ว:** kill โปรเซสกลางการเขียน 40 ครั้ง commit ที่ยืนยันแล้ว 151 รายการไม่หายเลย (ใช้ `synchronous_commit` ค่าเริ่มต้น ยังไม่ได้ทดสอบไฟดับจริง)
3. **คอขวดใหญ่สุดคือที่เก็บข้อมูล:** commit หนึ่งแถวเขียนฐานใหม่ทั้งก้อน ยิ่งฐานใหญ่ยิ่งช้า
4. **PGlite เขียนพร้อมกันหลาย transaction ไม่ได้** ถ้าจะเป็น production เต็มตัว ต้องมีโหมดที่รัน PostgreSQL จริงหลัง gateway เดียวกัน (หมวด K)

**สถานะ:** ✅ มีแล้ว · 🟡 มีบางส่วน · 🔴 มีแต่ผิดหรือพัง · ⬜ ยังไม่มี

**ระดับ:** P0 ต้องมีก่อนเรียกว่า production · P1 คนใช้จริงจังคาดหวัง · P2 จุดได้เปรียบ · P3 มีก็ดี

**ขนาดงาน:** S เล็ก · M กลาง · L ใหญ่ · XL ใหญ่มาก

---

## A. ความถูกต้องของข้อมูล (ทำก่อนทุกอย่าง)

| # | เรื่อง | ที่เจอ | ระดับ | ขนาด |
|---|---|---|---|---|
| A1 | 🔴 ตารางใหญ่กว่าราว 8-10 MB ทำฐานค้าง | `count(*)` หรือ `CREATE INDEX` ค้าง 30 วินาทีแล้ว engine รีสตาร์ต แก้โดยบูตด้วย `max_worker_processes=0` | P0 | S |
| A2 | 🔴 แอปค้างหลัง engine รีสตาร์ต | ส่ง FATAL แล้วไม่ปิด connection | P0 | S |
| A3 | 🔴 ลบหรือแก้ตารางที่มี prepared statement ค้างอยู่ | engine รีสตาร์ต แล้วแอปนั้นค้าง | P0 | M |
| A4 | 🔴 `ROLLBACK` ไม่ย้อนข้อมูลที่ function เขียน | เมื่อเรียกผ่าน `SELECT fn()` และ `BEGIN READ ONLY` ก็กันไม่ได้ | P0 | M |
| A5 | 🔴 `REPEATABLE READ` / `SERIALIZABLE` | ไม่มีผลจนกว่าจะเขียนครั้งแรก | P0 | M |
| A6 | 🔴 `SET ROLE` หายเมื่อ client อื่นรัน query | กลับเป็น superuser เงียบๆ ทะลุ RLS | P0 | M |
| A7 | 🔴 ค่า session และ `app.*` หาย | จำไว้แค่ 6 ค่า | P0 | M |
| A8 | 🔴 `set_config(..., true)` ใน transaction | ค่าถูกทิ้ง กระทบแพทเทิร์น RLS ของ Supabase, PostgREST, Drizzle | P0 | S |
| A9 | 🔴 ค่า session รั่วข้าม client | ผ่านตัวอ่าน snapshot ที่ใช้ร่วมกัน และ `SET SESSION AUTHORIZATION` | P0 | S |
| A10 | 🔴 อ่าน snapshot เก่า | ไม่เห็น commit ที่ยืนยันแล้วในบางลำดับเหตุการณ์ | P0 | S |
| A11 | 🔴 Advisory lock ระดับ session | สอง client ถือ lock เดียวกันได้ เครื่องมือ migration หลายตัวพึ่งสิ่งนี้ | P0 | M |
| A12 | 🔴 temp table, `currval()`, `PREPARE`, cursor `WITH HOLD` | หายเมื่อสลับ client | P0 | L |
| A13 | 🔴 `synchronous_commit=off` | commit ที่ยืนยันแล้วหายได้ไม่จำกัด แม้ปิดด้วย Ctrl+C | P0 | S |
| A14 | 🔴 ปิดโปรแกรมระหว่างบันทึกครั้งแรก | เปิดฐานนั้นไม่ได้อีก (14 จาก 14 ครั้ง) | P0 | S |
| A15 | 🔴 ฐาน `default` เสีย | เปิดโปรแกรมไม่ได้ทั้งตัว workspace อื่นเข้าไม่ได้ด้วย | P0 | M |
| A16 | 🔴 SQL ธรรมดาทำ engine ล้ม | recursion ไม่จบ, `client_encoding` LATIN1, `CREATE SUBSCRIPTION` | P0 | M |
| A17 | 🔴 `COPY` ตรวจจับผิด | เว้นสองวรรคแล้วพัง ข้อความใน `INSERT` ถูกมองเป็น COPY และ COPY ผ่าน LAN พัง | P0 | S |
| A18 | 🔴 client ค้างกลาง `COPY` | บล็อกคนเขียนคนอื่นไม่มีกำหนด | P0 | S |
| A19 | 🔴 Studio: ตารางที่มีคอลัมน์ชื่อ `t` | ดูตารางไม่ได้หรือ export คอลัมน์อื่นหาย | P0 | S |
| A20 | 🔴 Studio: import JSON | เลขใหญ่และทศนิยมละเอียดเพี้ยน | P0 | S |
| A21 | 🔴 `CREATE DATABASE` | แจ้งว่าสำเร็จ แต่ฐานหายเมื่อรีสตาร์ต | P0 | M |
| A22 | 🔴 cache ของ engine | ไม่ผูกกับเวอร์ชันและไม่ตรวจความสมบูรณ์ | P0 | S |
| A23 | 🔴 ชื่อฐานภายในไม่ตรงกับที่แสดง | `information_schema` คืนว่างใน Knex, Sequelize สร้าง FK ซ้ำ, MikroORM ล้ม, `pg_database_size()` ใช้ไม่ได้ ควรตั้งชื่อจริงในฐานแทนการแก้ข้อความ SQL | P0 | L |
| A24 | 🔴 `now()` เปลี่ยนค่าใน transaction เดียวกัน | และ fetch size แบบ JDBC พัง | P1 | M |
| A25 | 🔴 `pogdb reset` | ไม่เคยทำงาน | P1 | S |
| A26 | 🔴 ไฟล์ฐานหาย | เปิดเป็นฐานว่างเงียบๆ แทนที่จะเตือน | P1 | S |
| A27 | 🔴 `UNLOGGED` table | ว่างทุกครั้งที่เปิดใหม่ | P1 | M |
| A28 | 🔴 function ที่มี `EXCEPTION` ทำข้อมูลหายเงียบๆ | เมื่อเรียกผ่าน `SELECT` ขณะ client อื่นมี transaction เขียนค้างอยู่ | P0 | M |
| A29 | 🔴 `ALTER SYSTEM` ค่าผิดค่าเดียว | เปิด workspace นั้นไม่ได้อีก ถ้าเป็น `default` จะเปิดทั้งโปรแกรมไม่ได้ | P0 | M |
| A30 | 🔴 ใช้ connection ที่สองเขียนขณะ transaction แรกยังเปิดอยู่ | รอ 30 วินาที แล้ว transaction แรกถูกตัดทิ้ง แม้เขียนคนละตาราง ระยะสั้นทำได้แค่เตือนให้ชัด แก้ขาดต้องใช้ engine จริง | P0 | L |
| A31 | 🔴 `ALTER ROLE ... SET` / `ALTER DATABASE ... SET` | รับคำสั่งแต่ไม่มีผล | P1 | M |
| A32 | 🔴 แจ้งว่าเป็น read-only ทั้งที่ไม่ใช่ | ขณะ client อื่นมี transaction เขียนค้างอยู่ | P1 | S |
| A33 | 🔴 นาฬิกาละเอียดแค่ 1 ms | `clock_timestamp()` ซ้ำกันได้ | P1 | S |

## B. ที่เก็บข้อมูลและความเร็ว

เวลา commit หนึ่งแถว (ค่ากลาง เครื่องใช้งานร่วมกัน ให้ดูแนวโน้ม):

| ขนาดฐาน | เวลา | เขียนดิสก์ต่อ commit | RAM |
|---:|---:|---:|---:|
| 7 MB | 47 ms | 4 MB | 313 MB |
| 107 MB | 775 ms | 75 MB | 441 MB |
| 507 MB | 2,378 ms | 263 MB | 842 MB |
| 1.5 GB | ราว 3,400 ms | 765 MB | 1,903 MB |

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| ตอบ commit หลังเขียนดิสก์เสร็จเท่านั้น | ✅ | P0 | |
| ตรวจไฟล์เสียด้วย checksum | ✅ | P0 | |
| กันสองโปรเซสเขียนฐานเดียวกัน | ✅ | P0 | |
| **บันทึกเฉพาะส่วนที่เปลี่ยน (incremental log)** | ⬜ | P0 | L |
| ทนไฟดับบน Windows (write-through) | 🟡 | P0 | S |
| จัดการดิสก์เต็มพร้อมข้อความชัดเจน | 🟡 | P0 | M |
| เครื่องมือกู้ฐานเสีย และเก็บรุ่นก่อนหน้า | ⬜ | P0 | L |
| Backup ตามเวลา มี retention และทดสอบ restore | ⬜ | P0 | M |
| อัปเกรดข้อมูลข้ามเวอร์ชัน PostgreSQL | ⬜ | P0 | L |
| เวอร์ชันของรูปแบบไฟล์ และคำสัญญาเรื่องความเข้ากันได้ | 🟡 | P0 | M |
| จำกัด RAM และปลด workspace ที่ไม่ใช้ (ตัวละราว 200 MB) | 🔴 | P0 | L |
| ทนเมื่อ antivirus หรือโปรแกรม backup จับไฟล์อยู่ | 🔴 | P1 | M |
| Group commit | ⬜ | P1 | M |
| ไม่เขียนฐานใหม่เมื่อแค่อ่านหรือ sort | 🔴 | P1 | S |
| ไม่บันทึกซ้ำกลาง transaction ใหญ่ | 🟡 | P1 | S |
| คืน RAM หลัง query ใหญ่ | 🔴 | P1 | M |
| VACUUM / ANALYZE อัตโนมัติ | ⬜ | P1 | M |
| ย้อนเวลากู้ข้อมูล (PITR) | ⬜ | P1 | L |
| Backup ไป S3 หรือ network share | ⬜ | P1 | L |
| เข้ารหัสไฟล์ฐาน | ⬜ | P1 | M |
| รองรับฐานใหญ่กว่า RAM | ⬜ | P1 | L |
| ประกาศขนาดสูงสุดที่ทดสอบแล้ว | 🟡 | P1 | S |
| Branch แบบ copy-on-write | ⬜ | P2 | L |
| เลือกระดับความทนทานต่อ workspace | ⬜ | P2 | M |
| โควตาพื้นที่และ RAM ต่อ workspace | ⬜ | P2 | S |
| แยกโปรเซสต่อ workspace | ⬜ | P2 | L |
| ตรวจสุขภาพฐาน (amcheck) | ⬜ | P2 | M |
| เลือกที่เก็บข้อมูลต่อ workspace | ⬜ | P3 | S |
| โฟลเดอร์ข้อมูลที่มีภาษาไทยและเว้นวรรค | ✅ | P1 | |
| Standby และ failover | ⬜ | P3 | XL |

## C. Transaction, query และการทำงานพร้อมกัน

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| อัปเดตพร้อมกันแล้วยอดถูกต้อง | ✅ | P0 | |
| อ่านได้ระหว่างที่มี transaction เขียนค้างอยู่ | ✅ | P1 | |
| หลาย workspace ทำงานขนานกัน | ✅ | P1 | |
| 200 connections พร้อมกัน | ✅ | P1 | |
| Savepoint และ nested rollback | ✅ | P1 | |
| **ยกเลิก query ที่กำลังรัน (CancelRequest)** | ⬜ | P0 | M |
| **`statement_timeout` ที่ใช้ได้จริง** | 🔴 | P0 | M |
| **ปรับเพดาน 30 วินาทีได้ โดยไม่รีสตาร์ต engine** | 🔴 | P0 | M |
| Prepared statement เกิน 1,024 ต้องไม่รีสตาร์ต engine | 🔴 | P0 | S |
| `LISTEN/NOTIFY` ข้าม client | 🔴 | P1 | M |
| `SKIP LOCKED` สำหรับ job queue | 🟡 | P1 | M |
| คำสั่งเดี่ยวที่รันนานไม่บล็อกคนอ่าน | 🟡 | P1 | M |
| ส่งผลลัพธ์ใหญ่แบบ stream | 🟡 | P1 | L |
| ข้อความเกิน 16 MB ตอบ error แทนตัดสาย | 🔴 | P1 | S |
| COPY เกิน 256 MB แบบ stream | 🟡 | P1 | L |
| จำกัดคิว จำนวน connection และเวลารอ | ⬜ | P1 | S |
| หยุดงานเมื่อ client หลุด | ⬜ | P1 | S |
| `pg_stat_activity`, `pg_cancel_backend` ใช้ได้จริง | 🔴 | P1 | M |
| cancel key แบบสุ่ม | 🔴 | P1 | S |
| `--ephemeral` ไม่ล้างข้อมูลเมื่อ engine ล้ม | 🔴 | P1 | M |
| ตัวอ่านหลายตัวขนานกัน | ⬜ | P2 | L |
| ปรับค่า engine ต่อ workspace | 🟡 | P2 | M |
| Two-phase commit | ⬜ | P3 | M |

## D. ความเข้ากันได้กับ PostgreSQL

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| Prisma 6/7 รวม `migrate dev` (อ้างอิง README ไม่ได้รันซ้ำรอบนี้) | ✅ | P1 | |
| Extension ที่ฝังมา ติดตั้งและใช้ได้ครบ 15 ตัว | ✅ | P1 | |
| PL/pgSQL, trigger, procedure | ✅ | P1 | |
| ฟีเจอร์ SQL ของ PostgreSQL 18, full text search | ✅ | P1 | |
| `pg_dump` (ทดสอบด้วยรุ่น WASM แบบ `--inserts`) | ✅ | P1 | |
| COPY ออก, binary format, NOTICE | ✅ | P1 | |
| ชุดทดสอบความเข้ากันได้อัตโนมัติ | ⬜ | P0 | L |
| **pgvector** | ⬜ | P1 | S |
| เรียงและค้นข้อความหลายภาษาด้วย ICU (ปัจจุบัน locale เป็น `C`) | 🟡 | P1 | M |
| Restore จาก dump และย้ายจากฐานอื่น | 🟡 | P1 | M |
| `pg_dump --create`, `pg_dumpall` | 🔴 | P1 | S |
| Role, รหัสผ่าน และสิทธิ์จริงต่อ connection | 🔴 | P1 | L |
| COPY ผ่าน extended protocol | 🔴 | P1 | M |
| Startup parameters | 🔴 | P1 | S |
| ตอบ `GSSENCRequest` ถูกต้อง | 🔴 | P1 | S |
| Unnamed statement และ `DEALLOCATE ALL` | 🔴 | P1 | S |
| ตาราง ORM ที่ทดสอบแล้ว: Node, Python | 🟡 | P1 | M |
| Driver ภาษาอื่น: Java, .NET, Go, Ruby, PHP | 🟡 | P1 | L |
| `pg_stat_statements`, `auto_explain` | ⬜ | P1 | M |
| Change data capture ผ่าน logical decoding | ⬜ | P1 | L |
| pgAdmin, DBeaver, DataGrip | 🟡 | P1 | M |
| contrib ที่เหลือ, pgTAP, Apache AGE, pg_uuidv7 | ⬜ | P2 | M |
| ติดตั้ง extension เพิ่มเองได้ | ⬜ | P2 | L |
| PostGIS vector tiles, raster, topology | 🟡 | P2 | L |
| `file_fdw`, `postgres_fdw`, `dblink` | ⬜ | P2 | L |
| `pg_cron` | ⬜ | P2 | M |
| ParameterStatus, protocol 3.2 | ⬜ | P2 | M |
| ตั้งเขตเวลาเริ่มต้นต่อ workspace (ปัจจุบัน UTC เสมอ) | 🟡 | P2 | S |
| ชุด role เริ่มต้นแบบ Supabase | ⬜ | P2 | M |
| `psql`, `pg_dump`, `pg_restore` ในตัว | ⬜ | P2 | M |

## E. ความปลอดภัยและ LAN

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| กันเว็บอื่นสั่งเขียนผ่าน Studio | ✅ | P0 | |
| SQL เข้าถึงไฟล์ในเครื่องหรือรันโปรแกรมไม่ได้ | ✅ | P0 | |
| กัน path traversal | ✅ | P0 | |
| LAN ปิดเป็นค่าเริ่มต้น เห็นเฉพาะ workspace ที่แชร์ | ✅ | P1 | |
| TLS, จำรหัสผ่านด้วย DPAPI | ✅ | P1 | |
| **SCRAM-SHA-256** (ปัจจุบันส่งรหัสเป็นข้อความตรงๆ เมื่อปิด TLS) | ⬜ | P0 | M |
| **จำกัดการเดารหัส** (ลองได้ราว 4,600 ครั้ง/วินาที) | ⬜ | P0 | S |
| **32 connection ว่างบล็อกการแชร์ได้** | 🔴 | P0 | S |
| ผู้ใช้ LAN ได้สิทธิ์เท่าที่จำเป็น (ปัจจุบันเป็น superuser) | ⬜ | P0 | L |
| แชร์แบบอ่านอย่างเดียว | ⬜ | P1 | M |
| บัญชีแยกรายคน ตั้งวันหมดอายุ และเพิกถอนได้ | ⬜ | P1 | L |
| Audit log | ⬜ | P1 | M |
| ปฏิเสธเมื่อขอฐานที่ไม่ได้แชร์ | 🔴 | P1 | S |
| กันคำสั่งทำลายข้อมูลจาก LAN | ⬜ | P1 | M |
| ใบรับรองคงที่ให้ client จำได้ | ⬜ | P1 | M |
| ตรวจ Host ทุก API และ security headers | 🔴 | P1 | S |
| กันโปรแกรมหรือบัญชีอื่นในเครื่องเดียวกัน | ⬜ | P1 | M |
| เกณฑ์ความแข็งแรงของรหัสผ่าน | 🟡 | P1 | S |
| ตรวจช่องโหว่ dependency, SBOM | 🟡 | P1 | S |
| ลายเซ็นไฟล์ `.exe` | ⬜ | P1 | M |
| ติดตามแพตช์ความปลอดภัยของ PostgreSQL | 🟡 | P1 | L |
| **สัญญาอนุญาต PostGIS (GPL)** ต้องจัดการก่อนแจกไฟล์ เช่น แยกเป็นตัวดาวน์โหลดเสริม | 🟡 | P1 | M |
| ปกปิดข้อมูลในสำเนาที่แชร์ | ⬜ | P2 | L |
| หน้า sign-in ของ Studio | 🟡 | P2 | M |
| นโยบายรับแจ้งช่องโหว่ | ⬜ | P2 | S |
| Client certificate และ SSO | ⬜ | P3 | L |

> Role ที่จำกัดสิทธิ์กันได้แค่ความผิดพลาด ยังกันคนตั้งใจไม่ได้ เพราะ engine นี้มีทางกลับเป็น superuser ด้วย `DO` block เดียว ให้ถือว่ารหัสแชร์คือสิทธิ์เต็ม

## F. การรันและดูแลระบบ

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| เมนูดับเบิลคลิก, portable, ephemeral | ✅ | P2 | |
| Ctrl+C ปิดเรียบร้อย, เปิดซ้ำเร็ว | ✅ | P2 | |
| ไฟล์ log พร้อมหมุนไฟล์ | ⬜ | P0 | M |
| `down`, `stop`, `restart` จริง | ⬜ | P1 | M |
| รันเบื้องหลัง, Windows service, เปิดพร้อมเครื่อง | ⬜ | P1 | M |
| ปิดเรียบร้อยเมื่อปิดหน้าต่างหรือ shutdown เครื่อง | ⬜ | P1 | S |
| Slow query log และสถิติ query | ⬜ | P1 | M |
| เชื่อมต่อจาก WSL2 และ Docker อย่างปลอดภัย | ⬜ | P1 | M |
| ฟังที่ IPv6 `::1` | ⬜ | P2 | S |
| Prometheus metrics | ⬜ | P1 | M |
| Health check ที่สะท้อน engine จริง | 🟡 | P1 | S |
| Crash report | ⬜ | P1 | M |
| ค่าใน `config.toml` ที่ไม่มีผล (ราว 10 ค่า) | 🔴 | P1 | M |
| ตรวจค่า config และเอกสารอ้างอิง | 🟡 | P1 | S |
| `pogdb run -- npm run dev` บน Windows | 🔴 | P1 | S |
| `.pogdb.toml` ใช้ branch และหาไฟล์จากโฟลเดอร์ย่อย | 🔴 | P1 | S |
| `create --from-snapshot/--from-branch` ของ workspace อื่น | 🔴 | P1 | S |
| `branch` / `snapshot` ใช้ต้นทางที่ระบุ ไม่ใช่ตัวที่ Studio เปิดอยู่ | 🔴 | P1 | S |
| restore workspace ที่ Studio ไม่ได้เลือก | 🔴 | P1 | M |
| `pogdb sql`: เกิน 500 แถวไม่เตือน, ยังไม่มี CSV/JSON | 🔴 | P1 | M |
| `logs --follow`, `url --shadow`, `pogdb ui` | 🔴 | P1 | S |
| ตั้งค่าผ่าน CLI และ environment | ⬜ | P2 | S |
| Tray icon | ⬜ | P2 | M |
| ภาษาไทย/อังกฤษ | ⬜ | P2 | M |
| OpenTelemetry, shell completion | ⬜ | P3 | M |

## G. คุณภาพและการปล่อยเวอร์ชัน

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| **CI** | ⬜ | P0 | M |
| **ทดสอบ kill, ดิสก์เต็ม, ฐานใหญ่ อัตโนมัติ** | ⬜ | P0 | M |
| **ทดสอบความถูกต้องของ transaction** | 🟡 | P0 | L |
| Fuzzing | ⬜ | P1 | M |
| ชุดทดสอบของ PostgreSQL เอง | ⬜ | P1 | L |
| Soak test ยาว และ benchmark เทียบทุกเวอร์ชัน | 🟡 | P1 | M |
| เลขเวอร์ชันและ changelog | ⬜ | P1 | S |
| ไม่ต้องพึ่ง `VCRUNTIME140.dll` | 🔴 | P1 | S |
| ตัวติดตั้ง Windows | ⬜ | P1 | M |
| อัปเดตตัวเองพร้อมตรวจลายเซ็นและย้อนกลับ | ⬜ | P1 | L |
| macOS, Linux, ARM64 | ⬜ | P1 | L |
| แพ็กเกจ npm | ⬜ | P1 | M |
| winget, Scoop, Homebrew, apt | ⬜ | P2 | M |
| Docker image | ⬜ | P2 | M |

## H. Studio

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| ทุกหน้าใช้ข้อมูลจริง, ดู connection สด, จัดการ extension | ✅ | P1 | |
| SQL editor | 🟡 | P1 | L |
| เติมชื่อตารางและคอลัมน์อัตโนมัติ | ⬜ | P1 | S |
| ประวัติ query และ query ที่บันทึกไว้ | ⬜ | P1 | M |
| หยุด query หรือตัด session | ⬜ | P1 | M |
| แก้ข้อมูลในตาราง, filter, sort, ตาม foreign key | 🟡 | P1 | L |
| ตาราง partition แสดงแถวครบ | 🔴 | P1 | S |
| Import/export CSV, JSON, SQL ที่ไปกลับได้ครบ | 🔴 | P1 | L |
| แสดง EXPLAIN เป็นภาพ | ⬜ | P1 | M |
| หน้า slow query | ⬜ | P1 | L |
| ER diagram | ⬜ | P2 | M |
| ออกแบบตารางด้วยภาพ | ⬜ | P2 | L |
| แผนที่ PostGIS | ⬜ | P2 | M |
| เครื่องมือ vector search | ⬜ | P2 | L |
| แนะนำ index และตรวจ schema | ⬜ | P2 | L |
| ทดสอบ RLS | ⬜ | P2 | M |
| แต่ละแท็บเลือกฐานของตัวเอง | 🟡 | P2 | M |
| โหมดปลอดภัยก่อนรันคำสั่งทำลาย | ⬜ | P2 | M |
| กราฟจากผลลัพธ์, plugin, ต่อ Postgres ภายนอก | ⬜ | P3 | L |

## I. Branch, migration และการย้ายข้อมูล

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| Snapshot, branch เปิดพร้อมกันได้, สำรองก่อน restore | ✅ | P1 | |
| **`pogdb dump` / `load`** ย้ายไป Postgres จริงได้ | ⬜ | P0 | M |
| ดึงฐานจาก Postgres ที่มีอยู่ | ⬜ | P1 | L |
| ส่งขึ้น server จริง | ⬜ | P1 | L |
| ลบ เปลี่ยนชื่อ และตั้งวันหมดอายุ branch/snapshot | ⬜ | P1 | M |
| ถังขยะสำหรับ workspace ที่ลบ (ปัจจุบันลบ branch และ snapshot ไปด้วยทันที) | ⬜ | P1 | S |
| Restore ได้ขณะแอปยังต่ออยู่ | 🟡 | P1 | S |
| เปลี่ยนชื่อ workspace, ใช้ชื่อภาษาไทยหรือตัวใหญ่ | ⬜ | P2 | M |
| Branch ฐานอัตโนมัติตาม Git branch | ⬜ | P1 | L |
| เทียบ schema ระหว่าง branch | ⬜ | P1 | L |
| สร้าง migration จากสิ่งที่เปลี่ยน | ⬜ | P1 | L |
| Seed และ reset ในคำสั่งเดียว | 🟡 | P1 | M |
| ดึงข้อมูลจาก production แบบย่อและปกปิดตัวตน | ⬜ | P1 | XL |
| Snapshot อัตโนมัติก่อน migration | ⬜ | P2 | M |
| เทียบข้อมูลระดับแถว | ⬜ | P2 | L |
| ข้อมูลปลอมที่สมจริง | ⬜ | P2 | M |
| แชร์ snapshot เป็นไฟล์เดียว หรือผ่านที่เก็บกลาง | ⬜ | P2 | M |

## J. นักพัฒนา, AI และการเชื่อมต่อ

| ฟีเจอร์ | สถานะ | ระดับ | ขนาด |
|---|---|---|---|
| **MCP server ให้ coding agent** (อ่านอย่างเดียวบน main เขียนบน branch) | ⬜ | P1 | M |
| **ไลบรารีสำหรับเทสต์** Node, Python, Go, Java, Rust | ⬜ | P1 | L |
| Branch แยกต่อ agent หรือต่องาน | ⬜ | P2 | M |
| CI action และฐานต่อ pull request | ⬜ | P2 | M |
| ส่วนเสริม VS Code / Cursor | ⬜ | P2 | M |
| ตั้งค่า framework ในคำสั่งเดียว | 🟡 | P2 | M |
| สร้าง type จาก schema | ⬜ | P2 | M |
| REST API อัตโนมัติ | ⬜ | P2 | XL |
| SQL ผ่าน HTTP/WebSocket สำหรับ serverless driver | ⬜ | P2 | M |
| Change feed แบบ realtime | ⬜ | P2 | L |
| ดู SQL ที่แอปส่งแบบสด | ⬜ | P2 | M |
| HTTP API ที่มีเอกสารและเวอร์ชัน | 🟡 | P2 | M |
| GraphQL, webhook, ภาษาคนเป็น SQL, จำลอง latency | ⬜ | P3 | L |

## K. ข้อจำกัดที่อยู่นอกขอบเขตปัจจุบัน

| ฟีเจอร์ | ระดับ |
|---|---|
| หลาย transaction เขียนพร้อมกันคนละแถว | P1 |
| กันผู้ใช้ที่ประสงค์ร้ายในฐานเดียวกันได้จริง | P1 |
| Streaming replica | P1 |
| Exported snapshot (`pg_dump --jobs`) | P2 |
| Parallel query | P3 |
| Background worker เช่น autovacuum แบบเต็ม | P2 |
| เกินเพดานหน่วยความจำของ WASM 32-bit | P2 |
| PL/Python, PL/Perl, PLV8 | P3 |

## ข้อจำกัดของการตรวจ

- ยังไม่ได้ทดสอบไฟดับจริง, ดิสก์เต็มจริง, ฐานใหญ่กว่า 1.5 GB, macOS และ Linux
- `psql`, `pg_dump` ตัว native และ driver Java, .NET, Go, Ruby, PHP ยังไม่ได้รันจริง
- ตัวเลขเวลาวัดบนเครื่องที่มีงานอื่นรันอยู่
- ข้อ P0 และข้อที่พังถูกตรวจซ้ำโดยผู้ตรวจอีกชุด 160 ข้อ ไม่มีข้อใดถูกหักล้าง แต่มี 24 ข้อที่แก้รายละเอียด ข้ออื่นตรวจรอบเดียว รวมถึง A28-A33 ที่พบในรอบเก็บตก
