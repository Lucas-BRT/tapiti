//! Dual-backend 3D dungeon viewport powered by `wgpu` and `floor3d.wgsl`.
//!
//! - **Native desktop**: offscreen 4x MSAA `wgpu` render thread (up to 2560px `HiDPI`, adaptive
//!   0.75x scale while actively interacting) producing BGRA `Arc<RenderImage>` painted inside GPUI.
//! - **Web (`/lab`)**: zero-readback `wgpu` (WebGPU/WebGL2) targeting `<canvas id="tapiti-3d-canvas">`
//!   at full browser DPR with 4x MSAA (automatic 1x fallback on software WebGL2).
//!
//! Zero `unsafe` code: vertex, index, texture, and uniform buffers are packed safely in pure Rust.

#![expect(
    clippy::suboptimal_flops,
    reason = "3D camera and projection math favors clear standard arithmetic"
)]

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(target_family = "wasm")]
mod web;

use gpui_kit::{Bounds, Pixels};
use std::sync::Arc;
use tapiti_mesh::{
    FloorMesh, MaterialBiome, MipKind, SubMesh, TextureResolution, TextureSet,
    generate_biome_textures, generate_mip_chain,
};

pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub(crate) const MAX_TORCHES: usize = 24;
/// `view_proj(64) + camera_pos_time(16) + fog_torch_count(16) + lighting_params(16) + 24*torch(384)`.
pub(crate) const UNIFORM_SIZE: u64 = 64 + 16 + 16 + 16 + (MAX_TORCHES as u64) * 16;

#[cfg(not(target_family = "wasm"))]
const ANISOTROPY_CLAMP: u16 = 8;
#[cfg(target_family = "wasm")]
const ANISOTROPY_CLAMP: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraMode {
    Orbit,
    Walk,
}

/// Held-key state for continuous frame-rate-independent first-person walking.
#[expect(
    clippy::struct_excessive_bools,
    reason = "five directional/sprint key flags"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WalkInput {
    pub forward: bool,
    pub backward: bool,
    pub left: bool,
    pub right: bool,
    pub sprint: bool,
}

impl WalkInput {
    /// Updates one movement key by GPUI key name (case-insensitive). Returns `true` if recognized.
    pub fn set_key(&mut self, key: &str, pressed: bool) -> bool {
        match key.to_ascii_lowercase().as_str() {
            "w" | "up" => self.forward = pressed,
            "s" | "down" => self.backward = pressed,
            "a" | "left" => self.left = pressed,
            "d" | "right" => self.right = pressed,
            _ => return false,
        }
        true
    }

    pub const fn clear(&mut self) {
        self.forward = false;
        self.backward = false;
        self.left = false;
        self.right = false;
        self.sprint = false;
    }

    #[must_use]
    pub const fn is_moving(&self) -> bool {
        self.forward || self.backward || self.left || self.right
    }
}

#[derive(Clone, Debug)]
pub struct Camera3d {
    pub mode: CameraMode,
    pub target: [f32; 3],
    pub distance: f32,
    pub orbit_yaw: f32,
    pub orbit_pitch: f32,
    pub eye: [f32; 3],
    pub walk_yaw: f32,
    pub walk_pitch: f32,
    pub show_ceiling: bool,
    pub auto_walk: bool,
    auto_walk_seg: usize,
    auto_walk_t: f32,
    pub initialized_for_revision: u64,
}

impl Default for Camera3d {
    fn default() -> Self {
        Self {
            mode: CameraMode::Orbit,
            target: [500.0, 20.0, 400.0],
            distance: 1400.0,
            orbit_yaw: 0.75,
            orbit_pitch: 0.72,
            eye: [500.0, 26.0, 400.0],
            walk_yaw: 0.0,
            walk_pitch: 0.0,
            show_ceiling: true,
            auto_walk: false,
            auto_walk_seg: 0,
            auto_walk_t: 0.0,
            initialized_for_revision: 0,
        }
    }
}

impl Camera3d {
    pub fn fit_mesh(&mut self, mesh: &FloorMesh, revision: u64) {
        let cx = f32::midpoint(mesh.bounds_min[0], mesh.bounds_max[0]);
        let cy = f32::midpoint(mesh.bounds_min[1], mesh.bounds_max[1]) * 0.4;
        let cz = f32::midpoint(mesh.bounds_min[2], mesh.bounds_max[2]);
        let dx = (mesh.bounds_max[0] - mesh.bounds_min[0]).max(100.0);
        let dz = (mesh.bounds_max[2] - mesh.bounds_min[2]).max(100.0);
        self.target = [cx, cy, cz];
        self.distance = dx.hypot(dz) * 0.82;
        self.orbit_yaw = 0.75;
        self.orbit_pitch = 0.72;
        self.walk_pitch = 0.0;
        self.auto_walk_seg = 0;
        self.auto_walk_t = 0.0;
        if let Some(&start) = mesh.walk_path.first() {
            self.eye = start;
            if let Some(&next) = mesh.walk_path.get(1) {
                self.walk_yaw = (next[2] - start[2]).atan2(next[0] - start[0]);
            }
        } else {
            self.eye = [cx, 26.0, cz];
            self.walk_yaw = 0.0;
        }
        self.initialized_for_revision = revision;
    }

