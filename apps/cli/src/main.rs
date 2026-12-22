//! Headless CLI for generating, exporting, validating, and hashing Tapiti floors.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "CLI binary writes output and errors to stdout/stderr"
)]

mod commands;
mod filter;
mod profile;

use clap::{Arg, ArgAction, Command};
use commands::{
    BatchArgs, CliError, ExportFormat, GenerateArgs, load_params, parse_biome, parse_size,
    parse_tex_resolution, parse_theme, run_batch, run_generate, run_hash, run_presets,
    run_validate,
};
use filter::MetricFilter;
use profile::{ProfileArgs, run_profile};
use std::path::PathBuf;
use std::process::ExitCode;

#[expect(
    clippy::too_many_lines,
    reason = "declarative clap CLI argument specification"
)]
fn cli() -> Command {
    Command::new("tapiti-cli")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Headless procedural dungeon generator, exporter, validator, and determinism tool")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("generate")
                .about("Generate a single floor or multi-floor campaign and export it")
                .arg(
                    Arg::new("seed")
                        .long("seed")
                        .default_value("1")
                        .help("32-bit unsigned seed"),
                )
                .arg(
                    Arg::new("size")
                        .long("size")
                        .default_value("medium")
                        .help("small | medium | large | huge"),
                )
                .arg(
                    Arg::new("preset")
                        .long("preset")
                        .help("Creative preset slug (see `presets`)"),
                )
                .arg(
                    Arg::new("params")
                        .long("params")
                        .help("Path to a Λ JSON file"),
                )
                .arg(
                    Arg::new("floors")
                        .long("floors")
                        .help("Number of stacked campaign floors (1..=16)"),
                )
                .arg(
                    Arg::new("progression")
                        .long("progression")
                        .action(ArgAction::SetTrue)
                        .help("Enable zones, tags, and lock-and-key progression"),
                )
                .arg(
                    Arg::new("format")
                        .long("format")
                        .default_value("json")
                        .help("json | svg | png | glb | obj | tmj | ldtk | dd2vtt | grid"),
                )
                .arg(
                    Arg::new("biome")
                        .long("biome")
                        .help("stone | mossy | sandstone | obsidian (for GLB PBR textures)"),
                )
                .arg(
                    Arg::new("tex-resolution")
                        .long("tex-resolution")
                        .default_value("512")
                        .help("256 | 512 | 1024 embedded GLB texture size"),
                )
                .arg(
                    Arg::new("no-textures")
                        .long("no-textures")
                        .action(ArgAction::SetTrue)
                        .help("Omit embedded PNG PBR textures from GLB export"),
                )
                .arg(
                    Arg::new("mesh-scale")
                        .long("mesh-scale")
                        .default_value("0.05")
                        .help(
                            "3D mesh scale factor (0.05 = 3m walls in meters, 1.0 = world units)",
                        ),
                )
                .arg(
                    Arg::new("theme")
                        .long("theme")
                        .default_value("dark")
                        .help("dark | light | inherit"),
                )
                .arg(
                    Arg::new("grid")
                        .long("grid")
                        .action(ArgAction::SetTrue)
                        .help("Draw scaffold grid lines (SVG/PNG)"),
                )
                .arg(
                    Arg::new("labels")
                        .long("labels")
                        .action(ArgAction::SetTrue)
                        .help("Draw room IDs (SVG)"),
                )
                .arg(
                    Arg::new("png-width")
                        .long("png-width")
                        .default_value("1200")
                        .help("PNG width in pixels (64..=4096)"),
                )
                .arg(
                    Arg::new("tile-size")
                        .long("tile-size")
                        .default_value("16")
                        .help("Tile size in world units (TMJ/LDtk/Grid)"),
                )
                .arg(
                    Arg::new("out")
                        .short('o')
                        .long("out")
                        .help("Output file path (omit for stdout)"),
                ),
        )
        .subcommand(
            Command::new("batch")
                .about("Generate a range of seeds in parallel with optional metric filtering")
                .arg(
                    Arg::new("from")
                        .long("from")
                        .default_value("1")
                        .help("Starting seed"),
                )
                .arg(
                    Arg::new("count")
                        .long("count")
                        .default_value("20")
                        .help("Number of seeds"),
                )
                .arg(Arg::new("size").long("size").default_value("medium"))
                .arg(Arg::new("preset").long("preset"))
                .arg(Arg::new("params").long("params"))
                .arg(
                    Arg::new("filter")
                        .long("filter")
                        .default_value("")
                        .help("Comma-separated filters, e.g. routes>=2,hops>=8,valid=true"),
                )
                .arg(
                    Arg::new("format")
                        .long("format")
                        .default_value("svg")
                        .help("Export format when --out-dir is set"),
                )
                .arg(Arg::new("biome").long("biome"))
                .arg(
                    Arg::new("tex-resolution")
                        .long("tex-resolution")
                        .default_value("512"),
                )
                .arg(
                    Arg::new("no-textures")
                        .long("no-textures")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("mesh-scale")
                        .long("mesh-scale")
                        .default_value("0.05"),
                )
                .arg(Arg::new("theme").long("theme").default_value("dark"))
                .arg(
                    Arg::new("png-width")
                        .long("png-width")
                        .default_value("1200"),
                )
                .arg(Arg::new("tile-size").long("tile-size").default_value("16"))
                .arg(
                    Arg::new("out-dir")
                        .long("out-dir")
                        .help("Directory to write matching floor exports"),
                )
                .arg(
                    Arg::new("summary")
                        .long("summary")
                        .help("Path to write JSON summary (omit for stdout)"),
                ),
        )
        .subcommand(
            Command::new("hash")
                .about("Compute or verify deterministic floor hashes across sizes and layouts")
                .arg(
                    Arg::new("size")
                        .long("size")
                        .default_value("all")
                        .help("all | small | medium | large | huge"),
                )
                .arg(
                    Arg::new("layout")
                        .long("layout")
                        .default_value("both")
                        .help("grid | growth | both"),
                )
                .arg(
                    Arg::new("count")
                        .long("count")
                        .default_value("5")
                        .help("Seeds per (layout, size) pair"),
                )
                .arg(
                    Arg::new("check")
                        .long("check")
                        .help("Compare computed hashes against a saved baseline JSON"),
                ),
        )
        .subcommand(
            Command::new("profile")
                .about("Time every step the app runs for a map: draws, phases, validation, mesh, metrics")
                .arg(Arg::new("size").long("size").default_value("huge"))
                .arg(Arg::new("preset").long("preset"))
                .arg(Arg::new("params").long("params"))
                .arg(
                    Arg::new("grid")
                        .long("grid")
                        .default_value("")
                        .help("Comma-separated square grid sides, e.g. 16,32,64"),
                )
                .arg(Arg::new("from").long("from").default_value("1"))
                .arg(Arg::new("count").long("count").default_value("1"))
                .arg(
                    Arg::new("attempts")
                        .long("attempts")
                        .default_value("8")
                        .help("Draws before giving up on a valid floor (the app uses 8)"),
                )
                .arg(
                    Arg::new("skip-metrics")
                        .long("skip-metrics")
                        .action(ArgAction::SetTrue),
                ),
        )
        .subcommand(
            Command::new("validate")
                .about("Validate a Λ JSON parameter file against Tapiti's domain rules")
                .arg(Arg::new("file").required(true).help("Path to Λ JSON file")),
        )
        .subcommand(
            Command::new("presets")
                .about("List built-in creative presets or emit one preset's Λ JSON")
                .arg(
                    Arg::new("show")
                        .long("show")
                        .help("Emit Λ JSON for a preset slug"),
                )
                .arg(Arg::new("size").long("size").default_value("medium"))
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(ArgAction::SetTrue)
                        .help("Print preset list as JSON"),
                ),
        )
}

