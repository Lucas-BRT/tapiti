//! Deterministic pure-Rust procedural PBR texture synthesis (Albedo sRGB, Tangent Normal,
//! glTF-packed ORM = Occlusion/Roughness/Metallic) with seamless tiling, mipmaps, and PNG encoding.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    reason = "procedural pixel synthesis operates on bounded power-of-two grids and normalized floats"
)]

use crate::MeshError;

/// Thematic stone/metal material biome for the 3D dungeon view and `.glb` export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialBiome {
    #[default]
    StoneDungeon,
    MossyCatacomb,
    SandstoneVault,
    ObsidianKeep,
}

impl MaterialBiome {
    pub const ALL: [Self; 4] = [
        Self::StoneDungeon,
        Self::MossyCatacomb,
        Self::SandstoneVault,
        Self::ObsidianKeep,
    ];

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::StoneDungeon => "stone",
            Self::MossyCatacomb => "mossy",
            Self::SandstoneVault => "sandstone",
            Self::ObsidianKeep => "obsidian",
        }
    }

    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "stone" => Some(Self::StoneDungeon),
            "mossy" => Some(Self::MossyCatacomb),
            "sandstone" => Some(Self::SandstoneVault),
            "obsidian" => Some(Self::ObsidianKeep),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::StoneDungeon => "Stone Dungeon",
            Self::MossyCatacomb => "Mossy Catacomb",
            Self::SandstoneVault => "Sandstone Vault",
            Self::ObsidianKeep => "Obsidian Keep",
        }
    }

    #[must_use]
    pub fn for_preset(slug: Option<&str>) -> Self {
        match slug {
            Some("catacomb" | "cavern") => Self::MossyCatacomb,
            Some("central-hub" | "archipelago") => Self::SandstoneVault,
            Some("fortress") => Self::ObsidianKeep,
            _ => Self::StoneDungeon,
        }
    }
}

/// Configurable square texture resolution for real-time 3D rendering and `.glb` embedding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureResolution {
    Low256,
    #[default]
    Medium512,
    High1024,
}

impl TextureResolution {
    pub const ALL: [Self; 3] = [Self::Low256, Self::Medium512, Self::High1024];

    #[must_use]
    pub const fn px(self) -> u32 {
        match self {
            Self::Low256 => 256,
            Self::Medium512 => 512,
            Self::High1024 => 1024,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low256 => "256px",
            Self::Medium512 => "512px",
            Self::High1024 => "1024px",
        }
    }
}

/// One tileable PBR material texture set (`Albedo` sRGB, tangent-space `Normal`, and glTF `ORM`).
#[derive(Clone, Debug)]
pub struct TextureSet {
    pub width: u32,
    pub height: u32,
    /// sRGB RGBA albedo bytes (`width * height * 4`).
    pub albedo_rgba: Vec<u8>,
    /// Linear tangent-space normal map (`+Y` up, glTF/OpenGL convention).
    pub normal_rgba: Vec<u8>,
    /// glTF 2.0 standard packed map: `R = AO`, `G = Roughness`, `B = Metallic`, `A = 255`.
    pub orm_rgba: Vec<u8>,
}

/// Complete set of procedural PBR materials for one [`MaterialBiome`].
#[derive(Clone, Debug)]
pub struct BiomeTextures {
    pub biome: MaterialBiome,
    pub resolution: TextureResolution,
    pub floor: TextureSet,
    pub walls: TextureSet,
    pub pillars: TextureSet,
    pub sconce: TextureSet,
}

/// Mipmap downsampling semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MipKind {
    Srgb,
    Linear,
    Normal,
}

#[derive(Clone, Copy)]
struct BiomeColors {
    floor_base: [f32; 3],
    floor_alt: [f32; 3],
    floor_mortar: [f32; 3],
    wall_base: [f32; 3],
    wall_alt: [f32; 3],
    wall_mortar: [f32; 3],
    pillar_base: [f32; 3],
    pillar_mortar: [f32; 3],
    crevice_accent: [f32; 3],
    crevice_strength: f32,
    sconce_metal: [f32; 3],
    base_roughness: f32,
    specular_rock: bool,
}

