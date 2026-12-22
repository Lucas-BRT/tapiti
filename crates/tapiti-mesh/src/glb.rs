//! Pure-Rust deterministic `glTF` 2.0 Binary (`.glb`) exporter with optional embedded procedural PBR textures.

use crate::textures::{
    MaterialBiome, TextureResolution, TextureSet, encode_png_rgba, generate_biome_textures,
};
use crate::{FloorMesh, MeshError, SubMesh};
use serde_json::{Value, json};

const GLB_MAGIC: &[u8; 4] = b"glTF";
const GLB_VERSION: u32 = 2;
const CHUNK_JSON: &[u8; 4] = b"JSON";
const CHUNK_BIN: &[u8; 4] = b"BIN\0";
const FLOAT_TYPE: u32 = 5126;
const UNSIGNED_INT_TYPE: u32 = 5125;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const LINEAR: u32 = 9729;
const LINEAR_MIPMAP_LINEAR: u32 = 9987;
const REPEAT: u32 = 10497;

/// Options controlling `.glb` export (biome, embedded texture resolution, texture & light toggles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlbOptions {
    pub biome: MaterialBiome,
    pub resolution: TextureResolution,
    pub embed_textures: bool,
    pub embed_lights: bool,
}

impl Default for GlbOptions {
    fn default() -> Self {
        Self {
            biome: MaterialBiome::StoneDungeon,
            resolution: TextureResolution::Medium512,
            embed_textures: true,
            embed_lights: true,
        }
    }
}

struct BinBuilder {
    bytes: Vec<u8>,
    buffer_views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
}

impl BinBuilder {
    const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            buffer_views: Vec::new(),
            accessors: Vec::new(),
            images: Vec::new(),
            textures: Vec::new(),
        }
    }

    fn pad4(&mut self) {
        while !self.bytes.len().is_multiple_of(4) {
            self.bytes.push(0);
        }
    }

    fn push_f32_slice(&mut self, values: &[f32], target: u32) -> usize {
        self.pad4();
        let offset = self.bytes.len();
        for &v in values {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
        let len = self.bytes.len() - offset;
        let view_idx = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": len,
            "target": target,
        }));
        view_idx
    }

    fn push_u32_slice(&mut self, values: &[u32], target: u32) -> usize {
        self.pad4();
        let offset = self.bytes.len();
        for &v in values {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
        let len = self.bytes.len() - offset;
        let view_idx = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": len,
            "target": target,
        }));
        view_idx
    }

    fn push_png_texture(&mut self, name: &str, png_bytes: &[u8]) -> usize {
        self.pad4();
        let offset = self.bytes.len();
        self.bytes.extend_from_slice(png_bytes);
        let len = png_bytes.len();
        let view_idx = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": len,
        }));
        let img_idx = self.images.len();
        self.images.push(json!({
            "name": name,
            "bufferView": view_idx,
            "mimeType": "image/png",
        }));
        let tex_idx = self.textures.len();
        self.textures.push(json!({
            "sampler": 0,
            "source": img_idx,
        }));
        tex_idx
    }

    fn add_material_textures(
        &mut self,
        prefix: &str,
        set: &TextureSet,
    ) -> Result<(usize, usize, usize), MeshError> {
        let albedo_png = encode_png_rgba(set.width, set.height, &set.albedo_rgba)?;
        let normal_png = encode_png_rgba(set.width, set.height, &set.normal_rgba)?;
        let orm_png = encode_png_rgba(set.width, set.height, &set.orm_rgba)?;
        let albedo_tex = self.push_png_texture(&format!("{prefix}_albedo"), &albedo_png);
        let normal_tex = self.push_png_texture(&format!("{prefix}_normal"), &normal_png);
        let orm_tex = self.push_png_texture(&format!("{prefix}_orm"), &orm_png);
        Ok((albedo_tex, normal_tex, orm_tex))
    }

    fn add_submesh(&mut self, sub: &SubMesh, material_index: usize) -> Option<Value> {
        if sub.vertices.is_empty() || sub.indices.is_empty() {
            return None;
        }
        let count = sub.vertices.len();
        let mut positions = Vec::with_capacity(count * 3);
        let mut normals = Vec::with_capacity(count * 3);
        let mut tangents = Vec::with_capacity(count * 4);
        let mut uvs = Vec::with_capacity(count * 2);
        let mut colors = Vec::with_capacity(count * 4);
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        for v in &sub.vertices {
            for k in 0..3 {
                min_p[k] = min_p[k].min(v.position[k]);
                max_p[k] = max_p[k].max(v.position[k]);
            }
            positions.extend_from_slice(&v.position);
            normals.extend_from_slice(&v.normal);
            tangents.extend_from_slice(&v.tangent);
            uvs.extend_from_slice(&v.uv);
            colors.extend_from_slice(&v.color);
        }

        let pos_view = self.push_f32_slice(&positions, ARRAY_BUFFER);
        let pos_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": pos_view,
            "componentType": FLOAT_TYPE,
            "count": count,
            "type": "VEC3",
            "min": [min_p[0], min_p[1], min_p[2]],
            "max": [max_p[0], max_p[1], max_p[2]],
        }));

        let nrm_view = self.push_f32_slice(&normals, ARRAY_BUFFER);
        let nrm_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": nrm_view,
            "componentType": FLOAT_TYPE,
            "count": count,
            "type": "VEC3",
        }));

        let tan_view = self.push_f32_slice(&tangents, ARRAY_BUFFER);
        let tan_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": tan_view,
            "componentType": FLOAT_TYPE,
            "count": count,
            "type": "VEC4",
        }));

        let uv_view = self.push_f32_slice(&uvs, ARRAY_BUFFER);
        let uv_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": uv_view,
            "componentType": FLOAT_TYPE,
            "count": count,
            "type": "VEC2",
        }));

        let col_view = self.push_f32_slice(&colors, ARRAY_BUFFER);
        let col_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": col_view,
            "componentType": FLOAT_TYPE,
            "count": count,
            "type": "VEC4",
        }));

        let idx_view = self.push_u32_slice(&sub.indices, ELEMENT_ARRAY_BUFFER);
        let idx_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": idx_view,
            "componentType": UNSIGNED_INT_TYPE,
            "count": sub.indices.len(),
            "type": "SCALAR",
        }));

        Some(json!({
            "name": sub.name,
            "primitives": [{
                "attributes": {
                    "POSITION": pos_acc,
                    "NORMAL": nrm_acc,
                    "TANGENT": tan_acc,
                    "TEXCOORD_0": uv_acc,
                    "COLOR_0": col_acc,
                },
                "indices": idx_acc,
                "material": material_index,
            }],
        }))
    }
}

