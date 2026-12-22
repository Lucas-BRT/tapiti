//! Browser host implementation of [`tapiti_ui::WorkbenchHost`].
//!
//! Runs floor generation, campaigns, Seed Explorer batches, and benchmarks inside a dedicated
//! Web Worker (`/lab/pkg/worker.js` loading `tapiti-wasm`), keeping the single-threaded GPUI
//! WASM canvas at 60fps with zero `COOP`/`COEP` headers and zero `unsafe` code.

#[cfg(target_family = "wasm")]
mod imp {
    use js_sys::{Array, Object, Reflect, Uint8Array};
    use serde::Deserialize;
    use serde_json::json;
    use std::cell::RefCell;
    use std::sync::Arc;
    use tapiti_core::campaign::Campaign;
    use tapiti_core::generate::Floor;
    use tapiti_core::metrics::{Metrics, metrics_of};
    use tapiti_core::params::{Params, Size};
    use tapiti_mesh::{MeshOptions, build_floor_mesh};
    use tapiti_ui::history::FavoriteEntry;
    use tapiti_ui::permalink::{PermalinkState, decode_query, encode_query};
    use tapiti_ui::{
        BenchmarkKind, ExplorerCard, GeneratedPayload, HostEvent, Timings, WorkbenchHost, timed,
    };
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::prelude::*;

    const FAV_KEY: &str = "tapiti.v02.favorites";

    #[derive(Deserialize)]
    struct StageAnswer {
        floor: Floor,
        violations: Vec<String>,
        draws: u32,
        metrics: Metrics,
        ms: f64,
        metrics_ms: f64,
    }

    #[derive(Deserialize)]
    struct ExploreAnswer {
        seed: u32,
        valid: bool,
        floor: Floor,
        metrics: Metrics,
    }

    #[derive(Deserialize)]
    struct BenchAnswer {
        invalid: usize,
        ms: f64,
    }

    #[derive(Default)]
    struct WebRuntime {
        worker: Option<web_sys::Worker>,
        on_message: Option<Closure<dyn FnMut(web_sys::MessageEvent)>>,
        events: Vec<HostEvent>,
        pending_size: Option<(u64, Size, u32)>,
        pending_bench: Option<(u64, BenchmarkKind)>,
    }

    thread_local! {
        static RUNTIME: RefCell<WebRuntime> = RefCell::new(WebRuntime::default());
    }

    fn push_event(ev: HostEvent) {
        RUNTIME.with(|rt| rt.borrow_mut().events.push(ev));
    }

