//! Zero-readback WebGPU/WebGL2 `wgpu` renderer targeting `<canvas id="tapiti-3d-canvas">`
//! at full browser DPR with 4x MSAA (automatic 1x fallback when unsupported).

use super::{
    DEPTH_FORMAT, FloorGpuMeshes, FrameRequest, MaterialGpuSet, ScenePipeline, choose_sample_count,
    create_scene_pipeline, draw_scene, upload_biome_materials, upload_floor_mesh,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use tapiti_mesh::{FloorMesh, MaterialBiome, TextureResolution};
use wasm_bindgen::JsCast as _;

struct GpuState {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    scene: ScenePipeline,
    msaa_color_view: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,
    gpu_meshes: FloorGpuMeshes,
    mat_cache: HashMap<(MaterialBiome, TextureResolution), MaterialGpuSet>,
    uploaded_rev: u64,
    calls: u64,
}

#[derive(Default)]
struct SharedWeb3d {
    initializing: bool,
    failed: bool,
    gpu: Option<GpuState>,
    pending: Option<FrameRequest>,
}

pub(super) struct WebRenderer3d {
    shared: Rc<RefCell<SharedWeb3d>>,
}

impl WebRenderer3d {
    pub(super) fn new() -> Self {
        Self {
            shared: Rc::new(RefCell::new(SharedWeb3d::default())),
        }
    }

    pub(super) fn submit(&self, req: FrameRequest) {
        position_canvas(&req.bounds, req.width_px, req.height_px, true);
        let needs_init = {
            let mut s = self.shared.borrow_mut();
            if s.failed {
                return;
            }
            if let Some(gpu) = s.gpu.as_mut() {
                render_frame(gpu, &req);
                return;
            }
            s.pending = Some(req);
            if s.initializing {
                false
            } else {
                s.initializing = true;
                true
            }
        };
        if needs_init {
            let shared = Rc::clone(&self.shared);
            wasm_bindgen_futures::spawn_local(async move {
                if let Some(mut gpu) = init_web_gpu().await {
                    let mut s = shared.borrow_mut();
                    if let Some(req) = s.pending.take() {
                        render_frame(&mut gpu, &req);
                    }
                    s.gpu = Some(gpu);
                    s.initializing = false;
                } else {
                    let mut s = shared.borrow_mut();
                    s.failed = true;
                    s.initializing = false;
                }
            });
        }
    }

    #[expect(
        clippy::unused_self,
        reason = "matches NativeRenderer3d method signature"
    )]
    pub(super) fn hide(&self) {
        if let Some(canvas) = find_canvas()
            && let Ok(el) = canvas.dyn_into::<web_sys::HtmlElement>()
        {
            let _ = el.style().set_property("display", "none");
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "matches NativeRenderer3d signature which moves Arc to worker thread"
    )]
    pub(super) fn prewarm(
        &self,
        mesh: Arc<FloorMesh>,
        revision: u64,
        biome: MaterialBiome,
        tex_resolution: TextureResolution,
    ) {
        let mut s = self.shared.borrow_mut();
        if let Some(gpu) = s.gpu.as_mut() {
            if gpu.uploaded_rev != revision {
                gpu.gpu_meshes = upload_floor_mesh(&gpu.device, &gpu.queue, &mesh);
                gpu.uploaded_rev = revision;
            }
            let mat_key = (biome, tex_resolution);
            gpu.mat_cache.entry(mat_key).or_insert_with(|| {
                upload_biome_materials(&gpu.device, &gpu.queue, &gpu.scene, biome, tex_resolution)
            });
        }
    }

    #[expect(
        clippy::unused_self,
        reason = "matches NativeRenderer3d method signature"
    )]
    pub(super) const fn latest_image(&self, _revision: u64) -> Option<Arc<gpui_kit::RenderImage>> {
        None
    }

    pub(super) fn draw_calls(&self) -> u64 {
        self.shared.borrow().gpu.as_ref().map_or(0, |gpu| gpu.calls)
    }
}

fn find_canvas() -> Option<web_sys::HtmlCanvasElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id("tapiti-3d-canvas")?
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .ok()
}

