import {parse,origin} from './policy.mjs'
const el=id=>document.getElementById(id)
const {config}=await chrome.storage.local.get('config')
const {heartbeat,offline}=await chrome.storage.session.get(['heartbeat','offline'])
el('setup').hidden=!!config
el('paired').hidden=!config
async function run(event){
  if(await chrome.runtime.sendMessage(event)) location.reload()
  else el('error').textContent='Check your code, label and connection. Is Brainz open?'
}
el('pair').onclick=()=>run({op:'pair',code:el('code').value.trim()})
if(config){
  const sites=new Set(config.resources.map(r=>r.host))
  el('state').textContent='Brain '+config.brain+' · '+(config.paused?'Paused':offline?'Offline':'Paired')+' · '+sites.size+' sites · Last connection '+(heartbeat?new Date(heartbeat).toLocaleString():'pending')
  for(const site of sites){
    const button=document.createElement('button')
    const allowed=await chrome.permissions.contains({origins:[origin(site)]})
    button.textContent=(allowed?'Forget site · ':'Revoked · ')+site
    button.onclick=()=>run({forget:site})
    el('sites').append(button)
  }
  el('pause').textContent=config.paused?'Resume':'Pause'
  for (const op of ['pause','clear','disconnect']) el(op).onclick=()=>run({op})
  el('add').onclick=async()=>{
    const link=el('link').value.trim(),ref=parse(link)
    if(!ref){el('error').textContent='Use a GitHub PR, Figma design, saved Look, dashboard or Google document link without filters.';return}
    if(await chrome.permissions.request({origins:[origin(ref.host)]})) await run({op:'add',link:'https://'+ref.host+'/'+ref.key,label:el('label').value.trim()})
  }
}
