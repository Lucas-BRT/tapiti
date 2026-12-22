//! `profile`: times everything the desktop app does for one map, not only the generator.
//!
//! Every draw of the stage loop is timed (generator phases and validation), then the metrics and the 3D mesh that the app builds before
//! it shows the floor. CPU time over wall time tells how many cores a step really kept busy.

use crate::commands::CliError;
use serde::Serialize;
use std::time::Instant;
use tapiti_core::generate::{Floor, generate_with_progress};
use tapiti_core::metrics::metrics_of;
use tapiti_core::params::Params;
use tapiti_core::validate::validate;
use tapiti_mesh::{MeshOptions, build_floor_mesh};

pub(crate) struct ProfileArgs {
    pub params: Params,
    /// Square grid sides to time; empty keeps the grid of `params`.
    pub grids: Vec<i32>,
    pub from: u32,
    pub count: u32,
    pub attempts: u32,
    /// Leaves out the metrics, which dominate on very large floors.
    pub skip_metrics: bool,
}

#[derive(Serialize)]
struct Step {
    name: String,
    wall_ms: f64,
    /// Average cores busy, when the platform reports CPU time.
    #[serde(skip_serializing_if = "Option::is_none")]
    cores: Option<f64>,
}

#[derive(Serialize)]
struct Draw {
    seed: u32,
    phases: Vec<(String, f64)>,
    events: usize,
    steps: Vec<Step>,
    violations: Vec<String>,
}

#[derive(Serialize)]
struct Run {
    cols: i32,
    rows: i32,
    seed: u32,
    threads: usize,
    rooms: usize,
    edges: usize,
    candidates: usize,
    draws: Vec<Draw>,
    after: Vec<Step>,
    /// What the app reports as the generation time.
    stage_ms: f64,
    /// What the user waits for.
    total_ms: f64,
}

/// User plus system CPU time of the process, in ms. Linux only: `/proc/self/stat` counts in ticks of 10 ms.
fn cpu_ms() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user: u32 = fields.next()?.parse().ok()?;
    let system: u32 = fields.next()?.parse().ok()?;
    Some((f64::from(user) + f64::from(system)) * 10.0)
}

fn timed<T>(name: &str, steps: &mut Vec<Step>, f: impl FnOnce() -> T) -> T {
    let (cpu, start) = (cpu_ms(), Instant::now());
    let out = f();
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
    // Under 100 ms the 10 ms ticks say nothing.
    let cores = cpu
        .zip(cpu_ms())
        .filter(|_| wall_ms >= 100.0)
        .map(|(before, after)| (after - before) / wall_ms);
    steps.push(Step {
        name: name.to_string(),
        wall_ms,
        cores,
    });
    out
}

fn draw(seed: u32, p: &Params) -> (Floor, Draw) {
    let mut steps = Vec::new();
    let mut events = 0usize;
    let floor = timed("generate", &mut steps, || {
        generate_with_progress(seed, p, &mut |_| events += 1)
    });
    let violations = timed("validate", &mut steps, || validate(&floor));
    let draw = Draw {
        seed,
        phases: floor.phases.clone(),
        events,
        steps,
        violations,
    };
    (floor, draw)
}

fn profile_one(seed: u32, p: &Params, args: &ProfileArgs) -> Run {
    let start = Instant::now();
    let (mut floor, first) = draw(seed, p);
    let mut draws = vec![first];
    // Same retry rule and derived seeds as `tapiti_core::stage`.
    for i in 1..args.attempts.max(1) {
        if draws.last().is_none_or(|d| d.violations.is_empty()) {
            break;
        }
        let (next, timing) = draw(seed.wrapping_add(i.wrapping_mul(7919)), p);
        floor = next;
        draws.push(timing);
    }
    let stage_ms = start.elapsed().as_secs_f64() * 1000.0;
    let mut after = Vec::new();
    timed("mesh", &mut after, || {
        std::hint::black_box(build_floor_mesh(&floor, &MeshOptions::default()));
    });
    if !args.skip_metrics {
        timed("metrics", &mut after, || {
            std::hint::black_box(metrics_of(&floor));
        });
    }
    Run {
        cols: p.cols,
        rows: p.rows,
        seed,
        threads: tapiti_core::par::threads(),
        rooms: floor.rooms.len(),
        edges: floor.edges.len(),
        candidates: floor.candidates.len(),
        draws,
        after,
        stage_ms,
        total_ms: start.elapsed().as_secs_f64() * 1000.0,
    }
}

/// Prints one JSON object per line, as soon as each map is done.
pub(crate) fn run_profile(args: &ProfileArgs) -> Result<(), CliError> {
    let grids: Vec<Option<i32>> = if args.grids.is_empty() {
        vec![None]
    } else {
        args.grids.iter().copied().map(Some).collect()
    };
    for grid in grids {
        let mut p = args.params.clone();
        if let Some(side) = grid {
            p.cols = side;
            p.rows = side;
        }
        p.validate().map_err(|e| CliError::Params(e.to_string()))?;
        for seed in args.from..args.from.saturating_add(args.count) {
            println!("{}", serde_json::to_string(&profile_one(seed, &p, args))?);
        }
    }
    Ok(())
}