fn position_canvas(bounds: &gpui_kit::Bounds<gpui_kit::Pixels>, w_px: u32, h_px: u32, show: bool) {
    let Some(canvas) = find_canvas() else { return };
    if canvas.width() != w_px.max(1) {
        canvas.set_width(w_px.max(1));
    }
    if canvas.height() != h_px.max(1) {
        canvas.set_height(h_px.max(1));
    }
    if let Ok(el) = canvas.dyn_into::<web_sys::HtmlElement>() {
        let style = el.style();
        let _ = style.set_property("display", if show { "block" } else { "none" });
        let _ = style.set_property("left", &format!("{}px", f32::from(bounds.origin.x)));
        let _ = style.set_property("top", &format!("{}px", f32::from(bounds.origin.y)));
        let _ = style.set_property("width", &format!("{}px", f32::from(bounds.size.width)));
        let _ = style.set_property("height", &format!("{}px", f32::from(bounds.size.height)));
    }
}

fn make_msaa_color_view(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    sample_count: u32,
) -> Option<wgpu::TextureView> {
    if sample_count <= 1 {
        return None;
    }
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tapiti_3d_web_msaa_color"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    Some(tex.create_view(&wgpu::TextureViewDescriptor::default()))
}

fn make_depth_view(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    sample_count: u32,
) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tapiti_3d_web_depth"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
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
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

#[expect(
    clippy::future_not_send,
    reason = "single-threaded wasm32 browser future using web_sys and WebGPU/WebGL2"
)]
async fn init_web_gpu() -> Option<GpuState> {
    let canvas = find_canvas()?;
    let w = canvas.width().max(1);
    let h = canvas.height().max(1);
    let instance = wgpu::Instance::default();
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
        .ok()?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            ..wgpu::RequestAdapterOptions::default()
        })
        .await
        .ok()?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("tapiti_web_3d_device"),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            ..wgpu::DeviceDescriptor::default()
        })
        .await
        .ok()?;
    let caps = surface.get_capabilities(&adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| {
            matches!(
                f,
                wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
            )
        })
        .or_else(|| caps.formats.first().copied())?;
    let sample_count = choose_sample_count(&adapter, format);
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: w,
        height: h,
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: caps
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto),
        color_space: wgpu::SurfaceColorSpace::Auto,
        view_formats: Vec::new(),
        desired_maximum_frame_latency: 2,
    };
    surface.configure(&device, &config);
    let scene = create_scene_pipeline(&device, format, sample_count);
    let msaa_color_view = make_msaa_color_view(&device, w, h, format, sample_count);
    let depth_view = make_depth_view(&device, w, h, sample_count);
    Some(GpuState {
        surface,
        config,
        device,
        queue,
        scene,
        msaa_color_view,
        depth_view,
        gpu_meshes: FloorGpuMeshes::default(),
        mat_cache: HashMap::new(),
        uploaded_rev: 0,
        calls: 0,
    })
}

fn render_frame(gpu: &mut GpuState, req: &FrameRequest) {
    let w = req.width_px.max(1);
    let h = req.height_px.max(1);
    if gpu.config.width != w || gpu.config.height != h {
        gpu.config.width = w;
        gpu.config.height = h;
        gpu.surface.configure(&gpu.device, &gpu.config);
        gpu.msaa_color_view =
            make_msaa_color_view(&gpu.device, w, h, gpu.config.format, gpu.scene.sample_count);
        gpu.depth_view = make_depth_view(&gpu.device, w, h, gpu.scene.sample_count);
    }
    if gpu.uploaded_rev != req.revision {
        gpu.gpu_meshes = upload_floor_mesh(&gpu.device, &gpu.queue, &req.mesh);
        gpu.uploaded_rev = req.revision;
    }
    let mat_key = (req.biome, req.tex_resolution);
    let mats = gpu.mat_cache.entry(mat_key).or_insert_with(|| {
        upload_biome_materials(
            &gpu.device,
            &gpu.queue,
            &gpu.scene,
            req.biome,
            req.tex_resolution,
        )
    });
    gpu.queue
        .write_buffer(&gpu.scene.uniform_buf, 0, &req.uniform_bytes);
    let (wgpu::CurrentSurfaceTexture::Success(frame)
    | wgpu::CurrentSurfaceTexture::Suboptimal(frame)) = gpu.surface.get_current_texture()
    else {
        return;
    };
    let surface_view = frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let (color_view, resolve_target) = gpu
        .msaa_color_view
        .as_ref()
        .map_or((&surface_view, None), |msaa| (msaa, Some(&surface_view)));
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("tapiti_web_3d_encoder"),
        });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tapiti_web_3d_pass"),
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
                view: &gpu.depth_view,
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
        draw_scene(
            &mut pass,
            &gpu.scene,
            &gpu.gpu_meshes,
            mats,
            req.show_ceiling,
        );
    }
    gpu.queue.submit(Some(encoder.finish()));
    gpu.queue.present(frame);
    gpu.calls = gpu.calls.saturating_add(1);
}