const fn biome_colors(biome: MaterialBiome) -> BiomeColors {
    match biome {
        MaterialBiome::StoneDungeon => BiomeColors {
            floor_base: [0.34, 0.36, 0.40],
            floor_alt: [0.43, 0.44, 0.47],
            floor_mortar: [0.14, 0.14, 0.16],
            wall_base: [0.44, 0.42, 0.39],
            wall_alt: [0.54, 0.50, 0.45],
            wall_mortar: [0.18, 0.17, 0.16],
            pillar_base: [0.55, 0.53, 0.49],
            pillar_mortar: [0.22, 0.21, 0.19],
            crevice_accent: [0.16, 0.18, 0.16],
            crevice_strength: 0.25,
            sconce_metal: [0.22, 0.20, 0.19],
            base_roughness: 0.78,
            specular_rock: false,
        },
        MaterialBiome::MossyCatacomb => BiomeColors {
            floor_base: [0.24, 0.28, 0.26],
            floor_alt: [0.32, 0.35, 0.31],
            floor_mortar: [0.10, 0.15, 0.10],
            wall_base: [0.34, 0.36, 0.32],
            wall_alt: [0.42, 0.43, 0.38],
            wall_mortar: [0.12, 0.19, 0.11],
            pillar_base: [0.41, 0.44, 0.39],
            pillar_mortar: [0.14, 0.22, 0.12],
            crevice_accent: [0.16, 0.34, 0.13],
            crevice_strength: 0.72,
            sconce_metal: [0.20, 0.24, 0.21],
            base_roughness: 0.70,
            specular_rock: false,
        },
        MaterialBiome::SandstoneVault => BiomeColors {
            floor_base: [0.64, 0.53, 0.37],
            floor_alt: [0.73, 0.62, 0.44],
            floor_mortar: [0.36, 0.28, 0.19],
            wall_base: [0.70, 0.58, 0.41],
            wall_alt: [0.78, 0.67, 0.48],
            wall_mortar: [0.40, 0.31, 0.21],
            pillar_base: [0.76, 0.66, 0.49],
            pillar_mortar: [0.42, 0.33, 0.22],
            crevice_accent: [0.48, 0.38, 0.24],
            crevice_strength: 0.35,
            sconce_metal: [0.58, 0.44, 0.22],
            base_roughness: 0.84,
            specular_rock: false,
        },
        MaterialBiome::ObsidianKeep => BiomeColors {
            floor_base: [0.12, 0.13, 0.17],
            floor_alt: [0.19, 0.20, 0.26],
            floor_mortar: [0.05, 0.05, 0.07],
            wall_base: [0.16, 0.17, 0.22],
            wall_alt: [0.24, 0.25, 0.31],
            wall_mortar: [0.07, 0.06, 0.09],
            pillar_base: [0.22, 0.23, 0.29],
            pillar_mortar: [0.08, 0.07, 0.10],
            crevice_accent: [0.32, 0.14, 0.08],
            crevice_strength: 0.45,
            sconce_metal: [0.30, 0.26, 0.28],
            base_roughness: 0.38,
            specular_rock: true,
        },
    }
}

