// Read-only, one monotonic clock for all node callbacks. Keep header time separate.
import { performance } from 'node:perf_hooks'
import { once } from 'node:events'
import { setTimeout as wait } from 'node:timers/promises'

const [duration, ...ports] = process.argv.slice(2).map(Number)
if (!Number.isSafeInteger(duration) || duration < 1 || duration > 86400 ||
    ports.length < 2 || new Set(ports).size !== ports.length ||
    ports.some(p => !Number.isInteger(p) || p < 1 || p > 65535)) {
  throw Error('usage: node t13_exec_watch.mjs SECONDS LOCAL_JSON_PORT LOCAL_JSON_PORT ...')
}
const now = () => Math.floor(performance.now() * 1000)
const write = (event, data = {}, us = now()) =>
  console.log(JSON.stringify({event, us, ...data}))
let closing = false
function fault(reason) {
  if (!closing) {
    write('fault', {reason: String(reason)})
    process.exit(1)
  }
}
async function connect(port) {
  const ws = new WebSocket('ws://127.0.0.1:' + port)
  const pending = new Map()
  let id = 0
  ws.addEventListener('close', () => fault('connection lost ' + port))
  ws.addEventListener('error', () => fault('websocket error ' + port))
  ws.addEventListener('message', event => {
    const us = now()
    const msg = JSON.parse(event.data)
    if (msg.error) return fault(msg.error.message)
    if (pending.has(msg.id)) {
      pending.get(msg.id)(msg.params)
      pending.delete(msg.id)
      return
    }
    if (!['blockAdded', 'BlockAdded', 'blockAddedNotification'].includes(msg.method)) {
      return fault('unexpected notification')
    }
    const b = msg.params.BlockAdded?.block ?? msg.params.block ?? msg.params
    const h = b.header
    write('block', {port, hash:h.hash, algo:h.powAlgoId, daa:h.daaScore, timestamp:h.timestamp,
      txids:b.verboseData?.transactionIds?.slice(1) ?? null}, us)
  })
  await once(ws, 'open', {signal: AbortSignal.timeout(5000)})
  function rpc(method, params = {}) {
    return new Promise(resolve => {
      const key = ++id
      const timeout = setTimeout(() => fault('timeout ' + port + ' ' + method), 7000)
      pending.set(key, result => { clearTimeout(timeout); resolve(result) })
      ws.send(JSON.stringify({id:key, method, params}))
    })
  }
  const info = await rpc('getBlockDagInfo')
  if (!/^devnet(-[0-9]+)?$/.test(info.network)) throw Error('requires a local Devnet')
  const {id:subscription} = await rpc('subscribe', {BlockAdded:{}})
  if (subscription == null) throw Error('missing subscription')
  write('ready', {port, network:info.network, sink:info.sink, subscription})
  return {ws, async sample() {
    const [d,r] = await Promise.all([rpc('getBlockDagInfo'), rpc('getPalwRoundLane',{executionsLimit:16})])
    write('state', {port, network:d.network, sink:d.sink, daa:d.virtualDaaScore,
      blocks:d.blockCount, open:r.open, span:r.span, width:r.permitsPerRound, round:r.round,
      permits:r.permits.length, next:r.nextRoundPermits, accepted:r.health?.acceptedTotal,
      refused:r.health?.refusedTotal, since:r.health?.ledgerSinceMs, executions:r.executionsTotal,
      tickets:r.recentExecutions.map(t=>[t.span,t.tickets,t.ticketsSpent])})
  }}
}
const readers = await Promise.all(ports.map(connect))
const sample = () => Promise.all(readers.map(r=>r.sample()))
await sample()
const start = now()
write('start', {ports, duration, wallMs:Date.now()}, start)
const deadline = start + duration * 1e6
while (now() < deadline) {
  await wait(Math.min(3000, Math.max(1, Math.ceil((deadline - now()) / 1000))))
  if (now() < deadline) await sample()
}
write('end', {wallMs:Date.now()})
await sample()
closing = true
readers.forEach(r=>r.ws.close())
