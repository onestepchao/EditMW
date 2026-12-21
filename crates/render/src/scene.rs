//! Multi-layer `wgpu` effects compositor (`SceneRenderer`) + shared `Project` timeline evaluator.
//! Used identically by both live preview (`ProjectPlayback`) and offline hardware export
//! (`editroom-export`), guaranteeing pixel-identical effects, grading, masking, keying,
//! transitions, speed ramps, zoom/axis moves, text, captions, and aspect-crop reframing.

use std::collections::HashMap;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use editroom_core::{
    BlendMode, ChromaKey, Clip, ClipKind, ClipMask, FilmGrain, Project, TextShadow, TransitionKind,
};
use editroom_media::{
    mirrored_source_time, MediaStore, PixelKind, SourceColor, VideoDecoder, YuvFrame,
};
use uuid::Uuid;

use crate::grade_cube::{bake_combined_lut, identity_lut, LUT_DIM};
use crate::text::{render_caption_bitmap, render_text_clip, CaptionLayer, RgbaBitmap};
use crate::LayerPlacement;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LayerUniforms {
    rect: [f32; 4],
    flags: [f32; 4],
    color_rot: [f32; 4],
    solid_color: [f32; 4],
    chroma: [f32; 4],
    mask_a: [f32; 4],
    mask_b: [f32; 4],
    mask_c: [f32; 4],
    clip_canvas: [f32; 4],
    shadow: [f32; 4],
    log_cam: [f32; 4],
    grain: [f32; 4],
    grain_seed: [f32; 4],
}

#[derive(Clone)]
pub enum LayerSource {
    Yuv(YuvFrame),
    Rgba(RgbaBitmap),
    Solid([f32; 4]),
}

#[derive(Clone)]
pub struct SceneLayer {
    pub source: LayerSource,
    /// Placement rect `(x, y, w, h)` in output normalized `[0..1]` space (after transform & reframe).
    pub rect: [f32; 4],
    /// Base fitted canvas rect in output normalized space (used to anchor ClipMask in clip canvas space).
    pub clip_canvas: [f32; 4],
    pub opacity: f32,
    pub wipe_x: Option<f32>,
    pub source_color: SourceColor,
    /// True when an Apple Log clip uses a `.cube` look targeting Log (`grade.keeps_log()`).
    pub keeps_log: bool,
    pub rotation_deg: i32,
    pub is_bt2020: bool,
    pub log_camera: [f32; 4],
    pub lut_rgba: Option<Arc<Vec<u8>>>,
    pub chroma_key: Option<ChromaKey>,
    pub mask: Option<ClipMask>,
    pub drop_shadow: Option<TextShadow>,
    pub grain: Option<FilmGrain>,
    pub blend_mode: BlendMode,
    pub time_sec: f64,
    /// True if layer is 100% opaque and covers the entire output canvas (for occlusion culling).
    pub occludes_output: bool,
}

impl SceneLayer {
    pub fn simple_solid(rgba: [f32; 4], rect: [f32; 4], opacity: f32) -> Self {
        Self {
            source: LayerSource::Solid(rgba),
            rect,
            clip_canvas: rect,
            opacity,
            wipe_x: None,
            source_color: SourceColor::Standard,
            keeps_log: false,
            rotation_deg: 0,
            is_bt2020: false,
            log_camera: [0.0; 4],
            lut_rgba: None,
            chroma_key: None,
            mask: None,
            drop_shadow: None,
            grain: None,
            blend_mode: BlendMode::Normal,
            time_sec: 0.0,
            occludes_output: opacity >= 0.999 && rgba[3] >= 0.999 && rect == [0.0, 0.0, 1.0, 1.0],
        }
    }
}

/// Aspect-crop reframing window when exporting a sequence to a different aspect ratio
/// (e.g., 16:9 sequence exported as 9:16 Vertical with `reframe = (0.5, 0.5)`).
#[derive(Clone, Copy, Debug)]
pub struct ReframeWindow {
    /// Width & height of the sequence canvas mapped into output space (each >= 1.0).
    pub scale_x: f32,
    pub scale_y: f32,
    /// Top-left offset of the sequence canvas inside output space (<= 0.0).
    pub offset_x: f32,
    pub offset_y: f32,
}

impl ReframeWindow {
    pub const IDENTITY: Self = Self {
        scale_x: 1.0,
        scale_y: 1.0,
        offset_x: 0.0,
        offset_y: 0.0,
    };

