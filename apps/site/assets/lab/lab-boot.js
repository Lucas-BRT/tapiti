// Boots the unified GPUI WebAssembly workbench (`tapiti_lab.wasm`) with a live
// streaming download progress bar and exposes a lightweight `window.__tapitiLab`
// bridge for automated Firefox smoke tests.

import init, {
  run_lab,
  lab_state_json,
  lab_set_size,
  lab_set_param,
  lab_set_view_3d,
  lab_run_bench_40,
} from '/lab/pkg/tapiti_lab.js'

const loading = document.getElementById('lab-loading')
const loadingText = document.getElementById('lab-loading-text')
const progressBar = document.getElementById('lab-progress-bar')

function setProgress(pct, label) {
  if (progressBar) progressBar.style.width = `${Math.max(4, Math.min(100, pct))}%`
  if (loadingText && label) loadingText.textContent = label
}

async function fetchWasmWithProgress(url) {
  const res = await fetch(url)
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} fetching ${url}`)
  }
  const total = Number(res.headers.get('content-length') || 0)
  if (!res.body || !total) {
    setProgress(55, 'Downloading Tapiti workbench…')
    return await res.arrayBuffer()
  }
  const reader = res.body.getReader()
  const chunks = []
  let loaded = 0
  while (true) {
    const { done, value } = await reader.read()
    if (done) break
    chunks.push(value)
    loaded += value.byteLength
    const pct = Math.round((loaded / total) * 85)
    const mbLoaded = (loaded / (1024 * 1024)).toFixed(1)
    const mbTotal = (total / (1024 * 1024)).toFixed(1)
    setProgress(pct, `Downloading Tapiti workbench… ${mbLoaded} / ${mbTotal} MB`)
  }
  const merged = new Uint8Array(loaded)
  let offset = 0
  for (const chunk of chunks) {
    merged.set(chunk, offset)
    offset += chunk.byteLength
  }
  return merged.buffer
}

async function boot() {
  try {
    setProgress(8, 'Downloading Tapiti workbench…')
    const wasmBytes = await fetchWasmWithProgress('/lab/pkg/tapiti_lab_bg.wasm')
    setProgress(92, 'Compiling WebAssembly…')
    await init({ module_or_path: wasmBytes })
    setProgress(98, 'Starting GPU viewport…')
    run_lab()
    window.__tapitiLab = {
      state: () => JSON.parse(lab_state_json()),
      setSize: (n) => lab_set_size(n),
      setParam: (path, val) => lab_set_param(path, JSON.stringify(val)),
      setView3d: (on) => lab_set_view_3d(Boolean(on)),
      runBench40: () => lab_run_bench_40(),
    }
    if (loading) loading.hidden = true
  } catch (err) {
    console.error('Failed to boot Tapiti GPUI workbench:', err)
    if (loadingText) {
      loadingText.textContent = `Could not start WebAssembly workbench: ${err}`
    } else if (loading) {
      loading.textContent = `Could not start WebAssembly workbench: ${err}`
    }
  }
}

boot()