/// Generates all 4 deterministic tileable PBR material texture sets for a [`MaterialBiome`].
/// On native targets, the four independent materials are synthesized in parallel across threads.
#[must_use]
pub fn generate_biome_textures(
    biome: MaterialBiome,
    resolution: TextureResolution,
) -> BiomeTextures {
    let size = resolution.px();
    let colors = biome_colors(biome);
    let sconce_size = (size / 2).clamp(128, 256);
    #[cfg(not(target_family = "wasm"))]
    let (floor, walls, pillars, sconce) = std::thread::scope(|scope| {
        let h_floor = scope.spawn(|| build_flagstone_floor(size, &colors));
        let h_walls = scope.spawn(|| build_ashlar_wall(size, &colors));
        let h_pillars = scope.spawn(|| build_carved_pillar(size, &colors));
        let sconce = build_forged_sconce(sconce_size, &colors);
        let floor = h_floor
            .join()
            .unwrap_or_else(|_| build_flagstone_floor(size, &colors));
        let walls = h_walls
            .join()
            .unwrap_or_else(|_| build_ashlar_wall(size, &colors));
        let pillars = h_pillars
            .join()
            .unwrap_or_else(|_| build_carved_pillar(size, &colors));
        (floor, walls, pillars, sconce)
    });
    #[cfg(target_family = "wasm")]
    let (floor, walls, pillars, sconce) = (
        build_flagstone_floor(size, &colors),
        build_ashlar_wall(size, &colors),
        build_carved_pillar(size, &colors),
        build_forged_sconce(sconce_size, &colors),
    );
    BiomeTextures {
        biome,
        resolution,
        floor,
        walls,
        pillars,
        sconce,
    }
}

fn build_flagstone_floor(size: u32, c: &BiomeColors) -> TextureSet {
    let count = (size * size) as usize;
    let mut height = vec![0.0f32; count];
    let mut albedo = vec![0u8; count * 4];
    let mut orm = vec![0u8; count * 4];
    let inv = 1.0 / (size as f32);

    for y in 0..size {
        let v = (y as f32 + 0.5) * inv;
        for x in 0..size {
            let u = (x as f32 + 0.5) * inv;
            let (edge, cell_h) = periodic_voronoi(u, v, 4, 4, 0x1357_9bdf);
            let grain = periodic_fbm(u, v, 16, 4, 0x2468_ace1);
            let pitting = periodic_fbm(u, v, 32, 3, 0x9e37_79b9);

            // Crisp mortar trough + beveled slab shoulder.
            let slab = smoothstep(0.035, 0.095, edge);
            let bevel = smoothstep(0.07, 0.18, edge);
            let h = (slab * 0.72 + bevel * 0.12 + (grain - 0.5) * 0.20 * slab
                - (0.5 - pitting).max(0.0) * 0.12 * slab)
                .clamp(0.0, 1.0);
            let idx = (y * size + x) as usize;
            height[idx] = h;

            let base = lerp3(c.floor_base, c.floor_alt, cell_h);
            let macro_var = 0.86 + 0.28 * grain;
            let mut rgb = mul3(base, macro_var);
            let moss_mask =
                ((1.0 - slab) + (1.0 - bevel) * 0.45 * grain).clamp(0.0, 1.0) * c.crevice_strength;
            rgb = lerp3(c.floor_mortar, rgb, slab);
            rgb = lerp3(rgb, c.crevice_accent, moss_mask * (0.4 + 0.6 * pitting));

            let ao = (0.38 + 0.62 * slab * (0.85 + 0.15 * grain)).clamp(0.0, 1.0);
            let rough = if c.specular_rock {
                (c.base_roughness + (1.0 - slab) * 0.45 + (grain - 0.5) * 0.16).clamp(0.18, 0.96)
            } else {
                (c.base_roughness + (1.0 - slab) * 0.18 + (0.5 - grain) * 0.18).clamp(0.32, 0.98)
            };
            let metal = if c.specular_rock { 0.12 * slab } else { 0.0 };

            write_srgb(&mut albedo, idx, rgb);
            write_orm(&mut orm, idx, ao, rough, metal);
        }
    }

    let normal = height_to_normal(size, &height, 4.2);
    TextureSet {
        width: size,
        height: size,
        albedo_rgba: albedo,
        normal_rgba: normal,
        orm_rgba: orm,
    }
}

