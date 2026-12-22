//! Tests for multi-format floor exporters (PNG, Floor JSON v1, `CollisionGrid`, Tiled `.tmj`, `LDtk` `.ldtk`).

use serde_json::Value;
use tapiti_core::metrics::metrics_of;
use tapiti_core::params::{Size, rich_of_size};
use tapiti_core::stage::stage;
use tapiti_render::{
    FLOOR_EXPORT_SCHEMA_VERSION, PngOptions, Style, Theme, TileOptions, floor_collision_grid,
    floor_dd2vtt, floor_export_json, floor_ldtk, floor_png, floor_tiled_tmj,
};

#[test]
fn png_export_produces_valid_deterministic_rgba_image() {
    let mut p = rich_of_size(Size::Small);
    p.progression.enabled = true;
    let s = stage(7, &p, 8);
    let style = Style {
        theme: Theme::Dark,
        grid: true,
        ..Style::default()
    };
    let opts = PngOptions {
        width: 320,
        supersample: 2,
    };
    let a = floor_png(&s.d, &style, &opts).expect("png export succeeds");
    let b = floor_png(&s.d, &style, &opts).expect("png export deterministic");
    assert_eq!(a, b, "same floor produces identical PNG bytes");

    let decoder = png::Decoder::new(std::io::Cursor::new(&a));
    let reader = decoder.read_info().expect("valid PNG header");
    assert_eq!(reader.info().width, 320);
    assert!(reader.info().height >= 64);
    assert_eq!(reader.info().color_type, png::ColorType::Rgba);
}

#[test]
fn floor_json_tiled_and_ldtk_exports_are_structurally_valid() {
    let mut p = rich_of_size(Size::Small);
    p.delta = 0.1;
    p.progression.enabled = true;
    let s = stage(11, &p, 8);
    let m = metrics_of(&s.d);

    let json_text = floor_export_json(&s.d, &m, &s.violations).expect("floor json");
    let v: Value = serde_json::from_str(&json_text).expect("valid JSON");
    assert_eq!(v["schemaVersion"], FLOOR_EXPORT_SCHEMA_VERSION);
    assert_eq!(v["seed"], 11);

    let grid = floor_collision_grid(&s.d, &TileOptions::default()).expect("collision grid");
    assert_eq!(grid.cells.len(), grid.width * grid.height);
    assert!(grid.cells.contains(&1), "wall cells exist");
    assert!(grid.cells.contains(&5), "entrance cells exist");

    let tmj_text = floor_tiled_tmj(&s.d, &TileOptions::default()).expect("tmj");
    let tmj: Value = serde_json::from_str(&tmj_text).expect("valid tmj JSON");
    assert_eq!(tmj["type"], "map");
    assert_eq!(tmj["layers"].as_array().expect("layers").len(), 3);

    let ldtk_text = floor_ldtk(&s.d, &TileOptions::default()).expect("ldtk");
    let ldtk: Value = serde_json::from_str(&ldtk_text).expect("valid ldtk JSON");
    assert_eq!(ldtk["levels"].as_array().expect("levels").len(), 1);
    assert_eq!(
        ldtk["levels"][0]["layerInstances"]
            .as_array()
            .expect("layers")
            .len(),
        2
    );

    let sample_contour = vec![vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]]];
    let sample_torches = vec![[50.0, 50.0]];
    let vtt_text = floor_dd2vtt(
        &s.d,
        &Style {
            theme: Theme::Dark,
            grid: true,
            ..Style::default()
        },
        &PngOptions {
            width: 320,
            supersample: 1,
        },
        &sample_contour,
        &sample_torches,
    )
    .expect("dd2vtt export");
    let vtt: Value = serde_json::from_str(&vtt_text).expect("valid dd2vtt JSON");
    assert_eq!(vtt["format"], 0.3);
    assert_eq!(vtt["line_of_sight"].as_array().expect("los").len(), 1);
    assert_eq!(vtt["lights"].as_array().expect("lights").len(), 1);
    assert!(
        vtt["image"].as_str().expect("base64 png").len() > 100,
        "dd2vtt embeds base64 PNG"
    );
}
