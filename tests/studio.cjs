const assert=require('node:assert/strict')
const delay=ms=>new Promise(r=>setTimeout(r,ms))
async function isolated(){
 const fs=require('node:fs'),os=require('node:os'),path=require('node:path')
 const {spawn}=require('node:child_process'),{once}=require('node:events'),net=require('node:net')
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'pogdb-pool-'))
 const sockets=[net.createServer(),net.createServer()]
 for(const s of sockets){s.listen(0,'127.0.0.1');await once(s,'listening')}
 const [port,ui]=sockets.map(s=>s.address().port)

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
  await exercise(base)
 }finally{
  proc.kill()
  await done
  fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
 }
}
isolated().catch(e=>{console.error(e);process.exitCode=1})

async function exercise(base){
 async function post(path,obj){
   const r=await fetch(base+path,{method:'POST',headers:{'Content-Type':'application/json','X-Pogdb-Local':'1'},body:JSON.stringify(obj)})
   if(!r.ok)throw Error(await r.text())
   return r.json()
 }
 const sql=async sql=>(await post('query',{sql})).rows
 const batch=await post('query',{multiple:true,sql:'select 42 as a;select generate_series(1,501) as b;select 1 where false'})
 assert.deepEqual(batch.results[0].rows,[['42']])
 assert.equal(batch.results[1].rows.length,500)
 assert.equal(batch.results[1].total,501)
 assert.equal(batch.results[2].total,0)
 const large=await post('query',{multiple:true,rowLimit:10000,sql:'select generate_series(1,10001)'})
 assert.equal(large.results[0].total,10001)
 assert.equal(large.results[0].rows.length,10000)
 const runId=require('node:crypto').randomUUID()
 const running=post('query',{multiple:true,runId,sql:'select pg_sleep(10)'}).catch(e=>e)
 await delay(400)
 const cancelled=await fetch(base+'query',{method:'POST',headers:{'Content-Type':'application/json','X-Pogdb-Local':'1'},body:JSON.stringify({runId,cancel:true})})
 assert.equal(cancelled.status,204)
 assert.match((await running).message,/57014/)
 assert.deepEqual(await sql('select 42'),[['42']])
 console.log('PASS multi-statement results, row limit and cancellation')
 const manage=(action,name)=>post('manage',{action,name})
 await assert.rejects(manage('branch','../escape'))
 await sql("create table example (id int primary key, data text); insert into example values (1,'first')")
 await manage('snapshot','start')
 await manage('branch','feature')
 await sql('update example set id=2')
 await manage('checkout','feature')
 assert.deepEqual(await sql('select * from example'),[['1','first']])
 await manage('checkout','main')
 assert.deepEqual(await sql('select * from example'),[['2','first']])
 const status=await manage('restore','start')
 assert.equal(status.snapshots.length,2)
 assert.deepEqual(await sql('select * from example'),[['1','first']])
 console.log('PASS branch isolation, snapshot and restore')
 await manage('create','second')
 await manage('open','second')
 assert.deepEqual(await sql("select to_regclass('public.example')"),[[null]])
 await manage('open','default')
 assert.deepEqual(await sql('select * from example'),[['1','first']])
 assert.ok((await manage('logs')).length)
 console.log('PASS workspaces and logs')
 console.log(await sql('select name from pg_available_extensions limit 8'))
 const available=await sql("select name from pg_available_extensions where name <> 'plpgsql' order by name")
 assert.ok(available.length>=25)
 for(const [name] of available)await sql('create extension if not exists "' +name.replaceAll('"','""')+'"')
 await sql("create index sample_bloom on example using bloom (id);select * from example tablesample system_rows(1);select * from example tablesample system_time(1)")
 await sql("select * from pg_visibility_map('example');select * from pg_freespace('example')")
 await sql("select ts_lexize('intdict','1234'),ts_lexize('xsyn','word'),'1 .. 2'::seg,'9780306406157'::isbn13,42::lo")
 console.log('PASS extension installs and smoke queries',available.length)
 console.log(await sql('select ctid::text,xmin::text,* from only public.example order by ctid limit 100'))
 console.log(await sql("select column_name from information_schema.columns where table_name='example'"))

}