    #[must_use]
    pub fn eye_pos(&self) -> [f32; 3] {
        match self.mode {
            CameraMode::Orbit => {
                let cp = self.orbit_pitch.cos();
                [
                    self.target[0] + self.distance * cp * self.orbit_yaw.cos(),
                    self.target[1] + self.distance * self.orbit_pitch.sin(),
                    self.target[2] + self.distance * cp * self.orbit_yaw.sin(),
                ]
            }
            CameraMode::Walk => self.eye,
        }
    }

    #[must_use]
    pub fn look_target(&self) -> [f32; 3] {
        match self.mode {
            CameraMode::Orbit => self.target,
            CameraMode::Walk => {
                let cp = self.walk_pitch.cos();
                [
                    self.eye[0] + cp * self.walk_yaw.cos(),
                    self.eye[1] + self.walk_pitch.sin(),
                    self.eye[2] + cp * self.walk_yaw.sin(),
                ]
            }
        }
    }

    pub fn orbit_drag(&mut self, dx: f32, dy: f32, pan_button: bool) {
        match self.mode {
            CameraMode::Orbit => {
                if pan_button {
                    let pan_speed = self.distance * 0.0008;
                    let right = [-self.orbit_yaw.sin(), self.orbit_yaw.cos()];
                    let forward = [-self.orbit_yaw.cos(), -self.orbit_yaw.sin()];
                    self.target[0] += (-dx * right[0] + dy * forward[0]) * pan_speed;
                    self.target[2] += (-dx * right[1] + dy * forward[1]) * pan_speed;
                } else {
                    self.orbit_yaw += dx * 0.0035;
                    self.orbit_pitch = (self.orbit_pitch + dy * 0.0035).clamp(0.12, 1.48);
                }
            }
            CameraMode::Walk => {
                self.walk_yaw += dx * 0.0025;
                self.walk_pitch = (self.walk_pitch - dy * 0.002).clamp(-0.85, 0.85);
            }
        }
    }

    pub fn zoom_wheel(&mut self, delta_y: f32) {
        if self.mode == CameraMode::Orbit && delta_y.abs() > 0.01 {
            self.distance = (self.distance * (-delta_y * 0.001).exp()).clamp(120.0, 9000.0);
        }
    }

    /// Integrates continuous first-person movement over `dt_secs` from held [`WalkInput`] keys,
    /// applying smooth SDF wall-sliding collision when a floor SDF is available.
    pub fn integrate_walk(
        &mut self,
        input: &WalkInput,
        dt_secs: f32,
        mesh: Option<&FloorMesh>,
    ) -> bool {
        if self.mode != CameraMode::Walk || !input.is_moving() || dt_secs <= 0.0 {
            return false;
        }
        self.auto_walk = false;
        let fwd = f32::from(input.forward) - f32::from(input.backward);
        let strafe = f32::from(input.right) - f32::from(input.left);
        let mag = fwd.hypot(strafe);
        if mag < 1e-4 {
            return false;
        }
        let speed = if input.sprint { 520.0 } else { 240.0 };
        let step = speed * dt_secs.clamp(0.0, 0.05) / mag;
        let fx = self.walk_yaw.cos();
        let fz = self.walk_yaw.sin();
        let rx = -fz;
        let rz = fx;
        let nx = self.eye[0] + (fx * fwd + rx * strafe) * step;
        let nz = self.eye[2] + (fz * fwd + rz * strafe) * step;
        if let Some(m) = mesh
            && let Some(sdf) = m.sdf.as_ref()
        {
            let resolved =
                sdf.resolve_walk_step([self.eye[0], self.eye[2]], [nx, nz], 9.0, m.scale);
            self.eye[0] = resolved[0];
            self.eye[2] = resolved[1];
        } else {
            self.eye[0] = nx;
            self.eye[2] = nz;
        }
        true
    }

