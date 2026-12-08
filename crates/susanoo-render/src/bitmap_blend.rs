//! RPG Maker XP's `Bitmap#blt` and `#stretch_blt`: blending one bitmap onto
//! another, as mkxp-z's `shader/bitmapBlit.frag` does it.
//!
//! This is not a blend state. The engine's blit reads the destination's own
//! pixels — how much of the source lands depends on the alpha already there —
//! and the result replaces all four of the destination's channels:
//!
//! ```text
//! co1   = src.a * opacity
//! co2   = dst.a * (1 - co1)
//! res.a = co1 + co2
//! res.rgb = (res.a == 0) ? src.rgb : (co1 * src.rgb + co2 * dst.rgb) / res.a
//! ```
//!
//! A render pass cannot read the attachment it writes to, so [`BitmapBlend`]
//! copies the destination rectangle into a scratch texture first, and the
//! shader loads that copy by position. The destination rectangle may stick out
//! past the target; only the clamped part is copied, drawn and sourced from.

use crate::gpu::Gpu;
use crate::renderer::{Filter, Texture};

/// The uniform block of `shaders/bitmap_blend.wgsl`; keep the two in step.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    /// The destination rectangle: x, y, width, height in target pixels.
    dst: [f32; 4],
    /// The source rectangle: x, y, width, height in source texels.
    src: [f32; 4],
    /// The source texture's size in texels.
    src_size: [f32; 2],
    /// The target's size in pixels.
    target_size: [f32; 2],
    /// Where the clamped copy of the destination starts in the target.
    box_origin: [f32; 2],
    /// The bitmap's opacity, 0..=1.
    opacity: f32,
    _pad: f32,
}

/// A scratch texture holding the destination rectangle this draw reads.
struct Scratch {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

/// Draws `Bitmap#blt` and `Bitmap#stretch_blt`.
///
/// One pipeline, built once: every [`Texture`] is `Rgba8Unorm`, so the target
/// format never varies. The scratch copy of the destination and its view are
/// kept between draws and only made again when a larger one is needed.
pub struct BitmapBlend {
    pipeline: wgpu::RenderPipeline,
    /// The source texture, the destination copy and the sampler.
    texture_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    scratch: Option<Scratch>,
}

/// The vertices of one quad, generated from `vertex_index`.
const VERTICES: u32 = 6;

impl BitmapBlend {
    /// A blitter on `gpu`, with its uniform block and layouts ready.
    pub fn new(gpu: &Gpu) -> Self {
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("susanoo bitmap blend uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("susanoo bitmap blend uniforms"),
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
        let texture_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("susanoo bitmap blend textures"),
                    entries: &[
                        sampled_texture(0),
                        sampled_texture(1),
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });
        let pipeline = build_pipeline(gpu, &uniform_layout, &texture_layout);
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo bitmap blend uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            texture_layout,
            uniform,
            bind,
            scratch: None,
        }
    }

    /// Blends `src_rect` (x, y, w, h in source texels) of `source` onto `dst_rect` (x, y, w, h in
    /// target pixels; negative w/h mirror) of `target`, RMXP-style, with `opacity` in 0..=1.
    /// `smooth` samples the source linearly (stretch_blt with smoothing), else nearest.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        target: &Texture,
        dst_rect: [f32; 4],
        source: &Texture,
        src_rect: [f32; 4],
        opacity: f32,
        smooth: bool,
    ) {
        // Only the part of the rectangle that lands on the target is copied and
        // drawn; a rectangle entirely outside it is nothing to do.
        let Some([left, top, width, height]) = clamped_box(dst_rect, target.width, target.height)
        else {
            return;
        };
        self.ensure_scratch(gpu, width, height);
        let scratch = self
            .scratch
            .as_ref()
            .expect("the scratch was just made to fit");
        gpu.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[Uniforms {
                dst: dst_rect,
                src: src_rect,
                src_size: [source.width as f32, source.height as f32],
                target_size: [target.width as f32, target.height as f32],
                box_origin: [left as f32, top as f32],
                opacity,
                _pad: 0.0,
            }]),
        );
        let filter = if smooth {
            Filter::Linear
        } else {
            Filter::Nearest
        };
        let textures = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo bitmap blend textures"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&scratch.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(gpu.sampler(filter)),
                },
            ],
        });

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("susanoo bitmap blend"),
            });
        // Before the pass, which will overwrite the pixels this copy reads.
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: left,
                    y: top,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &scratch.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("susanoo bitmap blend"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // The rectangle is blended onto what the bitmap already
                        // holds; everything outside it keeps its pixels.
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(
                0.0,
                0.0,
                target.width as f32,
                target.height as f32,
                0.0,
                1.0,
            );
            pass.set_scissor_rect(left, top, width, height);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_bind_group(1, &textures, &[]);
            pass.draw(0..VERTICES, 0..1);
        }
        gpu.queue.submit(Some(encoder.finish()));
    }

    /// Makes the scratch big enough for a `width` x `height` destination copy.
    fn ensure_scratch(&mut self, gpu: &Gpu, width: u32, height: u32) {
        let fits = self
            .scratch
            .as_ref()
            .is_some_and(|scratch| scratch.width >= width && scratch.height >= height);
        if fits {
            return;
        }
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("susanoo bitmap blend scratch"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // Read back by the shader, written by the copy; never drawn into.
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.scratch = Some(Scratch {
            texture,
            view,
            width,
            height,
        });
    }
}

/// The integer bounding box of `rect` (which may have a negative width or
/// height) clamped to a `width` x `height` target: x, y, width, height.
///
/// `None` when not a pixel of it lands on the target.
fn clamped_box(rect: [f32; 4], width: u32, height: u32) -> Option<[u32; 4]> {
    let [x, y, w, h] = rect;
    let left = x.min(x + w).floor().clamp(0.0, width as f32);
    let right = x.max(x + w).ceil().clamp(0.0, width as f32);
    let top = y.min(y + h).floor().clamp(0.0, height as f32);
    let bottom = y.max(y + h).ceil().clamp(0.0, height as f32);
    let (left, right) = (left as u32, right as u32);
    let (top, bottom) = (top as u32, bottom as u32);
    if left >= right || top >= bottom {
        return None;
    }
    Some([left, top, right - left, bottom - top])
}

/// The layout entry for one of the two sampled textures.
fn sampled_texture(binding: u32) -> wgpu::BindGroupLayoutEntry {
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

fn build_pipeline(
    gpu: &Gpu,
    uniform_layout: &wgpu::BindGroupLayout,
    texture_layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("susanoo bitmap blend"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/bitmap_blend.wgsl").into()),
        });
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("susanoo bitmap blend"),
            bind_group_layouts: &[Some(uniform_layout), Some(texture_layout)],
            immediate_size: 0,
        });
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("susanoo bitmap blend"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                // The quad comes from `vertex_index`, not a buffer.
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    // Every texture the engine holds is 8-bit RGBA.
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    // The shader already blended with the destination it read,
                    // so its colour replaces what is there, alpha included.
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
}
