const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const net = require('node:net')
const { spawn } = require('node:child_process')
const { once } = require('node:events')
const { setTimeout: delay } = require('node:timers/promises')
const { Client } = require('pg')

async function main() {
  const src = path.resolve(process.argv[2])
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb portable '))
  const exe = path.join(dir, path.basename(src))
  const home = path.join(dir, '.pogdb')
  const unused = path.join(dir, 'unused')
  try {
    fs.copyFileSync(src, exe)
    fs.mkdirSync(home)
    const sockets = [net.createServer(), net.createServer()]
    for (const socket of sockets) {
      socket.listen(0, '127.0.0.1')
      await once(socket, 'listening')
    }
    const [port, ui] = sockets.map(s => s.address().port)
    await Promise.all(sockets.map(s => new Promise(resolve => s.close(resolve))))
    fs.writeFileSync(path.join(home, 'config.toml'), 
      `[server]\npg_port = ${port}\nui_port = ${ui}\n`)
    for (const phase of [1, 2, 3, 4]) {
      const proc = spawn(exe, ['up', '--portable', ...(phase === 3 ? ['--ephemeral'] : [])], {
        env: { ...process.env, PATH: '', POGDB_HOME: unused }, stdio: 'inherit'
      })
      const done = once(proc, 'exit')
      try {
        const url = `http://127.0.0.1:${ui}/api/health`
        for (let i = 0; i < 1200 && proc.exitCode === null; i++) {
          try { if ((await fetch(url)).ok) break } catch {}
          await delay(100)
        }
        assert.equal(proc.exitCode, null)
        assert.equal((await (await fetch(url)).json()).pg_port, port)
        const c = new Client({ host: '127.0.0.1', port, user: 'postgres',
          database: 'postgres', ssl: false, connectionTimeoutMillis: 3000, query_timeout: 15000 })
        await c.connect()
        try {
          if (phase === 1) {
            await c.query("create table public.probe(id serial primary key, value text unique)")
            await c.query("begin")
            await c.query("insert into public.probe(value) values ('สวัสดี')")
            await c.query("commit")
            await c.query("begin")
            await c.query("insert into public.probe(value) values ('discard')")
          } else if (phase === 2) {
            assert.deepEqual((await c.query("select * from public.probe")).rows, [{ id: 1, value: "สวัสดี" }])
            await c.query("insert into public.probe(value) values ('second')")
            assert.equal((await c.query("select * from public.probe")).rowCount, 2)
          } else if (phase === 3) {
            assert.equal((await c.query("select to_regclass('public.probe') as name")).rows[0].name, null)
          } else {
            assert.deepEqual((await c.query("select value from probe order by id")).rows,
              [{value: "สวัสดี"}, {value: "second"}])
          
          }
        } finally { await c.end() }
        assert.equal(fs.existsSync(unused), false)
        assert.ok(fs.existsSync(path.join(home, 'cache')))
      } finally {
        proc.kill()
        await done
      }
    }
    console.log('PASS portable binary, Studio health, SQL and persistent restart')
  } finally { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 }) }
}
main().catch(err => { console.error(err); process.exitCode = 1 })