    /// Advances guided first-person auto-walk tour along `mesh.walk_path`.
    pub fn advance_auto_walk(&mut self, dt_secs: f32, mesh: &FloorMesh) -> bool {
        if !self.auto_walk || mesh.walk_path.len() < 2 || dt_secs <= 0.0 {
            return false;
        }
        self.mode = CameraMode::Walk;
        let dt = dt_secs.clamp(0.0, 0.05);
        let segs = mesh.walk_path.len() - 1;
        if self.auto_walk_seg >= segs {
            self.auto_walk_seg = 0;
            self.auto_walk_t = 0.0;
        }
        let mut remaining = 165.0 * dt;
        for _ in 0..16 {
            if remaining <= 0.0 {
                break;
            }
            let a = mesh.walk_path[self.auto_walk_seg];
            let b = mesh.walk_path[self.auto_walk_seg + 1];
            let seg_len = (b[0] - a[0]).hypot(b[2] - a[2]).max(1.0);
            let dist_left = seg_len * (1.0 - self.auto_walk_t);
            if remaining < dist_left {
                self.auto_walk_t += remaining / seg_len;
                break;
            }
            remaining -= dist_left;
            self.auto_walk_seg = (self.auto_walk_seg + 1) % segs;
            self.auto_walk_t = 0.0;
        }
        let a = mesh.walk_path[self.auto_walk_seg];
        let b = mesh.walk_path[self.auto_walk_seg + 1];
        let t = self.auto_walk_t;
        self.eye = [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ];
        let target_yaw = (b[2] - a[2]).atan2(b[0] - a[0]);
        let diff = (target_yaw - self.walk_yaw + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        let blend = (1.0 - (-5.0 * dt).exp()).clamp(0.0, 1.0);
        self.walk_yaw += diff * blend;
        self.walk_pitch *= 1.0 - blend;
        true
    }

    /// Teleports the Walk camera (or recenters Orbit target) to a 2D world point clicked on the minimap.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "minimap click world coordinates map directly to f32 camera coordinates"
    )]
    pub fn teleport_to(&mut self, world: [f64; 2], mesh: &FloorMesh) {
        self.auto_walk = false;
        let wx = (world[0] as f32) * mesh.scale;
        let wz = (world[1] as f32) * mesh.scale;
        match self.mode {
            CameraMode::Orbit => {
                self.target[0] = wx;
                self.target[2] = wz;
            }
            CameraMode::Walk => {
                if let Some(sdf) = mesh.sdf.as_ref() {
                    let resolved = sdf.resolve_walk_step([wx, wz], [wx, wz], 9.0, mesh.scale);
                    self.eye[0] = resolved[0];
                    self.eye[2] = resolved[1];
                } else {
                    self.eye[0] = wx;
                    self.eye[2] = wz;
                }
            }
        }
    }
}

pub(crate) struct GpuMesh {
    pub vertex_buf: wgpu::Buffer,
    pub index_buf: wgpu::Buffer,
    pub index_count: u32,
}

#[derive(Default)]
pub(crate) struct FloorGpuMeshes {
    pub floor: Option<GpuMesh>,
    pub ceiling: Option<GpuMesh>,
    pub walls: Option<GpuMesh>,
    pub pillars: Option<GpuMesh>,
    pub sconces: Option<GpuMesh>,
    pub flames: Option<GpuMesh>,
}

pub(crate) struct MaterialGpuSet {
    pub floor: wgpu::BindGroup,
    pub walls: wgpu::BindGroup,
    pub pillars: wgpu::BindGroup,
    pub sconce: wgpu::BindGroup,
}

pub(crate) struct ScenePipeline {
    pub pbr_pipeline: wgpu::RenderPipeline,
    pub ceiling_pipeline: wgpu::RenderPipeline,
    pub flame_pipeline: wgpu::RenderPipeline,
    pub uniform_buf: wgpu::Buffer,
    pub scene_bind_group: wgpu::BindGroup,
    pub material_bgl: wgpu::BindGroupLayout,
    pub sampler: wgpu::Sampler,
    pub sample_count: u32,
}

/// Selects 4x MSAA when supported by both the color and depth formats; otherwise falls back to 1x.
pub(crate) fn choose_sample_count(
    adapter: &wgpu::Adapter,
    color_format: wgpu::TextureFormat,
) -> u32 {
    let color_flags = adapter.get_texture_format_features(color_format).flags;
    let depth_flags = adapter.get_texture_format_features(DEPTH_FORMAT).flags;
    let ok = color_flags.contains(
        wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4
            | wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE,
    ) && depth_flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4);
    if ok { 4 } else { 1 }
}

const VERTEX_ATTRS: [wgpu::VertexAttribute; 5] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 12,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 24,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 40,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 48,
        shader_location: 4,
    },
];

