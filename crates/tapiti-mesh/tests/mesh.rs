//! Tests for deterministic 3D mesh construction, procedural PBR textures, and `.glb` / `.obj` exporters.

use serde_json::Value;
use tapiti_core::params::{Size, rich_of_size};
use tapiti_core::stage::stage;
use tapiti_mesh::{
    GlbOptions, MaterialBiome, MeshOptions, MipKind, TextureResolution, build_floor_mesh,
    export_glb, export_glb_with_options, export_obj, generate_biome_textures, generate_mip_chain,
};

#[test]
fn mesh_glb_and_obj_are_deterministic_and_structurally_valid() {
    let p = rich_of_size(Size::Small);
    let s = stage(7, &p, 8);
    let opts = MeshOptions::default();

    let m1 = build_floor_mesh(&s.d, &opts);
    let m2 = build_floor_mesh(&s.d, &opts);
    assert!(!m1.floor.vertices.is_empty(), "floor mesh has vertices");
    assert!(!m1.walls.vertices.is_empty(), "wall mesh has vertices");
    assert!(!m1.torches.is_empty(), "wall torches placed");
    assert!(!m1.sconces.vertices.is_empty(), "sconce geometry built");
    assert!(!m1.flames.vertices.is_empty(), "flame quads built");
    assert!(!m1.walk_path.is_empty(), "walk path built");

    let glb1 = export_glb(&m1).expect("glb export");
    let glb2 = export_glb(&m2).expect("glb export");
    assert_eq!(glb1, glb2, "GLB output must be byte-for-byte deterministic");
    assert_eq!(&glb1[0..4], b"glTF", "GLB magic");
    assert_eq!(u32::from_le_bytes([glb1[4], glb1[5], glb1[6], glb1[7]]), 2);
    let total_len = u32::from_le_bytes([glb1[8], glb1[9], glb1[10], glb1[11]]) as usize;
    assert_eq!(total_len, glb1.len(), "GLB total length matches buffer");
    assert_eq!(glb1.len() % 4, 0, "GLB 4-byte aligned");

    let json_len = u32::from_le_bytes([glb1[12], glb1[13], glb1[14], glb1[15]]) as usize;
    assert_eq!(&glb1[16..20], b"JSON");
    assert_eq!(json_len % 4, 0);
    let json_slice = &glb1[20..(20 + json_len)];
    let gltf: Value = serde_json::from_slice(json_slice).expect("valid glTF JSON chunk");
    assert_eq!(gltf["asset"]["version"], "2.0");
    let meshes = gltf["meshes"].as_array().expect("meshes");
    assert!(!meshes.is_empty(), "glTF has meshes");
    for m in meshes {
        let attrs = &m["primitives"][0]["attributes"];
        assert!(
            attrs["TANGENT"].is_u64(),
            "primitive emits TANGENT accessor"
        );
    }
    let images = gltf["images"].as_array().expect("embedded PBR PNG images");
    assert_eq!(images.len(), 12, "4 materials x 3 PBR maps");
    assert_eq!(gltf["textures"].as_array().expect("textures").len(), 12);
    assert_eq!(
        gltf["extensionsUsed"],
        serde_json::json!(["KHR_lights_punctual"])
    );
    assert_eq!(
        gltf["extensions"]["KHR_lights_punctual"]["lights"]
            .as_array()
            .expect("punctual lights")
            .len(),
        1
    );
    assert!(
        !m1.ceiling.vertices.is_empty() && m1.ceiling.vertices.len() == m1.floor.vertices.len(),
        "ceiling mirrors floor vertices"
    );

    let bin_hdr = 20 + json_len;
    assert_eq!(&glb1[(bin_hdr + 4)..(bin_hdr + 8)], b"BIN\0");

    let obj1 = export_obj(&m1);
    let obj2 = export_obj(&m2);
    assert_eq!(obj1, obj2, "OBJ output must be deterministic");
    assert!(obj1.contains("g Floor") && obj1.contains("g Walls") && obj1.contains("g Sconces"));
    assert!(obj1.contains("\nf "));
}

#[test]
fn floor_mesh_emits_valid_tangents_ao_and_packed_stride() {
    let p = rich_of_size(Size::Small);
    let s = stage(11, &p, 8);
    let mesh = build_floor_mesh(&s.d, &MeshOptions::default());

    for sub in [&mesh.floor, &mesh.walls, &mesh.pillars, &mesh.sconces] {
        assert_eq!(sub.pack_vertices_le().len(), sub.vertices.len() * 64);
        for v in &sub.vertices {
            let tlen = (v.tangent[0].mul_add(
                v.tangent[0],
                v.tangent[1].mul_add(v.tangent[1], v.tangent[2] * v.tangent[2]),
            ))
            .sqrt();
            assert!((tlen - 1.0).abs() < 1e-3, "unit tangent length: {tlen}");
            assert!(
                (v.tangent[3].abs() - 1.0).abs() < 1e-6,
                "tangent handedness must be +/-1"
            );
            assert!(
                (0.40..=1.0).contains(&v.color[3]),
                "baked AO stays in [0.40, 1.0], got {}",
                v.color[3]
            );
        }
    }
    assert!(
        mesh.walls.vertices.iter().any(|v| v.color[3] < 0.6),
        "walls include darkened base-contact AO skirt"
    );
    assert!(
        mesh.walls.vertices.iter().any(|v| v.color[3] > 0.95),
        "upper walls reach full AO"
    );
}

