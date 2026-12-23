const { PrismaClient } = require('@prisma/client')
const { Pool, Client } = require('pg')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const { setTimeout: sleep } = require('node:timers/promises')
const { SOAK_URL, SOAK_UI, SOAK_PID, SOAK_DIR } = process.env
const seconds = Number(process.argv[2])
const pg = { connectionString: SOAK_URL.split('?')[0], connectionTimeoutMillis: 5000, query_timeout: 8000 }
const pool = new Pool({ ...pg, max: 6, idleTimeoutMillis: 12000 })
const prisma = new PrismaClient()
const begin = performance.now()
const elapsed = () => (performance.now() - begin) / 1000
const log = obj => console.log(JSON.stringify({ at: new Date(), seconds: +elapsed().toFixed(2), ...obj }))
const api = async path => {
  const res = await fetch(SOAK_UI + path, { signal: AbortSignal.timeout(5000) })
  assert.equal(res.status, 200)
  return res.json()
}
const report = SOAK_DIR + '/workload.json'
const metrics = {}
let rows = 0, bursts = 0, idle = 0, churn = 0
async function timed(kind, fn) {
  const start = performance.now()
  const value = await fn()
  ;(metrics[kind] ??= []).push(performance.now() - start)
  return value
}
function summary() {
  const latencyMs = {}
  for (const [name, samples] of Object.entries(metrics)) {
    const s = samples.slice().sort((a,b) => a-b)
    const pct = p => +s[Math.ceil(s.length*p)-1].toFixed(2)
    latencyMs[name] = { count: s.length, p50: pct(.5), p95: pct(.95), p99: pct(.99), max: pct(1) }
  }
  return { rows, bursts, idle, churn, latencyMs }
}
async function burst() {
  const n = ++bursts
  await Promise.all(Array.from({length: 24}, (_,i) => {
    const value = n * 100 + i
    return i % 2 ? timed('prisma', async () => {
      const [r] = await prisma.$queryRaw`SELECT ${value}::int AS n`
      assert.equal(r.n, value)
    }) : timed('pg', async () => {
      const r = await pool.query({ name: 'probe', text:'SELECT $1::int AS n', values:[value] })
      assert.equal(r.rows[0].n, value)
    })
  }))
}
async function checkPool() {
  // A concurrent commit check may still borrow a connection during the burst.
  // Allow newly opened connections to finish their startup handshake as well.
  for (let i=0; i<100 && pool.idleCount !== pool.totalCount; i++) await sleep(10)
  assert.equal(pool.waitingCount, 0)
  assert.equal(pool.idleCount, pool.totalCount)
}
async function write() {
  const id = rows + 1
  const data = { id, payload: 'committed-' + id }
  await timed('transaction', () => prisma.$transaction(async tx => {
    await tx.$executeRaw`SELECT pg_advisory_xact_lock(4242)`
    assert.deepEqual(await tx.soak.create({ data }), data)
  }, {maxWait: 5000, timeout: 8000}))
  rows++
  assert.deepEqual((await pool.query('SELECT * FROM "Soak" WHERE id=$1', [id])).rows, [data])
}
async function disconnect() {
  const c = new Client(pg)
  await c.connect()
  try {
    await c.query('BEGIN')
    await c.query('INSERT INTO "Soak" VALUES (-1, $1)', ['aborted'])
  } finally { await c.end() }
  assert.equal(await prisma.soak.count({where:{id:-1}}), 0)
  churn++
}
async function verify(count) {
  const all = await prisma.soak.findMany({orderBy:{id:'asc'}})
  assert.equal(all.length, count)
  all.forEach((r,i) => assert.deepEqual(r,{id:i+1,payload:'committed-'+(i+1)}))
}
async function run() {
  assert.equal((await api('health')).pid, Number(SOAK_PID))
  if (process.argv[3] === 'verify') {
    const expected = JSON.parse(fs.readFileSync(report)).rows
    await verify(expected)
    log({event:'restart-verified', expected})
    return
  }
  await pool.query('CREATE TABLE "Soak" (id integer primary key, payload text not null)')
  let nextWrite = 0, nextDisconnect = 0, nextIdle = 250, nextLog = 0
  let watchdog
  function arm(ms = 20000) {
    clearTimeout(watchdog)
    watchdog = setTimeout(() => { log({event:'stalled', ...summary()}); process.exit(2) }, ms).unref()
  }
  while (elapsed() < seconds) {
    arm()
    const t = elapsed()
    const work = [burst()]
    if (t >= nextWrite) { work.push(write()); nextWrite = t + 15 }
    await Promise.all(work)
    await checkPool()
    if (t >= nextDisconnect) { await disconnect(); nextDisconnect = t + 60 }
    if (t >= nextLog) {
      const activity = await api('activity')
      assert.ok(activity.clients.length <= 13)
      log({event:'progress', clients:activity.clients.length, ...summary()})
      nextLog = t + 60
    }
    const pause = idle === 5 ? 300 : 40
    if (t >= nextIdle && seconds - elapsed() > pause + 5) {
      log({event:'idle', pause})
      arm((pause + 20)*1000)
      await sleep(pause * 1000)
      await timed('resume', burst)
      await checkPool()
      idle++
      nextIdle = elapsed() + 250
    } else {
      await sleep(Math.max(0, Math.min(2 - (elapsed()-t), seconds-elapsed())*1000))
    }
  }
  arm()
  await verify(rows)
  fs.writeFileSync(report, JSON.stringify(summary(), null, 2))
  log({event:'verified', ...summary()})
  clearTimeout(watchdog)
}
run().then(async () => {
  await Promise.all([pool.end(), prisma.$disconnect()])
  for(let i=0; i<50; i++) {
    if ((await api('activity')).clients.length === 0) return log({event:'drained'})
    await sleep(100)
  }
  throw new Error('Connections did not drain')
}).catch(err => { console.error(err); process.exit(1) })