#[expect(
    clippy::too_many_lines,
    reason = "wgpu RenderPipelineDescriptor setup for PBR geometry and animated flame passes"
)]
pub(crate) fn create_scene_pipeline(
    device: &wgpu::Device,
    color_format: wgpu::TextureFormat,
    sample_count: u32,
) -> ScenePipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tapiti_floor3d_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("floor3d.wgsl").into()),
    });
    let scene_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("tapiti_scene_bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let material_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("tapiti_material_bgl"),
        entries: &[
            tex_bgl_entry(0),
            tex_bgl_entry(1),
            tex_bgl_entry(2),
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tapiti_3d_uniforms"),
        size: UNIFORM_SIZE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let scene_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tapiti_scene_bg"),
        layout: &scene_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buf.as_entire_binding(),
        }],
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("tapiti_pbr_sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: ANISOTROPY_CLAMP,
        ..wgpu::SamplerDescriptor::default()
    });

    let pbr_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tapiti_pbr_layout"),
        bind_group_layouts: &[Some(&scene_bgl), Some(&material_bgl)],
        immediate_size: 0,
    });
    let flame_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tapiti_flame_layout"),
        bind_group_layouts: &[Some(&scene_bgl)],
        immediate_size: 0,
    });
    let vbuf_layout = wgpu::VertexBufferLayout {
        array_stride: 64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &VERTEX_ATTRS,
    };
    let multisample = wgpu::MultisampleState {
        count: sample_count,
        mask: !0,
        alpha_to_coverage_enabled: false,
    };

    let pbr_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("tapiti_pbr_pipeline"),
        layout: Some(&pbr_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_scene"),
            buffers: &[Some(vbuf_layout.clone())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..wgpu::PrimitiveState::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_scene"),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    });

    let ceiling_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("tapiti_ceiling_pipeline"),
        layout: Some(&pbr_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_scene"),
            buffers: &[Some(vbuf_layout.clone())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: Some(wgpu::Face::Back),
            ..wgpu::PrimitiveState::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_scene"),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    });

    let flame_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("tapiti_flame_pipeline"),
        layout: Some(&flame_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_flame"),
            buffers: &[Some(vbuf_layout)],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..wgpu::PrimitiveState::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_flame"),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    });

    ScenePipeline {
        pbr_pipeline,
        ceiling_pipeline,
        flame_pipeline,
        uniform_buf,
        scene_bind_group,
        material_bgl,
        sampler,
        sample_count,
    }
}

const fn tex_bgl_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

pub(crate) type MipChain = Vec<(u32, u32, Vec<u8>)>;

pub(crate) struct PreparedMaterial {
    pub albedo: MipChain,
    pub normal: MipChain,
    pub orm: MipChain,
}

pub(crate) struct PreparedBiomeTextures {
    #[cfg_attr(
        target_family = "wasm",
        expect(
            dead_code,
            reason = "used by native background biome pre-synthesis cache"
        )
    )]
    pub biome: MaterialBiome,
    #[cfg_attr(
        target_family = "wasm",
        expect(
            dead_code,
            reason = "used by native background biome pre-synthesis cache"
        )
    )]
    pub resolution: TextureResolution,
    pub floor: PreparedMaterial,
    pub walls: PreparedMaterial,
    pub pillars: PreparedMaterial,
    pub sconce: PreparedMaterial,
}

fn prepare_material(set: &TextureSet) -> PreparedMaterial {
    #[cfg(not(target_family = "wasm"))]
    let (albedo, normal, orm) = std::thread::scope(|scope| {
        let h_albedo = scope
            .spawn(|| generate_mip_chain(set.width, set.height, &set.albedo_rgba, MipKind::Srgb));
        let h_normal = scope
            .spawn(|| generate_mip_chain(set.width, set.height, &set.normal_rgba, MipKind::Normal));
        let orm = generate_mip_chain(set.width, set.height, &set.orm_rgba, MipKind::Linear);
        let albedo = h_albedo.join().unwrap_or_else(|_| {
            generate_mip_chain(set.width, set.height, &set.albedo_rgba, MipKind::Srgb)
        });
        let normal = h_normal.join().unwrap_or_else(|_| {
            generate_mip_chain(set.width, set.height, &set.normal_rgba, MipKind::Normal)
        });
        (albedo, normal, orm)
    });
    #[cfg(target_family = "wasm")]
    let (albedo, normal, orm) = (
        generate_mip_chain(set.width, set.height, &set.albedo_rgba, MipKind::Srgb),
        generate_mip_chain(set.width, set.height, &set.normal_rgba, MipKind::Normal),
        generate_mip_chain(set.width, set.height, &set.orm_rgba, MipKind::Linear),
    );
    PreparedMaterial {
        albedo,
        normal,
        orm,
    }
}

