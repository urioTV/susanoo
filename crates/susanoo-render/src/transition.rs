//! The engine's `Graphics.transition`: drawing the cross-fade between two
//! frames, as mkxp-z draws it.
//!
//! The engine freezes the screen into a [`Texture`], renders the next frame
//! into another, and then calls [`Transition::draw`] once per frame of the
//! transition with a rising `prog`. Without a map the whole screen fades
//! together (`transSimple.frag`); with one, each pixel starts its fade when the
//! map's red says so (`trans.frag`). The maths is the GLSL's, so the two round
//! alike.
//!
//! The draw is a full-screen triangle worth of fragment work: no vertex buffer,
//! no blending, and the shader's colour replaces all four channels of the
//! target.

use std::collections::HashMap;

use crate::gpu::Gpu;
use crate::renderer::{Filter, Texture};

/// The uniform block of `shaders/transition.wgsl`; keep the two in step.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    /// How far the transition has gone: 0 while the frozen scene shows, 1 once
    /// the current one does.
    progress: f32,
    /// How long one pixel's fade lasts, in the map's own units.
    vague: f32,
    /// 1 while a transition map is bound, 0 for the plain fade.
    has_map: f32,
    _pad: f32,
}

/// Draws `Graphics.transition`.
///
/// The pipelines are built per target format on the first draw and kept, the
/// way the quad [`crate::Renderer`] keeps its own.
pub struct Transition {
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    /// The frozen scene, the current one, the map and the sampler they share.
    texture_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

/// The vertices of the full-screen triangle; it is generated from
/// `vertex_index`, so there is nothing to upload.
const VERTICES: u32 = 3;

impl Transition {
    /// A transition drawer on `gpu`, with its uniform block and layouts ready.
    pub fn new(gpu: &Gpu) -> Self {
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("susanoo transition uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("susanoo transition uniforms"),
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
                    label: Some("susanoo transition textures"),
                    entries: &[
                        sampled_texture(0),
                        sampled_texture(1),
                        sampled_texture(2),
                        wgpu::BindGroupLayoutEntry {
                            binding: 3,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });
        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("susanoo transition"),
                bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
                immediate_size: 0,
            });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo transition uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            pipelines: HashMap::new(),
            texture_layout,
            pipeline_layout,
            uniform,
            bind,
        }
    }

    /// Draws one frame of the transition: `frozen` cross-fading into `current`,
    /// into `view` (a target of `size` pixels and `format`).
    ///
    /// `prog` is how far the transition has gone, 0..=1; `vague` is how long a
    /// pixel's fade lasts when a `map` is given, and is ignored without one.
    /// The target is overwritten, not blended onto, so the caller renders the
    /// result as it is.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        frozen: &Texture,
        current: &Texture,
        map: Option<&Texture>,
        prog: f32,
        vague: f32,
    ) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        gpu.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[Uniforms {
                progress: prog,
                vague,
                has_map: if map.is_some() { 1.0 } else { 0.0 },
                _pad: 0.0,
            }]),
        );
        // Without a map the slot still has to hold a texture; the current
        // scene is as good as any, and the shader branches on `has_map`.
        let trans_map = map.unwrap_or(current);
        let textures = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("susanoo transition textures"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&frozen.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&current.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&trans_map.view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    // Nearest, as the engine reads a transition map: a blurred
                    // map would smear the fade across the screen.
                    resource: wgpu::BindingResource::Sampler(gpu.sampler(Filter::Nearest)),
                },
            ],
        });

        // Only the pipelines map is borrowed mutably here, so the uniform and
        // texture bind groups stay usable below.
        let pipeline = {
            let layout = &self.pipeline_layout;
            self.pipelines
                .entry(format)
                .or_insert_with(|| build_pipeline(gpu, layout, format))
        };

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("susanoo transition"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("susanoo transition"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // The triangle covers the whole target; clearing keeps
                        // a stale frame from surviving a rounding sliver.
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
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_bind_group(1, &textures, &[]);
            pass.draw(0..VERTICES, 0..1);
        }
        gpu.queue.submit(Some(encoder.finish()));
    }
}

/// The layout entry for one of the three sampled textures.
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
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("susanoo transition"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/transition.wgsl").into()),
        });
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("susanoo transition"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                // The triangle comes from `vertex_index`, not a buffer.
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    // No blending: the shader's colour replaces what is there,
                    // alpha included.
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
