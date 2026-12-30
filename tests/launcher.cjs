const assert = require('node:assert/strict')
const fs = require('node:fs')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')
const { spawn, execFileSync } = require('node:child_process')
const { once } = require('node:events')
const { setTimeout: delay } = require('node:timers/promises')
const { randomBytes } = require('node:crypto')

async function main() {
  if (process.platform !== 'win32') return
  const exe = path.resolve(process.argv[2])
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb-menu-'))
  const env = {...process.env, POGDB_HOME:home}
  const sockets = [net.createServer(),net.createServer()]
  for (const socket of sockets) {
    socket.listen(0,'127.0.0.1')
    await once(socket,'listening')
  }
  const [pg,ui] = sockets.map(s=>s.address().port)
  await Promise.all(sockets.map(s=>new Promise(resolve=>s.close(resolve))))
  fs.writeFileSync(path.join(home,'config.toml'),'[server]\npg_port='+pg+'\nui_port='+ui+'\n')
  const url = 'http://127.0.0.1:'+ui+'/api/'
  async function api(route, body) {
    const r = await fetch(url+route, body && {method:'POST',body:JSON.stringify(body),
      headers:{'content-type':'application/json','x-pogdb-local':'1'}})
    if (!r.ok) throw Error(await r.text())
    return r.json()
  }
  const secret=randomBytes(22).toString('hex')
  for (const restart of [false,true]) {
    const child=spawn(exe,[],{env,stdio:'pipe'})
    const done=once(child,'exit')
    let output=''
    const append=chunk=>{output+=chunk}
    child.stdout.on('data',append)
    child.stderr.on('data',append)
    async function waitFor(text) {
      for(let i=0;i<600 && child.exitCode===null;i++) {
        if(output.includes(text)){output='';return}
        await delay(100)
      }
      throw Error('Missing prompt '+text+' '+output.replaceAll(secret,'[redacted]'))
    }
    const send=text=>child.stdin.write(text+'\n')
    try {
      await waitFor('Share LAN')
      assert.equal((await api('health')).pid,child.pid)
      const initial=await api('lan')
      assert.equal(initial.enabled,false)
      assert.equal(initial.workspace,'default')
      assert.equal(initial.saved.user,null)
      if (!restart) {
        execFileSync(exe,['create','helpdesk'],{env})
        await api('lan',{action:'rename',name:'menu-'+process.pid})
      }
      send('1')
      await waitFor('Local only.')
      send('2')
      await waitFor('Workspace [')
      send('2')
      if (!restart) {
        await waitFor('Private IPv4 address')
        send('1\ndev\ny\n'+secret+'\ny\ny')
      } else {
        await waitFor('Share with these settings')
        assert.equal((await api('lan')).enabled,false)
        send('')
      }
      await waitFor('Sharing helpdesk / main as dev')
      const state=await api('lan')
      assert.ok(state.enabled && state.tls && state.saved.remember)
      assert.equal(state.ip,initial.addresses[0])
      assert.equal(state.workspace,'helpdesk')
      assert.equal(state.password,null)
      assert.ok((await api('lan',{action:'credentials'})).password===secret)
      assert.ok(!fs.readFileSync(path.join(home,'workspaces','helpdesk','lan.json'),'utf8').includes(secret))
      send('s')
      await waitFor('Local only.')
      assert.equal((await api('lan')).enabled,false)
      console.log('PASS no-argument menu, private start, LAN selection, protected credentials, restart='+restart)
    } finally {child.kill(); await done}
  }
  fs.rmSync(home,{recursive:true,force:true,maxRetries:3})
}
main().catch(e=>{console.error(e);process.exitCode=1})