    /// Computes cover-crop window mapping `(seq_w, seq_h)` onto `(out_w, out_h)` centered at `reframe` in `0..=1`.
    pub fn compute(seq_w: f64, seq_h: f64, out_w: f64, out_h: f64, reframe: (f64, f64)) -> Self {
        let seq_ar = seq_w / seq_h.max(1.0);
        let out_ar = out_w / out_h.max(1.0);
        if (seq_ar - out_ar).abs() < 1e-3 {
            return Self::IDENTITY;
        }
        let (sx, sy) = if seq_ar > out_ar {
            // Sequence is wider than output -> horizontal crop
            ((seq_ar / out_ar) as f32, 1.0)
        } else {
            // Sequence is taller than output -> vertical crop
            (1.0, (out_ar / seq_ar) as f32)
        };
        let rx = reframe.0.clamp(0.0, 1.0) as f32;
        let ry = reframe.1.clamp(0.0, 1.0) as f32;
        let ox = -(sx - 1.0) * rx;
        let oy = -(sy - 1.0) * ry;
        Self {
            scale_x: sx,
            scale_y: sy,
            offset_x: ox,
            offset_y: oy,
        }
    }

    pub fn map_rect(&self, r: [f32; 4]) -> [f32; 4] {
        [
            r[0] * self.scale_x + self.offset_x,
            r[1] * self.scale_y + self.offset_y,
            r[2] * self.scale_x,
            r[3] * self.scale_y,
        ]
    }
}

struct CachedTarget {
    width: u32,
    height: u32,
    padded_bpr: u32,
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    backdrop_tex: wgpu::Texture,
    backdrop_view: wgpu::TextureView,
    staging: wgpu::Buffer,
}

/// Standalone multi-layer GPU scene renderer built on `wgpu` DX12 + `layer.wgsl`.
pub struct SceneRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    dummy_r8_view: wgpu::TextureView,
    dummy_rg8_view: wgpu::TextureView,
    dummy_rgba_view: wgpu::TextureView,
    lut_tex: wgpu::Texture,
    lut_view: wgpu::TextureView,
    last_lut_ptr: usize,
    target: Option<CachedTarget>,
}