fn build_ashlar_wall(size: u32, c: &BiomeColors) -> TextureSet {
    let count = (size * size) as usize;
    let mut height = vec![0.0f32; count];
    let mut albedo = vec![0u8; count * 4];
    let mut orm = vec![0u8; count * 4];
    let inv = 1.0 / (size as f32);
    let rows = 8u32;
    let cols = 4u32;

    for y in 0..size {
        let v = (y as f32 + 0.5) * inv;
        let rf = v * (rows as f32);
        let row = (rf.floor() as u32) % rows;
        let row_f = rf.fract();
        let row_shift = if row % 2 == 1 { 0.5 } else { 0.0 };

        for x in 0..size {
            let u = (x as f32 + 0.5) * inv;
            let cf = (u * (cols as f32) + row_shift).rem_euclid(cols as f32);
            let col = (cf.floor() as u32) % cols;
            let col_f = cf.fract();

            // Subtle wobble on mortar lines so masonry feels hand-laid.
            let wobble = (periodic_value_noise(u, v, 16, 16, 0x55aa_33cc) - 0.5) * 0.035;
            let dx = col_f.min(1.0 - col_f) + wobble * 0.5;
            let dy = row_f.min(1.0 - row_f) + wobble;

            let joint_x = smoothstep(0.018, 0.055, dx);
            let joint_y = smoothstep(0.035, 0.095, dy);
            let brick = joint_x * joint_y;

            let block_hash = hash01(col as i32, row as i32, 0x7711_4499);
            let strata = periodic_fbm(u, v * 2.0, 12, 4, 0x3311_7799);
            let fine = periodic_fbm(u, v, 32, 3, 0xaa44_2288);
            let crack = (1.0
                - (periodic_value_noise(u, v, 24, 24, 0x66cc_1122) - 0.5).abs() * 14.0)
                .clamp(0.0, 1.0)
                * 0.14;

            let h = (brick * (0.68 + 0.14 * block_hash)
                + (strata - 0.5) * 0.18 * brick
                + (fine - 0.5) * 0.10 * brick
                - crack * brick)
                .clamp(0.0, 1.0);
            let idx = (y * size + x) as usize;
            height[idx] = h;

            let base = lerp3(c.wall_base, c.wall_alt, block_hash);
            let damp = 1.0 - 0.18 * (1.0 - v).powf(2.0);
            let mut rgb = mul3(base, (0.84 + 0.30 * strata) * damp);
            rgb = lerp3(c.wall_mortar, rgb, brick);
            let crevice = ((1.0 - brick) + (1.0 - v).powf(2.5) * 0.55 * fine).clamp(0.0, 1.0)
                * c.crevice_strength;
            rgb = lerp3(rgb, c.crevice_accent, crevice * 0.7);

            let ao = (0.34 + 0.66 * brick * (0.86 + 0.14 * strata) - crack * 0.5).clamp(0.0, 1.0);
            let rough =
                (c.base_roughness + (1.0 - brick) * 0.20 + (0.5 - fine) * 0.16).clamp(0.24, 0.98);
            let metal = if c.specular_rock { 0.10 * brick } else { 0.0 };

            write_srgb(&mut albedo, idx, rgb);
            write_orm(&mut orm, idx, ao, rough, metal);
        }
    }

    let normal = height_to_normal(size, &height, 4.6);
    TextureSet {
        width: size,
        height: size,
        albedo_rgba: albedo,
        normal_rgba: normal,
        orm_rgba: orm,
    }
}

