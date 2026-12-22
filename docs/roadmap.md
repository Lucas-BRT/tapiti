# Roadmap

Tapiti v0.2 is complete. This page tracks what is shipped and what remains open for future releases.

## Operational / future

- **Publishing crates on crates.io** once the v0.2 API stabilizes.
- **Code signing** for Windows (Authenticode) and macOS (Developer ID + notarization).
- **Global scoring of topology profiles** as described in the [model](model).

## Done (v0.2): 3D, exports and workbench

- **GPU-procedural 3D PBR & playable Walk mode:** screen-space GPU procedural materials (`StoneDungeon`, `MossyCatacomb`, `SandstoneVault`, `ObsidianKeep`) with Cook-Torrance GGX lighting, 4× MSAA, SDF wall-base AO, wall torch sconces & animated flames, SDF wall-sliding Walk collision, backface-culled ceiling, interactive 3D minimap, guided Auto-Walk tour, and full 3D state in `/lab` permalinks.
- **Engine & tabletop production exports:** meter-scaled `.glb` exports (`3 m` walls) with embedded PBR PNG maps and `KHR_lights_punctual` torch lights, Universal VTT (`.dd2vtt`) with dynamic lighting walls/portals/lights, multi-floor campaign `.zip` bundles, and full CLI parity (`--biome`, `--tex-resolution`, `--no-textures`, `--mesh-scale`, `--format dd2vtt`).
- **Creative workbench ergonomics & web UX:** live parameter sliders alongside numeric inputs, collapsible side panel (`Alt+B`), interactive 2D pin shape/role selection, pin dragging, and right-click single constraint removal, plus streaming `/lab` WebAssembly progress bar and optional `wasm-opt -Oz`.

## Done (v0.2): foundations

- **Growth layout maturity:** higher main-room and leaf-chamber fill rates, plus redundant inter-island bridges (`minExitRoutes > 1` with `islands > 1`).
- **Gameplay layers & constraints:** optional deterministic progression (zones, semantic room tags, lock-and-key pairs with solvability check V7), multi-floor campaigns (`campaign`), and human-in-the-loop constraints (pinned rooms and forbidden zones, V8).
- **Shared 3D mesh & multi-format exports:** deterministic Rust 3D geometry (`tapiti-mesh`) exporting `.glb`/`.obj`, plus supersampled PNG, Floor JSON v1, Tiled `.tmj`, LDtk `.ldtk`, and collision grids in `tapiti-render`.
- **Headless CLI (`tapiti-cli`)** for single/batch generation, metric filtering, multi-format exports, validation, presets, and determinism hashing.
- **Unified GPUI workbench (Desktop & `/lab` Web):** single `crates/tapiti-ui` crate built with GPUI + `gpui-component` compiling to both native desktop and `wasm32-unknown-unknown` (full-bleed `/lab` with dedicated Web Worker), with 7 creative presets, Simple/Advanced parameter tiers, shareable `/lab` URL permalinks, Seed Explorer, undo/redo, favorites, interactive Pin/Forbid 2D tools, and shared `wgpu` WGSL 3D rendering (`Orbit` and `Walk`).
- **Model & validation:** Rust generator, validator (V1–V8 + T1–T5), core `Params::validate()`, `Delaunay` proximity, and active junction conductance ($\omega_h$) in junction weighting and Kron-reduced $\lambda_2$, byte-for-byte deterministic across native and WebAssembly.
- **Distribution & docs:** Native desktop app with progressive drawing, tagged releases with binaries (`.tar.gz`, `.deb`, `.rpm`, Windows `.exe`/`.zip`, macOS `Tapiti.app`) and signed build provenance, public website, docs, and WebAssembly browser lab.

Found something missing? [Open an issue](https://github.com/Lucas-BRT/tapiti/issues).
