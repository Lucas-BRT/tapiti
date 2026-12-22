//! Native offscreen 4x MSAA `HiDPI` `wgpu` renderer producing BGRA `Arc<RenderImage>` frames
//! on a dedicated background thread.

use super::{
    DEPTH_FORMAT, FloorGpuMeshes, FrameRequest, MaterialGpuSet, PreparedBiomeTextures,
    ScenePipeline, choose_sample_count, create_scene_pipeline, draw_scene, prepare_biome_textures,
    upload_biome_materials, upload_floor_mesh, upload_prepared_materials,
};
use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use tapiti_mesh::{FloorMesh, MaterialBiome, TextureResolution};

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
const MAX_DIM_SETTLED: u32 = 2560;
const MAX_DIM_INTERACTING: u32 = 1440;

struct PrewarmJob {
    mesh: Arc<FloorMesh>,
    revision: u64,
    biome: MaterialBiome,
    tex_resolution: TextureResolution,
}

struct SharedSlot {
    pending: Option<FrameRequest>,
    prewarm: Option<PrewarmJob>,
    shutdown: bool,
}

type LatestFrame = Arc<Mutex<Option<(u64, Arc<RenderImage>)>>>;

pub(super) struct NativeRenderer3d {
    slot: Arc<(Mutex<SharedSlot>, Condvar)>,
    latest: LatestFrame,
    calls: Arc<AtomicU64>,
    cached: Option<(u64, Arc<RenderImage>)>,
    last_prewarm: (u64, MaterialBiome, TextureResolution),
}

