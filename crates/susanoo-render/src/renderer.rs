//! What draws the quads: one pipeline per blend mode, one texture table.
//!
//! The engine hands over a [`QuadBatch`] and a set of textures; a
//! [`Renderer::draw`] call turns that into one render pass with a draw per
//! texture. Pipelines are built once per (target format, blend mode) and kept.

use std::collections::HashMap;

use crate::blend::BlendMode;
use crate::gpu::Gpu;
use crate::letterbox::{GLOW, Letterbox, SATURATION, ZONES};
use crate::quad::{Quad, QuadBatch, TextureId};

/// How texels are sampled. RGSS draws pixel art, so nearest is the default;
/// linear is for the engine's bitmap effects and for smooth scaling settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filter {
    /// Nearest neighbour: crisp pixels, the engine's normal choice.
    Nearest,
    /// Linear: the engine's "smooth scaling" option.
    Linear,
}

/// A texture and the bind group that samples it.
pub struct Texture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    /// Samples with the filter the texture was made with.
    bind: wgpu::BindGroup,
    /// Samples linearly, for quads that ask for it ([`TextureId::smooth`]).
    bind_linear: wgpu::BindGroup,
}

impl Texture {
    /// Uploads RGBA8 pixels (`width * height * 4` bytes).
    pub fn from_rgba(gpu: &Gpu, width: u32, height: u32, rgba: &[u8], filter: Filter) -> Self {
        assert_eq!(
            rgba.len(),
            (width * height * 4) as usize,
            "RGBA pixels must be width * height * 4 bytes"
        );
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("susanoo texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // Any texture can also be drawn into (an offscreen target, a
            // bitmap the engine paints on) and copied from.
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_with = |filter: Filter| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("susanoo texture"),
                layout: &gpu.texture_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(gpu.sampler(filter)),
                    },
                ],
            })
        };
        let bind = bind_with(filter);
        let bind_linear = bind_with(Filter::Linear);
        Self {
            texture,
            view,
            width,
            height,
            bind,
            bind_linear,
        }
    }

    /// A transparent texture of `width x height`, to draw into.
    pub fn empty(gpu: &Gpu, width: u32, height: u32) -> Self {
        let blank = vec![0; width as usize * height as usize * 4];
        Self::from_rgba(gpu, width, height, &blank, Filter::Nearest)
    }
}

/// One compiled pipeline per target format and blend mode.
type Pipelines = HashMap<(wgpu::TextureFormat, BlendMode), wgpu::RenderPipeline>;

/// What one [`Renderer::draw`] call needs: where to draw, what to draw, and how.
pub struct Draw<'a> {
    /// The texture (or surface view) the quads go into.
    pub view: &'a wgpu::TextureView,
    /// That target's format, which decides the pipeline.
    pub format: wgpu::TextureFormat,
    /// The target's size in pixels, to reach clip space.
    pub size: (u32, u32),
    /// Every texture the batch refers to.
    pub textures: &'a HashMap<TextureId, Texture>,
    /// The quads, in the order the engine added them.
    pub batch: &'a QuadBatch,
    /// What the target is cleared to first, in linear RGBA, 0..=1. `None`
    /// keeps what is already there, which is how one frame is drawn in several
    /// passes (one per blend mode, as the engine composites).
    pub clear: Option<[f64; 4]>,
    /// How the quads blend onto what is already there.
    pub blend: BlendMode,
    /// A name for GPU debug layers (`"game"`, `"ui"`).
    pub block: &'a str,
    /// Only pixels inside `x y width height` are touched (RGSS viewports);
    /// `None` draws on the whole target. Clamped to the target.
    pub scissor: Option<[u32; 4]>,
}

/// What one [`Renderer::draw_backdrop`] call needs.
///
/// The backdrop is the letterbox/pillarbox fill: a soft edge glow in the
/// picture's own colours. It is two passes — the picture reduced to a tiny
/// grid of wide-area averages, then the glow itself — and the game quad drawn
/// over it hides all but the bars.
pub struct Backdrop<'a> {
    /// The window (or surface) view the bars go into.
    pub view: &'a wgpu::TextureView,
    /// That target's format, which decides the pipeline.
    pub format: wgpu::TextureFormat,
    /// The target's size in pixels.
    pub size: (u32, u32),
    /// The texture table the picture comes from (the game frame).
    pub textures: &'a HashMap<TextureId, Texture>,
    /// The texture holding the game picture to sample.
    pub picture: TextureId,
    /// The picture's and bars' geometry ([`Letterbox`]).
    pub layout: Letterbox,
    /// What the target is cleared to before the backdrop covers it.
    pub clear: [f64; 4],
    /// A name for GPU debug layers.
    pub block: &'a str,
}

/// The backdrop's uniform buffer, bind group and per-format pipelines, plus the
/// zone grid its glow is built from. Made on the first backdrop a run draws,
/// so a run with the feature off (or one that never shows bars) never creates
/// any of it.
struct BackdropPipelines {
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    zones: Zones,
}

