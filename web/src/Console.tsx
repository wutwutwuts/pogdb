import {useEffect,useState} from 'react'
import {Activity, Database, Radio, SquareTerminal, RefreshCw, Search, Play, Cable, Pause, Clock3, Monitor} from 'lucide-react'
import {CopyButton} from './components/ui'
import {CodeEditor} from './components/CodeEditor'
import {LanScreen} from './screens/Lan'
import {Tools,manage,catalog,id,run,pages,type Status} from './Tools'
import {X,Table2} from 'lucide-react'
import './console.css'

type Client={id:number;database:string;address:string;app:string;state:string;seconds:number;queries:number}
type Data={seconds:number;clients:Client[];pg_port:number;pid:number;version:string;postgres_version:string;pglite_version:string;home:string}
type Result={columns:string[];rows:(string|null)[][];commands:string[]}
function duration(s:number){
 return [Math.floor(s/3600),Math.floor(s/60)%60,s%60].map(n=>String(n).padStart(2,'0')).join(':')
}
async function get(path:string){
 const r=await fetch('/api/'+path,{cache:'no-store',signal:AbortSignal.timeout(3500)})
 if(!r.ok)throw Error('Unavailable')
 return r.json()
}
function Query({revision,refresh}:{revision:number;refresh:()=>void}){
 const [sql,setSql]=useState("SELECT current_database(), current_user, version();")
 const [data,setData]=useState<Result>()
 const [message,setMessage]=useState('')
 const [busy,setBusy]=useState(false)
 async function run(){
  if(busy||!sql.trim())return
  setBusy(true);setMessage('');setData(undefined)
  try{
   const r=await fetch('/api/query',{method:'POST',headers:{'Content-Type':'application/json','X-Pogdb-Local':'1'},body:JSON.stringify({sql,revision})})
   if(!r.ok)throw Error(await r.text())
   setData(await r.json());refresh()
  }catch(e){setMessage(String(e))}finally{setBusy(false)}
 }
 return <section className="query">
  <div className="tools"><h1>SQL editor</h1><button className="run" onClick={run} disabled={busy||!sql.trim()}><Play/>{busy?'Running…':'Run SQL'}</button><kbd>Ctrl + Enter</kbd></div>
  <CodeEditor height="32vh" value={sql} onChange={setSql} onRun={run}/>
  <div className="tools"><strong>Results</strong>{data?.commands.join(' · ')}<span className="push">First 500 rows · One session per run</span></div>
  {message && <pre role="alert">{message}</pre>}
  {data && <div className="gridscroll"><table><thead><tr>{data.columns.map((c,i)=><th key={i}>{c}</th>)}</tr></thead><tbody>{data.rows.map((r,i)=><tr key={i}>{r.map((c,j)=><td key={j}>{c??<i>NULL</i>}</td>)}</tr>)}</tbody></table></div>}
 </section>
}

