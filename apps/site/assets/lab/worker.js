// Dedicated Web Worker running `tapiti-wasm` (`tapiti_worker.wasm`) off the UI thread.
// Handles floor generation, multi-floor campaigns, Seed Explorer batches, and benchmarks.

import init, {
  stage_json,
  campaign_json,
  explore_floors_json,
  bench,
} from '/lab/pkg/tapiti.js'

const ready = init()

self.onmessage = async ({ data }) => {
  const { kind, id } = data
  try {
    await ready
    if (kind === 'generate') {
      const payload = stage_json(data.seed, data.paramsJson)
      self.postMessage({ kind, id, payload })
    } else if (kind === 'campaign') {
      const payload = campaign_json(data.seed, data.paramsJson)
      self.postMessage({ kind, id, payload })
    } else if (kind === 'explore_floors') {
      const payload = explore_floors_json(data.paramsJson, data.from, data.count)
      self.postMessage({ kind, id, payload })
    } else if (kind === 'bench') {
      const payload = bench(data.size, data.from, data.count)
      self.postMessage({ kind, id, payload })
    }
  } catch (error) {
    self.postMessage({ kind, id, error: String(error) })
  }
}