impl SceneRenderer {
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12 | wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| "no DX12/Vulkan GPU adapter found".to_string())?;

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("editmw_scene_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| format!("request_device failed: {e}"))?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("layer_effects_wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("layer.wgsl").into()),
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("layer_lin_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("layer_bgl"),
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
                tex2d_entry(2),
                tex2d_entry(3),
                tex2d_entry(4),
                tex2d_entry(5),
                tex2d_entry(6),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                tex2d_entry(8),
            ],
        });

        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("layer_pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("layer_pipeline"),
            layout: Some(&pl),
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
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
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

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layer_uniform_buf"),
            size: std::mem::size_of::<LayerUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let dummy_r8 = make_2d_tex(&device, 2, 2, wgpu::TextureFormat::R8Unorm, "dummy_r8");
        let dummy_rg8 = make_2d_tex(&device, 2, 2, wgpu::TextureFormat::Rg8Unorm, "dummy_rg8");
        let dummy_rgba = make_2d_tex(&device, 2, 2, wgpu::TextureFormat::Rgba8Unorm, "dummy_rgba");

        let lut_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("layer_lut_3d"),
            size: wgpu::Extent3d {
                width: LUT_DIM,
                height: LUT_DIM,
                depth_or_array_layers: LUT_DIM,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let lut_view = lut_tex.create_view(&wgpu::TextureViewDescriptor::default());
        upload_3d_lut(&queue, &lut_tex, identity_lut());

        Ok(Self {
            device,
            queue,
            pipeline,
            bgl,
            sampler,
            uniform_buf,
            dummy_r8_view: dummy_r8.create_view(&wgpu::TextureViewDescriptor::default()),
            dummy_rg8_view: dummy_rg8.create_view(&wgpu::TextureViewDescriptor::default()),
            dummy_rgba_view: dummy_rgba.create_view(&wgpu::TextureViewDescriptor::default()),
            lut_tex,
            lut_view,
            last_lut_ptr: identity_lut().as_ptr() as usize,
            target: None,
        })
    }

    fn ensure_target(&mut self, width: u32, height: u32) {
        let needs = match &self.target {
            Some(t) => t.width != width || t.height != height,
            None => true,
        };
        if !needs {
            return;
        }
        let padded_bpr = ((width * 4 + 255) / 256) * 256;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene_rt"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let backdrop_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene_backdrop"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let backdrop_view = backdrop_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene_staging"),
            size: (padded_bpr * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.target = Some(CachedTarget {
            width,
            height,
            padded_bpr,
            tex,
            view,
            backdrop_tex,
            backdrop_view,
            staging,
        });
    }

    /// Renders `layers` (bottom-to-top) into tight RGBA8 bytes (`width * height * 4`).
    pub fn render_rgba(
        &mut self,
        width: u32,
        height: u32,
        bg_rgba: [f64; 4],
        layers: &[SceneLayer],
    ) -> Result<Vec<u8>, String> {
        let w = width.clamp(16, 3840) & !1;
        let h = height.clamp(16, 2160) & !1;
        self.ensure_target(w, h);

        // Opaque occlusion culling (from top to bottom, matching TimelineCompositor.swift)
        let mut start_at = 0usize;
        for (i, l) in layers.iter().enumerate().rev() {
            if l.occludes_output {
                start_at = i;
                break;
            }
        }
        let visible = &layers[start_at..];

        // Clear pass
        {
            let target = self.target.as_ref().unwrap();
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scene_clear"),
            });
            {
                let _rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("scene_clear_rp"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target.view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: bg_rgba[0],
                                g: bg_rgba[1],
                                b: bg_rgba[2],
                                a: bg_rgba[3],
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    occlusion_query_set: None,
                    timestamp_writes: None,
                });
            }
            self.queue.submit(Some(enc.finish()));
        }

        // Draw each layer bottom-to-top (with optional shadow sub-pass immediately beneath)
        for layer in visible {
            if layer.opacity <= 0.001 {
                continue;
            }
            self.draw_single_layer(w, h, layer);
        }

        // Read back RGBA8 frame
        let target = self.target.as_ref().unwrap();
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("scene_readback"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &target.staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(target.padded_bpr),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));

        let slice = target.staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("staging map failed: {e:?}"))?;

        let mapped = slice.get_mapped_range();
        let row_bytes = (w * 4) as usize;
        let bpr = target.padded_bpr as usize;
        let mut out = vec![0u8; row_bytes * h as usize];
        for y in 0..h as usize {
            let src_off = y * bpr;
            let dst_off = y * row_bytes;
            out[dst_off..dst_off + row_bytes].copy_from_slice(&mapped[src_off..src_off + row_bytes]);
        }
        drop(mapped);
        target.staging.unmap();
        Ok(out)
    }

    /// Renders `layers` into the fast preview IPC packet `[width_u32_le, height_u32_le, RGBA8...]`.
    pub fn render_packet(
        &mut self,
        width: u32,
        height: u32,
        bg_rgba: [f64; 4],
        layers: &[SceneLayer],
    ) -> Result<Vec<u8>, String> {
        let w = width.clamp(16, 3840) & !1;
        let h = height.clamp(16, 2160) & !1;
        let rgba = self.render_rgba(w, h, bg_rgba, layers)?;
        let mut pkt = Vec::with_capacity(8 + rgba.len());
        pkt.extend_from_slice(&w.to_le_bytes());
        pkt.extend_from_slice(&h.to_le_bytes());
        pkt.extend_from_slice(&rgba);
        Ok(pkt)
    }

    fn draw_single_layer(&mut self, out_w: u32, out_h: u32, layer: &SceneLayer) {
        // Upload LUT if changed
        let lut_slice: &[u8] = match &layer.lut_rgba {
            Some(arc) if arc.len() == (LUT_DIM * LUT_DIM * LUT_DIM * 4) as usize => arc.as_slice(),
            _ => identity_lut(),
        };
        let lut_ptr = lut_slice.as_ptr() as usize;
        if lut_ptr != self.last_lut_ptr {
            upload_3d_lut(&self.queue, &self.lut_tex, lut_slice);
            self.last_lut_ptr = lut_ptr;
        }

        // Upload source textures for this layer
        let mut owned_tex: Vec<wgpu::Texture> = Vec::new();
        let mut owned_views: Vec<wgpu::TextureView> = Vec::new();
        let (mode, pix_kind, full_range, solid_color) = match &layer.source {
            LayerSource::Solid(rgba) => (3.0f32, 0.0f32, 1.0f32, *rgba),
            LayerSource::Rgba(bmp) => {
                let t = make_2d_tex(
                    &self.device,
                    bmp.width.max(1),
                    bmp.height.max(1),
                    wgpu::TextureFormat::Rgba8Unorm,
                    "layer_rgba",
                );
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &t,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &bmp.data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bmp.width * 4),
                        rows_per_image: Some(bmp.height),
                    },
                    wgpu::Extent3d {
                        width: bmp.width,
                        height: bmp.height,
                        depth_or_array_layers: 1,
                    },
                );
                owned_views.push(t.create_view(&wgpu::TextureViewDescriptor::default()));
                owned_tex.push(t);
                (2.0f32, 0.0f32, 1.0f32, [0.0; 4])
            }
            LayerSource::Yuv(frame) => {
                let fw = frame.width.max(2) & !1;
                let fh = frame.height.max(2) & !1;
                if frame.kind == PixelKind::Rgba {
                    let t = make_2d_tex(
                        &self.device,
                        fw,
                        fh,
                        wgpu::TextureFormat::Rgba8Unorm,
                        "ly_rgba",
                    );
                    upload_plane(&self.queue, &t, &frame.data[..(fw * fh * 4) as usize], fw, fh, 4);
                    owned_views.push(t.create_view(&wgpu::TextureViewDescriptor::default()));
                    owned_tex.push(t);
                    (2.0f32, 0.0f32, 1.0f32, [0.0; 4])
                } else {
                    let cw = (fw / 2).max(1);
                    let ch = (fh / 2).max(1);
                    let y_size = (fw * fh) as usize;
                    let ty = make_2d_tex(&self.device, fw, fh, wgpu::TextureFormat::R8Unorm, "ly");
                    upload_plane(&self.queue, &ty, &frame.data[..y_size], fw, fh, 1);
                    owned_views.push(ty.create_view(&wgpu::TextureViewDescriptor::default()));
                    owned_tex.push(ty);

                    match frame.kind {
                        PixelKind::I420 => {
                            let uv_size = (cw * ch) as usize;
                            let tu = make_2d_tex(&self.device, cw, ch, wgpu::TextureFormat::R8Unorm, "lu");
                            let tv = make_2d_tex(&self.device, cw, ch, wgpu::TextureFormat::R8Unorm, "lv");
                            upload_plane(&self.queue, &tu, &frame.data[y_size..y_size + uv_size], cw, ch, 1);
                            upload_plane(&self.queue, &tv, &frame.data[y_size + uv_size..y_size + uv_size * 2], cw, ch, 1);
                            owned_views.push(tu.create_view(&wgpu::TextureViewDescriptor::default()));
                            owned_views.push(tv.create_view(&wgpu::TextureViewDescriptor::default()));
                            owned_tex.push(tu);
                            owned_tex.push(tv);
                            (1.0f32, 0.0f32, if frame.full_range { 1.0 } else { 0.0 }, [0.0; 4])
                        }
                        PixelKind::Nv12 => {
                            let uv_size = (cw * ch * 2) as usize;
                            let tuv = make_2d_tex(&self.device, cw, ch, wgpu::TextureFormat::Rg8Unorm, "luv");
                            upload_plane(&self.queue, &tuv, &frame.data[y_size..y_size + uv_size], cw, ch, 2);
                            owned_views.push(tuv.create_view(&wgpu::TextureViewDescriptor::default()));
                            owned_tex.push(tuv);
                            (1.0f32, 1.0f32, if frame.full_range { 1.0 } else { 0.0 }, [0.0; 4])
                        }
                        PixelKind::Rgba => unreachable!(),
                    }
                }
            }
        };

        let (vy, vu, vv, vuv, vrgba) = match &layer.source {
            LayerSource::Solid(_) => (
                &self.dummy_r8_view,
                &self.dummy_r8_view,
                &self.dummy_r8_view,
                &self.dummy_rg8_view,
                &self.dummy_rgba_view,
            ),
            LayerSource::Rgba(_) => (
                &self.dummy_r8_view,
                &self.dummy_r8_view,
                &self.dummy_r8_view,
                &self.dummy_rg8_view,
                &owned_views[0],
            ),
            LayerSource::Yuv(frame) => match frame.kind {
                PixelKind::I420 => (
                    &owned_views[0],
                    &owned_views[1],
                    &owned_views[2],
                    &self.dummy_rg8_view,
                    &self.dummy_rgba_view,
                ),
                PixelKind::Nv12 => (
                    &owned_views[0],
                    &self.dummy_r8_view,
                    &self.dummy_r8_view,
                    &owned_views[1],
                    &self.dummy_rgba_view,
                ),
                PixelKind::Rgba => (
                    &self.dummy_r8_view,
                    &self.dummy_r8_view,
                    &self.dummy_r8_view,
                    &self.dummy_rg8_view,
                    &owned_views[0],
                ),
            },
        };

        let target = self.target.as_ref().unwrap();
        if layer.blend_mode != BlendMode::Normal {
            let mut copy_enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scene_copy_backdrop"),
            });
            copy_enc.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &target.tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &target.backdrop_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: out_w,
                    height: out_h,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.submit(Some(copy_enc.finish()));
        }

        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer_bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(vy),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(vu),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(vv),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(vuv),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(vrgba),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&self.lut_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&target.backdrop_view),
                },
            ],
        });

        let rot_steps = match layer.rotation_deg.rem_euclid(360) {
            90 => 1.0,
            180 => 2.0,
            270 => 3.0,
            _ => 0.0,
        };
        let chroma = match layer.chroma_key.filter(|k| k.on) {
            Some(k) => [
                1.0,
                if k.blue { 1.0 } else { 0.0 },
                k.threshold as f32,
                k.feather as f32,
            ],
            None => [0.0; 4],
        };
        let (mask_a, mask_b, mask_c) = match layer.mask.filter(|m| m.on) {
            Some(m) => (
                [1.0, m.x as f32, m.y as f32, m.width as f32],
                [
                    m.height as f32,
                    (m.rotation * std::f64::consts::PI / 180.0) as f32,
                    m.corners as f32,
                    (m.feather * out_h as f64 / 1080.0) as f32,
                ],
                [
                    if m.keep_outside { 1.0 } else { 0.0 },
                    layer.wipe_x.unwrap_or(2.0),
                    out_w as f32,
                    out_h as f32,
                ],
            ),
            None => (
                [0.0; 4],
                [0.0; 4],
                [0.0, layer.wipe_x.unwrap_or(2.0), out_w as f32, out_h as f32],
            ),
        };

        let source_color_id = if layer.keeps_log && layer.source_color.is_log() {
            5.0
        } else {
            match layer.source_color {
                SourceColor::Standard => 0.0,
                SourceColor::Hlg => 1.0,
                SourceColor::Pq => 2.0,
                SourceColor::AppleLog => 3.0,
                SourceColor::AppleLog2 => 4.0,
            }
        };
        let mut log_cam = layer.log_camera;
        log_cam[3] = layer.blend_mode.shader_code() as f32;
        let grain = match layer.grain.filter(|g| g.on && g.amount > 0.0) {
            Some(g) => [
                g.amount as f32,
                g.size as f32,
                g.roughness as f32,
                g.colour() as f32,
            ],
            None => [0.0; 4],
        };
        let frame_seed = (layer.time_sec.max(0.0) * 60.0).floor() as f32;
        let base_uniforms = LayerUniforms {
            rect: layer.rect,
            flags: [mode, pix_kind, full_range, layer.opacity],
            color_rot: [
                source_color_id,
                rot_steps,
                if layer.is_bt2020 { 1.0 } else { 0.0 },
                if layer.lut_rgba.is_some() { 1.0 } else { 0.0 },
            ],
            solid_color,
            chroma,
            mask_a,
            mask_b,
            mask_c,
            clip_canvas: layer.clip_canvas,
            shadow: [0.0; 4],
            log_cam,
            grain,
            grain_seed: [frame_seed, 0.0, 0.0, 0.0],
        };

        // Optional Drop Shadow pass immediately beneath the layer
        if let Some(sh) = layer.drop_shadow.filter(|s| s.on && s.opacity > 0.001) {
            let scale = out_h as f64 / 1080.0;
            let (ox_up, oy_up) = sh.offset(scale);
            let mut sh_u = base_uniforms;
            sh_u.log_cam[3] = 0.0; // shadow pass always composites Normal
            sh_u.grain = [0.0; 4];
            sh_u.solid_color = [
                sh.color.r as f32,
                sh.color.g as f32,
                sh.color.b as f32,
                sh.opacity as f32,
            ];
            sh_u.shadow = [
                1.0,
                (ox_up / out_w.max(1) as f64) as f32,
                (-oy_up / out_h.max(1) as f64) as f32,
                (sh.blur * scale * 0.5) as f32,
            ];
            self.queue
                .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&sh_u));
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("layer_shadow_draw"),
            });
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("layer_shadow_rp"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target.view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    occlusion_query_set: None,
                    timestamp_writes: None,
                });
                rp.set_pipeline(&self.pipeline);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
            self.queue.submit(Some(enc.finish()));
        }

        // Main layer pass
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&base_uniforms));
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("layer_main_draw"),
        });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("layer_main_rp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            rp.set_pipeline(&self.pipeline);
            rp.set_bind_group(0, &bg, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit(Some(enc.finish()));

        // Keep owned textures alive until submit finishes
        drop(owned_views);
        drop(owned_tex);
    }
}