fn build_carved_pillar(size: u32, c: &BiomeColors) -> TextureSet {
    let count = (size * size) as usize;
    let mut height = vec![0.0f32; count];
    let mut albedo = vec![0u8; count * 4];
    let mut orm = vec![0u8; count * 4];
    let inv = 1.0 / (size as f32);

    for y in 0..size {
        let v = (y as f32 + 0.5) * inv;
        let rf = v * 6.0;
        let row_f = rf.fract();
        let course = smoothstep(0.025, 0.075, row_f.min(1.0 - row_f));
        let band = if (0.10..=0.90).contains(&v) { 0.0 } else { 1.0 };

        for x in 0..size {
            let u = (x as f32 + 0.5) * inv;
            let flute = (u * std::f32::consts::TAU * 6.0).cos() * 0.5 + 0.5;
            let grain = periodic_fbm(u, v, 20, 4, 0x8833_cc55);
            let h = (course * (0.62 + 0.16 * band + 0.14 * (1.0 - band) * flute)
                + (grain - 0.5) * 0.14)
                .clamp(0.0, 1.0);
            let idx = (y * size + x) as usize;
            height[idx] = h;

            let mut rgb = mul3(c.pillar_base, 0.85 + 0.25 * grain + 0.08 * band);
            rgb = lerp3(c.pillar_mortar, rgb, course);
            let ao = (0.45 + 0.55 * course * (0.84 + 0.16 * flute)).clamp(0.0, 1.0);
            let rough = (c.base_roughness - 0.06 + (1.0 - course) * 0.20 + (0.5 - grain) * 0.14)
                .clamp(0.22, 0.96);
            let metal = if c.specular_rock { 0.16 } else { 0.04 };

            write_srgb(&mut albedo, idx, rgb);
            write_orm(&mut orm, idx, ao, rough, metal);
        }
    }

    let normal = height_to_normal(size, &height, 3.8);
    TextureSet {
        width: size,
        height: size,
        albedo_rgba: albedo,
        normal_rgba: normal,
        orm_rgba: orm,
    }
}

fn build_forged_sconce(size: u32, c: &BiomeColors) -> TextureSet {
    let count = (size * size) as usize;
    let mut height = vec![0.0f32; count];
    let mut albedo = vec![0u8; count * 4];
    let mut orm = vec![0u8; count * 4];
    let inv = 1.0 / (size as f32);

    for y in 0..size {
        let v = (y as f32 + 0.5) * inv;
        for x in 0..size {
            let u = (x as f32 + 0.5) * inv;
            let (edge, cell_h) = periodic_voronoi(u, v, 8, 8, 0x44ee_1199);
            let grain = periodic_fbm(u, v, 24, 3, 0x2277_bb33);
            let h = (0.55 + edge * 0.25 + (grain - 0.5) * 0.15).clamp(0.0, 1.0);
            let idx = (y * size + x) as usize;
            height[idx] = h;

            let rgb = mul3(c.sconce_metal, 0.80 + 0.35 * cell_h + 0.15 * grain);
            let ao = (0.65 + 0.35 * h).clamp(0.0, 1.0);
            let rough = (0.34 + 0.22 * (1.0 - edge) + 0.10 * grain).clamp(0.20, 0.75);
            write_srgb(&mut albedo, idx, rgb);
            write_orm(&mut orm, idx, ao, rough, 0.86);
        }
    }

    let normal = height_to_normal(size, &height, 2.2);
    TextureSet {
        width: size,
        height: size,
        albedo_rgba: albedo,
        normal_rgba: normal,
        orm_rgba: orm,
    }
}