/// Synthesizes all 4 PBR textures and generates their full mipmap chains.
/// On native targets, both material synthesis and mip generation run in parallel across threads.
#[must_use]
pub(crate) fn prepare_biome_textures(
    biome: MaterialBiome,
    resolution: TextureResolution,
) -> PreparedBiomeTextures {
    let textures = generate_biome_textures(biome, resolution);
    #[cfg(not(target_family = "wasm"))]
    let (floor, walls, pillars, sconce) = std::thread::scope(|scope| {
        let h_floor = scope.spawn(|| prepare_material(&textures.floor));
        let h_walls = scope.spawn(|| prepare_material(&textures.walls));
        let h_pillars = scope.spawn(|| prepare_material(&textures.pillars));
        let sconce = prepare_material(&textures.sconce);
        let floor = h_floor
            .join()
            .unwrap_or_else(|_| prepare_material(&textures.floor));
        let walls = h_walls
            .join()
            .unwrap_or_else(|_| prepare_material(&textures.walls));
        let pillars = h_pillars
            .join()
            .unwrap_or_else(|_| prepare_material(&textures.pillars));
        (floor, walls, pillars, sconce)
    });
    #[cfg(target_family = "wasm")]
    let (floor, walls, pillars, sconce) = (
        prepare_material(&textures.floor),
        prepare_material(&textures.walls),
        prepare_material(&textures.pillars),
        prepare_material(&textures.sconce),
    );
    PreparedBiomeTextures {
        biome,
        resolution,
        floor,
        walls,
        pillars,
        sconce,
    }
}

pub(crate) fn upload_prepared_materials(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &ScenePipeline,
    prepared: &PreparedBiomeTextures,
) -> MaterialGpuSet {
    MaterialGpuSet {
        floor: upload_material_set(device, queue, scene, "floor", &prepared.floor),
        walls: upload_material_set(device, queue, scene, "walls", &prepared.walls),
        pillars: upload_material_set(device, queue, scene, "pillars", &prepared.pillars),
        sconce: upload_material_set(device, queue, scene, "sconce", &prepared.sconce),
    }
}

pub(crate) fn upload_biome_materials(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &ScenePipeline,
    biome: MaterialBiome,
    resolution: TextureResolution,
) -> MaterialGpuSet {
    let prepared = prepare_biome_textures(biome, resolution);
    upload_prepared_materials(device, queue, scene, &prepared)
}

fn upload_material_set(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &ScenePipeline,
    label: &str,
    mat: &PreparedMaterial,
) -> wgpu::BindGroup {
    let albedo = upload_rgba_mips(
        device,
        queue,
        &format!("tapiti_{label}_albedo"),
        &mat.albedo,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );
    let normal = upload_rgba_mips(
        device,
        queue,
        &format!("tapiti_{label}_normal"),
        &mat.normal,
        wgpu::TextureFormat::Rgba8Unorm,
    );
    let orm = upload_rgba_mips(
        device,
        queue,
        &format!("tapiti_{label}_orm"),
        &mat.orm,
        wgpu::TextureFormat::Rgba8Unorm,
    );
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(&format!("tapiti_{label}_mat_bg")),
        layout: &scene.material_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&albedo),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&normal),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&orm),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(&scene.sampler),
            },
        ],
    })
}

fn upload_rgba_mips(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    mips: &[(u32, u32, Vec<u8>)],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let (width, height, _) = mips
        .first()
        .map_or((1, 1, &[][..]), |(w, h, d)| (*w, *h, d));
    let mip_level_count = u32::try_from(mips.len()).unwrap_or(1);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    for (level, (mw, mh, data)) in mips.iter().enumerate() {
        let Ok(mip_level) = u32::try_from(level) else {
            break;
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mw * 4),
                rows_per_image: Some(*mh),
            },
            wgpu::Extent3d {
                width: *mw,
                height: *mh,
                depth_or_array_layers: 1,
            },
        );
    }
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(crate) fn upload_floor_mesh(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mesh: &FloorMesh,
) -> FloorGpuMeshes {
    FloorGpuMeshes {
        floor: upload_submesh(device, queue, &mesh.floor),
        ceiling: upload_submesh(device, queue, &mesh.ceiling),
        walls: upload_submesh(device, queue, &mesh.walls),
        pillars: upload_submesh(device, queue, &mesh.pillars),
        sconces: upload_submesh(device, queue, &mesh.sconces),
        flames: upload_submesh(device, queue, &mesh.flames),
    }
}

fn upload_submesh(device: &wgpu::Device, queue: &wgpu::Queue, sub: &SubMesh) -> Option<GpuMesh> {
    if sub.vertices.is_empty() || sub.indices.is_empty() {
        return None;
    }
    let vbytes = sub.pack_vertices_le();
    let ibytes = sub.pack_indices_le();
    let index_count = u32::try_from(sub.indices.len()).ok()?;

    let vertex_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tapiti_vbuf"),
        size: vbytes.len() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&vertex_buf, 0, &vbytes);

    let index_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tapiti_ibuf"),
        size: ibytes.len() as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&index_buf, 0, &ibytes);

    Some(GpuMesh {
        vertex_buf,
        index_buf,
        index_count,
    })
}

