//! Native OS host implementation of [`tapiti_ui::WorkbenchHost`]:
//! OS worker threads + Rayon parallelism, `rfd` file dialogs, and disk-persisted favorites.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapiti_core::campaign::generate_campaign;
use tapiti_core::cancel::Cancel;
use tapiti_core::generate::{Floor, GenerationEvent};
use tapiti_core::metrics::{Metrics, metrics_of};
use tapiti_core::par;
use tapiti_core::params::{Params, Size, params_of_size};
use tapiti_core::stage;
use tapiti_mesh::{FloorMesh, MeshOptions, build_floor_mesh};
use tapiti_ui::history::FavoriteEntry;
use tapiti_ui::{
    BenchmarkKind, ExplorerCard, GeneratedPayload, HostEvent, PermalinkState, Timings,
    WorkbenchHost, timed,
};

const PROGRESS_FRAME: Duration = Duration::from_millis(33);
const STAGE_ATTEMPTS: u32 = 8;

pub(crate) struct DesktopHost {
    tx: Sender<HostEvent>,
    rx: Mutex<Receiver<HostEvent>>,
    cancel: Mutex<Option<Cancel>>,
}

impl DesktopHost {
    pub(crate) fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx: Mutex::new(rx),
            cancel: Mutex::new(None),
        }
    }
}

impl WorkbenchHost for DesktopHost {
    fn is_web(&self) -> bool {
        false
    }

    fn worker_threads(&self) -> usize {
        par::threads()
    }

    fn start_generate(&self, work_id: u64, size: Size, seed: u32, params: Params) {
        let cancel = Cancel::new();
        if let Ok(mut guard) = self.cancel.lock()
            && let Some(prev) = guard.replace(cancel.clone())
        {
            prev.cancel();
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut events = Vec::new();
            let mut last_flush = Instant::now();
            let mut progress = |ev| {
                events.push(ev);
                if last_flush.elapsed() >= PROGRESS_FRAME {
                    let _ = tx.send(HostEvent::Progress {
                        work_id,
                        events: std::mem::take(&mut events),
                    });
                    last_flush = Instant::now();
                }
            };
            let result = generate_map(size, seed, &params, &cancel, &mut progress);
            drop(progress);
            if !events.is_empty() {
                let _ = tx.send(HostEvent::Progress { work_id, events });
            }
            let event = result.map_or(HostEvent::Cancelled { work_id }, |res| {
                HostEvent::Generated {
                    work_id,
                    result: res,
                }
            });
            let _ = tx.send(event);
        });
    }

    fn cancel_generate(&self) {
        if let Ok(guard) = self.cancel.lock()
            && let Some(c) = guard.as_ref()
        {
            c.cancel();
        }
    }

    fn start_explorer(&self, batch_id: u64, params: Params, from_seed: u32, count: u32) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let seeds: Vec<u32> = (from_seed..from_seed.saturating_add(count)).collect();
            let cards = par::pmap(&seeds, |&seed| {
                let s = stage::stage(seed, &params, 4);
                let metrics = metrics_of(&s.d);
                ExplorerCard {
                    seed,
                    valid: s.violations.is_empty(),
                    floor: Arc::new(s.d),
                    metrics,
                }
            });
            let _ = tx.send(HostEvent::ExplorerBatch { batch_id, cards });
        });
    }

    fn start_benchmark(&self, work_id: u64, size: Size, kind: BenchmarkKind) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let summary = run_benchmark(size, kind);
            let _ = tx.send(HostEvent::Benchmark { work_id, summary });
        });
    }

    fn request_open_json(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title("Open a Λ")
                .add_filter("JSON", &["json"])
                .pick_file()
            else {
                return;
            };
            let ev = match std::fs::read_to_string(&path) {
                Ok(text) => HostEvent::FileOpened {
                    name: path.display().to_string(),
                    text,
                },
                Err(err) => HostEvent::Status(format!("Could not open {}: {err}", path.display())),
            };
            let _ = tx.send(ev);
        });
    }

    fn request_save_file(&self, suggested_name: &str, _mime: &str, ext: &str, bytes: Vec<u8>) {
        let suggested = suggested_name.to_string();
        let ext = ext.to_string();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title("Export floor")
                .set_file_name(&suggested)
                .add_filter(ext.to_ascii_uppercase(), &[ext.as_str()])
                .save_file()
            else {
                return;
            };
            let msg = match std::fs::write(&path, bytes) {
                Ok(()) => format!("Exported {}.", path.display()),
                Err(err) => format!("Could not export {}: {err}", path.display()),
            };
            let _ = tx.send(HostEvent::Status(msg));
        });
    }

    fn load_favorites(&self) -> Vec<FavoriteEntry> {
        favorites_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str::<Vec<FavoriteEntry>>(&text).ok())
            .unwrap_or_default()
    }

    fn save_favorites(&self, favorites: &[FavoriteEntry]) {
        let Some(path) = favorites_path() else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(favorites) {
            let _ = std::fs::write(path, json);
        }
    }

    fn read_initial_permalink(&self) -> Option<PermalinkState> {
        None
    }

    fn sync_permalink(&self, _state: &PermalinkState) {}

    fn lab_base_url(&self) -> String {
        "https://tapiti.lucasbrt.dev".into()
    }

    fn navigate(&self, _url: &str) {}

    fn poll_events(&self) -> Vec<HostEvent> {
        let mut out = Vec::new();
        if let Ok(rx) = self.rx.lock() {
            while let Ok(ev) = rx.try_recv() {
                out.push(ev);
            }
        }
        out
    }
}