export function Console({remote=false}:{remote?:boolean}){
 const [route,setRoute]=useState(location.hash.slice(2)||'overview')
 const [tabs,setTabs]=useState<string[]>(['overview'])
 const [status,setStatus]=useState<Status>()
 const [lan,setLan]=useState({mdnsName:'',enabled:false})
 const [tables,setTables]=useState<string[][]>([])
 const [needle,search]=useState('')
 const [problem,warn]=useState('')
 const [treeCycle,refreshTree]=useState(0)
 const [screen,encoded]=route.split('?')
 const relation=encoded?new URLSearchParams(encoded).get('table')??'':''
 const allItems=[['overview','Activity',Activity],['sql','SQL editor',SquareTerminal],...pages,['lan','LAN sharing',Radio]] as const
 const items=allItems.filter(([key])=>!remote||['overview','sql','schema','data','extensions','transfer','migrations'].includes(key))
 const page=items.some(p=>p[0]===screen)?screen:'overview'
 function title(key:string){
  const [k,params]=key.split('?')
  return new URLSearchParams(params).get('table')?.replaceAll('"','')||items.find(p=>p[0]===k)?.[1]||'Activity'
 }
 useEffect(()=>{
  function sync(){const key=location.hash.slice(2)||'overview';setRoute(key);setTabs(t=>t.includes(key)?t:[...t,key]);setDetails(false)}
  sync();window.addEventListener('hashchange',sync)
  return ()=>window.removeEventListener('hashchange',sync)
 },[])
 useEffect(()=>{
  let live=true
  manage().then(s=>{if(live)setStatus(s)}).catch(e=>warn(String(e)))
  if(remote)return ()=>{live=false}
  function refresh(){void get('lan').then(r=>{if(live)setLan({enabled:r.enabled,mdnsName:r.host.slice(0,-6)})}).catch(()=>{})}
  refresh();const timer=setInterval(refresh,4000)
  window.addEventListener('lanchange',refresh)
  return ()=>{live=false;clearInterval(timer);window.removeEventListener('lanchange',refresh)}
 },[])
 const scope=status?.workspace+'/'+status?.branch
 useEffect(()=>{
  if(!status)return
  let live=true
  warn('')
  run(catalog).then(r=>{if(live)setTables(r.rows as string[][])}).catch(e=>{if(live)warn(String(e))})
  return ()=>{live=false}
 },[scope,treeCycle])
 function update(next:Status){
  setStatus(next)
  if(scope!==next.workspace+'/'+next.branch){setTables([]);setTabs(['overview',route])}
  refreshTree(c=>c+1)
 }
 function close(key:string){
  const rest=tabs.filter(t=>t!==key)
  setTabs(rest)
  if(route===key)location.hash='/'+rest.at(-1)
 }
 const shown=tables.filter(t=>t.join('.').toLowerCase().includes(needle.toLowerCase()))


 const [data,setData]=useState<Data>()
 const [offline,setOffline]=useState(false)
 const [details,setDetails]=useState(false)
 const [paused,setPaused]=useState(false)
 const [cycle,setCycle]=useState(0)
 const [filter,setFilter]=useState('')
 const [state,setState]=useState('All states')
 const [stamp,setStamp]=useState('')
 useEffect(()=>{
  let live=true,timer:number
  async function refresh(){
   try{
    const [health,activity]=await Promise.all([get('health'),get('activity')])
    if(live){setData({...health,...activity});setOffline(false);setStamp(new Date().toLocaleTimeString())}
   }catch{if(live)setOffline(true)}
   if(live&&!paused) timer=window.setTimeout(refresh,2000)
  }
  void refresh()
  return ()=>{live=false;window.clearTimeout(timer)}
 },[paused,cycle])
 const rows=data?.clients??[]
 const visible=rows.filter(c=>(state==='All states'||state===c.state)&&[c.database,c.app,c.address,c.id].join(' ').toLowerCase().includes(filter.toLowerCase()))
 const database=status ? status.workspace+(status.branch==='main'?'':'~'+status.branch) : 'postgres'
 const url=data?'postgresql://postgres@127.0.0.1:'+data.pg_port+'/'+database+'?sslmode=disable':''

 return <div className="console">
  <header className="bar"><div className="brand"><img src="/favicon.svg" alt="" width="24"/>pogdb <span>Studio</span></div>
  <button className="details" aria-expanded={details} onClick={()=>setDetails(!details)}>Browse</button>
  <nav>{tabs.map(t=><div key={t} className={route===t?'chosen':''}><a href={'#/'+t} aria-current={route===t?'page':undefined}>{title(t)}</a>{t!=='overview'&&<button aria-label={'Close '+title(t)} onClick={()=>close(t)}><X/></button>}</div>)}</nav>
  <div className="push">{data&&!remote&&<CopyButton showLabel text={url} label="Copy URL"/>}</div></header>
  <div className="body">
   <aside className={details?"expanded":""}>
    <div className="machine"><Monitor/><strong>{remote?location.hostname:lan.mdnsName?lan.mdnsName+'.local':'Local machine'}</strong></div>
    <div className="health"><span className={'dot '+(offline?'down':'')}/>{offline?'Disconnected':!data?'Connecting…':paused?'Polling paused':'Running'}</div>
    <div className="tree">
    {items.slice(0,2).map(([key,label,Icon])=><a key={key} href={'#/'+key} className={page===key?'selected':''}><Icon/>{label}</a>)}
    <div className="treehead"><strong>Database</strong><button aria-label="Reload tables" onClick={()=>refreshTree(n=>n+1)}><RefreshCw/></button></div>
    <label><Search/><input placeholder="Search tables" value={needle} onChange={e=>search(e.target.value)}/></label>
    {status&&<details open><summary><Database/>{status.ephemeral?'Ephemeral':scope}</summary>
    {[...new Set(shown.map(t=>t[0]))].map(schema=><details open key={schema}><summary>{schema}</summary>{shown.filter(t=>t[0]===schema).map(t=>{
      const name=t.map(id).join('.')
      const link='data?table='+encodeURIComponent(name)
      return <a key={link} className={route===link?'selected':''} href={'#/'+link}><Table2/>{t[1]}</a>
    })}</details>)}
    {!shown.length&&<small>{needle?'No matches':'No user tables'}</small>}</details>}
    {items.slice(2).map(([key,label,Icon])=><a key={key} href={'#/'+key} className={page===key&&!relation?'selected':''}><Icon/>{label}</a>)}
    </div>
   </aside>
   <main>
   {problem&&<p role="alert">{problem}</p>}
   {page==='overview'&&data&&<div className="machineinfo"><span><i className="dot"/>PostgreSQL {data.postgres_version}</span><span>{remote?location.hostname:'127.0.0.1'}:{data.pg_port}</span><span>PID {data.pid}</span><span>Uptime {duration(data.seconds)}</span>{!remote&&<a href="#/lan">LAN {lan.enabled?'on':'off'}</a>}</div>}
   {status&&pages.some(p=>p[0]===page)&&<Tools key={route+status.revision} relation={relation} page={page} status={status} update={update}/>}

    {offline&&<p role="alert">Cannot reach PogDB. Check that pogdb is running. Displayed data may be stale.</p>}
    {page==='overview'&&<section className="activity">
     <div className="tools"><h1>Connections <span>{rows.length}</span></h1>
      <button className="push" onClick={()=>setPaused(!paused)}>{paused?<Play/>:<Pause/>}{paused?'Resume':'Pause'}</button>
      <button aria-label="Refresh" title="Refresh now" onClick={()=>setCycle(c=>c+1)}><RefreshCw/></button></div>
     <div className="tools filters"><label><Search/><input aria-label="Filter connections" placeholder="Filter connections" value={filter} onChange={e=>setFilter(e.target.value)}/></label>
      <select aria-label="Connection state" value={state} onChange={e=>setState(e.target.value)}>{['All states','Running','Idle','In transaction','Failed transaction','Queued','Extended query'].map(v=><option key={v}>{v}</option>)}</select></div>
     <div className="gridscroll"><table><thead><tr>{['ID','Database','Application','Client address','State','Batches','Connected for'].map(v=><th key={v}>{v}</th>)}</tr></thead>
      <tbody>{visible.map(c=><tr key={c.id}><td>{c.id}</td><td>{c.database}</td><td>{c.app||'Unnamed client'}</td><td>{c.address}</td><td><span className="dot" data-state={c.state}/>{c.state}</td><td>{c.queries}</td><td>{duration(c.seconds)}</td></tr>)}</tbody></table>
      {!visible.length&&<div className="empty"><Cable/><strong>{!data?'Waiting for pogdb':rows.length?'No matching connections':'No clients connected'}</strong>
      {data&&!rows.length&&<><p>Connect your app or open a session in psql.</p><div><code>psql -h 127.0.0.1 -p {data.pg_port} -U postgres</code><CopyButton text={'psql -h 127.0.0.1 -p '+data.pg_port+' -U postgres'}/></div></>}
      {rows.length>0&&<button onClick={()=>{setState('All states');setFilter('')}}>Clear filters</button>}</div>}
     </div>
     <footer><Clock3/>{paused?'Paused':'Updated'} {stamp}<span className="push">{rows.filter(c=>c.state==='Queued').length} queued</span></footer>
    </section>}
    <div hidden={page!=='sql'}>{status&&<Query key={status.revision} revision={status.revision} refresh={()=>refreshTree(n=>n+1)}/>}</div>
    {page==='lan'&&<div className="sharing"><LanScreen/></div>}
   </main>
  </div>
 </div>
}