fn height_to_normal(size: u32, height: &[f32], strength: f32) -> Vec<u8> {
    let mut out = vec![0u8; (size * size * 4) as usize];
    let s = size as i32;
    let sample = |x: i32, y: i32| -> f32 {
        let wx = x.rem_euclid(s) as u32;
        let wy = y.rem_euclid(s) as u32;
        height[(wy * size + wx) as usize]
    };

    for y in 0..s {
        for x in 0..s {
            // 3x3 Scharr gradient on wrapped periodic height field.
            let tl = sample(x - 1, y - 1);
            let tc = sample(x, y - 1);
            let tr = sample(x + 1, y - 1);
            let ml = sample(x - 1, y);
            let mr = sample(x + 1, y);
            let bl = sample(x - 1, y + 1);
            let bc = sample(x, y + 1);
            let br = sample(x + 1, y + 1);

            let gx = (3.0 * tr + 10.0 * mr + 3.0 * br) - (3.0 * tl + 10.0 * ml + 3.0 * bl);
            let gy = (3.0 * bl + 10.0 * bc + 3.0 * br) - (3.0 * tl + 10.0 * tc + 3.0 * tr);
            let nx = -gx * (strength / 16.0);
            let ny = gy * (strength / 16.0);
            let nz = 1.0f32;
            let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
            let idx = ((y as u32) * size + (x as u32)) as usize * 4;
            out[idx] = to_u8((nx * inv_len) * 0.5 + 0.5);
            out[idx + 1] = to_u8((ny * inv_len) * 0.5 + 0.5);
            out[idx + 2] = to_u8((nz * inv_len) * 0.5 + 0.5);
            out[idx + 3] = 255;
        }
    }
    out
}

/// Generates a full power-of-two mipmap chain starting from level 0 (`(width, height, rgba)`).
#[must_use]
pub fn generate_mip_chain(
    width: u32,
    height: u32,
    base: &[u8],
    kind: MipKind,
) -> Vec<(u32, u32, Vec<u8>)> {
    let mut levels = vec![(width, height, base.to_vec())];
    let (mut w, mut h) = (width, height);
    while w > 1 || h > 1 {
        let nw = (w / 2).max(1);
        let nh = (h / 2).max(1);
        let (_, _, prev) = &levels[levels.len() - 1];
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            let sy0 = (y * 2).min(h - 1);
            let sy1 = (sy0 + 1).min(h - 1);
            for x in 0..nw {
                let sx0 = (x * 2).min(w - 1);
                let sx1 = (sx0 + 1).min(w - 1);
                let idxs = [
                    ((sy0 * w + sx0) * 4) as usize,
                    ((sy0 * w + sx1) * 4) as usize,
                    ((sy1 * w + sx0) * 4) as usize,
                    ((sy1 * w + sx1) * 4) as usize,
                ];
                let dst = ((y * nw + x) * 4) as usize;
                match kind {
                    MipKind::Srgb => {
                        for ch in 0..3 {
                            let sum: f32 = idxs
                                .iter()
                                .map(|&i| srgb_to_linear(f32::from(prev[i + ch]) / 255.0))
                                .sum();
                            next[dst + ch] = to_u8(linear_to_srgb(sum * 0.25));
                        }
                        let a: u32 = idxs.iter().map(|&i| u32::from(prev[i + 3])).sum();
                        next[dst + 3] = (a / 4) as u8;
                    }
                    MipKind::Linear => {
                        for ch in 0..4 {
                            let sum: u32 = idxs.iter().map(|&i| u32::from(prev[i + ch])).sum();
                            next[dst + ch] = (sum / 4) as u8;
                        }
                    }
                    MipKind::Normal => {
                        let (mut nx, mut ny, mut nz) = (0.0f32, 0.0f32, 0.0f32);
                        for &i in &idxs {
                            nx += f32::from(prev[i]) / 255.0 * 2.0 - 1.0;
                            ny += f32::from(prev[i + 1]) / 255.0 * 2.0 - 1.0;
                            nz += f32::from(prev[i + 2]) / 255.0 * 2.0 - 1.0;
                        }
                        let inv_l = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
                        next[dst] = to_u8((nx * inv_l) * 0.5 + 0.5);
                        next[dst + 1] = to_u8((ny * inv_l) * 0.5 + 0.5);
                        next[dst + 2] = to_u8((nz * inv_l) * 0.5 + 0.5);
                        next[dst + 3] = 255;
                    }
                }
            }
        }
        levels.push((nw, nh, next));
        w = nw;
        h = nh;
    }
    levels
}