/// What the app needs besides the floor itself; `None` when the work was cancelled meanwhile.
fn measure_and_mesh(
    floor: &Floor,
    generation: f64,
    cancel: &Cancel,
) -> Option<(Metrics, Arc<FloorMesh>, Timings)> {
    let (metrics, metrics_ms) = timed(|| metrics_of(floor));
    if cancel.is_cancelled() {
        return None;
    }
    let (mesh, mesh_ms) = timed(|| build_floor_mesh(floor, &MeshOptions::default()));
    if cancel.is_cancelled() {
        return None;
    }
    let timings = Timings {
        generation,
        metrics: metrics_ms,
        mesh: mesh_ms,
    };
    Some((metrics, Arc::new(mesh), timings))
}

fn generate_map(
    size: Size,
    seed: u32,
    params: &Params,
    cancel: &Cancel,
    mut progress: impl FnMut(GenerationEvent),
) -> Option<Result<Box<GeneratedPayload>, String>> {
    if let Err(err) = params.validate() {
        return Some(Err(err.to_string()));
    }
    if params.campaign.floors > 1 {
        let (campaign, generation) = timed(|| generate_campaign(seed, params, STAGE_ATTEMPTS));
        if cancel.is_cancelled() {
            return None;
        }
        let first = campaign.floors.first()?.clone();
        let (metrics, mesh, timings) = measure_and_mesh(&first, generation, cancel)?;
        let phases = first
            .phases
            .iter()
            .map(|(name, ms)| format!("{name} {ms:.1} ms"))
            .collect::<Vec<_>>()
            .join(" · ");
        let violations = campaign.violations.clone();
        return Some(Ok(Box::new(GeneratedPayload {
            floor: Arc::new(first),
            mesh,
            campaign: Some(Arc::new(campaign)),
            metrics,
            size,
            seed,
            phases,
            violations,
            draws: 1,
            timings,
        })));
    }
    let (st, generation) =
        timed(|| stage::stage_cancellable(seed, params, STAGE_ATTEMPTS, cancel, &mut progress));
    let st = st?;
    if cancel.is_cancelled() {
        return None;
    }
    let (metrics, mesh, timings) = measure_and_mesh(&st.d, generation, cancel)?;
    let chosen_seed = st.d.seed;
    let phases =
        st.d.phases
            .iter()
            .map(|(name, ms)| format!("{name} {ms:.1} ms"))
            .collect::<Vec<_>>()
            .join(" · ");
    Some(Ok(Box::new(GeneratedPayload {
        floor: Arc::new(st.d),
        mesh,
        campaign: None,
        metrics,
        size,
        seed: chosen_seed,
        phases,
        violations: st.violations,
        draws: st.draws,
        timings,
    })))
}

fn run_benchmark(size: Size, kind: BenchmarkKind) -> String {
    let params = params_of_size(size);
    match kind {
        BenchmarkKind::Forty => {
            let started = Instant::now();
            let mut invalid = 0usize;
            for seed in 1..=40u32 {
                invalid += usize::from(
                    !stage::stage(seed, &params, STAGE_ATTEMPTS)
                        .violations
                        .is_empty(),
                );
            }
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            format!(
                "Average: {ms:.2} ms per map · {invalid} invalid of 40 · {threads} threads.",
                ms = elapsed / 40.0,
                threads = par::threads()
            )
        }
        BenchmarkKind::Batch => {
            let seeds: Vec<u32> = (1..=800).collect();
            let one_started = Instant::now();
            let one_invalid = seeds
                .iter()
                .map(|seed| {
                    usize::from(
                        !stage::stage(*seed, &params, STAGE_ATTEMPTS)
                            .violations
                            .is_empty(),
                    )
                })
                .sum::<usize>();
            let one_ms = one_started.elapsed().as_secs_f64() * 1000.0;
            let par_started = Instant::now();
            let par_invalid = par::pmap(&seeds, |seed| {
                usize::from(
                    !stage::stage(*seed, &params, STAGE_ATTEMPTS)
                        .violations
                        .is_empty(),
                )
            })
            .into_iter()
            .sum::<usize>();
            let parallel_ms = par_started.elapsed().as_secs_f64() * 1000.0;
            format!(
                "800 maps: 1 thread {one_ms:.0} ms · {threads} threads {parallel_ms:.0} ms · invalid: {one_invalid}/{par_invalid}.",
                threads = par::threads()
            )
        }
    }
}

fn favorites_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("tapiti/favorites.json"));
    }
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.is_empty()
    {
        return Some(PathBuf::from(appdata).join("tapiti/favorites.json"));
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .map(|home| PathBuf::from(home).join(".config/tapiti/favorites.json"))
}