/// The picture reduced to [`ZONES`] x [`ZONES`] wide-area averages: a tiny
/// render target, the pass that fills it, and the bind group the glow samples.
///
/// The target is [`ZONES`] x [`ZONES`] pixels whatever the picture's size, so
/// it is created once with the pipelines and never resized.
struct Zones {
    view: wgpu::TextureView,
    /// The averaging pass's uniform: the picture's and the grid's sizes.
    uniform: wgpu::Buffer,
    bind_uniform: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
    /// The target as the glow pass samples it.
    bind: wgpu::BindGroup,
}

/// Draws quads, and the letterbox backdrop.
pub struct Renderer {
    pipelines: Pipelines,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    instances: wgpu::Buffer,
    instance_slots: usize,
    backdrop: Option<BackdropPipelines>,
}

/// The vertices of one quad: two triangles over the unit square.
const VERTICES: u32 = 6;

impl Renderer {
    /// A renderer for `gpu`, with a scratch instance buffer for `slots` quads.
    pub fn new(gpu: &Gpu, slots: usize) -> Self {
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("susanoo quad uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo quad uniforms"),
            layout: &gpu.quad_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let slots = slots.max(16);
        Self {
            pipelines: HashMap::new(),
            uniform,
            bind,
            instances: instance_buffer(gpu, slots),
            instance_slots: slots,
            backdrop: None,
        }
    }

    /// Draws the quads, clearing the target first.
    pub fn draw(&mut self, gpu: &Gpu, draw: Draw<'_>) {
        let Draw {
            view,
            format,
            size,
            textures,
            batch,
            clear,
            blend,
            block,
            scissor,
        } = draw;
        gpu.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[size.0 as f32, size.1 as f32, 0.0, 0.0]),
        );
        // Paint order is the engine's, so nothing is sorted here; consecutive
        // quads that share a texture become one draw below.
        let ordered = batch.quads();
        let instances: Vec<Quad> = ordered.iter().map(|(_, quad)| *quad).collect();
        if instances.len() > self.instance_slots {
            self.instance_slots = instances.len().next_power_of_two();
            self.instances = instance_buffer(gpu, self.instance_slots);
        }
        if !instances.is_empty() {
            gpu.queue
                .write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
        }
        let pipeline = self.pipeline(gpu, format, blend);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(block) });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(block),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: match clear {
                            Some([r, g, b, a]) => wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                            None => wgpu::LoadOp::Load,
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let scissor = scissor.map(|[x, y, w, h]| {
                let x = x.min(size.0);
                let y = y.min(size.1);
                [x, y, w.min(size.0 - x), h.min(size.1 - y)]
            });
            let hidden = matches!(scissor, Some([_, _, w, h]) if w == 0 || h == 0);
            if let Some([x, y, w, h]) = scissor.filter(|_| !hidden) {
                pass.set_scissor_rect(x, y, w, h);
            }
            if !ordered.is_empty() && !hidden {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &self.bind, &[]);
                pass.set_vertex_buffer(0, self.instances.slice(..));
                // One draw per texture; the batch is already grouped.
                let mut start = 0usize;
                while start < ordered.len() {
                    let texture = ordered[start].0;
                    let mut end = start + 1;
                    while end < ordered.len() && ordered[end].0 == texture {
                        end += 1;
                    }
                    if let Some(found) = textures.get(&texture.base()) {
                        let bind = if texture.is_smooth() {
                            &found.bind_linear
                        } else {
                            &found.bind
                        };
                        pass.set_bind_group(1, bind, &[]);
                        pass.draw(0..VERTICES, start as u32..end as u32);
                    }
                    start = end;
                }
            }
        }
        gpu.queue.submit(Some(encoder.finish()));
    }

    /// Draws the letterbox backdrop: the picture reduced to its wide-area
    /// colour zones, and those zones as a soft edge glow over the whole
    /// window. The bars never show the picture itself.
    ///
    /// This is a 4 x 4 reduction and one full-window pipeline draw. It is
    /// skipped, at no cost at all, when the window has no bars; the caller
    /// decides that from [`Letterbox::has_bars`]. The game quad must be drawn
    /// after it with `Replace` (and with `clear: None`, or this pass would be
    /// erased), which is what keeps every pixel inside the picture identical
    /// to the plain present path.
    pub fn draw_backdrop(&mut self, gpu: &Gpu, backdrop: Backdrop<'_>) {
        let Backdrop {
            view,
            format,
            size,
            textures,
            picture,
            layout,
            clear,
            block,
        } = backdrop;
        if !layout.has_bars() {
            return;
        }
        let Some(picture) = textures.get(&picture.base()) else {
            return;
        };
        let state = self
            .backdrop
            .get_or_insert_with(|| BackdropPipelines::new(gpu));
        state.draw(gpu, view, format, size, picture, layout, clear, block);
    }

    fn pipeline(
        &mut self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        blend: BlendMode,
    ) -> &wgpu::RenderPipeline {
        self.pipelines
            .entry((format, blend))
            .or_insert_with(|| build_pipeline(gpu, format, blend))
    }
}