pub(crate) fn draw_scene<'a>(
    pass: &mut wgpu::RenderPass<'a>,
    scene: &'a ScenePipeline,
    meshes: &'a FloorGpuMeshes,
    materials: &'a MaterialGpuSet,
    show_ceiling: bool,
) {
    pass.set_pipeline(&scene.pbr_pipeline);
    pass.set_bind_group(0, &scene.scene_bind_group, &[]);
    for (mesh, mat_bg) in [
        (&meshes.floor, &materials.floor),
        (&meshes.walls, &materials.walls),
        (&meshes.pillars, &materials.pillars),
        (&meshes.sconces, &materials.sconce),
    ] {
        if let Some(gm) = mesh {
            pass.set_bind_group(1, mat_bg, &[]);
            pass.set_vertex_buffer(0, gm.vertex_buf.slice(..));
            pass.set_index_buffer(gm.index_buf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..gm.index_count, 0, 0..1);
        }
    }
    if show_ceiling && let Some(ceiling) = &meshes.ceiling {
        pass.set_pipeline(&scene.ceiling_pipeline);
        pass.set_bind_group(0, &scene.scene_bind_group, &[]);
        pass.set_bind_group(1, &materials.floor, &[]);
        pass.set_vertex_buffer(0, ceiling.vertex_buf.slice(..));
        pass.set_index_buffer(ceiling.index_buf.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..ceiling.index_count, 0, 0..1);
    }
    if let Some(flames) = &meshes.flames {
        pass.set_pipeline(&scene.flame_pipeline);
        pass.set_bind_group(0, &scene.scene_bind_group, &[]);
        pass.set_vertex_buffer(0, flames.vertex_buf.slice(..));
        pass.set_index_buffer(flames.index_buf.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..flames.index_count, 0, 0..1);
    }
}

/// Frame request sent to the active 3D backend (native offscreen thread or web canvas).
#[derive(Clone, Debug)]
pub struct FrameRequest {
    pub mesh: Arc<FloorMesh>,
    pub revision: u64,
    pub biome: MaterialBiome,
    pub tex_resolution: TextureResolution,
    pub show_ceiling: bool,
    pub interacting: bool,
    pub bounds: Bounds<Pixels>,
    pub width_px: u32,
    pub height_px: u32,
    pub uniform_bytes: Vec<u8>,
    pub clear_color: [f64; 3],
}

/// Cross-platform 3D viewport handle owned by `WorkbenchView`.
pub struct Viewport3d {
    #[cfg(not(target_family = "wasm"))]
    inner: native::NativeRenderer3d,
    #[cfg(target_family = "wasm")]
    inner: web::WebRenderer3d,
}

impl std::fmt::Debug for Viewport3d {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Viewport3d").finish_non_exhaustive()
    }
}

impl Default for Viewport3d {
    fn default() -> Self {
        Self::new()
    }
}

impl Viewport3d {
    #[must_use]
    pub fn new() -> Self {
        #[cfg(not(target_family = "wasm"))]
        {
            Self {
                inner: native::NativeRenderer3d::new(),
            }
        }
        #[cfg(target_family = "wasm")]
        {
            Self {
                inner: web::WebRenderer3d::new(),
            }
        }
    }

    /// Asynchronously uploads the floor mesh and synthesizes/uploads the active biome's
    /// mipmapped PBR textures in the background while the user is in 2D mode.
    pub fn prewarm(
        &mut self,
        mesh: Arc<FloorMesh>,
        revision: u64,
        biome: MaterialBiome,
        tex_resolution: TextureResolution,
    ) {
        self.inner.prewarm(mesh, revision, biome, tex_resolution);
    }

    pub fn submit(&self, req: FrameRequest) {
        self.inner.submit(req);
    }

    #[cfg_attr(
        not(target_family = "wasm"),
        expect(
            clippy::missing_const_for_fn,
            reason = "web implementation hides the HTML canvas"
        )
    )]
    pub fn hide(&self) {
        self.inner.hide();
    }

    /// On native, returns the latest rendered `Arc<RenderImage>` matching `revision` to paint via `gpui::img`.
    /// On web, rendering happens directly into `<canvas id="tapiti-3d-canvas">` so returns `None`.
    #[cfg_attr(
        target_family = "wasm",
        expect(
            clippy::missing_const_for_fn,
            reason = "native implementation polls a mutex for rendered frames"
        )
    )]
    #[must_use]
    pub fn latest_image(&mut self, revision: u64) -> Option<Arc<gpui_kit::RenderImage>> {
        self.inner.latest_image(revision)
    }

    #[must_use]
    pub fn draw_calls(&self) -> u64 {
        self.inner.draw_calls()
    }
}

