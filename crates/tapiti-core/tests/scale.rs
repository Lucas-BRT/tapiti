use tapiti_core::generate::generate;
use tapiti_core::params::{Size, rich_of_size};
use tapiti_core::stage::stage;

/// A stage on a bigger grid (`cargo test --release -p tapiti-core scale -- --nocapture`, with and without `--no-default-features`).
#[test]
#[expect(
    clippy::print_stdout,
    reason = "manual scale test prints benchmark timings"
)]
fn scale() {
    for (cols, rows) in [(6, 5), (10, 8), (16, 12)] {
        let mut p = rich_of_size(Size::Medium);
        p.cols = cols;
        p.rows = rows;
        p.big = cols * rows / 12;
        p.leaves = cols * rows / 6;
        let n = 6u32;
        let t = std::time::Instant::now();
        let mut rooms = 0;
        for seed in 1..=n {
            rooms += generate(seed, &p).rooms.len();
        }
        println!(
            "GRID {cols}x{rows} (~{} rooms): {:.1} ms per stage on {} threads",
            rooms / n as usize,
            t.elapsed().as_secs_f64() * 1000.0 / f64::from(n),
            tapiti_core::par::threads()
        );
    }
    // A batch of independent stages: what a gallery or a balance run does.
    let p = rich_of_size(Size::Medium);
    let t = std::time::Instant::now();
    let seeds: Vec<u32> = (1..=200).collect();
    let bad: usize = tapiti_core::par::pmap(&seeds, |s| {
        usize::from(!stage(*s, &p, 8).violations.is_empty())
    })
    .iter()
    .sum();
    println!(
        "BATCH 200 stages of the medium size: {:.0} ms total ({} invalid) on {} threads",
        t.elapsed().as_secs_f64() * 1000.0,
        bad,
        tapiti_core::par::threads()
    );
}

/// The phases of one big stage.
#[test]
#[expect(
    clippy::print_stdout,
    reason = "manual profiling test prints phase timings"
)]
fn big_phases() {
    let mut p = rich_of_size(Size::Medium);
    p.cols = 16;
    p.rows = 12;
    p.big = 16;
    p.leaves = 32;
    let d = generate(3, &p);
    let line: Vec<String> = d
        .phases
        .iter()
        .map(|(k, v)| format!("{k} {v:.1}"))
        .collect();
    println!(
        "PHASES 16x12 on {} threads: {}",
        tapiti_core::par::threads(),
        line.join(" · ")
    );
}