/// Encodes an RGBA8 texture into deterministic PNG bytes for embedding in `.glb`.
///
/// # Errors
/// Returns [`MeshError::Png`] if PNG encoding fails.
pub fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, MeshError> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    drop(writer);
    Ok(out)
}

// ---- Seamless Periodic Noise Primitives --------------------------------------------------------

const fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn hash01(ix: i32, iy: i32, seed: u32) -> f32 {
    let h = hash_u32(
        (ix as u32).wrapping_mul(0x9e37_79b9) ^ (iy as u32).wrapping_mul(0x85eb_ca6b) ^ seed,
    );
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn periodic_value_noise(u: f32, v: f32, px: i32, py: i32, seed: u32) -> f32 {
    let fx = u * (px as f32);
    let fy = v * (py as f32);
    let ix = fx.floor() as i32;
    let iy = fy.floor() as i32;
    let tx = fade(fx - (ix as f32));
    let ty = fade(fy - (iy as f32));

    let x0 = ix.rem_euclid(px);
    let y0 = iy.rem_euclid(py);
    let x1 = (x0 + 1) % px;
    let y1 = (y0 + 1) % py;

    let a = hash01(x0, y0, seed);
    let b = hash01(x1, y0, seed);
    let c = hash01(x0, y1, seed);
    let d = hash01(x1, y1, seed);
    let top = a + (b - a) * tx;
    let bot = c + (d - c) * tx;
    top + (bot - top) * ty
}

fn periodic_fbm(u: f32, v: f32, base_freq: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    let mut norm = 0.0f32;
    let mut freq = base_freq.max(1);
    for oct in 0..octaves {
        sum += periodic_value_noise(u, v, freq, freq, seed.wrapping_add(oct * 1013)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2;
    }
    sum / norm.max(1e-6)
}

/// Returns `(distance_to_nearest_cell_edge, cell_hash_01)` on a seamlessly wrapped grid.
fn periodic_voronoi(u: f32, v: f32, gx: i32, gy: i32, seed: u32) -> (f32, f32) {
    let fx = u * (gx as f32);
    let fy = v * (gy as f32);
    let ix = fx.floor() as i32;
    let iy = fy.floor() as i32;

    let mut d1 = f32::INFINITY;
    let mut d2 = f32::INFINITY;
    let mut best_hash = 0.0f32;

    for oy in -1..=1 {
        for ox in -1..=1 {
            let cx = ix + ox;
            let cy = iy + oy;
            let wx = cx.rem_euclid(gx);
            let wy = cy.rem_euclid(gy);
            let jx = 0.16 + 0.68 * hash01(wx, wy, seed);
            let jy = 0.16 + 0.68 * hash01(wx, wy, seed ^ 0x517c_c1b7);
            let px = (cx as f32) + jx;
            let py = (cy as f32) + jy;
            let dx = fx - px;
            let dy = fy - py;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < d1 {
                d2 = d1;
                d1 = dist;
                best_hash = hash01(wx, wy, seed ^ 0xdead_beef);
            } else if dist < d2 {
                d2 = dist;
            }
        }
    }
    ((d2 - d1).max(0.0), best_hash)
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn mul3(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn write_srgb(dst: &mut [u8], pixel_idx: usize, linear_rgb: [f32; 3]) {
    let o = pixel_idx * 4;
    dst[o] = to_u8(linear_to_srgb(linear_rgb[0]));
    dst[o + 1] = to_u8(linear_to_srgb(linear_rgb[1]));
    dst[o + 2] = to_u8(linear_to_srgb(linear_rgb[2]));
    dst[o + 3] = 255;
}

fn write_orm(dst: &mut [u8], pixel_idx: usize, ao: f32, roughness: f32, metallic: f32) {
    let o = pixel_idx * 4;
    dst[o] = to_u8(ao);
    dst[o + 1] = to_u8(roughness);
    dst[o + 2] = to_u8(metallic);
    dst[o + 3] = 255;
}
