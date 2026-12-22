//! Subcommand implementations for `tapiti-cli`.

use crate::filter::{FilterError, MetricFilter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tapiti_core::campaign::generate_campaign;
use tapiti_core::generate::Floor;
use tapiti_core::metrics::metrics_of;
use tapiti_core::par::pmap;
use tapiti_core::params::{Layout, Params, Size, params_of_size};
use tapiti_core::stage::stage;
use tapiti_mesh::{
    GlbOptions, MaterialBiome, MeshOptions, TextureResolution, build_floor_mesh,
    export_glb_with_options, export_obj,
};
use tapiti_render::{
    PngOptions, Style, Theme, TileOptions, floor_collision_grid, floor_dd2vtt, floor_export_json,
    floor_ldtk, floor_png, floor_svg, floor_tiled_tmj,
};
use tapiti_schema::{preset_params, presets};
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum CliError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid parameters: {0}")]
    Params(String),
    #[error("render error: {0}")]
    Render(#[from] tapiti_render::RenderError),
    #[error("mesh error: {0}")]
    Mesh(#[from] tapiti_mesh::MeshError),
    #[error("filter error: {0}")]
    Filter(#[from] FilterError),
    #[error("hash mismatch: {0}")]
    HashMismatch(String),
    #[error("validation failed:\n{0}")]
    ValidationFailed(String),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ExportFormat {
    Json,
    Svg,
    Png,
    Glb,
    Obj,
    Tmj,
    Ldtk,
    Dd2vtt,
    Grid,
}

impl ExportFormat {
    pub(crate) fn parse(s: &str) -> Result<Self, CliError> {
        match s {
            "json" => Ok(Self::Json),
            "svg" => Ok(Self::Svg),
            "png" => Ok(Self::Png),
            "glb" => Ok(Self::Glb),
            "obj" => Ok(Self::Obj),
            "tmj" | "tiled" => Ok(Self::Tmj),
            "ldtk" => Ok(Self::Ldtk),
            "dd2vtt" | "vtt" => Ok(Self::Dd2vtt),
            "grid" => Ok(Self::Grid),
            other => Err(CliError::Params(format!("unknown format '{other}'"))),
        }
    }

    pub(crate) const fn ext(self) -> &'static str {
        match self {
            Self::Json | Self::Grid => "json",
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Glb => "glb",
            Self::Obj => "obj",
            Self::Tmj => "tmj",
            Self::Ldtk => "ldtk",
            Self::Dd2vtt => "dd2vtt",
        }
    }
}

pub(crate) fn parse_biome(
    explicit: Option<&str>,
    preset: Option<&str>,
) -> Result<MaterialBiome, CliError> {
    explicit.map_or_else(
        || Ok(MaterialBiome::for_preset(preset)),
        |slug| {
            MaterialBiome::from_slug(slug)
                .ok_or_else(|| CliError::Params(format!("unknown biome '{slug}'")))
        },
    )
}

pub(crate) fn parse_tex_resolution(raw: &str) -> Result<TextureResolution, CliError> {
    match raw {
        "256" => Ok(TextureResolution::Low256),
        "512" => Ok(TextureResolution::Medium512),
        "1024" => Ok(TextureResolution::High1024),
        other => Err(CliError::Params(format!(
            "tex-resolution must be 256, 512, or 1024 (got '{other}')"
        ))),
    }
}

pub(crate) fn parse_size(name: &str) -> Result<Size, CliError> {
    match name {
        "small" | "1" => Ok(Size::Small),
        "medium" | "2" => Ok(Size::Medium),
        "large" | "3" => Ok(Size::Large),
        "huge" | "4" => Ok(Size::Huge),
        other => Err(CliError::Params(format!("unknown size '{other}'"))),
    }
}

pub(crate) fn parse_theme(name: &str) -> Theme {
    match name {
        "light" => Theme::Light,
        "inherit" => Theme::Inherit,
        _ => Theme::Dark,
    }
}

pub(crate) fn load_params(
    size: Size,
    preset: Option<&str>,
    params_file: Option<&Path>,
    floors: Option<usize>,
    progression: bool,
) -> Result<Params, CliError> {
    let mut p = if let Some(path) = params_file {
        let raw = fs::read_to_string(path)?;
        let val: Value = serde_json::from_str(&raw)?;
        let inner = val.get("params").unwrap_or(&val).clone();
        serde_json::from_value::<Params>(inner)?
    } else if let Some(slug) = preset {
        preset_params(slug, size)
            .ok_or_else(|| CliError::Params(format!("unknown preset '{slug}'")))?
    } else {
        params_of_size(size)
    };
    if let Some(n) = floors {
        p.campaign.floors = n;
    }
    if progression {
        p.progression.enabled = true;
    }
    p.validate().map_err(|e| CliError::Params(e.to_string()))?;
    Ok(p)
}

pub(crate) struct GenerateArgs {
    pub(crate) seed: u32,
    pub(crate) params: Params,
    pub(crate) format: ExportFormat,
    pub(crate) theme: Theme,
    pub(crate) grid_overlay: bool,
    pub(crate) labels: bool,
    pub(crate) png_width: u32,
    pub(crate) tile_size: f64,
    pub(crate) biome: MaterialBiome,
    pub(crate) tex_resolution: TextureResolution,
    pub(crate) embed_textures: bool,
    pub(crate) mesh_scale: f32,
    pub(crate) out: Option<PathBuf>,
}

#[derive(Clone, Copy)]
struct EncodeOptions {
    format: ExportFormat,
    theme: Theme,
    grid_overlay: bool,
    labels: bool,
    png_width: u32,
    tile_size: f64,
    biome: MaterialBiome,
    tex_resolution: TextureResolution,
    embed_textures: bool,
    mesh_scale: f32,
}

fn encode_floor(
    floor: &Floor,
    violations: &[String],
    opts: EncodeOptions,
) -> Result<Vec<u8>, CliError> {
    let style = Style {
        theme: opts.theme,
        grid: opts.grid_overlay,
        labels: opts.labels,
        ..Style::default()
    };
    let tile_opts = TileOptions {
        tile_size: opts.tile_size,
        ..TileOptions::default()
    };
    match opts.format {
        ExportFormat::Json => {
            let m = metrics_of(floor);
            Ok(floor_export_json(floor, &m, violations)?.into_bytes())
        }
        ExportFormat::Svg => Ok(floor_svg(floor, &style).into_bytes()),
        ExportFormat::Png => Ok(floor_png(
            floor,
            &style,
            &PngOptions {
                width: opts.png_width,
                supersample: 2,
            },
        )?),
        ExportFormat::Glb => {
            let mesh = build_floor_mesh(
                floor,
                &MeshOptions {
                    scale: opts.mesh_scale,
                    ..MeshOptions::default()
                },
            );
            Ok(export_glb_with_options(
                &mesh,
                GlbOptions {
                    biome: opts.biome,
                    resolution: opts.tex_resolution,
                    embed_textures: opts.embed_textures,
                    embed_lights: true,
                },
            )?)
        }
        ExportFormat::Obj => {
            let mesh = build_floor_mesh(
                floor,
                &MeshOptions {
                    scale: opts.mesh_scale,
                    ..MeshOptions::default()
                },
            );
            Ok(export_obj(&mesh).into_bytes())
        }
        ExportFormat::Tmj => Ok(floor_tiled_tmj(floor, &tile_opts)?.into_bytes()),
        ExportFormat::Ldtk => Ok(floor_ldtk(floor, &tile_opts)?.into_bytes()),
        ExportFormat::Dd2vtt => {
            let mesh = build_floor_mesh(floor, &MeshOptions::default());
            let torches: Vec<[f64; 2]> = mesh
                .torches
                .iter()
                .map(|t| [f64::from(t.position[0]), f64::from(t.position[2])])
                .collect();
            Ok(floor_dd2vtt(
                floor,
                &style,
                &PngOptions {
                    width: opts.png_width,
                    supersample: 2,
                },
                &mesh.contours,
                &torches,
            )?
            .into_bytes())
        }
        ExportFormat::Grid => {
            let grid = floor_collision_grid(floor, &tile_opts)?;
            Ok(serde_json::to_string_pretty(&grid)?.into_bytes())
        }
    }
}

pub(crate) fn run_generate(args: &GenerateArgs) -> Result<(), CliError> {
    let bytes = if args.params.campaign.floors > 1 && matches!(args.format, ExportFormat::Json) {
        let camp = generate_campaign(args.seed, &args.params, 8);
        serde_json::to_string_pretty(&camp)?.into_bytes()
    } else {
        let s = stage(args.seed, &args.params, 8);
        encode_floor(
            &s.d,
            &s.violations,
            EncodeOptions {
                format: args.format,
                theme: args.theme,
                grid_overlay: args.grid_overlay,
                labels: args.labels,
                png_width: args.png_width,
                tile_size: args.tile_size,
                biome: args.biome,
                tex_resolution: args.tex_resolution,
                embed_textures: args.embed_textures,
                mesh_scale: args.mesh_scale,
            },
        )?
    };
    if let Some(path) = &args.out {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, &bytes)?;
    } else {
        io::stdout().write_all(&bytes)?;
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchEntry {
    seed: u32,
    valid: bool,
    rooms: usize,
    beta: i32,
    hops: Option<f64>,
    routes: Option<usize>,
    file: Option<String>,
}

pub(crate) struct BatchArgs {
    pub(crate) params: Params,
    pub(crate) from: u32,
    pub(crate) count: u32,
    pub(crate) filter: MetricFilter,
    pub(crate) format: ExportFormat,
    pub(crate) theme: Theme,
    pub(crate) png_width: u32,
    pub(crate) tile_size: f64,
    pub(crate) biome: MaterialBiome,
    pub(crate) tex_resolution: TextureResolution,
    pub(crate) embed_textures: bool,
    pub(crate) mesh_scale: f32,
    pub(crate) out_dir: Option<PathBuf>,
    pub(crate) summary: Option<PathBuf>,
}

pub(crate) fn run_batch(args: &BatchArgs) -> Result<(), CliError> {
    if let Some(dir) = &args.out_dir {
        fs::create_dir_all(dir)?;
    }
    let seeds: Vec<u32> = (args.from..args.from.saturating_add(args.count)).collect();
    let results: Vec<(u32, Floor, Vec<String>)> = pmap(&seeds, |&seed| {
        let s = stage(seed, &args.params, 8);
        (seed, s.d, s.violations)
    });

    let mut entries = Vec::new();
    for (seed, floor, violations) in results {
        let m = metrics_of(&floor);
        let valid = violations.is_empty();
        if !args.filter.matches(&m, valid) {
            continue;
        }
        let file = if let Some(dir) = &args.out_dir {
            let name = format!("seed_{seed}.{}", args.format.ext());
            let bytes = encode_floor(
                &floor,
                &violations,
                EncodeOptions {
                    format: args.format,
                    theme: args.theme,
                    grid_overlay: true,
                    labels: false,
                    png_width: args.png_width,
                    tile_size: args.tile_size,
                    biome: args.biome,
                    tex_resolution: args.tex_resolution,
                    embed_textures: args.embed_textures,
                    mesh_scale: args.mesh_scale,
                },
            )?;
            fs::write(dir.join(&name), bytes)?;
            Some(name)
        } else {
            None
        };
        entries.push(BatchEntry {
            seed,
            valid,
            rooms: m.rooms + m.leaf_chambers,
            beta: m.beta,
            hops: m.hops_to_exit,
            routes: m.routes_to_exit,
            file,
        });
    }
    let json = serde_json::to_string_pretty(&entries)?;
    if let Some(path) = &args.summary {
        fs::write(path, &json)?;
    } else {
        println!("{json}");
    }
    Ok(())
}

/// Deterministic FNV-1a 64-bit hash over a floor's clock-free canonical JSON.
fn hash_floor(floor: &Floor) -> Result<String, CliError> {
    let mut val = serde_json::to_value(floor)?;
    if let Some(obj) = val.as_object_mut() {
        obj.remove("phases");
    }
    let bytes = serde_json::to_vec(&val)?;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    Ok(format!("{h:016x}"))
}

#[derive(Serialize, Deserialize)]
struct HashReport {
    version: String,
    hashes: BTreeMap<String, String>,
}

pub(crate) fn run_hash(
    size_opt: Option<&str>,
    layout_opt: &str,
    count: u32,
    check_path: Option<&Path>,
) -> Result<(), CliError> {
    let sizes: Vec<Size> = match size_opt {
        None | Some("all") => vec![Size::Small, Size::Medium, Size::Large],
        Some(other) => vec![parse_size(other)?],
    };
    let layouts: Vec<Layout> = match layout_opt {
        "grid" => vec![Layout::Grid],
        "growth" => vec![Layout::Growth],
        _ => vec![Layout::Grid, Layout::Growth],
    };

    let mut pairs = Vec::new();
    for &layout in &layouts {
        for &size in &sizes {
            for seed in 1..=count {
                pairs.push((layout, size, seed));
            }
        }
    }
    let computed: Vec<(String, Result<String, String>)> = pmap(&pairs, |&(layout, size, seed)| {
        let mut p = params_of_size(size);
        p.layout = layout;
        let s = stage(seed, &p, 8);
        let key = format!(
            "{}:{}:{}",
            if layout == Layout::Growth {
                "growth"
            } else {
                "grid"
            },
            size.name(),
            seed
        );
        (key, hash_floor(&s.d).map_err(|e| e.to_string()))
    });

    let mut hashes = BTreeMap::new();
    for (k, v) in computed {
        hashes.insert(k, v.map_err(CliError::Params)?);
    }

    if let Some(baseline_path) = check_path {
        let raw = fs::read_to_string(baseline_path)?;
        let baseline: HashReport = serde_json::from_str(&raw)?;
        let mut diffs = Vec::new();
        for (k, expected) in &baseline.hashes {
            match hashes.get(k) {
                Some(actual) if actual == expected => {}
                Some(actual) => diffs.push(format!("{k}: expected {expected}, got {actual}")),
                None => diffs.push(format!("{k}: missing from computed hashes")),
            }
        }
        if !diffs.is_empty() {
            return Err(CliError::HashMismatch(diffs.join("\n")));
        }
        println!(
            "OK: {} hashes match {}",
            baseline.hashes.len(),
            baseline_path.display()
        );
        return Ok(());
    }

    let report = HashReport {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        hashes,
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

pub(crate) fn run_validate(path: &Path) -> Result<(), CliError> {
    let raw = fs::read_to_string(path)?;
    let val: Value = serde_json::from_str(&raw)?;
    let inner = val.get("params").unwrap_or(&val).clone();
    let params = serde_json::from_value::<Params>(inner)?;
    params
        .validate()
        .map_err(|e| CliError::ValidationFailed(e.to_string()))?;
    println!("Valid Λ: {}", path.display());
    Ok(())
}

pub(crate) fn run_presets(show: Option<&str>, size: Size, as_json: bool) -> Result<(), CliError> {
    if let Some(slug) = show {
        let p = preset_params(slug, size)
            .ok_or_else(|| CliError::Params(format!("unknown preset '{slug}'")))?;
        println!("{}", serde_json::to_string_pretty(&p)?);
        return Ok(());
    }
    if as_json {
        println!("{}", serde_json::to_string_pretty(presets())?);
    } else {
        for preset in presets() {
            println!(
                "{:<14} {:<18} (default: {:<6})  {}",
                preset.slug, preset.name, preset.default_size, preset.summary
            );
        }
    }
    Ok(())
}
