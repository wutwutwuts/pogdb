import {useState,useEffect} from 'react';
import {CopyButton,Panel} from './components/ui';
import {Console} from './Console';
export function App(){return location.protocol==='https:'?<RemoteStudio/>:<Console/>}
function RemoteStudio() {
  const [info,setInfo]=useState<{pg:number;postgres:string}>();
  const [error,setError]=useState(false);
  useEffect(()=>{
    void fetch('/api/remote').then(r=>r.json()).then(setInfo).catch(()=>setError(true));
  },[]);
  const url='postgresql://postgres@'+location.hostname+':'+info?.pg+'/postgres?sslmode=verify-full';
  return <main className="mx-auto max-w-2xl px-6 py-16 text-ink">
    <p className="mb-3 text-xs font-semibold uppercase tracking-widest text-ink-3">pogdb Studio · Remote connection</p>
    <h1 className="mb-8 break-all text-3xl font-semibold">{location.hostname}</h1>
    {error && <p>Connection details unavailable. Check sharing on the host.</p>}
    {info && <Panel title={'PostgreSQL '+info.postgres} description="Default database · TLS required">
      <div className="flex items-center gap-3 rounded-ctl bg-paper p-4">
        <code className="min-w-0 flex-1 break-all text-sm">{url}</code><CopyButton text={url}/>
      </div>
      <p className="mt-4 text-sm text-ink-2">Use the certificate from the host as sslrootcert and enter your sharing password when prompted. Manage sharing on the host machine.</p>
    </Panel>}
  </main>;
}


