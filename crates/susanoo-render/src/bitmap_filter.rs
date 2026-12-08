//! RPG Maker XP's whole-bitmap filters: `Bitmap#hue_change` and `Bitmap#blur`,
//! as mkxp-z's `shader/hue.frag` and `shader/blur.frag` do them.
//!
//! Both rewrite the bitmap from its own pixels, so a render pass cannot write
//! it directly — it could not read the attachment. Each pass is therefore drawn
//! into a scratch texture of the same size (no blending: the shader's colour
//! replaces what is there) and copied back over the bitmap. The shader samples
//! with `textureLoad` at integer pixels, i.e. nearest at the pixel centre, and
//! clamps the coordinates to the edge, which is the clamp-to-edge the engine's
//! own sampler does.
//!
//! `Bitmap#blur` is two such passes: horizontal, then vertical reading what the
//! horizontal one left. Each averages the pixel and its two neighbours in that
//! direction, all four channels.
//!
//! [`Texture`]: crate::renderer::Texture

use crate::gpu::Gpu;
use crate::renderer::Texture;

/// The uniform block of `shaders/bitmap_filter.wgsl`; keep the two in step.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    /// The hue turn as a fraction of a full turn, 0..=1.
    hue_adjust: f32,
    _pad: [f32; 3],
}

/// A scratch texture one pass is drawn into and read back from.
struct Scratch {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

/// Runs `Bitmap#hue_change` and `Bitmap#blur` on a bitmap in place.
///
/// One pipeline per pass: every [`Texture`] is `Rgba8Unorm`, so the target
/// format never varies, and the passes never blend. The two scratch textures
/// are kept between calls and only made again when a larger one is needed.
pub struct BitmapFilter {
    hue: wgpu::RenderPipeline,
    blur_horizontal: wgpu::RenderPipeline,
    blur_vertical: wgpu::RenderPipeline,
    /// The bitmap being filtered.
    texture_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    /// The blur needs two: the horizontal pass lands in the first and the
    /// vertical one reads it and lands in the second.
    scratch: [Option<Scratch>; 2],
}

/// The vertices of the full-screen triangle; it is generated from
/// `vertex_index`, so there is nothing to upload.
const VERTICES: u32 = 3;

impl BitmapFilter {
    /// A filter on `gpu`, with its uniform block, layouts and pipelines ready.
    pub fn new(gpu: &Gpu) -> Self {
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("susanoo bitmap filter uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("susanoo bitmap filter uniforms"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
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
                    label: Some("susanoo bitmap filter textures"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            // Loaded by texel, never sampled, so no sampler is
                            // bound and filterability does not matter.
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                });
        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("susanoo bitmap filter"),
                bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
                immediate_size: 0,
            });
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("susanoo bitmap filter"),
                source: wgpu::ShaderSource::Wgsl(
                    include_str!("../shaders/bitmap_filter.wgsl").into(),
                ),
            });
        // One module, three fragment entry points: the passes differ only in
        // which neighbours they read.
        let pipeline =
            |entry_point: &str| build_pipeline(gpu, &pipeline_layout, &shader, entry_point);
        let hue = pipeline("fs_hue");
        let blur_horizontal = pipeline("fs_blur_horizontal");
        let blur_vertical = pipeline("fs_blur_vertical");
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo bitmap filter uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            hue,
            blur_horizontal,
            blur_vertical,
            texture_layout,
            uniform,
            bind,
            scratch: [None, None],
        }
    }

    /// Bitmap#hue_change: `adjust` is the hue turn as a fraction of a full turn (0..1).
    ///
    /// The bitmap is turned in place: its alpha is untouched and a grey, having
    /// no hue to turn, comes back as it was.
    pub fn hue(&mut self, gpu: &Gpu, texture: &Texture, adjust: f32) {
        if texture.width == 0 || texture.height == 0 {
            return;
        }
        let size = (texture.width, texture.height);
        self.ensure_scratch(gpu, 0, size.0, size.1);
        let scratch = self.scratch[0]
            .as_ref()
            .expect("the scratch was just made to fit");
        gpu.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[Uniforms {
                hue_adjust: adjust,
                _pad: [0.0; 3],
            }]),
        );
        let source = self.textures(gpu, &texture.view);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("susanoo bitmap filter hue"),
            });
        draw_pass(
            &mut encoder,
            "susanoo bitmap filter hue",
            &self.hue,
            &self.bind,
            &source,
            &scratch.view,
            size,
        );
        copy_back(&mut encoder, &scratch.texture, texture, size);
        gpu.queue.submit(Some(encoder.finish()));
    }

    /// Bitmap#blur: one horizontal and one vertical 3-tap box pass.
    ///
    /// The bitmap is blurred in place; neighbours past the edge repeat the edge
    /// pixel, so a bitmap does not darken at its border.
    pub fn blur(&mut self, gpu: &Gpu, texture: &Texture) {
        if texture.width == 0 || texture.height == 0 {
            return;
        }
        let size = (texture.width, texture.height);
        self.ensure_scratch(gpu, 0, size.0, size.1);
        self.ensure_scratch(gpu, 1, size.0, size.1);
        let [first, second] = &self.scratch;
        let first = first
            .as_ref()
            .expect("the first scratch was just made to fit");
        let second = second
            .as_ref()
            .expect("the second scratch was just made to fit");
        // The horizontal pass reads the bitmap and lands in the first scratch;
        // the vertical one reads that and lands in the second.
        let horizontal = self.textures(gpu, &texture.view);
        let vertical = self.textures(gpu, &first.view);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("susanoo bitmap filter blur"),
            });
        draw_pass(
            &mut encoder,
            "susanoo bitmap filter blur horizontal",
            &self.blur_horizontal,
            &self.bind,
            &horizontal,
            &first.view,
            size,
        );
        draw_pass(
            &mut encoder,
            "susanoo bitmap filter blur vertical",
            &self.blur_vertical,
            &self.bind,
            &vertical,
            &second.view,
            size,
        );
        copy_back(&mut encoder, &second.texture, texture, size);
        gpu.queue.submit(Some(encoder.finish()));
    }

    /// The bind group one pass reads `source` through.
    fn textures(&self, gpu: &Gpu, source: &wgpu::TextureView) -> wgpu::BindGroup {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo bitmap filter textures"),
            layout: &self.texture_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(source),
            }],
        })
    }

    /// Makes scratch `slot` big enough for a `width` x `height` bitmap.
    fn ensure_scratch(&mut self, gpu: &Gpu, slot: usize, width: u32, height: u32) {
        let fits = self.scratch[slot]
            .as_ref()
            .is_some_and(|scratch| scratch.width >= width && scratch.height >= height);
        if fits {
            return;
        }
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("susanoo bitmap filter scratch"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // Drawn into by a pass and read by the next one (only the last is
            // copied back).
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.scratch[slot] = Some(Scratch {
            texture,
            view,
            width,
            height,
        });
    }
}

