// Regression tests for behavior that once lost data, hung or returned wrong results.
// Usage: node tests/reliability.cjs [path/to/pogdb] [name filter]
const { Client } = require("pg");
const assert = require("node:assert/strict");
const fs = require("node:fs"), os = require("node:os"), path = require("node:path"), net = require("node:net");
const { spawn, execFile } = require("node:child_process"), { once } = require("node:events");
const exe = path.resolve(process.argv[2] || "target/release/pogdb.exe"), only = process.argv[3] || "";
const delay = ms => new Promise(r => setTimeout(r, ms));
const home = fs.mkdtempSync(path.join(os.tmpdir(), "pogdb-reliability-"));
let port, ui, proc, log = "", clients = [];

async function start() {
  log = "";
  proc = spawn(exe, ["up"], { env: { ...process.env, POGDB_HOME: home }, stdio: ["ignore", "pipe", "pipe"] });
  const p = proc;
  p.stdout.on("data", d => log += d); p.stderr.on("data", d => log += d);
  for (let i = 0; i < 1800 && p.exitCode === null; i++) {
    try { if ((await (await fetch(`http://127.0.0.1:${ui}/api/health`)).json()).pid === p.pid) return; } catch {}
    await delay(100);
  }
  throw Error("pogdb did not start: " + log);
}
async function kill() { if (proc.exitCode === null && !proc.killed) { const done = once(proc, "exit"); proc.kill("SIGKILL"); await done; } }
async function restart(change) { await kill(); if (change) change(); await start(); }
async function connect(extra = {}) {
  const c = new Client({ host: "127.0.0.1", port, user: "postgres", database: "postgres", ...extra });
  c.on("error", () => {}); clients.push(c); await c.connect(); return c;
}
const one = async (c, sql, args) => Object.values((await c.query(sql, args)).rows[0])[0];
const code = p => p.then(() => "ok", e => e.code || e.message);
const cli = (...args) => new Promise((ok, fail) => execFile(exe, args, { env: { ...process.env, POGDB_HOME: home } },
  (e, out, err) => e ? fail(Error(out + err)) : ok(out)));

// Minimal protocol client for message sequences that drivers hide.
class Wire {
  static async open(params = {}, version = 196608) {
    const w = new Wire(); w.buf = Buffer.alloc(0); w.msgs = []; w.wake = () => {}; w.ended = false;
    w.sock = net.connect(port, "127.0.0.1"); await once(w.sock, "connect");
    w.sock.on("data", d => { w.buf = Buffer.concat([w.buf, d]);
      while (w.buf.length >= 5 && w.buf.length > w.buf.readUInt32BE(1)) { const n = w.buf.readUInt32BE(1) + 1;
        w.msgs.push([String.fromCharCode(w.buf[0]), w.buf.subarray(5, n)]); w.buf = w.buf.subarray(n); } w.wake(); });
    w.sock.on("error", () => {}); w.sock.on("close", () => { w.ended = true; w.wake(); });
    const v = Buffer.alloc(4); v.writeUInt32BE(version);
    const body = Buffer.concat([v, Buffer.from(Object.entries({ user: "postgres", database: "postgres", ...params }).flat().join("\0") + "\0\0")]);
    const n = Buffer.alloc(4); n.writeUInt32BE(body.length + 4); w.sock.write(Buffer.concat([n, body])); return w;
  }
  send(...frames) { this.sock.write(Buffer.concat(frames.map(([tag, body = ""]) => { body = Buffer.from(body); const h = Buffer.alloc(5);
    h.write(tag); h.writeUInt32BE(body.length + 4, 1); return Buffer.concat([h, body]); }))); }
  async until(tag, ms = 20000) { const end = Date.now() + ms, out = [];
    for (;;) { while (this.msgs.length) { const m = this.msgs.shift(); out.push(m); if (m[0] === tag) return out; }
      if (this.ended || Date.now() > end) throw Error(`no ${tag}, got ${out.map(m => m[0] + ":" + m[1].toString("latin1")).join(" ")}`);
      await new Promise(r => { this.wake = r; setTimeout(r, 200); }); } }
}
const tags = msgs => msgs.map(m => m[0]).join("");
const parse = (name, sql) => ["P", `${name}\0${sql}\0\0\0`], bind = (name, portal = "") => ["B", `${portal}\0${name}\0\0\0\0\0\0\0`];
const exec = (rows = 0, portal = "") => { const b = Buffer.alloc(4); b.writeUInt32BE(rows); return ["E", Buffer.concat([Buffer.from(portal + "\0"), b])]; };