/// Resolves every active visual layer of `project` at timeline time `t` (with transitions,
/// speed ramps, zoom/axis moves, LUT grading, Hue/Sat, Levels, ChromaKey, Mask, DropShadow,
/// Text clips, Captions, and optional export aspect-crop `reframe`).
pub fn resolve_project_scene(
    project: &Project,
    media: &MediaStore,
    decoders: &mut HashMap<Uuid, VideoDecoder>,
    t: f64,
    out_w: u32,
    out_h: u32,
    reframe: ReframeWindow,
    prefer_scrub_cache: bool,
    caption_layers: &[CaptionLayer],
) -> Vec<SceneLayer> {
    /// Only layer selection looks just inside an incoming cut (`2b3278e`); source frames are read
    /// at the exact unshifted timestamp `t` so fractional frame-rate cuts never produce black frames.
    const CUT_TOLERANCE: f64 = 1e-4;
    let cut_t = t + CUT_TOLERANCE;

    let mut layers = Vec::new();
    let seq_w = project.width.max(2) as f64;
    let seq_h = project.height.max(2) as f64;

    for track in &project.video_tracks {
        if track.hidden {
            continue;
        }
        // Collect all clips on this track whose transition-expanded range covers `cut_t`.
        // During a Dissolve / Wipe, BOTH the outgoing and incoming clips can be active simultaneously!
        let mut track_clips: Vec<&Clip> = project
            .clips
            .iter()
            .filter(|c| c.track_id == track.id && c.kind != ClipKind::Audio)
            .collect();
        track_clips.sort_by(|a, b| a.start.total_cmp(&b.start));

        for clip in track_clips {
            let plan = project.transition_plan(clip);
            let active_start = clip.start - plan.lead_in;
            let active_end = clip.end() + plan.tail_out;
            if cut_t < active_start || cut_t >= active_end {
                continue;
            }

            // Compute opacity from clip fade curves + transition reveal/conceal + ClipBlend opacity
            let ft = cut_t.clamp(clip.start, clip.end());
            let mut opacity = clip.fade_gain(ft);
            let mut wipe_x: Option<f32> = None;

            if let Some(rev) = plan.reveal {
                if rev.kind == TransitionKind::Wipe {
                    if cut_t < rev.end {
                        let p = rev.progress(cut_t);
                        wipe_x = Some((p * p * (3.0 - 2.0 * p)) as f32);
                    }
                } else if rev.kind == TransitionKind::DipToBlack {
                    let p = rev.progress(cut_t);
                    opacity *= p;
                } else {
                    opacity *= rev.progress(cut_t);
                }
            }
            if let Some(con) = plan.conceal {
                let p = con.progress(cut_t);
                if con.kind == TransitionKind::DipToBlack {
                    opacity *= 1.0 - p;
                } else if con.kind != TransitionKind::Wipe {
                    opacity *= 1.0 - p;
                }
            }
            let is_effects_clip =
                matches!(clip.kind, ClipKind::Video | ClipKind::Image | ClipKind::Solid);
            let active_blend = if is_effects_clip {
                clip.blend.filter(|b| b.on && !b.is_neutral())
            } else {
                None
            };
            if let Some(b) = active_blend {
                opacity *= (b.opacity / 100.0).clamp(0.0, 1.0);
            }
            let opacity = opacity.clamp(0.0, 1.0) as f32;
            if opacity <= 0.001 {
                continue;
            }
            let blend_mode = active_blend.map(|b| b.mode).unwrap_or(BlendMode::Normal);
            let grain = if is_effects_clip {
                clip.grain.filter(|g| g.on && g.amount > 0.0)
            } else {
                None
            };
            let mask = if is_effects_clip {
                clip.mask.filter(|m| m.on)
            } else {
                None
            };
            let chroma_key = if is_effects_clip {
                clip.green_screen.filter(|k| k.on)
            } else {
                None
            };
            let drop_shadow = if is_effects_clip {
                mask.and_then(|m| m.drop_shadow())
                    .or_else(|| clip.drop_shadow.filter(|s| s.on))
            } else {
                None
            };

            let (source, base_rect, source_color, rotation_deg, is_bt2020, fills_canvas, has_alpha) =
                match clip.kind {
                    ClipKind::Solid => (
                        LayerSource::Solid([
                            clip.color.r as f32,
                            clip.color.g as f32,
                            clip.color.b as f32,
                            clip.color.a as f32,
                        ]),
                        [0.0, 0.0, 1.0, 1.0],
                        SourceColor::Standard,
                        0,
                        false,
                        clip.color.a >= 0.999,
                        clip.color.a < 0.999,
                    ),
                    ClipKind::Text => {
                        let Some(bmp) = render_text_clip(&clip.text, out_w, out_h) else {
                            continue;
                        };
                        layers.push(SceneLayer {
                            source: LayerSource::Rgba(bmp),
                            rect: reframe.map_rect([0.0, 0.0, 1.0, 1.0]),
                            clip_canvas: reframe.map_rect([0.0, 0.0, 1.0, 1.0]),
                            opacity,
                            wipe_x,
                            source_color: SourceColor::Standard,
                            keeps_log: false,
                            rotation_deg: 0,
                            is_bt2020: false,
                            log_camera: [0.0; 4],
                            lut_rgba: None,
                            chroma_key: None,
                            mask: None,
                            drop_shadow: None,
                            grain: None,
                            blend_mode: BlendMode::Normal,
                            time_sec: t,
                            occludes_output: false,
                        });
                        continue;
                    }
                    ClipKind::Image => {
                        let Some(aid) = clip.asset_id else { continue };
                        let Some(rt) = media.get(aid) else { continue };
                        let Some(frame) = rt.still_frame else { continue };
                        let fit = LayerPlacement::fit_aspect(
                            rt.probed.width as f64,
                            rt.probed.height as f64,
                            seq_w,
                            seq_h,
                        );
                        let alpha = rt.probed.has_alpha || frame.kind == PixelKind::Rgba;
                        let fills = !alpha && fit == [0.0, 0.0, 1.0, 1.0];
                        (
                            LayerSource::Yuv(frame),
                            fit,
                            rt.probed.source_color,
                            rt.probed.rotation_deg,
                            rt.probed.is_bt2020,
                            fills,
                            alpha,
                        )
                    }
                    ClipKind::Video => {
                        let Some(aid) = clip.asset_id else { continue };
                        let Some(rt) = media.get(aid) else { continue };
                        let src_t = if clip.is_freeze() {
                            clip.source_start
                        } else {
                            let s = clip.source_time(t);
                            if clip.plays_backwards() {
                                mirrored_source_time(rt.asset.duration, s, rt.asset.fps)
                            } else {
                                s.clamp(0.0, (rt.asset.duration - 1e-4).max(0.0))
                            }
                        };
                        let frame = if prefer_scrub_cache && !rt.probed.has_alpha {
                            rt.scrub_cache
                                .as_ref()
                                .and_then(|c| c.frame_at(src_t))
                                .or_else(|| decode_frame(decoders, aid, rt.asset.effective_path(), src_t))
                        } else {
                            decode_frame(decoders, aid, rt.asset.effective_path(), src_t)
                                .or_else(|| rt.scrub_cache.as_ref().and_then(|c| c.frame_at(src_t)))
                        };
                        let Some(frame) = frame else { continue };
                        let fit = LayerPlacement::fit_aspect(
                            rt.probed.width as f64,
                            rt.probed.height as f64,
                            seq_w,
                            seq_h,
                        );
                        let alpha = rt.probed.has_alpha || frame.kind == PixelKind::Rgba;
                        let fills = !alpha && fit == [0.0, 0.0, 1.0, 1.0];
                        (
                            LayerSource::Yuv(frame),
                            fit,
                            rt.probed.source_color,
                            rt.probed.rotation_deg,
                            rt.probed.is_bt2020,
                            fills,
                            alpha,
                        )
                    }
                    ClipKind::Audio => continue,
                };

            let mut rect = base_rect;
            let mut clip_canvas = [0.0f32, 0.0, 1.0, 1.0];
            let mut transform_covers = true;
            if let Some(tr) = clip.transform {
                let u = (t - clip.start).clamp(0.0, clip.duration);
                if let Some(eff) = tr.at(u) {
                    apply_transform_to_rect(&mut rect, eff.x as f32, eff.y as f32, eff.scale as f32);
                    apply_transform_to_rect(
                        &mut clip_canvas,
                        eff.x as f32,
                        eff.y as f32,
                        eff.scale as f32,
                    );
                    let margin = (eff.scale - 1.0) * 0.5;
                    transform_covers =
                        eff.scale >= 0.999 && eff.x.abs() <= margin + 1e-3 && eff.y.abs() <= margin + 1e-3;
                }
            }

            let out_rect = reframe.map_rect(rect);
            let out_clip_canvas = reframe.map_rect(clip_canvas);

            let is_log = source_color.is_log();
            let keeps_log = is_log && clip.grade.as_ref().is_some_and(|g| g.keeps_log());
            let log_camera = if is_log && !keeps_log {
                if let Some(g) = clip.grade.as_ref().filter(|g| !g.off) {
                    [g.exposure as f32, g.temperature as f32, g.highlights_level as f32, 0.0]
                } else {
                    [0.0; 4]
                }
            } else {
                [0.0; 4]
            };

            let lut_rgba = if matches!(clip.kind, ClipKind::Video | ClipKind::Image) {
                bake_combined_lut(
                    clip.grade.as_ref(),
                    clip.hue_saturation.as_ref(),
                    clip.levels.as_ref(),
                    is_log && !keeps_log,
                )
            } else {
                None
            };

            let occludes_output = fills_canvas
                && !has_alpha
                && blend_mode == BlendMode::Normal
                && transform_covers
                && opacity >= 0.999
                && mask.is_none()
                && chroma_key.is_none()
                && drop_shadow.is_none()
                && wipe_x.is_none();

            layers.push(SceneLayer {
                source,
                rect: out_rect,
                clip_canvas: out_clip_canvas,
                opacity,
                wipe_x,
                source_color,
                keeps_log,
                rotation_deg,
                is_bt2020,
                log_camera,
                lut_rgba,
                chroma_key,
                mask,
                drop_shadow,
                grain,
                blend_mode,
                time_sec: t,
                occludes_output,
            });
        }
    }

    // Dynamic Captions rendered in the output frame (after aspect reframe, matching CaptionRenderer.swift)
    for cap in caption_layers {
        if cut_t >= cap.start && cut_t < cap.end {
            if let Some(bmp) =
                render_caption_bitmap(&cap.words, cap.lit, cap.shown, &cap.style, out_w, out_h)
            {
                layers.push(SceneLayer {
                    source: LayerSource::Rgba(bmp),
                    rect: [0.0, 0.0, 1.0, 1.0],
                    clip_canvas: [0.0, 0.0, 1.0, 1.0],
                    opacity: 1.0,
                    wipe_x: None,
                    source_color: SourceColor::Standard,
                    keeps_log: false,
                    rotation_deg: 0,
                    is_bt2020: false,
                    log_camera: [0.0; 4],
                    lut_rgba: None,
                    chroma_key: None,
                    mask: None,
                    drop_shadow: None,
                    grain: None,
                    blend_mode: BlendMode::Normal,
                    time_sec: t,
                    occludes_output: false,
                });
            }
        }
    }

    layers
}