fn textured_pbr_material(
    name: &str,
    albedo_tex: usize,
    normal_tex: usize,
    orm_tex: usize,
    double_sided: bool,
) -> Value {
    json!({
        "name": name,
        "pbrMetallicRoughness": {
            "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
            "baseColorTexture": { "index": albedo_tex },
            "metallicFactor": 1.0,
            "roughnessFactor": 1.0,
            "metallicRoughnessTexture": { "index": orm_tex },
        },
        "normalTexture": { "index": normal_tex, "scale": 1.0 },
        "occlusionTexture": { "index": orm_tex, "strength": 0.85 },
        "doubleSided": double_sided,
    })
}

fn build_materials(bin: &mut BinBuilder, opts: GlbOptions) -> Result<Vec<Value>, MeshError> {
    let flames = json!({
        "name": "Flames",
        "pbrMetallicRoughness": {
            "baseColorFactor": [1.0, 0.72, 0.25, 0.9],
            "metallicFactor": 0.0,
            "roughnessFactor": 1.0,
        },
        "emissiveFactor": [1.0, 0.55, 0.15],
        "alphaMode": "BLEND",
        "doubleSided": true,
    });
    if opts.embed_textures {
        let texs = generate_biome_textures(opts.biome, opts.resolution);
        let (fa, fnm, form) = bin.add_material_textures("floor", &texs.floor)?;
        let (wa, wnm, worm) = bin.add_material_textures("walls", &texs.walls)?;
        let (pa, pnm, porm) = bin.add_material_textures("pillars", &texs.pillars)?;
        let (sa, snm, sorm) = bin.add_material_textures("sconces", &texs.sconce)?;
        Ok(vec![
            textured_pbr_material("Floor", fa, fnm, form, false),
            textured_pbr_material("Walls", wa, wnm, worm, true),
            textured_pbr_material("Pillars", pa, pnm, porm, false),
            textured_pbr_material("Sconces", sa, snm, sorm, false),
            flames,
        ])
    } else {
        Ok(vec![
            json!({
                "name": "Floor",
                "pbrMetallicRoughness": {
                    "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                    "metallicFactor": 0.0,
                    "roughnessFactor": 0.88,
                },
            }),
            json!({
                "name": "Walls",
                "pbrMetallicRoughness": {
                    "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                    "metallicFactor": 0.0,
                    "roughnessFactor": 0.92,
                },
                "doubleSided": true,
            }),
            json!({
                "name": "Pillars",
                "pbrMetallicRoughness": {
                    "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                    "metallicFactor": 0.05,
                    "roughnessFactor": 0.85,
                },
            }),
            json!({
                "name": "Sconces",
                "pbrMetallicRoughness": {
                    "baseColorFactor": [0.25, 0.23, 0.22, 1.0],
                    "metallicFactor": 0.88,
                    "roughnessFactor": 0.42,
                },
            }),
            flames,
        ])
    }
}

