//! wgpu timeline compositor and WGSL effects (Engine/TimelineCompositor, ClipEffects, CaptionRenderer).

pub mod grade_cube;
pub mod scene;
pub mod scopes;
pub mod text;

pub use grade_cube::{bake_combined_lut, built_in_look_names, CubeLut};
pub use scene::{resolve_project_scene, LayerSource, ReframeWindow, SceneLayer, SceneRenderer};
pub use scopes::{compute_video_scopes, SCOPE_PLANE_SIZE, SCOPE_SIDE, SCOPE_TOTAL_BYTES};
pub use text::{build_caption_layers, render_caption_bitmap, render_text_clip, CaptionLayer, RgbaBitmap};

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use editroom_media::{PixelKind, SourceColor, YuvFrame};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LayerPlacement {
    /// Normalized `(x, y, width, height)` in `0.0..=1.0` inside the preview screen.
    pub rect: [f32; 4],
    pub opacity: f32,
    #[serde(default)]
    pub source_color: SourceColor,
    #[serde(default)]
    pub rotation_deg: i32,
    #[serde(default)]
    pub is_bt2020: bool,
    /// When set, fills `rect` with this solid RGBA colour instead of sampling video textures.
    #[serde(default)]
    pub solid_rgba: Option<[f32; 4]>,
}

impl Default for LayerPlacement {
    fn default() -> Self {
        Self {
            rect: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            source_color: SourceColor::Standard,
            rotation_deg: 0,
            is_bt2020: false,
            solid_rgba: None,
        }
    }
}