const tests = {
  async "WIN874 round-trips Thai text on the wire"(c) {
    await c.query("create table thai(s text)");
    const w = await Wire.open({ client_encoding: "WIN874" });
    try {
      await w.until("Z");
      const thai = Buffer.from([0xa1, 0xa2]);
      w.send(["Q", Buffer.concat([Buffer.from("insert into thai values('"), thai, Buffer.from("') returning s\0")])]);
      const messages = await w.until("Z");
      assert.equal(tags(messages), "TDCZ");
      assert.deepEqual(messages[1][1].subarray(6), thai);
      assert.equal(await one(c, "select s from thai"), "กข");
    } finally { w.sock.destroy(); }
  },
  async "unsupported subscriptions fail without restarting the engine"(c) {
    assert.equal(await code(c.query("create subscription sub_test connection 'dbname=postgres' publication pub_test with (connect=false)")), "58P01");
    assert.equal(await one(c, "select 1"), 1);
  },
  async "large tables scan without parallel workers"(c) {
    await c.query("create table big as select g id, md5(g::text) t from generate_series(1,300000) g; analyze big");
    assert.equal(await one(c, "select count(*)::int from big where t like '%a%' and id > 0") > 1000, true);
    await c.query("create index on big(t)");
    assert.equal(await one(c, "select count(distinct t)::int from big"), 300000);
  },
  async "statement_timeout cancels and keeps the session"(c) {
    await c.query("create temp table keep(x int); set statement_timeout='300ms'");
    const t = Date.now();
    const e = await c.query("select count(*) from generate_series(1,2000000000)").catch(e => e);
    assert.equal(e.code, "57014"); assert.match(e.message, /statement timeout/);
    assert.ok(Date.now() - t < 5000);
    assert.equal(await code(c.query("select pg_sleep(5)")), "57014");
    // Each statement gets the full time, and an old alarm must not hit a later one.
    await c.query("select pg_sleep(0.2); select pg_sleep(0.2); select pg_sleep(0.2)");
    await c.query("set statement_timeout=0"); await c.query("select pg_sleep(0.6)");
    assert.equal(await one(c, "select count(*)::int from keep"), 0);
  },
  async "CancelRequest stops only the running statement"(c) {
    const started = Date.now(), slow = code(c.query("do $$ begin loop perform 1; end loop; end $$"));
    await delay(300);
    const other = await connect(); const queued = code(other.query("create table never(x int)"));
    await delay(200);
    const cancel = async (x, secret = x.secretKey) => { const s = net.connect(port, "127.0.0.1"); await once(s, "connect");
      const b = Buffer.alloc(16); [16, 80877102, x.processID, secret].forEach((v, i) => b.writeInt32BE(v, i * 4)); s.write(b); await once(s, "close"); };
    await cancel(other); assert.equal(await queued, "57014");
    await cancel(c, c.secretKey ^ 1); await delay(300);
    await cancel(c); assert.equal(await slow, "57014"); assert.ok(Date.now() - started < 20000);
    await cancel(c); await delay(100); assert.equal(await one(c, "select to_regclass('never') is null"), true);
  },
  async "long statements are not killed"(c) {
    if (!process.env.POGDB_SLOW) return "skipped, set POGDB_SLOW=1";
    assert.equal(await one(c, "select 1 from pg_sleep(35)"), 1);
  },
  async "deep recursion is an SQL error"(c) {
    await c.query("create function deep(n int) returns int language plpgsql as 'begin return deep(n+1); end'");
    assert.equal(await code(c.query("select deep(1)")), "54001");
    assert.equal(await one(c, "select " + "(".repeat(3000) + "1" + ")".repeat(3000)), 1);
    assert.equal(await one(c, "select 1"), 1);
  },
  async "writes inside functions follow the transaction"(c) {
    await c.query("create table f(x int); create function add_f(v int) returns int language sql as 'insert into f values(v) returning x'");
    await c.query("create function quiet_f(v int) returns text language plpgsql as $$ begin insert into f values(v); return 'done'; exception when others then return 'swallowed'; end $$");
    await c.query("create view v_f as select add_f(9)");
    await c.query("begin"); await c.query("select add_f(1)"); await c.query("rollback");
    await c.query("begin"); await c.query("select * from v_f"); await c.query("rollback");
    assert.equal(await one(c, "select count(*)::int from f"), 0);
    const holder = await connect(); await holder.query("begin"); await holder.query("create table hold(x int)");
    const p = c.query("select quiet_f(2) r"); await delay(300); await holder.query("rollback");
    assert.equal((await p).rows[0].r, "done"); assert.equal(await one(c, "select count(*)::int from f"), 1);
  },
  async "transactions see one now() and one snapshot"(c) {
    await c.query("create table s(x int); insert into s values(1)"); await c.query("begin isolation level repeatable read");
    assert.equal(await one(c, "select count(*)::int from s"), 1);
    const o = await connect(); const w = o.query("insert into s values(2)"); await delay(200);
    assert.equal(await one(c, "select count(*)::int from s"), 1); await c.query("commit"); await w;
    await c.query("begin"); const a = await one(c, "select now()::text"); await delay(20);
    assert.equal(await one(c, "select now()::text"), a); await c.query("commit");
    await c.query("begin read only"); assert.equal(await code(c.query("insert into s values(3)")), "25006"); await c.query("rollback");
    await c.query("set default_transaction_isolation='serializable'"); await c.query("begin");
    assert.equal(await one(c, "show transaction_isolation"), "serializable"); await c.query("commit");
  },
  async "session settings survive other clients"(c) {
    await c.query("create role app_user; create schema tenant; grant usage on schema tenant to app_user");
    await c.query("set work_mem='7MB'; set app.tenant='it''s \\ 42'; set search_path=tenant,public; set role app_user");
    await c.query("select set_config($1,$2,false)", ["request.user", "ann"]);
    const o = await connect(); await o.query("create table other(x int)"); assert.equal(await one(o, "show work_mem"), "4MB");
    assert.equal(await one(o, "select current_setting('app.tenant',true)") || null, null); assert.equal(await one(o, "select current_user"), "postgres");
    assert.deepEqual((await c.query("select current_user::text u, current_setting('app.tenant') t, current_setting('request.user') r, current_setting('work_mem') w, current_setting('search_path') p")).rows[0],
      { u: "app_user", t: "it's \\ 42", r: "ann", w: "7MB", p: "tenant, public" });
    await o.query("select 1"); await c.query("reset role"); await o.query("select 1"); assert.equal(await one(c, "select current_user"), "postgres");
  },
  async "startup options apply"() {
    const c = await connect({ options: "-c search_path=pg_catalog,x -c statement_timeout=5000", application_name: "suite" });
    assert.equal(await one(c, "show search_path"), "pg_catalog,x"); assert.equal(await one(c, "show statement_timeout"), "5s");
    assert.equal(await one(c, "show application_name"), "suite");
  },
  async "prepared statements survive other clients"(c) {
    const o = await connect(), q = (x, name, text, values) => x.query({ name, text, values });
    await c.query("create table p(id int primary key, v text); insert into p values(1,'a')");
    for (let i = 0; i < 1500; i++) await q(c, "s" + i, `select ${i}::int n, $1::int m`, [i]);
    for (let i = 0; i < 1500; i += 100) { await q(o, "s" + i, "select 'other' n"); assert.deepEqual((await q(c, "s" + i, `select ${i}::int n, $1::int m`, [7])).rows, [{ n: i, m: 7 }]); }
    // A dropped table must fail this statement only.
    await q(c, "gone", "select * from p", []); await c.query("alter table p rename to p2"); await o.query("select 1");
    assert.equal(await code(q(c, "gone", "select * from p", [])), "42P01"); assert.equal(await one(c, "select 1"), 1);
    const w = await Wire.open(); await w.until("Z");
    w.send(parse("a", "select 'a'"), parse("", "select 'unnamed'"), ["S"]); assert.equal(tags(await w.until("Z")), "11Z");
    await o.query("select 1"); w.send(bind("a"), exec(), bind(""), exec(), ["S"]); assert.equal(tags(await w.until("Z")), "2DC2DCZ");
    await o.query("select 1"); w.send(parse("a", "select 1"), ["S"]); assert.match((await w.until("Z"))[0][1].toString(), /42P05/);
    await o.query("select 1"); w.send(["Q", "deallocate a\0"]); assert.equal(tags(await w.until("Z")), "CZ");
    w.send(parse("a", "select 2"), ["C", "Pnone\0"], parse("b", "select 3"), ["S"]); assert.equal(tags(await w.until("Z")), "131Z");
    await o.query("select 1"); w.send(["Q", "deallocate all\0"]); await w.until("Z"); w.send(bind("b"), exec(), ["S"]); assert.match((await w.until("Z"))[0][1].toString(), /26000/);
    w.sock.destroy();
  },
  async "cursors with a row limit work in a transaction"(c) {
    const w = await Wire.open(); await w.until("Z"); w.send(["Q", "begin\0"]); await w.until("Z");
    w.send(parse("", "select g from generate_series(1,5) g"), bind("", "cur"), exec(2, "cur"), ["S"]); assert.equal(tags(await w.until("Z")), "12DDsZ");
    w.send(exec(0, "cur"), ["S"]); assert.equal(tags(await w.until("Z")), "DDDCZ"); w.send(["Q", "commit\0"]); await w.until("Z"); w.sock.destroy();
  },
  async "COPY works in every protocol form"(c) {
    await c.query("create table cp(a int, b text)");
    const w = await Wire.open(); await w.until("Z"), sql = "copy cp\n from stdin (format csv)";
    w.send(["Q", sql + "\0"]); assert.equal(tags(await w.until("G")), "G"); w.send(["d", "1,x\n2,y\n"], ["c"]); assert.equal(tags(await w.until("Z")), "CZ");
    w.send(parse("cp", sql), ["D", "Scp\0"], ["S"]); await w.until("Z"); w.send(bind("cp"), exec(), ["S"]); assert.equal(tags(await w.until("G")), "2G");
    w.send(["d", "3,z\n"], ["c"], ["S"]); assert.equal(tags(await w.until("Z")), "CZ"); assert.equal(await one(c, "select count(*)::int from cp"), 3);
    w.send(["Q", "begin\0"]); await w.until("Z"); w.send(["Q", sql + "\0"]); await w.until("G"); w.send(["f", "stop\0"]);
    const failed = await w.until("Z"); assert.match(failed[0][1].toString(), /57014/); assert.equal(failed.at(-1)[1].toString(), "E");
    w.send(["Q", "rollback\0"]); await w.until("Z");
    w.send(["Q", "copy nowhere from stdin\0"]); await w.until("G"); w.send(["d", "1\n"], ["c"]); assert.match((await w.until("Z"))[0][1].toString(), /42P01/);
    w.send(["Q", "select 'copy cp from stdin'\0"]); assert.equal(tags(await w.until("Z")), "TDCZ"); w.sock.destroy();
  },
  async "large messages and long pipelines"(c) {
    assert.equal(await one(c, "select length($1::text)", ["x".repeat(40 << 20)]), 40 << 20);
    const w = await Wire.open(); await w.until("Z"); w.send(parse("one", "select 1"), ["S"]); await w.until("Z");
    const frames = []; for (let i = 0; i < 8000; i++) frames.push(bind("one"), exec()); w.send(...frames, ["S"]);
    assert.equal((await w.until("Z", 60000)).filter(m => m[0] === "D").length, 8000); w.sock.destroy();
  },
  async "protocol negotiation"() {
    const w = await Wire.open({ "_pq_.x": "1" }, 196610); assert.match(tags(await w.until("Z")), /^vRS+KZ$/); w.sock.destroy();
    const s = net.connect(port, "127.0.0.1"); await once(s, "connect"); const b = Buffer.alloc(8); b.writeUInt32BE(8); b.writeUInt32BE(80877104, 4); s.write(b);
    assert.equal((await once(s, "data"))[0].toString(), "N"); s.destroy();
  },
  async "commits survive a crash in every form"(c) {
    await c.query("create table d(x int); create role plain; grant all on d to plain");
    await c.query("insert into d values(1)");
    await c.query("set synchronous_commit=off"); await c.query("insert into d values(2)");
    await c.query("reset synchronous_commit; set role plain"); await c.query("insert into d values(3)"); await c.query("reset role");
    await c.query("begin; insert into d values(4); commit; begin; insert into d values(99)");
    await c.query("commit and chain"); await c.query("insert into d values(98)");
    await restart(); c = await connect();
    assert.deepEqual((await c.query("select x from d order by x")).rows.map(r => r.x), [1, 2, 3, 4, 99]);
  },
  async "acknowledged commits survive kills under load"(c) {
    await c.query("create table k(w int, n int, pad text, primary key(w,n)); create table total(w int primary key, n int); insert into total select g,0 from generate_series(0,3) g");
    const acked = [0, 0, 0, 0]; let rounds = 0;
    for (const life of [400, 900, 1500, 2500, 700, 1900]) {
      const workers = acked.map(async (_, w) => { const x = await connect();
        try { for (;;) { const n = acked[w] + 1; await x.query("begin"); await x.query("insert into k values($1,$2,(select string_agg(md5(random()::text),'') from generate_series(1,$3)))", [w, n, n % 40 ? 20 : 20000]);
          await x.query("update total set n=$2 where w=$1", [w, n]); await x.query("commit"); acked[w] = n; } } catch {} });
      await delay(life); await restart(); await Promise.all(workers); rounds++;
      c = await connect(); await c.query("create extension if not exists pg_trgm");
      for (const row of (await c.query("select t.w, t.n, count(k.n)::int c, max(k.n) m from total t left join k using(w) group by 1,2")).rows) {
        assert.ok(row.n >= acked[row.w] && row.n <= acked[row.w] + 1, `worker ${row.w}: acknowledged ${acked[row.w]}, found ${row.n}`);
        assert.equal(row.c, row.n); assert.equal(row.m || 0, row.n); acked[row.w] = row.n; }
    }
    await c.query("set enable_seqscan=off"); assert.equal(await one(c, "select count(*)::int from k where w>=0"), acked.reduce((a, b) => a + b));
    return `${acked.reduce((a, b) => a + b)} commits, ${rounds} kills`;
  },
  async "the change log is compacted and commits stay fast"(c) {
    await c.query("create table g(id int primary key, v text)"); const dir = path.join(home, "workspaces", "default"), size = f => fs.statSync(path.join(dir, f)).size, written = () => fs.statSync(path.join(dir, "cluster.zst")).mtimeMs, before = written();
    let peak = 0; for (let i = 0; i < 6; i++) { await c.query("insert into g select x, md5(x::text)||md5((x+1)::text)||md5((x+2)::text) from generate_series($1::int,$1::int+99999) x", [i * 100000]); peak = Math.max(peak, size("changes.log")); }
    assert.ok(size("changes.log") < 60 << 20, "log " + size("changes.log")); assert.notEqual(written(), before);
    const t = Date.now(); for (let i = 0; i < 50; i++) await c.query("update g set v='x' where id=$1", [i]); const ms = (Date.now() - t) / 50;
    assert.ok(ms < 30, `commit takes ${ms} ms`); await restart(); c = await connect();
    assert.deepEqual((await c.query("select count(*)::int c, count(*) filter (where v='x')::int x from g")).rows[0], { c: 600000, x: 50 });
    return `${ms} ms per commit, log peak ${peak >> 20} MB`;
  },
  async "snapshots taken while writing are consistent"(c) {
    await c.query("create table a1(n int); create table a2(n int)"); let stop = false, n = 0;
    const writer = (async () => { const x = await connect(); while (!stop) { n++; await x.query("begin"); await x.query("insert into a1 values($1)", [n]); await x.query("insert into a2 values($1)", [n]); await x.query("commit"); } })();
    for (let i = 0; i < 3; i++) { await delay(200); const floor = n - 1; await cli("branch", "default", "live" + i); const b = await connect({ database: "default~live" + i });
      const r = (await b.query("select (select count(*)::int from a1) x, (select count(*)::int from a2) y")).rows[0]; assert.equal(r.x, r.y); assert.ok(r.x >= floor, `${r.x} < ${floor}`); await b.end(); }
    stop = true; await writer;
  },
  async "damaged storage is reported or repaired"(c) {
    await c.query("create table st(x int); insert into st values(1)"); await c.query("alter system set shared_preload_libraries='missing_library'");
    await restart(); assert.equal(await one(await connect(), "select x from st"), 1); assert.match(log, /ALTER SYSTEM/);
    await (await connect()).query("alter system reset all");
    const dir = path.join(home, "workspaces", "default"), file = path.join(dir, "cluster.zst");
    await kill(); fs.renameSync(file, file + ".moved"); const p = spawn(exe, ["up"], { env: { ...process.env, POGDB_HOME: home }, stdio: ["ignore", "pipe", "pipe"] });
    let err = ""; p.stderr.on("data", d => err += d); assert.notEqual((await once(p, "exit"))[0], 0); assert.match(err, /missing/);
    fs.renameSync(file + ".moved", file); await start(); assert.equal(await one(await connect(), "select x from st"), 1);
  },
  async "reset empties the database and keeps a snapshot"(c) {
    await c.query("create table r(x int)"); for (const x of clients.splice(0)) await x.end(); await delay(200);
    await cli("reset", "default"); c = await connect(); assert.equal(await one(c, "select to_regclass('r') is null"), true);
    await c.query("create table after_reset(x int)"); await restart(); c = await connect();
    assert.equal(await one(c, "select to_regclass('after_reset') is not null"), true);
    assert.equal(fs.readdirSync(path.join(home, "workspaces", "default", "snapshots")).some(n => n.startsWith("before-reset")), true);
  },
  async "an idle transaction survives until others wait"(c) {
    if (!process.env.POGDB_SLOW) return "skipped, set POGDB_SLOW=1";
    await c.query("create table idle(x int)"); await c.query("begin"); await c.query("insert into idle values(1)"); await delay(35000); assert.equal(await one(c, "select x from idle"), 1);
    const o = await connect(); await o.query("insert into idle values(2)"); assert.equal(await one(o, "select count(*)::int from idle"), 1);
  },
};

