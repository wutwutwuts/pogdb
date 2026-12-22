const { Client, Pool } = require('pg');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const net = require('node:net');
const { spawn, execFileSync } = require('node:child_process');
const { once } = require('node:events');

const delay = (ms) => new Promise((r) => setTimeout(r, ms));

async function freePort() {
  const s = net.createServer();
  s.listen(0, '127.0.0.1');
  await once(s, 'listening');
  const { port } = s.address();
  await new Promise((r) => s.close(r));
  return port;
}

async function main() {
  const exe = path.resolve(process.argv[2] || 'target/release/pogdb.exe');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb-compat-'));
  const pgPort = await freePort();
  const uiPort = await freePort();
  fs.writeFileSync(
    path.join(dir, 'config.toml'),
    `[server]\npg_port = ${pgPort}\nui_port = ${uiPort}\n`
  );
  const env = { ...process.env, POGDB_HOME: dir };
  const base = `http://127.0.0.1:${uiPort}/api/`;
  const proc = spawn(exe, ['up'], { env, stdio: 'pipe' });
  const done = once(proc, 'exit');

  try {
    for (let i = 0; i < 900 && proc.exitCode === null; i++) {
      try {
        const h = await (await fetch(base + 'health')).json();
        if (h.pid === proc.pid) break;
      } catch {}
      await delay(100);
    }
    const health = await (await fetch(base + 'health')).json();
    assert.equal(health.pid, proc.pid);

    const pool = new Pool({
      host: '127.0.0.1',
      port: pgPort,
      user: 'postgres',
      database: 'postgres',
      max: 6,
      query_timeout: 8000,
    });

    try {
      // 1. ORM-style schema, FK, unique constraint, RETURNING
      await pool.query(`
        CREATE TABLE users (
          id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
          email text NOT NULL UNIQUE,
          meta jsonb NOT NULL DEFAULT '{}'::jsonb,
          tags text[] NOT NULL DEFAULT '{}',
          note text,
          created_at timestamptz NOT NULL DEFAULT now()
        );
        CREATE TABLE posts (
          id serial PRIMARY KEY,
          author_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
          title text NOT NULL,
          body text NOT NULL
        );
        CREATE INDEX posts_author_idx ON posts(author_id);
      `);
      const u = await pool.query(
        'INSERT INTO users(email, meta, tags, note) VALUES($1, $2::jsonb, $3::text[], $4) RETURNING *',
        ['dev@pogdb.local', JSON.stringify({ role: 'admin', level: 3 }), ['rust', 'pg'], null]
      );
      assert.equal(u.rows[0].email, 'dev@pogdb.local');
      assert.equal(u.rows[0].meta.role, 'admin');
      assert.deepEqual(u.rows[0].tags, ['rust', 'pg']);
      assert.equal(u.rows[0].note, null);
      assert.ok(u.rows[0].id);
      console.log('PASS orm schema, jsonb, array, uuid, null, returning');

      // 2. Duplicate unique constraint returns 23505
      await assert.rejects(
        pool.query('INSERT INTO users(email) VALUES($1)', ['dev@pogdb.local']),
        { code: '23505' }
      );
      console.log('PASS unique constraint error code 23505');

      // 3. Large payload (64 KB) roundtrip
      const bigBody = 'x'.repeat(65536);
      const inserted = await pool.query(
        'INSERT INTO posts(author_id, title, body) VALUES($1, $2, $3) RETURNING length(body) AS len, body',
        [u.rows[0].id, 'Large post', bigBody]
      );
      assert.equal(Number(inserted.rows[0].len), 65536);
      assert.equal(inserted.rows[0].body, bigBody);
      console.log('PASS 64KB payload roundtrip');

      // 4. Savepoint / rollback to savepoint
      const c = await pool.connect();
      try {
        await c.query('BEGIN');
        await c.query('INSERT INTO posts(author_id, title, body) VALUES($1, $2, $3)', [
          u.rows[0].id,
          'Kept',
          'ok',
        ]);
        await c.query('SAVEPOINT sp1');
        await c.query('INSERT INTO posts(author_id, title, body) VALUES($1, $2, $3)', [
          u.rows[0].id,
          'Discarded',
          'nope',
        ]);
        await c.query('ROLLBACK TO SAVEPOINT sp1');
        await c.query('RELEASE SAVEPOINT sp1');
        await c.query('COMMIT');
      } finally {
        c.release();
      }
      const titles = (await pool.query('SELECT title FROM posts ORDER BY id')).rows.map(
        (r) => r.title
      );
      assert.deepEqual(titles, ['Large post', 'Kept']);
      console.log('PASS savepoint rollback & commit');

      // 5. Foreign key cascade delete
      await pool.query('DELETE FROM users WHERE id = $1', [u.rows[0].id]);
      assert.equal((await pool.query('SELECT count(*)::int AS n FROM posts')).rows[0].n, 0);
      console.log('PASS foreign key cascade');
    } finally {
      await pool.end();
    }

    // 6. CLI workspace commands against live daemon
    const cli = (...args) =>
      execFileSync(exe, args, { env, encoding: 'utf8' }).trim();
    const statusJson = JSON.parse(cli('status', '--json'));
    assert.equal(statusJson.running, true);
    assert.equal(statusJson.workspace, 'default');
    assert.equal(
      cli('url', 'myapp'),
      `postgresql://postgres@127.0.0.1:${pgPort}/myapp?sslmode=disable`
    );
    cli('create', 'myapp');
    cli('snapshot', 'default', 'snap1');
    cli('branch', 'default', 'feat1');
    const lsOut = cli('ls');
    assert.ok(lsOut.includes('default') && lsOut.includes('myapp'));
    cli('rm', 'myapp', '--force');
    assert.ok(!cli('ls').includes('myapp'));
    console.log('PASS cli status/url/create/snapshot/branch/ls/rm');
  } finally {
    proc.kill();
    await Promise.race([done, delay(5000)]);
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
