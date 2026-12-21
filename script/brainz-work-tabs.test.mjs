import assert from 'node:assert/strict'
import test from 'node:test'
import {createHash} from 'node:crypto'
import {readFileSync} from 'node:fs'
import {advance,parse} from './brainz-shelf-chrome/policy.mjs'

const proto = parse('https://www.figma.com/design/abcde123/Onboarding')
const doc = parse('https://docs.google.com/document/d/abcdefgh/edit')
const report = parse('https://demo.looker.com/looks/42')
test('manifest identity, minimized resources and no implicit site access',()=>{
  const manifest = JSON.parse(readFileSync(new URL('brainz-shelf-chrome/manifest.json',import.meta.url)))
  const digest = createHash('sha256').update(Buffer.from(manifest.key,'base64')).digest('hex')
  const id = [...digest.slice(0,32)].map(c=>String.fromCharCode(97+parseInt(c,16))).join('')
  assert.equal(id,'lgmbocliiljeenbbeeccbdlkjdlapdgo')
  assert.equal(manifest.incognito,'not_allowed')
  assert.deepEqual(manifest.permissions,['nativeMessaging','storage','idle','alarms'])
  assert.equal(manifest.host_permissions,undefined)
  assert.equal(proto.key,'design/abcde123')
  assert.equal(doc.kind,'doc')
  assert.equal(report.kind,'look')
  assert.deepEqual(parse('https://github.com/Org/Repo/pull/3/files?utm_source=a#file'),{kind:'pr',host:'github.com',key:'org/repo/pull/3'})
  for(const s of ['http://github.com/a/b/pull/42','https://github.com:9443/a/b/pull/42','https://mail.google.com/mail','https://github.com/a/b/pull/42?token=abc','https://x@demo.looker.com/looks/42','https://demo.looker.com/admin','https://demo.looker.com/looks/42?filters=private','https://evil.com/looks/1','https://test.looker.com.evil.org/looks/1'])assert.equal(parse(s),undefined)
})
test('three foreground resources, short returns, dwell, idle, sleep, revoked scope',()=>{
  let previous,now=0
  function step(seconds,active,continuous=true){
    now+=seconds*1000
    const {next,credit}=advance(previous,active,now,true,continuous)
    previous=next
    return credit
  }
  assert.equal(step(0,proto),undefined)
  assert.equal(step(9,doc),undefined)
  assert.equal(step(8,proto),undefined)
  assert.deepEqual(step(11,proto),{...proto,visit:true,seconds:20,intentional:true})
  assert.equal(step(60,report).visit,false)
  assert.equal(step(20,null).visit,true)
  assert.equal(step(31,proto),undefined)
  assert.equal(step(20,proto).visit,true)
  assert.equal(step(3600,proto),undefined)
  assert.equal(step(60,null,false),undefined)
  assert.equal(step(11,null),undefined)
})

test('worker pauses, rejects private windows and drops revoked permissions without replay',async()=>{
  const event=()=>({addListener(fn){this.fn=fn}})
  const storage=()=>{
    const data={}
    return {
      async get(k){return structuredClone(k ? {[k]:data[k]} : data)},
      async set(obj){Object.assign(data,structuredClone(obj))},
      async remove(k){delete data[k]}, async clear(){for(const k in data) delete data[k]}
    }
  }
  const requests=[]
  let permission=true,incognito=false,available=true
  const link='https://demo.looker.com/looks/42'
  const actual=Date.now
  let clock=actual()
  Date.now=()=>clock
  globalThis.chrome={
    storage:{local:storage(),session:storage()},
    runtime:{
      onMessage:event(),onStartup:event(),onInstalled:event(),getURL:x=>x,
      async sendNativeMessage(host,request){
        assert.equal(host,'app.brainz.shelf')
        if(!available) throw Error('offline')
        requests.push(request)
        return {ok:true,session:'session',generation:1,token:'paired',brain:'test'}
      }
    },
    tabs:{
      onUpdated:event(),onActivated:event(),onRemoved:event(),onReplaced:event(),onAttached:event(),onDetached:event(),onMoved:event(),
      async query(){return [{active:true,status:'complete',url:link,incognito}]}
    },
    windows:{onFocusChanged:event(),onRemoved:event(),async getLastFocused(){return {id:1,type:'normal',focused:true,incognito}}},
    idle:{onStateChanged:event(),async queryState(){return 'active'}},
    alarms:{onAlarm:event(),async get(){return {}},async clear(){}},
    permissions:{onRemoved:event(),async contains(){return permission},async remove(){permission=false}}
  }
  try{
    await import('./brainz-shelf-chrome/worker.js')
    const run=(event={},seconds=0)=>new Promise(resolve=>{
      clock+=seconds*1000
      chrome.runtime.onMessage.fn(event,{url:'popup.html'},resolve)
    })
    const credits=()=>requests.filter(r=>r.op==='credit')
    assert.equal(await run({op:'pair',code:'example'}),true)
    assert.equal(await run({op:'add',link,label:'First visit'}),true)
    await run({},25)
    assert.equal(credits().length,1)
    await run({op:'pause'},30)
    await run({},60)
    incognito=true
    await run({op:'pause'})
    await run({},60)
    incognito=false
    await run({},60)
    assert.equal(credits().length,1)
    available=false
    assert.equal(await run({},60),false)
    available=true
    await run({},60)
    assert.equal(credits().length,1)
    permission=false
    await run({reset:true},60)
    assert.equal(requests.at(-1).op,'forget')
    assert.equal(credits().length,1)
    assert.deepEqual((await chrome.storage.local.get('config')).config.resources,[])
    await run({op:'disconnect'})
    assert.equal((await chrome.storage.local.get('config')).config,undefined)
  }finally{Date.now=actual;delete globalThis.chrome}
})