    fn ensure_worker() -> Option<web_sys::Worker> {
        RUNTIME.with(|rt| {
            let mut r = rt.borrow_mut();
            if let Some(w) = &r.worker {
                return Some(w.clone());
            }
            let opts = web_sys::WorkerOptions::new();
            opts.set_type(web_sys::WorkerType::Module);
            let worker = web_sys::Worker::new_with_options("/lab/pkg/worker.js", &opts).ok()?;
            let on_msg =
                Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|ev| handle_worker_message(&ev));
            worker.set_onmessage(Some(on_msg.as_ref().unchecked_ref()));
            r.on_message = Some(on_msg);
            r.worker = Some(worker.clone());
            Some(worker)
        })
    }

    fn terminate_worker() {
        RUNTIME.with(|rt| {
            let mut r = rt.borrow_mut();
            if let Some(w) = r.worker.take() {
                w.terminate();
            }
            r.on_message = None;
        });
    }

    #[expect(
        clippy::too_many_lines,
        reason = "dispatches all worker response variants into HostEvent"
    )]
    fn handle_worker_message(ev: &web_sys::MessageEvent) {
        let data = ev.data();
        let kind = Reflect::get(&data, &JsValue::from_str("kind"))
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "work_id is a small monotonic u64 sent as JS number"
        )]
        let id = Reflect::get(&data, &JsValue::from_str("id"))
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as u64;
        if let Some(err) = Reflect::get(&data, &JsValue::from_str("error"))
            .ok()
            .and_then(|v| v.as_string())
        {
            match kind.as_str() {
                "generate" | "campaign" => push_event(HostEvent::Generated {
                    work_id: id,
                    result: Err(err),
                }),
                "explore_floors" => push_event(HostEvent::ExplorerBatch {
                    batch_id: id,
                    cards: Vec::new(),
                }),
                _ => push_event(HostEvent::Status(format!("Worker error: {err}"))),
            }
            return;
        }
        let payload = Reflect::get(&data, &JsValue::from_str("payload"))
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();

        match kind.as_str() {
            "generate" => {
                let (size, fallback_seed) = RUNTIME.with(|rt| {
                    rt.borrow()
                        .pending_size
                        .filter(|(wid, _, _)| *wid == id)
                        .map_or((Size::Small, 1), |(_, s, seed)| (s, seed))
                });
                let result = serde_json::from_str::<StageAnswer>(&payload)
                    .map_err(|e| format!("Decode floor failed: {e}"))
                    .map(|ans| {
                        let (mesh, mesh_ms) =
                            timed(|| build_floor_mesh(&ans.floor, &MeshOptions::default()));
                        let phases = ans
                            .floor
                            .phases
                            .iter()
                            .map(|(n, ms)| format!("{n} {ms:.1} ms"))
                            .collect::<Vec<_>>()
                            .join(" · ");
                        let seed = ans.floor.seed;
                        GeneratedPayload {
                            floor: Arc::new(ans.floor),
                            mesh: Arc::new(mesh),
                            campaign: None,
                            metrics: ans.metrics,
                            violations: ans.violations,
                            draws: ans.draws,
                            timings: Timings {
                                generation: ans.ms,
                                metrics: ans.metrics_ms,
                                mesh: mesh_ms,
                            },
                            size,
                            seed: if seed == 0 { fallback_seed } else { seed },
                            phases,
                        }
                    });
                push_event(HostEvent::Generated {
                    work_id: id,
                    result: result.map(Box::new),
                });
            }
            "campaign" => {
                let (size, seed) = RUNTIME.with(|rt| {
                    rt.borrow()
                        .pending_size
                        .filter(|(wid, _, _)| *wid == id)
                        .map_or((Size::Small, 1), |(_, s, seed)| (s, seed))
                });
                let result = serde_json::from_str::<Campaign>(&payload)
                    .map_err(|e| format!("Decode campaign failed: {e}"))
                    .and_then(|camp| {
                        let first = camp
                            .floors
                            .first()
                            .cloned()
                            .ok_or_else(|| "Empty campaign".to_string())?;
                        let (metrics, metrics_ms) = timed(|| metrics_of(&first));
                        let (mesh, mesh_ms) =
                            timed(|| build_floor_mesh(&first, &MeshOptions::default()));
                        let phases = first
                            .phases
                            .iter()
                            .map(|(n, ms)| format!("{n} {ms:.1} ms"))
                            .collect::<Vec<_>>()
                            .join(" · ");
                        let violations = camp.violations.clone();
                        Ok(GeneratedPayload {
                            floor: Arc::new(first),
                            mesh: Arc::new(mesh),
                            campaign: Some(Arc::new(camp)),
                            metrics,
                            violations,
                            draws: 1,
                            // The worker does not time campaigns.
                            timings: Timings {
                                generation: 0.0,
                                metrics: metrics_ms,
                                mesh: mesh_ms,
                            },
                            size,
                            seed,
                            phases,
                        })
                    });
                push_event(HostEvent::Generated {
                    work_id: id,
                    result: result.map(Box::new),
                });
            }
            "explore_floors" => {
                let cards = serde_json::from_str::<Vec<ExploreAnswer>>(&payload)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|c| ExplorerCard {
                        seed: c.seed,
                        valid: c.valid,
                        floor: Arc::new(c.floor),
                        metrics: c.metrics,
                    })
                    .collect();
                push_event(HostEvent::ExplorerBatch {
                    batch_id: id,
                    cards,
                });
            }
            "bench" => {
                let bench_kind = RUNTIME.with(|rt| {
                    rt.borrow()
                        .pending_bench
                        .filter(|(wid, _)| *wid == id)
                        .map_or(BenchmarkKind::Forty, |(_, k)| k)
                });
                let summary = serde_json::from_str::<BenchAnswer>(&payload).map_or_else(
                    |e| format!("Benchmark decode error: {e}"),
                    |ans| match bench_kind {
                        BenchmarkKind::Forty => format!(
                            "Average: {:.2} ms per map · {} invalid of 40 (WASM worker).",
                            ans.ms / 40.0,
                            ans.invalid
                        ),
                        BenchmarkKind::Batch => format!(
                            "800 maps in {:.0} ms · {} invalid (WASM worker).",
                            ans.ms, ans.invalid
                        ),
                    },
                );
                push_event(HostEvent::Benchmark {
                    work_id: id,
                    summary,
                });
            }
            _ => {}
        }
    }

    fn post_json(msg: &serde_json::Value) {
        let Some(worker) = ensure_worker() else {
            push_event(HostEvent::Status("Web Worker unavailable.".into()));
            return;
        };
        if let Ok(raw) = serde_json::to_string(msg)
            && let Ok(js_obj) = js_sys::JSON::parse(&raw)
        {
            let _ = worker.post_message(&js_obj);
        }
    }

    /// Zero-sized browser host backed by `thread_local!` Web Worker state (`Send + Sync`, zero `unsafe`).
    #[derive(Clone, Copy, Debug, Default)]
    pub(crate) struct WebHost;

    impl WorkbenchHost for WebHost {
        fn is_web(&self) -> bool {
            true
        }

        fn worker_threads(&self) -> usize {
            1
        }

        fn start_generate(&self, work_id: u64, size: Size, seed: u32, params: Params) {
            RUNTIME.with(|rt| {
                rt.borrow_mut().pending_size = Some((work_id, size, seed));
            });
            let Ok(params_json) = serde_json::to_string(&params) else {
                push_event(HostEvent::Generated {
                    work_id,
                    result: Err("Failed to serialize Λ.".into()),
                });
                return;
            };
            let kind = if params.campaign.floors > 1 {
                "campaign"
            } else {
                "generate"
            };
            post_json(&json!({
                "kind": kind,
                "id": work_id,
                "seed": seed,
                "paramsJson": params_json,
            }));
        }

        fn cancel_generate(&self) {
            let wid = RUNTIME.with(|rt| rt.borrow().pending_size.map(|(w, _, _)| w));
            terminate_worker();
            if let Some(work_id) = wid {
                push_event(HostEvent::Cancelled { work_id });
            }
        }

        fn start_explorer(&self, batch_id: u64, params: Params, from_seed: u32, count: u32) {
            let Ok(params_json) = serde_json::to_string(&params) else {
                return;
            };
            post_json(&json!({
                "kind": "explore_floors",
                "id": batch_id,
                "paramsJson": params_json,
                "from": from_seed,
                "count": count,
            }));
        }

        fn start_benchmark(&self, work_id: u64, size: Size, kind: BenchmarkKind) {
            RUNTIME.with(|rt| {
                rt.borrow_mut().pending_bench = Some((work_id, kind));
            });
            let count = match kind {
                BenchmarkKind::Forty => 40u32,
                BenchmarkKind::Batch => 800u32,
            };
            post_json(&json!({
                "kind": "bench",
                "id": work_id,
                "size": (size as u32) + 1,
                "from": 1,
                "count": count,
            }));
        }

        fn request_open_json(&self) {
            let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
                return;
            };
            let Ok(el) = doc.create_element("input") else {
                return;
            };
            let Ok(input) = el.dyn_into::<web_sys::HtmlInputElement>() else {
                return;
            };
            input.set_type("file");
            input.set_accept(".json,application/json");
            let input_clone = input.clone();
            let on_change = Closure::once(move |_ev: web_sys::Event| {
                let Some(file) = input_clone.files().and_then(|l| l.get(0)) else {
                    return;
                };
                let name = file.name();
                let Ok(reader) = web_sys::FileReader::new() else {
                    return;
                };
                let reader_clone = reader.clone();
                let on_load = Closure::once(move |_ev: web_sys::Event| {
                    if let Ok(res) = reader_clone.result()
                        && let Some(text) = res.as_string()
                    {
                        push_event(HostEvent::FileOpened { name, text });
                    }
                });
                reader.set_onload(Some(on_load.as_ref().unchecked_ref()));
                on_load.forget();
                let _ = reader.read_as_text(&file);
            });
            input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
            on_change.forget();
            input.click();
        }

        fn request_save_file(&self, suggested_name: &str, mime: &str, _ext: &str, bytes: Vec<u8>) {
            let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
                return;
            };
            let arr = Uint8Array::from(bytes.as_slice());
            let parts = Array::of1(&arr.into());
            let bag = web_sys::BlobPropertyBag::new();
            bag.set_type(mime);
            let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag)
            else {
                return;
            };
            let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
                return;
            };
            if let Ok(el) = doc.create_element("a")
                && let Ok(a) = el.dyn_into::<web_sys::HtmlAnchorElement>()
            {
                a.set_href(&url);
                a.set_download(suggested_name);
                a.click();
            }
            let _ = web_sys::Url::revoke_object_url(&url);
        }

        fn load_favorites(&self) -> Vec<FavoriteEntry> {
            web_sys::window()
                .and_then(|w| w.local_storage().ok().flatten())
                .and_then(|s| s.get_item(FAV_KEY).ok().flatten())
                .and_then(|raw| serde_json::from_str::<Vec<FavoriteEntry>>(&raw).ok())
                .unwrap_or_default()
        }

        fn save_favorites(&self, favorites: &[FavoriteEntry]) {
            if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten())
                && let Ok(raw) = serde_json::to_string(favorites)
            {
                let _ = storage.set_item(FAV_KEY, &raw);
            }
        }

        fn read_initial_permalink(&self) -> Option<PermalinkState> {
            let search = web_sys::window()?.location().search().ok()?;
            decode_query(&search)
        }

        fn sync_permalink(&self, state: &PermalinkState) {
            let Some(win) = web_sys::window() else { return };
            let Ok(hist) = win.history() else { return };
            let url = format!("?{}", encode_query(state));
            let _ = hist.replace_state_with_url(&Object::new().into(), "", Some(&url));
        }

        fn lab_base_url(&self) -> String {
            web_sys::window()
                .and_then(|w| w.location().origin().ok())
                .unwrap_or_else(|| "https://tapiti.lucasbrt.dev".into())
        }

        fn navigate(&self, url: &str) {
            if let Some(win) = web_sys::window() {
                let _ = win.location().set_href(url);
            }
        }

        fn poll_events(&self) -> Vec<HostEvent> {
            RUNTIME.with(|rt| std::mem::take(&mut rt.borrow_mut().events))
        }
    }
}

#[cfg(target_family = "wasm")]
pub(crate) use imp::WebHost;