/// Draws one filter pass: clears `view`, then covers it with the full-screen
/// triangle.
fn draw_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    pipeline: &wgpu::RenderPipeline,
    uniforms: &wgpu::BindGroup,
    textures: &wgpu::BindGroup,
    view: &wgpu::TextureView,
    size: (u32, u32),
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                // The triangle covers the viewport; clearing first keeps a
                // stale pixel of a larger, earlier bitmap out of the result.
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_viewport(0.0, 0.0, size.0 as f32, size.1 as f32, 0.0, 1.0);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, uniforms, &[]);
    pass.set_bind_group(1, textures, &[]);
    pass.draw(0..VERTICES, 0..1);
}

/// Copies the whole of the scratch pass back over the bitmap, in place.
fn copy_back(
    encoder: &mut wgpu::CommandEncoder,
    scratch: &wgpu::Texture,
    texture: &Texture,
    size: (u32, u32),
) {
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            texture: scratch,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyTextureInfo {
            texture: &texture.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
}

fn build_pipeline(
    gpu: &Gpu,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    entry_point: &str,
) -> wgpu::RenderPipeline {
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("susanoo bitmap filter"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                // The triangle comes from `vertex_index`, not a buffer.
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(entry_point),
                targets: &[Some(wgpu::ColorTargetState {
                    // Every texture the engine holds is 8-bit RGBA.
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    // No blending: the pass replaces the scratch, and the copy
                    // back replaces the bitmap.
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