#[test]
fn textures_are_deterministic_and_tileable() {
    for biome in MaterialBiome::ALL {
        let a = generate_biome_textures(biome, TextureResolution::Low256);
        let b = generate_biome_textures(biome, TextureResolution::Low256);
        assert_eq!(a.floor.albedo_rgba, b.floor.albedo_rgba);
        assert_eq!(a.walls.normal_rgba, b.walls.normal_rgba);
        assert_eq!(a.pillars.orm_rgba, b.pillars.orm_rgba);
        assert_eq!(a.sconce.albedo_rgba, b.sconce.albedo_rgba);

        // Verify seamless periodic wrap across opposite edges of floor & walls.
        for set in [&a.floor, &a.walls, &a.pillars] {
            let w = set.width as usize;
            let mut max_edge_diff = 0u8;
            for y in 0..w {
                let left = (y * w) * 4;
                let right = (y * w + (w - 1)) * 4;
                let top = y * 4;
                let bot = ((w - 1) * w + y) * 4;
                for ch in 0..3 {
                    max_edge_diff = max_edge_diff
                        .max(set.albedo_rgba[left + ch].abs_diff(set.albedo_rgba[right + ch]));
                    max_edge_diff = max_edge_diff
                        .max(set.albedo_rgba[top + ch].abs_diff(set.albedo_rgba[bot + ch]));
                }
            }
            assert!(
                max_edge_diff < 95,
                "biome {biome:?} edge wrap diff too steep: {max_edge_diff}",
            );
        }
    }

    let t = generate_biome_textures(MaterialBiome::ObsidianKeep, TextureResolution::Low256);
    let mips = generate_mip_chain(
        t.floor.width,
        t.floor.height,
        &t.floor.normal_rgba,
        MipKind::Normal,
    );
    assert_eq!(mips.len(), 9, "256 -> 128 -> ... -> 1 has 9 mip levels");
    assert_eq!(mips.last().expect("last mip").0, 1);
}

#[test]
fn glb_options_control_biome_and_texture_embedding() {
    let p = rich_of_size(Size::Small);
    let s = stage(3, &p, 8);
    let mesh = build_floor_mesh(&s.d, &MeshOptions::default());

    let untextured = export_glb_with_options(
        &mesh,
        GlbOptions {
            biome: MaterialBiome::SandstoneVault,
            resolution: TextureResolution::Low256,
            embed_textures: false,
            embed_lights: true,
        },
    )
    .expect("untextured glb");
    let textured = export_glb_with_options(
        &mesh,
        GlbOptions {
            biome: MaterialBiome::SandstoneVault,
            resolution: TextureResolution::Low256,
            embed_textures: true,
            embed_lights: true,
        },
    )
    .expect("textured glb");
    assert!(
        textured.len() > untextured.len() + 10_000,
        "embedded PBR PNGs should be present in binary chunk"
    );
}

#[test]
fn sdf_walk_collision_prevents_leaving_floor_and_meters_scale_works() {
    let p = rich_of_size(Size::Small);
    let s = stage(7, &p, 8);
    let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
    let sdf = mesh.sdf.as_ref().expect("floor mesh includes SDF");
    let start = mesh.walk_path[0];
    let mut pos = [start[0], start[2]];

    // Push hard in one direction for 100 steps; camera must stay inside walkable space.
    for _ in 0..100 {
        let next = [pos[0] + 8.0, pos[1] + 5.0];
        pos = sdf.resolve_walk_step(pos, next, 10.0, mesh.scale);
    }
    assert!(
        sdf.value_at(f64::from(pos[0]), f64::from(pos[1])) >= 3.0,
        "walk collision failed: escaped into wall/void"
    );

    let meters = build_floor_mesh(&s.d, &MeshOptions::meters());
    assert!(
        (meters.bounds_max[1] - 3.0).abs() < 1e-4,
        "3.0m wall height"
    );
}

#[test]
fn parallel_sdf_is_deterministic_and_adapts_on_large_worlds() {
    let p = rich_of_size(Size::Large);
    let s = stage(5, &p, 8);
    let m1 = build_floor_mesh(&s.d, &MeshOptions::default());
    let m2 = build_floor_mesh(&s.d, &MeshOptions::default());
    assert_eq!(m1.walls.vertices, m2.walls.vertices);
    assert_eq!(m1.contours, m2.contours);
}