fn attach_punctual_lights(gltf: &mut Value, scale: f32) {
    if let Some(obj) = gltf.as_object_mut() {
        let range = (280.0 * scale).max(4.0);
        obj.insert("extensionsUsed".into(), json!(["KHR_lights_punctual"]));
        obj.insert(
            "extensions".into(),
            json!({
                "KHR_lights_punctual": {
                    "lights": [{
                        "name": "TorchLight",
                        "type": "point",
                        "color": [1.0, 0.62, 0.25],
                        "intensity": 25.0,
                        "range": range,
                    }],
                },
            }),
        );
    }
}

/// Encodes a [`FloorMesh`] into a self-contained deterministic `glTF` 2.0 Binary (`.glb`) buffer
/// using [`GlbOptions::default`] (Stone Dungeon biome, 512px embedded PBR textures).
///
/// # Errors
///
/// Returns [`MeshError`] if JSON/PNG serialization fails or the binary buffer exceeds 4 GiB.
pub fn export_glb(mesh: &FloorMesh) -> Result<Vec<u8>, MeshError> {
    export_glb_with_options(mesh, GlbOptions::default())
}

/// Encodes a [`FloorMesh`] into a self-contained deterministic `glTF` 2.0 Binary (`.glb`) buffer
/// with explicit material biome and embedded PBR texture options.
///
/// # Errors
///
/// Returns [`MeshError`] if JSON/PNG serialization fails or the binary buffer exceeds 4 GiB.
pub fn export_glb_with_options(mesh: &FloorMesh, opts: GlbOptions) -> Result<Vec<u8>, MeshError> {
    let mut bin = BinBuilder::new();
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();
    let mut root_nodes = Vec::new();

    for (mat_idx, sub) in [
        (0usize, &mesh.floor),
        (0usize, &mesh.ceiling),
        (1usize, &mesh.walls),
        (2usize, &mesh.pillars),
        (3usize, &mesh.sconces),
        (4usize, &mesh.flames),
    ] {
        if let Some(m) = bin.add_submesh(sub, mat_idx) {
            let mesh_idx = meshes.len();
            meshes.push(m);
            let node_idx = nodes.len();
            nodes.push(json!({ "name": sub.name, "mesh": mesh_idx }));
            root_nodes.push(node_idx);
        }
    }

    let has_lights = opts.embed_lights && !mesh.torches.is_empty();
    if has_lights {
        for (idx, torch) in mesh.torches.iter().enumerate() {
            let node_idx = nodes.len();
            nodes.push(json!({
                "name": format!("Torch_{idx:02}"),
                "translation": torch.position,
                "extensions": { "KHR_lights_punctual": { "light": 0 } },
            }));
            root_nodes.push(node_idx);
        }
    }

    let materials = build_materials(&mut bin, opts)?;
    bin.pad4();

    let mut gltf = json!({
        "asset": {
            "version": "2.0",
            "generator": concat!("tapiti-mesh ", env!("CARGO_PKG_VERSION")),
        },
        "scene": 0,
        "scenes": [{ "name": "TapitiFloor", "nodes": root_nodes }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "buffers": [{ "byteLength": bin.bytes.len() }],
        "bufferViews": bin.buffer_views,
        "accessors": bin.accessors,
    });

    if has_lights {
        attach_punctual_lights(&mut gltf, mesh.scale);
    }

    if !bin.images.is_empty()
        && let Some(obj) = gltf.as_object_mut()
    {
        obj.insert(
            "samplers".into(),
            json!([{
                "magFilter": LINEAR,
                "minFilter": LINEAR_MIPMAP_LINEAR,
                "wrapS": REPEAT,
                "wrapT": REPEAT,
            }]),
        );
        obj.insert("images".into(), Value::Array(bin.images));
        obj.insert("textures".into(), Value::Array(bin.textures));
    }

    let mut json_bytes = serde_json::to_vec(&gltf)?;
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12usize
        .checked_add(8)
        .and_then(|v| v.checked_add(json_bytes.len()))
        .and_then(|v| v.checked_add(8))
        .and_then(|v| v.checked_add(bin.bytes.len()))
        .ok_or(MeshError::BufferTooLarge)?;
    let total_u32 = u32::try_from(total_len).map_err(|_| MeshError::BufferTooLarge)?;
    let json_u32 = u32::try_from(json_bytes.len()).map_err(|_| MeshError::BufferTooLarge)?;
    let bin_u32 = u32::try_from(bin.bytes.len()).map_err(|_| MeshError::BufferTooLarge)?;

    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(GLB_MAGIC);
    out.extend_from_slice(&GLB_VERSION.to_le_bytes());
    out.extend_from_slice(&total_u32.to_le_bytes());
    out.extend_from_slice(&json_u32.to_le_bytes());
    out.extend_from_slice(CHUNK_JSON);
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&bin_u32.to_le_bytes());
    out.extend_from_slice(CHUNK_BIN);
    out.extend_from_slice(&bin.bytes);
    Ok(out)
}