impl NativeRenderer3d {
    pub(super) fn new() -> Self {
        let slot = Arc::new((
            Mutex::new(SharedSlot {
                pending: None,
                prewarm: None,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let latest = Arc::new(Mutex::new(None));
        let calls = Arc::new(AtomicU64::new(0));

        let slot_bg = Arc::clone(&slot);
        let latest_bg = Arc::clone(&latest);
        let calls_bg = Arc::clone(&calls);
        std::thread::spawn(move || render_worker(&slot_bg, &latest_bg, &calls_bg));

        Self {
            slot,
            latest,
            calls,
            cached: None,
            last_prewarm: (0, MaterialBiome::StoneDungeon, TextureResolution::Low256),
        }
    }

    pub(super) fn prewarm(
        &mut self,
        mesh: Arc<FloorMesh>,
        revision: u64,
        biome: MaterialBiome,
        tex_resolution: TextureResolution,
    ) {
        let key = (revision, biome, tex_resolution);
        if self.last_prewarm == key {
            return;
        }
        self.last_prewarm = key;
        if let Ok(mut guard) = self.slot.0.lock() {
            guard.prewarm = Some(PrewarmJob {
                mesh,
                revision,
                biome,
                tex_resolution,
            });
            self.slot.1.notify_one();
        }
    }

    pub(super) fn submit(&self, req: FrameRequest) {
        if let Ok(mut guard) = self.slot.0.lock() {
            guard.pending = Some(req);
            self.slot.1.notify_one();
        }
    }

    #[expect(clippy::unused_self, reason = "matches WebRenderer3d method signature")]
    pub(super) const fn hide(&self) {
        // Keep `cached` so switching back to 3D for the same revision displays instantly.
    }

    pub(super) fn latest_image(&mut self, revision: u64) -> Option<Arc<RenderImage>> {
        if let Ok(mut guard) = self.latest.try_lock()
            && let Some(entry) = guard.take()
        {
            self.cached = Some(entry);
        }
        self.cached
            .as_ref()
            .filter(|(rev, _)| *rev == revision)
            .map(|(_, img)| Arc::clone(img))
    }

    pub(super) fn draw_calls(&self) -> u64 {
        self.calls.load(Ordering::Relaxed)
    }
}

impl Drop for NativeRenderer3d {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.0.lock() {
            guard.shutdown = true;
            self.slot.1.notify_one();
        }
    }
}

struct OffscreenTarget {
    width: u32,
    height: u32,
    padded_bpr: u32,
    color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    msaa_color_view: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,
    readback_buf: wgpu::Buffer,
}

impl OffscreenTarget {
    fn new(device: &wgpu::Device, width: u32, height: u32, sample_count: u32) -> Self {
        let w = width.clamp(16, MAX_DIM_SETTLED);
        let h = height.clamp(16, MAX_DIM_SETTLED);
        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded.div_ceil(align) * align;

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tapiti_3d_color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let msaa_color_view = if sample_count > 1 {
            let msaa_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("tapiti_3d_msaa_color"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format: COLOR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            Some(msaa_tex.create_view(&wgpu::TextureViewDescriptor::default()))
        } else {
            None
        };

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tapiti_3d_depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tapiti_3d_readback"),
            size: u64::from(padded_bpr) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Self {
            width: w,
            height: h,
            padded_bpr,
            color_tex,
            color_view,
            msaa_color_view,
            depth_view,
            readback_buf,
        }
    }
}

fn init_device() -> Option<(wgpu::Device, wgpu::Queue, ScenePipeline)> {
    let instance = wgpu::Instance::default();
    let adapter =
        futures_executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..wgpu::RequestAdapterOptions::default()
        }))
        .ok()?;
    let sample_count = choose_sample_count(&adapter, COLOR_FORMAT);
    let (device, queue) =
        futures_executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .ok()?;
    let scene = create_scene_pipeline(&device, COLOR_FORMAT, sample_count);
    Some((device, queue, scene))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "adaptive resolution scaling multiplies bounded pixel dimensions by 0.75"
)]
fn adaptive_dims(req: &FrameRequest) -> (u32, u32) {
    if req.interacting {
        let w = ((req.width_px as f32) * 0.75).round() as u32;
        let h = ((req.height_px as f32) * 0.75).round() as u32;
        (
            w.clamp(16, MAX_DIM_INTERACTING),
            h.clamp(16, MAX_DIM_INTERACTING),
        )
    } else {
        (
            req.width_px.clamp(16, MAX_DIM_SETTLED),
            req.height_px.clamp(16, MAX_DIM_SETTLED),
        )
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "single render loop encoding offscreen MSAA pass, texture cache, and staging readback"
)]
fn render_worker(
    slot: &(Mutex<SharedSlot>, Condvar),
    latest: &Mutex<Option<(u64, Arc<RenderImage>)>>,
    calls: &AtomicU64,
) {
    let Some((device, queue, scene)) = init_device() else {
        return;
    };
    let mut target: Option<OffscreenTarget> = None;
    let mut gpu_meshes = FloorGpuMeshes::default();
    let mut mat_cache: HashMap<(MaterialBiome, TextureResolution), MaterialGpuSet> = HashMap::new();
    let mut uploaded_rev: u64 = 0;

    // Synthesize all 4 biomes in parallel in the background so switching materials is instant.
    let (prep_tx, prep_rx) = std::sync::mpsc::channel::<PreparedBiomeTextures>();
    let default_res = TextureResolution::Medium512;
    for biome in MaterialBiome::ALL {
        let tx = prep_tx.clone();
        std::thread::spawn(move || {
            let prepared = prepare_biome_textures(biome, default_res);
            let _ = tx.send(prepared);
        });
    }
    drop(prep_tx);

    loop {
        while let Ok(prepared) = prep_rx.try_recv() {
            let key = (prepared.biome, prepared.resolution);
            mat_cache
                .entry(key)
                .or_insert_with(|| upload_prepared_materials(&device, &queue, &scene, &prepared));
        }

        let (prewarm, req) = {
            let Ok(mut guard) = slot.0.lock() else { return };
            while guard.pending.is_none() && guard.prewarm.is_none() && !guard.shutdown {
                let Ok(g) = slot.1.wait(guard) else { return };
                guard = g;
            }
            if guard.shutdown {
                return;
            }
            (guard.prewarm.take(), guard.pending.take())
        };

        if let Some(job) = prewarm {
            if uploaded_rev != job.revision {
                gpu_meshes = upload_floor_mesh(&device, &queue, &job.mesh);
                uploaded_rev = job.revision;
            }
            let mat_key = (job.biome, job.tex_resolution);
            mat_cache.entry(mat_key).or_insert_with(|| {
                upload_biome_materials(&device, &queue, &scene, job.biome, job.tex_resolution)
            });
        }

        let Some(req) = req else {
            continue;
        };

        let (w, h) = adaptive_dims(&req);
        if target
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h)
        {
            target = Some(OffscreenTarget::new(&device, w, h, scene.sample_count));
        }
        if uploaded_rev != req.revision {
            gpu_meshes = upload_floor_mesh(&device, &queue, &req.mesh);
            uploaded_rev = req.revision;
        }
        let mat_key = (req.biome, req.tex_resolution);
        let mats = mat_cache.entry(mat_key).or_insert_with(|| {
            upload_biome_materials(&device, &queue, &scene, req.biome, req.tex_resolution)
        });
        queue.write_buffer(&scene.uniform_buf, 0, &req.uniform_bytes);

        let Some(t) = target.as_ref() else {
            continue;
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("tapiti_3d_encoder"),
        });
        {
            let (color_view, resolve_target) = t
                .msaa_color_view
                .as_ref()
                .map_or((&t.color_view, None), |msaa| (msaa, Some(&t.color_view)));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tapiti_3d_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: req.clear_color[0],
                            g: req.clear_color[1],
                            b: req.clear_color[2],
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            draw_scene(&mut pass, &scene, &gpu_meshes, mats, req.show_ceiling);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &t.color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &t.readback_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(t.padded_bpr),
                    rows_per_image: Some(t.height),
                },
            },
            wgpu::Extent3d {
                width: t.width,
                height: t.height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));

        let slice = t.readback_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        if rx.recv().ok().and_then(Result::ok).is_some()
            && let Ok(mapped) = slice.get_mapped_range()
        {
            let row_bytes = (t.width * 4) as usize;
            let stride = t.padded_bpr as usize;
            let mut pixels = Vec::with_capacity(row_bytes * t.height as usize);
            for y in 0..t.height as usize {
                let start = y * stride;
                pixels.extend_from_slice(&mapped[start..start + row_bytes]);
            }
            drop(mapped);
            t.readback_buf.unmap();
            if let Some(buf) = RgbaImage::from_raw(t.width, t.height, pixels) {
                let img = Arc::new(RenderImage::new(smallvec![Frame::new(buf)]));
                calls.fetch_add(1, Ordering::Relaxed);
                if let Ok(mut out) = latest.lock() {
                    *out = Some((req.revision, img));
                }
            }
        }
    }
}