fn dispatch_generate(sub: &clap::ArgMatches) -> Result<(), CliError> {
    let seed: u32 = sub
        .get_one::<String>("seed")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Params("seed must be an unsigned 32-bit integer".into()))?;
    let size = parse_size(
        sub.get_one::<String>("size")
            .map_or("medium", String::as_str),
    )?;
    let floors = sub
        .get_one::<String>("floors")
        .map(|s| {
            s.parse::<usize>()
                .map_err(|_| CliError::Params("floors must be a positive integer".into()))
        })
        .transpose()?;
    let preset_slug = sub.get_one::<String>("preset").map(String::as_str);
    let params = load_params(
        size,
        preset_slug,
        sub.get_one::<String>("params")
            .map(PathBuf::from)
            .as_deref(),
        floors,
        sub.get_flag("progression"),
    )?;
    let format = ExportFormat::parse(
        sub.get_one::<String>("format")
            .map_or("json", String::as_str),
    )?;
    let biome = parse_biome(
        sub.get_one::<String>("biome").map(String::as_str),
        preset_slug,
    )?;
    let tex_resolution = parse_tex_resolution(
        sub.get_one::<String>("tex-resolution")
            .map_or("512", String::as_str),
    )?;
    let mesh_scale: f32 = sub
        .get_one::<String>("mesh-scale")
        .and_then(|s| s.parse().ok())
        .filter(|v: &f32| v.is_finite() && *v > 0.0)
        .ok_or_else(|| CliError::Params("mesh-scale must be a positive number".into()))?;
    let png_width: u32 = sub
        .get_one::<String>("png-width")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Params("png-width must be an integer".into()))?;
    let tile_size: f64 = sub
        .get_one::<String>("tile-size")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Params("tile-size must be a number".into()))?;
    run_generate(&GenerateArgs {
        seed,
        params,
        format,
        theme: parse_theme(
            sub.get_one::<String>("theme")
                .map_or("dark", String::as_str),
        ),
        grid_overlay: sub.get_flag("grid"),
        labels: sub.get_flag("labels"),
        png_width,
        tile_size,
        biome,
        tex_resolution,
        embed_textures: !sub.get_flag("no-textures"),
        mesh_scale,
        out: sub.get_one::<String>("out").map(PathBuf::from),
    })
}

