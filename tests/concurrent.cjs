const assert = require('node:assert/strict'),
  { Client } = require('pg'),
  fs = require('node:fs'),
  os = require('node:os'),
  path = require('node:path'),
  net = require('node:net'),
  { spawn } = require('node:child_process'),
  { once } = require('node:events'),
  { setTimeout: sleep } = require('node:timers/promises');
const results = [],
  duration = +process.env.BENCH_MS || 4000;
async function main() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb-stress-')),
    sockets = [net.createServer(), net.createServer()];
  for (const s of sockets) {
    s.listen(0, '127.0.0.1');
    await once(s, 'listening');
  }
  const [port, ui] = sockets.map((s) => s.address().port);
  fs.writeFileSync(
    path.join(dir, 'config.toml'),
    '[server]\npg_port = ' + port + '\nui_port = ' + ui + '\n',
  );
  await Promise.all(sockets.map((s) => new Promise((resolve) => s.close(resolve))));
  const proc = spawn(path.resolve(process.argv[2]), ['up'], {
      env: { ...process.env, POGDB_HOME: dir },
      stdio: 'inherit',
    }),
    done = once(proc, 'exit');
  const base = 'http://127.0.0.1:' + ui + '/api/health';
  const connect = async () => {
    let c = new Client({
      host: '127.0.0.1',
      port,
      user: 'postgres',
      database: 'postgres',
      ssl: false,
      connectionTimeoutMillis: 10000,
      query_timeout: 15000,
    });
    c.on('error', () => {});
    await c.connect();
    return c;
  };
  try {
    for (let i = 0; i < 400 && proc.exitCode === null; i++) {
      try {
        if ((await (await fetch(base)).json()).pid === proc.pid) break;
      } catch {}
      await sleep(100);
    }
    assert.equal((await (await fetch(base)).json()).pid, proc.pid);
    console.log('BENCH_PID', proc.pid);
    const admin = await connect();
    await admin.query(
      "create table accounts(id int primary key, n int not null, payload text); insert into accounts select i,0,repeat('abc12345',16) from generate_series(1,100000) i; analyze accounts",
    );
    let total = 0;
    async function run(mode, clients, ms = duration) {
      const lat = [],
        errors = {},
        counts = [],
        pool = [];
      let ack = 0,
        read = 0,
        wrong = 0;
      const err = (e) => {
        const k = (e.code || '') + ' ' + e.message.slice(0, 90);
        errors[k] = (errors[k] || 0) + 1;
      };
      for (let i = 0; i < clients; i += 32)
        await Promise.all(
          Array.from({ length: Math.min(32, clients - i) }, async () => {
            try {
              pool.push(await connect());
            } catch (e) {
              err(e);
            }
          }),
        );
      const op = async (c, index, k) => {
        const id = 1 + ((index * 7919 + k * 104729) % 100000);
        if (mode === 'txn') {
          await c.query('begin');
          await c.query('update accounts set n=n+1 where id=$1', [id]);
          await c.query('update accounts set n=n+1 where id=$1', [100001 - id]);
          await c.query('commit');
          ack += 2;
        } else if (mode === 'mixed' && (k + index) % 5 === 0) {
          const r = await c.query('update accounts set n=n+1 where id=$1 returning id', [id]);
          if (r.rows[0]?.id !== id) wrong++;
          ack++;
        } else {
          const r = await c.query('select id,n,payload from accounts where id=$1', [id]);
          if (r.rows[0]?.id !== id || r.rows[0]?.payload.length !== 128) wrong++;
          read++;
        }
      };
      await Promise.all(pool.map((c) => c.query('select id from accounts where id=$1', [1])));
      const start = performance.now();
      await Promise.all(
        pool.map(async (c, i) => {
          let k = 0;
          while (performance.now() - start < ms) {
            const t = performance.now();
            try {
              await op(c, i, k);
              lat.push(performance.now() - t);
              k++;
            } catch (e) {
              err(e);
              await c.end().catch(() => {});
              break;
            }
          }
          counts.push(k);
        }),
      );
      const elapsed = performance.now() - start;
      await Promise.allSettled(pool.map((c) => c.end()));
      total += ack;
      const stored = Number((await admin.query('select sum(n) as n from accounts')).rows[0].n);
      lat.sort((a, b) => a - b);
      const q = (p) => +(lat[Math.ceil(lat.length * p) - 1] || 0).toFixed(2);
      const result = {
        mode,
        clients,
        connected: pool.length,
        ops: lat.length,
        opsSec: Math.round((lat.length * 1000) / elapsed),
        p50: q(0.5),
        p95: q(0.95),
        p99: q(0.99),
        max: q(1),
        minOps: Math.min(...counts),
        reads: read,
        writes: ack,
        wrong,
        errors,
        stored,
        expected: total,
      };
      results.push(result);
      console.log(JSON.stringify(result));
      assert.equal(stored, total);
      assert.equal(wrong, 0);
    }
    console.log('READY', new Date().toISOString());
    for (const n of [1, 8, 32, 64, 128, 256]) for (const mode of ['read', 'mixed']) await run(mode, n);
    for (const n of [8, 32, 128]) await run('txn', n);
    await run('mixed', 64, 15000);
    await run('read', 1, 2000);
    await admin.end();
    console.log('PASS verified', total, 'increments');
  } finally {
    if (proc.exitCode === null) proc.kill();
    await done;
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5 });
  }
}
main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
