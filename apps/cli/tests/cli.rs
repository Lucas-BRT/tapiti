//! Integration tests exercising the compiled `tapiti-cli` binary.

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tapiti-cli"))
}

#[test]
fn presets_and_generate_all_formats_work() {
    let dir = std::env::temp_dir().join(format!("tapiti_cli_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");

    let list = bin().args(["presets", "--json"]).output().expect("presets");
    assert!(
        list.status.success(),
        "{:?}",
        String::from_utf8_lossy(&list.stderr)
    );
    let presets: serde_json::Value = serde_json::from_slice(&list.stdout).expect("presets json");
    assert!(presets.as_array().expect("array").len() >= 7);

    for (fmt, ext) in [
        ("json", "json"),
        ("svg", "svg"),
        ("png", "png"),
        ("glb", "glb"),
        ("obj", "obj"),
        ("tmj", "tmj"),
        ("ldtk", "ldtk"),
        ("grid", "grid.json"),
    ] {
        let out = dir.join(format!("floor.{ext}"));
        let res = bin()
            .args([
                "generate",
                "--seed",
                "7",
                "--size",
                "small",
                "--preset",
                "cavern",
                "--progression",
                "--format",
                fmt,
                "--png-width",
                "256",
                "--out",
                out.to_str().expect("utf8 path"),
            ])
            .output()
            .expect("generate");
        assert!(
            res.status.success(),
            "format {fmt} failed: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        assert!(
            std::fs::metadata(&out).expect("file exists").len() > 32,
            "format {fmt} produced empty output"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hash_validate_and_batch_work() {
    let dir = std::env::temp_dir().join(format!("tapiti_cli_batch_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");

    // Hash baseline round-trip check.
    let hash_file = dir.join("hashes.json");
    let h1 = bin()
        .args([
            "hash", "--size", "small", "--layout", "grid", "--count", "3",
        ])
        .output()
        .expect("hash");
    assert!(h1.status.success());
    std::fs::write(&hash_file, &h1.stdout).expect("write baseline");
    let h2 = bin()
        .args([
            "hash",
            "--size",
            "small",
            "--layout",
            "grid",
            "--count",
            "3",
            "--check",
            hash_file.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("hash check");
    assert!(
        h2.status.success(),
        "hash check failed: {}",
        String::from_utf8_lossy(&h2.stderr)
    );

    // Validate preset JSON.
    let preset_json = dir.join("preset.json");
    let show = bin()
        .args(["presets", "--show", "fortress", "--size", "small"])
        .output()
        .expect("show preset");
    assert!(show.status.success());
    std::fs::write(&preset_json, &show.stdout).expect("write preset");
    let val = bin()
        .args(["validate", preset_json.to_str().expect("utf8 path")])
        .output()
        .expect("validate");
    assert!(val.status.success());

    // Batch with metric filter.
    let batch = bin()
        .args([
            "batch",
            "--from",
            "1",
            "--count",
            "4",
            "--size",
            "small",
            "--filter",
            "valid=true,rooms>=4",
        ])
        .output()
        .expect("batch");
    assert!(batch.status.success());
    let summary: serde_json::Value = serde_json::from_slice(&batch.stdout).expect("batch json");
    assert!(
        !summary.as_array().expect("array").is_empty(),
        "matched seeds"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