fn apply_transform_to_rect(rect: &mut [f32; 4], tx: f32, ty: f32, scale: f32) {
    let cx = rect[0] + rect[2] * 0.5 + tx;
    let cy = rect[1] + rect[3] * 0.5 + ty;
    let nw = rect[2] * scale;
    let nh = rect[3] * scale;
    *rect = [cx - nw * 0.5, cy - nh * 0.5, nw, nh];
}

fn decode_frame(
    decoders: &mut HashMap<Uuid, VideoDecoder>,
    asset_id: Uuid,
    path: &str,
    src_t: f64,
) -> Option<YuvFrame> {
    if !decoders.contains_key(&asset_id) {
        let dec = VideoDecoder::open(path, true).ok()?;
        decoders.insert(asset_id, dec);
    }
    if let Some(frame) = decoders
        .get_mut(&asset_id)
        .and_then(|d| d.decode_at(src_t).ok().flatten())
    {
        return Some(frame);
    }
    // Recovery fallback (`f4c78d0`): if a decoder stalls or errors mid-stream, reopen a fresh
    // software decoder instance so exports and long timelines carry on instead of failing.
    decoders.remove(&asset_id);
    let mut fresh = VideoDecoder::open(path, false).ok()?;
    let frame = fresh.decode_at(src_t).ok().flatten();
    decoders.insert(asset_id, fresh);
    frame
}

fn tex2d_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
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

fn make_2d_tex(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn upload_plane(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    data: &[u8],
    width: u32,
    height: u32,
    bpp: u32,
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * bpp),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn upload_3d_lut(queue: &wgpu::Queue, tex: &wgpu::Texture, data: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(LUT_DIM * 4),
            rows_per_image: Some(LUT_DIM),
        },
        wgpu::Extent3d {
            width: LUT_DIM,
            height: LUT_DIM,
            depth_or_array_layers: LUT_DIM,
        },
    );
}
