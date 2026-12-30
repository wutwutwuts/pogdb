const { Client } = require('pg')
const assert = require('node:assert/strict')
const { spawn, execFileSync } = require('node:child_process')
const { once } = require('node:events')
const fs = require('node:fs')
const path = require('node:path')
const net = require('node:net')
const os = require('node:os')
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))

async function main() {
  const exe = path.resolve(process.argv[2])
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb-projects-'))
  const env = { ...process.env, POGDB_HOME: dir }
  const sockets = [net.createServer(), net.createServer()]
  for (const s of sockets) {
    s.listen(0, '127.0.0.1')
    await once(s, 'listening')
  }
  const [port, ui] = sockets.map(s => s.address().port)
  fs.writeFileSync(path.join(dir, 'config.toml'), '[server]\npg_port='+port+'\nui_port='+ui+'\n')
  await Promise.all(sockets.map(s => new Promise(resolve => s.close(resolve))))
  const base = 'http://127.0.0.1:'+ui+'/api/'
  const cli = (...args) => execFileSync(exe, args, { env, encoding: 'utf8' })
  async function api(endpoint, body) {
    const response = await fetch(base+endpoint, body && {
      method:'POST', headers:{'Content-Type':'application/json','X-Pogdb-Local':'1'},
      body:JSON.stringify(body)
    })
    if (!response.ok) throw Error(await response.text())
    return response.json()
  }
  for (const restart of [false, true]) {
    const server = spawn(exe, ['up'], {env, stdio:'inherit'})
    const exit = once(server,'exit')
    const clients = []
    async function connect(database, user='postgres') {
      const c = new Client({host:'127.0.0.1', user, port, database,
                            connectionTimeoutMillis:10000, query_timeout:90000})
      await c.connect()
      clients.push(c)
      return c
    }
    try {
      for(let i=0; i<1200 && server.exitCode===null; i++) {
        try { if ((await api('health')).pid===server.pid) break } catch {}
        await sleep(100)
      }
      assert.equal((await api('health')).pid,server.pid)
      if (!restart) for(const name of ['helpdesk','inventory']) cli('create',name)
      const [a,b,c] = await Promise.all([connect('helpdesk','dev'),connect('inventory'),connect('helpdesk')])
      for (const [client,user] of [[a,'dev'],[c,'postgres'],[a,'dev']]) {
        const sql='SELECT current_database(), current_user, session_user, current_role, user'
        const expected={current_database:'helpdesk',current_user:user,session_user:user,current_role:user,user}
        assert.deepEqual((await client.query(sql)).rows,[expected])
        const query={name:'identity',text:sql+' WHERE $1::text = current_user::text',values:[user]}
        assert.deepEqual((await client.query(query)).rows,[expected])
      }
      console.log('PASS connection identity isolation and prepared statements')
      const checkName = async (client, expected) => {
        const result = await client.query('SELECT current_database(), CURRENT_CATALOG')
        assert.deepEqual(result.rows, [{current_database:expected, current_catalog:expected}])
        assert.deepEqual(result.fields.map(f=>f.dataTypeID),[19,19])
        const plan = {name:'database-name',text:'SELECT pg_catalog.current_database() AS db, $1::text AS arg',values:['postgres']}
        for (let i=0;i<2;i++)
          assert.deepEqual((await client.query(plan)).rows,[{db:expected,arg:'postgres'}])
        const sql = 'SELECT d.datname FROM pg_catalog.pg_database AS d WHERE d.datname = current_database()'
        assert.deepEqual((await client.query(sql)).rows,[{datname:expected}])
      }
      await Promise.all([checkName(a,'helpdesk'),checkName(b,'inventory'),checkName(c,'helpdesk')])
      assert.deepEqual((await a.query('SELECT datname FROM pg_database ORDER BY datname')).rows.map(r=>r.datname),
        ['default','helpdesk','inventory'])
      console.log('PASS logical workspace names and catalog, restart='+restart)
      assert.equal(new Set(clients.map(c=>c.processID)).size,3)
      await assert.rejects(connect('missing'),{code:'3D000'})
      if (!restart) {
        await a.query('create table probe(i int); begin; insert into probe values (11)')
        await b.query('create table probe(i int); insert into probe values (22)')
        await api('manage',{action:'open',name:'inventory'})
        assert.deepEqual((await api('query',{sql:'select current_catalog'})).rows,[['inventory']])
        assert.match(cli('sql','helpdesk','select current_database()'),/helpdesk/)
        assert.equal((await a.query('select current_database() as db')).rows[0].db,'helpdesk')
        assert.deepEqual((await api('query',{sql:'select i from probe'})).rows,[['22']])
        await assert.rejects(api('manage',{action:'remove',name:'helpdesk'}),/Disconnect/)
        await a.query('commit')
        await assert.rejects(a.query('CREATE DATABASE inventory'), {code:'42P04'})
        await a.query('CREATE DATABASE prisma_shadow_demo')
        const shadow = await connect('prisma_shadow_demo')
        await checkName(shadow,'prisma_shadow_demo')
        assert.equal((await shadow.query("SELECT to_regclass('public.probe') AS t")).rows[0].t,null)
        await shadow.end()
        await a.query('DROP DATABASE prisma_shadow_demo')
        await assert.rejects(connect('prisma_shadow_demo'),{code:'3D000'})
        cli('branch','helpdesk','feature')
        const branch = await connect('helpdesk~feature')
        await checkName(branch,'helpdesk')
        await branch.query('UPDATE probe SET i = 44')
        assert.deepEqual((await branch.query('SELECT * FROM probe')).rows,[{i:44}])
        await branch.end()
        const original = await connect('postgres')
        await checkName(original,'default')
        assert.equal((await original.query("SELECT to_regclass('public.probe') AS t")).rows[0].t,null)
        await original.end()
        assert.match(cli('sql','helpdesk','select i from probe'),/11/)
        assert.deepEqual((await api('activity')).clients.map(c=>c.database).sort(),['helpdesk','helpdesk','inventory'])
        console.log('PASS independent writes, Studio selection, removal guard, CLI routing')
        await a.query('CREATE EXTENSION postgis')
        await a.query('ALTER TABLE probe ADD COLUMN pt geometry(Point,4326)')
        await a.query('UPDATE probe SET pt=ST_SetSRID(ST_Point(1,2),4326)')
        await a.query('CREATE INDEX probe_gist ON probe USING gist(pt)')
      }
      assert.deepEqual((await b.query('select * from probe')).rows,[{i:22}])
      assert.equal((await b.query("select count(*)::int n from pg_extension where extname='postgis'")).rows[0].n,0)
      const result = (await c.query('select i,ST_AsText(pt) pt,ST_X(ST_Transform(pt,3857)) x,ST_Area(ST_Buffer(pt,1)) area from probe')).rows[0]
      assert.equal(result.i,11)
      assert.equal(result.pt,'POINT(1 2)')
      assert.ok(Math.abs(result.x-111319.49)<0.01 && Math.abs(result.area-3.121445)<0.001)
      console.log('PASS PostGIS isolation and spatial queries, restart='+restart)
    } finally {
      await Promise.allSettled(clients.map(c=>c.end()))
      server.kill()
      await exit
    }
  }
  fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
}
main().catch(e=>{console.error(e);process.exitCode=1})