/// Packs camera matrices, time, fog color, biome, lighting parameters, and the nearest 24 torch lights
/// into WGSL uniform bytes safely.
#[expect(clippy::cast_precision_loss, reason = "torch count is clamped to 24")]
#[must_use]
pub fn pack_uniforms(
    camera: &Camera3d,
    mesh: &FloorMesh,
    aspect: f32,
    time_s: f32,
    fog: [f32; 3],
    tint_strength: f32,
    biome: MaterialBiome,
) -> Vec<u8> {
    let eye = camera.eye_pos();
    let target = camera.look_target();
    let view = look_at_rh(eye, target, [0.0, 1.0, 0.0]);
    let proj = perspective_rh(52.0f32.to_radians(), aspect.max(0.1), 4.0, 16000.0);
    let vp = mat4_mul(proj, view);

    let mut out = Vec::with_capacity(usize::try_from(UNIFORM_SIZE).unwrap_or(512));
    for col in vp {
        for val in col {
            out.extend_from_slice(&val.to_le_bytes());
        }
    }
    for val in [eye[0], eye[1], eye[2], time_s] {
        out.extend_from_slice(&val.to_le_bytes());
    }

    // Sort torches by squared distance from camera so walk mode always lights nearby halls.
    let mut nearest: Vec<(f32, [f32; 4])> = mesh
        .torches
        .iter()
        .map(|t| {
            let d = sub3(t.position, eye);
            (
                dot3(d, d),
                [t.position[0], t.position[1], t.position[2], t.phase],
            )
        })
        .collect();
    nearest.sort_by(|a, b| a.0.total_cmp(&b.0));

    let torch_count = nearest.len().min(MAX_TORCHES);
    for val in [fog[0], fog[1], fog[2], torch_count as f32] {
        out.extend_from_slice(&val.to_le_bytes());
    }
    let biome_id = match biome {
        MaterialBiome::StoneDungeon => 0.0f32,
        MaterialBiome::MossyCatacomb => 1.0f32,
        MaterialBiome::SandstoneVault => 2.0f32,
        MaterialBiome::ObsidianKeep => 3.0f32,
    };
    // lighting_params: [tint_strength, exposure, ambient_scale, biome_id]
    for val in [tint_strength.clamp(0.0, 1.0), 1.18f32, 1.0f32, biome_id] {
        out.extend_from_slice(&val.to_le_bytes());
    }
    for i in 0..MAX_TORCHES {
        let entry = nearest.get(i).map_or([0.0f32; 4], |t| t.1);
        for val in entry {
            out.extend_from_slice(&val.to_le_bytes());
        }
    }
    out
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[2].mul_add(b[2], a[0].mul_add(b[0], a[1] * b[1]))
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1].mul_add(b[2], -(a[2] * b[1])),
        a[2].mul_add(b[0], -(a[0] * b[2])),
        a[0].mul_add(b[1], -(a[1] * b[0])),
    ]
}

fn norm3(a: [f32; 3]) -> [f32; 3] {
    let l = dot3(a, a).sqrt().max(1e-6);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn look_at_rh(eye: [f32; 3], center: [f32; 3], up: [f32; 3]) -> [[f32; 4]; 4] {
    let f = norm3(sub3(center, eye));
    let s = norm3(cross3(f, up));
    let u = cross3(s, f);
    [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot3(s, eye), -dot3(u, eye), dot3(f, eye), 1.0],
    ]
}

fn perspective_rh(fov_y: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
    let f = 1.0 / (fov_y * 0.5).tan();
    let nf = 1.0 / (near - far);
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, far * nf, -1.0],
        [0.0, 0.0, far * near * nf, 0.0],
    ]
}

