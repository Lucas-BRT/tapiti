// Smoke test of the unified GPUI WebAssembly `/lab` in headless Firefox over WebDriver BiDi.
//   node scripts/lab-smoke.mjs [url]        default: http://127.0.0.1:3000/lab
// Checks that GPUI boots cleanly, generates a valid floor via the Web Worker, handles size/parameter
// edits and validation errors, runs a 40-floor benchmark, mounts the synced 3D wgpu canvas, and redirects `/en/lab`.
import { spawn } from 'node:child_process'
import { freshProfile } from './firefox-profile.mjs'

const url = process.argv[2] ?? 'http://127.0.0.1:3000/lab'
const port = 9333
const profile = freshProfile('lab')
const firefox = spawn('firefox', ['--headless', '--no-remote', '--profile', profile, `--remote-debugging-port=${port}`], { stdio: 'ignore' })
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

let ws
for (let i = 0; i < 60 && !ws; i++) {
  try {
    ws = await new Promise((resolve, reject) => {
      const socket = new WebSocket(`ws://127.0.0.1:${port}/session`)
      socket.onopen = () => resolve(socket)
      socket.onerror = reject
    })
  } catch { await sleep(500) }
}
if (!ws) { firefox.kill(); console.error('could not reach Firefox'); process.exit(2) }

let id = 0
const waiting = new Map()
const logs = []
ws.onmessage = ({ data }) => {
  const message = JSON.parse(data)
  if (message.id && waiting.has(message.id)) waiting.get(message.id)(message)
  else if (message.method === 'log.entryAdded' && message.params.level === 'error') logs.push(message.params.text)
}
const send = (method, params = {}) => new Promise((resolve) => { const n = ++id; waiting.set(n, resolve); ws.send(JSON.stringify({ id: n, method, params })) })

await send('session.new', { capabilities: {} })
await send('session.subscribe', { events: ['log.entryAdded'] })
const { result: { contexts: [{ context }] } } = await send('browsingContext.getTree', {})
await send('browsingContext.setViewport', { context, viewport: { width: 1440, height: 900 } })
await send('browsingContext.navigate', { context, url, wait: 'complete' })
const resize = (width, height) => send('browsingContext.setViewport', { context, viewport: { width, height } })
const run = async (body) => {
  const { result } = await send('script.evaluate', { expression: `(async () => { ${body} })()`, target: { context }, awaitPromise: true })
  return result.type === 'exception' ? `EXCEPTION ${result.exceptionDetails.text}` : result.result?.value
}
const until = async (body, ms = 25000) => {
  for (let t = 0; t < ms; t += 250) {
    if (await run(body)) return true
    await sleep(250)
  }
  return false
}

let failed = 0
const report = (name, pass, value) => {
  if (!pass) failed++
  console.log(`${pass ? 'ok  ' : 'FAIL'} ${name}${pass ? '' : `: ${JSON.stringify(value)}`}`)
}

const booted = await until('return !!window.__tapitiLab && window.__tapitiLab.state().hasFloor === true && window.__tapitiLab.state().valid === true')
report('GPUI workbench boots and generates valid floor', booted, await run('return JSON.stringify(window.__tapitiLab?.state?.())'))

await run('window.__tapitiLab.setSize(3)')
const largeOk = await until('const s = window.__tapitiLab.state(); return s.size === "large" && !s.busy && s.hasFloor')
report('size switch works (large)', largeOk, await run('return JSON.stringify(window.__tapitiLab?.state?.())'))

const paramErr = await run('return window.__tapitiLab.setParam("cols", 9)')
report('valid parameter edit is counted', paramErr === '' && (await run('return window.__tapitiLab.state().changedCount')) >= 1, paramErr)

const badErr = await run('return window.__tapitiLab.setParam("rows", 999)')
report('invalid parameter value is refused', typeof badErr === 'string' && badErr.length > 0, badErr)

await run('window.__tapitiLab.runBench40()')
const benchOk = await until('return /invalid of 40/.test(window.__tapitiLab.state().perfStatus ?? "")', 25000)
report('40-floor benchmark completes in worker', benchOk, await run('return window.__tapitiLab?.state?.().perfStatus'))

await run('window.__tapitiLab.setView3d(true)')
const drew3d = await until('const s = window.__tapitiLab.state(); return s.view3d === true && s.drawCalls3d > 0', 15000)
report('3D wgpu view renders floor', drew3d, await run('return JSON.stringify(window.__tapitiLab?.state?.())'))

await run('window.__tapitiLab.setView3d(false)')
await sleep(400)
const left3d = await run('return window.__tapitiLab.state().view3d === false && getComputedStyle(document.getElementById("tapiti-3d-canvas")).display === "none"')
report('leaving 3D hides synced canvas', left3d === true, left3d)

await resize(390, 844)
await sleep(400)
report('no horizontal scroll at 390px', (await run('return document.documentElement.scrollWidth <= document.documentElement.clientWidth')) === true, 'overflow')

const moved = await fetch(new URL('/en/lab', url), { redirect: 'manual' })
report('/en/lab redirects to /lab', moved.status === 308 && new URL(moved.headers.get('location'), url).pathname === '/lab', moved.status)

if (logs.length) { failed++; console.log('FAIL console errors:', logs) }
ws.close()
firefox.kill()
process.exit(failed ? 1 : 0)