fn instance_buffer(gpu: &Gpu, slots: usize) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("susanoo quad instances"),
        size: (slots * std::mem::size_of::<Quad>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn build_pipeline(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    blend: BlendMode,
) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("susanoo quad"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/quad.wgsl").into()),
        });
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("susanoo quad"),
            bind_group_layouts: &[Some(&gpu.quad_layout), Some(&gpu.texture_layout)],
            immediate_size: 0,
        });
    let instance = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Quad>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x4, // dst
            1 => Float32x4, // src, in texels
            2 => Float32x4, // tint
            3 => Float32x2, // texture size, in texels
            4 => Float32,   // rotation
            5 => Float32x2, // origin
            6 => Float32x4, // tone
            7 => Float32x4, // color
            8 => Float32x4, // bush and inversion
        ],
    };
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("susanoo quad"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(instance)],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: blend.wgpu_blend(),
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

/// The backdrop's uniform: two vec2 and two vec4, 48 bytes. The shader's
/// `Uniforms` has the same order. `padding` is the alignment slot a `vec4`
/// needs after a `vec2`; nothing reads it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BackdropUniforms {
    surface: [f32; 2],
    padding: [f32; 2],
    dst: [f32; 4],
    tune: [f32; 4],
}

/// The zone pass's uniform: two vec2, 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ZoneUniforms {
    picture: [f32; 2],
    zones: [f32; 2],
}

impl BackdropPipelines {
    fn new(gpu: &Gpu) -> Self {
        let layout = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("susanoo backdrop uniforms"),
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
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("susanoo backdrop uniforms"),
            size: std::mem::size_of::<BackdropUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo backdrop uniforms"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            layout,
            uniform,
            bind,
            pipelines: HashMap::new(),
            zones: Zones::new(gpu),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        gpu: &Gpu,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        picture: &Texture,
        layout: Letterbox,
        clear: [f64; 4],
        block: &str,
    ) {
        let uniforms = BackdropUniforms {
            surface: [size.0 as f32, size.1 as f32],
            padding: [0.0; 2],
            dst: layout.dst,
            tune: [GLOW, SATURATION, ZONES as f32, 0.0],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniforms));
        let zones = ZoneUniforms {
            picture: [layout.picture[0] as f32, layout.picture[1] as f32],
            zones: [ZONES as f32; 2],
        };
        gpu.queue
            .write_buffer(&self.zones.uniform, 0, bytemuck::bytes_of(&zones));
        let pipeline = self
            .pipelines
            .entry(format)
            .or_insert_with(|| build_backdrop_pipeline(gpu, &self.layout, format));
        let zone_bind = self.zones.bind.clone();

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(block) });
        // The picture into the zone grid: sixteen fragments, each the mean of a
        // wide slice of the frame.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(block),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.zones.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.zones.pipeline);
            pass.set_bind_group(0, &self.zones.bind_uniform, &[]);
            // The texture table's own sampling: the picture is stored
            // nearest-first, and every tap wants the linear one.
            pass.set_bind_group(1, &picture.bind_linear, &[]);
            pass.draw(0..3, 0..1);
        }
        // The glow in the bars, from the zone grid only.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(block),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0],
                            g: clear[1],
                            b: clear[2],
                            a: clear[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_bind_group(1, &zone_bind, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit(Some(encoder.finish()));
    }
}

/// The zone grid's format: eight bits a channel, which a wide-area average
/// cannot outgrow, and the one format every backend renders and filters.
const ZONE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Zones {
    fn new(gpu: &Gpu) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("susanoo ambilight zones"),
            size: wgpu::Extent3d {
                width: ZONES,
                height: ZONES,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ZONE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let layout = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("susanoo ambilight uniforms"),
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
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("susanoo ambilight uniforms"),
            size: std::mem::size_of::<ZoneUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_uniform = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo ambilight uniforms"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let pipeline = build_zone_pipeline(gpu, &layout);
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo ambilight zones"),
            layout: &gpu.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(gpu.sampler(Filter::Linear)),
                },
            ],
        });
        Self {
            view,
            uniform,
            bind_uniform,
            pipeline,
            bind,
        }
    }
}

fn build_zone_pipeline(gpu: &Gpu, uniform_layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("susanoo ambilight"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/ambilight.wgsl").into()),
        });
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("susanoo ambilight"),
            bind_group_layouts: &[Some(uniform_layout), Some(&gpu.texture_layout)],
            immediate_size: 0,
        });
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("susanoo ambilight"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: ZONE_FORMAT,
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

fn build_backdrop_pipeline(
    gpu: &Gpu,
    uniform_layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("susanoo ambilight glow"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/letterbox.wgsl").into()),
        });
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("susanoo ambilight glow"),
            bind_group_layouts: &[Some(uniform_layout), Some(&gpu.texture_layout)],
            immediate_size: 0,
        });
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("susanoo backdrop"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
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