(async () => {
  const ports = [net.createServer(), net.createServer()];
  for (const s of ports) { s.listen(0, "127.0.0.1"); await once(s, "listening"); }
  [port, ui] = ports.map(s => s.address().port); await Promise.all(ports.map(s => new Promise(r => s.close(r))));
  fs.writeFileSync(path.join(home, "config.toml"), `[server]\npg_port=${port}\nui_port=${ui}\n`);
  await start();
  let failed = 0;
  for (const [name, run] of Object.entries(tests)) {
    if (!name.includes(only)) continue;
    const began = Date.now();
    try {
      if (proc.exitCode !== null || proc.killed) await start();
      const c = await connect(); await c.query("drop schema public cascade; create schema public; grant all on schema public to public");
      const note = await Promise.race([run(c), delay(180000).then(() => { throw Error("test timed out"); })]);
      if (/engine error/.test(log)) throw Error("engine restarted: " + log);
      console.log(`ok    ${name} (${note || Date.now() - began + " ms"})`);
    } catch (e) { failed++; console.log(`FAIL  ${name}\n      ${e.stack}`); log = ""; await restart().catch(e => console.log(String(e))); }
    for (const c of clients.splice(0)) await Promise.race([c.end().catch(() => {}), delay(500)]);
  }
  await kill(); fs.rmSync(home, { recursive: true, force: true, maxRetries: 5 });
  console.log(failed ? `${failed} failed` : "all passed"); process.exit(failed ? 1 : 0);
})().catch(async e => { console.error(e); if (proc) proc.kill("SIGKILL"); process.exit(1); });