fn dispatch_batch(sub: &clap::ArgMatches) -> Result<(), CliError> {
    let from: u32 = sub
        .get_one::<String>("from")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Params("from must be an unsigned 32-bit integer".into()))?;
    let count: u32 = sub
        .get_one::<String>("count")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Params("count must be an integer".into()))?;
    let size = parse_size(
        sub.get_one::<String>("size")
            .map_or("medium", String::as_str),
    )?;
    let preset_slug = sub.get_one::<String>("preset").map(String::as_str);
    let params = load_params(
        size,
        preset_slug,
        sub.get_one::<String>("params")
            .map(PathBuf::from)
            .as_deref(),
        None,
        false,
    )?;
    let filter = MetricFilter::parse(sub.get_one::<String>("filter").map_or("", String::as_str))?;
    let format = ExportFormat::parse(
        sub.get_one::<String>("format")
            .map_or("svg", String::as_str),
    )?;
    let biome = parse_biome(
        sub.get_one::<String>("biome").map(String::as_str),
        preset_slug,
    )?;
    let tex_resolution = parse_tex_resolution(
        sub.get_one::<String>("tex-resolution")
            .map_or("512", String::as_str),
    )?;
    let mesh_scale: f32 = sub
        .get_one::<String>("mesh-scale")
        .and_then(|s| s.parse().ok())
        .filter(|v: &f32| v.is_finite() && *v > 0.0)
        .ok_or_else(|| CliError::Params("mesh-scale must be a positive number".into()))?;
    let png_width: u32 = sub
        .get_one::<String>("png-width")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Params("png-width must be an integer".into()))?;
    let tile_size: f64 = sub
        .get_one::<String>("tile-size")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Params("tile-size must be a number".into()))?;
    run_batch(&BatchArgs {
        params,
        from,
        count,
        filter,
        format,
        theme: parse_theme(
            sub.get_one::<String>("theme")
                .map_or("dark", String::as_str),
        ),
        png_width,
        tile_size,
        biome,
        tex_resolution,
        embed_textures: !sub.get_flag("no-textures"),
        mesh_scale,
        out_dir: sub.get_one::<String>("out-dir").map(PathBuf::from),
        summary: sub.get_one::<String>("summary").map(PathBuf::from),
    })
}

fn dispatch_profile(sub: &clap::ArgMatches) -> Result<(), CliError> {
    let number = |name: &str| -> Result<u32, CliError> {
        sub.get_one::<String>(name)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| CliError::Params(format!("{name} must be an unsigned integer")))
    };
    let grids = sub
        .get_one::<String>("grid")
        .map_or("", String::as_str)
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            s.trim()
                .parse()
                .map_err(|_| CliError::Params("grid must be a list of integers".into()))
        })
        .collect::<Result<Vec<i32>, _>>()?;
    run_profile(&ProfileArgs {
        params: load_params(
            parse_size(sub.get_one::<String>("size").map_or("huge", String::as_str))?,
            sub.get_one::<String>("preset").map(String::as_str),
            sub.get_one::<String>("params")
                .map(PathBuf::from)
                .as_deref(),
            None,
            false,
        )?,
        grids,
        from: number("from")?,
        count: number("count")?,
        attempts: number("attempts")?,
        skip_metrics: sub.get_flag("skip-metrics"),
    })
}

fn run() -> Result<(), CliError> {
    let matches = cli().get_matches();
    match matches.subcommand() {
        Some(("generate", sub)) => dispatch_generate(sub),
        Some(("batch", sub)) => dispatch_batch(sub),
        Some(("hash", sub)) => {
            let count: u32 = sub
                .get_one::<String>("count")
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| CliError::Params("count must be an integer".into()))?;
            run_hash(
                sub.get_one::<String>("size").map(String::as_str),
                sub.get_one::<String>("layout")
                    .map_or("both", String::as_str),
                count,
                sub.get_one::<String>("check").map(PathBuf::from).as_deref(),
            )
        }
        Some(("profile", sub)) => dispatch_profile(sub),
        Some(("validate", sub)) => {
            let file = sub
                .get_one::<String>("file")
                .map(PathBuf::from)
                .ok_or_else(|| CliError::Params("missing file argument".into()))?;
            run_validate(&file)
        }
        Some(("presets", sub)) => {
            let size = parse_size(
                sub.get_one::<String>("size")
                    .map_or("medium", String::as_str),
            )?;
            run_presets(
                sub.get_one::<String>("show").map(String::as_str),
                size,
                sub.get_flag("json"),
            )
        }
        _ => Ok(()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
