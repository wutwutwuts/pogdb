import { useEffect, useRef, useState } from 'react';
import { Eye, EyeOff, Radio, RefreshCcw, WifiOff } from 'lucide-react';
import { Badge, Button, CopyButton, Panel, PageHeader } from '../components/ui';

type Status = {
  workspace: string; revision: number;
  saved?: {ip:string|null; user:string|null; tls:boolean|null; remember:boolean};
  host: string; default: string; enabled: boolean; addresses: string[]; ip: string | null;
  tls: boolean | null; default_tls: boolean; user: string;
  pg: number; ui: number; certificate: string | null; fingerprint: string | null; password: string | null; error: string;
};
type Peer = {host: string; ip: string; port: number; studio?: number};

function Value({label, text}: {label:string; text:string}) {
  return <div className="flex items-center gap-3 border-b border-line py-3 last:border-0">
    <div className="min-w-0 flex-1"><div className="mb-1 text-xs text-ink-3">{label}</div>
      {text.startsWith('https://')?<a className="break-all text-sm underline" href={text} target="_blank" rel="noopener noreferrer">{text}</a>:<code className="break-all text-sm text-ink">{text}</code>}</div>
    <CopyButton text={text} />
  </div>;
}

export async function request(url:string, body?:object) {
  const response = await fetch(url, body ? {
    method: 'POST', headers: {'Content-Type':'application/json','X-Pogdb-Local':'1'}, body:JSON.stringify(body),
  } : {cache:'no-store'});
  if (!response.ok) throw Error((await response.text()) || 'Open LAN sharing in the local pogdb daemon.');
  return response.json();
}

