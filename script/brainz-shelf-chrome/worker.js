import {advance,origin,parse,same} from './policy.mjs'
const {local,session} = chrome.storage
let serial = Promise.resolve(), generation = 0
const granted = host => chrome.permissions.contains({origins:[origin(host)]})
async function request(config,op,fields={}) {
  const seq = Math.max(Date.now(), (config.seq||0)+1)
  config.seq = seq
  await local.set({config})
  const result = await chrome.runtime.sendNativeMessage('app.brainz.shelf',
    {op, token:config.token, profile:config.profile, seq,...fields})
  if (!result.ok) throw Error('Unavailable')
  return result
}
async function foreground(resources) {
  const win = await chrome.windows.getLastFocused()
  if (!win.focused || win.type !== 'normal' || win.incognito || await chrome.idle.queryState(60) !== 'active') return
  const [tab] = await chrome.tabs.query({windowId:win.id,active:true})
  if (!tab || tab.incognito || tab.discarded || tab.pendingUrl || tab.status !== 'complete') return
  const ref = parse(tab.url)
  const item = resources.find(r => same(ref,r))
  if (item && await granted(item.host)) return item
}
async function reconcile(event,epoch) {
  let {config} = await local.get('config')
  if (event.op === 'pair' && !config) {
    config = {token:event.code,profile:crypto.randomUUID(),resources:[],paused:false}
    try {
      const result = await request(config,'pair')
      config.token = result.token
      config.brain = result.brain
      await local.set({config})
    } catch (error) { await local.clear(); throw error }
  }
  if (!config) return
  let {checkpoint} = await session.get('checkpoint')
  if (event.op || event.reset || event.forget) await session.remove('checkpoint')
  if (event.op === 'disconnect') {
    await request(config,'disconnect').catch(()=>{})
    await local.clear()
    await chrome.alarms.clear('heartbeat')
    for (const host of new Set(config.resources.map(r=>r.host))) await chrome.permissions.remove({origins:[origin(host)]})
    return
  }
  if (event.op === 'pause') config.paused = !config.paused
  if (event.op === 'add') {
    const ref = parse(event.link)
    if (!ref || !(await granted(ref.host)) || config.resources.length>=64 ||
        typeof event.label !== 'string' || new TextEncoder().encode(event.label).length>80 ||
        /[\x00-\x1f]|:\/\/|password|token=|secret=|bearer |ghp_|sk-/i.test(event.label)) throw Error('Invalid resource')
    config.resources = [...config.resources.filter(r=>!same(r,ref)),{...ref,label:event.label}]
  }
  for (const host of new Set(config.resources.map(r=>r.host))) {
    if (event.forget===host || !(await granted(host))) {
      config.resources = config.resources.filter(r=>r.host!==host)
      config.forget = [...new Set([...(config.forget||[]),host])]
      if (event.forget===host) await chrome.permissions.remove({origins:[origin(host)]})
      await session.remove('checkpoint')
      checkpoint = null
    }
  }
  if (event.op==='clear') config.clear=true
  await local.set({config})
  for (const site of config.forget||[]) await request(config,'forget',{site})
  config.forget=[]
  if (config.clear) {await request(config,'clear'); config.clear=false}
  await local.set({config})
  if (config.paused || !config.resources.length) {await chrome.alarms.clear('heartbeat');return}
  if (!await chrome.alarms.get('heartbeat')) await chrome.alarms.create('heartbeat',{periodInMinutes:1})
  const {session:instance,generation:scope}=await request(config,'ping')
  const active=await foreground(config.resources)
  if (generation!==epoch) return
  const continuity=checkpoint?.instance===instance && checkpoint.scope===scope && !event.reset && !event.op
  const {credit,next}=advance(checkpoint?.timer, active, Date.now(),!!event.intentional,continuity)
  if (credit && await granted(credit.host) && generation===epoch) {
    await session.remove('checkpoint')
    await request(config,'credit',{resource:credit,session:instance,generation:scope,at:Math.floor(Date.now()/1000)})
  }
  if (generation===epoch) await session.set({checkpoint:{timer:next,instance,scope},heartbeat:Date.now(),offline:false})
}
function schedule(event={}) {
  const epoch=++generation
  const task=serial.then(()=>reconcile(event,epoch))
  serial=task.catch(async()=>{await session.remove('checkpoint');await session.set({offline:true})})
  return task
}
chrome.runtime.onMessage.addListener((event,sender,respond)=>{
  if (sender.url!==chrome.runtime.getURL('popup.html')) return
  schedule(event).then(()=>respond(true),()=>respond(false))
  return true
})
chrome.tabs.onActivated.addListener(()=>schedule({intentional:true}))
chrome.tabs.onUpdated.addListener((id,change,tab)=>{if (tab.active && (change.url || change.status)) schedule()})
for (const event of [chrome.tabs.onRemoved,chrome.tabs.onReplaced,chrome.tabs.onAttached,chrome.tabs.onDetached,
    chrome.tabs.onMoved,chrome.windows.onRemoved,chrome.windows.onFocusChanged,chrome.idle.onStateChanged,
    chrome.alarms.onAlarm]) event.addListener(()=>schedule())
for (const event of [chrome.permissions.onRemoved,chrome.runtime.onStartup,chrome.runtime.onInstalled])
  event.addListener(()=>schedule({reset:true}))
