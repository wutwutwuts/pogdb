import {useState,useEffect} from 'react'
import {CodeEditor} from './components/CodeEditor'
import {formatBytes} from './lib/format'
import {Boxes,Table2,GitBranch,History,Folder,ScrollText,FileUp,Settings,Stethoscope,Puzzle,Database} from 'lucide-react'

export const pages=[
 ['schema','Schema',Boxes],['data','Table data',Table2],['workspaces','Workspaces',Folder],['snapshots','Snapshots',History],['branches','Branches',GitBranch],['migrations','Migrations',Database],['extensions','Extensions',Puzzle],['transfer','Import & export',FileUp],['logs','Logs',ScrollText],['doctor','Doctor',Stethoscope],['settings','Settings',Settings]
] as const
export type Status={revision:number;workspace:string;branch:string;ephemeral:boolean;workspaces:string[];branches:string[];snapshots:string[];bytes:number;ui:number;pg:number}
type Grid={columns:string[];rows:(string|null)[][];commands?:string[]}
type Event={time:number;client:number;event:string}
async function post<T>(path:string,data:object):Promise<T>{
 const r=await fetch('/api/'+path,{method:'POST',headers:{'Content-Type':'application/json','X-Pogdb-Local':'1'},body:JSON.stringify(data)})
 if(!r.ok)throw Error((await r.text())||r.statusText)
 return r.json()
}
export const manage=(action='status',fields={})=>post<Status>('manage',{action,...fields})
export const run=(sql:string,revision?:number)=>post<Grid>('query',{sql,revision})
export const id=(s:string)=>'"'+s.replaceAll('"','""')+'"'
const val=(s:string)=>"E'"+s.replaceAll('\\','\\\\').replaceAll("'","''")+"'"
export const catalog="select schemaname,tablename from pg_catalog.pg_tables where schemaname not in ('pg_catalog','information_schema') and schemaname not like 'pg_%' order by 1,2"
function download(name:string,text:string){
 const a=document.createElement('a')
 a.href=URL.createObjectURL(new Blob([text],{type:'application/json'}))
 a.download=name;a.click();setTimeout(()=>URL.revokeObjectURL(a.href),1000)
}
export function Tools({page,status,update,relation}:{relation:string;page:string;status:Status;update:(s:Status)=>void}){
 const run=(sql:string)=>post<Grid>('query',{sql,revision:status.revision})
 const [section,selectSection]=useState(page==='schema'?'Columns':'Data')
 const [result,setResult]=useState<Grid>()
 const [tables,setTables]=useState<string[][]>([])
 const [choice,choose]=useState(relation)
 const [view,setView]=useState('Table')
 const [filter,setFilter]=useState('')
 const [search,setSearch]=useState('')
 const [offset,setOffset]=useState(0)
 const [notice,tell]=useState('')
 const [error,fail]=useState('')
 const [busy,setBusy]=useState(false)
 const [name,setName]=useState('')
 const [script,setScript]=useState('')
 const [pg,setPg]=useState(status.pg)
 const [ui,setUi]=useState(status.ui)
 const title=pages.find(p=>p[0]===page)?.[1]
 const storage=['branches','snapshots','workspaces'].includes(page)
 const browse=['data','schema','transfer'].includes(page)
 const table=tables.find(t=>t.map(id).join('.')===choice)
 const collection=page==='branches'?['main',...status.branches]:page==='snapshots'?status.snapshots:status.workspaces
 const active=page==='workspaces'?status.workspace:page==='branches'?status.branch:''
 async function load(){
  if(storage){update(await manage());return}
  if(browse){
   const list=(await run(catalog)).rows as string[][]
   setTables(list)
   const target=list.find(t=>t.map(id).join('.')===choice)??list[0]
   if(!target){setResult(undefined);return}
   const relation=target.map(id).join('.')
   if(!choice)choose(relation);else if(choice!==relation)throw Error('Table no longer exists. Refresh the sidebar.')
   if(page==='transfer')return
   if(section==='Indexes'){setResult(await run('select indexname,indexdef from pg_indexes where schemaname='+val(target[0])+' and tablename='+val(target[1])))}
   else if(section==='Constraints'){setResult(await run('select conname, pg_get_constraintdef(oid) from pg_constraint where conrelid='+val(relation)+'::regclass'))}
   else if(section==='Columns'){
    setResult(await run("select column_name as name, data_type as type, is_nullable as nullable, column_default as default_value from information_schema.columns where table_schema="+val(target[0])+" and table_name="+val(target[1])+" order by ordinal_position"))
   }else{
    setResult(await run('select t.ctid::text,t.xmin::text,row_to_json(t)::text,t.* from only '+relation+' t '+(search?'where strpos(lower(row_to_json(t)::text),lower('+val(search)+'))>0 ':'')+'order by t.ctid limit 100 offset '+offset))
   }
  }
  if(page==='extensions')setResult(await run('select name,default_version,installed_version,comment from pg_available_extensions order by name'))
  if(page==='migrations'){
   const exists=(await run("select to_regclass('public.pogdb_migrations')")).rows[0][0]
   setResult(exists?await run('select name,applied_at,sql from public.pogdb_migrations order by applied_at desc'):{columns:['name','applied_at','sql'],rows:[]})
  }
  if(page==='logs'){
   const events=await post<Event[]>('manage',{action:'logs'})
   setResult({columns:['Time','Client ID','Event'],rows:events.map(e=>[new Date(e.time).toLocaleTimeString(),e.client?String(e.client):'—',e.event])})
  }
  if(page==='doctor'){
   const h=await (await fetch('/api/health')).json()
   const db=(await run('select current_database(),current_user,version()')).rows[0]
   setResult({columns:['Check','Result'],rows:[['SQL connection',db[0]],['User',db[1]],['Engine',db[2]],['Runtime files',h.artifacts_installed?'Installed':'Missing'],['Studio assets',String(h.studio_assets)],['Database image',status.ephemeral?'In memory':formatBytes(status.bytes)],['Home',h.home]]})
  }
 }
 async function perform(action:()=>Promise<unknown>,message=''){
  setBusy(true);fail('');tell('')
  try{await action();tell(message)}catch(e){fail(String(e))}finally{setBusy(false)}
 }
 useEffect(()=>{void perform(load)},[choice,offset,search,section])
 async function change(action:string,n:string){
  if(action==='restore'&&!confirm('Replace this database with '+n+'? A safety snapshot will be created first.'))return
  const next=await manage(action,{name:n,revision:status.revision})
  update(next);setName('')
 }
 async function execute(sql:string){
  const r=await run(sql)
  if(r.commands?.some(c=>/^(UPDATE|DELETE) 0$/.test(c)))throw Error('Row changed. Refresh before editing again.')
  await load()
 }
 async function edit(index:number,column:number){
  if(!result)return
  const row=result.rows[index]
  const where=' where ctid='+val(row[0]!)+' and xmin::text='+val(row[1]!)
  if(column<0){
   if(confirm('Delete this row?'))await execute('delete from only '+choice+where)
   return
  }
  const value=prompt('Edit '+result.columns[column]+' · enter \\N for NULL',row[column]??'\\N')
  if(value!==null)await execute('update only '+choice+' set '+id(result.columns[column])+'='+(value==='\\N'?'NULL':val(value))+where)
 }
 async function insert(text:string){
  const objects=JSON.parse(text)
  const rows=Array.isArray(objects)?objects:[objects]
  if(!rows.length)throw Error('No rows')
  const statements=rows.map(row=>{
   if(!row||typeof row!=='object'||Array.isArray(row))throw Error('Expected JSON objects')
   const keys=Object.keys(row)
   const values=keys.map(k=>row[k]===null?'NULL':val(typeof row[k]==='object'?JSON.stringify(row[k]):String(row[k])))
   return 'insert into '+choice+(keys.length?' ('+keys.map(id).join(',')+') values ('+values.join(',')+')':' default values')
  })
  await execute(statements.join(';'))
 }
 async function migrate(){
  if(!name.trim()||!script.trim())throw Error('Enter a name and SQL')
  if(!confirm('Apply migration to '+status.workspace+' / '+status.branch+'?'))return
  await execute('begin;create table if not exists public.pogdb_migrations(name text primary key, applied_at timestamptz default now(), sql text);insert into public.pogdb_migrations(name,sql) values ('+val(name)+','+val(script)+');'+script+'\n;commit;')
  setName('');setScript('')
 }
 const data=(page==='data'||page==='schema')&&section==='Data'
 return <section className="work">
 <div className="tools"><h1>{browse&&choice?choice.replaceAll('"',''):title}</h1><button className="push" disabled={busy} onClick={()=>void perform(load)}>{busy?'Working…':'Refresh'}</button></div>
 {error&&<p role="alert">{error}</p>}{notice&&<p role="status">{notice}</p>}
 <fieldset disabled={busy}>
 {storage&&<>
 <p>{status.ephemeral?'Restart without --ephemeral for persistent storage.':'Active database · '+status.workspace+' / '+status.branch+' · '+formatBytes(status.bytes)}</p>
 {!status.ephemeral&&<>
 <form onSubmit={e=>{e.preventDefault();void perform(()=>change(page==='branches'?'branch':page==='snapshots'?'snapshot':'create',name))}}>
 <input aria-label="Name" required pattern="[a-z0-9_\-]{1,48}" placeholder="Name" value={name} onChange={e=>setName(e.target.value)}/>
 <button className="primary">{page==='branches'?'Branch from current':page==='snapshots'?'Save snapshot':'New workspace'}</button></form>
 {collection.map(n=><div className="item" key={n}><code>{n}</code>{active===n?<strong>Active</strong>:<button onClick={()=>void perform(()=>change(page==='branches'?'checkout':page==='snapshots'?'restore':'open',n))}>{page==='snapshots'?'Restore':'Open'}</button>}</div>)}
 {!collection.length&&<p>No {title?.toLowerCase()} yet.</p>}</>}</>}
 {browse&&page!=='transfer'&&table&&<div className="sections">{['Data','Columns','Indexes','Constraints'].map(s=><button key={s} aria-pressed={section===s} onClick={()=>{setResult(undefined);selectSection(s)}}>{s}</button>)}</div>}
 {data&&table&&<form onSubmit={e=>{e.preventDefault();setOffset(0);setSearch(filter)}}><input className="find" value={filter} onChange={e=>setFilter(e.target.value)} placeholder="Find text in row JSON"/><button type="button" onClick={()=>{setSearch('');setFilter('');setOffset(0)}}>Reset</button><button className="primary">Find</button><select aria-label="View" value={view} onChange={e=>setView(e.target.value)}><option>Table</option><option>JSON</option><option>List</option></select></form>}
 {browse&&<div className="line"><select aria-label="Table" value={choice} onChange={e=>{choose(e.target.value);setOffset(0);setResult(undefined)}}>{tables.map(t=><option key={t.map(id).join('.')} value={t.map(id).join('.')}>{t.join('.')}</option>)}</select>
 {!tables.length&&!busy&&<a href="#/sql">Create a table in SQL editor</a>}
 {data&&table&&<><button onClick={()=>{const text=prompt('Insert row as JSON','{}');if(text)void perform(()=>insert(text))}}>Insert row</button><button disabled={!offset} onClick={()=>setOffset(offset-100)}>Previous</button><span>Page {offset/100+1}</span><button disabled={result?.rows.length!==100} onClick={()=>setOffset(offset+100)}>Next</button></>}
 </div>}
 {page==='transfer'&&<>
 <p>Export a table as JSON, append JSON rows or run a trusted SQL script. Imports use the Studio request limit of 2 MiB.</p>
 <button disabled={!table} onClick={()=>void perform(async()=>{const r=await run("select coalesce(json_agg(t),'[]')::text from "+choice+" t");download(table![1]+'.json',r.rows[0][0]!)})}>Export JSON</button>
 <input type="file" accept=".sql,.json" onChange={e=>{const file=e.target.files?.[0];if(!file)return;e.target.value='';if(confirm('Import '+file.name+' into the active database?'))void perform(async()=>{const text=await file.text();if(file.name.endsWith('.sql'))await run(text);else{if(!table)throw Error('Select a table');await insert(text)}},'Import completed')}}/></>}
 {page==='migrations'&&<><p>Use SQL without transaction control. Applied scripts are recorded in public.pogdb_migrations.</p>
 <input placeholder="Migration name" value={name} onChange={e=>setName(e.target.value)}/>
 <CodeEditor height="180px" value={script} onChange={setScript}/>
 <button className="primary" onClick={()=>void perform(migrate)}>Apply migration</button></>}
 {page==='settings'&&<form onSubmit={e=>{e.preventDefault();void perform(async()=>update(await manage('settings',{pg,ui})),'Saved. Restart pogdb to apply the new ports.')}}>
 <label>PostgreSQL port <input type="number" min="1" max="65535" value={pg} onChange={e=>setPg(Number(e.target.value))}/></label>
 <label>Studio port <input type="number" min="1" max="65535" value={ui} onChange={e=>setUi(Number(e.target.value))}/></label>
 <button className="primary">Save for next launch</button></form>}
 {data&&table&&<p>Select a cell to edit it. Changes are saved immediately.</p>}
 {data&&result&&view!=='Table'&&<div>{result.rows.map((r,i)=><pre key={i}>{view==='JSON'?JSON.stringify(JSON.parse(r[2]!),null,2):result.columns.slice(3).map((c,j)=>c+'   '+(r[j+3]??'NULL')).join('\n')}</pre>)}</div>}
 {result&&(!data||view==='Table')&&<div className="gridscroll"><table><thead><tr>{result.columns.slice(data?3:0).map((c,i)=><th key={i}>{c}</th>)}{(data||page==='extensions')&&<th>Actions</th>}</tr></thead>
 <tbody>{result.rows.map((row,i)=><tr key={i}>{row.slice(data?3:0).map((v,j)=><td key={j}>{data?<button className="cell" onClick={()=>void perform(()=>edit(i,j+3))}>{v??<i>NULL</i>}</button>:v??'—'}</td>)}
 {data&&<td><button onClick={()=>void perform(()=>edit(i,-1))}>Delete</button></td>}
 {page==='extensions'&&<td><button onClick={()=>{const verb=row[2]?'DROP':'CREATE';if(confirm(verb+' EXTENSION '+row[0]+'?'))void perform(()=>execute(verb+' EXTENSION '+id(row[0]!)))}}>{row[2]?'Remove':'Install'}</button></td>}</tr>)}</tbody></table>
 {!result.rows.length&&<p>No rows.</p>}</div>}
 </fieldset></section>
}