impl LayerPlacement {
    /// Aspect-fits a source of `(src_w, src_h)` into a canvas of `(canvas_w, canvas_h)` (letterbox / pillarbox).
    pub fn fit_aspect(src_w: f64, src_h: f64, canvas_w: f64, canvas_h: f64) -> [f32; 4] {
        if src_w <= 0.0 || src_h <= 0.0 || canvas_w <= 0.0 || canvas_h <= 0.0 {
            return [0.0, 0.0, 1.0, 1.0];
        }
        let src_ar = src_w / src_h;
        let can_ar = canvas_w / canvas_h;
        if (src_ar - can_ar).abs() < 1e-3 {
            return [0.0, 0.0, 1.0, 1.0];
        }
        if src_ar > can_ar {
            let h = (can_ar / src_ar) as f32;
            [0.0, (1.0 - h) * 0.5, 1.0, h]
        } else {
            let w = (src_ar / can_ar) as f32;
            [(1.0 - w) * 0.5, 0.0, w, 1.0]
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ViewportRect {
    /// Physical pixel coordinates inside the window client area.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLayerParams {
    rect: [f32; 4],
    flags: [f32; 4],
    color_rot: [f32; 4],
    solid_color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuUniforms {
    viewport: [f32; 4],
    bg_and_mode: [f32; 4],
    layer0: GpuLayerParams,
    layer1: GpuLayerParams,
}

struct LayerTextures {
    width: u32,
    height: u32,
    last_data_ptr: usize,
    tex_y: wgpu::Texture,
    view_y: wgpu::TextureView,
    tex_u: wgpu::Texture,
    view_u: wgpu::TextureView,
    tex_v: wgpu::Texture,
    view_v: wgpu::TextureView,
    tex_uv: wgpu::Texture,
    view_uv: wgpu::TextureView,
}

impl LayerTextures {
    fn new(device: &wgpu::Device, width: u32, height: u32, label: &str) -> Self {
        let w = width.max(2) & !1;
        let h = height.max(2) & !1;
        let cw = (w / 2).max(1);
        let ch = (h / 2).max(1);

        let make_tex = |tw: u32, th: u32, format: wgpu::TextureFormat, tag: &str| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(&format!("{label}_{tag}")),
                size: wgpu::Extent3d {
                    width: tw,
                    height: th,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (tex, view)
        };

        let (tex_y, view_y) = make_tex(w, h, wgpu::TextureFormat::R8Unorm, "y");
        let (tex_u, view_u) = make_tex(cw, ch, wgpu::TextureFormat::R8Unorm, "u");
        let (tex_v, view_v) = make_tex(cw, ch, wgpu::TextureFormat::R8Unorm, "v");
        let (tex_uv, view_uv) = make_tex(cw, ch, wgpu::TextureFormat::Rg8Unorm, "uv");

        Self {
            width: w,
            height: h,
            last_data_ptr: 0,
            tex_y,
            view_y,
            tex_u,
            view_u,
            tex_v,
            view_v,
            tex_uv,
            view_uv,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &YuvFrame, label: &str) -> bool {
        let mut recreated = false;
        if self.width != frame.width || self.height != frame.height {
            *self = Self::new(device, frame.width, frame.height, label);
            recreated = true;
        }

        let ptr = Arc::as_ptr(&frame.data) as usize;
        if !recreated && self.last_data_ptr == ptr {
            return false;
        }
        self.last_data_ptr = ptr;

        let w = self.width;
        let h = self.height;
        let cw = (w / 2).max(1);
        let ch = (h / 2).max(1);

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.tex_y,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            frame.y_plane(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        match frame.kind {
            PixelKind::I420 => {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.tex_u,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    frame.u_or_uv_plane(),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(cw),
                        rows_per_image: Some(ch),
                    },
                    wgpu::Extent3d {
                        width: cw,
                        height: ch,
                        depth_or_array_layers: 1,
                    },
                );
                if let Some(v_data) = frame.v_plane() {
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &self.tex_v,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        v_data,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(cw),
                            rows_per_image: Some(ch),
                        },
                        wgpu::Extent3d {
                            width: cw,
                            height: ch,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
            PixelKind::Nv12 => {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.tex_uv,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    frame.u_or_uv_plane(),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(cw * 2),
                        rows_per_image: Some(ch),
                    },
                    wgpu::Extent3d {
                        width: cw,
                        height: ch,
                        depth_or_array_layers: 1,
                    },
                );
            }
            PixelKind::Rgba => {}
        }

        recreated
    }
}

struct OffscreenCache {
    width: u32,
    height: u32,
    padded_bpr: u32,
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    read_buf: wgpu::Buffer,
}

pub struct Compositor {
    adapter_name: String,
    backend_name: String,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    target_format: wgpu::TextureFormat,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    layer0: LayerTextures,
    layer1: LayerTextures,
    bind_group: wgpu::BindGroup,
    offscreen: Option<OffscreenCache>,
}

impl Compositor {
    pub fn new_for_window<W>(
        window: Arc<W>,
        width: u32,
        height: u32,
        vsync: bool,
    ) -> Result<Self, String>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12 | wgpu::Backends::VULKAN,
            ..Default::default()
        });

        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("create_surface failed: {e}"))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| "no suitable GPU adapter found".to_string())?;

        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("editroom_compositor_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| format!("request_device failed: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        // Prefer non-sRGB Bgra8Unorm / Rgba8Unorm so BT.709 / CSS #0A0A0A values map 1:1 without double gamma.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
            .unwrap_or(caps.formats[0]);

        let present_mode = if !vsync && caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            wgpu::PresentMode::Immediate
        } else if !vsync && caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };

        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
            .unwrap_or(caps.alpha_modes[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        Ok(Self::build_common(
            info.name,
            format!("{:?}", info.backend),
            device,
            queue,
            Some(surface),
            Some(config),
            format,
        ))
    }

    pub fn new_headless() -> Result<Self, String> {
        // Prefer DX12 first on Windows, with Vulkan fallback.
        let mut instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let mut adapter_opt = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }));
        if adapter_opt.is_none() {
            instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN,
                ..Default::default()
            });
            adapter_opt = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            }));
        }
        let adapter = adapter_opt.ok_or_else(|| "no headless GPU adapter found".to_string())?;

        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("editroom_headless_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| format!("request_device failed: {e}"))?;

        Ok(Self::build_common(
            info.name,
            format!("{:?}", info.backend),
            device,
            queue,
            None,
            None,
            wgpu::TextureFormat::Rgba8Unorm,
        ))
    }

    fn build_common(
        adapter_name: String,
        backend_name: String,
        device: wgpu::Device,
        queue: wgpu::Queue,
        surface: Option<wgpu::Surface<'static>>,
        surface_config: Option<wgpu::SurfaceConfiguration>,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compositor_wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("compositor.wgsl").into()),
        });

        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("compositor_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(2),
                tex_entry(3),
                tex_entry(4),
                tex_entry(5),
                tex_entry(6),
                tex_entry(7),
                tex_entry(8),
                tex_entry(9),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("compositor_pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("compositor_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("compositor_linear_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("compositor_uniforms"),
            size: std::mem::size_of::<GpuUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let layer0 = LayerTextures::new(&device, 16, 16, "l0");
        let layer1 = LayerTextures::new(&device, 16, 16, "l1");
        let bind_group = Self::make_bind_group(
            &device,
            &bind_group_layout,
            &uniform_buf,
            &sampler,
            &layer0,
            &layer1,
        );

        Self {
            adapter_name,
            backend_name,
            device,
            queue,
            surface,
            surface_config,
            target_format,
            bind_group_layout,
            pipeline,
            sampler,
            uniform_buf,
            layer0,
            layer1,
            bind_group,
            offscreen: None,
        }
    }

    fn make_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform_buf: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        l0: &LayerTextures,
        l1: &LayerTextures,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("compositor_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&l0.view_y),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&l0.view_u),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&l0.view_v),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&l0.view_uv),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&l1.view_y),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&l1.view_u),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&l1.view_v),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&l1.view_uv),
                },
            ],
        })
    }

    pub fn adapter_summary(&self) -> String {
        format!("{} ({})", self.adapter_name, self.backend_name)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if let (Some(surface), Some(cfg)) = (&self.surface, &mut self.surface_config) {
            if cfg.width != width || cfg.height != height {
                cfg.width = width;
                cfg.height = height;
                surface.configure(&self.device, cfg);
            }
        }
    }

    fn prepare_layers_and_uniforms(
        &mut self,
        surface_w: u32,
        surface_h: u32,
        viewport: ViewportRect,
        l0: Option<(&YuvFrame, LayerPlacement)>,
        l1: Option<(&YuvFrame, LayerPlacement)>,
    ) {
        let mut rebuild_bg = false;
        if let Some((f0, _)) = l0 {
            if self.layer0.upload(&self.device, &self.queue, f0, "l0") {
                rebuild_bg = true;
            }
        }
        if let Some((f1, _)) = l1 {
            if self.layer1.upload(&self.device, &self.queue, f1, "l1") {
                rebuild_bg = true;
            }
        }
        if rebuild_bg {
            self.bind_group = Self::make_bind_group(
                &self.device,
                &self.bind_group_layout,
                &self.uniform_buf,
                &self.sampler,
                &self.layer0,
                &self.layer1,
            );
        }

        let sw = surface_w.max(1) as f32;
        let sh = surface_h.max(1) as f32;
        let vp_norm = [
            viewport.x as f32 / sw,
            viewport.y as f32 / sh,
            viewport.width.max(1) as f32 / sw,
            viewport.height.max(1) as f32 / sh,
        ];

        let mk_params = |opt: Option<(&YuvFrame, LayerPlacement)>| match opt {
            Some((f, p)) => {
                let rot_steps = ((p.rotation_deg.rem_euclid(360)) / 90) as f32;
                let mode = if p.solid_rgba.is_some() { 2.0 } else { 1.0 };
                let bt2020 = if p.is_bt2020 || !p.source_color.is_standard() { 1.0 } else { 0.0 };
                GpuLayerParams {
                    rect: p.rect,
                    flags: [
                        mode,
                        if f.kind == PixelKind::Nv12 { 1.0 } else { 0.0 },
                        if f.full_range { 1.0 } else { 0.0 },
                        p.opacity,
                    ],
                    color_rot: [p.source_color.shader_id() as f32, rot_steps, bt2020, 0.0],
                    solid_color: p.solid_rgba.unwrap_or([0.0, 0.0, 0.0, 1.0]),
                }
            }
            None => GpuLayerParams {
                rect: [0.0, 0.0, 1.0, 1.0],
                flags: [0.0, 0.0, 0.0, 0.0],
                color_rot: [0.0, 0.0, 0.0, 0.0],
                solid_color: [0.0, 0.0, 0.0, 0.0],
            },
        };

        let bg_c = 10.0 / 255.0; // #0A0A0A matching Editroom Dark theme
        let uniforms = GpuUniforms {
            viewport: vp_norm,
            bg_and_mode: [
                bg_c,
                bg_c,
                bg_c,
                if self.target_format.is_srgb() { 1.0 } else { 0.0 },
            ],
            layer0: mk_params(l0),
            layer1: mk_params(l1),
        };
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
    }

    /// Composites up to two 4K YUV layers onto the window surface inside `viewport`.
    pub fn render_to_surface(
        &mut self,
        viewport: ViewportRect,
        l0: Option<(&YuvFrame, LayerPlacement)>,
        l1: Option<(&YuvFrame, LayerPlacement)>,
    ) -> Result<(), String> {
        let (sw, sh) = match &self.surface_config {
            Some(cfg) => (cfg.width, cfg.height),
            None => return Err("compositor has no window surface".into()),
        };

        self.prepare_layers_and_uniforms(sw, sh, viewport, l0, l1);

        let surface = self.surface.as_ref().unwrap();
        let frame = match surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                if let Some(cfg) = &self.surface_config {
                    surface.configure(&self.device, cfg);
                }
                surface
                    .get_current_texture()
                    .map_err(|e| format!("reacquire surface failed: {e}"))?
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(e) => return Err(format!("surface error: {e}")),
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("compositor_surface_enc"),
            });

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("compositor_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 10.0 / 255.0,
                            g: 10.0 / 255.0,
                            b: 10.0 / 255.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(&self.pipeline);
            rpass.set_bind_group(0, &self.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
        Ok(())
    }

    /// Fast zero-allocation-per-frame GPU composition into `[width_u32_le, height_u32_le, RGBA8...]`
    /// using cached offscreen render target & staging buffer.
    pub fn render_frame_packet(
        &mut self,
        width: u32,
        height: u32,
        l0: Option<(&YuvFrame, LayerPlacement)>,
        l1: Option<(&YuvFrame, LayerPlacement)>,
    ) -> Result<Vec<u8>, String> {
        let width = width.clamp(16, 3840) & !1;
        let height = height.clamp(16, 2160) & !1;
        let vp = ViewportRect {
            x: 0,
            y: 0,
            width,
            height,
        };
        self.prepare_layers_and_uniforms(width, height, vp, l0, l1);

        let needs_recreate = match &self.offscreen {
            Some(c) => c.width != width || c.height != height,
            None => true,
        };
        if needs_recreate {
            let padded_bpr = ((width * 4 + 255) / 256) * 256;
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("cached_offscreen_rt"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let read_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cached_offscreen_readback"),
                size: (padded_bpr * height) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.offscreen = Some(OffscreenCache {
                width,
                height,
                padded_bpr,
                tex,
                view,
                read_buf,
            });
        }

        let cache = self.offscreen.as_ref().unwrap();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame_packet_enc"),
            });

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame_packet_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cache.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(&self.pipeline);
            rpass.set_bind_group(0, &self.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &cache.tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &cache.read_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cache.padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        self.queue.submit(std::iter::once(encoder.finish()));
        let slice = cache.read_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;

        let mapped = slice.get_mapped_range();
        let row_bytes = (width * 4) as usize;
        let mut out = Vec::with_capacity(8 + row_bytes * height as usize);
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        for row in 0..height {
            let start = (row * cache.padded_bpr) as usize;
            out.extend_from_slice(&mapped[start..start + row_bytes]);
        }
        drop(mapped);
        cache.read_buf.unmap();
        Ok(out)
    }

    /// Offscreen render at `(width, height)` for benchmarks and colour-patch verification.
    /// If `readback` is true, returns tightly packed RGBA8 pixels (`width * height * 4`).
    pub fn render_offscreen(
        &mut self,
        width: u32,
        height: u32,
        l0: Option<(&YuvFrame, LayerPlacement)>,
        l1: Option<(&YuvFrame, LayerPlacement)>,
        readback: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let vp = ViewportRect {
            x: 0,
            y: 0,
            width,
            height,
        };
        self.prepare_layers_and_uniforms(width, height, vp, l0, l1);

        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen_rt"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("offscreen_enc"),
            });

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("offscreen_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(&self.pipeline);
            rpass.set_bind_group(0, &self.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }

        if !readback {
            self.queue.submit(std::iter::once(encoder.finish()));
            self.device.poll(wgpu::Maintain::Wait);
            return Ok(None);
        }

        let padded_bpr = ((width * 4 + 255) / 256) * 256;
        let read_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("offscreen_readback"),
            size: (padded_bpr * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &read_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        self.queue.submit(std::iter::once(encoder.finish()));
        let slice = read_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;

        let mapped = slice.get_mapped_range();
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height {
            let start = (row * padded_bpr) as usize;
            out.extend_from_slice(&mapped[start..start + (width * 4) as usize]);
        }
        drop(mapped);
        read_buf.unmap();
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_media::VideoDecoder;
    use std::path::PathBuf;
    use std::time::Instant;

    #[test]
    fn headless_two_layer_4k_composite_and_patch_colors() {
        let media = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/media");
        let clip1 = media.join("sdr_h264_2160p30.mov");
        let clip2 = media.join("layer2_h264_2160p30.mov");
        if !clip1.exists() || !clip2.exists() {
            return;
        }

        let mut dec1 = VideoDecoder::open(&clip1, true).expect("dec1");
        let mut dec2 = VideoDecoder::open(&clip2, true).expect("dec2");
        let mut comp = Compositor::new_headless().expect("headless wgpu");
        println!("GPU Adapter: {}", comp.adapter_summary());

        let f1 = dec1.next_frame().unwrap().unwrap();
        let f2 = dec2.next_frame().unwrap().unwrap();
        let p0 = LayerPlacement::default();
        let p1 = LayerPlacement {
            rect: [0.55, 0.50, 0.40, 0.40],
            opacity: 0.92,
            ..Default::default()
        };

        let rgba = comp
            .render_offscreen(1920, 1080, Some((&f1, p0)), Some((&f2, p1)), true)
            .expect("render")
            .unwrap();

        // Patch 2 (red: ~200, 40, 40) sits around x = 2.5/6 * 1920 = 800, y = 200 (outside PiP rect!)
        let idx = (200 * 1920 + 800) * 4;
        let (r, g, b) = (rgba[idx], rgba[idx + 1], rgba[idx + 2]);
        println!("Sampled red patch RGB = ({r}, {g}, {b})");
        assert!(r > 170 && g < 70 && b < 70, "unexpected red patch RGB: ({r}, {g}, {b})");

        // Measure 60 frames of dual-4K decode + GPU 2-layer composite!
        let t0 = Instant::now();
        let mut rendered = 0usize;
        for _ in 0..60 {
            let Some(a) = dec1.next_frame().unwrap() else { break };
            let Some(b) = dec2.next_frame().unwrap() else { break };
            comp.render_offscreen(1920, 1080, Some((&a, p0)), Some((&b, p1)), false)
                .unwrap();
            rendered += 1;
        }
        let secs = t0.elapsed().as_secs_f64();
        let fps = rendered as f64 / secs;
        println!("Dual-4K decode + wgpu 2-layer composite: {rendered} frames in {secs:.3}s = {fps:.1} fps");
        assert!(fps >= 30.0, "expected >= 30 fps for dual-4K composite, got {fps:.1} fps");
    }

    #[test]
    fn gpu_source_color_converts_hlg_pq_and_apple_log_clips() {
        let media = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/media");
        if !media.join("applelog_prores_1080p30.mov").exists() {
            return;
        }
        let mut comp = Compositor::new_headless().expect("headless wgpu");

        for (file, color) in [
            ("applelog_prores_1080p30.mov", SourceColor::AppleLog),
            ("hlg_hevc10_1080p30.mov", SourceColor::Hlg),
            ("pq_hevc10_1080p30.mov", SourceColor::Pq),
        ] {
            let mut dec = VideoDecoder::open(media.join(file), false).expect(file);
            let frame = dec.next_frame().unwrap().unwrap();
            let place = LayerPlacement {
                source_color: color,
                is_bt2020: true,
                ..Default::default()
            };
            let rgba = comp
                .render_offscreen(600, 300, Some((&frame, place)), None, true)
                .unwrap()
                .unwrap();

            // Sample middle of red (patch 2), green (patch 3), blue (patch 4)
            let sample = |patch: usize| {
                let x = patch * 100 + 50;
                let idx = (150 * 600 + x) * 4;
                [rgba[idx], rgba[idx + 1], rgba[idx + 2]]
            };
            let red = sample(2);
            let green = sample(3);
            let blue = sample(4);
            println!("{file} ({color:?}) -> red={red:?}, green={green:?}, blue={blue:?}");
            assert!(red[0] > red[1] + 80 && red[0] > red[2] + 80, "{file} red={red:?}");
            assert!(green[1] > green[0] + 60 && green[1] > green[2] + 50, "{file} green={green:?}");
            assert!(blue[2] > blue[0] + 70 && blue[2] > blue[1] + 50, "{file} blue={blue:?}");
        }
    }

    #[test]
    fn gpu_scene_renderer_applies_lut_chromakey_mask_wipe_and_gdi_text() {
        use editroom_core::{ChromaKey, ClipMask, ColorGrade, Rgba, TextOutline, TextShadow, TextStyle};

        let mut renderer = SceneRenderer::new().expect("headless SceneRenderer");
        let w = 320u32;
        let h = 180u32;
        let full = [0.0, 0.0, 1.0, 1.0];

        let bg = [0.0, 0.0, 0.0, 1.0];

        // 1) Mono BuiltInLook 3D LUT desaturates a bright red solid into neutral grey
        let mut mono_grade = ColorGrade::default();
        mono_grade.look = Some("Mono".into());
        mono_grade.look_intensity = 1.0;
        let mono_lut = bake_combined_lut(Some(&mono_grade), None, None, false).expect("Mono LUT");
        let mut mono_layer = SceneLayer::simple_solid([0.9, 0.1, 0.1, 1.0], full, 1.0);
        mono_layer.lut_rgba = Some(mono_lut);
        let mono_rgba = renderer.render_rgba(w, h, bg, &[mono_layer]).unwrap();
        let c_idx = ((h / 2) * w + (w / 2)) as usize * 4;
        let (mr, mg, mb) = (mono_rgba[c_idx], mono_rgba[c_idx + 1], mono_rgba[c_idx + 2]);
        println!("Mono LUT red solid -> RGB=({mr}, {mg}, {mb})");
        assert!(
            (mr as i32 - mg as i32).abs() <= 12 && (mg as i32 - mb as i32).abs() <= 12,
            "Mono LUT should desaturate red solid, got ({mr}, {mg}, {mb})"
        );

        // 2) ChromaKey keys out green foreground to reveal red background
        let bg_red = SceneLayer::simple_solid([0.85, 0.1, 0.1, 1.0], full, 1.0);
        let mut fg_green_keyed = SceneLayer::simple_solid([0.05, 0.92, 0.08, 1.0], full, 1.0);
        fg_green_keyed.chroma_key = Some(ChromaKey {
            on: true,
            blue: false,
            threshold: 0.4,
            feather: 0.12,
        });
        fg_green_keyed.occludes_output = false;
        let key_rgba = renderer.render_rgba(w, h, bg, &[bg_red.clone(), fg_green_keyed]).unwrap();
        let (kr, kg, kb) = (key_rgba[c_idx], key_rgba[c_idx + 1], key_rgba[c_idx + 2]);
        println!("ChromaKey green over red -> RGB=({kr}, {kg}, {kb})");
        assert!(kr > 180 && kg < 60 && kb < 60, "ChromaKey failed: ({kr}, {kg}, {kb})");

        // 3) ClipMask keeps center green while revealing red background at top-left corner
        let mut fg_masked = SceneLayer::simple_solid([0.1, 0.85, 0.15, 1.0], full, 1.0);
        fg_masked.mask = Some(ClipMask {
            on: true,
            x: 0.5,
            y: 0.5,
            width: 0.4,
            height: 0.4,
            rotation: 0.0,
            feather: 0.02,
            corners: 0.2,
            keep_outside: false,
            shadow: None,
        });
        fg_masked.occludes_output = false;
        let mask_rgba = renderer.render_rgba(w, h, bg, &[bg_red.clone(), fg_masked]).unwrap();
        let corner_idx = (10 * w + 10) as usize * 4;
        assert!(mask_rgba[c_idx + 1] > 180 && mask_rgba[c_idx] < 60, "Mask center should be green");
        assert!(mask_rgba[corner_idx] > 180 && mask_rgba[corner_idx + 1] < 60, "Mask corner should be red");

        // 4) Wipe reveals left half green, right half red
        let mut fg_wipe = SceneLayer::simple_solid([0.1, 0.85, 0.15, 1.0], full, 1.0);
        fg_wipe.wipe_x = Some(0.5);
        fg_wipe.occludes_output = false;
        let wipe_rgba = renderer.render_rgba(w, h, bg, &[bg_red.clone(), fg_wipe]).unwrap();
        let left_idx = ((h / 2) * w + (w / 4)) as usize * 4;
        let right_idx = ((h / 2) * w + (3 * w / 4)) as usize * 4;
        assert!(wipe_rgba[left_idx + 1] > 180, "Wipe left should be green");
        assert!(wipe_rgba[right_idx] > 180, "Wipe right should be red");

        // 5) Win32 GDI text rasterizer draws visible opaque white glyph pixels onto dark background
        let style = TextStyle {
            string: "EditMW P5".into(),
            font_name: "Segoe UI".into(),
            bold: true,
            size: 48.0,
            color: Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            x: 0.5,
            y: 0.5,
            outline: Some(TextOutline {
                on: true,
                color: Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
                width: 3.0,
            }),
            shadow: Some(TextShadow {
                on: true,
                color: Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
                opacity: 0.8,
                blur: 6.0,
                distance: 4.0,
                angle: Some(90.0),
            }),
            tracking: None,
        };
        let bmp = render_text_clip(&style, w, h).expect("GDI text bitmap");
        let opaque_white = bmp
            .data
            .chunks_exact(4)
            .filter(|px| px[3] > 200 && px[0] > 200 && px[1] > 200 && px[2] > 200)
            .count();
        println!("GDI text opaque white pixels = {opaque_white}");
        assert!(opaque_white > 120, "expected visible white text pixels, got {opaque_white}");
    }

    #[test]
    fn gpu_scene_renderer_blend_modes_film_grain_and_v1312_captions() {
        use editroom_core::{
            BlendMode, CaptionAlign, CaptionBlock, CaptionStyle, CaptionWord, FilmGrain, Rgba,
            TextShadow,
        };
        use uuid::Uuid;

        let mut renderer = SceneRenderer::new().expect("headless SceneRenderer");
        let w = 160u32;
        let h = 90u32;
        let full = [0.0, 0.0, 1.0, 1.0];
        let bg = [0.0, 0.0, 0.0, 1.0];
        let c_idx = ((h / 2) * w + (w / 2)) as usize * 4;

        // 1) Multiply blend: 0.5 grey over 0.8 red -> (0.4, 0, 0) ≈ (102, 0, 0)
        let base_red = SceneLayer::simple_solid([0.8, 0.0, 0.0, 1.0], full, 1.0);
        let mut mul_top = SceneLayer::simple_solid([0.5, 0.5, 0.5, 1.0], full, 1.0);
        mul_top.blend_mode = BlendMode::Multiply;
        mul_top.occludes_output = false;
        let mul_rgba = renderer.render_rgba(w, h, bg, &[base_red.clone(), mul_top]).unwrap();
        let (mr, mg, mb) = (mul_rgba[c_idx], mul_rgba[c_idx + 1], mul_rgba[c_idx + 2]);
        assert!(
            (mr as i32 - 102).abs() <= 8 && mg < 8 && mb < 8,
            "Multiply blend expected ~(102,0,0), got ({mr},{mg},{mb})"
        );

        // 2) Screen blend: 0.5 grey over 0.5 grey -> 1 - (0.5 * 0.5) = 0.75 ≈ 191
        let base_mid = SceneLayer::simple_solid([0.5, 0.5, 0.5, 1.0], full, 1.0);
        let mut scr_top = SceneLayer::simple_solid([0.5, 0.5, 0.5, 1.0], full, 1.0);
        scr_top.blend_mode = BlendMode::Screen;
        scr_top.occludes_output = false;
        let scr_rgba = renderer.render_rgba(w, h, bg, &[base_mid.clone(), scr_top]).unwrap();
        let sr = scr_rgba[c_idx];
        assert!((sr as i32 - 191).abs() <= 8, "Screen blend expected ~191, got {sr}");

        // 3) Film grain adds deterministic per-frame texture that varies across frames
        let mut g1 = base_mid.clone();
        g1.grain = Some(FilmGrain {
            on: true,
            amount: 80.0,
            size: 25.0,
            roughness: 50.0,
            chroma: Some(40.0),
        });
        g1.time_sec = 0.1;
        let mut g1_same = g1.clone();
        let mut g2 = g1.clone();
        g2.time_sec = 0.2;
        g1_same.time_sec = 0.1;
        let f1 = renderer.render_rgba(w, h, bg, &[g1]).unwrap();
        let f1_same = renderer.render_rgba(w, h, bg, &[g1_same]).unwrap();
        let f2 = renderer.render_rgba(w, h, bg, &[g2]).unwrap();
        assert_eq!(f1, f1_same, "Film grain must be deterministic for same timestamp");
        assert_ne!(f1, f2, "Film grain must vary across distinct timestamps");

        // 4) Captions v1.3.12: reveal words-as-said + align + shadow + tracking
        let style = CaptionStyle {
            font_name: Some("Segoe UI".into()),
            bold: Some(true),
            size: 72.0,
            text_color: Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            highlight: true,
            highlight_color: Rgba { r: 1.0, g: 0.84, b: 0.25, a: 1.0 },
            outline: true,
            outline_color: Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
            shadow: Some(TextShadow {
                on: true,
                color: Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
                opacity: 0.7,
                blur: 8.0,
                distance: 4.0,
                angle: Some(90.0),
            }),
            tracking: Some(2.0),
            align: Some(CaptionAlign::Left),
            x: Some(0.1),
            y: 0.8,
            reveal: Some(true),
        };
        let block = CaptionBlock {
            clip_id: Uuid::new_v4(),
            asset_id: Uuid::new_v4(),
            start: 0.0,
            end: 2.0,
            words: vec![
                CaptionWord { start: 0.0, end: 0.6, text: "Hello".into(), source: 0.0, covers: vec![0.0] },
                CaptionWord { start: 0.6, end: 1.2, text: "EditMW".into(), source: 0.6, covers: vec![0.6] },
                CaptionWord { start: 1.2, end: 2.0, text: "World".into(), source: 1.2, covers: vec![1.2] },
            ],
        };
        let layers = build_caption_layers(&[block], &style);
        assert_eq!(layers.len(), 3);
        assert_eq!(layers[0].shown, Some(1));
        assert_eq!(layers[1].shown, Some(2));
        assert_eq!(layers[2].shown, None);
        let bmp0 = render_caption_bitmap(
            &layers[0].words,
            layers[0].lit,
            layers[0].shown,
            &layers[0].style,
            640,
            360,
        )
        .expect("caption reveal frame 0");
        let bmp2 = render_caption_bitmap(
            &layers[2].words,
            layers[2].lit,
            layers[2].shown,
            &layers[2].style,
            640,
            360,
        )
        .expect("caption reveal frame 2");
        let lit0 = bmp0.data.chunks_exact(4).filter(|p| p[3] > 180).count();
        let lit2 = bmp2.data.chunks_exact(4).filter(|p| p[3] > 180).count();
        assert!(lit0 > 80 && lit2 > lit0, "Reveal should grow visible pixels: lit0={lit0}, lit2={lit2}");
    }
}