export function LanScreen({database="postgres"}:{database?:string}) {
  const [status,setStatus] = useState<Status>();
  const [draft,setDraft] = useState<string>();
  const [ip,setIp] = useState('');
  const [customUser,setCustomUser] = useState('');
  const [customPass,setCustomPass] = useState('');
  const [showCustomPass,setShowCustomPass] = useState(false);
  const [useTls,setUseTls] = useState(true);
  const [remember,setRemember] = useState(false);
  const [reuse,setReuse] = useState(false);
  const loaded = useRef<string>('');
  const [busy,setBusy] = useState(false);
  const [error,setError] = useState('');
  const [peers,setPeers] = useState<Peer[]>();
  const [scanning,setScanning] = useState(false);
  useEffect(()=>{
    let live=true;
    async function refresh(){
      try {
        const next:Status=await request('/api/lan');
        const key = next.revision+'-'+next.enabled+'-'+JSON.stringify(next.saved);
        if(live && loaded.current !== key){
          loaded.current=key;
          setIp(next.saved?.ip ?? '');
          setCustomUser(next.saved?.user ?? '');
          setUseTls(next.saved?.tls ?? next.default_tls);
          setRemember(!!next.saved?.remember);
          setReuse(!!next.saved?.remember);
          setCustomPass('');
          setShowCustomPass(false);
        }
        if(live) setStatus(old=>({...next,password:next.enabled && old?.fingerprint===next.fingerprint ? old.password : null}));
      } catch(e){if(live){setStatus(undefined); setError(String(e))}}
    }
    if(!busy) void refresh();
    const timer=window.setInterval(()=>{if(!busy) void refresh()},4000);
    return ()=>{live=false;window.clearInterval(timer)};
  },[busy]);

  async function change(action:string, fields:object={}){
    setBusy(true);setError('');
    try {
      setStatus(await request('/api/lan',{action,...fields}));
      loaded.current='';
      setCustomPass('');
      setDraft(undefined);
      window.dispatchEvent(new Event('lanchange'));
    }catch(e){setError(String(e))}
    finally{setBusy(false)}
  }
  async function scan(){
    setScanning(true);setError('');
    try{setPeers(await request('/api/lan/discover'))}
    catch(e){setError(String(e))}
    finally{setScanning(false)}
  }
  const s=status;
  const selected = s?.addresses.includes(ip) ? ip : s?.addresses[0];
  const field='rounded-ctl border border-line bg-paper px-3 py-2 text-sm text-ink';
  return <>
    <PageHeader title="LAN sharing"
      description="Share the active database on a trusted network. Local connections keep their usual address."
      actions={s && <Badge tone={s.enabled?'ok':'neutral'}>{s.enabled?'Sharing':'Private'}</Badge>} />
    {(error || s?.error) && <p role="alert" className="mb-4 rounded-ctl border border-line p-4 text-sm text-ink">{error || s?.error}</p>}
    {s && <div className="grid gap-5 lg:grid-cols-2">
      <Panel title="This machine" description="The hostname is saved between launches. Sharing starts off each time.">
        <Value label="Network hostname" text={s.host}/>
        {!s.enabled && <form className="my-4 flex flex-wrap items-center gap-2" onSubmit={e=>{e.preventDefault(); void change('rename',{name:draft ?? s.host.slice(0,-6)})}}>
          <input aria-label="Hostname" className={field+' min-w-0 flex-1'} maxLength={63} value={draft ?? s.host.slice(0,-6)} onChange={e=>setDraft(e.target.value)} placeholder={s.default}/>
          <span className="text-sm text-ink-3">.local</span>
          <Button type="submit" disabled={busy}>Save</Button>
          <Button disabled={busy} onClick={()=>void change('rename',{name:''})}>Reset</Button>
        </form>}
        <Value label="Local database" text={'postgresql://postgres@127.0.0.1:'+s.pg+'/'+encodeURIComponent(database)+'?sslmode=disable'}/>
        {s.enabled && <>
          <Value
            label={s.tls ? 'PostgreSQL · verify with the downloaded certificate' : 'PostgreSQL · local dev (no TLS)'}
            text={'postgresql://'+encodeURIComponent(s.user)+'@'+s.host+':'+s.pg+'/'+encodeURIComponent(database)+'?sslmode='+(s.tls?'verify-full':'disable')}
          />
          <Value label="Studio · HTTPS" text={'https://'+s.host+':'+s.ui}/>
          <Value label="Studio · IPv4 fallback" text={'https://'+s.ip+':'+s.ui}/>
        </>}
      </Panel>
      <Panel title={s.enabled?'Access details':'Network access'} description="Anyone with the password has full database access and uses the same transaction queue.">
        {s.enabled ? <>
          <p className="text-sm text-ink-2">Studio uses a self-signed HTTPS certificate. Compare its SHA-256 fingerprint with the host before signing in as <code className="text-ink">{s.user}</code>. Use the IPv4 link if .local does not resolve.</p>
          {s.fingerprint && <Value label="SHA-256 fingerprint" text={s.fingerprint}/>}
          <div className="my-4 flex flex-wrap items-center gap-3">
            {s.certificate && <a className="text-sm underline" download={s.host+'.crt'} href={'data:application/x-pem-file;charset=utf-8,'+encodeURIComponent(s.certificate)}>Download certificate</a>}
            <Button disabled={busy} onClick={()=>s.password?setStatus({...s,password:null}):void change('credentials')}>{s.password?'Hide password':'Show password'}</Button>
          </div>
          {s.password && <Value label="Password" text={s.password}/>}
          <Button variant="danger" icon={<WifiOff/>} disabled={busy} onClick={()=>void change('off')}>Stop sharing</Button>
        </> : <>
          <label className="mt-2 flex flex-col gap-2 text-sm text-ink-2">Private IPv4 address
            <select className={field} value={selected ?? ''} onChange={e=>setIp(e.target.value)}>
              {s.addresses.map(addr=><option key={addr}>{addr}</option>)}
            </select>
          </label>
          <label className="mt-3 flex flex-col gap-2 text-sm text-ink-2">Username (optional)
            <input type="text" className={field} maxLength={63} value={customUser} onChange={e=>{setCustomUser(e.target.value);setReuse(false)}} placeholder="postgres"/>
          </label>
          <label className="mt-3 flex flex-col gap-2 text-sm text-ink-2">Password (optional)
            <div className="flex items-center gap-2">
              <input
                type={showCustomPass ? 'text' : 'password'}
                className={field + ' min-w-0 flex-1'}
                maxLength={256}
                value={customPass}
                onChange={e=>{setCustomPass(e.target.value);setReuse(false)}}
                placeholder={reuse?"Using saved password":"Leave blank to generate a random password"}
              />
              <Button
                type="button"
                aria-label={showCustomPass ? 'Hide password' : 'Show password'}
                aria-pressed={showCustomPass}
                icon={showCustomPass ? <EyeOff/> : <Eye/>}
                onClick={()=>setShowCustomPass(v=>!v)}
              >
                {showCustomPass ? 'Hide' : 'Show'}
              </Button>
            </div>
          </label>
          <label className="mt-3 flex items-center gap-2 text-sm text-ink-2">
            <input type="checkbox" checked={useTls} onChange={e=>setUseTls(e.target.checked)}/>
            Require TLS for PostgreSQL
          </label>
          {s.saved && <label className="mt-3 flex items-center gap-2 text-sm text-ink-2">
            <input type="checkbox" checked={remember} onChange={e=>{setRemember(e.target.checked);if(!e.target.checked)setReuse(false)}}/>
            Remember password for {s.workspace} on this Windows account
          </label>}
          <p className="my-4 text-sm text-ink-2">{selected?(useTls?'PostgreSQL and Studio will require TLS and your password.':'Studio uses HTTPS. PostgreSQL traffic and passwords are unencrypted.'):'Connect to a private IPv4 network to share.'}</p>
          <Button icon={<Radio/>} variant="primary" disabled={!selected||busy||draft!==undefined} onClick={()=>void change('on',{ip:selected,tls:useTls,user:customUser,password:customPass,remember,reuse,revision:s.revision})}>Start sharing</Button>
          {draft!==undefined && <p className="mt-2 text-xs text-ink-3">Save or reset the hostname first.</p>}
        </>}
      </Panel>
      <Panel className="lg:col-span-2" title="Nearby machines" description="Scan for pogdb over mDNS. Check the machine name and certificate with its owner."
        actions={<Button loading={scanning} icon={<RefreshCcw/>} onClick={()=>void scan()}>Scan network</Button>}>
        {peers?.filter(p=>p.ip!==s.ip||p.port!==s.pg).map(p=><div key={p.host+p.ip}>
          <Value label={p.host+' · '+p.ip} text={'postgresql://postgres@'+p.host+':'+p.port+'/postgres?sslmode=verify-full'}/>
          {p.studio && <Value label="Studio" text={'https://'+p.host+':'+p.studio}/>}
        </div>)}
        {peers && !peers.some(p=>p.ip!==s.ip||p.port!==s.pg) && <p className="text-sm text-ink-3">No other machines found. Check sharing and multicast access.</p>}
      </Panel>
    </div>}
  </>;
}


