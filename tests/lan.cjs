const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const https = require('node:https')
const { spawn, spawnSync } = require('node:child_process')
const { once } = require('node:events')
const { setTimeout: delay } = require('node:timers/promises')
const { Client } = require('pg')
const net = require('node:net')
const exe = path.resolve(process.argv[2])
async function main() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb-lan-'))
  const env = { ...process.env, POGDB_HOME: dir }
  const sockets = [net.createServer(), net.createServer()]
  for (const s of sockets) { s.listen(0, '127.0.0.1'); await once(s, 'listening') }
  const [pg, ui] = sockets.map(s => s.address().port)
  await Promise.all(sockets.map(s => new Promise(resolve => s.close(resolve))))
  const config = path.join(dir,'config.toml')
  fs.writeFileSync(config, '[server]\npg_port = '+pg+'\nui_port = '+ui+'\n')
  const proc = spawn(exe, ['up','--ephemeral'], {env,stdio:'inherit'})
  const done = once(proc,'exit')
  const url = 'http://127.0.0.1:'+ui+'/api/lan'
  async function action(action, fields={}) {
    const r = await fetch(url,{method:'POST',headers:{'content-type':'application/json','x-pogdb-local':'1'},body:JSON.stringify({action,...fields})})
    if(!r.ok) throw Error(await r.text())
    return r.json()
  }
  try {
    let state
    for(let i=0;i<900 && proc.exitCode===null;i++) {
      try { state=await (await fetch(url)).json(); break } catch { await delay(100) }
    }
    assert.equal(state.enabled,false)
    console.log('Default',state.host)
    assert.equal((await fetch(url,{method:'POST',headers:{'content-type':'application/json'},body:'{"action":"on"}'})).status,403)
    await assert.rejects(action('rename',{name:'invalid.host'}))
    function cli(...args) {
      const r=spawnSync(exe,['lan',...args],{env,encoding:'utf8',timeout:8000})
      assert.equal(r.status,0,r.stderr)
      return r.stdout
    }
    assert.ok(cli('status').includes(state.host))
    const name='pogtest-'+process.pid
    assert.equal((await action('rename',{name})).host,name+'.local')
    assert.ok(fs.readFileSync(config,'utf8').includes(name))
    assert.ok(state.addresses.length,'requires private interface')
    const ip=state.addresses[0]
    state=await action('on',{ip})
    assert.equal(state.password,null)
    const {password,certificate:ca,host}=await action('credentials')
    assert.ok(password)
    assert.ok(cli('pair').includes(password))
    await assert.rejects(new Client({host:ip,port:pg,user:'postgres',database:'postgres',ssl:false,connectionTimeoutMillis:2000}).connect())
    await assert.rejects(action('rename',{name:'other'}))
    const client=pass=>new Client({host:ip,port:pg,user:'postgres',database:'postgres',password:pass,ssl:{ca,rejectUnauthorized:true},connectionTimeoutMillis:4000})
    await assert.rejects(client('incorrect').connect(),{code:'28P01'})
    const c=client(password)
    c.on('error',()=>{})
    await c.connect()
    assert.equal((await c.query('select 42 as n')).rows[0].n,42)
    const local=new Client({host:'127.0.0.1',port:pg,user:'postgres',database:'postgres',query_timeout:5000})
    await local.connect()
    await c.query('begin')
    await c.query('create temporary table lan_lock(i int)')
    const pending=local.query('select 8 as n for update')
    await delay(150)
    const activity=await (await fetch('http://127.0.0.1:'+ui+'/api/activity')).json()
    assert.ok(activity.clients.some(row=>row.id===local.processID&&row.state==='Queued'))
    await c.query('rollback')
    assert.equal((await pending).rows[0].n,8)
    await local.end()
    console.log('PASS LAN and local share transaction queue')
    const request=(auth,path='/')=>new Promise((resolve,reject)=>{
      https.get({hostname:ip,port:ui,path,ca,auth,agent:false},r=>{r.resume();resolve(r.statusCode)}).on('error',reject)
    })
    assert.equal(await request(),401)
    assert.equal(await request('postgres:'+password),200)
    assert.equal(await request('postgres:'+password,'/api/remote'),200)
    assert.equal(await request('postgres:'+password,'/api/lan'),403)
    assert.equal(await request('postgres:'+password,'/api/config'),404)
    const found=spawnSync(exe,['discover'],{env,encoding:'utf8',timeout:9000})
    assert.equal(found.status,0,found.stderr)
    assert.ok(found.stdout.includes(host) && found.stdout.includes(ip+':'+pg) && found.stdout.includes('https://'+host+':'+ui),'mDNS service missing')
    console.log('PASS mDNS discovery from a separate process')
    const answer=await require('node:dns').promises.lookup(host,{family:4}).catch(e=>e.code)
    console.log('OS hostname resolution:',answer?.address===ip?'PASS':answer)
    if (answer?.address===ip) {
      const named=new Client({host,port:pg,user:'postgres',database:'postgres',password,ssl:{ca,rejectUnauthorized:true},connectionTimeoutMillis:4000})
      await named.connect()
      assert.equal((await named.query('select 7 as n')).rows[0].n,7)
      await named.end()
      console.log('PASS SQL via .local hostname')
    }
    const ended=once(c,'end').catch(()=>{})
    assert.match(cli('off'), /private/)
    await Promise.race([ended,delay(2000)])
    assert.ok(c._ended)
    await assert.rejects(client(password).connect())
    assert.match(cli('on','--ip',ip), /sharing/)
    const next=await action('credentials')
    assert.ok(next.password!==password)
    const stale=new Client({host:ip,port:pg,user:'postgres',database:'postgres',password,ssl:{ca:next.certificate,rejectUnauthorized:true},connectionTimeoutMillis:4000})
    await assert.rejects(stale.connect(),{code:'28P01'})
    await action('off')
    await action('on',{ip,tls:false,user:'dev'})
    const web=await action('credentials')
    const dev=new Client({host:ip,port:pg,user:'dev',database:'postgres',password:web.password,ssl:false})
    await dev.connect()
    const identity='select current_database(),current_user,session_user'
    assert.deepEqual((await dev.query(identity)).rows,[{current_database:'default',current_user:'dev',session_user:'dev'}])
    await dev.end()
    assert.equal(web.tls,false)
    assert.ok(web.certificate && web.fingerprint)
    const redirect=await fetch('http://'+ip+':'+ui+'/?view=sql',{redirect:'manual'})
    assert.equal(redirect.status,307)
    assert.equal(redirect.headers.get('location'),'https://'+ip+':'+ui+'/?view=sql')
    assert.equal(redirect.headers.get('www-authenticate'),null)
    const namedStatus=await new Promise((resolve,reject)=>{
      https.get({hostname:ip,servername:host,port:ui,headers:{host:host+':'+ui},
        ca:web.certificate,agent:false},r=>{r.resume();resolve(r.statusCode)}).on('error',reject)
    })
    assert.equal(namedStatus,401)
    const studio=(path,body,auth=true)=>new Promise((resolve,reject)=>{
      const req=https.request({hostname:ip,port:ui,path,ca:web.certificate,agent:false,
        auth:auth?'dev:'+web.password:undefined,method:body?'POST':'GET',
        headers:{'content-type':'application/json','x-pogdb-local':'1'}},res=>{
        let text=''
        res.on('data',chunk=>text+=chunk)
        res.on('end',()=>resolve({status:res.statusCode,text}))
      })
      req.on('error',reject)
      req.end(body?JSON.stringify(body):undefined)
    })
    assert.equal((await studio('/',null,false)).status,401)
    assert.equal((await studio('/')).status,200)
    assert.deepEqual(JSON.parse((await studio('/api/query',{sql:identity})).text).rows,[['default','dev','dev']])
    const status=JSON.parse((await studio('/api/manage',{action:'status'})).text)
    assert.deepEqual(status.workspaces,['default'])
    assert.deepEqual(JSON.parse((await studio('/api/query',{sql:'select 42'})).text).rows,[['42']])
    const catalog=await studio('/api/query',{sql:'select current_catalog,datname from pg_database'})
    assert.deepEqual(JSON.parse(catalog.text).rows,[['default','default']])
    assert.equal((await studio('/api/query',{workspace:'other',sql:'select 1'})).status,403)
    assert.equal((await studio('/api/manage',{action:'open',name:'other'})).status,403)
    assert.equal((await studio('/api/lan')).status,403)
    await action('off')
    console.log('PASS Studio HTTPS and HTTP redirect with PostgreSQL TLS disabled')
    assert.equal((await action('rename',{name:''})).enabled,false)
    console.log('PASS LAN controls, TLS, password, SQL, Studio and shutdown')
  } finally {
    proc.kill()
    await done
    fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
  }
}
main().catch(e=>{console.error(e);process.exitCode=1})



