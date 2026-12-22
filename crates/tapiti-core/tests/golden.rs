//! Pins what a seed draws: a change to the generator that is not meant to alter the output must leave `golden.json` as it is.
//!
//! When the output is meant to change, rewrite the file and say so in the commit:
//! `TAPITI_BLESS=1 cargo nextest run --locked -p tapiti-core --test golden`.

use serde_json::Value;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use tapiti_core::generate::{Floor, generate};
use tapiti_core::par::pmap;
use tapiti_core::params::{Layout, Params, Proximity, Size, params_of_size, rich_of_size};

const SEEDS: u32 = 3;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Feeds `value` to FNV-1a with the keys of each object in order: `serde_json` keeps them sorted or as declared depending on a feature that
/// other crates of the workspace turn on.
fn feed(hash: u64, value: &Value) -> u64 {
    let bytes = |hash: u64, text: &str| {
        text.bytes()
            .fold(hash, |h, b| (h ^ u64::from(b)).wrapping_mul(FNV_PRIME))
    };
    match value {
        Value::Array(items) => bytes(items.iter().fold(bytes(hash, "["), feed), "]"),
        Value::Object(fields) => {
            let sorted: BTreeMap<_, _> = fields.iter().collect();
            let hash = sorted.into_iter().fold(bytes(hash, "{"), |h, (key, v)| {
                feed(bytes(bytes(h, key), ":"), v)
            });
            bytes(hash, "}")
        }
        scalar => bytes(bytes(hash, &scalar.to_string()), ","),
    }
}

/// Hash of what is drawn: not the clock (`phases`), the messages (`log`) or the echo of Λ (`params`).
fn hash(floor: &Floor) -> Result<String, serde_json::Error> {
    let mut value = serde_json::to_value(floor)?;
    if let Some(object) = value.as_object_mut() {
        for key in ["phases", "log", "params"] {
            object.remove(key);
        }
    }
    Ok(format!("{:016x}", feed(FNV_OFFSET, &value)))
}

fn square(side: i32, proximity: Proximity) -> Params {
    let mut p = params_of_size(Size::Huge);
    p.cols = side;
    p.rows = side;
    p.proximity = proximity;
    p
}

fn cases() -> Vec<(String, u32, Params)> {
    let mut out = Vec::new();
    for size in Size::ALL {
        for layout in [Layout::Grid, Layout::Growth] {
            for (name, mut p) in [("app", params_of_size(size)), ("rich", rich_of_size(size))] {
                p.layout = layout;
                for seed in 1..=SEEDS {
                    let key = format!("{name}/{layout:?}/{}/{seed}", size.name()).to_lowercase();
                    out.push((key, seed, p.clone()));
                }
            }
        }
    }
    for proximity in [
        Proximity::Rng,
        Proximity::Gabriel,
        Proximity::Near,
        Proximity::Delaunay,
    ] {
        let key = format!("app/grid/24x24/{proximity:?}/1").to_lowercase();
        out.push((key, 1, square(24, proximity)));
    }
    out.push(("app/grid/64x64/rng/1".into(), 1, square(64, Proximity::Rng)));
    out
}

#[test]
fn seeds_draw_the_floors_they_always_drew() -> Result<(), Box<dyn Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden.json");
    let drawn = pmap(&cases(), |(key, seed, p)| {
        hash(&generate(*seed, p)).map(|h| (key.clone(), h))
    })
    .into_iter()
    .collect::<Result<BTreeMap<_, _>, _>>()?;
    if std::env::var_os("TAPITI_BLESS").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&drawn)? + "\n")?;
        return Ok(());
    }
    let golden: BTreeMap<String, String> = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    let changed: Vec<&String> = drawn
        .keys()
        .chain(golden.keys())
        .filter(|key| drawn.get(*key) != golden.get(*key))
        .collect();
    assert!(changed.is_empty(), "these floors changed: {changed:?}");
    Ok(())
}
