use std::collections::BTreeMap;
use tapiti_core::generate::generate;
use tapiti_core::params::{Size, rich_of_size};

/// Where a stage's time goes at each size (`cargo test --release -p tapiti-core profile -- --nocapture`).
#[test]
#[expect(
    clippy::print_stdout,
    reason = "manual profiling test prints phase timings"
)]
fn profile() {
    for size in [Size::Small, Size::Medium] {
        let p = rich_of_size(size);
        let n = 30u32;
        let mut sum: BTreeMap<String, f64> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();
        for seed in 1..=n {
            for (name, ms) in generate(seed, &p).phases {
                if !order.contains(&name) {
                    order.push(name.clone());
                }
                *sum.entry(name).or_insert(0.0) += ms / f64::from(n);
            }
        }
        let line: Vec<String> = order.iter().map(|k| format!("{k} {:.2}", sum[k])).collect();
        println!(
            "{}: {} (total {:.1} ms, {} threads)",
            size.name(),
            line.join(" · "),
            sum.values().sum::<f64>(),
            tapiti_core::par::threads()
        );
    }
}

#[test]
#[ignore = "manual 64x64 release benchmark"]
#[expect(
    clippy::print_stdout,
    reason = "manual profiling test prints phase timings"
)]
fn profile_64x64() {
    let mut p = rich_of_size(Size::Huge);
    p.cols = 64;
    p.rows = 64;
    let t0 = std::time::Instant::now();
    let d = generate(1, &p);
    let gen_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let line: Vec<String> = d
        .phases
        .iter()
        .map(|(k, ms)| format!("{k} {ms:.2}"))
        .collect();
    let t1 = std::time::Instant::now();
    let violations = tapiti_core::validate::validate(&d);
    let val_ms = t1.elapsed().as_secs_f64() * 1000.0;
    println!(
        "64x64: {} · validate {val_ms:.2} (total gen {gen_ms:.1} ms, rooms={}, edges={}, violations={}, {} threads)",
        line.join(" · "),
        d.rooms.len(),
        d.edges.len(),
        violations.len(),
        tapiti_core::par::threads()
    );
    for msg in &d.log {
        if msg.starts_with("diag ") {
            println!("  {msg}");
        }
    }
}
