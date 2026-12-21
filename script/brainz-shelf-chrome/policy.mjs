// Neither the raw URL nor the browser title crosses this boundary.
export function parse(raw) {
  let url
  try { url = new URL(raw) } catch { return }
  if (url.protocol !== 'https:' || url.username || url.password || url.port ||
      /[@\\\s]/.test(raw) || [...url.searchParams.keys()].some(k => !/^utm_(source|medium|campaign|content)$/.test(k))) return
  const host = url.hostname
  if (url.hash && host !== 'github.com') return
  const path = url.pathname.replace(/\/$/, '')
  if (/\/(login|billing|password|medical|payments?|admin|banking|settings|finance)(\/|$)/i.test(path)) return
  let m, kind, key
  if (host === 'github.com' && (m = path.match(/^\/([\w-]+\/[\w.-]+\/pull\/[1-9]\d*)(?:\/(?:files|checks|commits))?$/))) {
    kind = 'pr'
    key = m[1].toLowerCase()
  } else if (host === 'docs.google.com' && (m = path.match(/^\/((?:document|presentation|spreadsheets)\/d\/[\w-]{8,120})(?:\/(?:edit|view|preview))?$/))) {
    kind = 'doc'
    key = m[1]
  } else if (host === 'www.figma.com' && (m = path.match(/^\/(?:file|proto|design)\/([\w-]{6,120})(?:\/[\w-]+)?$/))) {
    kind = 'prototype'
    key = 'design/' + m[1]
  } else if (/^[a-z0-9-]+\.looker\.com$/.test(host) && (m = path.match(/^\/(looks|dashboards)\/([1-9]\d*)$/))) {
    kind = m[1] === 'looks' ? 'look' : 'report'
    key = path.slice(1)
  } else return
  return {host, kind, key}
}

export const origin = host => 'https://' + host + '/*'
export const same = (a,b) => !!a && !!b && a.host === b.host && a.key === b.key && a.kind === b.kind

// One foreground interval, at most three recently interrupted visits. No time
// while away, asleep, on an uncommitted URL or between browser sessions.
export function advance(previous, active, now, intentional, continuity = true) {
  const elapsed = now - (previous?.at ?? now)
  const valid = continuity && elapsed >= 0 && elapsed <= 70000
  const recent = valid ? (previous?.recent || []).filter(v => now - v.left < 30000) : []
  let prior = valid ? previous?.active : null
  let credit
  if (prior) {
    prior = {...prior, ms: prior.ms + elapsed}
    const seconds = Math.floor(prior.ms / 1000)
    if (seconds >= 20 || (prior.mature && seconds)) {
      credit = {...prior.resource, seconds: Math.min(75, seconds), visit: !prior.mature,
        intentional: !prior.mature && prior.intentional}
      prior.ms %= 1000
      prior.mature = true
    }
    if (!same(prior.resource,active)) recent.unshift({...prior,left:now})
  }
  const current = active && (same(prior?.resource, active) ? prior :
    recent.find(v => same(v.resource,active)) || {resource:active, ms:0, intentional, mature:false})
  return {credit, next:{at:now,active:current || null,recent:recent.filter(v => !same(v.resource,active)).slice(0,3)}}
}
