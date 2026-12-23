const {Client,Pool}=require('pg')
const assert=require('node:assert/strict')
const options={host:'127.0.0.1',port:Number(process.env.TEST_PORT||6767),user:'postgres',database:'postgres',query_timeout:8000}
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms))
async function main(){
 const a=new Client(options),b=new Client(options)
 await Promise.all([a.connect(),b.connect()])
 try{
 assert.notEqual(a.processID,b.processID)
 await a.query('create table poolprobe(i int primary key)')
 for(const action of ['rollback','commit']){
 await a.query('begin')
 await a.query('insert into poolprobe values(1)')
 // Non-locking READ COMMITTED queries on connection B must NOT block or see uncommitted rows!
 assert.deepEqual((await b.query('select * from poolprobe')).rows,[])
 assert.equal((await b.query('select 1 as ping')).rows[0].ping,1)
 // Row-locking FOR UPDATE on connection B queues until connection A commits or rolls back.
 let finished=false
 const pending=b.query('select * from poolprobe for update').then(r=>{finished=true;return r.rows})
 await delay(100)
 assert.equal(finished,false)
 await a.query(action)
 assert.deepEqual(await pending,action==='commit'?[{i:1}]:[])
 }
 console.log('PASS MVCC snapshot reads and FOR UPDATE lock queue')
 // Allocate a number in a separate statement after taking the same xact lock.
 await a.query('create table allocations(n int primary key)')
 const lock = client => client.query('select pg_advisory_xact_lock($1::bigint)', [42])
 const allocate = async client => (await client.query(
   'insert into allocations select coalesce(max(n), 0) + 1 from allocations returning n'
 )).rows[0].n
 for (const action of ['commit', 'rollback']) {
   await a.query('truncate allocations')
   await Promise.all([a.query('begin'), b.query('begin')])
   await lock(a)
   let acquired = false
   const waiting = lock(b).then(() => { acquired = true })
   await delay(100)
   assert.equal(acquired, false)
   assert.equal(await allocate(a), 1)
   await a.query(action)
   await waiting
   assert.equal(await allocate(b), action === 'commit' ? 2 : 1)
   await b.query('commit')
 }
 await a.query('drop table allocations')
 console.log('PASS advisory xact lock allocation after commit and rollback')
 // Concurrent 2-transaction duplicate-key race + NOWAIT / lock_timeout (55P03)
 await a.query('begin')
 await b.query('begin')
 assert.deepEqual((await a.query('select * from poolprobe where i = 77')).rows,[])
 assert.deepEqual((await b.query('select * from poolprobe where i = 77')).rows,[])
 await a.query('insert into poolprobe values(77)')
 const raceInsert=b.query('insert into poolprobe values(77)')
 await delay(50)
 await a.query('commit')
 await assert.rejects(raceInsert,{code:'23505'})
 await b.query('rollback')
 await a.query('begin')
 await a.query('select * from poolprobe where i = 77 for update')
 await b.query('begin')
 await assert.rejects(b.query('select * from poolprobe where i = 77 for update nowait'),{code:'55P03'})
 await b.query('rollback')
 await b.query('begin')
 await b.query("set local lock_timeout = '80ms'")
 await assert.rejects(b.query('select * from poolprobe where i = 77 for update'),{code:'55P03'})
 await b.query('rollback')
 await a.query('commit')
 await a.query('delete from poolprobe where i = 77')
 console.log('PASS 2-tx duplicate race (23505), NOWAIT and lock_timeout (55P03)')
 await a.query('begin')
 await a.query('insert into poolprobe values(99)')
 await assert.rejects(a.query('select 1/0'),{code:'22012'})
 await assert.rejects(a.query('select 1'),{code:'25P02'})
 const queued=b.query('select 2 as result for update')
 await delay(80)
 const activity=await (await fetch('http://127.0.0.1:'+(process.env.UI_PORT||58008)+'/api/activity')).json()
 assert.ok(activity.clients.some(c=>c.id===a.processID&&c.state==='Failed transaction'))
 assert.ok(activity.clients.some(c=>c.id===b.processID&&c.state==='Queued'))
 await a.query('rollback')
 assert.equal((await queued).rows[0].result,2)
 await a.query('set search_path to public')
 await b.query('set search_path to pg_catalog')
 assert.equal((await a.query('show search_path')).rows[0].search_path,'public')
 assert.equal((await b.query('show search_path')).rows[0].search_path,'pg_catalog')
 await b.query('reset search_path')
 console.log('PASS error recovery, activity and session settings')
 for(const c of [a,b,a,b]){
 const n=c===a?1:2
 const result=await c.query({name:'same',text:'select $1::int + '+n+' as n',values:[3]})
 assert.equal(result.rows[0].n,3+n)
 }
 console.log('PASS named plans')
 await a.query('begin')
 await a.query('insert into poolprobe values(2)')
 await a.end()
 assert.deepEqual((await b.query('select * from poolprobe')).rows,[{i:1}])
 console.log('PASS disconnect rollback')
 const pool=new Pool({...options,max:8})
 try{
 const results=await Promise.all(Array.from({length:32},(_,i)=>pool.query('select $1::int as id',[i])))
 results.forEach((r,i)=>assert.equal(r.rows[0].id,i))
 console.log('PASS 8 clients 32 queries')
 }finally{await pool.end()}
 await b.query('drop table poolprobe')
 }finally{await a.end();await b.end()}
}



async function isolated(){
 const fs=require('node:fs'),os=require('node:os'),path=require('node:path')
 const {spawn}=require('node:child_process'),{once}=require('node:events'),net=require('node:net')
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'pogdb-pool-'))
 const sockets=[net.createServer(),net.createServer()]
 for(const s of sockets){s.listen(0,'127.0.0.1');await once(s,'listening')}
 const [port,ui]=sockets.map(s=>s.address().port)
 options.port=port
 process.env.UI_PORT=String(ui)
 fs.writeFileSync(path.join(dir,'config.toml'),'[server]\npg_port = '+port+'\nui_port = '+ui+'\n')
 await Promise.all(sockets.map(s=>new Promise(resolve=>s.close(resolve))))
 const proc=spawn(path.resolve(process.argv[2]),['up'],{env:{...process.env,POGDB_HOME:dir},stdio:'inherit'})
 const done=once(proc,'exit')
 try{
  const base='http://127.0.0.1:'+ui+'/api/'
  for(let i=0;i<900&&proc.exitCode===null;i++){
   try{if((await(await fetch(base+'health')).json()).pid===proc.pid)break}catch{}
   await delay(100)
  }
  assert.equal((await(await fetch(base+'health')).json()).pid,proc.pid)
  const run=(sql,headers={})=>fetch(base+'query',{method:'POST',headers:{'Content-Type':'application/json',...headers},body:JSON.stringify({sql})})
  assert.equal((await run('select 1')).status,403)
  const headers={'X-Pogdb-Local':'1'}
  assert.equal((await run('select 1/0',headers)).status,400)
  const result=await(await run('select 42 as n, null as empty',headers)).json()
  assert.deepEqual(result.columns,['n','empty'])
  assert.deepEqual(result.rows,[['42',null]])
  console.log('PASS Studio query, errors and origin guard')
  await main()
 }finally{
  proc.kill()
  await done
  fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
 }
}
isolated().catch(e=>{console.error(e);process.exitCode=1})
