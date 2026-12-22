const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const net = require('node:net')
const { spawn, spawnSync } = require('node:child_process')
const { once } = require('node:events')
const { setTimeout: delay } = require('node:timers/promises')
const { Client } = require('pg')

const connectionString = 'postgresql://postgres@127.0.0.1:6767/postgres?sslmode=disable'
const health = 'http://127.0.0.1:58008/api/health'

async function main() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb launch '))
  const exe = path.join(dir, path.basename(process.argv[2]))
  const home = path.join(dir, 'profile')
  const opts = { env: { ...process.env, PATH: '', POGDB_HOME: home }, cwd: dir }
  function expectConflict(port) {
    const result = spawnSync(exe, [], { ...opts, encoding: 'utf8', timeout: 5000 })
    assert.equal(result.status, 1, result.stderr)
    assert.match(result.stderr, new RegExp('127[.]0[.]0[.]1:' + port))
  }
  try {
    fs.copyFileSync(process.argv[2], exe)
    const blocker = net.createServer()
    blocker.listen(58008, '127.0.0.1')
    await once(blocker, 'listening')
    try {
      expectConflict(58008)
      assert.ok(!fs.existsSync(home))
    } finally { blocker.close() }

    for (const first of [true, false]) {
      const proc = spawn(exe, [], { ...opts, cwd: first ? dir : os.tmpdir(), stdio: 'inherit' })
      const done = once(proc, 'exit')
      try {
        let ready
        for (let i = 0; i < 300 && proc.exitCode === null; i++) {
          try {
            ready = await (await fetch(health, {signal: AbortSignal.timeout(1000)})).json()
            break
          } catch { await delay(100) }
        }
        assert.equal(ready?.pid, proc.pid)
        assert.equal(ready.pg_port, 6767)
        assert.equal(ready.ui_port, 58008)
        expectConflict(6767)
        const client = new Client({connectionString, query_timeout: 5000})
        await client.connect()
        try {
          if (first) {
            await client.query('create table launch_test(id int primary key)')
            await client.query('insert into launch_test values (42)')
          }
          assert.deepEqual((await client.query('select * from launch_test')).rows, [{id:42}])
        } finally { await client.end() }
      } finally {
        proc.kill()
        await done
      }
    }
    console.log('PASS no arguments, fixed ports, duplicate launch, restart and SQL')
  } finally { fs.rmSync(dir, {recursive:true, force:true, maxRetries:3}) }
}
main().catch(error => { console.error(error); process.exitCode = 1 })