fn mat4_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] =
                a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2] + a[3][r] * b[c][3];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tapiti_core::params::{Size, params_of_size};
    use tapiti_core::stage::stage;
    use tapiti_mesh::{MeshOptions, build_floor_mesh};

    #[test]
    fn uniforms_pack_to_exact_wgsl_size() {
        let s = stage(1, &params_of_size(Size::Small), 4);
        let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
        let mut cam = Camera3d::default();
        cam.fit_mesh(&mesh, 1);
        let bytes = pack_uniforms(
            &cam,
            &mesh,
            1.5,
            0.25,
            [0.08, 0.08, 0.1],
            0.0,
            MaterialBiome::StoneDungeon,
        );
        assert_eq!(bytes.len() as u64, UNIFORM_SIZE);
    }

    #[test]
    fn orbit_to_walk_keeps_level_horizon() {
        let s = stage(1, &params_of_size(Size::Small), 4);
        let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
        let mut cam = Camera3d::default();
        cam.fit_mesh(&mesh, 1);
        cam.mode = CameraMode::Orbit;
        cam.orbit_drag(120.0, 80.0, false);
        cam.mode = CameraMode::Walk;
        let eye = cam.eye_pos();
        let look = cam.look_target();
        assert!(
            (look[1] - eye[1]).abs() < 0.05,
            "walk camera inherited orbit pitch and stares upward: eye.y={} look.y={}",
            eye[1],
            look[1]
        );
    }

    #[test]
    fn walk_integrates_smoothly_with_held_keys_and_diagonal_normalization() {
        let mut cam = Camera3d {
            mode: CameraMode::Walk,
            eye: [0.0, 26.0, 0.0],
            walk_yaw: 0.0,
            walk_pitch: 0.0,
            ..Camera3d::default()
        };
        let mut input = WalkInput::default();
        assert!(input.set_key("W", true));
        for _ in 0..30 {
            assert!(cam.integrate_walk(&input, 1.0 / 60.0, None));
        }
        // 0.5 s at 240 px/s = 120 px along +X
        assert!((cam.eye[0] - 120.0).abs() < 0.5, "got x={}", cam.eye[0]);
        assert!(cam.eye[2].abs() < 1e-4);

        // Diagonal W+D must normalize to the same speed (not sqrt(2) faster).
        cam.eye = [0.0, 26.0, 0.0];
        assert!(input.set_key("d", true));
        for _ in 0..30 {
            assert!(cam.integrate_walk(&input, 1.0 / 60.0, None));
        }
        let dist = cam.eye[0].hypot(cam.eye[2]);
        assert!((dist - 120.0).abs() < 0.5, "diagonal distance={dist}");
        assert!(input.set_key("w", false));
        assert!(input.set_key("d", false));
        assert!(!cam.integrate_walk(&input, 1.0 / 60.0, None));

        // Auto-walk advances along walk_path smoothly.
        let s = stage(1, &params_of_size(Size::Small), 4);
        let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
        cam.fit_mesh(&mesh, 1);
        cam.auto_walk = true;
        let start = cam.eye;
        assert!(cam.advance_auto_walk(0.05, &mesh));
        assert!(
            (cam.eye[0] - start[0]).hypot(cam.eye[2] - start[2]) > 1.0,
            "auto-walk should move camera along walk_path"
        );
    }

    #[test]
    fn pack_uniforms_selects_nearest_torches_first() {
        let s = stage(1, &params_of_size(Size::Medium), 8);
        let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
        assert!(mesh.torches.len() >= 2, "medium floor has multiple torches");
        let far_torch = mesh.torches[mesh.torches.len() - 1];
        let cam = Camera3d {
            mode: CameraMode::Walk,
            eye: far_torch.position,
            ..Camera3d::default()
        };
        let bytes = pack_uniforms(
            &cam,
            &mesh,
            1.5,
            1.0,
            [0.08, 0.08, 0.1],
            0.35,
            MaterialBiome::ObsidianKeep,
        );
        // First torch starts at byte offset 112 (64 + 16 + 16 + 16).
        let x = f32::from_le_bytes([bytes[112], bytes[113], bytes[114], bytes[115]]);
        let y = f32::from_le_bytes([bytes[116], bytes[117], bytes[118], bytes[119]]);
        let z = f32::from_le_bytes([bytes[120], bytes[121], bytes[122], bytes[123]]);
        assert!(
            (x - far_torch.position[0]).abs() < 1e-3
                && (y - far_torch.position[1]).abs() < 1e-3
                && (z - far_torch.position[2]).abs() < 1e-3,
            "nearest torch should be packed at index 0"
        );
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn wgsl_shader_compiles_both_pbr_and_flame_pipelines() {
        // Validates floor3d.wgsl (including bind group layouts, vertex stride, and entry points)
        // whenever a GPU or software Vulkan/GL adapter is present.
        let instance = wgpu::Instance::default();
        let adapter =
            futures_executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..wgpu::RequestAdapterOptions::default()
            }))
            .or_else(|_| {
                futures_executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    force_fallback_adapter: true,
                    ..wgpu::RequestAdapterOptions::default()
                }))
            });
        let Ok(adapter) = adapter else { return };
        let Ok((device, queue)) =
            futures_executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let samples = choose_sample_count(&adapter, format);
        let scene = create_scene_pipeline(&device, format, samples);
        let _mats = upload_biome_materials(
            &device,
            &queue,
            &scene,
            MaterialBiome::StoneDungeon,
            TextureResolution::Low256,
        );
    }
}
